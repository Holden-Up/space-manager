//! The Files tab: headline, drive bar, categories, the size table.

use eframe::egui::{self, Color32, RichText, Sense, Stroke, vec2};
use egui_extras::{Column, TableBuilder};

use super::theme::Palette;
use super::{Msg, SpaceApp, Tab};
use crate::classify::{Category, Tier};
use crate::format::format_size;
use crate::paths::norm;
use crate::model::{Group, Scanned, bar_segments, headline, reclaimable, rows};
use crate::scan::tree::{NodeKind, ROOT};

pub(super) fn header(ui: &mut egui::Ui, pal: &Palette, d: &Scanned, root: &str, msgs: &mut Vec<Msg>) {
    let shown_root = if d.drive.is_some() { root.trim_end_matches('\\') } else { root };
    let (title, sub) = headline(d.drive, shown_root, reclaimable(&d.summary));
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new(title).size(28.0));
        ui.add_space(8.0);
        ui.label(RichText::new(sub).color(pal.muted));
    });
    ui.add_space(8.0);
    let segs = bar_segments(&d.summary, d.drive);
    drive_bar(ui, pal, &segs);
    ui.add_space(6.0);
    ui.horizontal_wrapped(|ui| {
        for &(g, bytes) in &segs {
            let (r, resp) = ui.allocate_exact_size(vec2(12.0, 12.0), Sense::click());
            paint_group(ui.painter(), pal, g, r);
            if g == Group::Free {
                ui.painter().rect_stroke(r, 3.0, Stroke::new(1.0, pal.line), egui::StrokeKind::Inside);
            }
            let label = ui.label(format!("{} {}", g.label(), format_size(bytes)));
            if g == Group::Apps && (resp.clicked() || label.clicked()) {
                msgs.push(Msg::Tab(Tab::Apps));
            }
            ui.add_space(14.0);
        }
    });
    ui.add_space(12.0);
}

fn paint_group(p: &egui::Painter, pal: &Palette, g: Group, r: egui::Rect) {
    p.rect_filled(r, 0.0, pal.group_fill(g));
    if g == Group::Protected {
        // Stripes: "hands off", readable without relying on colour.
        let p = p.with_clip_rect(r);
        let h = r.height();
        let mut x = r.left() - h;
        while x < r.right() {
            p.line_segment([egui::pos2(x, r.bottom()), egui::pos2(x + h, r.top())], Stroke::new(4.0, pal.prot_b));
            x += 12.0;
        }
    }
}

fn drive_bar(ui: &mut egui::Ui, pal: &Palette, segs: &[(Group, u64)]) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 56.0), Sense::hover());
    let total: u64 = segs.iter().map(|s| s.1).sum::<u64>().max(1);
    let p = ui.painter().with_clip_rect(rect);
    let mut x = rect.left();
    for (i, &(g, b)) in segs.iter().enumerate() {
        let w = rect.width() * (b as f32 / total as f32);
        let r = egui::Rect::from_min_max(egui::pos2(x, rect.top()), egui::pos2(x + w, rect.bottom()));
        paint_group(&p, pal, g, r);
        if i > 0 {
            p.line_segment([r.left_top(), r.left_bottom()], Stroke::new(2.0, pal.surface));
        }
        x += w;
    }
    ui.painter().rect_stroke(rect, 8.0, Stroke::new(1.0, pal.line), egui::StrokeKind::Outside);
}

fn tier_heading(t: Tier) -> &'static str {
    match t {
        Tier::Safe => "Safe to clean",
        Tier::Review => "To review",
        Tier::UninstallOnly => "Uninstall only",
        Tier::Protected => "Protected",
        Tier::Other => "Other",
    }
}

fn categories(ui: &mut egui::Ui, pal: &Palette, app: &SpaceApp, d: &Scanned, msgs: &mut Vec<Msg>) {
    for tier in [Tier::Safe, Tier::Review, Tier::UninstallOnly, Tier::Protected, Tier::Other] {
        let items: Vec<&(Category, u64)> = d.summary.iter().filter(|(c, _)| c.tier() == tier).collect();
        let show_bin = tier == Tier::Safe && app.bin_size.is_some_and(|b| b > 0);
        if items.is_empty() && !show_bin {
            continue;
        }
        ui.label(RichText::new(tier_heading(tier)).strong().color(pal.tier_text(tier)));
        for &&(c, bytes) in &items {
            let selected = app.filter == Some(c);
            let text = format!("{}  {}", c.label(), format_size(bytes));
            if ui.add_sized([ui.available_width(), 28.0], egui::Button::selectable(selected, text)).clicked() {
                msgs.push(Msg::Filter(if selected { None } else { Some(c) }));
            }
        }
        if show_bin {
            ui.horizontal(|ui| {
                ui.label(format!("Recycle Bin  {}", format_size(app.bin_size.unwrap_or(0))));
                if ui.small_button("Empty").clicked() {
                    msgs.push(Msg::EmptyBin);
                }
            });
        }
        if tier == Tier::Other {
            ui.label(RichText::new("Not recognised. You can recycle these, but check what they are first.").color(pal.muted));
        }
        if tier == Tier::Protected {
            ui.label(RichText::new("Windows and shared program files. You can look, but not delete.").color(pal.muted));
        }
        ui.add_space(10.0);
    }
}

pub(super) fn tabs(ui: &mut egui::Ui, current: Tab, msgs: &mut Vec<Msg>) {
    for (t, label) in [(Tab::Files, "Files"), (Tab::Apps, "Apps")] {
        if ui.add(egui::Button::selectable(current == t, RichText::new(label).strong())).clicked() {
            msgs.push(Msg::Tab(t));
        }
    }
}

pub(super) fn body(ui: &mut egui::Ui, pal: &Palette, app: &SpaceApp, d: &Scanned, msgs: &mut Vec<Msg>) {
    egui::Panel::left("categories")
        .resizable(false)
        .default_size(250.0)
        .frame(egui::Frame::new().fill(pal.panel).inner_margin(12).corner_radius(8).stroke(Stroke::new(1.0, pal.line)))
        .show(ui, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| categories(ui, pal, app, d, msgs));
        });
    egui::CentralPanel::default()
        .frame(egui::Frame::new().fill(pal.surface).inner_margin(12).corner_radius(8).stroke(Stroke::new(1.0, pal.line)))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                tabs(ui, Tab::Files, msgs);
                ui.add_space(12.0);
                if let Some(f) = app.filter {
                    ui.label(RichText::new(format!("Showing {}", f.label())).color(pal.muted));
                    if ui.link("Show all").clicked() {
                        msgs.push(Msg::Filter(None));
                    }
                } else {
                    if app.dir != ROOT && ui.button("Up one folder").clicked() {
                        msgs.push(Msg::Up);
                    }
                    ui.add(egui::Label::new(RichText::new(d.tree.path(app.dir)).color(pal.muted)).truncate());
                }
            });
            ui.separator();
            footer(ui, pal, app, d, msgs);
            table(ui, pal, app, d, msgs);
        });
}

fn footer(ui: &mut egui::Ui, pal: &Palette, app: &SpaceApp, d: &Scanned, msgs: &mut Vec<Msg>) {
    egui::Panel::bottom("footer").frame(egui::Frame::new().inner_margin(egui::Margin::symmetric(0, 8))).show(ui, |ui| {
        ui.horizontal(|ui| {
            if app.selected.is_empty() {
                ui.label(RichText::new(&app.status).color(pal.muted));
                return;
            }
            let bytes: u64 = app.selected.iter().map(|&id| d.tree.size(id)).sum();
            ui.label(RichText::new(format!("{} selected", app.selected.len())).strong());
            ui.label(RichText::new(format_size(bytes)).color(pal.muted));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if app.is_pending(&app.selected, false) {
                    super::busy_button(ui, "Recycling…");
                } else {
                    let go = egui::Button::new(RichText::new("Move to Recycle Bin").color(Color32::WHITE).strong()).fill(pal.primary);
                    if ui.add(go).clicked() {
                        msgs.push(Msg::AskDelete(app.selected.clone(), false));
                    }
                }
                let can_skip_bin = app.selected.iter().all(|&id| d.cats[id as usize].tier().can_skip_bin());
                if can_skip_bin {
                    if app.is_pending(&app.selected, true) {
                        super::busy_button(ui, "Deleting…");
                    } else if ui.button(RichText::new("Delete permanently").color(pal.prot_text)).clicked() {
                        msgs.push(Msg::AskDelete(app.selected.clone(), true));
                    }
                }
                if ui.button("Open in Explorer").clicked() {
                    msgs.push(Msg::Reveal(d.tree.path(app.selected[0])));
                }
            });
        });
    });
}

fn table(ui: &mut egui::Ui, pal: &Palette, app: &SpaceApp, d: &Scanned, msgs: &mut Vec<Msg>) {
    let ids = rows(&d.tree, &d.cats, app.dir, app.filter);
    if ids.is_empty() {
        ui.add_space(20.0);
        ui.label(RichText::new("Nothing here.").color(pal.muted));
        return;
    }
    let parent_size = if app.filter.is_some() { d.tree.size(ROOT) } else { d.tree.size(app.dir) }.max(1);
    let root_path = d.tree.path(ROOT);
    TableBuilder::new(ui)
        .striped(false)
        .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
        .column(Column::exact(28.0))
        .column(Column::remainder().at_least(200.0).clip(true))
        .column(Column::exact(90.0))
        .column(Column::exact(120.0))
        .column(Column::exact(150.0))
        .column(Column::exact(170.0))
        .header(26.0, |mut h| {
            for t in ["", "Name", "Size", "Share", "Category", ""] {
                h.col(|ui| {
                    ui.label(RichText::new(t).color(pal.muted));
                });
            }
        })
        .body(|body| {
            body.rows(30.0, ids.len(), |mut row| {
                let id = ids[row.index()];
                let kind = d.tree.kind(id);
                let cat = d.cats[id as usize];
                let tier = cat.tier();
                let selectable = tier.deletable() && !matches!(kind, NodeKind::SmallFiles | NodeKind::Denied);
                row.col(|ui| {
                    if selectable {
                        let mut on = app.selected.contains(&id);
                        if ui.checkbox(&mut on, "").clicked() {
                            msgs.push(Msg::Toggle(id));
                        }
                    }
                });
                row.col(|ui| {
                    let name = if app.filter.is_some() {
                        let p = d.tree.path(id);
                        p.strip_prefix(&root_path).map(|s| s.trim_start_matches(['\\', '/']).to_string()).unwrap_or(p)
                    } else {
                        d.tree.name(id).to_string()
                    };
                    let name = match kind {
                        NodeKind::Link => format!("{name}  (link)"),
                        NodeKind::Denied => format!("{name}  (couldn't read)"),
                        _ => name,
                    };
                    if kind == NodeKind::Dir {
                        if ui.add(egui::Link::new(RichText::new(name).color(pal.ink))).clicked() {
                            msgs.push(Msg::Enter(id));
                        }
                    } else {
                        ui.add(egui::Label::new(name).truncate());
                    }
                });
                row.col(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(RichText::new(format_size(d.tree.size(id))).strong());
                    });
                });
                row.col(|ui| {
                    let (r, _) = ui.allocate_exact_size(vec2(110.0, 8.0), Sense::hover());
                    ui.painter().rect_filled(r, 4.0, pal.track);
                    let frac = (d.tree.size(id) as f32 / parent_size as f32).clamp(0.0, 1.0);
                    let fill = egui::Rect::from_min_size(r.min, vec2(r.width() * frac, r.height()));
                    ui.painter().rect_filled(fill, 4.0, pal.group_fill(Group::of(cat)));
                });
                row.col(|ui| {
                    ui.label(RichText::new(cat.label()).color(pal.tier_text(tier)));
                });
                row.col(|ui| match tier {
                    _ if selectable => {
                        if app.is_pending(&[id], false) {
                            super::busy_button(ui, "Recycling…");
                        } else if ui.button(RichText::new("Recycle").color(pal.tier_text(tier))).clicked() {
                            msgs.push(Msg::AskDelete(vec![id], false));
                        }
                        if tier.can_skip_bin() {
                            if app.is_pending(&[id], true) {
                                super::busy_button(ui, "Deleting…");
                            } else if ui
                                .button(RichText::new("Delete").color(pal.prot_text))
                                .on_hover_text("Deletes permanently, skipping the Recycle Bin. You'll be asked to confirm.")
                                .clicked()
                            {
                                msgs.push(Msg::AskDelete(vec![id], true));
                            }
                        }
                    }
                    Tier::UninstallOnly => {
                        let found = app.apps.app_for(&norm(&d.tree.path(id))).and_then(|a| {
                            app.apps.apps.iter().position(|x| std::ptr::eq(x, a)).map(|i| (i, a))
                        });
                        match found {
                            Some((i, a)) if a.uninstall_cmd.is_some() => {
                                let b = ui.button(RichText::new("Uninstall").color(pal.apps_text));
                                if b.on_hover_text(format!("Runs {}'s own uninstaller", a.name)).clicked() {
                                    msgs.push(Msg::Uninstall(i));
                                }
                            }
                            _ => {
                                ui.label(RichText::new("No uninstaller").color(pal.muted)).on_hover_text(
                                    "Windows lists this app without an uninstaller. Remove it from Windows Settings > Apps.",
                                );
                            }
                        }
                    }
                    _ => {
                        let why = match kind {
                            NodeKind::SmallFiles => "Small files are grouped for display only. Open the folder to choose them.",
                            NodeKind::Denied => "This folder couldn't be read. Try Restart as administrator.",
                            _ => "Part of Windows or shared by several programs. Deleting it could stop Windows or apps from working.",
                        };
                        ui.label(RichText::new("Protected").color(pal.muted)).on_hover_text(why);
                    }
                });
            });
        });
}
