// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Owner controls and in-memory tracking history for the current mailbox.

use egui::{Rect, Sense};
use mailcraft_engine::list::Row;
use mailcraft_model::{FolderKind, Message};
use serde_json::{Value, json};

use super::*;

pub(crate) struct History {
    opening: u64,
    mailbox: Option<PathBuf>,
    tracker: Arc<dyn Tracker>,
    entries: Vec<Entry>,
    waiting: Option<Answer>,
}

impl History {
    fn current(&self, s: &Session) -> bool {
        s.prefs.open_tracking
            && self.opening == s.openings()
            && self.mailbox == s.path
            && s.open_tracker.as_ref().is_some_and(|t| Arc::ptr_eq(t, &self.tracker))
    }
}

fn history(app: &mut MailApp) -> Option<&mut History> {
    let s = &app.session;
    if !s.prefs.open_tracking {
        return None;
    }
    if app.tracking_history.as_ref().is_none_or(|h| !h.current(s)) {
        app.tracking_history =
            Some(History { opening: s.openings(), mailbox: s.path.clone(), tracker: s.open_tracker.clone()?, entries: Vec::new(), waiting: None });
    }
    app.tracking_history.as_mut()
}

pub(super) fn remember(app: &mut MailApp, snapshot: &Snapshot) {
    let allowed = |e: &&Entry| app.session.mailbox.accounts.iter().any(|a| eligible(a) && a.email.eq_ignore_ascii_case(&e.sender));
    let mut entries: Vec<_> = snapshot.entries.iter().take(100).filter(allowed).cloned().collect();
    entries.sort_by_key(|e| std::cmp::Reverse(e.created));
    if let Some(h) = history(app) {
        h.entries = entries;
        h.waiting = None;
    }
}

/// No timer and no network activity from rendering or hovering a row.
pub(crate) fn checked_mail(app: &mut MailApp, account: Id) {
    let s = &app.session;
    if !s.prefs.open_tracking || s.prefs.offline || !s.mailbox.account(account).is_some_and(eligible) {
        return;
    }
    if let Some(w) = &mut app.tracking_window
        && w.still_here(s)
    {
        if w.paired && w.waiting.is_none() {
            w.waiting = Some(w.tracker.refresh());
        }
        return;
    }
    if let Some(h) = history(app)
        && h.waiting.is_none()
        && h.tracker.paired()
    {
        h.waiting = Some(h.tracker.refresh());
    }
}

pub(crate) fn poll_history(app: &mut MailApp, ctx: &egui::Context) {
    let Some(h) = &mut app.tracking_history else { return };
    if !h.current(&app.session) {
        app.tracking_history = None;
        return;
    }
    let Some(reply) = &h.waiting else { return };
    match reply.try_recv() {
        Ok(Ok(snapshot)) => remember(app, &snapshot),
        Err(TryRecvError::Empty) => ctx.request_repaint_after(Duration::from_millis(150)),
        Ok(Err(_)) | Err(TryRecvError::Disconnected) => h.waiting = None,
    }
}

pub(crate) fn owner(app: &mut MailApp, params: &Value) -> Result<Value, String> {
    let watch = app.secret_watch();
    if watch.driven || watch.captured || app.session.agent.is_some() || app.session.scripted || app.session.open_tracker.is_none() {
        return Err(tl!("Open tracking is unavailable on this computer.").into());
    }
    if params.as_object().is_some_and(|o| o.is_empty()) && app.session.prefs.open_tracking {
        super::open(app);
        return Ok(json!({}));
    }
    let (Some(enabled), Some(automatic)) = (params["enabled"].as_bool(), params["automatic"].as_bool()) else {
        return Err(tl!("Check your tracking options.").into());
    };
    let s = &mut app.session;
    s.prefs.open_tracking = enabled;
    s.prefs.track_by_default = enabled && automatic;
    if !enabled {
        for c in s.compose.iter_mut().chain(&mut s.composing) {
            c.track_opens = false;
            c.tracking_override = None;
        }
        app.tracking_window = None;
        app.tracking_history = None;
    }
    Ok(json!({"enabled": enabled, "automatic": s.prefs.track_by_default}))
}

pub(crate) fn options(app: &mut MailApp, ui: &mut Ui, t: &Tokens) {
    if app.session.open_tracker.is_none() {
        return;
    }
    let mut on = app.session.prefs.open_tracking;
    let mut automatic = app.session.prefs.track_by_default;
    let mut changed = ui.checkbox(&mut on, tl!("Enable open tracking")).changed();
    ui.indent("personal_tracking_options", |ui| {
        changed |= ui.add_enabled(on, egui::Checkbox::new(&mut automatic, tl!("Track all new messages, replies and forwards by default"))).changed();
        ui.colored_label(
            t.text_dim,
            tl!("Requires a paired Microsoft 365 work or school account. Change Track opens on any message before sending."),
        );
        ui.colored_label(
            t.text_dim,
            tl!("Tracking history refreshes when MailCraft checks mail. Turning tracking off pauses tracked messages in the Outbox."),
        );
        if changed {
            let _ = app.run("ui.openTracking", json!({"enabled": on, "automatic": automatic}));
        }
        if ui.add_enabled(on, egui::Button::new(tl!("Set up tracking or view history"))).clicked() {
            let _ = app.run("ui.openTracking", json!({}));
        }
    });
    ui.separator();
}

fn matches_message(s: &Session, m: &Message, entry: &Entry) -> bool {
    let Some(a) = s.mailbox.account(m.account).filter(|a| a.email.eq_ignore_ascii_case(&entry.sender) && eligible(a)) else { return false };
    if s.mailbox.folder_of_kind(a.id, FolderKind::Sent) == Some(m.folder) && a.is_own(&m.from.email) {
        return entry.image_id.len() == 32 && m.header("x-mailcraft-tracking").is_some_and(|value| value.trim() == entry.image_id);
    }
    !entry.source_id.is_empty()
        && entry.source_id == m.message_id
        && !entry.source_from.is_empty()
        && entry.source_from.eq_ignore_ascii_case(&m.from.email)
}

fn report<'a>(app: &'a MailApp, m: &Message, row: Option<&Row>) -> Option<&'a Entry> {
    let h = app.tracking_history.as_ref()?;
    if !h.current(&app.session) || app.driven || app.session.agent.is_some() || app.secret_watch().captured {
        return None;
    }
    h.entries.iter().find(|entry| {
        matches_message(&app.session, m, entry)
            || row.is_some_and(|r| {
                r.members.iter().chain(&r.others).take(64).any(|id| {
                    *id != m.id
                        && app
                            .session
                            .mailbox
                            .message(*id)
                            .is_some_and(|other| other.account == m.account && matches_message(&app.session, other, entry))
                })
            })
    })
}

pub(crate) fn has_report(app: &MailApp, m: &Message) -> bool {
    report(app, m, None).is_some()
}

fn badge(ui: &Ui, t: &Tokens, at: Rect, id: egui::Id, loads: u64) -> egui::Response {
    let response = ui.interact(at, id, Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
    let color = if loads > 0 { t.accent_text } else { t.text_dim };
    let p = ui.painter();
    if response.hovered() || response.has_focus() {
        p.rect_filled(at, 4.0, t.hover);
    }
    let center = egui::pos2(at.left() + 8.0, at.center().y);
    p.circle_stroke(center, 5.4, egui::Stroke::new(1.35, color));
    if loads > 0 {
        p.circle_filled(center, 2.6, color);
    }
    let number = if loads > 9 { "9+".to_string() } else { loads.to_string() };
    p.text(egui::pos2(at.right() - 1.0, center.y), egui::Align2::RIGHT_CENTER, number, semibold(11.0), color);
    let label = load_count(loads);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &label));
    response.on_hover_text(label)
}

pub(crate) fn mark(app: &MailApp, ui: &Ui, m: &Message, row: Option<&Row>, at: Rect, place: &'static str) -> bool {
    let Some(entry) = report(app, m, row) else { return false };
    let t = Tokens::get(ui.ctx());
    let loads = entry.recipients.iter().fold(0u64, |n, r| n.saturating_add(r.loads));
    let id = ui.scope_id().with(("tracking", place, m.id, row.map(|r| r.copy)));
    let response = badge(ui, &t, at, id, loads);
    egui::Popup::menu(&response).show(|ui| {
        ui.set_width(286.0);
        ui.vertical(|ui| {
            ui.label(RichText::new(shown(&entry.subject, 120)).strong());
            ui.separator();
            egui::ScrollArea::vertical().max_height(280.0).show(ui, |ui| {
                report_details(ui, &t, entry, |when| date(&app.session, m.account, when));
            });
        });
    });
    true
}
