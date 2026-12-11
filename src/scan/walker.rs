//! Parallel directory walk that builds a [`Tree`].
//!
//! `read_dir` on Windows is `FindFirstFileEx` underneath, so each file's size
//! arrives with the folder listing: no extra system call per file.
//! Symlinks and junctions are recorded but never entered.

use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use rayon::prelude::*;

use crate::scan::tree::{NodeId, NodeKind, ROOT, Tree};

/// Files smaller than this are merged into one "N small files" entry per folder.
pub const SMALL_FILE_THRESHOLD: u64 = 1024 * 1024;

/// Shared between the scan and the window: live counters plus a stop switch.
#[derive(Debug, Default)]
pub struct ScanProgress {
    pub files: AtomicU64,
    pub bytes: AtomicU64,
    pub cancel: AtomicBool,
    /// The folder being read right now, for the progress line.
    pub current: Mutex<String>,
}

/// Bytes a file really takes on this disk. Cloud-only files (OneDrive
/// placeholders) and offline files are counted as 0: deleting them frees
/// nothing here.
pub fn counted_len(len: u64, attributes: u32) -> u64 {
    const OFFLINE: u32 = 0x1000;
    const RECALL_ON_OPEN: u32 = 0x40000;
    const RECALL_ON_DATA_ACCESS: u32 = 0x400000;
    if attributes & (OFFLINE | RECALL_ON_OPEN | RECALL_ON_DATA_ACCESS) != 0 { 0 } else { len }
}

#[cfg(windows)]
fn attributes(m: &std::fs::Metadata) -> u32 {
    std::os::windows::fs::MetadataExt::file_attributes(m)
}

#[cfg(not(windows))]
fn attributes(_: &std::fs::Metadata) -> u32 {
    0
}

/// Turns what the user picked or typed into the real, absolute folder to
/// scan: links and junctions resolved, short 8.3 names expanded, `C:` made
/// `C:\`. Every path shown, classified and deleted is then the real one.
pub fn resolve_root(input: &str) -> Result<String, String> {
    let mut raw = input.trim().trim_matches('"').to_string();
    if raw.is_empty() {
        return Err("Type or choose a folder to scan.".into());
    }
    if raw.len() == 2 && raw.ends_with(':') {
        raw.push('\\');
    }
    let real = std::fs::canonicalize(&raw).map_err(|_| format!("{raw} can't be found. Check the path and try again."))?;
    if !real.is_dir() {
        return Err(format!("{raw} is a file. Choose a folder to scan."));
    }
    Ok(strip_verbatim(&real.to_string_lossy()))
}

/// Windows' canonical paths start with `\\?\`; show and use the plain form.
pub fn strip_verbatim(p: &str) -> String {
    if let Some(rest) = p.strip_prefix("\\\\?\\UNC\\") {
        return format!("\\\\{rest}");
    }
    p.strip_prefix("\\\\?\\").unwrap_or(p).to_string()
}

/// A scanned folder before it is copied into the compact tree.
struct DirOut {
    name: String,
    kind: NodeKind,
    entries: Vec<(String, u64, NodeKind)>,
    small_bytes: u64,
    small_count: u32,
    dirs: Vec<DirOut>,
}

/// Scans `root` and returns a finalized tree. If `progress.cancel` is set,
/// the scan stops early and returns what it has.
pub fn scan(root: &Path, progress: &ScanProgress) -> Tree {
    let root_name = root.to_string_lossy().into_owned();
    let out = walk(root, root_name.clone(), progress);
    let mut tree = Tree::new(&root_name);
    emit(&mut tree, ROOT, out);
    tree.finalize();
    tree
}

fn walk(path: &Path, name: String, progress: &ScanProgress) -> DirOut {
    let mut out = DirOut {
        name,
        kind: NodeKind::Dir,
        entries: Vec::new(),
        small_bytes: 0,
        small_count: 0,
        dirs: Vec::new(),
    };
    if progress.cancel.load(Ordering::Relaxed) {
        return out;
    }
    if let Ok(mut cur) = progress.current.try_lock() {
        cur.clear();
        cur.push_str(&path.to_string_lossy());
    }
    let Ok(read) = std::fs::read_dir(path) else {
        out.kind = NodeKind::Denied;
        return out;
    };
    let mut subdirs = Vec::new();
    for entry in read.flatten() {
        let Ok(ft) = entry.file_type() else { continue };
        let name = entry.file_name().to_string_lossy().into_owned();
        if ft.is_symlink() {
            out.entries.push((name, 0, NodeKind::Link));
        } else if ft.is_dir() {
            subdirs.push((entry.path(), name));
        } else {
            // On Windows this metadata comes with the folder listing: no extra call.
            let len = entry.metadata().map(|m| counted_len(m.len(), attributes(&m))).unwrap_or(0);
            progress.files.fetch_add(1, Ordering::Relaxed);
            progress.bytes.fetch_add(len, Ordering::Relaxed);
            if len < SMALL_FILE_THRESHOLD {
                out.small_bytes += len;
                out.small_count += 1;
            } else {
                out.entries.push((name, len, NodeKind::File));
            }
        }
    }
    out.dirs = subdirs
        .into_par_iter()
        .map(|(p, n)| walk(&p, n, progress))
        .collect();
    out
}

fn emit(tree: &mut Tree, at: NodeId, d: DirOut) {
    for (name, size, kind) in d.entries {
        let files = u32::from(kind == NodeKind::File);
        tree.add(at, &name, kind, size, files);
    }
    if d.small_count > 0 {
        let label = format!("{} small files", d.small_count);
        tree.add(at, &label, NodeKind::SmallFiles, d.small_bytes, d.small_count);
    }
    for sub in d.dirs {
        let id = tree.add(at, &sub.name, sub.kind, 0, 0);
        emit(tree, id, sub);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scan::tree::{NodeKind, ROOT};
    use std::sync::atomic::Ordering;

    #[test]
    fn sizes_and_small_files() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("big.bin"), vec![0u8; 2 * 1024 * 1024]).unwrap();
        std::fs::create_dir(d.path().join("sub")).unwrap();
        for i in 0..3 {
            std::fs::write(d.path().join("sub").join(format!("{i}.txt")), b"hello").unwrap();
        }
        let p = ScanProgress::default();
        let t = scan(d.path(), &p);
        assert_eq!(t.size(ROOT), 2 * 1024 * 1024 + 15);
        assert_eq!(t.files(ROOT), 4);
        let sub = t.children(ROOT).into_iter().find(|&c| t.name(c) == "sub").unwrap();
        let kids = t.children(sub);
        assert_eq!(kids.len(), 1);
        assert_eq!(t.kind(kids[0]), NodeKind::SmallFiles);
        assert_eq!(t.name(kids[0]), "3 small files");
        assert_eq!(p.files.load(Ordering::Relaxed), 4);
        assert_eq!(t.path(ROOT), d.path().to_string_lossy());
    }

    #[cfg(unix)]
    #[test]
    fn does_not_follow_links() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir(d.path().join("real")).unwrap();
        std::fs::write(d.path().join("real").join("f.bin"), vec![0u8; 2 * 1024 * 1024]).unwrap();
        std::os::unix::fs::symlink(d.path().join("real"), d.path().join("link")).unwrap();
        let t = scan(d.path(), &ScanProgress::default());
        assert_eq!(t.size(ROOT), 2 * 1024 * 1024);
        let link = t.children(ROOT).into_iter().find(|&c| t.name(c) == "link").unwrap();
        assert_eq!(t.kind(link), NodeKind::Link);
        assert_eq!(t.size(link), 0);
    }

    #[cfg(unix)]
    #[test]
    fn unreadable_dir_is_denied() {
        use std::os::unix::fs::PermissionsExt;
        if std::env::var("USER").as_deref() == Ok("root") {
            return;
        }
        let d = tempfile::tempdir().unwrap();
        let locked = d.path().join("locked");
        std::fs::create_dir(&locked).unwrap();
        std::fs::write(locked.join("x"), b"x").unwrap();
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
        let t = scan(d.path(), &ScanProgress::default());
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
        let n = t.children(ROOT).into_iter().find(|&c| t.name(c) == "locked").unwrap();
        assert_eq!(t.kind(n), NodeKind::Denied);
    }

    /// Junctions are how Windows links folders without admin rights;
    /// following one would double-count, or reach into another folder.
    #[cfg(windows)]
    #[test]
    fn does_not_follow_junctions() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir(d.path().join("real")).unwrap();
        std::fs::write(d.path().join("real").join("f.bin"), vec![0u8; 2 * 1024 * 1024]).unwrap();
        let status = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(d.path().join("junction"))
            .arg(d.path().join("real"))
            .output()
            .unwrap()
            .status;
        assert!(status.success());
        let t = scan(d.path(), &ScanProgress::default());
        assert_eq!(t.size(ROOT), 2 * 1024 * 1024);
        let j = t.children(ROOT).into_iter().find(|&c| t.name(c) == "junction").unwrap();
        assert_eq!(t.kind(j), NodeKind::Link);
    }

    #[test]
    fn cloud_only_files_take_no_space() {
        assert_eq!(counted_len(5000, 0x20), 5000); // ARCHIVE
        assert_eq!(counted_len(5000, 0x400000), 0); // RECALL_ON_DATA_ACCESS (OneDrive)
        assert_eq!(counted_len(5000, 0x40000), 0); // RECALL_ON_OPEN
        assert_eq!(counted_len(5000, 0x1000), 0); // OFFLINE
    }

    #[test]
    fn strips_verbatim_prefixes() {
        assert_eq!(strip_verbatim("\\\\?\\C:\\Users\\Sam"), "C:\\Users\\Sam");
        assert_eq!(strip_verbatim("\\\\?\\C:\\"), "C:\\");
        assert_eq!(strip_verbatim("\\\\?\\UNC\\server\\share\\x"), "\\\\server\\share\\x");
        assert_eq!(strip_verbatim("/home/sam"), "/home/sam");
    }

    #[test]
    fn resolve_root_rejects_missing_and_files() {
        let d = tempfile::tempdir().unwrap();
        assert!(resolve_root(&d.path().join("nope").to_string_lossy()).is_err());
        std::fs::write(d.path().join("f"), b"x").unwrap();
        assert!(resolve_root(&d.path().join("f").to_string_lossy()).is_err());
        assert!(resolve_root("").is_err());
    }

    #[cfg(unix)]
    #[test]
    fn resolve_root_follows_a_linked_root_to_its_real_place() {
        let d = tempfile::tempdir().unwrap();
        let real = d.path().join("real");
        std::fs::create_dir(&real).unwrap();
        std::os::unix::fs::symlink(&real, d.path().join("link")).unwrap();
        let got = resolve_root(&format!("\"{}\"", d.path().join("link").display())).unwrap();
        assert_eq!(got, std::fs::canonicalize(&real).unwrap().to_string_lossy());
    }

    #[cfg(windows)]
    #[test]
    fn resolve_root_on_windows() {
        assert_eq!(resolve_root("C:").unwrap(), "C:\\");
        let d = tempfile::tempdir().unwrap();
        let real = d.path().join("real");
        std::fs::create_dir(&real).unwrap();
        let j = d.path().join("junction");
        let ok = std::process::Command::new("cmd").args(["/C", "mklink", "/J"]).arg(&j).arg(&real).output().unwrap().status.success();
        assert!(ok);
        let got = resolve_root(&j.to_string_lossy()).unwrap();
        assert!(got.to_lowercase().ends_with("\\real"), "{got}");
        assert!(!got.starts_with("\\\\?"), "{got}");
    }

    #[test]
    fn cancelled_scan_returns() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("f"), b"abc").unwrap();
        let p = ScanProgress::default();
        p.cancel.store(true, Ordering::Relaxed);
        let t = scan(d.path(), &p);
        assert_eq!(t.len(), 1);
        assert_eq!(t.size(ROOT), 0);
    }
}
