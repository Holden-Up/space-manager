//! Where Windows keeps things on this computer.

use crate::paths::norm;

/// Well-known folders, all [`norm`]alized.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Env {
    pub system_drive: String,
    pub windows_dir: String,
    pub program_files: Vec<String>,
    pub program_data: String,
    pub user_profile: String,
    pub appdata: String,
    pub local_appdata: String,
    pub temp: String,
    /// OneDrive folders: deleting there deletes from the cloud too.
    pub cloud: Vec<String>,
}

fn var(name: &str, fallback: &str) -> String {
    norm(&std::env::var(name).unwrap_or_else(|_| fallback.to_string()))
}

impl Env {
    /// Reads this computer's folders from the environment.
    pub fn from_system() -> Env {
        let system_drive = var("SystemDrive", "C:");
        let mut program_files = Vec::new();
        for name in ["ProgramFiles", "ProgramFiles(x86)", "ProgramW6432"] {
            if let Ok(v) = std::env::var(name) {
                let v = norm(&v);
                if !v.is_empty() && !program_files.contains(&v) {
                    program_files.push(v);
                }
            }
        }
        Env {
            windows_dir: var("SystemRoot", "C:\\Windows"),
            program_data: var("ProgramData", "C:\\ProgramData"),
            user_profile: var("USERPROFILE", ""),
            appdata: var("APPDATA", ""),
            local_appdata: var("LOCALAPPDATA", ""),
            temp: norm(&std::env::temp_dir().to_string_lossy()),
            system_drive,
            program_files,
            cloud: ["OneDrive", "OneDriveConsumer", "OneDriveCommercial"]
                .iter()
                .filter_map(|n| std::env::var(n).ok())
                .map(|v| norm(&v))
                .filter(|v| !v.is_empty())
                .fold(Vec::new(), |mut acc, v| {
                    if !acc.contains(&v) {
                        acc.push(v);
                    }
                    acc
                }),
        }
    }

    /// A typical machine with user "Sam", for tests.
    pub fn sample() -> Env {
        Env {
            system_drive: "c:\\".into(),
            windows_dir: "c:\\windows".into(),
            program_files: vec!["c:\\program files".into(), "c:\\program files (x86)".into()],
            program_data: "c:\\programdata".into(),
            user_profile: "c:\\users\\sam".into(),
            appdata: "c:\\users\\sam\\appdata\\roaming".into(),
            local_appdata: "c:\\users\\sam\\appdata\\local".into(),
            temp: "c:\\users\\sam\\appdata\\local\\temp".into(),
            cloud: Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sample_is_normalized() {
        let e = Env::sample();
        assert_eq!(e.system_drive, "c:\\");
        assert_eq!(e.temp, "c:\\users\\sam\\appdata\\local\\temp");
        assert_eq!(e.program_files.len(), 2);
    }

    #[cfg(windows)]
    #[test]
    fn reads_this_computer() {
        let e = Env::from_system();
        assert!(e.windows_dir.ends_with("\\windows"));
        assert!(!e.user_profile.is_empty());
    }
}
