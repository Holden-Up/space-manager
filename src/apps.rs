//! Installed programs, from the same registry keys Windows Settings uses.

use crate::env::Env;
use crate::paths::{is_within, norm};

/// One entry from Windows' list of installed programs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstalledApp {
    pub name: String,
    pub publisher: String,
    /// The vendor's uninstall command, as stored in the registry.
    pub uninstall_cmd: Option<String>,
    /// Normalized install folder, only when it is safe to treat it as the app's own.
    pub install_location: Option<String>,
    /// The installer's own size estimate, in bytes.
    pub estimated_size: u64,
}

/// All installed apps, for matching folders to the app that owns them.
#[derive(Debug, Clone, Default)]
pub struct AppIndex {
    pub apps: Vec<InstalledApp>,
}

impl AppIndex {
    /// The app whose install folder contains `norm_path`. The deepest folder wins.
    pub fn app_for(&self, norm_path: &str) -> Option<&InstalledApp> {
        self.apps
            .iter()
            .filter(|a| a.install_location.as_deref().is_some_and(|l| is_within(norm_path, l)))
            .max_by_key(|a| a.install_location.as_ref().map_or(0, |l| l.len()))
    }
}

/// Cleans a registry `InstallLocation`. Returns `None` when it is empty, a
/// drive root, inside Windows, or a shared folder such as `Program Files` or
/// the user profile (or a parent of one): treating those as one app's folder
/// would protect, or offer up, far too much.
pub fn sanitize_install_location(raw: &str, env: &Env) -> Option<String> {
    let loc = norm(raw.trim().trim_matches('"'));
    if loc.is_empty() || loc.ends_with(":\\") || is_within(&loc, &env.windows_dir) {
        return None;
    }
    let mut shared: Vec<String> = vec![
        env.windows_dir.clone(),
        env.program_data.clone(),
        env.user_profile.clone(),
        env.appdata.clone(),
        env.local_appdata.clone(),
        format!("{}\\programs", env.local_appdata),
        env.temp.clone(),
    ];
    shared.extend(env.program_files.iter().cloned());
    if shared.iter().any(|s| !s.is_empty() && is_within(s, &loc)) {
        return None;
    }
    Some(loc)
}

/// Splits an uninstall command into (program, arguments).
pub fn parse_command(cmd: &str) -> (String, String) {
    let cmd = cmd.trim();
    if let Some(rest) = cmd.strip_prefix('"') {
        if let Some(end) = rest.find('"') {
            return (rest[..end].to_string(), rest[end + 1..].trim().to_string());
        }
        return (rest.to_string(), String::new());
    }
    // Unquoted paths may contain spaces: cut after the first ".exe" that ends a word.
    let lower = cmd.to_lowercase();
    let mut from = 0;
    while let Some(i) = lower[from..].find(".exe") {
        let end = from + i + 4;
        if end == cmd.len() || cmd[end..].starts_with(char::is_whitespace) {
            return (cmd[..end].to_string(), cmd[end..].trim().to_string());
        }
        from = end;
    }
    match cmd.split_once(char::is_whitespace) {
        Some((p, a)) => (p.to_string(), a.trim().to_string()),
        None => (cmd.to_string(), String::new()),
    }
}

/// Reads HKLM (64- and 32-bit views) and HKCU uninstall entries.
#[cfg(windows)]
pub fn read_installed(env: &Env) -> AppIndex {
    use windows_sys::Win32::System::Registry::{
        HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_32KEY, KEY_WOW64_64KEY,
    };
    const PATH: &str = "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall";
    let mut apps: Vec<InstalledApp> = Vec::new();
    for (root, view) in [
        (HKEY_LOCAL_MACHINE, KEY_WOW64_64KEY),
        (HKEY_LOCAL_MACHINE, KEY_WOW64_32KEY),
        (HKEY_CURRENT_USER, 0),
    ] {
        let Some(key) = reg::open(root, PATH, KEY_READ | view) else { continue };
        for sub in reg::subkeys(&key) {
            let Some(k) = reg::open(key.0, &sub, KEY_READ | view) else { continue };
            let Some(name) = reg::string(&k, "DisplayName").filter(|n| !n.trim().is_empty()) else { continue };
            if reg::dword(&k, "SystemComponent") == Some(1) || reg::string(&k, "ParentKeyName").is_some() {
                continue;
            }
            if apps.iter().any(|a| a.name == name) {
                continue;
            }
            apps.push(InstalledApp {
                name,
                publisher: reg::string(&k, "Publisher").unwrap_or_default(),
                uninstall_cmd: reg::string(&k, "UninstallString").filter(|s| !s.trim().is_empty()),
                install_location: reg::string(&k, "InstallLocation")
                    .and_then(|l| sanitize_install_location(&l, env)),
                estimated_size: u64::from(reg::dword(&k, "EstimatedSize").unwrap_or(0)) * 1024,
            });
        }
    }
    apps.sort_by_key(|a| a.name.to_lowercase());
    AppIndex { apps }
}

/// Expands `%Name%` variables, as registry REG_EXPAND_SZ values need.
#[cfg(windows)]
pub fn expand_env(s: &str) -> String {
    use windows_sys::Win32::System::Environment::ExpandEnvironmentStringsW;
    let src: Vec<u16> = s.encode_utf16().chain(Some(0)).collect();
    let mut buf = vec![0u16; 1024];
    loop {
        let n = unsafe { ExpandEnvironmentStringsW(src.as_ptr(), buf.as_mut_ptr(), buf.len() as u32) } as usize;
        if n == 0 {
            return s.to_string();
        }
        if n <= buf.len() {
            return String::from_utf16_lossy(&buf[..n.saturating_sub(1)]);
        }
        buf.resize(n, 0);
    }
}

#[cfg(windows)]
mod reg {
    use windows_sys::Win32::Foundation::ERROR_SUCCESS;
    use windows_sys::Win32::System::Registry::{
        HKEY, REG_DWORD, REG_EXPAND_SZ, REG_SAM_FLAGS, REG_SZ, RegCloseKey, RegEnumKeyExW,
        RegOpenKeyExW, RegQueryValueExW,
    };

    pub struct Key(pub HKEY);
    impl Drop for Key {
        fn drop(&mut self) {
            unsafe { RegCloseKey(self.0) };
        }
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }

    pub fn open(root: HKEY, path: &str, sam: REG_SAM_FLAGS) -> Option<Key> {
        let mut h: HKEY = std::ptr::null_mut();
        let w = wide(path);
        let r = unsafe { RegOpenKeyExW(root, w.as_ptr(), 0, sam, &mut h) };
        (r == ERROR_SUCCESS).then_some(Key(h))
    }

    pub fn subkeys(k: &Key) -> Vec<String> {
        let mut out = Vec::new();
        let mut buf = [0u16; 512];
        for i in 0.. {
            let mut len = buf.len() as u32;
            let r = unsafe {
                RegEnumKeyExW(k.0, i, buf.as_mut_ptr(), &mut len, std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut())
            };
            if r != ERROR_SUCCESS {
                break;
            }
            out.push(String::from_utf16_lossy(&buf[..len as usize]));
        }
        out
    }

    fn raw(k: &Key, name: &str) -> Option<(u32, Vec<u8>)> {
        let w = wide(name);
        let mut ty = 0u32;
        let mut len = 0u32;
        let r = unsafe { RegQueryValueExW(k.0, w.as_ptr(), std::ptr::null(), &mut ty, std::ptr::null_mut(), &mut len) };
        if r != ERROR_SUCCESS {
            return None;
        }
        let mut data = vec![0u8; len as usize];
        let r = unsafe { RegQueryValueExW(k.0, w.as_ptr(), std::ptr::null(), &mut ty, data.as_mut_ptr(), &mut len) };
        (r == ERROR_SUCCESS).then(|| {
            data.truncate(len as usize);
            (ty, data)
        })
    }

    pub fn string(k: &Key, name: &str) -> Option<String> {
        let (ty, data) = raw(k, name)?;
        if ty != REG_SZ && ty != REG_EXPAND_SZ {
            return None;
        }
        let units: Vec<u16> = data.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
        let end = units.iter().position(|&u| u == 0).unwrap_or(units.len());
        let text = String::from_utf16_lossy(&units[..end]);
        Some(if ty == REG_EXPAND_SZ { super::expand_env(&text) } else { text })
    }

    pub fn dword(k: &Key, name: &str) -> Option<u32> {
        let (ty, data) = raw(k, name)?;
        (ty == REG_DWORD && data.len() >= 4).then(|| u32::from_le_bytes([data[0], data[1], data[2], data[3]]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::env::Env;

    fn app(name: &str, loc: &str) -> InstalledApp {
        InstalledApp {
            name: name.into(),
            publisher: String::new(),
            uninstall_cmd: None,
            install_location: Some(loc.into()),
            estimated_size: 0,
        }
    }

    #[test]
    fn rejects_bad_install_locations() {
        let e = Env::sample();
        for bad in [
            "",
            "C:\\",
            "C:\\Program Files",
            "\"C:\\Program Files\\\"",
            "C:\\Users\\Sam",
            "C:\\Windows\\System32",
            "C:\\Users\\Sam\\AppData\\Local",
            "C:\\Users\\Sam\\AppData\\Local\\Programs",
            "C:\\ProgramData",
            "C:\\Users",
        ] {
            assert_eq!(sanitize_install_location(bad, &e), None, "{bad}");
        }
        assert_eq!(
            sanitize_install_location("\"C:\\Program Files\\Adobe\\Premiere Pro\\\"", &e).as_deref(),
            Some("c:\\program files\\adobe\\premiere pro")
        );
    }

    #[test]
    fn deepest_app_wins() {
        let idx = AppIndex {
            apps: vec![
                app("Adobe", "c:\\program files\\adobe"),
                app("Premiere", "c:\\program files\\adobe\\premiere pro"),
            ],
        };
        assert_eq!(idx.app_for("c:\\program files\\adobe\\premiere pro\\x.dll").unwrap().name, "Premiere");
        assert_eq!(idx.app_for("c:\\program files\\adobe\\other").unwrap().name, "Adobe");
        assert!(idx.app_for("c:\\games").is_none());
    }

    #[test]
    fn parses_uninstall_commands() {
        let s = |a: &str, b: &str| (a.to_string(), b.to_string());
        assert_eq!(parse_command("\"C:\\Program Files\\Foo\\unins000.exe\" /S"), s("C:\\Program Files\\Foo\\unins000.exe", "/S"));
        assert_eq!(parse_command("C:\\Program Files\\Foo\\uninst.exe"), s("C:\\Program Files\\Foo\\uninst.exe", ""));
        assert_eq!(parse_command("C:\\Program Files\\Foo\\uninst.exe --remove now"), s("C:\\Program Files\\Foo\\uninst.exe", "--remove now"));
        assert_eq!(parse_command("MsiExec.exe /X{1234}"), s("MsiExec.exe", "/X{1234}"));
    }

    #[cfg(windows)]
    #[test]
    fn expands_environment_variables() {
        let got = expand_env("%SystemRoot%\\System32\\msiexec.exe").to_lowercase();
        assert!(got.ends_with("\\windows\\system32\\msiexec.exe"), "{got}");
        assert_eq!(expand_env("C:\\plain"), "C:\\plain");
    }

    #[cfg(windows)]
    #[test]
    fn reads_some_installed_apps() {
        assert!(!read_installed(&Env::from_system()).apps.is_empty());
    }
}
