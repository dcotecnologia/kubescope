//! The port forwards the app runs for the person: what a forward is and what
//! the output of its program says about it, ported from `kubescope.forwards`.
//!
//! A forward is a `kubectl port-forward` or an `aws ssm start-session` that the
//! app started when the person pressed Run, and that stays listed until it is
//! stopped. Running the program and reading its output is the job of the UI
//! layer.

use std::collections::BTreeMap;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{Value, json};

use crate::paths::config_directory;
use crate::pyish::{dumps, plain};

pub const STARTING: &str = "starting";
pub const RUNNING: &str = "running";
pub const FAILED: &str = "failed";
pub const STOPPED: &str = "stopped";

#[derive(Debug, Clone, PartialEq)]
pub struct Forward {
    pub number: i64,
    /// What is forwarded, such as "Service api" or "RDS orders".
    pub title: String,
    /// "kubectl" or "ssm".
    pub kind: String,
    pub command: Vec<String>,
    pub env: BTreeMap<String, String>,
    /// The local port.
    pub local: i64,
    /// Where it goes, such as "api:80".
    pub target: String,
    pub status: String,
    /// The last thing its program said.
    pub detail: String,
    /// The process of its program, once it started.
    pub pid: i64,
    /// Found running after the app restarted.
    pub adopted: bool,
}

impl Forward {
    pub fn new(number: i64, title: &str, kind: &str, command: &[&str]) -> Self {
        Self {
            number,
            title: title.into(),
            kind: kind.into(),
            command: command.iter().map(ToString::to_string).collect(),
            env: BTreeMap::new(),
            local: 0,
            target: String::new(),
            status: STARTING.into(),
            detail: String::new(),
            pid: 0,
            adopted: false,
        }
    }

    pub fn active(&self) -> bool {
        self.status == STARTING || self.status == RUNNING
    }
}

/// Whether something already listens on a local port.
pub fn port_in_use(port: u16) -> bool {
    TcpListener::bind(("127.0.0.1", port)).is_err()
}

/// The status a line of output tells, `None` when it tells none: the line that
/// says the port is open, for each program.
pub fn status_of(kind: &str, line: &str) -> Option<&'static str> {
    let open = match kind {
        "kubectl" => line.starts_with("Forwarding from"),
        "ssm" => line.contains("Waiting for connections") || line.contains("opened for"),
        _ => false,
    };
    open.then_some(RUNNING)
}

pub fn state_path() -> PathBuf {
    config_directory().join("forwards.json")
}

/// The text of the file that keeps the forwards that are running, with their
/// process, so that an app that is restarted or dies can find them again. The
/// environment, which can hold keys, is never kept.
pub fn saved_text(items: &[Forward]) -> String {
    let saved: Vec<Value> = items
        .iter()
        .filter(|item| item.active() && item.pid != 0)
        .map(|item| {
            json!({"title": item.title, "kind": item.kind, "command": item.command,
                   "local": item.local, "target": item.target, "pid": item.pid})
        })
        .collect();
    dumps(&Value::Array(saved), 2)
}

/// Keep the forwards that are running in `path`. An error is the warning the
/// app logs: the forwards are not kept, and nothing else changes.
pub fn save_to(path: &Path, items: &[Forward]) -> Result<(), String> {
    let write = || -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, saved_text(items))
    };
    write().map_err(|error| format!("Could not keep the forwards: {error}"))
}

pub fn save(items: &[Forward]) -> Result<(), String> {
    save_to(&state_path(), items)
}

/// Python's `int()` of a JSON value.
fn as_int(value: &Value) -> Option<i64> {
    match value {
        Value::Bool(flag) => Some(i64::from(*flag)),
        Value::Number(number) => number
            .as_i64()
            .or_else(|| number.as_f64().map(|f| f as i64)),
        Value::String(text) => text.trim().parse().ok(),
        _ => None,
    }
}

/// What iterating a value gives, as Python's `str` of each item.
fn items_of(value: &Value) -> Option<Vec<String>> {
    match value {
        Value::Array(items) => Some(items.iter().map(plain).collect()),
        Value::String(text) => Some(text.chars().map(String::from).collect()),
        Value::Object(map) => Some(map.keys().cloned().collect()),
        _ => None,
    }
}

fn adopted(item: &Value) -> Option<Forward> {
    let item = item.as_object()?;
    Some(Forward {
        number: 0,
        title: plain(item.get("title")?),
        kind: plain(item.get("kind")?),
        command: items_of(item.get("command")?)?,
        env: BTreeMap::new(),
        local: as_int(item.get("local")?)?,
        target: plain(item.get("target")?),
        status: RUNNING.into(),
        detail: String::new(),
        pid: as_int(item.get("pid")?)?,
        adopted: true,
    })
}

/// The forwards of an earlier run whose program is still running, from `path`.
pub fn load_from(path: &Path) -> Vec<Forward> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    let Ok(Value::Array(document)) = serde_json::from_str::<Value>(&text) else {
        return Vec::new();
    };
    document
        .iter()
        .filter_map(adopted)
        .filter(|forward| process_alive(forward.pid) && process_matches(forward))
        .collect()
}

pub fn load() -> Vec<Forward> {
    load_from(&state_path())
}

fn tasklist(pid: i64) -> String {
    Command::new("tasklist")
        .args(["/FI", &format!("PID eq {pid}"), "/FO", "CSV", "/NH"])
        .output()
        .map(|out| String::from_utf8_lossy(&out.stdout).into_owned())
        .unwrap_or_default()
}

pub fn process_alive(pid: i64) -> bool {
    if cfg!(windows) {
        return tasklist(pid).contains(&format!("\"{pid}\""));
    }
    alive_on_unix(pid)
}

#[cfg(unix)]
fn alive_on_unix(pid: i64) -> bool {
    let Ok(pid) = i32::try_from(pid) else {
        return false;
    };
    // SAFETY: signal 0 only asks whether the process exists.
    if unsafe { libc::kill(pid, 0) } == 0 {
        return true;
    }
    // It exists, and is not ours to signal.
    std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

#[cfg(not(unix))]
fn alive_on_unix(_pid: i64) -> bool {
    false
}

/// The name of a program without folder and extension.
fn program_name(command: &str) -> String {
    let name = if cfg!(windows) {
        command.rsplit(['\\', '/']).next().unwrap_or_default()
    } else {
        command
    };
    Path::new(name)
        .file_stem()
        .map_or_else(String::new, |s| s.to_string_lossy().into_owned())
}

/// Whether a process is still the program of this forward and not another one
/// that got the number later.
pub fn process_matches(forward: &Forward) -> bool {
    let program = forward
        .command
        .first()
        .map_or_else(String::new, |c| program_name(c));
    if cfg!(windows) {
        return !program.is_empty()
            && tasklist(forward.pid)
                .to_lowercase()
                .contains(&program.to_lowercase());
    }
    let line = Command::new("ps")
        .args(["-p", &forward.pid.to_string(), "-o", "args="])
        .output()
        .map(|out| String::from_utf8_lossy(&out.stdout).into_owned())
        .unwrap_or_default();
    !program.is_empty() && line.contains(&program) && line.contains(&forward.local.to_string())
}

/// Ask a process to end.
pub fn terminate(pid: i64) {
    if cfg!(windows) {
        let _ = Command::new("taskkill")
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .output();
        return;
    }
    #[cfg(unix)]
    if let Ok(pid) = i32::try_from(pid) {
        // SAFETY: SIGTERM asks the process to end; it may be gone already.
        unsafe { libc::kill(pid, libc::SIGTERM) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn running(pid: i64, local: i64, command: &[&str]) -> Forward {
        let mut forward = Forward::new(1, "Service api", "kubectl", command);
        forward.status = RUNNING.into();
        forward.local = local;
        forward.target = "api:80".into();
        forward.pid = pid;
        forward
    }

    #[test]
    fn a_port_that_something_listens_on_is_in_use() {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = server.local_addr().unwrap().port();
        assert!(port_in_use(port));
        drop(server);
        // a program that is being started in another test can hold the socket
        // for the moment between its fork and its exec
        let free = (0..100).any(|_| {
            let free = !port_in_use(port);
            if !free {
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            free
        });
        assert!(free);
    }

    #[test]
    fn the_line_that_says_the_port_is_open_is_told_for_each_program() {
        assert_eq!(
            status_of("kubectl", "Forwarding from 127.0.0.1:8080 -> 80"),
            Some(RUNNING)
        );
        assert_eq!(
            status_of("ssm", "Waiting for connections..."),
            Some(RUNNING)
        );
        assert_eq!(
            status_of("ssm", "Port 15432 opened for sessionId x."),
            Some(RUNNING)
        );
        assert_eq!(status_of("kubectl", "error: unable to listen"), None);
        assert_eq!(status_of("ssm", "Starting session with SessionId: x"), None);
        assert_eq!(status_of("other", "Forwarding from"), None);
    }

    #[test]
    fn a_forward_is_active_until_it_fails_or_stops() {
        let mut forward = Forward::new(1, "Service api", "kubectl", &["kubectl"]);
        assert!(forward.active() && forward.status == STARTING);
        forward.status = RUNNING.into();
        assert!(forward.active());
        for status in [FAILED, STOPPED] {
            forward.status = status.into();
            assert!(!forward.active());
        }
    }

    #[test]
    fn only_the_forwards_that_run_are_kept_and_never_their_environment() {
        let mut keeps = running(42, 8080, &["kubectl", "port-forward"]);
        keeps
            .env
            .insert("AWS_SECRET_ACCESS_KEY".into(), "secret".into());
        let mut stopped = running(43, 8081, &["kubectl"]);
        stopped.status = STOPPED.into();
        let no_process = running(0, 8082, &["kubectl"]);
        let text = saved_text(&[keeps, stopped, no_process]);
        assert!(text.contains("\"pid\": 42") && !text.contains("43") && !text.contains("secret"));
        assert_eq!(saved_text(&[]), "[]");
    }

    #[test]
    fn the_file_is_what_the_python_app_writes() {
        // made by json.dumps(..., indent=2) of the Python app
        let expected = "[\n  {\n    \"title\": \"S\\u00e9rvice \\u2713\",\n    \"kind\": \"kubectl\",\n    \"command\": [\n      \"kubectl\",\n      \"port-forward\"\n    ],\n    \"local\": 8080,\n    \"target\": \"api:80\",\n    \"pid\": 42\n  }\n]";
        let mut forward = running(42, 8080, &["kubectl", "port-forward"]);
        forward.title = "Sérvice ✓".into();
        assert_eq!(saved_text(&[forward]), expected);
    }

    #[cfg(unix)]
    #[test]
    fn a_forward_comes_back_while_its_program_runs_and_is_forgotten_after() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("sub").join("forwards.json");
        let mut child = Command::new("sleep").arg("60").spawn().unwrap();
        let pid = i64::from(child.id());
        let forward = running(pid, 60, &["/usr/bin/sleep", "60"]);
        save_to(&path, std::slice::from_ref(&forward)).unwrap();
        let found = load_from(&path);
        assert_eq!(found.len(), 1);
        assert!(found[0].adopted && found[0].status == RUNNING && found[0].number == 0);
        assert_eq!((found[0].pid, found[0].local), (pid, 60));
        // another program with the number of this one is not it
        let other = running(pid, 61, &["/usr/bin/sleep", "60"]);
        assert!(!process_matches(&other));
        terminate(pid);
        child.wait().unwrap();
        assert!(!process_alive(pid));
        assert!(load_from(&path).is_empty());
    }

    #[test]
    fn a_state_file_that_is_damaged_gives_nothing() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("forwards.json");
        assert!(load_from(&path).is_empty());
        for text in ["{not json", "{}", "[1, \"x\", {\"title\": 1}]"] {
            std::fs::write(&path, text).unwrap();
            assert!(load_from(&path).is_empty(), "{text}");
        }
    }

    #[test]
    fn saving_where_it_cannot_is_a_warning_not_a_crash() {
        let folder = tempfile::tempdir().unwrap();
        let blocker = folder.path().join("file");
        std::fs::write(&blocker, "").unwrap();
        let error = save_to(&blocker.join("forwards.json"), &[]).unwrap_err();
        assert!(error.starts_with("Could not keep the forwards: "));
    }
}
