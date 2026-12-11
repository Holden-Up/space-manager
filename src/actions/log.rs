//! The action log: one tab-separated line per action.

use std::io::Write;
use std::path::{Path, PathBuf};

/// One action, as written to the log.
#[derive(Debug, Clone)]
pub struct LogEntry {
    /// "RECYCLE", "DELETE", "UNINSTALL" or "EMPTY_BIN".
    pub action: &'static str,
    pub ok: bool,
    pub size: u64,
    pub path: String,
    pub detail: String,
}

/// `time  action  OK|FAIL  size  path  detail`, tab-separated, time in UTC.
pub fn format_line(unix_secs: u64, e: &LogEntry) -> String {
    let days = (unix_secs / 86_400) as i64;
    let rem = unix_secs % 86_400;
    let (y, m, d) = civil_from_days(days);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z\t{}\t{}\t{}\t{}\t{}\n",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60,
        e.action,
        if e.ok { "OK" } else { "FAIL" },
        e.size,
        e.path,
        e.detail
    )
}

/// Days since 1970-01-01 to (year, month, day). Howard Hinnant's algorithm.
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d)
}

/// Appends one entry, creating the folder if needed.
pub fn append(path: &Path, e: &LogEntry) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(path)?;
    f.write_all(format_line(now, e).as_bytes())
}

/// `%LOCALAPPDATA%\SpaceManager\actions.log`, or the temp folder if that isn't set.
pub fn default_path() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("SpaceManager")
        .join("actions.log")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log_line_format() {
        let e = LogEntry { action: "RECYCLE", ok: true, size: 42, path: "C:\\x".into(), detail: String::new() };
        assert_eq!(format_line(1_796_994_241, &e), "2026-12-11T13:04:01Z\tRECYCLE\tOK\t42\tC:\\x\t\n");
        assert_eq!(&format_line(0, &e)[..20], "1970-01-01T00:00:00Z");
        assert_eq!(&format_line(951_782_400, &e)[..10], "2000-02-29");
    }

    #[test]
    fn log_appends() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a").join("actions.log");
        let e = LogEntry { action: "UNINSTALL", ok: false, size: 0, path: "Foo".into(), detail: "cancelled".into() };
        append(&p, &e).unwrap();
        append(&p, &e).unwrap();
        let text = std::fs::read_to_string(&p).unwrap();
        assert_eq!(text.lines().count(), 2);
        assert!(text.lines().all(|l| l.ends_with("\tFAIL\t0\tFoo\tcancelled")));
    }
}
