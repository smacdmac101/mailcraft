// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Synthetic incoming message disposition notifications.

use crate::{WriteOptions, parse, write};

const RECEIPT: &str = "From: Bea <bea@example.org>\r\n\
To: owner@example.org\r\n\
Content-Type: multipart/report; boundary=\"report\";\r\n report-type=disposition-notification\r\n\
\r\n--report\r\nContent-Type: text/plain\r\n\r\nDisplayed\r\n\
--report\r\nContent-Type: message/disposition-notification\r\n\r\n\
Final-Recipient: rfc822; BEA@example.org\r\n\
Original-Message-ID: <Real.42@example.org>\r\n\
Disposition: automatic-action/MDN-sent-automatically;\r\n displayed\r\n\
--report--\r\n";

#[test]
fn a_voluntary_display_notification_is_read_without_requesting_or_answering_one() {
    let m = parse(RECEIPT.as_bytes());
    assert_eq!(m.displayed_message_id.as_deref(), Some("Real.42@example.org"));
    assert!(!m.read_receipt);
    assert_eq!(m.attachments.len(), 1);
    let mut bare = m.clone();
    bare.displayed_message_id = None;
    assert_eq!(write(&m, &WriteOptions::default()), write(&bare, &WriteOptions::default()));
}

#[test]
fn no_display_from_an_attachment_a_delivery_report_or_ambiguous_fields() {
    for (old, new) in [
        ("multipart/report", "multipart/mixed"),
        ("report-type=disposition-notification", "report-type=delivery-status"),
        ("report-type=", "report-type=delivery-status; report-type="),
        ("boundary=\"report\"", "boundary=\"report\"; boundary=another"),
        ("message/disposition-notification", "message/delivery-status"),
        ("message/disposition-notification", "message/disposition-notification\r\nContent-Disposition: attachment"),
        ("message/disposition-notification", "message/disposition-notification\r\nContent-Type: text/plain"),
        ("--report--", "--bad--"),
        (" displayed", " deleted"),
        (" displayed", " displayed-failed"),
        (" displayed", " displayed\r\nDisposition: manual-action/MDN-sent-manually; deleted"),
        ("automatic-action", "forged"),
        ("MDN-sent-automatically", "unknown"),
        ("BEA@", "other@"),
        ("rfc822;", "unknown;"),
        ("From:", "From: other@example.org\r\nFrom:"),
        ("Final-Recipient:", "Original-Recipient: rfc822; other@example.org\r\nFinal-Recipient:"),
        ("Original-Message-ID:", "Original-Message-ID: <other>\r\nOriginal-Message-ID:"),
        ("<Real.42@example.org>", "<one> <two>"),
        ("<Real.42@example.org>", "Real.42@example.org"),
        ("<Real.42@example.org>", "<>"),
        ("Final-Recipient:", "Final-Recipient: rfc822; ada@example.org\r\nFinal-Recipient:"),
        ("Final-Recipient:", "Error: cannot display\r\nFinal-Recipient:"),
    ] {
        let bytes = RECEIPT.replace(old, new);
        assert_eq!(parse(bytes.as_bytes()).displayed_message_id, None, "{old} -> {new}");
    }
    let large = RECEIPT.replace("Original-Message-ID:", &format!("Extra: {}\r\nOriginal-Message-ID:", "x".repeat(16_384)));
    assert_eq!(parse(large.as_bytes()).displayed_message_id, None);
}
