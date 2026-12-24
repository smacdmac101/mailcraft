// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Incoming RFC 8098 display reports. Read the original MIME structure here,
//! before ordinary attachments are flattened and the raw headers can be dropped.

use crate::header::{self, Headers, Params, parse_params};
use crate::parse::split_multipart_closed;

fn one<'a>(fields: &'a Headers, name: &str) -> Option<&'a str> {
    let mut matches = fields.0.iter().filter(|f| f.name.eq_ignore_ascii_case(name));
    let first = matches.next()?;
    matches.next().is_none().then_some(first.value.as_str())
}

fn content_type(fields: &Headers) -> Option<Params> {
    let raw = one(fields, "content-type")?;
    let kind = parse_params(raw);
    let main = raw.split(';').next()?.trim();
    (!fields.1 && main.eq_ignore_ascii_case(&kind.value)).then_some(kind)
}

fn recipient(field: &str) -> Option<&str> {
    let (kind, address) = field.split_once(';')?;
    let address = address.trim();
    (kind.trim().eq_ignore_ascii_case("rfc822") && !address.is_empty() && address.len() <= 254).then_some(address)
}

fn displayed(value: &str) -> bool {
    let Some((mode, status)) = value.split_once(';') else { return false };
    let Some((action, sent)) = mode.split_once('/') else { return false };
    matches!(action.trim().to_ascii_lowercase().as_str(), "manual-action" | "automatic-action")
        && matches!(sent.trim().to_ascii_lowercase().as_str(), "mdn-sent-manually" | "mdn-sent-automatically")
        && status.trim().eq_ignore_ascii_case("displayed")
}

/// Only an actual multipart/report with a machine-readable second part. No text
/// search, filenames, forwarded attachments or delivery reports. The original
/// identifier is kept only when one sender claims its own address was displayed.
pub(crate) fn displayed_id(headers: &Headers, body: &[u8]) -> Option<Box<str>> {
    let raw = headers.get("content-type")?;
    if body.len() > 1024 * 1024 || !raw.split(';').next()?.trim().eq_ignore_ascii_case("multipart/report") {
        return None;
    }
    let outer = content_type(headers)?;
    // The ordinary reader accepts duplicate and extended MIME parameters.
    // A report needs exactly one plain declaration of each structural value.
    for name in ["boundary", "report-type"] {
        let mut names = raw
            .split(';')
            .skip(1)
            .filter_map(|p| p.split_once('=').map(|(k, _)| k.trim()))
            .filter(|k| k.split('*').next().is_some_and(|key| key.eq_ignore_ascii_case(name)));
        if !names.next()?.eq_ignore_ascii_case(name) || names.next().is_some() {
            return None;
        }
    }
    let boundary = outer.get("boundary")?;
    if !outer.get("report-type")?.eq_ignore_ascii_case("disposition-notification") || boundary.is_empty() || boundary.len() > 70 {
        return None;
    }
    let (parts, closed) = split_multipart_closed(body, boundary, 4);
    if !closed || !(2..=3).contains(&parts.len()) {
        return None;
    }
    let (first, _) = header::split(parts.first()?, false);
    if first.get("content-type").is_some() && !matches!(content_type(&first)?.value.as_str(), "text/plain" | "text/html" | "multipart/alternative") {
        return None;
    }
    if let Some(third) = parts.get(2) {
        let (original, _) = header::split(third, false);
        if !matches!(content_type(&original)?.value.as_str(), "message/rfc822" | "text/rfc822-headers" | "message/global" | "message/global-headers")
        {
            return None;
        }
    }
    let (part, report) = header::split(parts.get(1)?, false);
    // RFC 8098 machine-readable parts are 7bit. Never decode a partial or
    // malformed payload into an apparently successful receipt.
    if content_type(&part)?.value != "message/disposition-notification"
        || (part.get("content-disposition").is_some() && parse_params(one(&part, "content-disposition")?).value != "inline")
        || (part.get("content-transfer-encoding").is_some() && !one(&part, "content-transfer-encoding")?.eq_ignore_ascii_case("7bit"))
        || report.len() > 16 * 1024
        || !report.iter().all(|b| b.is_ascii_graphic() || matches!(b, b' ' | b'\r' | b'\n' | b'\t'))
    {
        return None;
    }
    let (fields, rest) = header::split(report, false);
    if fields.1
        || !rest.trim_ascii().is_empty()
        || fields.get("failure").is_some()
        || fields.get("error").is_some()
        || !displayed(one(&fields, "disposition")?)
    {
        return None;
    }
    let address = recipient(one(&fields, "final-recipient")?)?;
    let from = crate::address::parse_list(one(headers, "from")?);
    let [sender] = from.as_slice() else { return None };
    if !sender.email.eq_ignore_ascii_case(address)
        || (fields.get("original-recipient").is_some() && !recipient(one(&fields, "original-recipient")?)?.eq_ignore_ascii_case(address))
    {
        return None;
    }
    let id = one(&fields, "original-message-id")?.strip_prefix('<')?.strip_suffix('>')?;
    (!id.is_empty() && id.len() <= 998 && !id.contains(['<', '>']) && id.bytes().all(|b| b.is_ascii_graphic())).then(|| id.into())
}
