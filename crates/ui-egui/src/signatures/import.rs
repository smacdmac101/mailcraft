// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! File › Signatures. Ordinary paste edits the selection. For a whole layout, show the
//! sanitized result before replacing anything. A file import is a snapshot, never a link.

use std::path::{Path, PathBuf};

use egui::{Event, Ui};
use mailcraft_model::Signature;
use mailcraft_model::rich::RichText;
use mailcraft_model::signature::MAX_TEXT;
use serde_json::{Value, json};

use super::{Note, new_signature, preview_signature, refuse};
use crate::files::{AfterPick, FileDialogRequest};
use crate::theme::Tokens;
use crate::{MailApp, files, signature_files};

/// The signature being replaced, including unsaved edits. A picker can answer much later.
pub(crate) struct Target {
    opening: u64,
    mailbox: Option<PathBuf>,
    before: Option<(Signature, RichText)>,
}

pub(crate) struct Import {
    target: Target,
    candidate: Signature,
    pictures: bool,
}

impl Target {
    fn capture(app: &MailApp) -> Self {
        Self {
            opening: app.session.openings(),
            mailbox: app.session.path.clone(),
            before: app.session.signature_edit.as_ref().map(|e| (e.signature.clone(), e.body.text().clone())),
        }
    }

    fn name(&self) -> Option<&str> {
        self.before.as_ref().map(|(s, _)| s.name.as_str())
    }

    pub(crate) fn matches(&self, changed: Option<&str>) -> bool {
        changed.is_none_or(|name| self.name().is_some_and(|target| target.eq_ignore_ascii_case(name)))
    }

    fn check(&self, app: &MailApp) -> Result<(), String> {
        let same = match (&self.before, &app.session.signature_edit) {
            (Some((signature, body)), Some(e)) => {
                signature == &e.signature && body == e.body.text() && !signature_files::setting_for_name(app, &signature.name).enabled
            }
            (None, None) => app.session.mailbox.signatures.is_empty(),
            _ => false,
        };
        if !same
            || self.opening != app.session.openings()
            || self.mailbox != app.session.path
            || !app.ui.backstage
            || app.ui.backstage_page != "signatures"
            || app.session.agent.is_some()
        {
            return Err(tl!("The signature changed. Start the import again.").into());
        }
        Ok(())
    }

    fn stage(self, app: &mut MailApp, html: &str) -> Result<(), String> {
        self.check(app)?;
        let html = html.trim_start_matches('\u{feff}');
        let candidate = mailcraft_engine::Session::import_html_signature(self.name().unwrap_or("Signature"), html).map_err(|err| err.to_string())?;
        app.signature_note = None;
        let pictures = html.as_bytes().windows(4).any(|s| s.eq_ignore_ascii_case(b"<img"));
        app.signature_import = Some(Box::new(Import { target: self, candidate, pictures }));
        Ok(())
    }
}

fn choose_file(app: &mut MailApp) -> Result<(), String> {
    let target = Target::capture(app);
    target.check(app)?;
    files::ask(app, FileDialogRequest::Open { purpose: "signatureHtml".into() }, AfterPick::SignatureHtml(Box::new(target)))?;
    Ok(())
}

pub(crate) fn picked(app: &mut MailApp, target: Target, path: &Path) -> Result<Value, String> {
    target.check(app)?;
    target.stage(app, &signature_files::import_html(path)?)?;
    Ok(json!({"preview": true}))
}

/// Whole signatures with tables or pictures lose their layout if flattened into editable runs.
/// A partial selection always gets the normal rich paste, never replacement of the whole signature.
fn whole(app: &MailApp) -> bool {
    app.session.signature_edit.as_ref().is_none_or(|e| e.body.selection().start() == 0 && e.body.selection().end() == e.body.text().len())
}

fn layout(html: &str) -> bool {
    html.as_bytes().windows(4).any(|s| s.eq_ignore_ascii_case(b"<tab") || s.eq_ignore_ascii_case(b"<img") || s.eq_ignore_ascii_case(b"<sty"))
}

fn markup(text: &str) -> bool {
    let text = text.trim_start_matches('\u{feff}').trim_start();
    text.starts_with('<') && text.contains('>') && (text.contains("</") || layout(text))
}

/// A code editor on the clipboard may supply both literal HTML and an HTML rendering of
/// that source with syntax colouring. The explicit Paste HTML button takes the source.
fn paste_html(app: &mut MailApp) -> Result<(), String> {
    let board = app.services.clipboard.as_ref();
    let source = board
        .and_then(|b| b.text())
        .filter(|s| markup(s))
        .or_else(|| board.and_then(|b| b.html()))
        .ok_or_else(|| tl!("Copy an HTML signature or its source first.").to_string())?;
    Target::capture(app).stage(app, &source)
}

/// Shared by the toolbar and the rich editor, including its context menu.
pub(crate) fn paste(app: &mut MailApp, params: Value) {
    let result = insert(app, params);
    if let Err(why) = result {
        refuse(app, why);
    }
}

fn insert(app: &mut MailApp, params: Value) -> Result<(), String> {
    app.signature_note = None;
    if let Some(html) = params.get("html").and_then(Value::as_str)
        && (app.session.signature_edit.is_none() || (whole(app) && layout(html)))
    {
        return Target::capture(app).stage(app, html);
    }
    if app.session.signature_edit.is_none() {
        if params.get("text").and_then(Value::as_str).is_some_and(|s| s.chars().nth(MAX_TEXT).is_some()) {
            return Err(tl!("A text signature is at most 10,000 characters.").into());
        }
        new_signature(app, "")?;
    }
    let reply = app.run("edit.paste", params)?;
    if reply.get("note").is_some() {
        app.signature_note = Some(Note { text: tl!("Some pictures were left out. Add them with Insert Picture.").into(), error: false });
    }
    Ok(())
}

/// Plain text supplied by a system paste is authoritative. The Paste button reads it itself.
pub(crate) fn from_clipboard(app: &mut MailApp, text: Option<String>) {
    if app.session.agent.is_some() || app.driven {
        return;
    }
    let board = app.services.clipboard.as_ref();
    let text = text.or_else(|| board.and_then(|b| b.text()).map(|s| s.replace("\r\n", "\n"))).unwrap_or_default();
    let html = board.and_then(|b| b.html()).filter(|h| !h.trim().is_empty());
    if whole(app) && markup(&text) {
        if let Err(why) = Target::capture(app).stage(app, &text) {
            refuse(app, why);
        }
    } else if ((html.is_none() && text.is_empty()) || html.as_deref().is_some_and(crate::compose::editor::pictures_only))
        && let Some(png) = board.and_then(|b| b.image())
    {
        if app.session.signature_edit.is_none()
            && let Err(why) = new_signature(app, "")
        {
            return refuse(app, why);
        }
        super::add_picture(app, json!({"data": files::base64_lite::encode(&png), "file": "picture.png"}));
    } else if let Some(html) = html {
        paste(app, json!({"html": html, "text": text}));
    } else if !text.is_empty() {
        paste(app, json!({"text": text}));
    } else {
        refuse(app, tl!("Copy a signature first.").into());
    }
}

/// On a first visit there is no body to focus yet. A paste here starts the first signature.
pub(super) fn empty_paste(app: &mut MailApp, ui: &Ui) {
    if app.dialog.is_none()
        && app.signature_import.is_none()
        && ui.memory(|m| m.focused().is_none())
        && let Some(text) = ui.input(|i| {
            i.events.iter().find_map(|e| match e {
                Event::Paste(text) => Some(Some(text.clone())),
                Event::PasteImage(_) => Some(None),
                _ => None,
            })
        })
    {
        from_clipboard(app, text);
    }
}

pub(super) fn toolbar(app: &mut MailApp, ui: &mut Ui, rich: bool) {
    if app.session.agent.is_some() || app.driven || (app.services.clipboard.is_none() && app.services.file_dialog.is_none()) {
        return;
    }
    ui.horizontal_wrapped(|ui| {
        if app.services.clipboard.is_some() {
            if rich && ui.button(tl!("Paste")).on_hover_text(tl!("Paste with formatting and links")).clicked() {
                from_clipboard(app, None);
            }
            if ui.button(tl!("Paste HTML")).on_hover_text(tl!("Preview copied HTML or HTML source as the whole signature")).clicked()
                && let Err(why) = paste_html(app)
            {
                refuse(app, why);
            }
        }
        if app.services.file_dialog.is_some()
            && ui.button(tl!("Import HTML…")).on_hover_text(tl!("Copy an .htm or .html file once. Use File to keep a link instead.")).clicked()
            && let Err(why) = choose_file(app)
        {
            refuse(app, why);
        }
    });
}

fn apply(app: &mut MailApp, pending: &Import) -> Result<(), String> {
    pending.target.check(app)?;
    if pending.target.before.is_none() {
        new_signature(app, "")?;
    }
    app.run("signature.html", json!({"html":pending.candidate.html(), "import":true}))?;
    Ok(())
}

pub(super) fn preview(app: &mut MailApp, ui: &mut Ui, t: &Tokens) {
    let Some(pending) = app.signature_import.take() else { return };
    if let Err(why) = pending.target.check(app) {
        return refuse(app, why);
    }
    if let Some(name) = pending.target.name() {
        ui.label(crate::i18n::fmt(tl!("Replace “{name}” and its unsaved edits with this signature?"), &[("name", name)]));
    } else {
        ui.label(tl!("Create a signature from this preview?"));
    }
    if pending.pictures {
        ui.colored_label(t.orange, tl!("Only embedded pictures are included. Logos linked to local files or the original message may be missing. Recipients decide whether to load web pictures."));
    }
    let (use_it, cancel) = ui.horizontal(|ui| (ui.button(tl!("Use signature")).clicked(), ui.button(tl!("Cancel")).clicked())).inner;
    if use_it {
        if let Err(why) = apply(app, &pending) {
            refuse(app, why);
        }
    } else if !cancel {
        ui.push_id("signature_import_preview", |ui| preview_signature(app, ui, t, &pending.candidate));
        app.signature_import = Some(pending);
    }
}
