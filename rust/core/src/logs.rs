//! Pod logs, ported from `kubescope.cluster.get_pod_logs`, `get_pod_logs_of`
//! and `get_pod_logs_to_open`.

use crate::client::Clusters;
use crate::{ClusterError, resource_path};

/// The most that is read of the window of a log.
pub const LOG_WINDOW_BYTES: u64 = 50_000_000;
/// The most lines the tail asks for.
pub const MAX_TAIL_LINES: u32 = 500;

pub const RESTART_MARK: &str = "──────── the container was restarted here ────────";

/// What part of the log of a container to read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Current,
    Previous,
    Both,
}

/// How much of a log to ask for.
#[derive(Debug, Clone, Default)]
pub struct LogQuery {
    pub tail_lines: Option<u32>,
    /// The timestamp of a line already seen: only the lines from then on.
    pub since_time: Option<String>,
    /// The whole log from that many seconds ago on; 0 for no limit.
    pub since_seconds: u64,
    /// Caps what is read; with no time, the log is read from its start.
    pub limit_bytes: u64,
    /// The container that ran before the last restart, where a crash is told.
    pub previous: bool,
}

impl Clusters {
    /// The last lines of a container's log, or the window `query` names.
    pub async fn pod_logs(
        &self,
        context: &str,
        namespace: &str,
        pod: &str,
        container: &str,
        query: &LogQuery,
    ) -> Result<String, ClusterError> {
        let path = format!(
            "{}/log",
            resource_path("/api/v1", "pods", Some(namespace), Some(pod))
        );
        let tail = query
            .tail_lines
            .unwrap_or(MAX_TAIL_LINES)
            .clamp(1, MAX_TAIL_LINES)
            .to_string();
        let since_seconds = query.since_seconds.to_string();
        let limit = query.limit_bytes.to_string();
        let mut pairs = vec![("container", container)];
        if let Some(time) = query.since_time.as_deref().filter(|t| !t.is_empty()) {
            pairs.push(("sinceTime", time));
        } else if query.since_seconds > 0 {
            pairs.push(("sinceSeconds", &since_seconds));
        } else if query.limit_bytes == 0 {
            pairs.push(("tailLines", &tail));
        }
        if query.limit_bytes > 0 {
            pairs.push(("limitBytes", &limit));
        }
        if query.previous {
            pairs.push(("previous", "true"));
        }
        pairs.push(("timestamps", "true"));
        self.fetch_accepting(context, &path, &pairs, "application/json, */*")
            .await
    }

    /// The log of a container from `source`. The cluster keeps only the
    /// current run and the previous one; `Both` gives the previous and then the
    /// current, with a line between them. `current` says how much of the current
    /// run to read; the other runs are read whole.
    pub async fn pod_logs_of(
        &self,
        context: &str,
        namespace: &str,
        pod: &str,
        container: &str,
        source: Source,
        current: &LogQuery,
    ) -> Result<String, ClusterError> {
        let window = |previous| LogQuery {
            limit_bytes: LOG_WINDOW_BYTES,
            previous,
            ..Default::default()
        };
        match source {
            // a run that ended: all of its log, not the tail
            Source::Previous => {
                self.pod_logs(context, namespace, pod, container, &window(true))
                    .await
            }
            Source::Current => {
                self.pod_logs(context, namespace, pod, container, current)
                    .await
            }
            Source::Both => {
                let before = log_or_nothing(
                    self.pod_logs(context, namespace, pod, container, &window(true))
                        .await,
                )?;
                let now = log_or_nothing(
                    self.pod_logs(context, namespace, pod, container, &window(false))
                        .await,
                )?;
                let parts: Vec<&str> = [before.as_str(), now.as_str()]
                    .into_iter()
                    .filter(|p| !p.trim().is_empty())
                    .map(|p| p.trim_end_matches('\n'))
                    .collect();
                let separator = format!("\n{RESTART_MARK}\n");
                let mut text = parts.join(&separator);
                if !parts.is_empty() {
                    text.push('\n');
                }
                Ok(text)
            }
        }
    }

    /// The log to open, and from which source: the current one, or the previous
    /// when the container is waiting to start again (CrashLoopBackOff) and has
    /// no log of its own yet, the one of the run that crashed being what says
    /// why.
    pub async fn pod_logs_to_open(
        &self,
        context: &str,
        namespace: &str,
        pod: &str,
        container: &str,
    ) -> Result<(String, Source), ClusterError> {
        match self
            .pod_logs(context, namespace, pod, container, &LogQuery::default())
            .await
        {
            Ok(text) => Ok((text, Source::Current)),
            Err(error)
                if error
                    .to_string()
                    .to_lowercase()
                    .contains("waiting to start") =>
            {
                let text = self
                    .pod_logs_of(
                        context,
                        namespace,
                        pod,
                        container,
                        Source::Previous,
                        &LogQuery::default(),
                    )
                    .await?;
                Ok((text, Source::Previous))
            }
            Err(error) => Err(error),
        }
    }
}

/// A log that may not exist: the container has not run yet (it is waiting to
/// start again) or it never restarted, so there is no log before it.
fn log_or_nothing(read: Result<String, ClusterError>) -> Result<String, ClusterError> {
    match read {
        Err(error) => {
            let text = error.to_string().to_lowercase();
            if text.contains("waiting to start") || text.contains("previous terminated container") {
                Ok(String::new())
            } else {
                Err(error)
            }
        }
        ok => ok,
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::client::tests::clusters;
    use std::sync::atomic::AtomicUsize;
    use std::sync::{Arc, Mutex};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    const WAITING: &str = r#"{"kind":"Status","status":"Failure","code":400,"reason":"BadRequest","message":"container \"app\" in pod \"p\" is waiting to start: CrashLoopBackOff"}"#;
    const NO_PREVIOUS: &str = r#"{"kind":"Status","status":"Failure","code":400,"reason":"BadRequest","message":"previous terminated container \"app\" in pod \"p\" not found"}"#;

    /// Answers by what was asked: `(substring of the request line, code, body)`,
    /// first match wins. Records every request line.
    pub(crate) async fn server(
        rules: Vec<(&'static str, u16, &'static str)>,
    ) -> (String, Arc<Mutex<Vec<String>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = seen.clone();
        tokio::spawn(async move {
            loop {
                let (mut socket, _) = listener.accept().await.unwrap();
                let rules = rules.clone();
                let log = log.clone();
                tokio::spawn(async move {
                    let mut buffer = vec![0u8; 8192];
                    let n = socket.read(&mut buffer).await.unwrap_or(0);
                    let line = String::from_utf8_lossy(&buffer[..n])
                        .lines()
                        .next()
                        .unwrap_or("")
                        .to_string();
                    log.lock().unwrap().push(line.clone());
                    let (code, body) = rules
                        .iter()
                        .find(|(needle, _, _)| line.contains(needle))
                        .map(|(_, c, b)| (*c, *b))
                        .unwrap_or((404, "{}"));
                    let reply = format!(
                        "HTTP/1.1 {code} X\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = socket.write_all(reply.as_bytes()).await;
                });
            }
        });
        (url, seen)
    }

    fn pool(url: String) -> Clusters {
        clusters(url, Arc::new(AtomicUsize::new(0)))
    }

    #[tokio::test]
    async fn the_default_asks_for_the_tail_with_timestamps() {
        let (url, seen) = server(vec![("/log", 200, "line\n")]).await;
        let text = pool(url)
            .pod_logs("c", "ns", "p", "app", &LogQuery::default())
            .await
            .unwrap();
        assert_eq!(text, "line\n");
        let line = seen.lock().unwrap()[0].clone();
        assert!(line.contains("/api/v1/namespaces/ns/pods/p/log?"), "{line}");
        assert!(
            line.contains("container=app") && line.contains("tailLines=500"),
            "{line}"
        );
        assert!(
            line.contains("timestamps=true") && !line.contains("previous"),
            "{line}"
        );
    }

    #[tokio::test]
    async fn since_time_replaces_the_tail_and_the_tail_is_clamped() {
        let (url, seen) = server(vec![("/log", 200, "")]).await;
        let c = pool(url);
        let query = LogQuery {
            since_time: Some("2026-01-01T00:00:00Z".into()),
            ..Default::default()
        };
        c.pod_logs("c", "ns", "p", "app", &query).await.unwrap();
        c.pod_logs(
            "c",
            "ns",
            "p",
            "app",
            &LogQuery {
                tail_lines: Some(9000),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        let lines = seen.lock().unwrap().clone();
        assert!(
            lines
                .iter()
                .any(|l| l.contains("sinceTime=2026-01-01T00%3A00%3A00Z")
                    && !l.contains("tailLines"))
        );
        assert!(lines.iter().any(|l| l.contains("tailLines=500")));
    }

    #[tokio::test]
    async fn a_byte_limit_reads_from_the_start() {
        let (url, seen) = server(vec![("/log", 200, "")]).await;
        let query = LogQuery {
            limit_bytes: 10,
            previous: true,
            ..Default::default()
        };
        pool(url)
            .pod_logs("c", "ns", "p", "app", &query)
            .await
            .unwrap();
        let line = seen.lock().unwrap()[0].clone();
        assert!(
            line.contains("limitBytes=10")
                && line.contains("previous=true")
                && !line.contains("tailLines"),
            "{line}"
        );
    }

    #[tokio::test]
    async fn both_joins_the_runs_with_the_restart_mark() {
        let (url, _) = server(vec![
            ("previous=true", 200, "old\n"),
            ("/log", 200, "new\n"),
        ])
        .await;
        let text = pool(url)
            .pod_logs_of("c", "ns", "p", "app", Source::Both, &LogQuery::default())
            .await
            .unwrap();
        assert_eq!(text, format!("old\n{RESTART_MARK}\nnew\n"));
    }

    #[tokio::test]
    async fn both_skips_a_run_that_does_not_exist() {
        let (url, _) = server(vec![
            ("previous=true", 400, NO_PREVIOUS),
            ("/log", 200, "new\n"),
        ])
        .await;
        let text = pool(url)
            .pod_logs_of("c", "ns", "p", "app", Source::Both, &LogQuery::default())
            .await
            .unwrap();
        assert_eq!(text, "new\n");
    }

    #[tokio::test]
    async fn a_container_waiting_to_start_opens_on_the_previous_log() {
        let (url, _) = server(vec![
            ("previous=true", 200, "crash\n"),
            ("/log", 400, WAITING),
        ])
        .await;
        let (text, source) = pool(url)
            .pod_logs_to_open("c", "ns", "p", "app")
            .await
            .unwrap();
        assert_eq!((text.as_str(), source), ("crash\n", Source::Previous));
    }

    #[tokio::test]
    async fn other_errors_are_not_hidden() {
        let (url, _) = server(vec![("/log", 404, "{}")]).await;
        let error = pool(url)
            .pod_logs_to_open("c", "ns", "p", "app")
            .await
            .unwrap_err();
        assert_eq!(error, ClusterError::Request("404 Not Found".into()));
    }
}
