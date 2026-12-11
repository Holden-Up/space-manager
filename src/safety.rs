//! The one gate every delete passes through.
//!
//! A selection is checked against the scan (its own category and everything
//! found inside it), then again against the path itself in case the scan
//! missed something, then for programs that have it open.

use crate::apps::AppIndex;
use crate::classify::{Category, Tier, classify_path};
use crate::env::Env;
use crate::paths::{is_within, norm};
use crate::scan::tree::{NodeId, NodeKind, Tree};

/// What Windows' Restart Manager said about who has a path open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InUse {
    Free,
    Busy(Vec<String>),
    /// Windows couldn't tell, or the folder was too big to check every file.
    Unchecked,
}

/// Why an item was left out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    NotDeletable(Category),
    BelongsToApp(String),
    ContainsProtected(String),
    ContainsApp { path: String, app: String },
    ContainsUnreadable(String),
    InUse(Vec<String>),
    SmallFilesGroup,
    /// A name ending in "." or " ", or a device name like NUL: Windows would
    /// act on a different file than the one shown.
    UnsafeName,
}

impl Refusal {
    /// The explanation shown in the confirmation window.
    pub fn message(&self) -> String {
        match self {
            Refusal::NotDeletable(c) if c.tier() == Tier::Protected => {
                "Left out. This is part of Windows or shared by several programs.".into()
            }
            Refusal::NotDeletable(_) => {
                "Left out. Programs keep their own data here, so it isn't offered for deletion.".into()
            }
            Refusal::BelongsToApp(app) => {
                format!("Left out. This folder belongs to {app}. Uninstall it from Apps instead.")
            }
            Refusal::ContainsProtected(p) => format!("Left out. It contains {p}, which has to stay."),
            Refusal::ContainsApp { app, .. } => {
                format!("Left out. It contains {app}. Uninstall it from Apps first.")
            }
            Refusal::ContainsUnreadable(p) => {
                format!("Left out. Some folders inside couldn't be read, such as {p}.")
            }
            Refusal::InUse(by) => {
                let verb = if by.len() == 1 { "has" } else { "have" };
                format!("Left out. {} {verb} this open. Close it first.", by.join(", "))
            }
            Refusal::UnsafeName => {
                "Left out. Windows reads this name differently from how it's stored, so it can't be removed safely here.".into()
            }
            Refusal::SmallFilesGroup => {
                "Left out. Small files are grouped for display only. Open the folder to choose them.".into()
            }
        }
    }
}

/// An item that passed every check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub id: NodeId,
    pub path: String,
    pub size: u64,
    pub category: Category,
    /// A symlink or junction: only the link itself is removed.
    pub is_link: bool,
    /// False when Windows couldn't confirm that no program has it open.
    pub in_use_checked: bool,
}

#[derive(Debug, Clone, Default)]
pub struct Verdict {
    pub allowed: Vec<Target>,
    pub refused: Vec<(NodeId, String, Refusal)>,
}

impl Verdict {
    pub fn total(&self) -> u64 {
        self.allowed.iter().map(|t| t.size).sum()
    }

    /// True when something wasn't recognised: it may hold a program's data.
    pub fn has_unrecognised(&self) -> bool {
        self.allowed.iter().any(|t| t.category.tier() == Tier::Other)
    }

    /// True when every item was confirmed not to be open in any program.
    pub fn all_checked_for_use(&self) -> bool {
        self.allowed.iter().all(|t| t.in_use_checked)
    }

    /// Paths not yet confirmed free of programs, to check off the window's thread.
    pub fn pending_in_use(&self) -> Vec<String> {
        self.allowed.iter().filter(|t| !t.in_use_checked).map(|t| t.path.clone()).collect()
    }

    /// Takes in-use results that arrived later: free items are marked checked,
    /// items a program has open move to the refused list.
    pub fn apply_in_use(&mut self, results: Vec<(String, InUse)>) {
        for (path, r) in results {
            let Some(i) = self.allowed.iter().position(|t| t.path == path) else { continue };
            match r {
                InUse::Free => self.allowed[i].in_use_checked = true,
                InUse::Busy(by) => {
                    let t = self.allowed.remove(i);
                    self.refused.push((t.id, t.path, Refusal::InUse(by)));
                }
                InUse::Unchecked => {}
            }
        }
    }

    /// Skipping the Recycle Bin is only offered when nothing is unrecognised.
    pub fn can_delete_permanently(&self) -> bool {
        !self.allowed.is_empty() && self.allowed.iter().all(|t| t.category.tier().can_skip_bin())
    }
}

/// Checks a selection. `in_use` names the programs holding any of the paths open.
pub fn check(
    tree: &Tree,
    cats: &[Category],
    ids: &[NodeId],
    env: &Env,
    apps: &AppIndex,
    in_use: &dyn Fn(&[String]) -> InUse,
) -> Verdict {
    let mut v = Verdict::default();
    let mut seen: Vec<NodeId> = Vec::new();
    for &id in ids {
        if seen.contains(&id) || has_selected_ancestor(tree, id, ids) {
            continue;
        }
        seen.push(id);
        let path = tree.path(id);
        if let Some(r) = refusal(tree, cats, id, &path, env, apps) {
            v.refused.push((id, path, r));
            continue;
        }
        let is_link = tree.kind(id) == NodeKind::Link;
        // Removing a link doesn't touch the files it points to.
        let probe = if is_link { InUse::Free } else { in_use(std::slice::from_ref(&path)) };
        match probe {
            InUse::Busy(by) => v.refused.push((id, path, Refusal::InUse(by))),
            other => v.allowed.push(Target {
                id,
                size: tree.size(id),
                category: cats[id as usize],
                is_link,
                in_use_checked: other == InUse::Free,
                path,
            }),
        }
    }
    v
}

fn has_selected_ancestor(tree: &Tree, id: NodeId, ids: &[NodeId]) -> bool {
    let mut cur = tree.parent(id);
    while let Some(p) = cur {
        if ids.contains(&p) {
            return true;
        }
        cur = tree.parent(p);
    }
    false
}

fn refusal(
    tree: &Tree,
    cats: &[Category],
    id: NodeId,
    path: &str,
    env: &Env,
    apps: &AppIndex,
) -> Option<Refusal> {
    let kind = tree.kind(id);
    let mut cur = Some(id);
    while let Some(c) = cur.filter(|&c| c != crate::scan::tree::ROOT) {
        if unsafe_name(tree.name(c)) {
            return Some(Refusal::UnsafeName);
        }
        cur = tree.parent(c);
    }
    if kind == NodeKind::SmallFiles {
        return Some(Refusal::SmallFilesGroup);
    }
    if kind == NodeKind::Denied {
        return Some(Refusal::ContainsUnreadable(path.to_string()));
    }
    let npath = norm(path);
    let cat = cats[id as usize];
    if let Some(r) = not_deletable(cat, &npath, apps) {
        return Some(r);
    }
    // Everything the scan found inside.
    if kind == NodeKind::Dir {
        let mut stack = tree.children(id);
        while let Some(c) = stack.pop() {
            let ck = tree.kind(c);
            if ck == NodeKind::Denied {
                return Some(Refusal::ContainsUnreadable(tree.path(c)));
            }
            let cc = cats[c as usize];
            if !cc.tier().deletable() {
                let cp = tree.path(c);
                return Some(match apps.app_for(&norm(&cp)) {
                    Some(app) => Refusal::ContainsApp { path: cp, app: app.name.clone() },
                    None => Refusal::ContainsProtected(cp),
                });
            }
            if ck == NodeKind::Dir {
                stack.extend(tree.children(c));
            }
        }
    }
    // The path itself, in case the scan missed something.
    let is_dir = kind != NodeKind::File;
    if let Some(r) = not_deletable(classify_path(&npath, is_dir, tree.size(id), env, apps), &npath, apps) {
        return Some(r);
    }
    if let Some(app) = apps
        .apps
        .iter()
        .find(|a| a.install_location.as_deref().is_some_and(|l| is_within(l, &npath)))
    {
        return Some(Refusal::ContainsApp { path: app.install_location.clone().unwrap_or_default(), app: app.name.clone() });
    }
    let mut roots = vec![&env.windows_dir, &env.program_data, &env.user_profile, &env.appdata, &env.local_appdata];
    roots.extend(env.program_files.iter());
    if let Some(r) = roots.into_iter().find(|r| !r.is_empty() && is_within(r, &npath)) {
        return Some(Refusal::ContainsProtected(r.clone()));
    }
    None
}

/// Names Win32 path parsing changes: trailing dot or space, or DOS devices.
fn unsafe_name(name: &str) -> bool {
    if name.ends_with(' ') || (name.ends_with('.') && name != "." && name != "..") {
        return true;
    }
    let stem = name.split('.').next().unwrap_or(name).trim_end().to_ascii_uppercase();
    matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ((stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.len() == 4
            && stem.as_bytes()[3].is_ascii_digit()
            && stem.as_bytes()[3] != b'0')
}

fn not_deletable(cat: Category, npath: &str, apps: &AppIndex) -> Option<Refusal> {
    if cat.tier().deletable() {
        return None;
    }
    Some(match (cat, apps.app_for(npath)) {
        (Category::InstalledApp, Some(app)) => Refusal::BelongsToApp(app.name.clone()),
        _ => Refusal::NotDeletable(cat),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apps::{AppIndex, InstalledApp};
    use crate::classify::classify_tree;
    use crate::env::Env;
    use crate::scan::tree::{NodeKind, ROOT, Tree};

    struct Fx {
        tree: Tree,
        cats: Vec<Category>,
        apps: AppIndex,
        temp: NodeId,
        tmp_file: NodeId,
        small: NodeId,
        downloads: NodeId,
        photo: NodeId,
        portable: NodeId,
        link: NodeId,
        documents: NodeId,
    }

    fn fx() -> Fx {
        let mut t = Tree::new("C:\\Users\\Sam");
        let appdata = t.add(ROOT, "AppData", NodeKind::Dir, 0, 0);
        let local = t.add(appdata, "Local", NodeKind::Dir, 0, 0);
        let temp = t.add(local, "Temp", NodeKind::Dir, 0, 0);
        let tmp_file = t.add(temp, "a.tmp", NodeKind::File, 100, 1);
        let small = t.add(temp, "12 small files", NodeKind::SmallFiles, 30, 12);
        let downloads = t.add(ROOT, "Downloads", NodeKind::Dir, 0, 0);
        let photo = t.add(downloads, "photo.jpg", NodeKind::File, 500, 1);
        let link = t.add(downloads, "shortcut", NodeKind::Link, 0, 0);
        let tools = t.add(downloads, "Tools", NodeKind::Dir, 0, 0);
        let portable = t.add(tools, "PortableApp", NodeKind::Dir, 0, 0);
        t.add(portable, "app.exe", NodeKind::File, 200, 1);
        let docs_root = t.add(ROOT, "Documents", NodeKind::Dir, 0, 0);
        let documents = t.add(docs_root, "Old", NodeKind::Dir, 0, 0);
        t.add(documents, "report.docx", NodeKind::File, 50, 1);
        t.add(documents, "locked", NodeKind::Denied, 0, 0);
        t.finalize();
        let apps = AppIndex {
            apps: vec![InstalledApp {
                name: "PortableApp".into(),
                publisher: String::new(),
                uninstall_cmd: None,
                install_location: Some("c:\\users\\sam\\downloads\\tools\\portableapp".into()),
                estimated_size: 0,
            }],
        };
        let cats = classify_tree(&t, &Env::sample(), &apps);
        Fx { tree: t, cats, apps, temp, tmp_file, small, downloads: tools, photo, portable, link, documents }
    }

    fn run(f: &Fx, ids: &[NodeId], busy: &[&str]) -> Verdict {
        let busy: Vec<String> = busy.iter().map(|s| s.to_string()).collect();
        let probe = |_: &[String]| if busy.is_empty() { InUse::Free } else { InUse::Busy(busy.clone()) };
        check(&f.tree, &f.cats, ids, &Env::sample(), &f.apps, &probe)
    }

    #[test]
    fn unrecognised_folders_are_allowed_with_a_warning_but_never_permanently() {
        let mut t = Tree::new("D:\\Games");
        let old = t.add(ROOT, "OldMod", NodeKind::Dir, 0, 0);
        t.add(old, "data.pak", NodeKind::File, 5000, 1);
        let tmp = t.add(ROOT, "x.tmp", NodeKind::File, 1, 1);
        t.finalize();
        let cats = classify_tree(&t, &Env::sample(), &AppIndex::default());
        assert_eq!(cats[old as usize], Category::Other);
        let v = check(&t, &cats, &[old, tmp], &Env::sample(), &AppIndex::default(), &|_: &[String]| InUse::Free);
        assert_eq!(v.allowed.len(), 2);
        assert!(v.has_unrecognised());
        assert!(!v.can_delete_permanently());
    }

    #[test]
    fn app_folders_and_windows_stay_blocked() {
        let f = fx();
        let v = run(&f, &[f.portable], &[]);
        assert!(v.allowed.is_empty());
        let mut t = Tree::new("C:\\Users\\Sam");
        let appdata = t.add(ROOT, "AppData", NodeKind::Dir, 0, 0);
        t.finalize();
        let cats = classify_tree(&t, &Env::sample(), &AppIndex::default());
        let v = check(&t, &cats, &[appdata, ROOT], &Env::sample(), &AppIndex::default(), &|_: &[String]| InUse::Free);
        assert!(v.allowed.is_empty(), "AppData itself and the profile stay protected");
    }

    #[test]
    fn in_use_results_arriving_later_update_the_verdict() {
        let f = fx();
        // The window opens at once with nothing checked yet.
        let mut v = check(&f.tree, &f.cats, &[f.temp, f.photo], &Env::sample(), &f.apps, &|_: &[String]| InUse::Unchecked);
        assert_eq!(v.pending_in_use().len(), 2);
        let (temp, dl) = (v.allowed[0].path.clone(), v.allowed[1].path.clone());
        v.apply_in_use(vec![(temp.clone(), InUse::Free), (dl.clone(), InUse::Busy(vec!["Notepad".into()]))]);
        assert_eq!(v.allowed.len(), 1);
        assert!(v.allowed[0].in_use_checked, "temp was checked and is free");
        assert_eq!(v.refused.len(), 1);
        assert_eq!(v.refused[0].1, dl);
        assert_eq!(v.refused[0].2, Refusal::InUse(vec!["Notepad".into()]));
        assert!(v.pending_in_use().is_empty());
    }

    #[test]
    fn unchecked_in_use_is_reported_not_hidden() {
        let f = fx();
        let probe = |_: &[String]| InUse::Unchecked;
        let v = check(&f.tree, &f.cats, &[f.temp], &Env::sample(), &f.apps, &probe);
        assert_eq!(v.allowed.len(), 1);
        assert!(!v.allowed[0].in_use_checked);
        assert!(!v.all_checked_for_use());
        let v = run(&f, &[f.temp], &[]);
        assert!(v.all_checked_for_use());
    }

    #[test]
    fn refuses_names_windows_would_misread() {
        let mut t = Tree::new("C:\\Users\\Sam");
        let docs = t.add(ROOT, "Documents", NodeKind::Dir, 0, 0);
        let dot = t.add(docs, "foo.", NodeKind::File, 5, 1);
        let space = t.add(docs, "bar ", NodeKind::File, 5, 1);
        let dev = t.add(docs, "nul.txt", NodeKind::File, 5, 1);
        let com = t.add(docs, "COM1", NodeKind::File, 5, 1);
        let ok = t.add(docs, "fine.txt", NodeKind::File, 5, 1);
        let bad_dir = t.add(docs, "odd.", NodeKind::Dir, 0, 0);
        let inside = t.add(bad_dir, "x.txt", NodeKind::File, 5, 1);
        t.finalize();
        let cats = classify_tree(&t, &Env::sample(), &AppIndex::default());
        let v = check(&t, &cats, &[dot, space, dev, com, ok, inside], &Env::sample(), &AppIndex::default(), &|_: &[String]| InUse::Free);
        assert_eq!(v.allowed.iter().map(|a| a.id).collect::<Vec<_>>(), vec![ok]);
        assert_eq!(v.refused.len(), 5);
        assert!(v.refused.iter().all(|r| matches!(r.2, Refusal::UnsafeName)));
    }

    #[test]
    fn allows_safe_and_review() {
        let f = fx();
        let v = run(&f, &[f.temp], &[]);
        assert!(v.refused.is_empty(), "{:?}", v.refused);
        assert_eq!(v.allowed.len(), 1);
        assert_eq!(v.allowed[0].path, "C:\\Users\\Sam\\AppData\\Local\\Temp");
        assert_eq!(v.allowed[0].size, 130);
        assert_eq!(v.total(), 130);
        assert!(v.can_delete_permanently());
    }

    #[test]
    fn refuses_protected_and_app_folders() {
        let f = fx();
        let v = run(&f, &[ROOT], &[]);
        assert!(v.allowed.is_empty());
        assert!(matches!(v.refused[0].2, Refusal::NotDeletable(Category::System)));
        let v = run(&f, &[f.portable], &[]);
        assert!(matches!(&v.refused[0].2, Refusal::BelongsToApp(name) if name == "PortableApp"));
        assert!(v.refused[0].2.message().contains("Uninstall it from Apps instead"));
    }

    #[test]
    fn refuses_parent_of_app_or_unreadable() {
        let f = fx();
        let v = run(&f, &[f.downloads, f.documents], &[]);
        assert!(v.allowed.is_empty());
        assert!(matches!(&v.refused[0].2, Refusal::ContainsApp { app, .. } if app == "PortableApp"));
        assert!(matches!(v.refused[1].2, Refusal::ContainsUnreadable(_)));
    }

    #[test]
    fn parent_and_child_counted_once() {
        let f = fx();
        let v = run(&f, &[f.tmp_file, f.temp], &[]);
        assert_eq!(v.allowed.len(), 1);
        assert_eq!(v.allowed[0].id, f.temp);
        assert!(v.refused.is_empty());
    }

    #[test]
    fn refuses_small_files_group_and_in_use() {
        let f = fx();
        let v = run(&f, &[f.small], &[]);
        assert!(matches!(v.refused[0].2, Refusal::SmallFilesGroup));
        let v = run(&f, &[f.temp], &["Microsoft Teams"]);
        assert!(v.allowed.is_empty());
        assert!(matches!(&v.refused[0].2, Refusal::InUse(by) if by == &vec!["Microsoft Teams".to_string()]));
        assert!(v.refused[0].2.message().contains("Microsoft Teams"));
    }

    #[test]
    fn links_are_allowed_and_flagged() {
        let f = fx();
        let v = run(&f, &[f.link], &[]);
        assert_eq!(v.allowed.len(), 1);
        assert!(v.allowed[0].is_link);
    }

    #[test]
    fn your_files_and_caches_can_be_deleted_permanently() {
        let f = fx();
        let v = run(&f, &[f.photo, f.temp], &[]);
        assert_eq!(v.allowed.len(), 2);
        assert!(v.can_delete_permanently());
    }
}
