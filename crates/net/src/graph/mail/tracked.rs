// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Keep one message and one image. No per-recipient submission or MIME fallback.

use mailcraft_model::pictures::TRACKING_IMAGE_BASE as IMAGE_BASE;
use mailcraft_model::sync::{AttachmentUp, DraftUp, SendDone, SendOutcome, SendUp};
use mailcraft_model::{Message, mailbox_address};
use serde_json::{Map, Value, json};

use super::super::pace::Kind;
use super::super::{Graph, MAX_PAGE, SEND_TIMEOUT};
use super::{drafts, send::discard, smtp_send};
use crate::NetError;

const MAX_TRACKED: usize = 20;
const MAX_JSON: usize = 4 * 1024 * 1024;
const INVALID: &str = "the tracked recipients or image links are incomplete or inconsistent";
const TOO_LARGE: &str = "the tracked message is too large for direct Graph submission";

fn identifier(url: &str) -> Option<&str> {
    let (id, mac) = url.strip_prefix(IMAGE_BASE)?.strip_suffix(".gif")?.split_once('/')?;
    let hex = |b: u8| b.is_ascii_digit() || (b'a'..=b'f').contains(&b);
    (id.len() == 32 && mac.len() == 64 && id.bytes().all(hex) && mac.bytes().all(hex)).then_some(id)
}

/// Require a single shared image, even after a restart. Never replay an old
/// split-delivery plan or submit the rest of a partially accepted one.
fn image(message: &Message) -> Result<(&str, &str), &'static str> {
    if message.to.is_empty()
        || [message.to.len(), message.cc.len(), message.bcc.len()].into_iter().any(|n| n > 500)
        || !(1..=MAX_TRACKED).contains(&message.open_tracking.len())
        || !message.blind_sent.is_empty()
        || message.open_tracking_uncertain
    {
        return Err(INVALID);
    }
    let (_, url) = message.open_tracking.first().ok_or(INVALID)?;
    let id = identifier(url).ok_or(INVALID)?;
    let mut seen = std::collections::HashSet::new();
    for recipient in message.to.iter().chain(&message.cc).chain(&message.bcc) {
        let address = mailbox_address(&recipient.email).ok_or(INVALID)?.to_ascii_lowercase();
        if recipient.name.len() > 320
            || recipient.name.contains(char::is_control)
            || !message.open_tracking.iter().any(|(to, link)| to == &address && link == url)
        {
            return Err(INVALID);
        }
        seen.insert(address);
    }
    if seen.len() != message.open_tracking.len() || message.reply_to.iter().any(|a| seen.contains(&a.email.trim().to_ascii_lowercase())) {
        return Err(INVALID);
    }
    Ok((url, id))
}

/// Copy the authored HTML, or make the plain body safe as text in HTML. Refuse to
/// propagate an earlier tracked image in a pasted body, reply or forward.
fn html(message: &Message) -> Result<String, &'static str> {
    let html = match &message.body.html {
        Some(value) if !value.trim().is_empty() => value.clone(),
        _ => message
            .body
            .text
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
            .replace("\r\n", "\n")
            .replace('\r', "\n")
            .replace('\n', "<br>\n"),
    };
    if html.len() > MAX_JSON {
        return Err(TOO_LARGE);
    }
    if html.to_ascii_lowercase().contains(IMAGE_BASE) {
        return Err("the message already contains a tracking image link");
    }
    Ok(html)
}

/// Preserve the authored recipient roles. Graph handles Bcc visibility.
fn template(m: &Message) -> Result<Map<String, Value>, &'static str> {
    if m.draft || m.partly_here() || !m.is_loaded() {
        return Err("the queued message is incomplete");
    }
    if m.sign == Some(true)
        || m.sign_with.is_some()
        || m.sent_signed
        || m.encrypt == Some(true)
        || m.encrypt_with.is_some()
        || m.original.is_some()
        || m.looks_protected()
        || m.sealed_draft
        || m.local_only
        || !m.blind_copies.is_empty()
    {
        return Err("tracked submission cannot send a signed or encrypted message");
    }
    let clean = |value: &str, limit| value.len() <= limit && !value.contains(char::is_control);
    if mailbox_address(&m.from.email).is_none()
        || !clean(&m.from.name, 320)
        || m.reply_to.len() > MAX_TRACKED
        || m.reply_to.iter().any(|a| mailbox_address(&a.email).is_none() || !clean(&a.name, 320))
    {
        return Err("the sender or Reply-To address cannot be used for a tracked submission");
    }
    if m.body_size() > MAX_JSON as u64 || m.subject.len() > MAX_JSON || m.attachments.len() > 500 {
        return Err(TOO_LARGE);
    }
    let mut bytes: u64 = 0;
    for a in &m.attachments {
        bytes = bytes.saturating_add(a.size() as u64);
        if bytes >= drafts::DIRECT_LIMIT {
            return Err(TOO_LARGE);
        }
        if a.name.trim().is_empty() || !clean(&a.name, 255) || !clean(&a.mime, 255) || !clean(&a.content_id, 255) || a.is_calendar() {
            return Err("a tracked submission cannot preserve this attachment");
        }
    }
    let source = DraftUp {
        subject: Some(m.subject.clone()),
        to: Some(m.to.clone()),
        cc: (!m.cc.is_empty()).then(|| m.cc.clone()),
        bcc: (!m.bcc.is_empty()).then(|| m.bcc.clone()),
        reply_to: (!m.reply_to.is_empty()).then(|| m.reply_to.clone()),
        importance: Some(m.importance),
        in_reply_to: m.in_reply_to.clone(),
        references: m.references.clone(),
        ..Default::default()
    };
    let mut fields = drafts::fields(&source);
    fields.insert("from".into(), json!({"emailAddress": {"name": m.from.name, "address": m.from.email.trim()}}));
    let thread = drafts::thread_properties(&source);
    if !thread.is_empty() {
        fields.insert("singleValueExtendedProperties".into(), Value::Array(thread));
    }
    if !m.attachments.is_empty() {
        let files = m.attachments.iter().map(|a| drafts::file_attachment(&AttachmentUp::of(a))).collect();
        fields.insert("attachments".into(), Value::Array(files));
    }
    Ok(fields)
}

fn request(m: &Message) -> Result<String, &'static str> {
    let (url, id) = image(m)?;
    let mut message = template(m)?;
    let mut body = html(m)?;
    let lower = body.to_ascii_lowercase();
    let at = lower.rfind("</body>").or_else(|| lower.rfind("</html>")).unwrap_or(body.len());
    body.insert_str(at, &format!(r#"<img src="{url}" width="1" height="1" alt="">"#));
    message.insert("body".into(), json!({"contentType": "html", "content": body}));
    message.insert("internetMessageHeaders".into(), json!([{"name": "x-mailcraft-tracking", "value": id}]));
    let encoded = json!({"message": message}).to_string();
    if encoded.len() > MAX_JSON {
        return Err(TOO_LARGE);
    }
    Ok(encoded)
}

fn hold(done: &mut SendDone, why: &str) {
    done.outcome = SendOutcome::Held { lost: false, why: why.to_string() };
}

/// The immutable id can now name a Sent item if another device sent the draft.
/// Check both before submitting the message and before removing the saved original.
fn still_a_draft(graph: &Graph<'_>, saved: &str) -> Result<bool, NetError> {
    let Some(id) = super::id_of(saved) else { return Ok(false) };
    drafts::still_a_draft(graph, &crate::http::encode(&id), "")
}

/// Submit exactly once. A lost response is a terminal hold.
pub(super) fn send(graph: &Graph<'_>, send: &SendUp, m: &Message, done: &mut SendDone) -> Result<(), NetError> {
    if send.draft.is_some() || graph.shared() {
        hold(done, "tracking requires a direct Microsoft 365 work or school submission");
        return Ok(());
    }
    let body = match request(m) {
        Ok(body) => body,
        Err(why) => {
            hold(done, why);
            return Ok(());
        }
    };
    let saved = smtp_send::draft_to_take_away(graph, send)?;
    if !saved.is_empty() && !still_a_draft(graph, &saved)? {
        hold(done, "Microsoft no longer lists the saved draft. Check whether another device sent it");
        return Ok(());
    }
    let url = graph.url(&graph.mail_path("/sendMail"));
    match graph.call(Kind::Once, &url, "POST", &[("Content-Type", "application/json")], Some(&body), SEND_TIMEOUT, MAX_PAGE) {
        Ok(reply) if reply.status == 202 => done.outcome = SendOutcome::Sent,
        Ok(reply) if matches!(reply.status, 400 | 401 | 403 | 404 | 413 | 415 | 429) => {
            hold(done, "Microsoft refused the tracked message");
            return Ok(());
        }
        _ => {
            done.outcome = SendOutcome::Held { lost: true, why: String::new() };
            return Ok(());
        }
    }
    if !saved.is_empty() {
        match still_a_draft(graph, &saved) {
            Ok(false) => {}
            Ok(true) if matches!(discard(graph, &saved), Ok(true)) => {}
            _ => done.draft_left = saved,
        }
    }
    Ok(())
}
