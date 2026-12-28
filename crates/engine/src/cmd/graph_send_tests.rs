// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! What a Microsoft account sends: only what the owner queued here (AU2-V2), and a saved draft
//! as the owner has it, every field and attachment (AU2-14). Invented people and servers.

use mailcraft_model::sync::{DraftState, FolderListing, GraphFolder, ServerDraft, ServerMessage};
use mailcraft_model::{Address, Attachment, FolderKind, Message, ServerFolder};
use serde_json::json;

use super::*;
use crate::cmd::graph_mail::{Taken, take_listing};

/// A session with a Microsoft account, its Outbox bound to the server's, as 0.8.0 left it; the
/// account and the Outbox.
fn setup() -> (Session, Id, Id) {
    let mut s = Session::empty();
    let account = s.run("account.add", &json!({"email": "owner@example.org", "kind": "microsoft"})).unwrap()["id"].as_u64().unwrap();
    let outbox = s.mailbox.folder_of_kind(account, FolderKind::Outbox).unwrap();
    s.mailbox.folder_mut(outbox).unwrap().server = Some(ServerFolder { id: "F-ou".into(), name: "Outbox".into(), ..Default::default() });
    (s, account, outbox)
}

fn queued(s: &mut Session, account: Id, outbox: Id, subject: &str, server: Option<ServerMessage>) -> Id {
    let m = Message {
        account,
        folder: outbox,
        subject: subject.into(),
        to: vec![Address::new("", "kit@example.net")],
        message_id: format!("{}@example.org", subject.to_lowercase()),
        server,
        ..Default::default()
    };
    s.mailbox.add_message(m).unwrap()
}

fn subjects(s: &Session, account: Id) -> Vec<String> {
    sends(s, account).iter().filter_map(|up| s.mailbox.message(up.message).map(|m| m.subject.clone())).collect()
}

/// What 0.8.0 downloaded from the server's Outbox into the queue it sends from.
fn delivered() -> Option<ServerMessage> {
    Some(ServerMessage { id: "M-9".into(), folder: "F-ou".into(), ..Default::default() })
}

#[test]
fn what_the_server_delivered_into_the_outbox_is_never_sent() {
    let (mut s, account, outbox) = setup();
    queued(&mut s, account, outbox, "Mine", None);
    let theirs = queued(&mut s, account, outbox, "Theirs", delivered());
    // A mailbox as 0.8.0 left it: both are in the Outbox, and only the owner's goes.
    assert_eq!(subjects(&s, account), ["Mine"]);
    assert_eq!(waiting(&s, account), 1);

    // The listing now has the server's Outbox as a folder like another: the bond is let go, what
    // the server delivered is forgotten here (it comes down into that folder), what the owner
    // queued stays and is sent.
    let listing = FolderListing {
        folders: vec![GraphFolder { id: "F-ou".into(), name: "Outbox".into(), kind: FolderKind::Custom, ..Default::default() }],
        complete: true,
    };
    take_listing(&mut s.mailbox, account, &listing, &mut Taken::default());
    assert!(s.mailbox.message(theirs).is_none());
    assert_eq!(s.mailbox.folder(outbox).unwrap().server, None);
    assert_eq!(subjects(&s, account), ["Mine"]);
    let bound: Vec<_> = s.mailbox.folders.iter().filter(|f| f.account == account && f.server.as_ref().is_some_and(|x| x.id == "F-ou")).collect();
    assert!(matches!(bound.as_slice(), [f] if f.kind == FolderKind::Custom && f.id != outbox));
}

#[test]
fn an_outbox_bound_to_an_empty_server_outbox_that_isnt_listed_stays_with_its_mail() {
    let (mut s, account, outbox) = setup();
    let mine = queued(&mut s, account, outbox, "Mine", None);
    let theirs = queued(&mut s, account, outbox, "Theirs", delivered());
    // A complete listing without the server's Outbox (empty, so left out): this Outbox is let go
    // of, not taken away as a folder the server no longer has.
    let listing = FolderListing { folders: Vec::new(), complete: true };
    let mut taken = Taken::default();
    take_listing(&mut s.mailbox, account, &listing, &mut taken);
    // Counted, so the run marks the mailbox changed and it is saved.
    assert!(taken.updated > 0);
    assert_eq!(s.mailbox.folder_of_kind(account, FolderKind::Outbox), Some(outbox));
    assert_eq!(s.mailbox.folder(outbox).unwrap().server, None);
    assert!(s.mailbox.message(mine).is_some() && s.mailbox.message(theirs).is_none());
    assert_eq!(subjects(&s, account), ["Mine"]);
    // One cut short lets nothing go and takes nothing away.
    let (mut s, account, outbox) = setup();
    take_listing(&mut s.mailbox, account, &FolderListing { folders: Vec::new(), complete: false }, &mut Taken::default());
    assert!(s.mailbox.folder(outbox).unwrap().server.is_some());
}

#[test]
fn the_servers_outbox_listed_before_goes_once_the_listing_leaves_it_out() {
    // The folder pane showed two Outboxes: this one, and the server's, empty.
    let mut s = Session::empty();
    let account = s.run("account.add", &json!({"email": "owner@example.org", "kind": "microsoft"})).unwrap()["id"].as_u64().unwrap();
    let outbox = s.mailbox.folder_of_kind(account, FolderKind::Outbox).unwrap();
    let theirs = GraphFolder { id: "F-ou".into(), name: "Outbox".into(), kind: FolderKind::Custom, ..Default::default() };
    take_listing(&mut s.mailbox, account, &FolderListing { folders: vec![theirs], complete: true }, &mut Taken::default());
    let named = |s: &Session| s.mailbox.folders.iter().filter(|f| f.account == account && f.name == "Outbox").count();
    assert_eq!(named(&s), 2);
    take_listing(&mut s.mailbox, account, &FolderListing { folders: Vec::new(), complete: true }, &mut Taken::default());
    assert_eq!(named(&s), 1);
    assert_eq!(s.mailbox.folder_of_kind(account, FolderKind::Outbox), Some(outbox));
}

#[test]
fn a_draft_saved_here_and_queued_is_still_sent() {
    let (mut s, account, outbox) = setup();
    let id = queued(&mut s, account, outbox, "Saved", delivered());
    // Saved as a draft by MailCraft (its marker), then queued to send.
    s.mailbox.message_mut(id).unwrap().server_draft = Some(ServerDraft { marker: "mailcraft-draft-7".into(), ..Default::default() });
    assert_eq!(subjects(&s, account), ["Saved"]);
}

fn tracked_message(s: &mut Session, account: Id, outbox: Id) -> Id {
    let id = queued(s, account, outbox, "Rota", delivered());
    let m = s.mailbox.message_mut(id).unwrap();
    m.server_draft = Some(ServerDraft { marker: "mailcraft-draft-7".into(), ..Default::default() });
    m.from = Address::new("", "owner@example.org");
    m.cc.push(Address::new("", "other@example.net"));
    m.body.text = "Hello".into();
    m.open_tracking = ["kit@example.net", "other@example.net"]
        .into_iter()
        .enumerate()
        .map(|(n, to)| (to.to_string(), format!("https://mailcraft-open-test.smacdmac101.workers.dev/p/{n:032x}/{n:064x}.gif")))
        .collect();
    id
}

#[test]
fn tracked_draft_uses_direct_send_and_remembers_accepted_copies_after_restart() {
    let (mut s, account, outbox) = setup();
    let id = tracked_message(&mut s, account, outbox);
    let up = sends(&s, account).pop().unwrap();
    assert!(up.draft.is_none());
    assert_eq!(up.discard, "M-9");
    assert_eq!(up.mime.unwrap().open_tracking.len(), 2);
    assert!(mark_sending(&mut s.mailbox, account, &[id]));
    let partial = SendDone {
        message: id,
        outcome: SendOutcome::Held { lost: false, why: "Refused".into() },
        blind_sent: vec!["other@example.net".into()],
        ..Default::default()
    };
    let mut said = Vec::new();
    assert!(send_done(&mut s.mailbox, account, &partial, Default::default(), &mut said));
    let saved = crate::io::write_mailbox(&s.mailbox).unwrap();
    s.mailbox = crate::io::read_mailbox(&saved).unwrap();
    assert!(sends(&s, account).is_empty());
    assert!(s.mailbox.message(id).unwrap().held.contains("1 of 2"));
    s.run("mail.sendAgain", &json!({"id":id})).unwrap();
    let retry = sends(&s, account).pop().unwrap();
    assert_eq!(retry.mime.unwrap().blind_sent, ["other@example.net"]);
    let accepted = SendDone { message: id, outcome: SendOutcome::Sent, blind_sent: vec!["kit@example.net".into()], ..Default::default() };
    assert!(send_done(&mut s.mailbox, account, &accepted, Default::default(), &mut said));
    assert!(s.mailbox.message(id).is_none(), "only the server files the Sent copy");
    assert!(sends(&s, account).is_empty());
}

#[test]
fn tracked_unknown_or_interrupted_submissions_cannot_be_retried() {
    for interrupted in [false, true] {
        let (mut s, account, outbox) = setup();
        let id = tracked_message(&mut s, account, outbox);
        assert!(mark_sending(&mut s.mailbox, account, &[id]));
        let mut said = Vec::new();
        if interrupted {
            assert!(hold_unanswered(&mut s.mailbox, account, Default::default(), &mut said));
        } else {
            let lost = SendDone {
                message: id,
                outcome: SendOutcome::Held { lost: true, why: String::new() },
                blind_sent: vec!["other@example.net".into()],
                ..Default::default()
            };
            assert!(send_done(&mut s.mailbox, account, &lost, Default::default(), &mut said));
        }
        assert_eq!(s.mailbox.message(id).unwrap().held, MAY_HAVE_GONE_TRACKED);
        assert!(s.mailbox.message(id).unwrap().open_tracking_uncertain);
        assert!(!s.mailbox.message(id).unwrap().held_unsent);
        // A conflicting saved hold must not allow a potentially delivered copy back into Drafts.
        s.mailbox.message_mut(id).unwrap().set_held("A different hold reason".into(), true);
        assert!(s.run("mail.cancelSend", &json!({"id":id})).is_err());
        let saved = crate::io::write_mailbox(&s.mailbox).unwrap();
        s.mailbox = crate::io::read_mailbox(&saved).unwrap();
        assert!(s.run("mail.sendAgain", &json!({"id":id})).is_err());
        s.mailbox.message_mut(id).unwrap().held.clear();
        assert!(sends(&s, account).is_empty());
        assert!(s.run("mail.cancelSend", &json!({"id":id})).is_err());
    }
}

#[test]
fn tracked_submission_cancellation_returns_only_an_untracked_draft() {
    let (mut s, account, outbox) = setup();
    let id = tracked_message(&mut s, account, outbox);
    s.mailbox.message_mut(id).unwrap().open_tracking_box = "opaque".into();
    s.run("mail.cancelSend", &json!({"id": id})).unwrap();
    let back = s.mailbox.message(id).unwrap();
    assert!(back.draft && !back.has_open_tracking());
    assert_eq!(back.body.text, "Hello");
    assert!(sends(&s, account).is_empty());
}

#[test]
fn tracked_job_cannot_follow_a_copy_or_another_account() {
    let (mut s, account, outbox) = setup();
    let id = tracked_message(&mut s, account, outbox);
    s.mailbox.message_mut(id).unwrap().open_tracking_box = "opaque".into();
    let other = s.run("account.add", &json!({"email":"second@example.org","kind":"microsoft"})).unwrap()["id"].as_u64().unwrap();
    let there = s.mailbox.folder_of_kind(other, FolderKind::Inbox).unwrap();
    let here = s.mailbox.folder_of_kind(account, FolderKind::Inbox).unwrap();
    assert!(s.mailbox.copy_message(id, here).is_err());
    assert!(s.mailbox.copy_message(id, there).is_err());
    assert!(s.mailbox.move_message(id, there).is_err());
    assert!(mark_sending(&mut s.mailbox, account, &[id]));
    assert!(s.mailbox.move_message(id, here).is_err());
    assert_eq!(s.mailbox.message(id).unwrap().folder, outbox);
    let mut imported = s.mailbox.message(id).unwrap().clone();
    imported.lies_in(there, other, 0, None);
    assert!(imported.open_tracking.is_empty() && imported.open_tracking_box.is_empty() && imported.open_tracking_uncertain);
}

#[test]
fn a_saved_draft_goes_up_whole_before_it_is_sent() {
    let (mut s, account, outbox) = setup();
    let id = queued(&mut s, account, outbox, "Rota", delivered());
    {
        let m = s.mailbox.message_mut(id).unwrap();
        m.body.text = "Hello.".into();
        m.attachments =
            vec![Attachment { name: "rota.pdf".into(), mime: "application/pdf".into(), data: vec![1, 2, 3].into(), ..Default::default() }];
    }
    // What the server last had is what is here: nothing differs, so nothing would be named.
    let state = DraftState::of(s.mailbox.message(id).unwrap());
    s.mailbox.message_mut(id).unwrap().server_draft =
        Some(ServerDraft { marker: "mailcraft-draft-7".into(), synced: Some(state), ..Default::default() });
    let draft = mailcraft_model_draft(&s, id);
    assert!(draft.has_fields());
    assert_eq!((draft.subject.as_deref(), draft.bcc.as_ref().map(Vec::len)), (Some("Rota"), Some(0)));
    assert!(draft.body.is_some() && draft.to.is_some() && draft.cc.is_some() && draft.importance.is_some());
    assert!(matches!(&draft.attachments, Some(up) if up.here.len() == 1));
    assert!(draft.change_key.is_empty());
}

fn mailcraft_model_draft(s: &Session, id: Id) -> mailcraft_model::sync::DraftUp {
    let ups = sends(s, s.mailbox.message(id).unwrap().account);
    ups.into_iter().find(|up| up.message == id).and_then(|up| up.draft).unwrap()
}

/// AU3-26: a message handed to a server is marked before it leaves; the run's answer clears the
/// mark; a mark still there when the next run begins holds the message rather than sending it.
#[test]
fn a_send_whose_answer_never_came_is_held_at_the_next_run() {
    let (mut s, account, outbox) = setup();
    let first = queued(&mut s, account, outbox, "First", None);
    let second = queued(&mut s, account, outbox, "Second", None);
    assert!(mark_sending(&mut s.mailbox, account, &[first]));
    // Marked once: the same mark again is nothing new, and another account's id marks nothing.
    assert!(!mark_sending(&mut s.mailbox, account, &[first]));
    assert!(!mark_sending(&mut s.mailbox, account + 100, &[second]));
    let mut said = Vec::new();
    assert!(hold_unanswered(&mut s.mailbox, account, mailcraft_i18n::Lang::default(), &mut said));
    let m = s.mailbox.message(first).unwrap();
    assert_eq!((m.sending, m.held.as_str()), (false, MAY_HAVE_GONE));
    assert_eq!(said, ["'First' may have been sent: look in Sent Items. It is held in the Outbox."]);
    assert!(s.mailbox.message(second).unwrap().held.is_empty());
    // Not sent again by itself: only the one never handed over goes.
    assert_eq!(subjects(&s, account), ["Second"]);
    // The owner's Send Again puts it back.
    s.run("mail.sendAgain", &json!({"id": first})).unwrap();
    assert_eq!(subjects(&s, account), ["First", "Second"]);
}

#[test]
fn a_send_whose_answer_was_taken_in_is_not_held() {
    let (mut s, account, outbox) = setup();
    let first = queued(&mut s, account, outbox, "First", None);
    mark_sending(&mut s.mailbox, account, &[first]);
    assert!(sending_answered(&mut s.mailbox, account));
    let mut said = Vec::new();
    assert!(!hold_unanswered(&mut s.mailbox, account, mailcraft_i18n::Lang::default(), &mut said));
    assert!(said.is_empty());
    assert_eq!(subjects(&s, account), ["First"]);
}

#[test]
fn the_sending_mark_is_saved_with_the_mailbox() {
    let (mut s, account, outbox) = setup();
    let first = queued(&mut s, account, outbox, "First", None);
    mark_sending(&mut s.mailbox, account, &[first]);
    let bytes = crate::io::write_mailbox(&s.mailbox).unwrap();
    let back = crate::io::read_mailbox(&bytes).unwrap();
    assert!(back.message(first).unwrap().sending);
}

/// A message moved out of the Outbox (filed in Sent Items, moved away by its owner) is not one
/// being sent any more: the move takes its mark off, and a mark found anywhere but the Outbox is
/// only taken off, never a reason to hold it.
#[test]
fn only_what_is_still_in_the_outbox_is_held() {
    let (mut s, account, outbox) = setup();
    let moved = queued(&mut s, account, outbox, "Moved", None);
    let stray = queued(&mut s, account, outbox, "Stray", None);
    assert!(mark_sending(&mut s.mailbox, account, &[moved, stray]));
    let sent_items = s.mailbox.folder_of_kind(account, FolderKind::Sent).unwrap();
    s.mailbox.move_message(moved, sent_items).unwrap();
    assert!(!s.mailbox.message(moved).unwrap().sending, "the move takes the mark off");
    // (As a file written by a version that left the mark on.)
    s.mailbox.message_mut(stray).unwrap().folder = sent_items;
    let mut said = Vec::new();
    assert!(hold_unanswered(&mut s.mailbox, account, mailcraft_i18n::Lang::default(), &mut said));
    for id in [moved, stray] {
        let m = s.mailbox.message(id).unwrap();
        assert_eq!((m.sending, m.held.as_str()), (false, ""));
    }
    assert!(said.is_empty());
}

/// What became of each message sent, as the answer says it, takes its mark off whatever it was.
#[test]
fn each_send_the_answer_accounts_for_loses_its_mark() {
    let (mut s, account, outbox) = setup();
    let refused = queued(&mut s, account, outbox, "Refused", None);
    let busy = queued(&mut s, account, outbox, "Busy", None);
    let untold = queued(&mut s, account, outbox, "Untold", None);
    mark_sending(&mut s.mailbox, account, &[refused, busy, untold]);
    let lang = mailcraft_i18n::Lang::default();
    let mut said = Vec::new();
    for (message, outcome) in [(refused, SendOutcome::Held { lost: false, why: "no recipients".into() }), (busy, SendOutcome::Waits)] {
        send_done(
            &mut s.mailbox,
            account,
            &SendDone { message, outcome, draft: None, draft_left: String::new(), blind_sent: Vec::new(), filed_as: String::new() },
            lang,
            &mut said,
        );
        assert!(!s.mailbox.message(message).unwrap().sending);
    }
    assert!(s.mailbox.message(untold).unwrap().sending, "one the answer doesn't name keeps its mark");
}

/// A Microsoft account whose answer was lost is told to look in Sent Items: Microsoft files the
/// copy only once it is sent (a JMAP account's advice is another, `jmap_sending_tests`).
#[test]
fn a_lost_answer_says_to_look_in_sent_items() {
    let (mut s, account, outbox) = setup();
    let lost = queued(&mut s, account, outbox, "Lost", None);
    let done = SendDone {
        message: lost,
        outcome: SendOutcome::Held { lost: true, why: String::new() },
        draft: None,
        draft_left: String::new(),
        blind_sent: Vec::new(),
        filed_as: String::new(),
    };
    let mut said = Vec::new();
    assert!(send_done(&mut s.mailbox, account, &done, mailcraft_i18n::Lang::default(), &mut said));
    assert_eq!(said, ["'Lost' may have been sent: look in Sent Items. It is held in the Outbox."]);
    let held = &s.mailbox.message(lost).unwrap().held;
    assert_eq!(held, "It may have been sent: the answer from Microsoft was lost. Look in Sent Items before you send it again.");
    // An Encrypted message whose copy for a Bcc recipient went: Sent Items doesn't say so, and the
    // owner is told to check with them (CodeRabbit on #1116).
    let blind = queued(&mut s, account, outbox, "Blind", None);
    s.mailbox.message_mut(blind).unwrap().encrypt = Some(true);
    let done = SendDone { message: blind, blind_sent: vec!["erin@example.org".into()], ..done };
    let mut said = Vec::new();
    assert!(send_done(&mut s.mailbox, account, &done, mailcraft_i18n::Lang::default(), &mut said));
    assert_eq!(said, ["'Blind' may have been sent, a copy for a Bcc recipient perhaps not. It is held in the Outbox."]);
    assert!(s.mailbox.message(blind).unwrap().held.contains("Copies for Bcc recipients aren't kept in Sent Items"));
}

/// What the server put in the Outbox and an answer names anyway (`sync.holdSends` holds all that
/// waits in a shared mailbox's Outbox) is not taken for the owner's (#738): it gets no marker, so
/// Send Again doesn't make it one to send.
#[test]
fn a_held_answer_for_the_servers_own_mail_doesnt_make_it_the_owners() {
    let (mut s, account, outbox) = setup();
    let theirs = queued(&mut s, account, outbox, "Theirs", delivered());
    // Only what a fetch gave it: no marker, nothing pending.
    s.mailbox.message_mut(theirs).unwrap().server_draft = Some(ServerDraft::default());
    let done = SendDone {
        message: theirs,
        outcome: SendOutcome::Held { lost: false, why: "declined".into() },
        draft: None,
        draft_left: String::new(),
        blind_sent: Vec::new(),
        filed_as: String::new(),
    };
    let mut said = Vec::new();
    send_done(&mut s.mailbox, account, &done, mailcraft_i18n::Lang::default(), &mut said);
    assert!(s.mailbox.message(theirs).unwrap().server_draft.as_ref().unwrap().marker.is_empty());
    s.run("mail.sendAgain", &json!({"id": theirs})).unwrap();
    assert!(subjects(&s, account).is_empty());
    assert!(from_server(s.mailbox.message(theirs).unwrap()));
}

/// CodeRabbit on #1116: a send to Bcc recipients, Encrypted by the account's setting, whose answer
/// never came (MailCraft stopped): the owner is told to check with them, as a copy made for one of
/// them is never in Sent Items.
#[test]
fn a_send_with_bcc_copies_whose_answer_never_came_says_to_check_with_them() {
    let (mut s, account, outbox) = setup();
    s.mailbox.account_mut(account).unwrap().encryption.when_possible = true;
    let id = queued(&mut s, account, outbox, "Rota", None);
    s.mailbox.message_mut(id).unwrap().bcc = vec![Address::new("", "erin@example.net")];
    assert!(mark_sending(&mut s.mailbox, account, &[id]));
    let mut said = Vec::new();
    assert!(hold_unanswered(&mut s.mailbox, account, mailcraft_i18n::Lang::default(), &mut said));
    assert_eq!(s.mailbox.message(id).unwrap().held, MAY_HAVE_GONE_BLIND);
    assert_eq!(said, ["'Rota' may have been sent, a copy for a Bcc recipient perhaps not. It is held in the Outbox."]);
}

/// Reads every kept part as the same bytes (an Encrypted message's).
struct Sealed(Vec<u8>);

impl crate::io::ContentSource for Sealed {
    fn fetch(&self, _: &std::path::Path, _: &mailcraft_model::ContentRef) -> Result<std::sync::Arc<Vec<u8>>, String> {
        Ok(std::sync::Arc::new(self.0.clone()))
    }
}

/// CodeRabbit on #1116: a held message kept as Encrypted bytes is never let go by Send Again, also
/// when its bytes are kept outside memory (read back to be judged).
#[test]
fn send_again_keeps_holding_a_message_kept_encrypted_whose_bytes_are_kept_outside() {
    let (mut s, account, outbox) = setup();
    let id = queued(&mut s, account, outbox, "Kept", None);
    let bytes = mailcraft_mime::smime_enveloped(&[0x30, 0x03, 0x02, 0x01, 0x01]).unwrap();
    let kept = mailcraft_model::ContentRef { sha256: crate::words::sha256(&bytes), len: bytes.len() as u64 };
    {
        let m = s.mailbox.message_mut(id).unwrap();
        m.original = Some(mailcraft_model::Original { data: std::sync::Arc::new(Vec::new()), kept: Some(kept) });
        m.held = "held".into();
    }
    s.path = Some(std::path::PathBuf::from("/nonexistent/mailbox.mailcraft"));
    s.content_source = Some(std::sync::Arc::new(Sealed(bytes)));
    let e = s.run("mail.sendAgain", &json!({"id": id})).unwrap_err().to_string();
    assert!(e.contains("Encrypted"), "{e}");
    assert_eq!(s.mailbox.message(id).unwrap().held, "held");
}

/// Reads nothing back.
struct Unreadable;

impl crate::io::ContentSource for Unreadable {
    fn fetch(&self, _: &std::path::Path, _: &mailcraft_model::ContentRef) -> Result<std::sync::Arc<Vec<u8>>, String> {
        Err("gone".into())
    }
}

/// CodeRabbit on #2236: a held message whose kept bytes can't be read back (they may be Encrypted
/// ones) is never let go by Send Again.
#[test]
fn send_again_keeps_holding_a_message_whose_kept_bytes_cant_be_read() {
    let (mut s, account, outbox) = setup();
    let id = queued(&mut s, account, outbox, "Kept", None);
    let kept = mailcraft_model::ContentRef { sha256: crate::words::sha256(b"x"), len: 1 };
    {
        let m = s.mailbox.message_mut(id).unwrap();
        m.original = Some(mailcraft_model::Original { data: std::sync::Arc::new(Vec::new()), kept: Some(kept) });
        m.held = "held".into();
    }
    s.path = Some(std::path::PathBuf::from("/nonexistent/mailbox.mailcraft"));
    s.content_source = Some(std::sync::Arc::new(Unreadable));
    assert!(s.run("mail.sendAgain", &json!({"id": id})).is_err());
    assert_eq!(s.mailbox.message(id).unwrap().held, "held");
}
