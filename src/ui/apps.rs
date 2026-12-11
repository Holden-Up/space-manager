//! The Apps tab: installed programs by size, removed only by their uninstaller.

use eframe::egui::{self, RichText, Stroke};
use egui_extras::{Column, TableBuilder};

use super::theme::Palette;
use super::{Msg, SpaceApp, Tab};
use crate::format::format_size;

pub(super) fn body(ui: &mut egui::Ui, pal: &Palette, app: &SpaceApp, msgs: &mut Vec<Msg>) {
    egui::CentralPanel::default()
        .frame(egui::Frame::new().fill(pal.surface).inner_margin(12).corner_radius(8).stroke(Stroke::new(1.0, pal.line)))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                super::files::tabs(ui, Tab::Apps, msgs);
                ui.add_space(12.0);
                ui.label(
                    RichText::new("Uninstall opens the app's own uninstaller. App folders are never deleted directly.")
                        .color(pal.muted),
                );
            });
            ui.separator();
            egui::Panel::bottom("apps_footer").show(ui, |ui| {
                ui.label(RichText::new(&app.status).color(pal.muted));
            });
            let size = |i: usize| app.app_sizes.get(i).copied().flatten();
            let mut order: Vec<usize> = (0..app.apps.apps.len()).collect();
            order.sort_by_key(|&i| std::cmp::Reverse(size(i).unwrap_or(app.apps.apps[i].estimated_size)));
            if order.is_empty() {
                ui.label(RichText::new("No installed apps were found.").color(pal.muted));
                return;
            }
            TableBuilder::new(ui)
                .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
                .column(Column::remainder().at_least(220.0).clip(true))
                .column(Column::exact(110.0))
                .column(Column::exact(260.0).clip(true))
                .column(Column::exact(110.0))
                .header(26.0, |mut h| {
                    for t in ["App", "Size", "Installed in", ""] {
                        h.col(|ui| {
                            ui.label(RichText::new(t).color(pal.muted));
                        });
                    }
                })
                .body(|body| {
                    body.rows(40.0, order.len(), |mut row| {
                        let i = order[row.index()];
                        let a = &app.apps.apps[i];
                        row.col(|ui| {
                            ui.vertical(|ui| {
                                ui.add(egui::Label::new(RichText::new(&a.name).strong()).truncate());
                                if !a.publisher.is_empty() {
                                    ui.label(RichText::new(&a.publisher).small().color(pal.muted));
                                }
                            });
                        });
                        row.col(|ui| match size(i) {
                            Some(b) => {
                                ui.label(RichText::new(format_size(b)).strong());
                            }
                            None if a.estimated_size > 0 => {
                                ui.label(RichText::new(format!("{} (estimate)", format_size(a.estimated_size))).color(pal.muted));
                            }
                            None => {
                                ui.label(RichText::new("Unknown").color(pal.muted));
                            }
                        });
                        row.col(|ui| {
                            ui.add(egui::Label::new(RichText::new(a.install_location.as_deref().unwrap_or("Not listed")).color(pal.muted)).truncate());
                        });
                        row.col(|ui| {
                            if a.uninstall_cmd.is_some() {
                                if ui.button(RichText::new("Uninstall").color(pal.apps_text)).clicked() {
                                    msgs.push(Msg::Uninstall(i));
                                }
                            } else if let Some(loc) = &a.install_location
                                && ui.link("Open folder").clicked()
                            {
                                msgs.push(Msg::Reveal(loc.clone()));
                            }
                        });
                    });
                });
        });
}
