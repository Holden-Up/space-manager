//! The confirmation window: what will go, what was left out and why.

use eframe::egui::{self, Color32, RichText, Stroke, vec2};

use super::theme::Palette;
use super::{Confirm, Msg};
use crate::format::format_size;

fn check_mark(ui: &mut egui::Ui, color: Color32) {
    let (r, _) = ui.allocate_exact_size(vec2(16.0, 16.0), egui::Sense::hover());
    let pts = [r.left_top() + vec2(3.0, 8.5), r.left_top() + vec2(6.5, 12.0), r.left_top() + vec2(13.0, 4.5)];
    ui.painter().line_segment([pts[0], pts[1]], Stroke::new(2.0, color));
    ui.painter().line_segment([pts[1], pts[2]], Stroke::new(2.0, color));
}

pub(super) fn show(ctx: &egui::Context, pal: &Palette, c: &Confirm, msgs: &mut Vec<Msg>) {
    let v = &c.verdict;
    let n = v.allowed.len();
    let items = if n == 1 { "item" } else { "items" };
    egui::Modal::new(egui::Id::unique("confirm")).show(ctx, |ui| {
        ui.set_width(600.0);
        let title = match (n, c.permanent) {
            (0, _) => "Nothing here can be removed".to_string(),
            (_, true) => format!("Delete {n} {items} permanently?"),
            _ => format!("Move {n} {items} to the Recycle Bin?"),
        };
        ui.label(RichText::new(title).size(20.0).strong());
        let mut sub = String::new();
        if n > 0 {
            sub = if c.permanent {
                format!("This frees {}. Deleted items can't be restored.", format_size(v.total()))
            } else {
                format!("This frees {}. You can restore them from the Recycle Bin until you empty it.", format_size(v.total()))
            };
        }
        if !v.refused.is_empty() {
            let k = v.refused.len();
            sub.push_str(&format!(" {k} {} left out because deleting {} could break something.", if k == 1 { "item was" } else { "items were" }, if k == 1 { "it" } else { "them" }));
        }
        ui.label(RichText::new(sub.trim()).color(pal.muted));
        ui.add_space(10.0);
        if n > 0 {
            ui.horizontal_wrapped(|ui| {
                let mut lines = vec!["Not part of Windows", "No shortcuts into other folders"];
                if c.checking.is_none() && v.all_checked_for_use() {
                    lines.insert(1, "No program has them open");
                }
                for line in lines {
                    check_mark(ui, pal.safe_text);
                    ui.label(RichText::new(line).color(pal.safe_text));
                    ui.add_space(10.0);
                }
            });
            if v.has_unrecognised() {
                ui.label(
                    RichText::new("Some of these weren't recognised. A program may keep its data there; if one stops working, restore it from the Recycle Bin.")
                        .color(pal.review_text),
                );
            }
            if c.checking.is_some() {
                ui.label(RichText::new("Checking whether any program has these open…").color(pal.muted));
            } else if !v.all_checked_for_use() {
                ui.label(
                    RichText::new("Couldn't check every file for programs using it. Close programs that might be using these first.")
                        .color(pal.review_text),
                );
            }
            ui.add_space(8.0);
        }
        egui::ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
            for t in &v.allowed {
                ui.horizontal(|ui| {
                    ui.add(egui::Label::new(RichText::new(&t.path).strong()).truncate());
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(RichText::new(format_size(t.size)).strong());
                    });
                });
            }
            for (_, path, why) in &v.refused {
                egui::Frame::new().fill(pal.prot_row).inner_margin(8).corner_radius(6).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(RichText::new(path).strikethrough().color(pal.prot_text));
                    ui.label(RichText::new(why.message()).color(pal.prot_text));
                });
            }
        });
        if v.can_delete_permanently() {
            ui.add_space(8.0);
            let mut p = c.permanent;
            if ui.checkbox(&mut p, "Delete permanently instead. This can't be undone.").changed() {
                msgs.push(Msg::SetPermanent(p));
            }
        }
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new("Every action is saved to your activity log.").color(pal.muted));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if n > 0 {
                    let text = if c.permanent { format!("Delete {n} {items} permanently") } else { format!("Move {n} {items} to Recycle Bin") };
                    let go = egui::Button::new(RichText::new(text).color(Color32::WHITE).strong()).fill(pal.primary);
                    if c.checking.is_some() {
                        ui.add(egui::Spinner::new().size(16.0));
                        ui.add_enabled(false, go);
                    } else if ui.add(go).clicked() {
                        msgs.push(Msg::ConfirmDelete);
                    }
                }
                if ui.button(if n > 0 { "Cancel" } else { "Close" }).clicked() {
                    msgs.push(Msg::CancelConfirm);
                }
            });
        });
    });
}
