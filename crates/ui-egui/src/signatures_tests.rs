// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! File › Signatures' formatting bar is the Message tab's Basic Text group (#580): every one of
//! its controls, showing what the selection of the open signature is and acting on it, with the
//! keyboard left in the signature after a click. Driven in a window without a window.

use egui::{Event, Key, Modifiers, Pos2, Rect, Shape, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;
use mailcraft_engine::Session;
use mailcraft_model::rich::{Align, ListKind};
use serde_json::json;

use crate::compose::editor;
use crate::ribbon::{basic_text, hit_id, look_now};
use crate::{MailApp, Services};

/// Wednesday 2026-10-14 16:00 UTC.
const NOW: i64 = 1_791_993_600;

type Window = Harness<'static, MailApp>;

/// File › Signatures with the sample's "Standard" open ("Avery Quinn", "Lumen Studio") and a
/// message being written behind it.
fn signature_page() -> Window {
    let mut a = MailApp::new(Session::at(mailcraft_engine::sample::mailbox(NOW, 0), NOW, 0), Services::default());
    a.autosave = false;
    a.execute("mail.new", json!({})).unwrap();
    a.execute("ui.backstage", json!({"value": true, "page": "signatures"})).unwrap();
    let mut h = Harness::builder().with_accessibility_check(false).allow_missing_glyphs().with_size(vec2(1280.0, 1800.0)).build_ui_state(
        |ui, app: &mut MailApp| {
            let ctx = ui.ctx().clone();
            app.logic(&ctx);
            app.ui(ui);
        },
        a,
    );
    h.run_steps(3);
    // The sample's reminders would stand over the page.
    h.state_mut().execute("ui.dismissReminder", json!({"all": true})).unwrap();
    h.run_steps(2);
    h
}

fn click(h: &mut Window, at: Pos2) {
    h.event(Event::PointerMoved(at));
    h.step();
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.step();
    }
    h.run_steps(1);
}

fn key_with(h: &mut Window, modifiers: Modifiers, key: Key) {
    for pressed in [true, false] {
        h.event(Event::Key { key, physical_key: None, pressed, repeat: false, modifiers });
        h.step();
    }
    h.run_steps(1);
}

fn type_in(h: &mut Window, text: &str) {
    h.event(Event::Text(text.into()));
    h.run_steps(2);
}

/// The control of the signature's bar called `key` (as the ribbon calls it), where it was drawn.
fn button(h: &Window, key: &str) -> Rect {
    h.state().hit.rect("signatureBar", hit_id(key)).unwrap_or_else(|| panic!("no {key} on the signature's bar"))
}

/// A click on the control of the bar called `key`.
fn press(h: &mut Window, key: &str) {
    let at = button(h, key).center();
    click(h, at);
    h.run_steps(2);
}

/// A click at the start of the signature's text: the caret there, and the keyboard.
fn into_text(h: &mut Window) {
    let r = h.state().hit.rect("signatureBody", 0).unwrap();
    click(h, r.min + vec2(1.0, 8.0));
    assert!(editor::has_focus(&h.ctx));
}

fn edited(h: &Window) -> &mailcraft_model::RichBody {
    &h.state().session.signature_edit.as_ref().unwrap().body
}

fn message(h: &Window) -> String {
    h.state().session.compose.as_ref().unwrap().body.plain()
}

struct Copied {
    text: &'static str,
    html: &'static str,
}

impl crate::RichClipboard for Copied {
    fn put(&self, _: &str, _: &str) -> Result<(), String> {
        Err("read only".into())
    }

    fn text(&self) -> Option<String> {
        Some(self.text.into())
    }

    fn html(&self) -> Option<String> {
        Some(self.html.into())
    }
}

fn choose_button(h: &mut Window, name: &str) {
    let at = h.get_by_role_and_label(egui::accesskit::Role::Button, name).rect().center();
    click(h, at);
    h.run_steps(3);
}

const LAYOUT: &str = r#"<table><tr><td><b>Ada</b></td><td><a href="https://example.org/">Studio</a></td></tr></table>"#;

#[test]
fn a_partial_signature_paste_keeps_the_link_and_bold_and_undo_restores_the_selection() {
    let mut h = signature_page();
    let behind = message(&h);
    let before = edited(&h).plain();
    h.state_mut().services.clipboard = Some(Box::new(Copied { text: "Ada Studio", html: r#"<b>Ada</b> <a href="https://example.org/">Studio</a>"# }));
    h.run_steps(3);
    into_text(&mut h);
    h.state_mut().execute("compose.select", json!({"from": 0, "to": 5})).unwrap();
    h.event(Event::Paste("Ada Studio".into()));
    h.run_steps(3);
    assert!(h.state().signature_import.is_none());
    assert!(edited(&h).plain().contains("Quinn"));
    assert!(edited(&h).text().style_at(1).bold);
    assert!(mailcraft_engine::mime::rich::to_html(edited(&h).text()).contains("https://example.org/"));
    key_with(&mut h, Modifiers::COMMAND, Key::Z);
    assert_eq!(edited(&h).plain(), before);
    assert_eq!(message(&h), behind);
}

#[test]
fn a_whole_signature_paste_prefers_the_table_to_its_bitmap_and_can_be_cancelled_or_reverted() {
    let mut h = signature_page();
    h.state_mut().services.clipboard = Some(Box::new(Copied { text: "Ada Studio", html: LAYOUT }));
    h.run_steps(3);
    into_text(&mut h);
    let saved = edited(&h).plain();
    type_in(&mut h, "Dr ");
    let draft = edited(&h).plain();
    key_with(&mut h, Modifiers::COMMAND, Key::A);
    h.event(Event::PasteImage(std::sync::Arc::new(egui::ColorImage::from_rgba_unmultiplied([2, 2], &[255; 16]))));
    h.run_steps(3);
    assert!(h.state().signature_import.is_some());
    assert_eq!(edited(&h).plain(), draft);
    choose_button(&mut h, "Cancel");
    assert!(h.state().signature_import.is_none());
    assert_eq!(edited(&h).plain(), draft);
    choose_button(&mut h, "Paste");
    choose_button(&mut h, "Use signature");
    let e = h.state().session.signature_edit.as_ref().unwrap();
    assert_eq!(e.signature.html(), Some(LAYOUT));
    assert!(e.dirty && e.signature.pictures().is_empty());
    assert_eq!(h.state().session.mailbox.signature("Standard").unwrap().plain(), saved);
    choose_button(&mut h, "Revert to saved");
    assert_eq!(edited(&h).plain(), saved);
    assert!(!h.state().session.signature_edit.as_ref().unwrap().dirty);
}

#[test]
fn paste_html_on_first_setup_uses_literal_markup_even_when_the_clipboard_offers_syntax_colouring() {
    let mut h = signature_page();
    h.state_mut().execute("signature.remove", json!({"name":"Standard"})).unwrap();
    h.state_mut().services.clipboard = Some(Box::new(Copied { text: LAYOUT, html: "<span>&lt;table&gt;</span>" }));
    h.run_steps(3);
    choose_button(&mut h, "Paste HTML");
    assert!(h.state().session.mailbox.signatures.is_empty());
    assert!(h.state().signature_import.is_some());
    choose_button(&mut h, "Use signature");
    choose_button(&mut h, "Save");
    let mailbox = &h.state().session.mailbox;
    let name = &mailbox.default_account().unwrap().signature;
    assert_eq!(mailbox.signature(name).unwrap().html(), Some(LAYOUT));
}

#[test]
fn a_delayed_html_picker_never_replaces_an_edit_made_while_it_was_open() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("signature.html");
    std::fs::write(&path, LAYOUT).unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    let rx = std::cell::RefCell::new(Some(rx));
    let mut h = signature_page();
    h.state_mut().services.file_dialog = Some(Box::new(move |_| rx.borrow_mut().take().unwrap()));
    h.run_steps(3);
    choose_button(&mut h, "Import HTML…");
    h.state_mut().execute("compose.type", json!({"text": "New words"})).unwrap();
    let edited_while_open = edited(&h).plain();
    tx.send(Some(vec![path.to_str().unwrap().into()])).unwrap();
    assert!(crate::files::poll(h.state_mut()).unwrap().is_err());
    assert!(h.state().signature_import.is_none());
    assert_eq!(edited(&h).plain(), edited_while_open);
}

#[test]
fn pasting_a_literal_html_table_into_an_empty_setup_needs_no_existing_signature() {
    let mut h = signature_page();
    h.state_mut().execute("signature.remove", json!({"name":"Standard"})).unwrap();
    h.ctx.memory_mut(|m| m.stop_text_input());
    h.run_steps(3);
    h.event(Event::Paste(LAYOUT.into()));
    h.run_steps(3);
    assert!(h.state().signature_import.is_some());
    assert!(h.state().session.mailbox.signatures.is_empty());
    choose_button(&mut h, "Cancel");
    assert!(h.state().session.mailbox.signatures.is_empty());
}

#[test]
fn importing_an_html_file_keeps_the_previewed_copy_independent_of_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("signature.htm");
    std::fs::write(&path, LAYOUT).unwrap();
    let chosen = path.to_str().unwrap().to_string();
    let mut h = signature_page();
    h.state_mut().services.file_dialog = Some(Box::new(move |req| {
        assert_eq!(req, crate::files::FileDialogRequest::Open { purpose: "signatureHtml".into() });
        let (tx, rx) = std::sync::mpsc::channel();
        tx.send(Some(vec![chosen.clone()])).unwrap();
        rx
    }));
    h.run_steps(3);
    choose_button(&mut h, "Import HTML…");
    assert!(h.state().signature_import.is_some());
    std::fs::write(path, "<p>This file changed.</p>").unwrap();
    choose_button(&mut h, "Use signature");
    choose_button(&mut h, "Save");
    assert_eq!(h.state().session.mailbox.signature("Standard").unwrap().html(), Some(LAYOUT));
    assert!(h.state().ui.signature_files.is_empty());
}

/// Everything the last frame painted, one shape after another.
fn painted(h: &Window) -> Vec<Shape> {
    fn add(shape: &Shape, out: &mut Vec<Shape>) {
        match shape {
            Shape::Vec(shapes) => shapes.iter().for_each(|s| add(s, out)),
            other => out.push(other.clone()),
        }
    }
    let mut out = Vec::new();
    h.output().shapes.iter().for_each(|s| add(&s.shape, &mut out));
    out
}

/// The controls of the bar drawn as on: those of the Basic Text group that run a command and have
/// the ribbon's "checked" fill painted over them.
fn shown_on(h: &Window) -> Vec<&'static str> {
    let fill = crate::theme::Tokens::get(&h.ctx).checked;
    let rects: Vec<Rect> = painted(h)
        .into_iter()
        .filter_map(|s| match s {
            Shape::Rect(r) if r.fill == fill => Some(r.rect),
            _ => None,
        })
        .collect();
    basic_text(&look_now(h.state()))
        .into_iter()
        .filter(|item| item.command.is_some())
        .filter(|item| h.state().hit.rect("signatureBar", hit_id(item.key)).is_some_and(|b| rects.contains(&b)))
        .map(|item| item.key)
        .collect()
}

#[test]
fn the_signature_bar_offers_every_basic_text_control_of_the_message_tab() {
    let mut h = signature_page();
    // The Message tab's group is the one list the bar is drawn from.
    h.state_mut().ui.tab = "Message".into();
    let tab = crate::ribbon::describe(h.state());
    let group = tab.groups.iter().find(|g| g.title == "Basic Text").unwrap();
    assert_eq!(group.items, basic_text(&look_now(h.state())));
    // Each of its buttons is on the bar, in the group's order, along one row under the first.
    let commands: Vec<&str> = group.items.iter().filter(|i| i.command.is_some()).map(|i| i.key).collect();
    assert_eq!(commands.len(), 11);
    let rects: Vec<Rect> = commands.iter().map(|key| button(&h, key)).collect();
    for pair in rects.windows(2) {
        assert!(pair[0].max.x <= pair[1].min.x && (pair[0].center().y - pair[1].center().y).abs() < 0.5, "{pair:?}");
    }
    // Its menus are the bar's Font, Size, Colour and Highlight, and the rest of the first row is as
    // it was.
    let menus: Vec<&str> = group.items.iter().filter(|i| i.menu.is_some()).map(|i| i.key).collect();
    assert_eq!(menus, ["font", "fontSize", "fontColor", "highlight"]);
    for label in ["Font", "Size", "Colour", "Highlight", "Link", "Insert Picture"] {
        let at = h.get_by_label(label).rect();
        assert!(at.max.y <= rects[0].min.y, "{label} is above the row of buttons");
    }
    // Each button's tooltip names it, with its own key: three that run one command say three.
    let tips = [
        ("format.bold", "Bold (Mod+B)"),
        ("format.alignLeft", "Align Left (Mod+L)"),
        ("format.alignCenter", "Center (Mod+E)"),
        ("format.alignRight", "Align Right (Mod+R)"),
        ("format.bullets", "Bullets"),
        ("format.clear", "Clear All Formatting"),
    ];
    for (key, tip) in tips {
        h.event(Event::PointerMoved(button(&h, key).center()));
        h.run_steps(4);
        let tip = crate::widgets::key_text(tip);
        // The tooltip, besides the button itself when its name is the tooltip's (Bullets).
        let buttons = h.query_all_by_role_and_label(egui::accesskit::Role::Button, &tip).count();
        assert!(h.query_all_by_label(&tip).count() > buttons, "{key}: no tooltip {tip:?}");
    }
}

#[test]
fn a_screen_reader_names_each_button_of_the_signature_bar_as_the_ribbon_does() {
    let h = signature_page();
    let items = basic_text(&look_now(h.state()));
    let named: Vec<(&str, String)> = items.iter().filter(|i| i.command.is_some()).map(|i| (i.key, i.name())).collect();
    assert_eq!(named.len(), 11);
    for (key, name) in named {
        let (at, drawn) = (h.get_by_role_and_label(egui::accesskit::Role::Button, &name).rect(), button(&h, key));
        assert!((at.center() - drawn.center()).length() < 0.5, "{key}: {name:?} is said where the button is drawn");
    }
}

#[test]
fn bullets_from_the_signature_bar_make_the_open_signature_a_list_item() {
    let mut h = signature_page();
    let before = message(&h);
    into_text(&mut h);
    press(&mut h, "format.bullets");
    let lists: Vec<ListKind> = edited(&h).text().paragraphs().iter().map(|p| p.list).collect();
    assert_eq!(lists, [ListKind::Bullet, ListKind::None]);
    assert!(h.state().session.signature_edit.as_ref().unwrap().dirty);
    // Numbering, then the indent both ways, act on the same line.
    press(&mut h, "format.numbering");
    assert_eq!(edited(&h).text().paragraphs()[0].list, ListKind::Numbered);
    press(&mut h, "format.indent");
    assert_eq!(edited(&h).text().paragraphs()[0].level, 1);
    press(&mut h, "format.outdent");
    assert_eq!(edited(&h).text().paragraphs()[0].level, 0);
    assert_eq!(message(&h), before, "the message behind is not touched");
}

#[test]
fn the_signature_bar_shows_what_the_selection_is() {
    let mut h = signature_page();
    into_text(&mut h);
    assert_eq!(shown_on(&h), ["format.alignLeft"]);
    key_with(&mut h, Modifiers::COMMAND, Key::E);
    key_with(&mut h, Modifiers::COMMAND, Key::B);
    h.run_steps(1);
    assert_eq!(shown_on(&h), ["format.bold", "format.alignCenter"]);
    // A list item is always left.
    h.state_mut().run("format.numbering", json!({})).unwrap();
    h.run_steps(2);
    assert_eq!(shown_on(&h), ["format.bold", "format.numbering", "format.alignLeft"]);
    // Over both lines, an item and a line that is none: only that both are left.
    key_with(&mut h, Modifiers::COMMAND, Key::A);
    assert_eq!(shown_on(&h), ["format.alignLeft"]);
}

#[test]
fn clear_formatting_on_the_signature_bar_leaves_plain_left_text() {
    let mut h = signature_page();
    into_text(&mut h);
    key_with(&mut h, Modifiers::COMMAND, Key::A);
    for (command, params) in [("format.bold", json!({})), ("format.underline", json!({})), ("format.align", json!({"value": "right"}))] {
        h.state_mut().run(command, params).unwrap();
    }
    key_with(&mut h, Modifiers::COMMAND, Key::End);
    h.state_mut().run("format.bullets", json!({})).unwrap();
    key_with(&mut h, Modifiers::COMMAND, Key::A);
    press(&mut h, "format.clear");
    let text = edited(&h).text();
    assert_eq!(text.to_plain(), "Avery Quinn\nLumen Studio");
    assert!(!text.has_formatting(), "{:?}", text.paragraphs());
    assert!(text.paragraphs().iter().all(|p| p.align == Align::Left && p.list == ListKind::None));
}

#[test]
fn centre_from_the_signature_bar_is_shown_in_the_preview_as_sent() {
    let mut h = signature_page();
    // Where the preview as recipients see it starts each of the two lines: under the sample
    // reply's own line, which only the preview has.
    let starts = |h: &Window| {
        let texts: Vec<(Pos2, String)> = painted(h)
            .into_iter()
            .filter_map(|s| match s {
                Shape::Text(t) => Some((t.pos + t.galley.rect.min.to_vec2(), t.galley.text().to_string())),
                _ => None,
            })
            .collect();
        let reply = texts.iter().find(|(_, text)| text.starts_with("Thanks, Thursday")).expect("the preview").0.y;
        let at =
            |line: &str| texts.iter().find(|(at, text)| text == line && at.y > reply).unwrap_or_else(|| panic!("{line} is not in the preview")).0.x;
        (at("Avery Quinn"), at("Lumen Studio"))
    };
    let (name, studio) = starts(&h);
    assert!((name - studio).abs() < 0.5);
    into_text(&mut h);
    press(&mut h, "format.alignCenter");
    assert_eq!(edited(&h).text().paragraphs()[0].align, Align::Center);
    h.run_steps(2);
    let (centred, left) = starts(&h);
    assert!((left - studio).abs() < 0.5, "the second line stays left");
    assert!(centred > name + 100.0, "the first line is centred in the preview: {centred} from {name}");
    // As it is sent.
    let e = h.state().session.signature_edit.as_ref().unwrap();
    let mut sig = e.signature.clone();
    sig.set_body(e.body.text().clone()).unwrap();
    let html = mailcraft_engine::mime::rich::signature_html(&sig, &|p| format!("sig-{}@x.invalid", p.id));
    assert!(html.contains("<div style=\"text-align:center\">Avery Quinn</div>"), "{html}");
}

#[test]
fn typing_goes_on_in_the_signature_after_a_bar_button() {
    let mut h = signature_page();
    let before = message(&h);
    into_text(&mut h);
    for key in ["format.bold", "format.alignRight", "format.bullets", "format.clear"] {
        press(&mut h, key);
        assert!(editor::has_focus(&h.ctx), "the keyboard is back in the signature after {key}");
    }
    press(&mut h, "format.italic");
    type_in(&mut h, "Dr ");
    let text = edited(&h).text();
    assert_eq!(text.to_plain(), "Dr Avery Quinn\nLumen Studio");
    assert!(text.style_at(1).italic);
    assert_eq!(message(&h), before, "nothing went into the message behind");
}

/// Whether the keyboard is in the open signature's text (a body, and not the message's).
fn in_signature(h: &Window) -> bool {
    h.ctx.memory(|m| m.focused()).is_some_and(|id| editor::is_body(&h.ctx, id) && id != editor::id(h.state()))
}

/// The message's own format (HTML, Plain Text) gives the keyboard back to the message even while
/// a signature is open (a message written in a window of its own, #286), and the request waits
/// for the message's editor to be able to take it; what edits the signature gives it back to the
/// signature.
#[test]
fn the_messages_format_gives_the_keyboard_to_the_message_not_the_open_signature() {
    let mut h = signature_page();
    into_text(&mut h);
    let compose = h.state().session.compose_id();
    assert!(compose.is_some());
    h.state_mut().run("format.bold", json!({})).unwrap();
    assert!(h.state().signature_focus_wanted && h.state().body_focus_wanted.is_none());
    h.run_steps(2);
    assert!(in_signature(&h));
    h.state_mut().run("compose.formatPlain", json!({})).unwrap();
    assert!(!h.state().signature_focus_wanted, "the signature isn't asked to take the keyboard");
    assert_eq!(h.state().body_focus_wanted, compose);
    h.run_steps(2);
    assert_eq!(h.state().body_focus_wanted, compose, "kept while the message can't take it");
    h.state_mut().execute("ui.backstage", json!({"value": false})).unwrap();
    h.run_steps(3);
    assert_eq!(h.ctx.memory(|m| m.focused()), Some(editor::id(h.state())), "the message has the keyboard");
}

/// A close of the signature that is refused (it has changes, and isn't told to discard them)
/// leaves it open, and its request for the keyboard with it.
#[test]
fn a_refused_close_leaves_the_signature_its_request_for_the_keyboard() {
    let mut h = signature_page();
    into_text(&mut h);
    type_in(&mut h, "x");
    h.state_mut().run("format.bold", json!({})).unwrap();
    assert!(h.state().session.signature_edit.as_ref().is_some_and(|e| e.dirty), "the signature has changes");
    assert!(h.state().signature_focus_wanted);
    h.ctx.memory_mut(|m| m.stop_text_input());
    assert!(h.state_mut().execute("signature.close", json!({})).is_err(), "a changed signature isn't closed without discard");
    assert!(h.state().session.signature_edit.is_some(), "it is still open");
    assert!(h.state().signature_focus_wanted, "and still asks for the keyboard");
    h.run_steps(2);
    assert!(in_signature(&h), "which it takes");
}

/// A signature closed before its editor took the keyboard back (Escape, `signature.close`)
/// leaves no request for the next one opened.
#[test]
fn a_signature_closed_before_it_took_the_keyboard_back_leaves_nothing_for_the_next() {
    let mut h = signature_page();
    into_text(&mut h);
    h.state_mut().run("format.bold", json!({})).unwrap();
    assert!(h.state().signature_focus_wanted);
    // Closed (as a script or the control channel closes it, between frames): the request goes
    // with it at once, before the page opens the first signature again.
    h.state_mut().execute("signature.close", json!({"discard": true})).unwrap();
    assert!(!h.state().signature_focus_wanted, "closing it takes the request with it");
    h.ctx.memory_mut(|m| m.stop_text_input());
    // Opened again over a request of its own: the request goes too.
    h.state_mut().execute("signature.open", json!({"name": "Standard"})).unwrap();
    h.state_mut().run("format.bold", json!({})).unwrap();
    assert!(h.state().signature_focus_wanted);
    h.state_mut().execute("signature.open", json!({"name": "Standard"})).unwrap();
    assert!(!h.state().signature_focus_wanted, "nor is one left for the signature opened next");
    h.run_steps(3);
    assert!(!in_signature(&h), "the signature opened again doesn't take the keyboard by itself");
    h.state_mut().execute("signature.close", json!({"discard": true})).unwrap();
    h.state_mut().execute("ui.backstage", json!({"value": false})).unwrap();
    h.ctx.memory_mut(|m| m.stop_text_input());
    h.run_steps(2);
    assert!(!h.state().signature_focus_wanted);
    h.state_mut().execute("ui.backstage", json!({"value": true, "page": "signatures"})).unwrap();
    h.run_steps(3);
    assert!(h.state().session.signature_edit.is_some(), "a signature is open again");
    assert!(!in_signature(&h), "it doesn't take the keyboard by itself");
}
