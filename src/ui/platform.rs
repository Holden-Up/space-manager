//! The few Windows calls the window needs, with stand-ins for Linux dev runs.

use crate::apps::AppIndex;
use crate::env::Env;

#[cfg(windows)]
use crate::actions::win;

pub fn read_apps(env: &Env) -> AppIndex {
    #[cfg(windows)]
    return crate::apps::read_installed(env);
    #[cfg(not(windows))]
    {
        let _ = env;
        AppIndex::default()
    }
}

/// Places you can scan: fixed drives on Windows, the home folder elsewhere.
pub fn roots() -> Vec<String> {
    #[cfg(windows)]
    return win::drives();
    #[cfg(not(windows))]
    vec![std::env::var("HOME").unwrap_or_else(|_| "/".into())]
}

/// (total, free) when `root` is a whole drive.
pub fn drive_space(root: &str) -> Option<(u64, u64)> {
    #[cfg(windows)]
    {
        let r = root.trim_end_matches('\\');
        if r.len() == 2 && r.ends_with(':') {
            return win::drive_space(root);
        }
        None
    }
    #[cfg(not(windows))]
    {
        let _ = root;
        None
    }
}

pub fn in_use(paths: &[String]) -> crate::safety::InUse {
    #[cfg(windows)]
    return win::processes_using(paths);
    #[cfg(not(windows))]
    {
        let _ = paths;
        crate::safety::InUse::Unchecked
    }
}

pub fn recycle_bin_size() -> Option<u64> {
    #[cfg(windows)]
    return Some(win::recycle_bin_size());
    #[cfg(not(windows))]
    None
}

pub fn empty_recycle_bin() -> Result<(), String> {
    #[cfg(windows)]
    return win::empty_recycle_bin();
    #[cfg(not(windows))]
    Err("Only available on Windows".into())
}

pub fn launch(program: &str, args: &str, elevate: bool) -> Result<(), String> {
    #[cfg(windows)]
    return win::launch(program, args, elevate);
    #[cfg(not(windows))]
    {
        let _ = elevate;
        std::process::Command::new(program).args(args.split_whitespace()).spawn().map(|_| ()).map_err(|e| e.to_string())
    }
}

/// Shows the item selected in Explorer (or opens the folder elsewhere).
pub fn reveal(path: &str) {
    #[cfg(windows)]
    let _ = win::launch("explorer.exe", &format!("/select,\"{path}\""), false);
    #[cfg(not(windows))]
    let _ = std::process::Command::new("xdg-open").arg(path).spawn();
}
