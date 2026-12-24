// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Personal edition. Direct JSON submissions keep each recipient's image out of the
//! editable draft and make filing explicit. No draft or MIME fallback on a refusal.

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

struct Delivery<'a> {
    address: String,
    url: &'a str,
    id: &'a str,
    file: bool,
}

fn identifier(url: &str) -> Option<&str> {
    let (id, mac) = url.strip_prefix(IMAGE_BASE)?.strip_suffix(".gif")?.split_once('/')?;
    let hex = |b: u8| b.is_ascii_digit() || (b'a'..=b'f').contains(&b);
    (id.len() == 32 && mac.len() == 64 && id.bytes().all(hex) && mac.bytes().all(hex)).then_some(id)
}

/// Match by the email address, never by the UI's order. The first To is submitted last.
/// An already accepted primary is inconsistent, so do not select a second filed copy.
fn deliveries(message: &Message) -> Result<Vec<Delivery<'_>>, &'static str> {
    if message.to.is_empty() || !(1..=MAX_TRACKED).contains(&message.open_tracking.len()) || message.blind_sent.len() >= MAX_TRACKED {
        return Err(INVALID);
    }
    let mut all: Vec<Delivery<'_>> = Vec::new();
    for recipient in message.to.iter().chain(&message.cc).chain(&message.bcc) {
        let address = mailbox_address(&recipient.email).ok_or(INVALID)?.to_ascii_lowercase();
        if all.iter().any(|part| part.address == address) {
            continue;
        }
        let (_, url) = message.open_tracking.iter().find(|(to, _)| to == &address).ok_or(INVALID)?;
        let id = identifier(url).ok_or(INVALID)?;
        if all.iter().any(|part| part.id == id) {
            return Err(INVALID);
        }
        all.push(Delivery { address, url, id, file: all.is_empty() });
    }
    if all.len() != message.open_tracking.len()
        || message.blind_sent.iter().any(|to| !all.iter().any(|part| !part.file && &part.address == to))
        || message.reply_to.iter().any(|reply| all.iter().any(|part| part.address.eq_ignore_ascii_case(reply.email.trim())))
    {
        return Err(INVALID);
    }
    all.retain(|part| !message.blind_sent.contains(&part.address));
    // The primary always exists and was never in blind_sent.
    if !all.is_empty() {
        all.rotate_left(1);
    }
    Ok(all)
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

/// Only fields appropriate on a new, direct message go into each copy. In particular
/// no original recipient lists, inherited headers or receipt requests are included.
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

fn request(fields: &Map<String, Value>, html: &str, at: usize, part: &Delivery<'_>) -> String {
    let mut body = html.to_string();
    body.insert_str(at, &format!(r#"<img src="{}" width="1" height="1" alt="">"#, part.url));
    let mut message = fields.clone();
    message.insert("body".into(), json!({"contentType": "html", "content": body}));
    message.insert("toRecipients".into(), json!([{"emailAddress": {"address": part.address}}]));
    if part.file {
        message.insert("internetMessageHeaders".into(), json!([{"name": "x-mailcraft-tracking", "value": part.id}]));
        // Microsoft Graph asks clients to specify saveToSentItems only when
        // false. The primary uses the service's documented filing default.
        return json!({"message": message}).to_string();
    }
    json!({"message": message, "saveToSentItems": false}).to_string()
}

fn hold(done: &mut SendDone, why: &str) {
    done.outcome = SendOutcome::Held { lost: false, why: why.to_string() };
}

/// The immutable id can now name a Sent item if another device sent the draft.
/// Check both before submitting any copy and before removing the saved original.
fn still_a_draft(graph: &Graph<'_>, saved: &str) -> Result<bool, NetError> {
    let Some(id) = super::id_of(saved) else { return Ok(false) };
    drafts::still_a_draft(graph, &crate::http::encode(&id), "")
}

/// Submit once per address. Record every acceptance before trying the next one.
/// Uncertain results are terminal holds, including a lost answer to the final POST.
pub(super) fn send(graph: &Graph<'_>, send: &SendUp, m: &Message, done: &mut SendDone) -> Result<(), NetError> {
    if send.draft.is_some() || graph.shared() {
        hold(done, "tracking requires a direct Microsoft 365 work or school submission");
        return Ok(());
    }
    let prepared = deliveries(m).and_then(|parts| Ok((parts, template(m)?, html(m)?)));
    let (parts, fields, html) = match prepared {
        Ok(prepared) => prepared,
        Err(why) => {
            hold(done, why);
            return Ok(());
        }
    };
    let lower = html.to_ascii_lowercase();
    let at = lower.rfind("</body>").or_else(|| lower.rfind("</html>")).unwrap_or(html.len());
    // Every URL has the same ASCII length. Check the largest unfiled envelope plus
    // the primary (which has an extra header), without encoding every file twice.
    let longest = parts.iter().filter(|part| !part.file).max_by_key(|part| part.address.len());
    if longest.into_iter().chain(parts.last()).any(|part| request(&fields, &html, at, part).len() > MAX_JSON) {
        hold(done, TOO_LARGE);
        return Ok(());
    }
    let saved = smtp_send::draft_to_take_away(graph, send)?;
    if !saved.is_empty() && !still_a_draft(graph, &saved)? {
        hold(done, "Microsoft no longer lists the saved draft. Check whether another device sent it");
        return Ok(());
    }
    let url = graph.url(&graph.mail_path("/sendMail"));
    for part in parts {
        let body = request(&fields, &html, at, &part);
        let answer = graph.call(Kind::Once, &url, "POST", &[("Content-Type", "application/json")], Some(&body), SEND_TIMEOUT, MAX_PAGE);
        match answer {
            Ok(reply) if reply.status == 202 => done.blind_sent.push(part.address),
            Ok(reply) if matches!(reply.status, 400 | 401 | 403 | 404 | 413 | 415 | 429) => {
                hold(done, "Microsoft refused a tracked submission");
                return Ok(());
            }
            _ => {
                done.outcome = SendOutcome::Held { lost: true, why: String::new() };
                return Ok(());
            }
        }
    }
    done.outcome = SendOutcome::Sent;
    if !saved.is_empty() {
        match still_a_draft(graph, &saved) {
            Ok(false) => {}
            Ok(true) if matches!(discard(graph, &saved), Ok(true)) => {}
            _ => done.draft_left = saved,
        }
    }
    Ok(())
}
