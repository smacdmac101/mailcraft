// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Explicit, owner-initiated tracking for the Personal Windows desktop.
//! Addresses and subjects are encrypted on the client. No receipt is requested.

use std::sync::mpsc::Receiver;

use mailcraft_model::{Account, AccountKind, Message, mailbox_address};
use serde::{Deserialize, Serialize};

use crate::{CmdError, Session, cmd::graph_send::sends_by_smtp};

pub const ORIGIN: &str = "https://mailcraft-open-test.smacdmac101.workers.dev";
pub const MAX_RECIPIENTS: usize = 20;

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Recipient {
    pub address: String,
    pub loads: u64,
    pub first: i64,
    pub last: i64,
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Entry {
    /// Primary delivery ID, recovered from the authenticated report. Never a pixel URL.
    #[serde(skip)]
    pub image_id: String,
    /// Original mailbox item for an Inbox reply or forward. Kept inside the encrypted report.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub source_id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub source_from: String,
    pub sender: String,
    pub subject: String,
    pub created: i64,
    /// A single image for the entire message. Only the first slot holds counters.
    /// Older reports had one image per recipient.
    #[serde(default)]
    pub shared: bool,
    pub recipients: Vec<Recipient>,
}

#[derive(Default)]
pub struct Snapshot {
    pub entries: Vec<Entry>,
    pub pending: usize,
    pub synced: bool,
}

pub type Answer = Receiver<Result<Snapshot, String>>;

pub trait Tracker: Send + Sync {
    fn paired(&self) -> bool;
    fn pair(&self, code: String) -> Answer;
    fn refresh(&self) -> Answer;
    fn show_pairing_key(&self) {}
    /// Stage a master key locally. Only its public verification key may be shown here.
    fn master(&self) -> Result<String, String> {
        Err(String::new())
    }
    fn activate(&self) -> Answer {
        self.refresh()
    }
    /// Return one opaque image URL for a shared message and an encrypted report.
    fn prepare(&self, entry: Entry) -> Result<(Vec<String>, String), String>;
}

pub fn supported(account: &Account) -> bool {
    account.kind == AccountKind::Microsoft && !account.is_shared() && !sends_by_smtp(account)
}

/// Apply the owner's default once, at compose creation or an explicit account switch.
pub(crate) fn automatic(s: &Session, account: mailcraft_model::Id, c: &crate::Compose) -> bool {
    s.prefs.open_tracking
        && c.tracking_override.unwrap_or(s.prefs.track_by_default && c.mode != crate::ComposeMode::Draft)
        && !s.scripted
        && s.agent.is_none()
        && !c.agent_started
        && c.encrypt != Some(true)
        && c.sign != Some(true)
        && !c.delivery_receipt
        && s.mailbox.account(account).is_some_and(supported)
        && s.open_tracker.as_ref().is_some_and(|t| t.paired())
}

pub(crate) fn prepare(s: &Session, account: &Account, m: &mut Message) -> Result<(), CmdError> {
    let refuse = |why: &str| crate::cmd::fail(why.to_owned());
    if !supported(account) || !account.is_own(&m.from.email) {
        return Err(refuse("Tracking requires your own Microsoft 365 work or school account."));
    }
    if m.sign == Some(true) || m.sign_with.is_some() || m.encrypt_with.is_some() || m.encrypt == Some(true) || m.delivery_receipt || m.read_receipt {
        return Err(refuse("Tracking is unavailable with signed or encrypted mail or receipt requests."));
    }
    if m.body_size() > 4 * 1024 * 1024 || m.attachments.iter().fold(0u64, |n, a| n.saturating_add(a.size() as u64)) >= 3 * 1024 * 1024 {
        return Err(refuse("This message is too large for tracking. Reduce the attachments to less than 3 MiB or turn off Track opens."));
    }
    if m.attachments.iter().any(|a| a.is_calendar()) {
        return Err(refuse("Turn off Track opens to send a calendar attachment."));
    }
    if m.body.html.as_ref().is_some_and(|html| html.to_ascii_lowercase().contains(mailcraft_model::pictures::TRACKING_IMAGE_BASE)) {
        return Err(refuse("Remove the previous tracking image before tracking this message."));
    }
    let tracker = s.open_tracker.as_ref().filter(|t| t.paired()).ok_or_else(|| refuse("Pair this computer in Open tracking first."))?;
    let mut recipients = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for address in m.to.iter().chain(&m.cc).chain(&m.bcc) {
        let email = mailbox_address(&address.email).ok_or_else(|| refuse("Check each recipient address before tracking."))?.to_ascii_lowercase();
        if seen.insert(email.clone()) {
            recipients.push(Recipient { address: email, ..Default::default() });
        }
    }
    if m.to.is_empty() || recipients.len() > MAX_RECIPIENTS || [m.to.len(), m.cc.len(), m.bcc.len()].into_iter().any(|n| n > 500) {
        return Err(refuse("Tracking needs a To address and supports up to 20 different recipients."));
    }
    if m.reply_to.iter().any(|a| seen.contains(&a.email.trim().to_ascii_lowercase())) {
        return Err(refuse("Remove recipient addresses from Reply-To before using Track opens."));
    }
    let original = m.answers.as_ref().and_then(|answer| {
        let item = s.mailbox.message(answer.message)?;
        (item.account == account.id
            && !item.message_id.is_empty()
            && item.message_id.len() <= 512
            && item.message_id == answer.message_id
            && !item.from.email.is_empty()
            && item.from.email.len() <= 254)
            .then_some(item)
    });
    let entry = Entry {
        sender: account.email.clone(),
        subject: m.subject.chars().take(250).collect(),
        created: s.now(),
        recipients,
        shared: true,
        source_id: original.map(|item| item.message_id.clone()).unwrap_or_default(),
        source_from: original.map(|item| item.from.email.clone()).unwrap_or_default(),
        ..Default::default()
    };
    let addresses: Vec<_> = entry.recipients.iter().map(|r| r.address.clone()).collect();
    let (urls, report) = tracker.prepare(entry).map_err(crate::cmd::fail)?;
    if urls.len() != 1 || report.is_empty() {
        return Err(refuse("The tracking service did not prepare all recipients."));
    }
    let url = urls.into_iter().next().ok_or_else(|| refuse("Missing tracking image."))?;
    m.open_tracking = addresses.into_iter().map(|email| (email, url.clone())).collect();
    m.open_tracking_box = report;
    Ok(())
}

#[cfg(test)]
#[path = "tracking_tests.rs"]
mod tests;
