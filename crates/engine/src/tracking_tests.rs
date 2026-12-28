// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The owner's explicit choice applies to one send. Nothing here makes a network request.

use std::sync::{Arc, Mutex};

use mailcraft_model::digital_signature::SignatureFormat;
use mailcraft_model::signing::SigningKey;
use mailcraft_model::{AccountKind, Address, Directory, FolderKind, Mailbox, Message, OAuth};
use serde_json::json;

use super::{Answer, Entry, MAX_RECIPIENTS, ORIGIN, Tracker, prepare};
use crate::{Session, agent, cmd::graph_send};

const NOW: i64 = 1_800_000_000;
const OWNER: &str = "owner@example.org";
const TRACK: &str = "compose.trackOpens";

#[derive(Default)]
struct Mock {
    entries: Mutex<Vec<Entry>>,
    unpaired: bool,
    incomplete: bool,
}

fn image(i: usize) -> String {
    format!("{ORIGIN}/p/{i:032x}/{i:064x}.gif")
}

impl Tracker for Mock {
    fn paired(&self) -> bool {
        !self.unpaired
    }

    fn pair(&self, _: String) -> Answer {
        panic!("composing must not initiate pairing")
    }

    fn refresh(&self) -> Answer {
        panic!("composing must not fetch a report")
    }

    fn prepare(&self, entry: Entry) -> Result<(Vec<String>, String), String> {
        let count = usize::from(!self.incomplete);
        self.entries.lock().unwrap().push(entry);
        Ok(((1..=count).map(image).collect(), "encrypted".into()))
    }
}

fn writing() -> (Session, Arc<Mock>) {
    let mut mb = Mailbox::with_local_account("Owner", OWNER);
    let account = &mut mb.accounts[0];
    account.kind = AccountKind::Microsoft;
    account.oauth = Some(OAuth { directory: Directory::Organisation, ..Default::default() });
    let mut s = Session::at(mb, NOW, 0);
    let mock = Arc::new(Mock::default());
    s.open_tracker = Some(mock.clone());
    s.prefs.open_tracking = true;
    s.run("mail.new", &json!({"to": "Ada@example.org", "subject": "Meeting", "body": "Private text"})).unwrap();
    (s, mock)
}

#[test]
fn one_tracked_outbox_message_has_distinct_recipients_and_no_receipt_requests() {
    let (mut s, mock) = writing();
    s.run("compose.set", &json!({"cc": "Bob@example.org", "bcc": "ada@example.org; Kit@example.org"})).unwrap();
    assert!(s.run("compose.readReceipt", &json!({"value": true})).is_err());
    assert_eq!(s.run(TRACK, &json!({"value": true})).unwrap()["trackOpens"], true);
    assert!(mock.entries.lock().unwrap().is_empty());
    let result = s.run("compose.send", &json!({"confirmed": true})).unwrap();
    assert_eq!(result["queued"], true);
    let account = s.mailbox.accounts[0].id;
    let outbox = s.mailbox.folder_of_kind(account, FolderKind::Outbox).unwrap();
    assert_eq!(s.mailbox.messages_in(outbox).count(), 1);
    let m = s.mailbox.messages_in(outbox).next().unwrap();
    assert_eq!(result["id"], m.id);
    let emails = ["ada@example.org", "bob@example.org", "kit@example.org"];
    let entries = mock.entries.lock().unwrap();
    assert_eq!(entries.len(), 1);
    let entry = &entries[0];
    assert_eq!((entry.sender.as_str(), entry.subject.as_str(), entry.created), (OWNER, "Meeting", NOW));
    assert_eq!(entry.recipients.iter().map(|r| r.address.as_str()).collect::<Vec<_>>(), emails);
    assert!(entry.shared);
    drop(entries);
    assert_eq!(m.open_tracking, emails.iter().map(|address| (address.to_string(), image(1))).collect::<Vec<_>>());
    assert!(!m.read_receipt && !m.delivery_receipt);
    let bytes = mailcraft_mime_model::write_to_send(m, &Default::default());
    let text = String::from_utf8_lossy(&bytes).to_ascii_lowercase();
    for private in ["disposition-notification-to:", "return-receipt-to:", ORIGIN, "kit@example.org"] {
        assert!(!text.contains(private), "ordinary MIME leaked {private}");
    }
    let jobs = graph_send::sends(&s, account);
    assert_eq!(jobs.len(), 1);
    assert!(jobs[0].draft.is_none());
    assert_eq!(jobs[0].mime.as_ref().unwrap().open_tracking, m.open_tracking);
}

#[test]
fn tracking_is_owner_only_and_never_restored_from_a_draft() {
    let (mut s, mock) = writing();
    assert_eq!(agent::access(TRACK), Some(agent::Access::Never));
    assert_eq!(agent::access("ui.openTracking"), Some(agent::Access::Never));
    s.agent = Some(Vec::new());
    assert!(s.run(TRACK, &json!({"value": true})).is_err());
    s.agent = None;
    assert!(!s.compose.as_ref().unwrap().track_opens);
    for bad in [json!({"value": "yes"}), json!({"value": true, "url": "elsewhere"})] {
        assert!(s.run(TRACK, &bad).is_err());
    }
    assert_eq!(s.run(TRACK, &json!({})).unwrap()["trackOpens"], true);
    assert_eq!(s.run(TRACK, &json!({})).unwrap()["trackOpens"], false);
    s.run(TRACK, &json!({"value": true})).unwrap();
    assert!(serde_json::to_value(&s.compose).unwrap().get("trackOpens").is_none());
    s.run("compose.saveDraft", &json!({})).unwrap();
    let draft = s.compose.as_ref().unwrap().draft.unwrap();
    assert!(s.mailbox.message(draft).unwrap().open_tracking.is_empty());
    s.run("compose.close", &json!({})).unwrap();
    s.run("mail.editDraft", &json!({"id": draft})).unwrap();
    assert!(!s.compose.as_ref().unwrap().track_opens);
    let sent = s.run("compose.send", &json!({"confirmed": true})).unwrap()["id"].as_u64().unwrap();
    assert!(s.mailbox.message(sent).unwrap().open_tracking.is_empty());
    assert!(mock.entries.lock().unwrap().is_empty());
}

#[test]
fn unsupported_accounts_and_unpaired_devices_cannot_enable_tracking() {
    let (mut s, mock) = writing();
    for kind in [AccountKind::Local, AccountKind::Imap, AccountKind::Exchange, AccountKind::Jmap] {
        s.mailbox.accounts[0].kind = kind;
        assert!(s.run(TRACK, &json!({"value": true})).is_err(), "{kind:?}");
    }
    s.mailbox.accounts[0].kind = AccountKind::Microsoft;
    s.mailbox.accounts[0].shared_of = Some(42);
    assert!(s.run(TRACK, &json!({"value": true})).is_err());
    s.mailbox.accounts[0].shared_of = None;
    s.mailbox.accounts[0].oauth.as_mut().unwrap().directory = Directory::Personal;
    assert!(s.run(TRACK, &json!({"value": true})).is_err());
    s.mailbox.accounts[0].oauth.as_mut().unwrap().directory = Directory::Organisation;
    s.open_tracker = Some(Arc::new(Mock { unpaired: true, ..Default::default() }));
    assert!(s.run(TRACK, &json!({"value": true})).is_err());
    s.open_tracker = None;
    assert!(s.run(TRACK, &json!({"value": true})).is_err());
    assert!(!s.compose.as_ref().unwrap().track_opens);
    assert!(mock.entries.lock().unwrap().is_empty());
}

#[test]
fn refusal_or_an_incomplete_report_keeps_the_compose_window_and_queues_nothing() {
    let (mut s, mock) = writing();
    s.run(TRACK, &json!({"value": true})).unwrap();
    s.mailbox.accounts[0].kind = AccountKind::Imap;
    assert!(s.run("compose.send", &json!({"confirmed": true})).is_err());
    s.mailbox.accounts[0].kind = AccountKind::Microsoft;
    s.run("compose.deliveryReceipt", &json!({"value": true})).unwrap();
    assert!(s.run("compose.send", &json!({"confirmed": true})).is_err());
    assert!(mock.entries.lock().unwrap().is_empty());
    s.run("compose.deliveryReceipt", &json!({"value": false})).unwrap();
    s.open_tracker = None;
    assert!(s.run("compose.send", &json!({"confirmed": true})).is_err());
    let tracker = Arc::new(Mock { incomplete: true, ..Default::default() });
    s.open_tracker = Some(tracker.clone());
    assert!(s.run("compose.send", &json!({"confirmed": true})).is_err());
    assert_eq!(tracker.entries.lock().unwrap().len(), 1);
    assert!(s.compose.as_ref().unwrap().track_opens);
    assert!(s.mailbox.messages.is_empty());
}

#[test]
fn unsafe_or_excess_recipient_lists_and_protected_mail_never_reach_the_tracker() {
    let (s, mock) = writing();
    let account = &s.mailbox.accounts[0];
    let base = Message { from: Address::new("", OWNER), to: vec![Address::new("", "ada@example.org")], ..Default::default() };
    let many = (0..=MAX_RECIPIENTS).map(|i| Address::new("", format!("r{i}@example.org"))).collect();
    let key = SigningKey::new(SignatureFormat::Smime, &"ab".repeat(32), "Test").unwrap();
    for mut m in [
        Message { from: Address::new("", "other@example.org"), ..base.clone() },
        Message { to: Vec::new(), bcc: base.to.clone(), ..base.clone() },
        Message { to: many, ..base.clone() },
        Message { cc: vec![Address::new("", "invalid")], ..base.clone() },
        Message { reply_to: base.to.clone(), ..base.clone() },
        Message { read_receipt: true, ..base.clone() },
        Message { sign_with: Some(key), ..base.clone() },
        Message { encrypt: Some(true), ..base },
    ] {
        assert!(prepare(&s, account, &mut m).is_err());
        assert!(m.open_tracking.is_empty());
    }
    assert!(mock.entries.lock().unwrap().is_empty());
}

#[test]
fn automatic_tracking_covers_new_reply_reply_all_and_forward_and_respects_opt_out() {
    let (mut s, tracker) = writing();
    let account = s.mailbox.accounts[0].id;
    let inbox = s.mailbox.folder_of_kind(account, FolderKind::Inbox).unwrap();
    let id = s
        .mailbox
        .add_message(Message {
            account,
            folder: inbox,
            from: Address::new("Ada", "ada@example.org"),
            to: vec![Address::new("", OWNER), Address::new("", "bea@example.org")],
            subject: "Testing".into(),
            message_id: "origin@example.org".into(),
            ..Default::default()
        })
        .unwrap();
    assert!(!s.compose.as_ref().unwrap().track_opens);
    s.prefs.track_by_default = true;
    for command in ["mail.new", "mail.reply", "mail.replyAll", "mail.forward"] {
        let params = if command == "mail.new" { json!({"account":account}) } else { json!({"id":id}) };
        s.run(command, &params).unwrap();
        assert!(s.compose.as_ref().unwrap().track_opens, "{command}");
        s.run(TRACK, &json!({"value":false})).unwrap();
        assert!(!s.compose.as_ref().unwrap().track_opens);
    }
    s.run("mail.replyAll", &json!({"id":id})).unwrap();
    s.run("compose.set", &json!({"body":"Thanks"})).unwrap();
    s.run("compose.send", &json!({"confirmed":true})).unwrap();
    let reports = tracker.entries.lock().unwrap();
    assert_eq!(reports[0].source_id, "origin@example.org");
    assert_eq!(reports[0].source_from, "ada@example.org");
    assert_eq!(reports[0].recipients.len(), 2);
    assert!(reports[0].shared);
    s.prefs.open_tracking = false;
    s.run("mail.new", &json!({"account":account})).unwrap();
    assert!(!s.compose.as_ref().unwrap().track_opens);
    assert!(s.run(TRACK, &json!({"value":true})).is_err());
    assert!(graph_send::sends(&s, account).is_empty());
    s.prefs.open_tracking = true;
    s.scripted = true;
    s.run("mail.new", &json!({"account":account})).unwrap();
    assert!(!s.compose.as_ref().unwrap().track_opens);
}
