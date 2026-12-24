// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! A snapshot of voluntary receipts for one message in Sent. Only the owner's button or
//! command asks the engine to check the local mailbox. Painting the window never scans it.

use egui::{RichText, Ui, vec2};
use mailcraft_model::Id;
use serde::Deserialize;
use serde_json::json;

use crate::MailApp;
use crate::theme::{Tokens, regular, semibold};

#[derive(Deserialize)]
pub struct Report {
    pub id: Id,
    recipients: Vec<Recipient>,
    incomplete: bool,
}

#[derive(Deserialize)]
struct Recipient {
    address: String,
    displayed: bool,
    /// Some deliveries (for example, a separate encrypted blind copy) can't be attributed.
    #[serde(default)]
    unknown: bool,
}

pub(super) fn bar(app: &mut MailApp, ui: &mut Ui, id: Id) {
    let t = Tokens::get(ui.ctx());
    egui::Frame::NONE.fill(t.ribbon).inner_margin(egui::Margin::symmetric(20, 6)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        crate::rtl::line_wrapped(ui, |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            ui.label(RichText::new(tl!("Read receipts requested")).font(regular(12.0)).color(t.text));
            if ui.button(tl!("View read receipts")).on_hover_text(tl!("Check this mailbox for receipts from each recipient")).clicked() {
                let _ = app.run("mail.readReceipts", json!({"id": id}));
            }
        });
    });
}

impl Report {
    pub(crate) fn show(&self, ui: &mut Ui, t: &Tokens) {
        let received = self.recipients.iter().filter(|r| r.displayed && !r.unknown).count();
        let summary = crate::i18n::fmt(
            tl!("Display reported by {received} of {total}"),
            &[("received", &received.to_string()), ("total", &self.recipients.len().to_string())],
        );
        ui.label(RichText::new(summary).font(semibold(14.0)).color(t.text));
        ui.label(RichText::new(tl!("Only receipts received or imported since this feature was added can appear here.")).color(t.text_dim));
        ui.label(
            RichText::new(tl!("Receipts are optional and can be forged. A missing receipt leaves the reading status unknown.")).color(t.text_dim),
        );
        if self.incomplete {
            super::remote::notice(t.orange, t).show(ui, |ui| {
                ui.label(tl!("This report is incomplete. Some recipients or receipts may be missing."));
            });
        }
        ui.separator();
        let height = (ui.ctx().content_rect().height() - 300.0).clamp(60.0, 300.0);
        egui::ScrollArea::vertical().id_salt(("read_receipts", self.id)).max_height(height).auto_shrink([false, true]).show_rows(
            ui,
            24.0,
            self.recipients.len(),
            |ui, range| {
                for recipient in self.recipients.get(range).unwrap_or_default() {
                    let address = mailcraft_names::shown(&recipient.address, 320);
                    let (status, color) = if recipient.unknown {
                        (tl!("Unknown"), t.text_dim)
                    } else if recipient.displayed {
                        (tl!("Display reported"), t.green)
                    } else {
                        (tl!("No receipt found"), t.text_dim)
                    };
                    ui.allocate_ui_with_layout(vec2(ui.available_width(), 24.0), crate::rtl::trailing_layout(egui::Align::Center), |ui| {
                        ui.add(egui::Label::new(RichText::new(status).font(semibold(12.0)).color(color)).truncate());
                        ui.with_layout(crate::rtl::leading_layout(egui::Align::Center), |ui| {
                            ui.add(egui::Label::new(RichText::new(&address).color(t.text)).truncate()).on_hover_text(address);
                        });
                    });
                }
            },
        );
        ui.separator();
    }
}
