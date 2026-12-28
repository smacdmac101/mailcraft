// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Tracked Graph submissions, exercised against synthetic Graph endpoints only.

use mailcraft_model::sync::{SendDone, SendOutcome, SendUp};
use mailcraft_model::{Address, Attachment, Body, Message};

use crate::graph::Graph;
use crate::graph::standin::{StandIn, TOKEN};

fn link(n: usize) -> String {
    format!("https://mailcraft-open-test.smacdmac101.workers.dev/p/{n:032x}/{n:064x}.gif")
}

fn example() -> Message {
    Message {
        from: Address::new("Alias", "alias@example.org"),
        to: vec![Address::new("One", "one@example.org"), Address::new("Four", "four@example.org")],
        cc: vec![Address::new("", "two@example.org")],
        bcc: vec![Address::new("", "three@example.org")],
        reply_to: vec![Address::new("", "owner@example.org")],
        in_reply_to: "earlier@example.org".into(),
        subject: "Rota".into(),
        body: Body { text: "Notes".into(), html: Some(r#"<html><body>Notes<img src="cid:logo"></body></html>"#.into()) },
        attachments: vec![
            Attachment { inline: true, content_id: "logo".into(), ..Attachment::new("logo.png", "image/png", vec![1, 2, 3]) },
            Attachment::new("rota.pdf", "application/pdf", vec![4, 5, 6]),
        ],
        // Stale preferences or an old queued record cannot add either receipt request.
        read_receipt: true,
        delivery_receipt: true,
        open_tracking: ["one", "two", "three", "four"].map(|n| (format!("{n}@example.org"), link(1))).to_vec(),
        ..Default::default()
    }
}

fn run(base: &str, message: Message, discard: &str) -> SendDone {
    let graph = Graph::at(base, TOKEN).unwrap();
    let request = SendUp { message: 9, mime: Some(Box::new(message)), discard: discard.into(), ..Default::default() };
    let mut answers = Vec::new();
    super::send::sends(&graph, &[request], &mut answers).unwrap();
    assert_eq!(answers.len(), 1);
    answers.remove(0)
}

#[test]
fn tracked_reply_keeps_the_group_and_explicit_bcc_in_one_request() {
    let server = StandIn::start().unwrap();
    let draft = {
        let mut state = server.state();
        let folder = state.well_known("drafts");
        let id = state.mailbox.add(&folder, "Old draft", 123);
        state.mailbox.update(&id, |m| m.draft = true);
        id
    };
    let original = example();
    let done = run(&server.url(), original, &draft);
    assert_eq!(done.outcome, SendOutcome::Sent);
    assert!(done.blind_sent.is_empty());
    assert!(done.draft_left.is_empty() && done.draft.is_none());
    let state = server.state();
    assert_eq!(state.sent.len(), 1);
    let sent_items = state.well_known("sentitems");
    let copies: Vec<_> = state.mailbox.messages.values().filter(|m| m.folder == sent_items).collect();
    assert_eq!(copies.len(), 1);
    assert_eq!(copies[0].to, ["one@example.org", "four@example.org"]);
    assert_eq!(copies[0].cc, ["two@example.org"]);
    assert_eq!(copies[0].bcc, ["three@example.org"]);
    assert!(!copies[0].read_receipt && !copies[0].delivery_receipt);
    assert_eq!(copies[0].from, "alias@example.org");
    assert_eq!(copies[0].attachments.len(), 2);
    assert_eq!(copies[0].headers, vec![("x-mailcraft-tracking".to_string(), format!("{:032x}", 1))]);
    let posts: Vec<_> = state.requests.iter().filter(|q| q.method == "POST").collect();
    assert_eq!(posts.len(), 1);
    assert_eq!(posts[0].target, "/v1.0/me/sendMail");
    let body = posts[0].json();
    assert!(body.get("saveToSentItems").is_none());
    let fields = &body["message"];
    assert_eq!(fields["toRecipients"][1]["emailAddress"]["name"], "Four");
    assert_eq!(fields["ccRecipients"][0]["emailAddress"]["address"], "two@example.org");
    assert_eq!(fields["bccRecipients"][0]["emailAddress"]["address"], "three@example.org");
    assert_eq!(fields["replyTo"][0]["emailAddress"]["address"], "owner@example.org");
    assert!(fields.get("isReadReceiptRequested").is_none() && fields.get("isDeliveryReceiptRequested").is_none());
    assert_eq!(fields["body"]["contentType"], "html");
    let html = fields["body"]["content"].as_str().unwrap();
    assert_eq!(html.matches("workers.dev/p/").count(), 1);
    assert!(html.contains("cid:logo") && html.ends_with("</body></html>"));
    assert_eq!(fields["attachments"][0]["contentBytes"], "AQID");
    assert_eq!(fields["attachments"][0]["isInline"], true);
    assert_eq!(fields["attachments"][0]["contentId"], "logo");
    assert_eq!(fields["attachments"][1]["contentBytes"], "BAUG");
    assert!(state.sent[0].in_reply_to.contains("earlier@example.org"));
    assert!(state.requests.iter().all(|r| r.method != "PATCH"));
    assert_eq!(state.requests.last().unwrap().method, "DELETE");
    assert!(!state.mailbox.messages.get(&draft).is_some_and(|m| m.draft && m.folder == state.well_known("drafts")));
}

#[test]
fn tracked_refusal_preserves_the_draft_and_never_falls_back_to_individual_delivery() {
    let server = crate::fake::FakeHttp::start(|n, _| {
        if n == 0 {
            crate::fake::json_answer("200 OK", r#"{"isDraft":true}"#)
        } else {
            crate::fake::json_answer("400 Bad Request", r#"{"error":{"code":"RequestBodyRead"}}"#)
        }
    });
    let done = run(&server.url(""), example(), "draft-9");
    assert!(matches!(done.outcome, SendOutcome::Held { lost: false, .. }));
    assert!(done.blind_sent.is_empty());
    assert_eq!(server.asked(), 2, "no fallback or draft deletion");
    assert!(server.request(0).starts_with("GET "));
    assert!(server.request(1).contains("four@example.org"));
}

#[test]
fn tracked_unknown_outcome_is_never_repeated() {
    let server = crate::fake::FakeHttp::start(|_, _| crate::fake::json_answer("504 Gateway Timeout", ""));
    let done = run(&server.url(""), example(), "");
    assert!(matches!(done.outcome, SendOutcome::Held { lost: true, .. }));
    assert!(done.blind_sent.is_empty());
    assert_eq!(server.asked(), 1);
}

#[test]
fn tracked_draft_already_sent_elsewhere_is_neither_sent_again_nor_deleted() {
    let server = StandIn::start().unwrap();
    let sent = {
        let mut state = server.state();
        let folder = state.well_known("sentitems");
        state.mailbox.add(&folder, "Already sent", 123)
    };
    let done = run(&server.url(), example(), &sent);
    assert!(matches!(done.outcome, SendOutcome::Held { lost: false, .. }));
    let state = server.state();
    assert!(state.sent.is_empty());
    assert!(state.mailbox.messages.contains_key(&sent));
    assert!(state.requests.iter().all(|r| r.method == "GET"));
}

#[test]
fn tracked_one_address_gets_html_escaped_text_and_one_filed_copy() {
    let server = StandIn::start().unwrap();
    let mut m = example();
    m.to.truncate(1);
    m.cc.clear();
    m.bcc.clear();
    m.open_tracking.retain(|(to, _)| to == "one@example.org");
    m.body = Body { text: "A < B & C\r\nD".into(), html: None };
    let done = run(&server.url(), m, "");
    assert_eq!(done.outcome, SendOutcome::Sent);
    let state = server.state();
    assert_eq!(state.sent.len(), 1);
    let body = state.requests[0].json();
    assert!(body.get("saveToSentItems").is_none());
    assert_eq!(state.mailbox.messages.values().filter(|m| m.folder == state.well_known("sentitems")).count(), 1);
    assert!(body["message"]["body"]["content"].as_str().unwrap().starts_with("A &lt; B &amp; C<br>\nD<img "));
}

#[test]
fn tracked_preflight_refuses_inconsistent_protected_and_oversized_jobs_before_any_submission() {
    let server = StandIn::start().unwrap();
    let invalid: &[fn(&mut Message)] = &[
        |m| m.sign = Some(true),
        |m| m.encrypt = Some(true),
        |m| m.unfetched = true,
        |m| m.open_tracking.truncate(2),
        |m| {
            m.open_tracking.clear();
            m.open_tracking_box = "orphan".into();
        },
        |m| m.open_tracking[0].1 = link(2),
        |m| m.open_tracking[0].1.push('"'),
        |m| m.open_tracking[0].1 = link(3).replace("workers.dev", "example.org"),
        |m| m.blind_sent.push("one@example.org".into()),
        |m| m.blind_sent.push("unknown@example.org".into()),
        |m| m.body.html = Some(link(100)),
        |m| m.attachments[0].data = vec![0; super::drafts::DIRECT_LIMIT as usize].into(),
        |m| m.to.clear(),
        |m| m.open_tracking = (1..=21).map(|n| (format!("person{n}@example.org"), link(n))).collect(),
    ];
    for change in invalid {
        let mut m = example();
        change(&mut m);
        let done = run(&server.url(), m, "draft-9");
        assert!(matches!(done.outcome, SendOutcome::Held { lost: false, .. }));
        assert!(done.blind_sent.is_empty());
    }
    assert!(server.state().requests.is_empty());
}
