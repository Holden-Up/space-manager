//! Things that change the disk: deleting, launching uninstallers, logging.

pub mod log;
#[cfg(windows)]
pub mod win;

use std::path::Path;

use crate::safety::Verdict;
use crate::scan::tree::NodeId;
use log::{LogEntry, append};

const FOF_SILENT: u16 = 0x4;
const FOF_NOCONFIRMATION: u16 = 0x10;
const FOF_ALLOWUNDO: u16 = 0x40;
const FOF_NOERRORUI: u16 = 0x400;
const FOF_WANTNUKEWARNING: u16 = 0x4000;

/// Flags for `SHFileOperationW`. Always asks before destroying an item that
/// doesn't fit in the Recycle Bin, even though other prompts are off.
pub fn recycle_flags(permanent: bool) -> u16 {
    let base = FOF_NOCONFIRMATION | FOF_SILENT | FOF_NOERRORUI | FOF_WANTNUKEWARNING;
    if permanent { base } else { base | FOF_ALLOWUNDO }
}

/// Deletes every allowed target (to the Recycle Bin unless `permanent`) and
/// logs each one. Panics if asked to skip the Recycle Bin for anything that
/// isn't safe to clean: the window must never offer that. `owner` is the
/// app's window handle on Windows (0 for none).
pub fn run_deletes(verdict: &Verdict, permanent: bool, log_path: &Path, owner: isize) -> Vec<(NodeId, Result<(), String>)> {
    assert!(!permanent || verdict.can_delete_permanently(), "permanent delete of non-Safe items");
    let action = if permanent { "DELETE" } else { "RECYCLE" };
    verdict
        .allowed
        .iter()
        .map(|t| {
            let result = delete_one(&t.path, t.is_link, permanent, owner);
            let _ = append(
                log_path,
                &LogEntry {
                    action,
                    ok: result.is_ok(),
                    size: t.size,
                    path: t.path.clone(),
                    detail: result.as_ref().err().cloned().unwrap_or_default(),
                },
            );
            (t.id, result)
        })
        .collect()
}

#[cfg(windows)]
fn delete_one(path: &str, _is_link: bool, permanent: bool, owner: isize) -> Result<(), String> {
    win::delete(path, permanent, owner)
}

/// Development builds on other systems delete directly.
#[cfg(not(windows))]
fn delete_one(path: &str, is_link: bool, _permanent: bool, _owner: isize) -> Result<(), String> {
    let p = Path::new(path);
    let r = if is_link || !p.is_dir() { std::fs::remove_file(p) } else { std::fs::remove_dir_all(p) };
    r.map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::classify::Category;
    use crate::safety::{Target, Verdict};

    #[test]
    fn recycle_flags_never_silently_nuke() {
        assert!(recycle_flags(false) & 0x40 != 0, "ALLOWUNDO");
        assert!(recycle_flags(false) & 0x4000 != 0, "WANTNUKEWARNING");
        assert!(recycle_flags(true) & 0x4000 != 0, "WANTNUKEWARNING");
        assert!(recycle_flags(true) & 0x40 == 0);
    }

    /// On Windows this path goes to the real Recycle Bin, so it runs only
    /// elsewhere; `win::tests::recycles_a_temp_file` covers Windows on request.
    #[cfg(not(windows))]
    #[test]
    fn run_deletes_removes_and_logs() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("junk.tmp");
        std::fs::write(&f, b"abc").unwrap();
        let log = d.path().join("log").join("actions.log");
        let v = Verdict {
            allowed: vec![Target { id: 7, path: f.to_string_lossy().into(), size: 3, category: Category::TempFiles, is_link: false, in_use_checked: true }],
            refused: vec![],
        };
        let results = run_deletes(&v, false, &log, 0);
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].0, 7);
        assert!(results[0].1.is_ok());
        assert!(!f.exists());
        let text = std::fs::read_to_string(&log).unwrap();
        assert_eq!(text.lines().count(), 1);
        assert!(text.contains("\tOK\t3\t"));
    }

    #[test]
    #[should_panic]
    fn permanent_delete_of_unrecognised_items_is_impossible() {
        let v = Verdict {
            allowed: vec![Target { id: 1, path: "/nonexistent".into(), size: 1, category: Category::Other, is_link: false, in_use_checked: true }],
            refused: vec![],
        };
        run_deletes(&v, true, std::path::Path::new("/dev/null"), 0);
    }
}
