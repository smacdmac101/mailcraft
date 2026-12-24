// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The same paths as the Send button, a returned MIME copy and a received MDN.

use mailcraft_mime_model::{WriteOptions, parse, write};
use mailcraft_model::sync::{GraphFetchResult, GraphFetched, ImapFetchKey, ServerMessage};
use mailcraft_model::{Account, AccountKind, Address, FolderKind, Id, Mailbox, Message};
use serde_json::{Value, json};

use crate::Session;

fn sent(ask: bool) -> (Session, Id) {
    let mut s = Session::at(Mailbox::with_local_account("Owner", "owner@example.org"), 1_791_993_600, 0);
    s.run("mail.new", &json!({})).unwrap();
    s.run(
        "compose.set",
        &json!({"to": "Ada <ada@example.org>", "cc": "beau@example.org", "bcc": "cam@example.org", "subject": "Test", "body": "Hello"}),
    )
    .unwrap();
    if ask {
        s.run("compose.readReceipt", &json!({"value": true})).unwrap();
    }
    let id = s.run("compose.send", &json!({})).unwrap()["id"].as_u64().unwrap();
    let m = s.mailbox.message(id).unwrap();
    assert_eq!(m.read_receipt, ask);
    let raw = write(m, &WriteOptions::default());
    let wire = String::from_utf8_lossy(&raw);
    let expected_id = format!("Message-ID: <{}>", m.message_id);
    assert!(wire.lines().any(|line| line == expected_id));
    assert!(!wire.contains("cam@example.org"));
    let delivered = parse(&raw);
    assert_eq!(delivered.message_id, m.message_id);
    assert_eq!(delivered.to, m.to);
    assert_eq!(delivered.cc, m.cc);
    assert!(delivered.bcc.is_empty());
    (s, id)
}

fn raw_notification(original: &str, sender: &str) -> String {
    format!(
        "From: Report <{sender}>\r\nTo: owner@example.org\r\n\
        Content-Type: multipart/report; report-type=disposition-notification; boundary=mdn\r\n\
        \r\n--mdn\r\nContent-Type: text/plain\r\n\r\nDisplayed\r\n\
        --mdn\r\nContent-Type: message/disposition-notification\r\n\r\n\
        Final-Recipient: rfc822; {sender}\r\nOriginal-Message-ID: <{original}>\r\n\
        Disposition: manual-action/MDN-sent-manually; displayed\r\n--mdn--\r\n"
    )
}

fn notification(original: &str, sender: &str) -> Message {
    let m = parse(raw_notification(original, sender).as_bytes());
    assert_eq!(m.displayed_message_id.as_deref(), Some(original));
    m
}

fn report(s: &mut Session, id: Id) -> Value {
    s.run("mail.readReceipts", &json!({"id": id})).unwrap()
}

#[test]
fn a_real_stub_fetch_binds_the_report_to_the_mime_addresses_and_replacement_clears_it() {
    for kind in [AccountKind::Microsoft, AccountKind::Imap] {
        let (mut s, id) = sent(true);
        let original = s.mailbox.message(id).unwrap().message_id.clone();
        let account = s.mailbox.message(id).unwrap().account;
        s.mailbox.account_mut(account).unwrap().kind = kind;
        let folder = s.mailbox.inbox().unwrap();
        let mut stub = Message { folder, unfetched: true, ..Default::default() };
        let (command, key) = if kind == AccountKind::Imap {
            let f = s.mailbox.folder_mut(folder).unwrap();
            (f.remote, f.uid_validity) = ("INBOX".into(), 7);
            stub.uid = 1;
            ("sync.applyImapFetch", ImapFetchKey { remote: "INBOX".into(), uid_validity: 7, uid: 1 }.write())
        } else {
            stub.server = Some(ServerMessage { id: "AAkA1".into(), folder: "F".into(), ..Default::default() });
            ("sync.applyGraphFetch", "AAkA1".into())
        };
        let receipt = s.mailbox.add_message(stub).unwrap();
        let mime = raw_notification(&original, "ada@example.org");
        // When MIME omits To, the listing's To stays on the message. A claim
        // cannot borrow it, or survive an ordinary message replacing a report.
        for (raw, shown) in [
            (mime.clone(), true),
            (mime.replace("To: owner@example.org\r\n", ""), false),
            (mime, true),
            ("From: Ada <ada@example.org>\r\nTo: owner@example.org\r\n\r\nHello".into(), false),
        ] {
            s.mailbox.message_mut(receipt).unwrap().unfetched = true;
            let fetched = vec![GraphFetched { id: key.clone(), mime: raw.into_bytes() }];
            let result = GraphFetchResult { account, email: "owner@example.org".into(), fetched, ..Default::default() };
            s.run(command, &json!({"result": result})).unwrap();
            let m = s.mailbox.message(receipt).unwrap();
            assert!(!m.unfetched, "{command}");
            assert_eq!(m.displayed_message_id.is_some(), shown, "{command}");
            assert_eq!(report(&mut s, id)["recipients"][0]["displayed"], shown, "{command}");
        }
    }
}

#[test]
fn refetch_cannot_transfer_a_claim_to_a_different_stored_sender_or_recipient() {
    let (mut s, id) = sent(true);
    let original = s.mailbox.message(id).unwrap().message_id.clone();
    let mut m = notification(&original, "ada@example.org");
    m.folder = s.mailbox.inbox().unwrap();
    m.uid = 1;
    m.displayed_message_id = None;
    let receipt = s.mailbox.add_message(m).unwrap();
    let raw = raw_notification(&original, "ada@example.org");
    for (mime, shown) in [
        (raw.clone(), true),
        (raw.replace("ada@example.org", "cam@example.org"), false),
        (raw.clone(), true),
        (raw.replace("owner@example.org", "elsewhere@example.org"), false),
        (raw, true),
        ("From: ada@example.org\r\nTo: owner@example.org\r\n\r\nNo claim".into(), false),
    ] {
        super::imap_again::take_again(&mut s.mailbox, receipt, mailcraft_mime_model::parse_fetched(mime.as_bytes()));
        assert_eq!(report(&mut s, id)["recipients"][0]["displayed"], shown);
    }
}

#[test]
fn a_blind_copy_sent_separately_never_counts_the_visible_copys_receipt() {
    let (mut s, id) = sent(true);
    let original = s.mailbox.message(id).unwrap().message_id.clone();
    s.mailbox.message_mut(id).unwrap().encrypt = Some(true);
    for who in ["ada@example.org", "cam@example.org"] {
        let mut m = notification(&original, who);
        m.folder = s.mailbox.inbox().unwrap();
        s.mailbox.add_message(m).unwrap();
    }
    let result = report(&mut s, id);
    assert_eq!(result["incomplete"], true);
    assert_eq!(result["recipients"][0]["displayed"], true);
    assert_eq!(result["recipients"][2], json!({"address":"cam@example.org", "displayed":false, "unknown":true}));
}

#[test]
fn a_scan_limit_never_hides_an_ambiguous_sent_identifier() {
    let (mut s, id) = sent(true);
    let original = s.mailbox.message(id).unwrap().message_id.clone();
    let mut duplicate = s.mailbox.message(id).unwrap().clone();
    duplicate.id = 0;
    s.mailbox.add_message(duplicate).unwrap();
    for _ in 0..2 {
        let mut m = notification(&original, "ada@example.org");
        m.folder = s.mailbox.inbox().unwrap();
        s.mailbox.add_message(m).unwrap();
    }
    let capped = super::mail_receipts::report_with_limits(&s, id, 2, 1).unwrap();
    assert_eq!(capped["incomplete"], true);
    assert_eq!(capped["recipients"][0]["unknown"], true);
    assert_eq!(capped["recipients"][0]["displayed"], false);
    assert!(super::mail_receipts::report_with_limits(&s, id, 10, 1).is_err());
}

#[test]
fn sent_to_cc_and_bcc_match_only_their_own_reports_without_sending_or_marking_read() {
    let (mut s, id) = sent(true);
    let original = s.mailbox.message(id).unwrap().message_id.clone();
    let inbox = s.mailbox.inbox().unwrap();
    s.mailbox.message_mut(id).unwrap().cc.push(Address::new("", "ADA@example.org"));
    for address in ["ADA@example.org", "ada@example.org", "cam@example.org", "stranger@example.org"] {
        let mut receipt = notification(&original, address);
        receipt.folder = inbox;
        s.mailbox.add_message(receipt).unwrap();
    }
    let expect = json!({"id": id, "incomplete": false, "recipients": [
        {"address": "ada@example.org", "displayed": true},
        {"address": "beau@example.org", "displayed": false},
        {"address": "cam@example.org", "displayed": true}
    ]});
    let before = s.mailbox.clone();
    assert_eq!(crate::agent::classify(&s, "mail.readReceipts", &json!({"id": id})), crate::agent::Access::Never);
    assert_eq!(report(&mut s, id), expect);
    assert_eq!(s.mailbox, before);
    s.run("folder.select", &json!({"kind": "sent"})).unwrap();
    s.run("mail.select", &json!({"id": id})).unwrap();
    assert_eq!(s.run("mail.readReceipts", &json!({})).unwrap(), expect);
    let saved = crate::io::write_mailbox(&s.mailbox).unwrap();
    let mut reopened = Session::new(crate::io::read_mailbox(&saved).unwrap());
    assert_eq!(report(&mut reopened, id), expect);
}

#[test]
fn no_match_from_another_account_folder_message_or_addressee() {
    let (mut s, id) = sent(true);
    let original = s.mailbox.message(id).unwrap().message_id.clone();
    let inbox = s.mailbox.inbox().unwrap();
    let account = s.mailbox.message(id).unwrap().account;
    let other = s.mailbox.add_account(Account { email: "other@example.org".into(), ..Default::default() });
    let mut receipt = notification(&original, "ada@example.org");
    for (a, kind) in [(other, FolderKind::Inbox), (account, FolderKind::Deleted), (account, FolderKind::Junk), (account, FolderKind::Drafts)] {
        receipt.folder = s.mailbox.folder_of_kind(a, kind).unwrap();
        s.mailbox.add_message(receipt.clone()).unwrap();
    }
    receipt.folder = inbox;
    receipt.to = vec![Address::new("", "other@example.org")];
    s.mailbox.add_message(receipt).unwrap();
    let mut wrong = notification("wrong@example.org", "ada@example.org");
    wrong.folder = inbox;
    let incoming = s.mailbox.add_message(wrong).unwrap();
    assert!(s.run("mail.readReceipts", &json!({"id": incoming})).is_err());
    let result = report(&mut s, id);
    assert!(result["recipients"].as_array().unwrap().iter().all(|row| row["displayed"] == false));
}

#[test]
fn only_a_requested_sent_copy_can_be_checked_and_legacy_messages_still_load() {
    let (mut s, id) = sent(false);
    let original = s.mailbox.message(id).unwrap();
    let saved = serde_json::to_value(original).unwrap();
    assert!(saved.get("displayedMessageId").is_none());
    assert!(serde_json::from_value::<Message>(saved).unwrap().displayed_message_id.is_none());
    assert!(!s.can_show_read_receipts(original));
    assert!(s.run("mail.readReceipts", &json!({"id": id})).is_err());
    let (mut s, id) = sent(true);
    let m = s.mailbox.message(id).unwrap();
    let mut copy = parse(&write(m, &WriteOptions::default()));
    copy.folder = m.folder;
    copy.account = m.account;
    assert!(!copy.read_receipt && s.can_show_read_receipts(&copy));
    copy.headers.push(("Disposition-Notification-To".into(), "elsewhere@example.org".into()));
    assert!(!s.can_show_read_receipts(&copy));
    for bad in [json!({"id": null}), json!({"id": 0}), json!({"id": "1"}), json!({"id": id, "account": 1}), json!({"ids": [id]})] {
        assert!(s.run("mail.readReceipts", &bad).is_err());
    }
    s.mailbox.message_mut(id).unwrap().headers_cut = true;
    assert_eq!(report(&mut s, id)["incomplete"], true);
    let mut duplicate = s.mailbox.message(id).unwrap().clone();
    duplicate.id = 0;
    s.mailbox.add_message(duplicate).unwrap();
    assert!(s.run("mail.readReceipts", &json!({"id": id})).is_err());
}
