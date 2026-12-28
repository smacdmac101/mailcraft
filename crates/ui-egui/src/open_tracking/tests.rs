// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Synthetic tracker and mailbox only. No network, real credentials or mail.

use std::sync::Mutex;
use std::sync::mpsc::{Sender, channel};

use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use mailcraft_engine::tracking::Recipient;
use mailcraft_model::AccountKind;

use super::*;

const NOW: i64 = 1_791_993_600;
const SENDER: &str = "studio@example.org";

struct Fake {
    paired: bool,
    next: Mutex<Option<Answer>>,
}

impl Tracker for Fake {
    fn paired(&self) -> bool {
        self.paired
    }

    fn pair(&self, code: String) -> Answer {
        assert!(!self.paired && valid_key(&code));
        self.next.lock().unwrap().take().unwrap()
    }

    fn refresh(&self) -> Answer {
        assert!(self.paired);
        self.next.lock().unwrap().take().unwrap()
    }

    fn prepare(&self, _: Entry) -> Result<(Vec<String>, String), String> {
        panic!("opening the report must not send mail")
    }
}

type Report = Harness<'static, MailApp>;

fn report(paired: bool) -> (Report, Sender<Result<Snapshot, String>>) {
    let (tx, rx) = channel();
    let mut mailbox = mailcraft_engine::sample::mailbox(NOW, 0);
    let account = mailbox.accounts.first_mut().unwrap();
    account.kind = AccountKind::Microsoft;
    account.email = SENDER.into();
    let mut session = Session::at(mailbox, NOW, 0);
    session.prefs.open_tracking = true;
    session.open_tracker = Some(Arc::new(Fake { paired, next: Mutex::new(Some(rx)) }));
    let app = MailApp::new(session, crate::Services::default());
    let mut h = Harness::builder()
        .with_accessibility_check(false)
        .allow_missing_glyphs()
        .with_size(egui::vec2(1024.0, 800.0))
        .build_ui_state(|ui, app: &mut MailApp| show(app, ui.ctx()), app);
    crate::theme::install_fonts(&h.ctx);
    open(h.state_mut());
    h.run_steps(3);
    (h, tx)
}

#[test]
fn tracked_reports_keep_only_this_sender_and_show_loads_separately() {
    let (mut h, tx) = report(true);
    let entry = Entry {
        sender: SENDER.to_ascii_uppercase(),
        subject: "Site visit".into(),
        created: NOW,
        recipients: vec![
            Recipient { address: "ada@example.org".into(), loads: 2, first: NOW + 60, last: NOW + 240 },
            Recipient { address: "bea@example.org".into(), ..Default::default() },
        ],
        ..Default::default()
    };
    let other = Entry { sender: format!("{SENDER}.example"), subject: "Other account".into(), ..Default::default() };
    let earlier = Entry { sender: SENDER.into(), created: NOW - 3600, subject: "Earlier".into(), ..Default::default() };
    tx.send(Ok(Snapshot { entries: vec![other, earlier, entry], synced: true, pending: 0 })).unwrap();
    h.run_steps(4);
    let w = h.state().tracking_window.as_ref().unwrap();
    assert_eq!(w.entries.len(), 2);
    assert_eq!(w.entries.first().unwrap().subject, "Site visit");
    for label in ["ada@example.org", "bea@example.org", "2 image loads", "No image loaded"] {
        assert!(h.query_by_label(label).is_some(), "missing {label}");
    }
    for when in [NOW + 60, NOW + 240] {
        let stamp = date(&h.state().session, w.account.as_ref().unwrap().0, when);
        assert!(h.query_by_label_contains(&stamp).is_some());
    }
    assert!(h.query_by_label_contains("Other account").is_none());
    assert!(!h.get_by_label("Pair another PC").accesskit_node().is_disabled());
    h.state_mut().headless_shots = true;
    h.run_steps(2);
    assert!(h.get_by_label("Pair another PC").accesskit_node().is_disabled());
    h.state_mut().headless_shots = false;
    h.run_steps(2);
    // The title bar also has its own close control. Exercise the footer button.
    h.get_by_label("Close report").scroll_to_me();
    h.run_steps(4);
    h.get_by_label("Close report").click();
    h.run_steps(3);
    assert!(h.state().tracking_window.is_none());
}

#[test]
fn an_in_flight_report_is_dropped_on_mailbox_replacement() {
    let (mut h, tx) = report(true);
    assert!(h.state().tracking_window.as_ref().unwrap().waiting.is_some());
    h.state_mut().session.path = Some("another.mailcraft".into());
    h.run_steps(2);
    assert!(h.state().tracking_window.is_none());
    assert!(tx.send(Ok(Snapshot::default())).is_err());
}

#[test]
fn pairing_is_masked_empty_on_open_and_cleared_on_submit_even_when_it_fails() {
    let (mut h, tx) = report(false);
    assert!(h.state().tracking_window.as_ref().unwrap().key.is_empty());
    h.get_by_label("Pair with another PC").click();
    h.run_steps(3);
    assert_eq!(h.query_all_by_role(egui::accesskit::Role::PasswordInput).count(), 1);
    assert!(!valid_key(&"a".repeat(63)) && !valid_key(&"z".repeat(64)) && !valid_key(&"f".repeat(65)));
    h.state_mut().tracking_window.as_mut().unwrap().key.push_str(&"aB09".repeat(16));
    h.run_steps(2);
    h.get_by_label("Pair this computer").click();
    h.run_steps(3);
    assert!(h.state().tracking_window.as_ref().unwrap().key.is_empty());
    tx.send(Err("sensitive service detail".into())).unwrap();
    h.run_steps(3);
    assert!(h.query_by_label_contains("sensitive service detail").is_none());
    assert!(h.state().tracking_window.as_ref().unwrap().failed);
}

#[test]
fn checks_share_one_request_and_match_only_the_correct_sent_and_inbox_items() {
    use mailcraft_model::{Address, FolderKind, Message};
    let (mut h, _) = report(false);
    let app = h.state_mut();
    app.tracking_window = None;
    let account = app.session.mailbox.accounts[0].id;
    let (tx, rx) = channel();
    app.session.open_tracker = Some(Arc::new(Fake { paired: true, next: Mutex::new(Some(rx)) }));
    app.session.prefs.offline = true;
    checked_mail(app, account);
    assert!(app.tracking_history.is_none());
    app.session.prefs.offline = false;
    checked_mail(app, account);
    checked_mail(app, account);
    let entry = Entry {
        source_id: "source@example.org".into(),
        source_from: "ada@example.org".into(),
        image_id: "a".repeat(32),
        sender: SENDER.into(),
        subject: "Site visit".into(),
        shared: true,
        ..Default::default()
    };
    tx.send(Ok(Snapshot { entries: vec![entry], synced: true, pending: 0 })).unwrap();
    poll_history(app, &egui::Context::default());
    let mut m = Message {
        account,
        folder: app.session.mailbox.folder_of_kind(account, FolderKind::Sent).unwrap(),
        from: Address::new("", SENDER),
        subject: "Site visit".into(),
        ..Default::default()
    };
    assert!(!has_report(app, &m));
    m.headers.push(("X-MailCraft-Tracking".into(), "a".repeat(32)));
    assert!(has_report(app, &m));
    m.folder = app.session.mailbox.folder_of_kind(account, FolderKind::Inbox).unwrap();
    m.from = Address::new("", "ada@example.org");
    assert!(!has_report(app, &m));
    m.message_id = "source@example.org".into();
    assert!(has_report(app, &m));
    m.from.email = "bea@example.org".into();
    assert!(!has_report(app, &m));
    owner(app, &serde_json::json!({"enabled":false,"automatic":true})).unwrap();
    assert!(!app.session.prefs.track_by_default && app.tracking_history.is_none());
}
