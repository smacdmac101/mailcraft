// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! A local, on-demand view of voluntary RFC 8098 display reports. No additional
//! sends, requests, image loads, attachment reads or tracking identifiers.

use std::collections::HashSet;

use mailcraft_model::{Address, FolderKind, Id, Mailbox, Message, auth_results, mailbox_address};
use serde_json::{Value, json};

use super::fail;
use crate::{CmdResult, CommandSpec, Session, p};

const SELECT_SENT: &str = "select a sent message that requested a read receipt";
const MAX_MESSAGES: usize = 100_000;
const MAX_REPORTS: usize = 2_000;

// Keep a fetched claim bound to the envelope the MIME parser actually saw.
// Some providers retain listed addresses when merging a download, and an IMAP
// refetch only replaces names. Neither may transfer a claim to another sender.
pub(super) struct FetchedClaim {
    account: Id,
    from: String,
    to: String,
    original: Box<str>,
}

impl FetchedClaim {
    pub(super) fn take(mb: &Mailbox, account: Id, read: &mut Message) -> Option<Self> {
        let original = read.displayed_message_id.take()?;
        let [to] = read.to.as_slice() else { return None };
        if read.headers_cut || !mb.account(account)?.is_own(&to.email) || original.len() > 998 {
            return None;
        }
        Some(Self { account, from: mailbox_address(&read.from.email)?, to: mailbox_address(&to.email)?, original })
    }

    pub(super) fn for_message(self, m: &Message) -> Option<Box<str>> {
        let [to] = m.to.as_slice() else { return None };
        (m.account == self.account && self.from.eq_ignore_ascii_case(&m.from.email) && self.to.eq_ignore_ascii_case(&to.email))
            .then_some(self.original)
    }
}

pub(super) fn spec() -> CommandSpec {
    CommandSpec::new("mail.readReceipts", "Read Receipts", "Mail", report)
        .reads()
        .selection(|s| (!s.reading_message().is_some_and(|m| s.can_show_read_receipts(m))).then_some(SELECT_SENT))
        .params(r#"{"id"?: number} (default: selected message) — local display reports for a Sent message that requested a read receipt. Returns id, recipients (address and displayed) and incomplete. A sender's claim, never proof of reading. No receipt does not mean unread."#)
}

// A provider may return the sent copy as MIME, with only the request header
// left. Accept one such request addressed to the sender, never a third party.
fn asked_in_mime(m: &Message) -> bool {
    let mut requests = m.headers.iter().filter(|(name, _)| name.eq_ignore_ascii_case("Disposition-Notification-To"));
    let Some((_, value)) = requests.next() else { return false };
    if requests.next().is_some() || value.len() > 1024 || value.contains(['\r', '\n', '\0']) {
        return false;
    }
    matches!(Address::parse_list(value).as_slice(), [one] if one.same_mailbox(&m.from))
}

impl Session {
    /// Cheap enough for the reading pane. Receipt matching runs only when asked.
    pub fn can_show_read_receipts(&self, m: &Message) -> bool {
        !m.draft
            && !m.message_id.is_empty()
            && m.message_id.len() <= 998
            && self.mailbox.folder_of_kind(m.account, FolderKind::Sent) == Some(m.folder)
            && self.mailbox.account(m.account).is_some_and(|a| a.is_own(&m.from.email))
            && (m.read_receipt || asked_in_mime(m))
    }
}

fn report(s: &mut Session, v: &Value) -> CmdResult {
    p::only(v, &["id"])?;
    let id = p::id_strict(v, "id")?.or_else(|| s.reading()).ok_or_else(|| fail(SELECT_SENT))?;
    report_with_limits(s, id, MAX_MESSAGES, MAX_REPORTS)
}

pub(super) fn report_with_limits(s: &Session, id: Id, max_messages: usize, max_reports: usize) -> CmdResult {
    let sent = s.mailbox.message(id).filter(|m| s.can_show_read_receipts(m)).ok_or_else(|| fail(SELECT_SENT))?;
    let account = s.mailbox.account(sent.account);
    let mut incomplete = sent.headers_cut || sent.unfetched || sent.incomplete;
    let mut shown = HashSet::new();
    let mut reports = 0;
    // If the mailbox is too large to establish uniqueness of the Sent ID,
    // suppress all attribution. There is no index of original Message-IDs.
    let messages = &s.mailbox.messages;
    let ambiguous = messages.len() > max_messages;
    incomplete |= ambiguous;
    for m in messages.values().rev().take(if ambiguous { 0 } else { max_messages }) {
        if m.account != sent.account || m.draft {
            continue;
        }
        if m.folder == sent.folder && m.id != id && m.message_id == sent.message_id {
            return Err(fail("more than one sent message has this Message-ID"));
        }
        if m.displayed_message_id.as_deref() != Some(sent.message_id.as_str()) {
            continue;
        }
        reports += 1;
        if reports > max_reports {
            incomplete = true;
            // Still look for duplicate Sent identifiers, without doing more
            // authentication or recipient checks.
            continue;
        }
        if m.headers_cut || m.unfetched || m.incomplete || m.stale {
            incomplete = true;
            continue;
        }
        if !s
            .mailbox
            .folder(m.folder)
            .is_some_and(|f| f.account == sent.account && matches!(f.kind, FolderKind::Inbox | FolderKind::Archive | FolderKind::Custom))
            || !matches!(m.to.as_slice(), [only] if only.same_mailbox(&sent.from))
            || auth_results::failed_check(account, m).is_some()
        {
            continue;
        }
        if let Some(address) = mailbox_address(&m.from.email) {
            shown.insert(address.to_ascii_lowercase());
        }
    }
    // Never copy names, addresses or text from the receipt into the result.
    let mut seen = HashSet::new();
    let mut recipients = Vec::new();
    // An encrypted Bcc goes separately with a different Message-ID. Its exact
    // copy is not kept in Sent. Never infer its status from the visible copy.
    let split = sent.encrypt == Some(true)
        || sent.encrypt_with.is_some()
        || sent.sealed_draft
        || sent.parts_sealed
        || sent.original.is_some()
        || !sent.blind_copies.is_empty()
        || !sent.blind_sent.is_empty();
    let visible = sent.to.len().saturating_add(sent.cc.len());
    for (index, who) in sent.to.iter().chain(&sent.cc).chain(&sent.bcc).enumerate() {
        if index >= mailcraft_mime::MAX_RECIPIENTS {
            incomplete = true;
            break;
        }
        let Some(address) = mailbox_address(&who.email) else {
            incomplete = true;
            continue;
        };
        let key = address.to_ascii_lowercase();
        let unknown = ambiguous || (split && index >= visible);
        let displayed = !unknown && shown.contains(&key);
        if seen.insert(key) {
            let mut row = json!({"address": address, "displayed": displayed});
            if unknown {
                incomplete = true;
                row["unknown"] = json!(true);
            }
            recipients.push(row);
        }
    }
    Ok(json!({"id": id, "recipients": recipients, "incomplete": incomplete}))
}
