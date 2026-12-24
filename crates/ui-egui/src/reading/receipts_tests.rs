// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Reading a locally filed Sent message with and without the request. No transport is installed.

use egui_kittest::kittest::Queryable;
use mailcraft_engine::Session;
use mailcraft_model::{Address, Mailbox, Message};
use serde_json::json;

use super::tests::{select, window};
use crate::dialogs::Dialog;
use crate::{MailApp, Services};

fn sent(requested: bool) -> (MailApp, u64) {
    let mailbox = Mailbox::with_local_account("Avery Quinn", "avery@example.org");
    let mut app = MailApp::new(Session::at(mailbox, 1_791_993_600, 0), Services::default());
    app.autosave = false;
    app.execute("mail.new", json!({"to":"ada@example.org", "bcc":"kit@example.org", "subject":"Schedule", "body":"Friday at 10?"})).unwrap();
    app.execute("compose.readReceipt", json!({"value":requested})).unwrap();
    let id = app.execute("compose.send", json!({})).unwrap()["id"].as_u64().unwrap();
    app.execute("folder.select", json!({"kind":"sent"})).unwrap();
    (app, id)
}

#[test]
fn the_reading_pane_offers_a_report_only_when_requested() {
    let (app, id) = sent(false);
    let mut h = window(app, (1280.0, 800.0));
    select(&mut h, id);
    assert!(h.query_by_label("View read receipts").is_none());
    assert!(h.state_mut().run("mail.readReceipts", json!({"id":id})).is_err());
    assert!(h.state().dialog.is_none());
}

#[test]
fn the_owners_button_opens_a_snapshot_and_refresh_checks_again() {
    let (mut app, id) = sent(true);
    let answer = app.execute("mail.readReceipts", json!({"id":id})).unwrap();
    assert_eq!(answer["recipients"].as_array().unwrap().len(), 2);
    assert!(app.dialog.is_none(), "a programmatic command never opens the dialog");
    let mut h = window(app, (1280.0, 800.0));
    select(&mut h, id);
    h.query_by_label("View read receipts").unwrap().click();
    h.run_steps(4);
    assert!(matches!(h.state().dialog, Some(Dialog::ReadReceipts(_))));
    assert_eq!(h.query_all_by_label("No receipt found").count(), 2);
    assert!(h.query_by_label("kit@example.org").is_some());
    // A matching receipt arrives. Repainting alone must leave the snapshot untouched.
    let mailbox = &mut h.state_mut().session.mailbox;
    let original = mailbox.message(id).unwrap();
    let receipt = Message {
        folder: mailbox.inbox().unwrap(),
        account: original.account,
        from: Address::new("Ada", "ada@example.org"),
        to: vec![original.from.clone()],
        displayed_message_id: Some(original.message_id.clone().into()),
        ..Default::default()
    };
    mailbox.add_message(receipt).unwrap();
    h.run_steps(3);
    assert_eq!(h.query_all_by_label("No receipt found").count(), 2);
    h.query_by_label("Refresh").unwrap().click();
    h.run_steps(4);
    assert!(h.query_by_label("Display reported").is_some());
    assert_eq!(h.query_all_by_label("No receipt found").count(), 1);
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert!(h.state().dialog.is_none());
}

#[test]
fn a_partial_report_warns_that_something_may_be_missing() {
    let (mut app, id) = sent(true);
    app.session.mailbox.message_mut(id).unwrap().headers_cut = true;
    let mut h = window(app, (960.0, 600.0));
    select(&mut h, id);
    h.state_mut().run("mail.readReceipts", json!({})).unwrap();
    h.run_steps(3);
    assert!(h.query_by_label_contains("This report is incomplete").is_some());
    assert!(h.query_by_label("Refresh").is_some());
}

#[test]
fn an_unattributable_receipt_cannot_be_counted_as_a_display() {
    let (mut app, id) = sent(true);
    let report = serde_json::from_value(json!({
        "id": id, "incomplete": true,
        "recipients": [{"address": "kit@example.org", "displayed": true, "unknown": true}]
    }))
    .unwrap();
    app.set_dialog(Some(Dialog::ReadReceipts(Box::new(report))));
    let h = window(app, (960.0, 600.0));
    assert!(h.query_by_label("Unknown").is_some());
    assert!(h.query_by_label("Display reported by 0 of 1").is_some());
    assert!(h.query_by_label("Display reported").is_none());
}

#[test]
fn a_report_cannot_follow_the_same_id_into_another_mailbox() {
    let (mut app, id) = sent(true);
    app.run("mail.readReceipts", json!({"id":id})).unwrap();
    assert!(matches!(app.dialog, Some(Dialog::ReadReceipts(_))));
    app.session.replace_mailbox(app.session.mailbox.clone(), None);
    app.drop_secrets_if_replaced();
    assert!(app.dialog.is_none());
}
