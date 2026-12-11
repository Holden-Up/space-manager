//! The window. Drawing code reads state and returns [`Msg`]s; `apply` changes state.

mod apps;
mod confirm;
mod files;
mod platform;
pub mod theme;

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use eframe::egui::{self, RichText};

use crate::actions::log::{LogEntry, append, default_path};
use crate::actions::run_deletes;
use crate::apps::{AppIndex, parse_command};
use crate::classify::{Category, classify_tree, summarize};
use crate::env::Env;
use crate::format::format_size;
use crate::model::{Scanned, app_sizes};
use crate::safety::{InUse, Verdict, check};
use crate::scan::tree::{NodeId, ROOT};
use crate::scan::walker::{ScanProgress, resolve_root, scan};
use theme::Palette;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tab {
    Files,
    Apps,
}

/// Everything the user can do, as drawn widgets report it.
#[derive(Debug, Clone)]
enum Msg {
    SetRoot(String),
    FolderInput(String),
    ScanFolder,
    StartScan,
    StopScan,
    Tab(Tab),
    Enter(NodeId),
    Up,
    Filter(Option<Category>),
    Toggle(NodeId),
    /// Items, and whether the user asked to skip the Recycle Bin.
    AskDelete(Vec<NodeId>, bool),
    SetPermanent(bool),
    ConfirmDelete,
    CancelConfirm,
    Uninstall(usize),
    Reveal(String),
    EmptyBin,
    #[cfg_attr(not(windows), allow(dead_code))]
    RestartAsAdmin,
}

struct Running {
    progress: Arc<ScanProgress>,
    rx: Receiver<Scanned>,
    started: Instant,
}

/// Deletes running on a worker thread, so the window never freezes.
struct Deleting {
    rx: Receiver<Vec<(NodeId, Result<(), String>)>>,
    count: usize,
    permanent: bool,
}

struct Confirm {
    verdict: Verdict,
    permanent: bool,
    /// The in-use check, running on a worker thread: it can take many seconds.
    checking: Option<Receiver<Vec<(String, InUse)>>>,
}

pub struct SpaceApp {
    env: Env,
    apps: AppIndex,
    roots: Vec<String>,
    root: String,
    folder_input: String,
    running: Option<Running>,
    data: Option<Scanned>,
    app_sizes: Vec<Option<u64>>,
    tab: Tab,
    dir: NodeId,
    filter: Option<Category>,
    selected: Vec<NodeId>,
    confirm: Option<Confirm>,
    deleting: Option<Deleting>,
    /// The items whose button was clicked, from the click until the delete ends,
    /// and whether it was Delete: that button shows a spinner meanwhile.
    pending: Option<(Vec<NodeId>, bool)>,
    /// The native window handle, so Windows' own questions appear in front.
    owner: isize,
    status: String,
    bin_size: Option<u64>,
    dark: Option<bool>,
}

/// Opens the window. Returns when it closes.
pub fn run() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Space Manager")
            .with_inner_size([1180.0, 760.0])
            .with_min_inner_size([760.0, 480.0]),
        ..Default::default()
    };
    eframe::run_native(
        "Space Manager",
        options,
        Box::new(|cc| {
            theme::apply_fonts(&cc.egui_ctx);
            cc.egui_ctx.set_theme(egui::ThemePreference::System);
            Ok(Box::new(SpaceApp::new()))
        }),
    )
}

impl SpaceApp {
    fn new() -> SpaceApp {
        let env = Env::from_system();
        let apps = platform::read_apps(&env);
        let roots = platform::roots();
        let root = roots.first().cloned().unwrap_or_default();
        SpaceApp {
            env,
            apps,
            roots,
            root,
            folder_input: String::new(),
            running: None,
            data: None,
            app_sizes: Vec::new(),
            tab: Tab::Files,
            dir: ROOT,
            filter: None,
            selected: Vec::new(),
            confirm: None,
            deleting: None,
            pending: None,
            owner: 0,
            status: String::new(),
            bin_size: platform::recycle_bin_size(),
            dark: None,
        }
    }

    fn start_scan(&mut self, ctx: &egui::Context) {
        // Scan the real folder: never a link, a relative path or a short name.
        match resolve_root(&self.root) {
            Ok(real) => self.root = real,
            Err(e) => {
                self.status = e;
                return;
            }
        }
        // Apps may have been installed or removed since the last scan.
        self.apps = platform::read_apps(&self.env);
        let progress = Arc::new(ScanProgress::default());
        let (tx, rx) = channel();
        let (root, env, apps, ctx2, p) = (self.root.clone(), self.env.clone(), self.apps.clone(), ctx.clone(), progress.clone());
        std::thread::spawn(move || {
            let started = Instant::now();
            let tree = scan(std::path::Path::new(&root), &p);
            let cats = classify_tree(&tree, &env, &apps);
            let summary = summarize(&tree, &cats);
            let drive = platform::drive_space(&root);
            let _ = tx.send(Scanned { tree, cats, summary, drive, elapsed: started.elapsed() });
            ctx2.request_repaint();
        });
        self.running = Some(Running { progress, rx, started: Instant::now() });
        self.status.clear();
    }

    fn poll_scan(&mut self) {
        let Some(r) = &self.running else { return };
        if let Ok(done) = r.rx.try_recv() {
            self.app_sizes = app_sizes(&done.tree, &done.cats, &self.apps);
            self.data = Some(done);
            self.running = None;
            self.dir = ROOT;
            self.filter = None;
            self.selected.clear();
        }
    }

    fn apply(&mut self, msg: Msg, ctx: &egui::Context) {
        let busy = self.deleting.is_some() || self.running.is_some();
        if busy && matches!(msg, Msg::AskDelete(..) | Msg::ConfirmDelete | Msg::StartScan | Msg::ScanFolder | Msg::Uninstall(_) | Msg::EmptyBin) {
            return;
        }
        match msg {
            Msg::SetRoot(r) => self.root = r,
            Msg::FolderInput(t) => self.folder_input = t,
            Msg::ScanFolder => match resolve_root(&self.folder_input) {
                Ok(real) => {
                    self.root = real;
                    self.start_scan(ctx);
                }
                Err(e) => self.status = e,
            },
            Msg::StartScan => self.start_scan(ctx),
            Msg::StopScan => {
                if let Some(r) = &self.running {
                    r.progress.cancel.store(true, Ordering::Relaxed);
                }
            }
            Msg::Tab(t) => self.tab = t,
            Msg::Enter(id) => {
                self.dir = id;
                self.filter = None;
            }
            Msg::Up => {
                if let Some(d) = &self.data {
                    self.dir = d.tree.parent(self.dir).unwrap_or(ROOT);
                }
            }
            Msg::Filter(f) => {
                self.filter = f;
                self.dir = ROOT;
                self.tab = Tab::Files;
            }
            Msg::Toggle(id) => match self.selected.iter().position(|&s| s == id) {
                Some(i) => {
                    self.selected.remove(i);
                }
                None => self.selected.push(id),
            },
            Msg::AskDelete(ids, permanent) => {
                if self.confirm.is_some() {
                    return;
                }
                if let Some(d) = &self.data {
                    // The rules are instant; asking Windows which programs have
                    // files open is not, so that runs off the window's thread.
                    let verdict = check(&d.tree, &d.cats, &ids, &self.env, &self.apps, &|_: &[String]| InUse::Unchecked);
                    let paths = verdict.pending_in_use();
                    let checking = (!paths.is_empty()).then(|| {
                        let (tx, rx) = channel();
                        let ctx2 = ctx.clone();
                        std::thread::spawn(move || {
                            let results = paths.into_iter().map(|p| {
                                let r = platform::in_use(std::slice::from_ref(&p));
                                (p, r)
                            });
                            let _ = tx.send(results.collect());
                            ctx2.request_repaint();
                        });
                        rx
                    });
                    let permanent = permanent && verdict.can_delete_permanently();
                    self.pending = Some((ids, permanent));
                    self.confirm = Some(Confirm { verdict, permanent, checking });
                }
            }
            Msg::SetPermanent(p) => {
                if let Some(c) = &mut self.confirm {
                    c.permanent = p && c.verdict.can_delete_permanently();
                }
            }
            Msg::CancelConfirm => {
                self.confirm = None;
                self.pending = None;
            }
            Msg::ConfirmDelete => {
                if self.confirm.as_ref().is_some_and(|c| c.checking.is_none()) {
                    self.start_deletes(ctx);
                }
            }
            Msg::Uninstall(i) => {
                let app = &self.apps.apps[i];
                if let Some(cmd) = &app.uninstall_cmd {
                    let (program, args) = parse_command(cmd);
                    let result = platform::launch(&program, &args, false);
                    let _ = append(
                        &default_path(),
                        &LogEntry {
                            action: "UNINSTALL",
                            ok: result.is_ok(),
                            size: app.estimated_size,
                            path: app.name.clone(),
                            detail: result.as_ref().err().cloned().unwrap_or_else(|| cmd.clone()),
                        },
                    );
                    self.status = match result {
                        Ok(()) => format!("Opened the uninstaller for {}. Scan again when it's done.", app.name),
                        Err(e) => e,
                    };
                }
            }
            Msg::Reveal(p) => platform::reveal(&p),
            Msg::EmptyBin => {
                let before = self.bin_size.unwrap_or(0);
                let result = platform::empty_recycle_bin();
                let _ = append(
                    &default_path(),
                    &LogEntry { action: "EMPTY_BIN", ok: result.is_ok(), size: before, path: "Recycle Bin".into(), detail: result.clone().err().unwrap_or_default() },
                );
                self.bin_size = platform::recycle_bin_size();
                self.status = match result {
                    Ok(()) => "Emptied the Recycle Bin".into(),
                    Err(e) => e,
                };
            }
            Msg::RestartAsAdmin => {
                if let Ok(exe) = std::env::current_exe()
                    && platform::launch(&exe.to_string_lossy(), "", true).is_ok()
                {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
        }
    }

    fn start_deletes(&mut self, ctx: &egui::Context) {
        let Some(c) = self.confirm.take() else { return };
        if c.verdict.allowed.is_empty() {
            self.pending = None;
            return;
        }
        if let Some(p) = &mut self.pending {
            p.1 = c.permanent;
        }
        let (tx, rx) = channel();
        let (ctx2, owner, permanent) = (ctx.clone(), self.owner, c.permanent);
        let count = c.verdict.allowed.len();
        std::thread::spawn(move || {
            let _ = tx.send(run_deletes(&c.verdict, permanent, &default_path(), owner));
            ctx2.request_repaint();
        });
        self.deleting = Some(Deleting { rx, count, permanent });
    }

    fn poll_in_use(&mut self) {
        let Some(c) = &mut self.confirm else { return };
        let Some(rx) = &c.checking else { return };
        if let Ok(results) = rx.try_recv() {
            c.verdict.apply_in_use(results);
            c.checking = None;
        }
    }

    fn poll_deletes(&mut self) {
        let Some(del) = &self.deleting else { return };
        let Ok(results) = del.rx.try_recv() else { return };
        let permanent = del.permanent;
        self.deleting = None;
        self.pending = None;
        let Some(d) = &mut self.data else { return };
        let mut moved = 0;
        let mut failed = Vec::new();
        for (id, r) in results {
            match r {
                Ok(()) => {
                    d.tree.remove(id);
                    moved += 1;
                }
                Err(e) => failed.push(e),
            }
        }
        d.summary = summarize(&d.tree, &d.cats);
        self.app_sizes = app_sizes(&d.tree, &d.cats, &self.apps);
        self.selected.retain(|&s| !d.tree.is_removed(s));
        let done = if permanent { "Deleted" } else { "Moved" };
        let place = if permanent { "" } else { " to the Recycle Bin" };
        let items = if moved == 1 { "item" } else { "items" };
        self.status = format!("{done} {moved} {items}{place}");
        if let Some(e) = failed.first() {
            self.status.push_str(&format!(". {} couldn't be removed: {e}", failed.len()));
        }
        self.bin_size = platform::recycle_bin_size();
    }

    fn top_bar(&self, ui: &mut egui::Ui, pal: &Palette, msgs: &mut Vec<Msg>) {
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("Space Manager").strong().size(15.0));
            ui.add_space(12.0);
            ui.label(RichText::new("Drive").color(pal.muted));
            egui::ComboBox::from_id_salt("root").selected_text(self.root.clone()).show_ui(ui, |ui| {
                for r in &self.roots {
                    if ui.selectable_label(*r == self.root, r.as_str()).clicked() {
                        msgs.push(Msg::SetRoot(r.clone()));
                    }
                }
            });
            if self.running.is_some() {
                if ui.button("Stop scan").clicked() {
                    msgs.push(Msg::StopScan);
                }
            } else {
                let label = if self.data.is_some() { "Scan again" } else { "Scan" };
                if ui.button(label).clicked() {
                    msgs.push(Msg::StartScan);
                }
            }
            let mut folder = self.folder_input.clone();
            let edit = ui.add(egui::TextEdit::singleline(&mut folder).hint_text("Or paste a folder path").desired_width(220.0));
            if edit.changed() {
                msgs.push(Msg::FolderInput(folder));
            }
            let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if (ui.button("Scan folder").clicked() || enter) && self.running.is_none() {
                msgs.push(Msg::ScanFolder);
            }
            if let Some(d) = &self.data {
                ui.label(
                    RichText::new(format!("Scanned {} files in {:.0} s", d.tree.files(ROOT), d.elapsed.as_secs_f64()))
                        .color(pal.muted),
                );
            }
            #[cfg(windows)]
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.link("Restart as administrator").clicked() {
                    msgs.push(Msg::RestartAsAdmin);
                }
            });
        });
    }

    fn scanning(&self, ui: &mut egui::Ui, pal: &Palette, r: &Running, msgs: &mut Vec<Msg>) {
        ui.add_space(40.0);
        ui.vertical(|ui| {
            ui.set_max_width(900.0);
            ui.label(RichText::new(format!("Scanning {}", self.root)).size(28.0));
            let files = r.progress.files.load(Ordering::Relaxed);
            ui.label(
                RichText::new(format!(
                    "{files} files so far, {} found, {:.0} s",
                    format_size(r.progress.bytes.load(Ordering::Relaxed)),
                    r.started.elapsed().as_secs_f64()
                ))
                .color(pal.muted),
            );
            ui.add_space(8.0);
            let current = r.progress.current.lock().map(|c| c.clone()).unwrap_or_default();
            ui.add(egui::Label::new(format!("Reading {current}")).truncate());
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                if ui.button("Stop scan").clicked() {
                    msgs.push(Msg::StopScan);
                }
                ui.label(RichText::new("Results so far stay on screen if you stop.").color(pal.muted));
            });
        });
    }

    fn empty(&self, ui: &mut egui::Ui, pal: &Palette, msgs: &mut Vec<Msg>) {
        ui.add_space(40.0);
        ui.label(RichText::new("See what's using your disk").size(28.0));
        ui.label(RichText::new("Choose a drive and scan it. Nothing is changed until you confirm.").color(pal.muted));
        if !self.status.is_empty() {
            ui.label(RichText::new(&self.status).color(pal.review_text));
        }
        ui.add_space(12.0);
        if ui.button(format!("Scan {}", self.root)).clicked() {
            msgs.push(Msg::StartScan);
        }
    }

    /// True while `ids` were clicked with this button and are being checked or deleted.
    fn is_pending(&self, ids: &[NodeId], permanent: bool) -> bool {
        self.pending.as_ref().is_some_and(|(p, perm)| *perm == permanent && p.as_slice() == ids)
    }
}

/// A greyed-out button with a spinner, standing in for the one that was clicked.
fn busy_button(ui: &mut egui::Ui, text: &str) {
    ui.add_enabled_ui(false, |ui| {
        egui::Frame::new().inner_margin(egui::Margin::symmetric(4, 2)).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.add(egui::Spinner::new().size(12.0));
                ui.label(text);
            });
        });
    });
}

impl eframe::App for SpaceApp {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        #[cfg(windows)]
        if self.owner == 0 {
            use raw_window_handle::{HasWindowHandle, RawWindowHandle};
            if let Ok(h) = frame.window_handle()
                && let RawWindowHandle::Win32(w) = h.as_raw()
            {
                self.owner = w.hwnd.get();
            }
        }
        #[cfg(not(windows))]
        let _ = frame;
        let dark = ctx.theme() == egui::Theme::Dark;
        let pal = Palette::for_dark(dark);
        if self.dark != Some(dark) {
            pal.apply(&ctx, dark);
            self.dark = Some(dark);
        }
        self.poll_scan();
        self.poll_deletes();
        self.poll_in_use();
        if let Some(del) = &self.deleting {
            let items = if del.count == 1 { "item" } else { "items" };
            self.status = if del.permanent {
                format!("Deleting {} {items}…", del.count)
            } else {
                format!("Moving {} {items} to the Recycle Bin…", del.count)
            };
        }
        if self.running.is_some() || self.deleting.is_some() {
            // Live counters while scanning; nothing repaints when idle.
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        let mut msgs = Vec::new();
        egui::Panel::top("top")
            .frame(egui::Frame::new().fill(pal.panel).inner_margin(egui::Margin::symmetric(16, 10)))
            .show(ui, |ui| self.top_bar(ui, &pal, &mut msgs));
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(pal.bg).inner_margin(egui::Margin::same(16)))
            .show(ui, |ui| {
                if let Some(r) = &self.running {
                    self.scanning(ui, &pal, r, &mut msgs);
                } else if let Some(d) = &self.data {
                    files::header(ui, &pal, d, &self.root, &mut msgs);
                    match self.tab {
                        Tab::Files => files::body(ui, &pal, self, d, &mut msgs),
                        Tab::Apps => apps::body(ui, &pal, self, &mut msgs),
                    }
                } else {
                    self.empty(ui, &pal, &mut msgs);
                }
            });
        if let Some(c) = &self.confirm {
            confirm::show(&ctx, &pal, c, &mut msgs);
        }
        for m in msgs {
            self.apply(m, &ctx);
        }
    }
}
