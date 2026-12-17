//! Cached clients per context and GET requests, ported from
//! `kubescope.cluster._cached_client`, `_fetch` and `_list`.

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::{Duration, Instant};

use kube::Client;
use kube::config::{Config, KubeConfigOptions};
use serde_json::Value;
use tokio::sync::Mutex;

use crate::ClusterError;

/// A sign-in that failed is not tried again for this long.
pub const SIGN_IN_RETRY: Duration = Duration::from_secs(30);

pub(crate) type Built = Pin<Box<dyn Future<Output = Result<Client, ClusterError>> + Send>>;
type Factory = dyn Fn(String) -> Built + Send + Sync;

/// Builds the real client of a context; the kubeconfig is only read.
pub fn kubeconfig_factory(context: String) -> Built {
    Box::pin(async move {
        let options = KubeConfigOptions {
            context: Some(context.clone()),
            ..Default::default()
        };
        let config = Config::from_kubeconfig(&options)
            .await
            .map_err(|e| ClusterError::SignInFailed(e.to_string()))?;
        Client::try_from(config).map_err(|e| ClusterError::Request(e.to_string()))
    })
}

/// rustls needs one crypto provider chosen for the whole process.
fn install_crypto() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    // the ring provider is the one this app ships; the post-quantum one is not needed
    #[allow(deprecated)]
    ONCE.call_once(|| {
        let _ = rustls::crypto::ring::default_provider().install_default();
    });
}

#[derive(Default)]
struct State {
    clients: HashMap<String, Client>,
    failures: HashMap<String, (Instant, ClusterError)>,
}

/// What is read often and changes rarely, kept for a while.
#[derive(Default)]
pub(crate) struct Caches {
    /// Namespaces come and go rarely: a list is not read every tick.
    pub namespaces: HashMap<String, (Instant, Vec<String>)>,
    /// metrics-server samples every 15 to 60 seconds, so asking more often only
    /// repeats the same numbers. `None` when it is unavailable.
    pub metrics: HashMap<(String, Option<String>), (Instant, Option<crate::pods::PodUsage>)>,
}

/// One client per context, made once and reused.
pub struct Clusters {
    factory: Arc<Factory>,
    state: Mutex<State>,
    pub(crate) caches: Mutex<Caches>,
}

impl Clusters {
    pub fn new() -> Self {
        Self::with_factory(kubeconfig_factory)
    }

    pub fn with_factory<F>(factory: F) -> Self
    where
        F: Fn(String) -> Built + Send + Sync + 'static,
    {
        install_crypto();
        Self {
            factory: Arc::new(factory),
            state: Mutex::new(State::default()),
            caches: Mutex::new(Caches::default()),
        }
    }

    /// The client of a context. `fresh` drops the cached one because the
    /// cluster refused its token. Calls for one context wait for the first.
    pub async fn client(&self, context: &str, fresh: bool) -> Result<Client, ClusterError> {
        let mut state = self.state.lock().await;
        if fresh {
            state.clients.remove(context);
        }
        if let Some(client) = state.clients.get(context) {
            return Ok(client.clone());
        }
        if let Some((at, error)) = state.failures.get(context)
            && at.elapsed() < SIGN_IN_RETRY
        {
            return Err(error.clone());
        }
        match (self.factory)(context.to_string()).await {
            Ok(client) => {
                state.failures.remove(context);
                state.clients.insert(context.to_string(), client.clone());
                Ok(client)
            }
            Err(error) => {
                if matches!(error, ClusterError::SignInFailed(_)) {
                    state
                        .failures
                        .insert(context.to_string(), (Instant::now(), error.clone()));
                }
                Err(error)
            }
        }
    }

    /// Let the next request sign in again.
    pub async fn retry_sign_in(&self) {
        self.state.lock().await.failures.clear();
    }

    /// Drop every client, so the next request signs in again.
    pub async fn forget_clients(&self) {
        let mut state = self.state.lock().await;
        state.clients.clear();
        state.failures.clear();
        drop(state);
        *self.caches.lock().await = Caches::default();
    }

    /// GET a path as JSON; a 401 is retried once with a new client.
    pub async fn fetch(
        &self,
        context: &str,
        path: &str,
        query: &[(&str, &str)],
    ) -> Result<String, ClusterError> {
        self.fetch_accepting(context, path, query, "application/json")
            .await
    }

    /// GET a path and return the body as text, any bytes that are not UTF-8
    /// replaced; a 401 is retried once with a new client.
    pub async fn fetch_accepting(
        &self,
        context: &str,
        path: &str,
        query: &[(&str, &str)],
        accept: &str,
    ) -> Result<String, ClusterError> {
        let call = Call {
            method: http::Method::GET,
            accept,
            content_type: None,
            body: None,
        };
        self.send(context, path, query, call).await
    }

    /// Send a request that is not a GET. Only `crate::writes` calls it, behind
    /// the write mode.
    pub(crate) async fn write(
        &self,
        context: &str,
        method: http::Method,
        path: &str,
        body: Option<&Value>,
        content_type: &str,
    ) -> Result<String, ClusterError> {
        let call = Call {
            method,
            accept: "application/json",
            content_type: Some(content_type),
            body,
        };
        self.send(context, path, &[], call).await
    }

    async fn send(
        &self,
        context: &str,
        path: &str,
        query: &[(&str, &str)],
        call: Call<'_>,
    ) -> Result<String, ClusterError> {
        let url = if query.is_empty() {
            path.to_string()
        } else {
            let pairs: Vec<String> = query
                .iter()
                .map(|(k, v)| format!("{}={}", crate::encode(k), crate::encode(v)))
                .collect();
            format!("{path}?{}", pairs.join("&"))
        };
        let payload = match call.body {
            Some(document) => {
                serde_json::to_vec(document).map_err(|e| ClusterError::Request(e.to_string()))?
            }
            None => Vec::new(),
        };
        for attempt in 1..=2 {
            let client = self.client(context, attempt == 2).await?;
            let mut builder = http::Request::builder()
                .method(call.method.clone())
                .uri(&url)
                .header("Accept", call.accept);
            if let Some(content_type) = call.content_type {
                builder = builder.header("Content-Type", content_type);
            }
            let request = builder
                .body(kube::client::Body::from(payload.clone()))
                .map_err(|e| ClusterError::Request(e.to_string()))?;
            let response = match client.send(request).await {
                Ok(response) => response,
                Err(kube::Error::Auth(error)) => {
                    // the sign-in program ran (or did not start) and failed
                    let failure = ClusterError::SignInFailed(crate::login::sign_in_failure(
                        &error.to_string(),
                        "",
                    ));
                    self.state
                        .lock()
                        .await
                        .failures
                        .insert(context.to_string(), (Instant::now(), failure.clone()));
                    return Err(failure);
                }
                Err(error) => return Err(ClusterError::Request(error.to_string())),
            };
            let status = response.status();
            let bytes = http_body_util::BodyExt::collect(response.into_body())
                .await
                .map_err(|e| ClusterError::Request(e.to_string()))?
                .to_bytes();
            // a 401 means the request was not run, so it is safe to send again
            if status.as_u16() == 401 && attempt == 1 {
                continue;
            }
            let text = String::from_utf8_lossy(&bytes).into_owned();
            if !status.is_success() {
                return Err(ClusterError::Request(status_message(status, &text)));
            }
            return Ok(text);
        }
        unreachable!("the second attempt always returns")
    }

    /// Every object of a type; a list does not name the kind of its items, so
    /// each gets it. `resourceVersion=0` lets the server answer from its cache.
    pub async fn list(
        &self,
        context: &str,
        path: &str,
        kind: &str,
        selector: Option<&str>,
    ) -> Result<Value, ClusterError> {
        let mut query = vec![("resourceVersion", "0")];
        if let Some(selector) = selector.filter(|s| !s.is_empty()) {
            query.push(("labelSelector", selector));
        }
        let text = self.fetch(context, path, &query).await?;
        let mut document: Value = serde_json::from_str(&text).map_err(|_| {
            ClusterError::Request("The cluster returned an unexpected response".into())
        })?;
        let Some(object) = document.as_object_mut() else {
            return Err(ClusterError::Request(
                "The cluster returned an unexpected JSON document".into(),
            ));
        };
        if let Some(Value::Array(items)) = object.get_mut("items") {
            for item in items {
                if let Some(item) = item.as_object_mut() {
                    item.entry("kind")
                        .or_insert_with(|| Value::String(kind.into()));
                }
            }
        }
        Ok(document)
    }
}

/// What a request is, apart from where it goes.
struct Call<'a> {
    method: http::Method,
    accept: &'a str,
    content_type: Option<&'a str>,
    body: Option<&'a Value>,
}

/// The cluster's own explanation of a refused request, as kubectl shows it.
fn status_message(status: http::StatusCode, body: &str) -> String {
    serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|v| v.get("message").and_then(Value::as_str).map(str::to_string))
        .filter(|m| !m.is_empty())
        .unwrap_or_else(|| {
            format!(
                "{} {}",
                status.as_u16(),
                status.canonical_reason().unwrap_or("Error")
            )
        })
}

impl Default for Clusters {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    /// Serves each connection one canned response, in order; the last repeats.
    pub(crate) async fn server(responses: Vec<(u16, &'static str)>) -> (String, Arc<AtomicUsize>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let hits = Arc::new(AtomicUsize::new(0));
        let counter = hits.clone();
        tokio::spawn(async move {
            loop {
                let (mut socket, _) = listener.accept().await.unwrap();
                let n = counter.fetch_add(1, Ordering::SeqCst);
                let (code, body) = responses[n.min(responses.len() - 1)];
                tokio::spawn(async move {
                    let mut buffer = vec![0u8; 4096];
                    let _ = socket.read(&mut buffer).await;
                    let reply = format!(
                        "HTTP/1.1 {code} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = socket.write_all(reply.as_bytes()).await;
                });
            }
        });
        (url, hits)
    }

    pub(crate) fn clusters(url: String, built: Arc<AtomicUsize>) -> Clusters {
        Clusters::with_factory(move |_| {
            let url = url.clone();
            let built = built.clone();
            Box::pin(async move {
                built.fetch_add(1, Ordering::SeqCst);
                let config = Config::new(url.parse().unwrap());
                Client::try_from(config).map_err(|e| ClusterError::Request(e.to_string()))
            })
        })
    }

    #[tokio::test]
    async fn list_gives_each_item_its_kind() {
        let (url, _) = server(vec![(200, r#"{"items":[{"metadata":{"name":"a"}}]}"#)]).await;
        let c = clusters(url, Arc::new(AtomicUsize::new(0)));
        let doc = c.list("ctx", "/api/v1/pods", "Pod", None).await.unwrap();
        assert_eq!(doc["items"][0]["kind"], "Pod");
    }

    #[tokio::test]
    async fn client_is_built_once_per_context() {
        let (url, _) = server(vec![(200, "{}")]).await;
        let built = Arc::new(AtomicUsize::new(0));
        let c = clusters(url, built.clone());
        c.fetch("ctx", "/api", &[]).await.unwrap();
        c.fetch("ctx", "/api", &[]).await.unwrap();
        assert_eq!(built.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn a_401_is_retried_once_with_a_new_client() {
        let status = r#"{"kind":"Status","status":"Failure","code":401,"reason":"Unauthorized","message":"expired"}"#;
        let (url, hits) = server(vec![(401, status), (200, "{}")]).await;
        let built = Arc::new(AtomicUsize::new(0));
        let c = clusters(url, built.clone());
        assert!(c.fetch("ctx", "/api", &[]).await.is_ok());
        assert_eq!(built.load(Ordering::SeqCst), 2);
        assert_eq!(hits.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn error_shows_the_cluster_message() {
        let status = r#"{"kind":"Status","status":"Failure","code":403,"reason":"Forbidden","message":"pods is forbidden"}"#;
        let (url, _) = server(vec![(403, status)]).await;
        let c = clusters(url, Arc::new(AtomicUsize::new(0)));
        let error = c.fetch("ctx", "/api", &[]).await.unwrap_err();
        assert_eq!(error, ClusterError::Request("pods is forbidden".into()));
    }

    #[tokio::test]
    async fn failed_sign_in_is_not_tried_again_at_once() {
        let calls = Arc::new(AtomicUsize::new(0));
        let seen = calls.clone();
        let c = Clusters::with_factory(move |_| {
            seen.fetch_add(1, Ordering::SeqCst);
            Box::pin(async { Err(ClusterError::SignInFailed("token expired".into())) })
        });
        assert!(c.client("ctx", false).await.is_err());
        assert!(c.client("ctx", false).await.is_err());
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        c.retry_sign_in().await;
        assert!(c.client("ctx", false).await.is_err());
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }
}
