// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Personal never requests or automatically answers read receipts, even with old drafts.

use mailcraft_mime_model::WriteOptions;
use mailcraft_time::{Date, DateTime};
use serde_json::{Value, json};

use crate::{Session, sample};

fn session() -> Session {
    let now = DateTime::new(Date::new(2026, 10, 14).unwrap(), 16, 0, 0).unwrap().to_timestamp(0);
    Session::at(sample::mailbox(now, 0), now, 0)
}

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.run(id, &params).unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

fn asked(s: &Session) -> bool {
    s.compose.as_ref().unwrap().read_receipt
}

fn written(s: &mut Session) {
    run(s, "mail.new", json!({}));
    run(s, "compose.set", json!({"to": "ada@example.org", "subject": "Tell me", "body": "Did this arrive?"}));
}

#[test]
fn only_an_explicit_clear_is_accepted() {
    let mut s = session();
    assert!(s.run("compose.readReceipt", &json!({"value": false})).is_err(), "nothing is being written");
    written(&mut s);
    assert!(!asked(&s));
    for wrong in [
        json!({}),
        json!({"value": null}),
        json!({"value": true}),
        json!({"value": "yes"}),
        json!({"value": 1}),
        json!({"value": false, "to": "x@example.org"}),
    ] {
        assert!(s.run("compose.readReceipt", &wrong).is_err(), "{wrong}");
        assert!(!asked(&s));
    }
    let c = s.compose.as_mut().unwrap();
    c.read_receipt = true;
    c.dirty = false;
    assert_eq!(run(&mut s, "compose.readReceipt", json!({"value": false}))["readReceipt"], false);
    assert!(!asked(&s) && s.compose.as_ref().unwrap().dirty);
}

#[test]
fn an_old_compose_flag_is_not_saved_restored_or_sent() {
    let mut s = session();
    written(&mut s);
    s.compose.as_mut().unwrap().read_receipt = true;
    let mut saved = serde_json::to_value(&s.compose).unwrap();
    assert!(saved.get("readReceipt").is_none());
    saved["readReceipt"] = json!(true);
    s.compose = serde_json::from_value(saved).unwrap();
    assert!(!asked(&s));
    s.compose.as_mut().unwrap().read_receipt = true;
    let id = run(&mut s, "compose.send", json!({}))["id"].as_u64().unwrap();
    let sent = s.loaded_message(id).unwrap();
    assert!(!sent.read_receipt);
    let mime = String::from_utf8(mailcraft_mime_model::write_to_send(&sent, &WriteOptions::default())).unwrap();
    assert!(!mime.to_ascii_lowercase().contains("disposition-notification-to:"), "{mime}");
}

#[test]
fn a_message_that_asks_for_none_carries_none() {
    let mut s = session();
    written(&mut s);
    let id = run(&mut s, "compose.send", json!({}))["id"].as_u64().unwrap();
    let sent = s.loaded_message(id).unwrap();
    assert!(!sent.read_receipt);
    let mime = String::from_utf8(mailcraft_mime_model::write(&sent, &WriteOptions::default())).unwrap();
    assert!(!mime.contains("Disposition-Notification-To"), "{mime}");
}

#[test]
fn a_draft_never_persists_or_restores_the_legacy_flag() {
    let mut s = session();
    written(&mut s);
    s.compose.as_mut().unwrap().read_receipt = true;
    run(&mut s, "compose.saveDraft", json!({}));
    let draft = s.compose.as_ref().unwrap().draft.unwrap();
    assert!(!s.loaded_message(draft).unwrap().read_receipt);
    run(&mut s, "compose.close", json!({}));
    s.mailbox.message_mut(draft).unwrap().read_receipt = true;
    run(&mut s, "mail.editDraft", json!({"id": draft}));
    assert!(!asked(&s));
    run(&mut s, "compose.set", json!({"subject": "Revised"}));
    run(&mut s, "compose.saveDraft", json!({}));
    assert!(!s.loaded_message(draft).unwrap().read_receipt);
}

#[test]
fn a_draft_from_a_server_does_not_restore_a_request_from_its_header() {
    let mut s = session();
    written(&mut s);
    run(&mut s, "compose.saveDraft", json!({}));
    let draft = s.compose.as_ref().unwrap().draft.unwrap();
    run(&mut s, "compose.close", json!({}));
    // As an IMAP server's Drafts gives it back: the request is one of its headers.
    s.mailbox.message_mut(draft).unwrap().headers.push(("Disposition-Notification-To".into(), "owner@example.org".into()));
    run(&mut s, "mail.editDraft", json!({"id": draft}));
    assert!(!asked(&s));
    let id = run(&mut s, "compose.send", json!({}))["id"].as_u64().unwrap();
    let sent = s.loaded_message(id).unwrap();
    assert!(!sent.read_receipt && !sent.has_header("Disposition-Notification-To"));
}

#[test]
fn a_request_in_mail_that_comes_in_is_never_taken_up() {
    let raw =
        b"From: Bea <bea@example.org>\r\nTo: owner@example.org\r\nSubject: Read me\r\nDisposition-Notification-To: bea@example.org\r\n\r\nHello\r\n";
    let m = mailcraft_mime_model::parse(raw);
    assert!(!m.read_receipt, "nothing is set by what a sender asks");
    // A reply to it doesn't ask for one either.
    let mut s = session();
    let id = s.mailbox.messages.values().find(|m| !m.draft).unwrap().id;
    s.mailbox.message_mut(id).unwrap().headers.push(("Disposition-Notification-To".into(), "bea@example.org".into()));
    let count = s.mailbox.messages.len();
    run(&mut s, "mail.reply", json!({"id": id}));
    assert!(!asked(&s));
    assert_eq!(s.mailbox.messages.len(), count, "no automatic response");
}

#[test]
fn an_agent_does_not_change_it_in_the_owners_message() {
    let mut s = session();
    written(&mut s);
    run(&mut s, "compose.type", json!({"text": " Yes?"}));
    assert!(s.compose.as_ref().unwrap().owner_changed);
    s.agent = Some(Vec::new());
    assert!(s.run("compose.readReceipt", &json!({"value": true})).unwrap_err().to_string().contains("disabled"));
    assert!(!asked(&s));
    // Even the one allowed change (clearing a legacy flag) cannot
    // edit a message being written by the owner.
    s.compose.as_mut().unwrap().read_receipt = true;
    let r = s.run("compose.readReceipt", &json!({"value": false}));
    s.agent = None;
    let e = r.expect_err("the owner's message").to_string();
    assert!(e.contains("the message the owner is writing"), "{e}");
    assert!(asked(&s));
}

#[test]
fn native_drafts_can_only_clear_a_read_receipt() {
    let mut m = mailcraft_model::Message {
        id: 7,
        draft: true,
        server_draft: Some(mailcraft_model::sync::ServerDraft { marker: "m".into(), ..Default::default() }),
        ..Default::default()
    };
    // A new draft that asks for none says nothing of it.
    assert_eq!(super::graph_drafts::draft_up(&m).unwrap().read_receipt, None);
    assert_eq!(super::graph_drafts::draft_up_whole(&m).unwrap().read_receipt, Some(false));
    m.read_receipt = true;
    assert_eq!(super::graph_drafts::draft_up(&m).unwrap().read_receipt, Some(false));
    assert_eq!(super::graph_drafts::draft_up_whole(&m).unwrap().read_receipt, Some(false));
    let was = mailcraft_model::sync::DraftState::of(&m);
    m.server_draft.as_mut().unwrap().synced = Some(was);
    m.read_receipt = false;
    assert_eq!(super::graph_drafts::draft_up(&m).unwrap().read_receipt, Some(false));
    let sd = m.server_draft.as_mut().unwrap();
    sd.synced = None;
    sd.saves = 2;
    assert_eq!(super::graph_drafts::draft_up(&m).unwrap().read_receipt, Some(false));
}
