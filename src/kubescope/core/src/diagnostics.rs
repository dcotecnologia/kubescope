//! The log files of the app and what a person reading a shared log needs to know
//! about the machine, ported from `kubescope.utils.diagnostics`.
//!
//! The debug log is off by default. When it is on, it records what the app does
//! (which cluster requests and cloud CLI commands ran, how long they took, how
//! they ended) and never the content of Pod logs or resources.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use crate::about::VERSION;
use crate::app;
use crate::paths::log_directory;

pub const LOG_FILE: &str = "kubescope-next.log";
pub const CRASH_FILE: &str = "crash.log";
/// The most the debug log grows to before it is rotated.
pub const MAX_BYTES: u64 = 1_000_000;
pub const BACKUPS: usize = 3;
pub const MAX_AGE_DAYS: u64 = 30;

pub fn log_file() -> PathBuf {
    log_directory().join(LOG_FILE)
}

/// The short git commit this build is from.
pub fn commit() -> &'static str {
    env!("KUBESCOPE_COMMIT")
}

/// The debug log, its backups and the crash log, nothing else in the folder; only
/// those not written for longer than `max_age_days` when it is given. `keep`
/// names files that are open for writing right now.
pub fn log_files_in(
    directory: &Path,
    max_age_days: Option<u64>,
    now: SystemTime,
    keep: &[&str],
) -> Vec<PathBuf> {
    let limit = max_age_days.and_then(|days| now.checked_sub(Duration::from_secs(days * 86400)));
    let Ok(entries) = std::fs::read_dir(directory) else {
        return Vec::new();
    };
    let mut found: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            (name.starts_with(LOG_FILE) || name.starts_with(CRASH_FILE))
                && !keep.contains(&name.as_str())
        })
        .filter(|path| {
            let Ok(meta) = path.metadata() else {
                return false;
            };
            meta.is_file() && limit.is_none_or(|limit| meta.modified().is_ok_and(|at| at < limit))
        })
        .collect();
    found.sort();
    found
}

/// The log files of the folder of the app.
pub fn log_files(max_age_days: Option<u64>, keep: &[&str]) -> Vec<PathBuf> {
    log_files_in(&log_directory(), max_age_days, SystemTime::now(), keep)
}

/// Delete the debug log, its backups and the crash log not written for longer
/// than `max_age_days`; nothing else in the folder is touched. Returns what could
/// not be deleted, with the reason.
pub fn purge_old_logs_in(
    directory: &Path,
    max_age_days: u64,
    now: SystemTime,
    keep: &[&str],
) -> Vec<(PathBuf, String)> {
    let mut failed = Vec::new();
    for path in log_files_in(directory, Some(max_age_days), now, keep) {
        match std::fs::remove_file(&path) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => failed.push((path, error.to_string())),
        }
    }
    failed
}

/// What a person reading a shared log needs to know about the machine.
pub fn describe_environment() -> Vec<String> {
    vec![
        format!("{} {VERSION} (commit {})", app::NAME, commit()),
        format!(
            "Rust {} on {} {}",
            option_env!("CARGO_PKG_RUST_VERSION")
                .filter(|v| !v.is_empty())
                .unwrap_or("stable"),
            std::env::consts::OS,
            std::env::consts::ARCH
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn touch(directory: &Path, name: &str, age_days: u64) {
        let path = directory.join(name);
        std::fs::write(&path, "x").unwrap();
        let file = std::fs::File::options().write(true).open(&path).unwrap();
        file.set_modified(SystemTime::now() - Duration::from_secs(age_days * 86400))
            .unwrap();
    }

    #[test]
    fn only_the_logs_of_the_app_are_found_and_only_the_old_ones_when_asked() {
        let dir = tempfile::tempdir().unwrap();
        for (name, age) in [
            ("kubescope-next.log", 1),
            ("kubescope-next.log.1", 40),
            ("crash.log", 60),
            ("notes.txt", 90),
            ("other.log", 90),
        ] {
            touch(dir.path(), name, age);
        }
        let names = |found: Vec<PathBuf>| -> Vec<String> {
            found
                .iter()
                .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
                .collect()
        };
        let now = SystemTime::now();
        assert_eq!(
            names(log_files_in(dir.path(), None, now, &[])),
            ["crash.log", "kubescope-next.log", "kubescope-next.log.1"]
        );
        assert_eq!(
            names(log_files_in(dir.path(), Some(30), now, &[])),
            ["crash.log", "kubescope-next.log.1"]
        );
        assert_eq!(
            names(log_files_in(dir.path(), None, now, &["kubescope-next.log"])),
            ["crash.log", "kubescope-next.log.1"]
        );
        assert!(purge_old_logs_in(dir.path(), 30, now, &[]).is_empty());
        assert!(
            dir.path().join("notes.txt").exists() && dir.path().join("kubescope-next.log").exists()
        );
        assert!(!dir.path().join("crash.log").exists());
        assert!(log_files_in(&dir.path().join("none"), None, now, &[]).is_empty());
    }

    #[test]
    fn the_environment_names_the_app_and_its_commit() {
        let lines = describe_environment();
        assert!(lines[0].starts_with("Kubescope Next "), "{lines:?}");
        assert!(lines[0].contains("(commit "));
    }
}
