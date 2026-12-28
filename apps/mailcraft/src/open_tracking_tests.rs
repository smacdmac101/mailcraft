// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0

use super::*;
use mailcraft_engine::tracking::Recipient;
use ring::signature::KeyPair;

fn entry() -> Entry {
    Entry {
        sender: "sender@example.invalid".into(),
        subject: "Synthetic tracking probe".into(),
        created: 86_400,
        shared: true,
        recipients: ["one@example.invalid", "two@example.invalid"]
            .into_iter()
            .map(|address| Recipient { address: address.into(), ..Default::default() })
            .collect(),
        ..Default::default()
    }
}

fn fixture(keys: &Keys) -> Message {
    let (urls, report) = keys.seal(entry()).unwrap();
    Message {
        subject: entry().subject,
        open_tracking_box: report,
        open_tracking: entry().recipients.into_iter().map(|r| (r.address, urls[0].clone())).collect(),
        ..Default::default()
    }
}

#[test]
fn shared_report_is_bound_to_the_account_and_the_complete_audience() {
    let code = hex(&random::<32>().unwrap());
    let keys = Keys::derive(&code).unwrap();
    let other = Keys::derive(&code.to_uppercase()).unwrap();
    let mut m = fixture(&keys);
    let body = other.registration(&m, &entry().sender).unwrap();
    let sent = std::str::from_utf8(&body).unwrap();
    for private in [code.as_str(), entry().subject.as_str(), "example.invalid", "https://"] {
        assert!(!sent.contains(private));
    }
    assert!(keys.registration(&m, "stranger@example.invalid").is_err());
    let mut row: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(row["ids"].as_array().unwrap().len(), 1);
    assert_eq!(m.open_tracking[0].1, m.open_tracking[1].1);
    let a = row["ids"][0].clone();
    row["hits"] = json!([{"id":a,"loads":2,"first":25,"last":35}]);
    let history = serde_json::to_vec(&[row]).unwrap();
    let reports = other.read_history(&history).unwrap();
    assert!(reports.entries[0].shared);
    assert_eq!(reports.entries[0].recipients[0].loads, 2);
    assert_eq!(reports.entries[0].recipients[1].loads, 0);
    assert!(Keys::derive(&hex(&random::<32>().unwrap())).unwrap().read_history(&history).is_err());
    m.open_tracking.swap(0, 1);
    assert!(keys.registration(&m, &entry().sender).is_err());
    m.open_tracking.swap(0, 1);
    m.open_tracking_box.replace_range(0..2, if m.open_tracking_box.starts_with("00") { "ff" } else { "00" });
    assert!(keys.registration(&m, &entry().sender).is_err());
    assert!(keys.read_history(b"[{}]").is_err());
    assert!(Keys::derive(&"x".repeat(64)).is_err());
    assert!(Keys::derive(&"+1".repeat(32)).is_err());
}

#[test]
fn signed_tracking_requests_are_single_use_and_cover_the_body() {
    let keys = Keys::derive(&hex(&random::<32>().unwrap())).unwrap();
    let auth = keys.authorization("POST", "register", b"abc").unwrap();
    assert_ne!(auth, keys.authorization("POST", "register", b"abc").unwrap());
    let parts: Vec<_> = auth.strip_prefix("MailCraft ").unwrap().split('.').collect();
    let hash = hex(digest::digest(&digest::SHA256, b"abc").as_ref());
    let message = format!("mailcraft-open-v1\nPOST\n/v1/register\n{}\n{}\n{hash}", parts[0], parts[1]);
    let signature = decode(parts[2]).unwrap();
    let pk = ring::signature::UnparsedPublicKey::new(&ring::signature::ED25519, keys.auth.public_key());
    pk.verify(message.as_bytes(), &signature).unwrap();
    assert!(pk.verify(b"changed", &signature).is_err());
}

// Only run explicitly when provisioning this owner's dedicated test service.
// No private credential is printed, passed as an argument or written to a file.
#[test]
#[ignore = "initializes a Windows Credential Manager entry for the isolated test deployment"]
fn provision_tracking_test_service() {
    assert_eq!(std::env::var("MAILCRAFT_TEST_WORKER").as_deref(), Ok("provision"));
    let store = crate::secrets::store().unwrap();
    if store.read(NAME).unwrap().is_none() {
        let secret = Secret::new(hex(&random::<32>().unwrap()));
        assert!(store.set(NAME, &secret).is_ok());
    }
    let keys = Keys::load(store.as_ref()).unwrap();
    println!("Worker public key {}", hex(keys.auth.public_key().as_ref()));
}

#[derive(Default)]
struct OtherComputer(std::sync::Mutex<Option<Secret>>);

impl SecretStore for OtherComputer {
    fn get(&self, key: &str) -> Option<String> {
        assert_eq!(key, NAME);
        self.0.lock().unwrap().as_deref().cloned()
    }
    fn set(&self, key: &str, value: &str) -> Result<(), mailcraft_host::SecretError> {
        assert_eq!(key, NAME);
        *self.0.lock().unwrap() = Some(Secret::new(value.into()));
        Ok(())
    }
    fn delete(&self, key: &str) {
        if key == PENDING {
            return;
        }
        assert_eq!(key, NAME);
        *self.0.lock().unwrap() = None;
    }
}

#[test]
#[ignore = "contacts the dedicated test Worker with a synthetic report and two image requests"]
fn live_tracking_test_service() {
    assert_eq!(std::env::var("MAILCRAFT_TEST_WORKER").as_deref(), Ok("synthetic"));
    let store = crate::secrets::store().unwrap();
    let keys = Keys::load(store.as_ref()).unwrap();
    let other = Desktop(Arc::new(OtherComputer::default()));
    assert!(!other.paired());
    let probe = fixture(&keys);
    let sender = entry().sender;
    let id = image_id(&probe.open_tracking[0].1).unwrap();
    println!("Synthetic group {id}");
    let history_url = format!("{ORIGIN}/v1/history");
    let get = |url: &str, auth: &str| {
        let r = Request { method: "GET", url, fields: &[("Authorization", auth)], body: &[], max_response: 4 * 1024 * 1024, trusted: "" };
        send_with(&r, Duration::from_secs(20)).unwrap()
    };
    assert_eq!(get(&history_url, "none").status, 401);
    let signed = keys.authorization("GET", "history", &[]).unwrap();
    assert_eq!(get(&history_url, &signed).status, 200);
    assert_eq!(get(&history_url, &signed).status, 401);
    keys.register(&probe, &sender).unwrap();
    let invalid = format!("{TRACKING_IMAGE_BASE}{id}/{}.gif", "0".repeat(64));
    assert_eq!(get(&invalid, "none").status, 200);
    for _ in 0..2 {
        let image = get(&probe.open_tracking[1].1, "none");
        assert!(image.body.starts_with(b"GIF89a"));
    }
    assert!(other.pair(hex(&random::<32>().unwrap())).recv().unwrap().is_err());
    assert!(!other.paired());
    let paired = other.pair(store.get(NAME).unwrap()).recv().unwrap().unwrap();
    assert!(other.paired() && paired.synced);
    Keys::load(other.0.as_ref()).unwrap().register(&probe, &sender).unwrap();
    let snapshot = other.refresh().recv().unwrap().unwrap();
    let found = snapshot.entries.iter().find(|e| e.sender == sender && e.subject == entry().subject).unwrap();
    assert!(found.shared);
    assert_eq!(found.recipients[0].loads, 2);
    assert!(found.recipients[0].first > 0 && found.recipients[0].last >= found.recipients[0].first);
}

#[test]
fn master_is_resumable_and_never_replaces_an_active_pairing() {
    #[derive(Default)]
    struct Memory(std::sync::Mutex<std::collections::HashMap<String, Secret>>);
    impl SecretStore for Memory {
        fn get(&self, key: &str) -> Option<String> {
            self.0.lock().unwrap().get(key).map(|s| s.to_string())
        }
        fn set(&self, key: &str, value: &str) -> Result<(), mailcraft_host::SecretError> {
            self.0.lock().unwrap().insert(key.to_string(), Secret::new(value.into()));
            Ok(())
        }
        fn delete(&self, key: &str) {
            self.0.lock().unwrap().remove(key);
        }
    }
    let pc = Desktop(Arc::new(Memory::default()));
    let public = pc.master().unwrap();
    assert_eq!(public.len(), 64);
    assert_eq!(pc.master().unwrap(), public);
    assert!(!pc.paired());
    let private = pc.0.get(PENDING).unwrap();
    assert_ne!(public, private);
    assert_eq!(hex(Keys::derive(&private).unwrap().auth.public_key().as_ref()), public);
    assert!(pc.0.set(NAME, &private).is_ok());
    assert!(pc.master().is_err());
    assert!(pc.paired());
}
