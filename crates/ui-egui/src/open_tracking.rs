// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Personal desktop's opt-in tracking report and mail-check refresh.
//! The report contains text and image-load times. Nothing in it is opened or fetched.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::TryRecvError;
use std::time::Duration;

use egui::{RichText, Ui};
use mailcraft_engine::Session;
use mailcraft_engine::tracking::{self, Answer, Entry, Snapshot, Tracker};
use mailcraft_model::{Account, Id};
use mailcraft_names::shown;
use zeroize::Zeroizing;

use crate::MailApp;

use crate::i18n::fmt;
use crate::theme::{Tokens, paint_clipped, regular, semibold};

mod indicators;
pub(crate) use indicators::{History, checked_mail, has_report, mark, options, owner, poll_history};

pub(crate) struct Window {
    opening: u64,
    mailbox: Option<PathBuf>,
    tracker: Arc<dyn Tracker>,
    account: Option<(Id, String)>,
    entries: Vec<Entry>,
    selected: usize,
    waiting: Option<Answer>,
    paired: bool,
    key: Zeroizing<String>,
    public_key: Option<String>,
    joining: bool,
    failed: bool,
    synced: bool,
    queued: bool,
}

fn eligible(a: &Account) -> bool {
    tracking::supported(a) && !a.email.is_empty()
}

impl Window {
    fn new(session: &Session, tracker: Arc<dyn Tracker>) -> Self {
        let mailbox = &session.mailbox;
        let account = mailbox
            .folder(session.view.folder)
            .and_then(|f| mailbox.account(f.account))
            .filter(|a| eligible(a))
            .or_else(|| mailbox.accounts.iter().find(|a| eligible(a)))
            .map(|a| (a.id, a.email.clone()));
        let paired = tracker.paired();
        let waiting = (paired && !session.prefs.offline && account.is_some()).then(|| tracker.refresh());
        Self {
            opening: session.openings(),
            mailbox: session.path.clone(),
            tracker,
            account,
            entries: Vec::new(),
            selected: 0,
            waiting,
            paired,
            key: Zeroizing::default(),
            public_key: None,
            joining: false,
            failed: false,
            synced: false,
            queued: false,
        }
    }

    fn still_here(&self, session: &Session) -> bool {
        self.opening == session.openings()
            && self.mailbox == session.path
            && session.open_tracker.as_ref().is_some_and(|t| Arc::ptr_eq(t, &self.tracker))
            && self
                .account
                .as_ref()
                .is_none_or(|(id, email)| session.mailbox.account(*id).is_some_and(|a| eligible(a) && a.email.eq_ignore_ascii_case(email)))
    }

    fn accept(&mut self, snapshot: Snapshot) {
        let Some((_, email)) = &self.account else { return };
        let mut entries = snapshot.entries;
        // Do not accept a display name, suffix match or another account's aliases.
        entries.retain(|e| e.sender.eq_ignore_ascii_case(email));
        entries.sort_by_key(|e| std::cmp::Reverse(e.created));
        // Refreshing an older message should leave its recipients in view when the
        // server returns newer messages as well. Counts and load times can change.
        self.selected = self
            .entries
            .get(self.selected)
            .and_then(|old| {
                entries.iter().position(|new| {
                    old.created == new.created
                        && old.subject == new.subject
                        && old.recipients.iter().map(|r| &r.address).eq(new.recipients.iter().map(|r| &r.address))
                })
            })
            .unwrap_or(0);
        self.entries = entries;
        self.paired = true;
        self.public_key = None;
        self.joining = false;
        self.synced = snapshot.synced;
        self.queued = snapshot.pending > 0;
        self.failed = false;
    }

    fn poll(&mut self, ctx: &egui::Context, app: &mut MailApp) {
        let Some(answer) = &self.waiting else { return };
        match answer.try_recv() {
            Err(TryRecvError::Empty) => {
                ctx.request_repaint_after(Duration::from_millis(150));
                return;
            }
            Ok(Ok(snapshot)) => {
                indicators::remember(app, &snapshot);
                self.accept(snapshot);
            }
            // Service errors can contain private data. Show only a fixed explanation.
            Ok(Err(_)) | Err(TryRecvError::Disconnected) => self.failed = true,
        }
        self.waiting = None;
    }

    fn pair(&mut self, ui: &mut Ui, t: &Tokens, interactive: bool) {
        let enabled = interactive && self.waiting.is_none();
        ui.horizontal_wrapped(|ui| {
            if ui.add_enabled(enabled, egui::Button::new(tl!("Use this PC as master"))).clicked() {
                forget_key(ui.ctx());
                self.key = Zeroizing::default();
                self.joining = false;
                self.public_key = self.tracker.master().ok();
                self.failed = self.public_key.is_none();
            }
            if ui.add_enabled(enabled, egui::Button::new(tl!("Pair with another PC"))).clicked() {
                self.joining = true;
                self.failed = false;
                self.public_key = None;
            }
        });
        if let Some(public) = &self.public_key {
            ui.label(tl!("Your private key is saved in Windows Credential Manager. Copy only the public verification key below to Cloudflare."));
            ui.label(tl!(
                "In Workers & Pages, open mailcraft-open-test, then Settings, Variables and Secrets. Set VERIFY_KEY to this public value and deploy."
            ));
            ui.colored_label(
                t.orange,
                tl!("Replacing an existing verification key disconnects previously paired PCs. Use this only for first setup."),
            );
            ui.monospace(public);
            ui.horizontal_wrapped(|ui| {
                if ui.add_enabled(enabled, egui::Button::new(tl!("Copy public verification key"))).clicked() {
                    ui.ctx().copy_text(public.clone());
                }
                if ui.add_enabled(enabled, egui::Button::new(tl!("Verify and activate"))).clicked() {
                    self.failed = false;
                    self.waiting = Some(self.tracker.activate());
                    ui.ctx().request_repaint();
                }
            });
            if self.failed {
                ui.colored_label(t.red, tl!("Activation failed. Check the public key and connection, then retry. Your saved key has not changed."));
            }
            return;
        }
        if !self.joining {
            ui.label(tl!("Choose master for your first PC. On other PCs, enter the private pairing key from Pair another PC on the master."));
            if self.failed {
                ui.colored_label(t.red, tl!("Could not create the master key. Check Windows Credential Manager."));
            }
            return;
        }
        ui.label(tl!("Pair this computer with the same private key on each device to share tracking history."));
        let label = ui.label(tl!("Pairing key"));
        let field = egui::TextEdit::singleline(&mut *self.key)
            .id(key_id())
            .password(true)
            .desired_width(f32::INFINITY)
            .interactive(enabled)
            .char_limit(65)
            .hint_text(tl!("64 hexadecimal characters"));
        crate::text_menu::secret(ui.add(field)).labelled_by(label.id);
        // An undo step must never restore a key after pairing or leaving the window.
        if let Some(mut state) = egui::TextEdit::load_state(ui.ctx(), key_id()) {
            state.clear_undoer();
            state.store(ui.ctx(), key_id());
        }
        if ui.add_enabled(enabled && valid_key(&self.key), egui::Button::new(tl!("Pair this computer"))).clicked() {
            forget_key(ui.ctx());
            self.failed = false;
            self.waiting = Some(self.tracker.pair(std::mem::take(&mut *self.key)));
            ui.ctx().request_repaint();
        }
        if self.failed {
            ui.colored_label(t.red, tl!("Couldn’t pair this computer. Check the key and your connection, then try again."));
        } else if !self.key.is_empty() && !valid_key(&self.key) {
            ui.colored_label(t.text_dim, tl!("Enter exactly 64 characters using 0–9 and A–F."));
        }
    }

    fn contents(&mut self, session: &Session, ui: &mut Ui, interactive: bool) {
        let t = Tokens::get(ui.ctx());
        ui.spacing_mut().item_spacing = egui::vec2(8.0, 7.0);
        ui.label(tl!("One message keeps Reply All available. Group counts measure image loads across all recipients. Queue times can differ from delivery times."));
        ui.label(RichText::new(tl!("Privacy proxies and scanners can load an image automatically. Image blocking can hide an open. A load does not confirm someone read the message.")).color(t.text_dim));
        ui.separator();
        let Some((account, email)) = &self.account else {
            ui.label(tl!("Open tracking requires a Microsoft 365 work or school account."));
            return;
        };
        if session.prefs.offline {
            ui.label(tl!("Go online to pair or refresh tracking."));
        }
        let interactive = interactive && !session.prefs.offline;
        let mut chosen = *account;
        ui.horizontal_wrapped(|ui| {
            ui.label(tl!("From"));
            ui.add_enabled_ui(interactive && self.waiting.is_none(), |ui| {
                egui::ComboBox::from_id_salt("tracking_account").selected_text(shown(email, 254)).show_ui(ui, |ui| {
                    for a in session.mailbox.accounts.iter().filter(|a| eligible(a)) {
                        ui.selectable_value(&mut chosen, a.id, shown(&a.email, 254));
                    }
                });
                if self.paired && ui.button(tl!("Refresh")).clicked() {
                    self.failed = false;
                    self.waiting = Some(self.tracker.refresh());
                    ui.ctx().request_repaint();
                }
                if self.paired && ui.button(tl!("Pair another PC")).clicked() && interactive && self.waiting.is_none() {
                    // Only the native host can confirm this action and display the key.
                    // Never put it in a UI event, an asynchronous request or a screenshot.
                    self.tracker.show_pairing_key();
                }
            });
            if self.waiting.is_some() {
                ui.spinner();
                ui.label(if self.paired { tl!("Syncing tracking history…") } else { tl!("Pairing…") });
            }
        });
        if chosen != *account
            && let Some(a) = session.mailbox.account(chosen).filter(|a| eligible(a))
        {
            self.account = Some((a.id, a.email.clone()));
            self.entries.clear();
            self.selected = 0;
            self.failed = false;
            self.synced = false;
            self.queued = false;
            if self.paired {
                self.waiting = Some(self.tracker.refresh());
                ui.ctx().request_repaint();
            }
        }
        if !self.paired {
            self.pair(ui, &t, interactive);
            return;
        }
        if self.failed {
            ui.colored_label(t.red, tl!("Couldn’t refresh tracking history. Check your connection and try again."));
        } else if self.waiting.is_none() {
            if !self.synced {
                ui.colored_label(t.orange, tl!("Showing saved history. Refresh to check for new image loads."));
            } else if self.queued {
                ui.colored_label(t.text_dim, tl!("Some messages are waiting to sync."));
            } else {
                ui.colored_label(t.text_dim, tl!("Tracking history is up to date."));
            }
        }
        if self.entries.is_empty() {
            if self.waiting.is_none() && !self.failed {
                ui.label(tl!("No tracked messages for this account yet."));
            }
            return;
        }
        ui.separator();
        ui.columns(2, |columns| {
            let [list, details] = columns else { return };
            let date = |at| date(session, chosen, at);
            list.label(RichText::new(tl!("Queued messages")).font(semibold(14.0)));
            egui::ScrollArea::vertical().id_salt(("tracking_messages", chosen)).max_height(360.0).show_rows(
                list,
                46.0,
                self.entries.len(),
                |ui, rows| {
                    for index in rows {
                        let Some(entry) = self.entries.get(index) else { continue };
                        if message_row(ui, &t, entry, &date(entry.created), index == self.selected) {
                            self.selected = index;
                        }
                    }
                },
            );
            let Some(entry) = self.entries.get(self.selected) else { return };
            egui::ScrollArea::vertical().id_salt(("tracking_recipients", chosen, self.selected)).max_height(360.0).show(details, |ui| {
                report_details(ui, &t, entry, date);
            });
        });
    }
}

fn load_count(n: u64) -> String {
    tln!(n, "{n} image load", "{n} image loads")
}

fn report_details(ui: &mut Ui, t: &Tokens, entry: &Entry, date: impl Fn(i64) -> String) {
    ui.label(RichText::new(tln!(entry.recipients.len(), "{n} recipient", "{n} recipients")).font(semibold(14.0)));
    let group = entry.shared && entry.recipients.len() > 1;
    if group {
        ui.colored_label(t.text_dim, tl!("Shared image. Individual opens are unknown."));
    }
    for (i, r) in entry.recipients.iter().take(tracking::MAX_RECIPIENTS).enumerate() {
        if !group {
            ui.label(RichText::new(shown(&r.address, 254)).strong());
        }
        if !group || i == 0 {
            if r.loads == 0 {
                ui.colored_label(t.text_dim, tl!("No image loaded"));
            } else {
                ui.colored_label(t.accent_text, load_count(r.loads));
                ui.label(fmt(tl!("First load  {time}"), &[("time", &date(r.first))]));
                ui.label(fmt(tl!("Latest load  {time}"), &[("time", &date(r.last))]));
            }
            ui.separator();
        }
        if group {
            ui.label(shown(&r.address, 254));
        }
    }
}

fn message_row(ui: &mut Ui, t: &Tokens, entry: &Entry, queued: &str, selected: bool) -> bool {
    let subject = shown(&entry.subject, 250);
    let subject = if subject.is_empty() { tl!("(No subject)") } else { &subject };
    let (r, response) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 46.0), egui::Sense::click());
    if selected || response.has_focus() || response.hovered() {
        ui.painter().rect_filled(r, 4.0, if selected { t.selection } else { t.hover });
    }
    let width = (r.width() - 16.0).max(0.0);
    let at = |y| r.min + egui::vec2(8.0, y);
    paint_clipped(ui.painter(), at(14.0), width, subject, semibold(13.0), t.text);
    paint_clipped(ui.painter(), at(32.0), width, queued, regular(12.0), t.text_dim);
    let description = format!("{subject}\n{queued}");
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, selected, &description));
    response.on_hover_text(description).clicked()
}

fn valid_key(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|b| b.is_ascii_hexdigit())
}

fn key_id() -> egui::Id {
    egui::Id::unique("open_tracking_pairing_key")
}

fn forget_key(ctx: &egui::Context) {
    ctx.memory_mut(|m| m.surrender_focus(key_id()));
    ctx.data_mut(|d| d.remove::<egui::text_edit::TextEditState>(key_id()));
}

fn date(session: &Session, account: Id, at: i64) -> String {
    if !(1..=253_402_300_799).contains(&at) {
        return tl!("Unknown").into();
    }
    crate::dates::header_label(at, session.mail_offset_at(account, at), session.prefs.twelve_hour)
}

pub(crate) fn open(app: &mut MailApp) {
    if app.driven || app.session.agent.is_some() || !app.session.prefs.open_tracking {
        return;
    }
    let Some(tracker) = app.session.open_tracker.clone() else {
        app.status(tl!("Open tracking is unavailable on this computer."));
        return;
    };
    app.tracking_window = Some(Window::new(&app.session, tracker));
}

pub(crate) fn show(app: &mut MailApp, ctx: &egui::Context) {
    let Some(mut window) = app.tracking_window.take() else { return };
    if !app.session.prefs.open_tracking || !window.still_here(&app.session) {
        forget_key(ctx);
        return;
    }
    window.poll(ctx, app);
    let watch = app.secret_watch();
    let interactive = !watch.driven && !watch.captured && app.session.agent.is_none();
    let mut visible = true;
    let mut close = false;
    egui::Window::new(RichText::new(tl!("Open tracking")).font(semibold(14.0)))
        .id(egui::Id::unique("open_tracking"))
        .open(&mut visible)
        .collapsible(false)
        .default_size(egui::vec2(720.0, 520.0))
        .vscroll(true)
        .show(ctx, |ui| {
            window.contents(&app.session, ui, interactive);
            ui.separator();
            close = ui.button(tl!("Close report")).clicked();
        });
    if visible && !close {
        app.tracking_window = Some(window);
    } else {
        forget_key(ctx);
    }
}

#[cfg(test)]
mod tests;
