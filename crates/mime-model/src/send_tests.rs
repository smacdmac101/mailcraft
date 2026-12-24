// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! What goes to other people carries none of this mailbox's own marks (#2350); the copy kept here
//! keeps them.

use mailcraft_model::{Address, FlagStatus, Message};

use crate::{WriteOptions, write, write_to_send};

fn marked(flag: FlagStatus) -> Message {
    Message {
        from: Address { name: String::new(), email: "ada@example.org".into() },
        to: vec![Address { name: String::new(), email: "bob@example.org".into() }],
        subject: "Hello".into(),
        date: 1_700_000_000_000,
        read: true,
        answered: true,
        flag,
        ..Message::default()
    }
}

fn has(bytes: &[u8], field: &str) -> bool {
    String::from_utf8_lossy(bytes).lines().any(|l| l.to_ascii_lowercase().starts_with(&format!("{}:", field.to_ascii_lowercase())))
}

#[test]
fn sent_mail_leaves_the_mailboxs_marks_here() {
    let opts = WriteOptions::default();
    for flag in [FlagStatus::Flagged, FlagStatus::Complete] {
        let m = marked(flag);
        let kept = write(&m, &opts);
        assert!(has(&kept, "Status") && has(&kept, "X-Status"), "the copy kept here keeps its marks");
        let sent = write_to_send(&m, &opts);
        for field in ["Status", "X-Status", "X-MailCraft-Flag"] {
            assert!(!has(&sent, field), "{field} went out with {flag:?}");
        }
        assert!(has(&sent, "Subject"), "the rest of the message is there");
    }
    assert!(has(&write(&marked(FlagStatus::Complete), &opts), "X-MailCraft-Flag"));
}

#[test]
fn queued_mail_and_drafts_never_emit_legacy_flags_or_raw_receipt_headers() {
    let mut m = marked(FlagStatus::None);
    let fields = [
        "dIsPoSiTiOn-NoTiFiCaTiOn-To",
        "Disposition-Notification-Options",
        "Return-Receipt-To",
        "Read-Receipt-To",
        "X-Disposition-Notification-To",
        "X-Confirm-Reading-To",
        "X-Read-Receipt-To",
        "X-Read-Receipt-Requested",
        "X-Return-Receipt-To",
        "X-Pmrqc",
    ];
    m.headers = fields.iter().map(|name| (name.to_string(), "owner@example.org".into())).collect();
    m.split_headers();
    m.headers.push(("Disposition-Notification-To".into(), "other@example.org".into()));
    m.headers.push(("X-Test".into(), "preserved".into()));
    let opts = WriteOptions::default();
    let check = |bytes: &[u8]| {
        for field in fields {
            assert!(!has(bytes, field), "leaked {field}");
        }
        assert!(has(bytes, "From") && has(bytes, "To") && has(bytes, "X-Test"));
    };
    // Ordinary archives preserve the received message. Sending the same mail strips requests.
    assert!(has(&write(&m, &opts), "Disposition-Notification-To"));
    check(&write_to_send(&m, &opts));
    for legacy in [false, true] {
        m.read_receipt = legacy;
        m.draft = true;
        check(&write(&m, &opts));
        check(&crate::write_placed(&m, &opts, "draft-1"));
        m.draft = false;
        check(&write_to_send(&m, &opts));
    }
}

#[test]
fn filtering_outer_headers_preserves_the_signed_body_verbatim() {
    let body = "--b\r\nContent-Type: text/plain\r\n\r\nSigned.\r\n--b\r\nContent-Type: application/pkcs7-signature\r\n\r\nZHVtbXk=\r\n--b--\r\n";
    let raw = format!(
        "From: ada@example.org\r\nTo: bob@example.org\r\nDisposition-Notification-To: ada@example.org\r\nMIME-Version: 1.0\r\n\
         Content-Type: multipart/signed; protocol=\"application/pkcs7-signature\"; micalg=sha-256; boundary=\"b\"\r\n\r\n{body}"
    );
    let mut m = marked(FlagStatus::None);
    m.original = mailcraft_model::Original::new(raw.into_bytes());
    m.read_receipt = true;
    m.headers.push(("Disposition-Notification-To".into(), "ada@example.org".into()));
    let sent = write_to_send(&m, &WriteOptions::default());
    assert!(!has(&sent, "Disposition-Notification-To"));
    assert!(sent.ends_with(body.as_bytes()));
}
