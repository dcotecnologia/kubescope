//! Capture an unhandled error and keep it for the next start, with no network,
//! ported from `kubescope.utils.crashreport`.
//!
//! Two things run all the time, and both cost next to nothing: a bounded list of
//! the last records kept in memory (the text is only built when a report is
//! written), and a panic hook. When a panic happens, a report with the build, the
//! machine, the backtrace and the recent records is written to the logs folder.
//! The next start offers it to the person, who reads it and decides whether to
//! open an issue. Nothing is sent by the app.

use std::backtrace::Backtrace;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, Once};
use std::time::{SystemTime, UNIX_EPOCH};

use chrono::{DateTime, Utc};

use crate::about::{PROJECT_URL, VERSION};
use crate::diagnostics::describe_environment;
use crate::paths::log_directory;
use crate::redact::redact;

pub const REPORT_FILE: &str = "crash-report.txt";
pub const RECENT_RECORDS: usize = 200;
pub const ISSUE_CHARS: usize = 3000;
pub const ISSUE_FORM: &str = "bug_report.yml";

/// One record kept in memory: when (seconds since the epoch), level, who, what.
#[derive(Debug, Clone, PartialEq)]
pub struct Record {
    pub created: f64,
    pub level: String,
    pub name: String,
    pub text: String,
}

static RECENT: Mutex<VecDeque<Record>> = Mutex::new(VecDeque::new());

/// Remember an INFO (or above) record of the app, in memory only. DEBUG detail
/// is not kept: it is what the debug log is for.
pub fn remember(level: &str, name: &str, text: &str) {
    let created = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64());
    if let Ok(mut recent) = RECENT.lock() {
        if recent.len() == RECENT_RECORDS {
            recent.pop_front();
        }
        recent.push_back(Record {
            created,
            level: level.into(),
            name: name.into(),
            text: text.into(),
        });
    }
}

fn recent_lines(records: &[Record]) -> Vec<String> {
    records
        .iter()
        .map(|r| {
            let time = DateTime::<Utc>::from_timestamp(r.created as i64, 0).unwrap_or_default();
            format!(
                "{} {:<7} {}: {}",
                time.format("%H:%M:%S"),
                r.level,
                r.name,
                r.text
            )
        })
        .collect()
}

/// The text a person reads and may share: only the first line of the message,
/// since an error from the cluster can quote what it was reading.
pub fn build_report(
    kind: &str,
    message: &str,
    backtrace: &str,
    thread: &str,
    records: &[Record],
) -> String {
    let message = message.lines().next().unwrap_or("");
    let recent = recent_lines(records);
    let mut lines = vec![
        format!("Unhandled {kind} in thread {thread}"),
        String::new(),
    ];
    lines.extend(describe_environment());
    lines.extend([
        String::new(),
        "Backtrace (most recent call first):".to_string(),
        backtrace.trim_end().to_string(),
        format!("{kind}: {message}")
            .trim_end_matches([':', ' '])
            .to_string(),
        String::new(),
        "Recent records (newest last):".to_string(),
    ]);
    if recent.is_empty() {
        lines.push("none".into());
    } else {
        lines.extend(recent);
    }
    redact(&lines.join("\n")) + "\n"
}

/// Write the report of this error in a folder; reporting must never fail loudly.
pub fn record_in(directory: &Path, kind: &str, message: &str, backtrace: &str, thread: &str) {
    let records: Vec<Record> = RECENT
        .lock()
        .map(|r| r.iter().cloned().collect())
        .unwrap_or_default();
    let report = build_report(kind, message, backtrace, thread, &records);
    if std::fs::create_dir_all(directory)
        .and_then(|()| std::fs::write(directory.join(REPORT_FILE), report))
        .is_err()
    {
        eprintln!("Could not write the crash report");
    }
}

/// Start reporting panics; safe to call again.
pub fn install() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            let message = info
                .payload()
                .downcast_ref::<&str>()
                .map(|s| (*s).to_string())
                .or_else(|| info.payload().downcast_ref::<String>().cloned())
                .unwrap_or_default();
            let thread = std::thread::current()
                .name()
                .unwrap_or("unnamed")
                .to_string();
            let place = info
                .location()
                .map(|l| format!(" at {}:{}", l.file(), l.line()))
                .unwrap_or_default();
            record_in(
                &log_directory(),
                "panic",
                &message,
                &format!("{place}\n{}", Backtrace::force_capture()),
                &thread,
            );
            previous(info);
        }));
    });
}

fn report_path() -> PathBuf {
    log_directory().join(REPORT_FILE)
}

/// The report left by an earlier run, if there is one.
pub fn pending_report_in(directory: &Path) -> Option<String> {
    std::fs::read_to_string(directory.join(REPORT_FILE))
        .ok()
        .filter(|t| !t.is_empty())
}

pub fn pending_report() -> Option<String> {
    pending_report_in(report_path().parent()?)
}

pub fn discard_report_in(directory: &Path) {
    if let Err(error) = std::fs::remove_file(directory.join(REPORT_FILE))
        && error.kind() != std::io::ErrorKind::NotFound
    {
        eprintln!("Could not delete the report: {error}");
    }
}

pub fn discard_report() {
    discard_report_in(&log_directory());
}

/// Python's `urllib.parse.quote_plus`.
fn quote_plus(text: &str) -> String {
    let mut out = String::new();
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'_' | b'.' | b'-' | b'~' => {
                out.push(byte as char)
            }
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// The new-issue page of the project with the bug form filled in. The start of
/// the report goes in the address (the rest is for the person to paste), so it
/// stays short enough for GitHub.
pub fn issue_url(report: &str) -> String {
    let mut cut: String = report.chars().take(ISSUE_CHARS).collect();
    if report.chars().count() > ISSUE_CHARS {
        cut.push_str("\n[cut: paste the rest of the report here]");
    }
    let first = report.lines().next().unwrap_or("");
    let title = format!("bug: {}", first.strip_prefix("Unhandled ").unwrap_or(first));
    let fields = [
        ("template", ISSUE_FORM),
        ("title", title.as_str()),
        (
            "summary",
            "Kubescope Next reported an unhandled error (the report below was made by the app and read before sending).",
        ),
        ("version", VERSION),
        ("logs", cut.as_str()),
    ];
    let query: Vec<String> = fields
        .iter()
        .map(|(k, v)| format!("{k}={}", quote_plus(v)))
        .collect();
    format!("{PROJECT_URL}/issues/new?{}", query.join("&"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(text: &str) -> Record {
        Record {
            created: 3661.0,
            level: "INFO".into(),
            name: "kubescope".into(),
            text: text.into(),
        }
    }

    #[test]
    fn the_report_has_the_first_line_of_the_message_and_the_recent_records() {
        let report = build_report(
            "panic",
            "boom\nsecret detail",
            "frame 1\n",
            "main",
            &[record("started")],
        );
        assert!(
            report.starts_with("Unhandled panic in thread main\n\n"),
            "{report}"
        );
        assert!(report.contains("\npanic: boom\n") && !report.contains("secret detail"));
        assert!(report.contains("Backtrace (most recent call first):\nframe 1\n"));
        assert!(
            report
                .ends_with("Recent records (newest last):\n01:01:01 INFO    kubescope: started\n")
        );
        assert!(
            build_report("panic", "", "", "t", &[])
                .ends_with("Recent records (newest last):\nnone\n")
        );
    }

    #[test]
    fn the_report_never_carries_a_secret() {
        let report = build_report("panic", "token=abc123 failed", "", "t", &[]);
        assert!(!report.contains("abc123"), "{report}");
    }

    #[test]
    fn a_report_is_kept_for_the_next_start_until_it_is_discarded() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(pending_report_in(dir.path()), None);
        record_in(&dir.path().join("logs"), "panic", "boom", "", "main");
        let text = pending_report_in(&dir.path().join("logs")).unwrap();
        assert!(text.starts_with("Unhandled panic in thread main"));
        discard_report_in(&dir.path().join("logs"));
        discard_report_in(&dir.path().join("logs"));
        assert_eq!(pending_report_in(&dir.path().join("logs")), None);
    }

    #[test]
    fn the_issue_address_carries_the_start_of_the_report() {
        let url = issue_url("Unhandled panic in thread main\nline é");
        assert!(url.starts_with(&format!("{PROJECT_URL}/issues/new?template=bug_report.yml&title=bug%3A+panic+in+thread+main&summary=")));
        assert!(
            url.contains(&format!("&version={VERSION}&logs=Unhandled+panic"))
                && url.ends_with("line+%C3%A9")
        );
        let long = issue_url(&"x".repeat(ISSUE_CHARS + 1));
        assert!(
            long.contains("%5Bcut%3A+paste+the+rest+of+the+report+here%5D"),
            "{long}"
        );
    }
}
