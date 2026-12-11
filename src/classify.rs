//! Sorts every path into a category, and every category into a safety tier.

use crate::apps::AppIndex;
use crate::env::Env;
use crate::paths::{is_within, norm};
use crate::scan::tree::{NodeKind, ROOT, Tree};

/// What the app lets you do with an item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Tier {
    /// Rebuilt or thrown away by Windows and apps: safe to clean.
    Safe,
    /// Yours to judge: deletable after you confirm.
    Review,
    /// Belongs to an installed app: only its uninstaller may remove it.
    UninstallOnly,
    /// Windows and shared system files: look, don't touch.
    Protected,
    /// Not recognised: can go to the Recycle Bin after a warning, never
    /// deleted permanently.
    Other,
}

impl Tier {
    /// May skip the Recycle Bin: caches and the user's own files. Unrecognised
    /// folders may hold a program's data, so they can only be recycled.
    pub fn can_skip_bin(self) -> bool {
        matches!(self, Tier::Safe | Tier::Review)
    }

    /// Only these tiers can ever be deleted. Windows and installed apps never.
    pub fn deletable(self) -> bool {
        matches!(self, Tier::Safe | Tier::Review | Tier::Other)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Category {
    TempFiles,
    BrowserCache,
    ShaderCache,
    CrashDumps,
    Downloads,
    Installers,
    LargeMedia,
    BuildFolders,
    InstalledApp,
    System,
    YourFiles,
    Other,
}

impl Category {
    pub fn label(self) -> &'static str {
        match self {
            Category::TempFiles => "Temp files",
            Category::BrowserCache => "Browser caches",
            Category::ShaderCache => "Shader caches",
            Category::CrashDumps => "Crash dumps",
            Category::Downloads => "Downloads",
            Category::Installers => "Old installers",
            Category::LargeMedia => "Large videos and ISOs",
            Category::BuildFolders => "Build folders",
            Category::InstalledApp => "Installed apps",
            Category::System => "Windows and system",
            Category::YourFiles => "Your files",
            Category::Other => "Other",
        }
    }

    pub fn tier(self) -> Tier {
        match self {
            Category::TempFiles | Category::BrowserCache | Category::ShaderCache | Category::CrashDumps => Tier::Safe,
            Category::Downloads | Category::Installers | Category::LargeMedia | Category::BuildFolders | Category::YourFiles => Tier::Review,
            Category::InstalledApp => Tier::UninstallOnly,
            Category::System => Tier::Protected,
            Category::Other => Tier::Other,
        }
    }

    /// Categories whose contents all share the folder's category. (System is
    /// matched by path instead: some protected folders cover only themselves.)
    fn covers_contents(self) -> bool {
        matches!(
            self,
            Category::InstalledApp | Category::TempFiles | Category::BrowserCache
                | Category::ShaderCache | Category::CrashDumps | Category::BuildFolders
        )
    }
}

const LARGE_MEDIA_MIN: u64 = 500 * 1024 * 1024;
const MEDIA_EXT: [&str; 7] = ["iso", "vhd", "vhdx", "mp4", "mkv", "mov", "avi"];
const BUILD_DIRS: [&str; 4] = ["node_modules", ".venv", "__pycache__", ".gradle"];
/// Folders directly in the profile that hold installed tools, not your files.
const PROFILE_TOOL_DIRS: [&str; 3] = ["scoop", "go", "anaconda3"];
/// Known folders and old compatibility links directly in the profile:
/// the folder itself stays, its contents are classified on their own.
const PROFILE_KNOWN: [&str; 23] = [
    "desktop", "documents", "downloads", "pictures", "music", "videos", "favorites", "contacts", "links",
    "saved games", "searches", "3d objects", "onedrive", "application data", "cookies", "local settings",
    "my documents", "nethood", "printhood", "recent", "sendto", "start menu", "templates",
];

/// The rule table, with this computer's folders filled in.
struct Rules<'a> {
    env: &'a Env,
    apps: &'a AppIndex,
    /// Paths protected along with everything inside them.
    protected_within: Vec<String>,
    /// Paths protected themselves (their contents are classified on their own).
    protected_exact: Vec<String>,
    /// Safe-to-clean areas; `*` matches any one folder name.
    safe: Vec<(Vec<String>, Category)>,
    profile_appdata: String,
    downloads: String,
}

impl<'a> Rules<'a> {
    fn new(env: &'a Env, apps: &'a AppIndex) -> Rules<'a> {
        let d = &env.system_drive;
        let la = &env.local_appdata;
        let up = &env.user_profile;
        let mut protected_within = vec![
            env.windows_dir.clone(),
            format!("{d}pagefile.sys"),
            format!("{d}hiberfil.sys"),
            format!("{d}swapfile.sys"),
            format!("{d}system volume information"),
            format!("{d}$recycle.bin"),
            env.program_data.clone(),
        ];
        protected_within.retain(|p| !p.is_empty());
        let mut protected_exact = vec![
            up.clone(),
            format!("{up}\\appdata"),
            env.appdata.clone(),
            la.clone(),
        ];
        protected_exact.extend(env.program_files.iter().cloned());
        if !up.is_empty() {
            protected_exact.extend(PROFILE_KNOWN.iter().map(|k| format!("{up}\\{k}")));
        }
        protected_exact.retain(|p| !p.is_empty());
        let pat = |s: String| s.split('\\').map(str::to_string).collect::<Vec<_>>();
        let mut safe = Vec::new();
        if usable_temp(env) {
            safe.push((pat(env.temp.clone()), Category::TempFiles));
        }
        for (p, c) in [
            ("crashdumps", Category::CrashDumps),
            ("microsoft\\windows\\wer", Category::CrashDumps),
            ("d3dscache", Category::ShaderCache),
            ("nvidia\\dxcache", Category::ShaderCache),
            ("nvidia\\glcache", Category::ShaderCache),
            ("amd\\dxcache", Category::ShaderCache),
            ("google\\chrome\\user data\\*\\cache", Category::BrowserCache),
            ("google\\chrome\\user data\\*\\code cache", Category::BrowserCache),
            ("google\\chrome\\user data\\*\\gpucache", Category::BrowserCache),
            ("microsoft\\edge\\user data\\*\\cache", Category::BrowserCache),
            ("microsoft\\edge\\user data\\*\\code cache", Category::BrowserCache),
            ("microsoft\\edge\\user data\\*\\gpucache", Category::BrowserCache),
            ("mozilla\\firefox\\profiles\\*\\cache2", Category::BrowserCache),
        ] {
            if !la.is_empty() {
                safe.push((pat(format!("{la}\\{p}")), c));
            }
        }
        Rules {
            env,
            apps,
            protected_within,
            protected_exact,
            safe,
            profile_appdata: if up.is_empty() { String::new() } else { format!("{up}\\appdata") },
            downloads: if up.is_empty() { String::new() } else { format!("{up}\\downloads") },
        }
    }

    fn classify(&self, path: &str, is_dir: bool, size: u64) -> Category {
        let env = self.env;
        let name = path.rsplit(['\\', '/']).next().unwrap_or(path);
        // 1. Windows and shared system files.
        if self.protected_within.iter().any(|p| is_within(path, p))
            || self.protected_exact.iter().any(|p| p == path)
            || (!env.user_profile.is_empty()
                && parent_of(path) == env.user_profile
                && name.starts_with("ntuser."))
        {
            return Category::System;
        }
        // 2. An installed app's own folder.
        if self.apps.app_for(path).is_some() {
            return Category::InstalledApp;
        }
        // 3. Anything else under Program Files is shared or unknown.
        if env.program_files.iter().any(|p| is_within(path, p)) {
            return Category::System;
        }
        // Cloud folders: deleting there deletes from every device.
        if env.cloud.iter().any(|c| is_within(path, c)) {
            return Category::Other;
        }
        // 4. Caches and temp files.
        if let Some((_, c)) = self.safe.iter().find(|(pat, _)| within_pattern(path, pat)) {
            return *c;
        }
        // App data we don't recognise: leave it alone.
        if !self.profile_appdata.is_empty()
            && (is_within(path, &self.profile_appdata)
                || is_within(path, &env.appdata)
                || is_within(path, &env.local_appdata))
        {
            return Category::Other;
        }
        let in_profile = !env.user_profile.is_empty() && is_within(path, &env.user_profile);
        if in_profile && path.len() > env.user_profile.len() {
            let first = path[env.user_profile.len() + 1..].split('\\').next().unwrap_or("");
            // Tool installs and keys (.cargo, .ssh, scoop...) break things when deleted.
            if first.starts_with('.') || PROFILE_TOOL_DIRS.contains(&first) {
                return Category::Other;
            }
        }
        // 5. Things worth a look.
        if in_profile && is_dir && BUILD_DIRS.contains(&name) {
            return Category::BuildFolders;
        }
        let ext = if is_dir { "" } else { name.rsplit_once('.').map_or("", |(_, e)| e) };
        if !self.downloads.is_empty() && is_within(path, &self.downloads) {
            return if ext == "exe" || ext == "msi" { Category::Installers } else { Category::Downloads };
        }
        if in_profile && size >= LARGE_MEDIA_MIN && MEDIA_EXT.contains(&ext) {
            return Category::LargeMedia;
        }
        // 7. The rest of your profile is yours; 8. everything else is unknown.
        if in_profile { Category::YourFiles } else { Category::Other }
    }
}

/// A misconfigured %TEMP% (a drive root, the profile, AppData...) must not
/// turn everything under it into "safe to clean".
fn usable_temp(env: &Env) -> bool {
    let t = &env.temp;
    if t.is_empty() || t.ends_with(":\\") || is_within(t, &env.windows_dir) {
        return false;
    }
    let mut roots = vec![&env.windows_dir, &env.program_data, &env.user_profile, &env.appdata, &env.local_appdata];
    roots.extend(env.program_files.iter());
    !roots.iter().any(|r| !r.is_empty() && is_within(r, t))
}

fn parent_of(path: &str) -> &str {
    path.rsplit_once('\\').map_or("", |(p, _)| p)
}

/// True when `path` is inside the folder described by `pat` (`*` = any one name).
fn within_pattern(path: &str, pat: &[String]) -> bool {
    let mut parts = path.split('\\');
    pat.iter().all(|p| parts.next().is_some_and(|s| p == "*" || p == s))
}

/// Category of one normalized path.
pub fn classify_path(norm_path: &str, is_dir: bool, size: u64, env: &Env, apps: &AppIndex) -> Category {
    Rules::new(env, apps).classify(norm_path, is_dir, size)
}

/// Category of every node in the tree, indexed by node id.
pub fn classify_tree(tree: &Tree, env: &Env, apps: &AppIndex) -> Vec<Category> {
    let rules = Rules::new(env, apps);
    let mut cats = vec![Category::Other; tree.len()];
    let mut path = norm(tree.name(ROOT));
    cats[ROOT as usize] = rules.classify(&path, true, tree.size(ROOT));
    // Depth-first with one reused path buffer: (node, path length before it).
    let mut stack: Vec<(u32, usize)> = tree.children(ROOT).into_iter().map(|c| (c, path.len())).collect();
    while let Some((id, base)) = stack.pop() {
        path.truncate(base);
        let parent = tree.parent(id).unwrap_or(ROOT);
        let parent_cat = cats[parent as usize];
        let kind = tree.kind(id);
        if !path.ends_with('\\') {
            path.push('\\');
        }
        path.push_str(&tree.name(id).to_lowercase());
        let cat = if parent_cat.covers_contents() {
            parent_cat
        } else {
            let is_dir = matches!(kind, NodeKind::Dir | NodeKind::Denied | NodeKind::Link);
            rules.classify(&path, is_dir, tree.size(id))
        };
        cats[id as usize] = cat;
        if matches!(kind, NodeKind::Dir) {
            let len = path.len();
            stack.extend(tree.children(id).into_iter().map(|c| (c, len)));
        }
    }
    cats
}

/// Bytes per category, counting each file once, largest first.
pub fn summarize(tree: &Tree, cats: &[Category]) -> Vec<(Category, u64)> {
    let mut totals: Vec<(Category, u64)> = Vec::new();
    for id in 0..tree.len() as u32 {
        if !tree.is_removed(id) && matches!(tree.kind(id), NodeKind::File | NodeKind::SmallFiles | NodeKind::Link) {
            let c = cats[id as usize];
            match totals.iter_mut().find(|(k, _)| *k == c) {
                Some(t) => t.1 += tree.size(id),
                None => totals.push((c, tree.size(id))),
            }
        }
    }
    totals.retain(|(_, b)| *b > 0);
    totals.sort_by_key(|t| std::cmp::Reverse(t.1));
    totals
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apps::{AppIndex, InstalledApp};
    use crate::env::Env;
    use crate::paths::norm;
    use crate::scan::tree::{NodeKind, ROOT, Tree};

    fn sample_apps() -> AppIndex {
        AppIndex {
            apps: vec![InstalledApp {
                name: "Adobe Premiere Pro".into(),
                publisher: "Adobe".into(),
                uninstall_cmd: None,
                install_location: Some("c:\\program files\\adobe\\premiere pro".into()),
                estimated_size: 0,
            }],
        }
    }

    #[test]
    fn table() {
        let e = Env::sample();
        let a = sample_apps();
        let c = |p: &str, dir: bool, size: u64| classify_path(&norm(p), dir, size, &e, &a);
        assert_eq!(c("C:\\Windows\\WinSxS", true, 0), Category::System);
        assert_eq!(c("C:\\pagefile.sys", false, 1), Category::System);
        assert_eq!(c("C:\\hiberfil.sys", false, 1), Category::System);
        assert_eq!(c("C:\\$Recycle.Bin", true, 0), Category::System);
        assert_eq!(c("C:\\ProgramData\\Package Cache", true, 0), Category::System);
        assert_eq!(c("C:\\Users\\Sam", true, 0), Category::System);
        assert_eq!(c("C:\\Users\\Sam\\NTUSER.DAT", false, 1), Category::System);
        assert_eq!(c("C:\\Users\\Sam\\AppData\\Local", true, 0), Category::System);
        assert_eq!(c("C:\\Program Files", true, 0), Category::System);
        assert_eq!(c("C:\\Program Files\\Adobe\\Premiere Pro\\x.dll", false, 1), Category::InstalledApp);
        assert_eq!(c("C:\\Program Files\\Common Files", true, 0), Category::System);
        assert_eq!(c("C:\\Users\\Sam\\AppData\\Local\\Temp\\a.tmp", false, 1), Category::TempFiles);
        assert_eq!(c("C:\\Users\\Sam\\AppData\\Local\\CrashDumps", true, 0), Category::CrashDumps);
        assert_eq!(c("C:\\Users\\Sam\\AppData\\Local\\Google\\Chrome\\User Data\\Default\\Cache", true, 0), Category::BrowserCache);
        assert_eq!(c("C:\\Users\\Sam\\AppData\\Local\\Mozilla\\Firefox\\Profiles\\ab12.default\\cache2", true, 0), Category::BrowserCache);
        assert_eq!(c("C:\\Users\\Sam\\AppData\\Local\\Google\\Chrome\\User Data\\Default\\History", false, 1), Category::Other);
        assert_eq!(c("C:\\Users\\Sam\\AppData\\Local\\D3DSCache", true, 0), Category::ShaderCache);
        assert_eq!(c("C:\\Users\\Sam\\Downloads\\setup.exe", false, 1), Category::Installers);
        assert_eq!(c("C:\\Users\\Sam\\Downloads\\photo.jpg", false, 1), Category::Downloads);
        assert_eq!(c("C:\\Users\\Sam\\Videos\\trip.mkv", false, 600 << 20), Category::LargeMedia);
        assert_eq!(c("C:\\Users\\Sam\\Videos\\clip.mkv", false, 10 << 20), Category::YourFiles);
        assert_eq!(c("C:\\Users\\Sam\\code\\web\\node_modules", true, 0), Category::BuildFolders);
        assert_eq!(c("C:\\Users\\Sam\\AppData\\Roaming\\Code", true, 0), Category::Other);
        assert_eq!(c("D:\\Stuff", true, 0), Category::Other);
        assert!(!Category::System.tier().deletable());
        assert!(!Category::InstalledApp.tier().deletable());
        // You chose to allow unrecognised folders (Recycle Bin only, with a warning).
        assert!(Category::Other.tier().deletable());
        assert!(Category::Downloads.tier().deletable());
        assert_eq!(Category::TempFiles.tier(), Tier::Safe);
        assert!(Tier::Safe.can_skip_bin() && Tier::Review.can_skip_bin());
        assert!(!Tier::Other.can_skip_bin() && !Tier::Protected.can_skip_bin() && !Tier::UninstallOnly.can_skip_bin());
        assert_eq!(Category::YourFiles.tier(), Tier::Review);
        assert_eq!(Category::LargeMedia.label(), "Large videos and ISOs");
    }

    #[test]
    fn review_findings_profile_and_tools() {
        let e = Env::sample();
        let a = AppIndex::default();
        let c = |p: &str, dir: bool| classify_path(&norm(p), dir, 1, &e, &a);
        // #4: build folders only inside your own profile, outside AppData.
        assert_eq!(c("C:\\Users\\Bob\\code\\node_modules", true), Category::Other);
        assert_eq!(c("D:\\Apps\\X\\resources\\app\\node_modules", true), Category::Other);
        assert_eq!(c("C:\\Users\\Sam\\code\\node_modules", true), Category::BuildFolders);
        // #5: tool installs, keys and known-folder roots are not "your files".
        assert_eq!(c("C:\\Users\\Sam\\.rustup", true), Category::Other);
        assert_eq!(c("C:\\Users\\Sam\\.ssh\\id_ed25519", false), Category::Other);
        assert_eq!(c("C:\\Users\\Sam\\.cargo\\registry\\node_modules", true), Category::Other);
        assert_eq!(c("C:\\Users\\Sam\\scoop\\apps\\git", true), Category::Other);
        assert_eq!(c("C:\\Users\\Sam\\Desktop", true), Category::System);
        assert_eq!(c("C:\\Users\\Sam\\Downloads", true), Category::System);
        assert_eq!(c("C:\\Users\\Sam\\Downloads\\photo.jpg", false), Category::Downloads);
        assert_eq!(c("C:\\Users\\Sam\\My Documents", true), Category::System);
        assert_eq!(c("C:\\Users\\Sam\\Documents\\notes.txt", false), Category::YourFiles);
    }

    #[test]
    fn review_findings_onedrive_is_left_alone() {
        let mut e = Env::sample();
        e.cloud = vec!["c:\\users\\sam\\onedrive".into()];
        let a = AppIndex::default();
        assert_eq!(classify_path("c:\\users\\sam\\onedrive\\big.mkv", false, 900 << 20, &e, &a), Category::Other);
    }

    #[test]
    fn review_findings_bad_temp_is_ignored() {
        let a = AppIndex::default();
        for bad in ["c:\\users\\sam", "r:\\", "c:\\users", "c:\\users\\sam\\appdata\\local"] {
            let mut e = Env::sample();
            e.temp = bad.into();
            assert_eq!(classify_path("c:\\users\\sam\\documents\\a.docx", false, 1, &e, &a), Category::YourFiles, "TEMP={bad}");
            assert_eq!(classify_path("r:\\stuff", true, 1, &e, &a), Category::Other, "TEMP={bad}");
        }
    }

    #[test]
    fn tree_inherits_and_summarizes() {
        let mut t = Tree::new("C:\\Users\\Sam");
        let appdata = t.add(ROOT, "AppData", NodeKind::Dir, 0, 0);
        let local = t.add(appdata, "Local", NodeKind::Dir, 0, 0);
        let temp = t.add(local, "Temp", NodeKind::Dir, 0, 0);
        let x = t.add(temp, "x", NodeKind::File, 100, 1);
        let docs = t.add(ROOT, "Documents", NodeKind::Dir, 0, 0);
        let y = t.add(docs, "y", NodeKind::File, 50, 1);
        t.finalize();
        let cats = classify_tree(&t, &Env::sample(), &AppIndex::default());
        assert_eq!(cats.len(), t.len());
        assert_eq!(cats[ROOT as usize], Category::System);
        assert_eq!(cats[temp as usize], Category::TempFiles);
        assert_eq!(cats[x as usize], Category::TempFiles);
        assert_eq!(cats[y as usize], Category::YourFiles);
        assert_eq!(summarize(&t, &cats), vec![(Category::TempFiles, 100), (Category::YourFiles, 50)]);
    }

    #[test]
    fn protected_is_never_overridden_by_a_descendant() {
        // A temp-looking folder inside Windows stays protected.
        let mut t = Tree::new("C:\\Windows");
        let temp = t.add(ROOT, "Temp", NodeKind::Dir, 0, 0);
        let nm = t.add(temp, "node_modules", NodeKind::Dir, 0, 0);
        t.finalize();
        let cats = classify_tree(&t, &Env::sample(), &AppIndex::default());
        assert_eq!(cats[nm as usize], Category::System);
    }
}
