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
    pub sender: String,
    pub subject: String,
    pub created: i64,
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
    /// Return opaque image URLs in recipient order and an encrypted report.
    fn prepare(&self, entry: Entry) -> Result<(Vec<String>, String), String>;
}

pub fn supported(account: &Account) -> bool {
    account.kind == AccountKind::Microsoft && !account.is_shared() && !sends_by_smtp(account)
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
    if m.to.is_empty() || recipients.len() > MAX_RECIPIENTS {
        return Err(refuse("Tracking needs a To address and supports up to 20 different recipients."));
    }
    if m.reply_to.iter().any(|a| seen.contains(&a.email.trim().to_ascii_lowercase())) {
        return Err(refuse("Remove recipient addresses from Reply-To before using Track opens."));
    }
    let entry = Entry { sender: account.email.clone(), subject: m.subject.chars().take(250).collect(), created: s.now(), recipients };
    let addresses: Vec<_> = entry.recipients.iter().map(|r| r.address.clone()).collect();
    let (urls, report) = tracker.prepare(entry).map_err(crate::cmd::fail)?;
    if urls.len() != addresses.len() || report.is_empty() {
        return Err(refuse("The tracking service did not prepare all recipients."));
    }
    m.open_tracking = addresses.into_iter().zip(urls).collect();
    m.open_tracking_box = report;
    Ok(())
}

#[cfg(test)]
#[path = "tracking_tests.rs"]
mod tests;
