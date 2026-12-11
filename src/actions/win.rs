//! Windows calls: Recycle Bin, Restart Manager, ShellExecute, drive space.

use windows_sys::Win32::Foundation::{ERROR_MORE_DATA, ERROR_SUCCESS};
use windows_sys::Win32::Storage::FileSystem::{GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives};
use windows_sys::Win32::System::RestartManager::{
    CCH_RM_SESSION_KEY, RM_PROCESS_INFO, RmEndSession, RmGetList, RmRegisterResources, RmStartSession,
};
use windows_sys::Win32::UI::Shell::{
    FO_DELETE, SHEmptyRecycleBinW, SHFILEOPSTRUCTW, SHFileOperationW, SHQUERYRBINFO, SHQueryRecycleBinW,
    ShellExecuteW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

use super::recycle_flags;
use crate::safety::InUse;

const DRIVE_FIXED: u32 = 3;
const MAX_FILES_CHECKED: usize = 2000;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// Sends `path` to the Recycle Bin, or deletes it for good when `permanent`.
/// `owner` is the app's window handle (0 for none), so any question Windows
/// asks appears in front of the app.
pub fn delete(path: &str, permanent: bool, owner: isize) -> Result<(), String> {
    if path.encode_utf16().count() >= 260 {
        return Err("Path is too long for the Recycle Bin".into());
    }
    // SHFileOperation takes a list ending in two zeros.
    let mut from: Vec<u16> = path.encode_utf16().collect();
    from.extend([0, 0]);
    let mut op: SHFILEOPSTRUCTW = unsafe { std::mem::zeroed() };
    op.hwnd = owner as _;
    op.wFunc = FO_DELETE;
    op.pFrom = from.as_ptr();
    op.fFlags = recycle_flags(permanent);
    let r = unsafe { SHFileOperationW(&mut op) };
    if r != 0 {
        return Err(format!("Windows couldn't remove it (error {r:#x})"));
    }
    if op.fAnyOperationsAborted != 0 {
        return Err("Cancelled".into());
    }
    Ok(())
}

/// Who has these files open. For a folder, checks its files (links are not
/// followed). Reports `Unchecked` when Windows can't tell, or when a folder
/// holds more files than are worth checking.
pub fn processes_using(paths: &[String]) -> InUse {
    let mut files: Vec<Vec<u16>> = Vec::new();
    let mut complete = true;
    for p in paths {
        let path = std::path::Path::new(p);
        match std::fs::symlink_metadata(path) {
            Ok(m) if m.file_type().is_symlink() => {}
            Ok(m) if m.is_dir() => complete &= collect_files(path, &mut files),
            Ok(_) => files.push(wide(p)),
            Err(_) => complete = false,
        }
    }
    if files.is_empty() {
        return if complete { InUse::Free } else { InUse::Unchecked };
    }
    let ptrs: Vec<*const u16> = files.iter().map(|f| f.as_ptr()).collect();
    let mut session = 0u32;
    let mut key = [0u16; CCH_RM_SESSION_KEY as usize + 1];
    if unsafe { RmStartSession(&mut session, 0, key.as_mut_ptr()) } != ERROR_SUCCESS {
        return InUse::Unchecked;
    }
    let result = unsafe { list_users(session, &ptrs) };
    unsafe { RmEndSession(session) };
    match result {
        Some(names) if !names.is_empty() => InUse::Busy(names),
        Some(_) if complete => InUse::Free,
        _ => InUse::Unchecked,
    }
}

/// Registers the files and asks who uses them; `None` if Windows couldn't tell.
unsafe fn list_users(session: u32, ptrs: &[*const u16]) -> Option<Vec<String>> {
    let r = unsafe {
        RmRegisterResources(session, ptrs.len() as u32, ptrs.as_ptr(), 0, std::ptr::null(), 0, std::ptr::null())
    };
    if r != ERROR_SUCCESS {
        return None;
    }
    let mut infos: Vec<RM_PROCESS_INFO> = Vec::new();
    // The list can grow between calls, so retry a few times.
    for _ in 0..5 {
        let mut needed = 0u32;
        let mut count = infos.len() as u32;
        let mut reasons = 0u32;
        let ptr = if infos.is_empty() { std::ptr::null_mut() } else { infos.as_mut_ptr() };
        let r = unsafe { RmGetList(session, &mut needed, &mut count, ptr, &mut reasons) };
        if r == ERROR_SUCCESS {
            let mut names = Vec::new();
            for info in infos.iter().take(count as usize) {
                let end = info.strAppName.iter().position(|&c| c == 0).unwrap_or(info.strAppName.len());
                let name = String::from_utf16_lossy(&info.strAppName[..end]);
                if !name.is_empty() && !names.contains(&name) {
                    names.push(name);
                }
            }
            return Some(names);
        }
        if r != ERROR_MORE_DATA {
            return None;
        }
        infos = (0..needed + 4).map(|_| unsafe { std::mem::zeroed() }).collect();
    }
    None
}

/// Adds the folder's files to `out`. Returns false if it stopped early
/// (too many files, or a folder it couldn't read).
fn collect_files(dir: &std::path::Path, out: &mut Vec<Vec<u16>>) -> bool {
    let Ok(read) = std::fs::read_dir(dir) else { return false };
    for entry in read {
        let Ok(entry) = entry else { return false };
        if out.len() >= MAX_FILES_CHECKED {
            return false;
        }
        let Ok(ft) = entry.file_type() else { return false };
        if ft.is_symlink() {
            continue;
        }
        if ft.is_dir() {
            if !collect_files(&entry.path(), out) {
                return false;
            }
        } else {
            out.push(wide(&entry.path().to_string_lossy()));
        }
    }
    true
}

/// Opens a program the way Explorer would. `elevate` asks for admin (UAC).
pub fn launch(program: &str, args: &str, elevate: bool) -> Result<(), String> {
    let verb = wide(if elevate { "runas" } else { "open" });
    let file = wide(program);
    let params = wide(args);
    let r = unsafe {
        ShellExecuteW(std::ptr::null_mut(), verb.as_ptr(), file.as_ptr(), params.as_ptr(), std::ptr::null(), SW_SHOWNORMAL)
    };
    if r as isize > 32 { Ok(()) } else { Err(format!("Windows couldn't start {program} (error {})", r as isize)) }
}

/// Bytes in the Recycle Bin, all drives.
pub fn recycle_bin_size() -> u64 {
    let mut info: SHQUERYRBINFO = unsafe { std::mem::zeroed() };
    info.cbSize = std::mem::size_of::<SHQUERYRBINFO>() as u32;
    let r = unsafe { SHQueryRecycleBinW(std::ptr::null(), &mut info) };
    if r >= 0 { info.i64Size.max(0) as u64 } else { 0 }
}

/// Empties the Recycle Bin. Windows shows its own confirmation first.
pub fn empty_recycle_bin() -> Result<(), String> {
    let r = unsafe { SHEmptyRecycleBinW(std::ptr::null_mut(), std::ptr::null(), 0) };
    if r >= 0 { Ok(()) } else { Err(format!("The Recycle Bin wasn't emptied (error {r:#x})")) }
}

/// (total, free) bytes for the drive holding `root`, as seen by this user.
pub fn drive_space(root: &str) -> Option<(u64, u64)> {
    let w = wide(root);
    let (mut avail, mut total, mut free) = (0u64, 0u64, 0u64);
    let ok = unsafe { GetDiskFreeSpaceExW(w.as_ptr(), &mut avail, &mut total, &mut free) };
    (ok != 0).then_some((total, avail))
}

/// Fixed drives, like `C:\`.
pub fn drives() -> Vec<String> {
    let mask = unsafe { GetLogicalDrives() };
    (0..26u8)
        .filter(|i| mask & (1 << i) != 0)
        .map(|i| format!("{}:\\", (b'A' + i) as char))
        .filter(|d| unsafe { GetDriveTypeW(wide(d).as_ptr()) } == DRIVE_FIXED)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_path_is_an_error() {
        assert!(delete(&format!("C:\\{}", "a".repeat(300)), false, 0).is_err());
    }

    #[test]
    fn sees_own_open_file() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("held.txt");
        std::fs::write(&p, b"x").unwrap();
        let _held = std::fs::OpenOptions::new().read(true).write(true).open(&p).unwrap();
        let r = processes_using(&[p.to_string_lossy().into_owned()]);
        assert!(matches!(r, InUse::Busy(ref by) if !by.is_empty()), "{r:?}");
    }

    #[test]
    fn nobody_holds_a_closed_file() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("free.txt");
        std::fs::write(&p, b"x").unwrap();
        assert_eq!(processes_using(&[p.to_string_lossy().into_owned()]), InUse::Free);
    }

    #[test]
    fn huge_folder_is_reported_unchecked() {
        let d = tempfile::tempdir().unwrap();
        for i in 0..2001 {
            std::fs::write(d.path().join(format!("{i}.txt")), b"x").unwrap();
        }
        assert_eq!(processes_using(&[d.path().to_string_lossy().into_owned()]), InUse::Unchecked);
    }

    #[test]
    fn drive_space_for_system_drive() {
        let (total, free) = drive_space("C:\\").unwrap();
        assert!(total > free && total > 0);
        assert!(drives().iter().any(|d| d.eq_ignore_ascii_case("C:\\")));
    }

    /// Puts a small file in your Recycle Bin, so it only runs on request:
    /// `cargo test --target x86_64-pc-windows-gnu recycles_a_temp_file -- --ignored`
    #[test]
    #[ignore]
    fn recycles_a_temp_file() {
        let p = std::env::temp_dir().join("space-manager-test.txt");
        std::fs::write(&p, b"Space Manager test file. Safe to delete.").unwrap();
        delete(&p.to_string_lossy(), false, 0).unwrap();
        assert!(!p.exists());
    }
}
