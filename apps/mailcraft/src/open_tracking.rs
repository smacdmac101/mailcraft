// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Personal Windows service for user-selected Microsoft 365 submissions.
//! The pairing key never leaves the Windows credential store except in memory
//! or on an explicit, confirmed reveal. No mailbox token is used here.

use mailcraft_engine::tracking::{Answer, Entry, MAX_RECIPIENTS, ORIGIN, Snapshot, Tracker};
use mailcraft_host::{SecretStore, graph::GraphRequest};
use mailcraft_model::{Message, pictures::TRACKING_IMAGE_BASE};
use mailcraft_net::https::{Request, send_with};
use ring::{
    aead, digest, hmac,
    rand::{SecureRandom, SystemRandom},
};
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;
use zeroize::Zeroizing;

const NAME: &str = "personal-open-test-v1";
const PENDING: &str = "personal-open-master-pending-v1";
static PAIRING: std::sync::Mutex<()> = std::sync::Mutex::new(());
const ERR: &str = "Unable to verify the tracking service or pairing key.";
const MAX_BOX: usize = 32768;
type Checked<T> = Result<T, &'static str>;
type Secret = Zeroizing<String>;

#[derive(Clone)]
struct Desktop(Arc<dyn SecretStore>);

pub fn desktop() -> Option<Arc<dyn Tracker>> {
    crate::secrets::store().map(|store| Arc::new(Desktop(store)) as _)
}

fn random<const N: usize>() -> Checked<[u8; N]> {
    let mut bytes = [0; N];
    SystemRandom::new().fill(&mut bytes).map_err(|_| ERR)?;
    Ok(bytes)
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut text = String::with_capacity(bytes.len().saturating_mul(2));
    for b in bytes {
        let _ = write!(text, "{b:02x}");
    }
    text
}

fn decode(s: &str) -> Checked<Vec<u8>> {
    if !s.len().is_multiple_of(2) || s.len() > MAX_BOX || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(ERR);
    }
    let (pairs, _) = s.as_bytes().as_chunks::<2>();
    pairs.iter().map(|pair| u8::from_str_radix(std::str::from_utf8(pair).map_err(|_| ERR)?, 16).map_err(|_| ERR)).collect()
}

struct Keys {
    auth: ring::signature::Ed25519KeyPair,
    data: aead::LessSafeKey,
}

impl Keys {
    fn derive(code: &str) -> Checked<Self> {
        if code.len() != 64 {
            return Err(ERR);
        }
        let secret = Zeroizing::new(decode(code)?);
        let master = hmac::Key::new(hmac::HMAC_SHA256, &secret);
        let auth = ring::signature::Ed25519KeyPair::from_seed_unchecked(hmac::sign(&master, b"mailcraft-open-auth-v1").as_ref()).map_err(|_| ERR)?;
        let encryption = hmac::sign(&master, b"mailcraft-open-data-v1");
        let key = aead::UnboundKey::new(&aead::AES_256_GCM, encryption.as_ref()).map_err(|_| ERR)?;
        Ok(Self { auth, data: aead::LessSafeKey::new(key) })
    }

    fn load(store: &dyn SecretStore) -> Checked<Self> {
        let code = Secret::new(store.get(NAME).ok_or(ERR)?);
        Self::derive(&code)
    }

    fn seal(&self, entry: Entry) -> Checked<(Vec<String>, String)> {
        if !(1..=MAX_RECIPIENTS).contains(&entry.recipients.len()) {
            return Err(ERR);
        }
        let mut ids = Vec::new();
        let mut urls = Vec::new();
        for _ in 0..if entry.shared { 1 } else { entry.recipients.len() } {
            let capability = random::<32>()?;
            let id = pixel_id(&capability)?;
            urls.push(format!("{TRACKING_IMAGE_BASE}{id}/{}.gif", hex(&capability)));
            ids.push(id);
        }
        let nonce = random::<12>()?;
        let mut data = Zeroizing::new(serde_json::to_vec(&(&ids, entry)).map_err(|_| ERR)?);
        let aad = aead::Aad::from(ids.first().ok_or(ERR)?.as_bytes());
        self.data.seal_in_place_append_tag(aead::Nonce::assume_unique_for_key(nonce), aad, &mut *data).map_err(|_| ERR)?;
        let report = hex(&nonce) + &hex(&data);
        if report.len() > MAX_BOX {
            return Err(ERR);
        }
        Ok((urls, report))
    }

    fn open(&self, id: &str, report: &str) -> Checked<(Vec<String>, Entry)> {
        let mut bytes = Zeroizing::new(decode(report)?);
        let (nonce, ciphertext) = bytes.split_at_mut_checked(12).ok_or(ERR)?;
        let nonce = aead::Nonce::try_assume_unique_for_key(nonce).map_err(|_| ERR)?;
        let data = self.data.open_in_place(nonce, aead::Aad::from(id.as_bytes()), ciphertext).map_err(|_| ERR)?;
        let (ids, entry): (Vec<String>, Entry) = serde_json::from_slice(data).map_err(|_| ERR)?;
        let count = if entry.shared { 1 } else { entry.recipients.len() };
        if ids.first().is_none_or(|first| first != id) || !(1..=MAX_RECIPIENTS).contains(&entry.recipients.len()) || ids.len() != count {
            return Err(ERR);
        }
        Ok((ids, entry))
    }

    fn authorization(&self, method: &str, path: &str, body: &[u8]) -> Checked<String> {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_err(|_| ERR)?.as_secs();
        let nonce = hex(&random::<16>()?);
        let hash = hex(digest::digest(&digest::SHA256, body).as_ref());
        let signed = format!("mailcraft-open-v1\n{method}\n/v1/{path}\n{now}\n{nonce}\n{hash}");
        let signature = hex(self.auth.sign(signed.as_bytes()).as_ref());
        Ok(format!("MailCraft {now}.{nonce}.{signature}"))
    }

    fn request(&self, path: &str, body: &[u8]) -> Checked<Vec<u8>> {
        let url = format!("{ORIGIN}/v1/{path}");
        let method = if body.is_empty() { "GET" } else { "POST" };
        let auth = self.authorization(method, path, body)?;
        let request = Request {
            method,
            url: &url,
            fields: &[("Authorization", auth.as_str()), ("Content-Type", "application/json")],
            body,
            max_response: 4 * 1024 * 1024,
            trusted: "",
        };
        let result = send_with(&request, Duration::from_secs(18)).map_err(|_| ERR)?;
        (result.status == 200).then_some(result.body).ok_or(ERR)
    }

    fn registration(&self, m: &Message, sender: &str) -> Checked<Vec<u8>> {
        let id = image_id(&m.open_tracking.first().ok_or(ERR)?.1)?;
        let (ids, entry) = self.open(id, &m.open_tracking_box)?;
        if !entry.sender.eq_ignore_ascii_case(sender)
            || !m.blind_sent.is_empty()
            || (!entry.shared && ids.len() != 1)
            || entry.recipients.len() != m.open_tracking.len()
            || entry.subject != m.subject.chars().take(250).collect::<String>()
        {
            return Err(ERR);
        }
        for ((address, url), recipient) in m.open_tracking.iter().zip(entry.recipients) {
            if image_id(url)? != id || *address != recipient.address {
                return Err(ERR);
            }
        }
        serde_json::to_vec(&json!({"id":id,"box":m.open_tracking_box,"ids":ids})).map_err(|_| ERR)
    }

    fn register(&self, m: &Message, sender: &str) -> Checked<()> {
        let body = self.registration(m, sender)?;
        if self.request("register", &body)? != b"ok" {
            return Err(ERR);
        }
        Ok(())
    }

    fn history(&self) -> Checked<Snapshot> {
        self.read_history(&self.request("history", &[])?)
    }

    fn read_history(&self, body: &[u8]) -> Checked<Snapshot> {
        let reports: Vec<Value> = serde_json::from_slice(body).map_err(|_| ERR)?;
        if reports.len() > 100 {
            return Err(ERR);
        }
        let mut entries = Vec::new();
        for r in reports {
            let (ids, mut entry) = self.open(r["id"].as_str().ok_or(ERR)?, r["box"].as_str().ok_or(ERR)?)?;
            entry.image_id = ids.first().cloned().ok_or(ERR)?;
            let hits = r["hits"].as_array().filter(|a| a.len() == ids.len()).ok_or(ERR)?;
            for (id, recipient) in ids.iter().zip(&mut entry.recipients) {
                let h = hits.iter().find(|h| h["id"].as_str() == Some(id)).ok_or(ERR)?;
                recipient.loads = h["loads"].as_u64().ok_or(ERR)?;
                recipient.first = h["first"].as_i64().ok_or(ERR)?;
                recipient.last = h["last"].as_i64().ok_or(ERR)?;
            }
            entries.push(entry);
        }
        Ok(Snapshot { entries, synced: true, pending: 0 })
    }
}

fn pixel_id(bytes: &[u8]) -> Checked<String> {
    Ok(hex(digest::digest(&digest::SHA256, bytes).as_ref().get(..16).ok_or(ERR)?))
}

fn image_id(url: &str) -> Checked<&str> {
    let (id, cap) = url.strip_prefix(TRACKING_IMAGE_BASE).and_then(|s| s.strip_suffix(".gif")).and_then(|s| s.split_once('/')).ok_or(ERR)?;
    if cap.len() != 64 || pixel_id(&decode(cap)?)? != id {
        return Err(ERR);
    }
    Ok(id)
}

// Registration is idempotent and runs on the existing Graph thread. A failure
// leaves this message in the Outbox. Unrelated messages proceed as usual.
pub fn before_submit(request: &mut GraphRequest) -> bool {
    let Some(mail) = request.mail.as_mut() else {
        return false;
    };
    let mut waiting = false;
    let mut keys = None;
    mail.sends.retain(|send| {
        let Some(m) = send.mime.as_deref() else {
            return true;
        };
        if m.open_tracking.is_empty() && m.open_tracking_box.is_empty() {
            return true;
        }
        if waiting || m.open_tracking_uncertain || !mailcraft_engine::tracking::supported(&request.account) || mail.send_by_smtp || mail.shared {
            waiting = true;
            return false;
        }
        let loaded = keys.get_or_insert_with(|| crate::secrets::store().and_then(|s| Keys::load(s.as_ref()).ok()));
        waiting = loaded.as_ref().is_none_or(|k| k.register(m, &request.account.email).is_err());
        !waiting
    });
    waiting
}

fn background(work: impl FnOnce() -> Checked<Snapshot> + Send + 'static) -> Answer {
    let (tx, rx) = std::sync::mpsc::channel();
    let _ = std::thread::Builder::new().name("open tracking".into()).spawn(move || {
        let _ = tx.send(work().map_err(String::from));
    });
    rx
}

// Do not activate an unverified master. Keep it in Credential Manager so an
// interrupted setup can resume with the same public key on the next launch.
fn stage(store: &dyn SecretStore) -> Checked<String> {
    use ring::signature::KeyPair;
    let _guard = PAIRING.lock().map_err(|_| ERR)?;
    if store.read(NAME).map_err(|_| ERR)?.is_some() {
        return Err(ERR);
    }
    if store.read(PENDING).map_err(|_| ERR)?.is_none() {
        let bytes = Zeroizing::new(random::<32>()?);
        let secret = Secret::new(hex(bytes.as_ref()));
        store.set(PENDING, &secret).map_err(|_| ERR)?;
    }
    let code = Secret::new(store.get(PENDING).ok_or(ERR)?);
    Ok(hex(Keys::derive(&code)?.auth.public_key().as_ref()))
}

fn connect(store: &dyn SecretStore, code: Secret) -> Checked<Snapshot> {
    let snapshot = Keys::derive(&code)?.history()?;
    let _guard = PAIRING.lock().map_err(|_| ERR)?;
    if store.read(NAME).map_err(|_| ERR)?.is_some() {
        return Err(ERR);
    }
    store.set(NAME, &code).map_err(|_| ERR)?;
    if store.get(NAME).map(Secret::new).as_ref() != Some(&code) {
        return Err(ERR);
    }
    store.delete(PENDING);
    Ok(snapshot)
}

impl Tracker for Desktop {
    fn paired(&self) -> bool {
        Keys::load(self.0.as_ref()).is_ok()
    }

    fn pair(&self, code: String) -> Answer {
        let code = Secret::new(code);
        let store = self.0.clone();
        background(move || connect(store.as_ref(), code))
    }

    fn master(&self) -> Result<String, String> {
        stage(self.0.as_ref()).map_err(String::from)
    }

    fn activate(&self) -> Answer {
        let store = self.0.clone();
        background(move || connect(store.as_ref(), Secret::new(store.get(PENDING).ok_or(ERR)?)))
    }

    fn refresh(&self) -> Answer {
        let store = self.0.clone();
        background(move || Keys::load(store.as_ref())?.history())
    }

    fn prepare(&self, entry: Entry) -> Result<(Vec<String>, String), String> {
        Keys::load(self.0.as_ref()).and_then(|keys| keys.seal(entry)).map_err(String::from)
    }

    fn show_pairing_key(&self) {
        use rfd::{MessageButtons, MessageDialog, MessageDialogResult};
        let confirmed=MessageDialog::new().set_title("MailCraft Personal")
            .set_description("Show your private tracking key on this screen? Anyone with it can see your tracking history. Only enter it on another PC you control.")
            .set_buttons(MessageButtons::YesNo).show();
        if confirmed == MessageDialogResult::Yes
            && let Some(code) = self.0.get(NAME).map(Secret::new)
        {
            MessageDialog::new().set_title("MailCraft Personal — pairing key").set_description(code.as_str()).show();
        }
    }
}

#[cfg(test)]
#[path = "open_tracking_tests.rs"]
mod tests;
