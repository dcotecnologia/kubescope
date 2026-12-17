//! The actions that change a cluster, ported from `kubescope.writes`.
//!
//! Nothing here runs unless the person turned on the write mode in the
//! settings and confirmed the action. The write mode is enforced by the types:
//! the calls that change a cluster are methods of `Writes`, and the only way to
//! get one is `Clusters::writes(WriteMode::On)`. The confirmation is the job of
//! the window and of the command line, which ask before they call.
//!
//! Each call sends one request with the client and the credentials of the
//! chosen context.

use std::collections::BTreeSet;
use std::future::Future;

use chrono::Utc;
use http::Method;
use serde_json::{Value, json};

use crate::client::Clusters;
use crate::resources::{custom_resource_path, kind_path};
use crate::{ClusterError, resource_path};

/// The most a Deployment may be scaled to.
pub const MAX_REPLICAS: i64 = 10_000;
pub const RESTARTED_AT: &str = "kubectl.kubernetes.io/restartedAt";
const MERGE_PATCH: &str = "application/merge-patch+json";
const STRATEGIC_PATCH: &str = "application/strategic-merge-patch+json";
const JSON: &str = "application/json";

/// The setting that lets the app change a cluster; off by default.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WriteMode {
    #[default]
    Off,
    On,
}

/// What each button of the write mode needs the cluster to allow, as the
/// (verb, API group, resource, subresource) of an access review. Forwarding to a
/// Service, a Pod or a StatefulSet all end in a Pod's port-forward.
const PERMISSIONS: [(&str, [&str; 4]); 7] = [
    ("shell", ["create", "", "pods", "exec"]),
    ("evict", ["create", "", "pods", "eviction"]),
    ("delete", ["delete", "", "pods", ""]),
    ("scale", ["patch", "apps", "deployments", "scale"]),
    ("reload", ["patch", "apps", "deployments", ""]),
    ("forward", ["create", "", "pods", "portforward"]),
    ("edit", ["update", "", "events", ""]),
];

impl Clusters {
    /// The calls that change a cluster, with the write mode on; with it off
    /// nothing is sent and `WriteModeOff` comes back.
    pub fn writes(&self, mode: WriteMode) -> Result<Writes<'_>, ClusterError> {
        match mode {
            WriteMode::On => Ok(Writes { clusters: self }),
            WriteMode::Off => Err(ClusterError::WriteModeOff),
        }
    }
}

/// The path of an object of a kind the app may change: a listed kind, a
/// workload, a network or a config resource, or a Pod, but not a Node or a
/// Namespace.
fn writable_path(
    kind: &str,
    namespace: &str,
    name: &str,
    action: &str,
) -> Result<String, ClusterError> {
    if matches!(kind, "Node" | "Namespace") {
        return Err(ClusterError::Invalid(format!("Cannot {action} a {kind}")));
    }
    // the namespace is empty for a kind that belongs to the whole cluster
    kind_path(kind, Some(namespace), Some(name))
        .ok_or_else(|| ClusterError::Invalid(format!("Cannot {action} a {kind}")))
}

/// The type of a custom resource (a CRD): its API group and version, and the
/// plural name of its resource.
#[derive(Debug, Clone, Copy)]
pub struct CustomKind<'a> {
    pub group: &'a str,
    pub version: &'a str,
    pub plural: &'a str,
}

/// The change calls; see the module notes.
pub struct Writes<'a> {
    clusters: &'a Clusters,
}

impl Writes<'_> {
    async fn send(
        &self,
        context: &str,
        method: Method,
        path: &str,
        body: Option<&Value>,
        content_type: &str,
    ) -> Result<String, ClusterError> {
        self.clusters
            .write(context, method, path, body, content_type)
            .await
    }

    async fn may(
        &self,
        context: &str,
        namespace: &str,
        permission: &[&str; 4],
    ) -> Result<bool, ClusterError> {
        let [verb, group, resource, subresource] = *permission;
        let mut attributes =
            json!({"namespace": namespace, "verb": verb, "group": group, "resource": resource});
        if !subresource.is_empty() {
            attributes["subresource"] = json!(subresource);
        }
        let review = json!({
            "apiVersion": "authorization.k8s.io/v1",
            "kind": "SelfSubjectAccessReview",
            "spec": {"resourceAttributes": attributes},
        });
        let text = self
            .send(
                context,
                Method::POST,
                "/apis/authorization.k8s.io/v1/selfsubjectaccessreviews",
                Some(&review),
                JSON,
            )
            .await?;
        let document: Value = serde_json::from_str(&text).map_err(|_| {
            ClusterError::Request("The cluster returned an unexpected response".into())
        })?;
        let allowed = document.pointer("/status/allowed").ok_or_else(|| {
            ClusterError::Request("The cluster returned an unexpected response".into())
        })?;
        Ok(allowed != &Value::Bool(false))
    }

    /// The buttons of the write mode the cluster lets the person use in a
    /// namespace, from one access review for each (the same question as
    /// `kubectl auth can-i`). A review that fails or is not understood leaves
    /// its button in: the cluster decides when the action is tried.
    pub async fn allowed_actions(&self, context: &str, namespace: &str) -> BTreeSet<&'static str> {
        let mut allowed = BTreeSet::new();
        for (shape, permission) in &PERMISSIONS {
            if self
                .may(context, namespace, permission)
                .await
                .unwrap_or(true)
            {
                allowed.insert(*shape);
            }
        }
        allowed
    }

    /// Delete a Pod; a controller that owns it makes a new one.
    pub async fn delete_pod(
        &self,
        context: &str,
        namespace: &str,
        name: &str,
    ) -> Result<(), ClusterError> {
        let path = resource_path("/api/v1", "pods", Some(namespace), Some(name));
        self.send(context, Method::DELETE, &path, None, JSON)
            .await
            .map(drop)
    }

    /// Delete one object of a listed kind (a workload, a network or a config
    /// resource); the namespace is empty for a kind that belongs to the whole
    /// cluster.
    pub async fn delete_resource(
        &self,
        context: &str,
        kind: &str,
        namespace: &str,
        name: &str,
    ) -> Result<(), ClusterError> {
        let path = writable_path(kind, namespace, name, "delete")?;
        self.send(context, Method::DELETE, &path, None, JSON)
            .await
            .map(drop)
    }

    /// Replace one object of a listed kind with an edited document, the way
    /// `kubectl replace` does; the cluster refuses it when the object changed
    /// meanwhile.
    pub async fn replace_resource(
        &self,
        context: &str,
        kind: &str,
        namespace: &str,
        name: &str,
        document: &Value,
    ) -> Result<(), ClusterError> {
        let path = writable_path(kind, namespace, name, "edit")?;
        self.send(context, Method::PUT, &path, Some(document), JSON)
            .await
            .map(drop)
    }

    /// Merge a JSON merge patch into one custom resource (a CRD), the way
    /// `kubectl patch --type merge` does.
    pub async fn patch_custom_resource(
        &self,
        context: &str,
        kind: &CustomKind<'_>,
        namespace: &str,
        name: &str,
        patch: &Value,
    ) -> Result<(), ClusterError> {
        let path = custom_resource_path(
            kind.group,
            kind.version,
            kind.plural,
            Some(namespace),
            Some(name),
        )?;
        self.send(context, Method::PATCH, &path, Some(patch), MERGE_PATCH)
            .await
            .map(drop)
    }

    /// Ask the cluster to evict a Pod, which respects its disruption budget
    /// (and is refused when that budget would be broken).
    pub async fn evict_pod(
        &self,
        context: &str,
        namespace: &str,
        name: &str,
    ) -> Result<(), ClusterError> {
        let path = format!(
            "{}/eviction",
            resource_path("/api/v1", "pods", Some(namespace), Some(name))
        );
        let eviction = json!({
            "apiVersion": "policy/v1",
            "kind": "Eviction",
            "metadata": {"name": name, "namespace": namespace},
        });
        self.send(context, Method::POST, &path, Some(&eviction), JSON)
            .await
            .map(drop)
    }

    pub async fn scale_deployment(
        &self,
        context: &str,
        namespace: &str,
        name: &str,
        replicas: i64,
    ) -> Result<(), ClusterError> {
        if !(0..=MAX_REPLICAS).contains(&replicas) {
            return Err(ClusterError::Invalid(format!(
                "The replicas must be between 0 and {MAX_REPLICAS}"
            )));
        }
        let path = format!(
            "{}/scale",
            resource_path("/apis/apps/v1", "deployments", Some(namespace), Some(name))
        );
        let patch = json!({"spec": {"replicas": replicas}});
        self.send(context, Method::PATCH, &path, Some(&patch), MERGE_PATCH)
            .await
            .map(drop)
    }

    /// A rolling restart, the way `kubectl rollout restart` does it: stamp the
    /// Pod template so the Deployment rolls its Pods.
    pub async fn restart_deployment(
        &self,
        context: &str,
        namespace: &str,
        name: &str,
    ) -> Result<(), ClusterError> {
        let stamp = Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string();
        self.restart_deployment_at(context, namespace, name, &stamp)
            .await
    }

    pub(crate) async fn restart_deployment_at(
        &self,
        context: &str,
        namespace: &str,
        name: &str,
        stamp: &str,
    ) -> Result<(), ClusterError> {
        let path = resource_path("/apis/apps/v1", "deployments", Some(namespace), Some(name));
        let patch =
            json!({"spec": {"template": {"metadata": {"annotations": {RESTARTED_AT: stamp}}}}});
        self.send(context, Method::PATCH, &path, Some(&patch), STRATEGIC_PATCH)
            .await
            .map(drop)
    }
}

/// Do `action` (delete, evict or restart) to each item, one after the other,
/// and go on when one fails. The ones the cluster refused come back, with its
/// words; a call that is wrong in itself (`Invalid`) stops it all, as it does
/// not depend on the item.
pub async fn for_each<T, F, Fut>(
    items: &[T],
    mut action: F,
) -> Result<Vec<(T, String)>, ClusterError>
where
    T: Clone,
    F: FnMut(&T) -> Fut,
    Fut: Future<Output = Result<(), ClusterError>>,
{
    let mut failed = Vec::new();
    for item in items {
        match action(item).await {
            Ok(()) => {}
            Err(error @ ClusterError::Invalid(_)) => return Err(error),
            Err(error) => failed.push((item.clone(), error.to_string())),
        }
    }
    Ok(failed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::tests::clusters;
    use std::sync::atomic::AtomicUsize;
    use std::sync::{Arc, Mutex};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    /// What the fake cluster received: the request line, the headers that
    /// matter and the body.
    #[derive(Debug, Clone, Default)]
    struct Seen {
        line: String,
        content_type: String,
        body: String,
    }

    /// A cluster that answers `(code, body)` to every request and records them.
    async fn recording(code: u16, answer: &'static str) -> (String, Arc<Mutex<Vec<Seen>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = seen.clone();
        tokio::spawn(async move {
            loop {
                let (mut socket, _) = listener.accept().await.unwrap();
                let log = log.clone();
                tokio::spawn(async move {
                    let mut data = Vec::new();
                    let mut buffer = vec![0u8; 8192];
                    let (head, length) = loop {
                        let n = socket.read(&mut buffer).await.unwrap_or(0);
                        data.extend_from_slice(&buffer[..n]);
                        let text = String::from_utf8_lossy(&data).into_owned();
                        if let Some(end) = text.find("\r\n\r\n") {
                            let lower = text[..end].to_lowercase();
                            let length = lower
                                .lines()
                                .find_map(|l| {
                                    l.strip_prefix("content-length:")
                                        .map(|v| v.trim().parse::<usize>().unwrap_or(0))
                                })
                                .unwrap_or(0);
                            if data.len() >= end + 4 + length || n == 0 {
                                break (text[..end].to_string(), length);
                            }
                        } else if n == 0 {
                            break (text, 0);
                        }
                    };
                    let body_start = head.len() + 4;
                    let body = String::from_utf8_lossy(
                        &data[body_start.min(data.len())..(body_start + length).min(data.len())],
                    )
                    .into_owned();
                    let header = |name: &str| {
                        head.lines()
                            .find_map(|l| {
                                l.to_lowercase()
                                    .strip_prefix(&format!("{name}:"))
                                    .map(|v| v.trim().to_string())
                            })
                            .unwrap_or_default()
                    };
                    log.lock().unwrap().push(Seen {
                        line: head.lines().next().unwrap_or("").into(),
                        content_type: header("content-type"),
                        body,
                    });
                    let reply = format!(
                        "HTTP/1.1 {code} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{answer}",
                        answer.len()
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

    #[test]
    fn the_write_mode_is_off_by_default() {
        assert_eq!(WriteMode::default(), WriteMode::Off);
    }

    #[tokio::test]
    async fn with_the_write_mode_off_nothing_is_sent() {
        let (url, seen) = recording(200, "{}").await;
        let c = pool(url);
        assert!(matches!(
            c.writes(WriteMode::Off),
            Err(ClusterError::WriteModeOff)
        ));
        assert!(c.writes(WriteMode::On).is_ok());
        assert!(seen.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_pod_is_deleted_and_evicted() {
        let (url, seen) = recording(200, "{}").await;
        let c = pool(url);
        let w = c.writes(WriteMode::On).unwrap();
        w.delete_pod("c", "ns", "web/1").await.unwrap();
        w.evict_pod("c", "ns", "web").await.unwrap();
        let seen = seen.lock().unwrap().clone();
        assert_eq!(
            seen[0].line,
            "DELETE /api/v1/namespaces/ns/pods/web%2F1 HTTP/1.1"
        );
        assert_eq!(
            seen[1].line,
            "POST /api/v1/namespaces/ns/pods/web/eviction HTTP/1.1"
        );
        let eviction: Value = serde_json::from_str(&seen[1].body).unwrap();
        assert_eq!(
            eviction,
            json!({"apiVersion": "policy/v1", "kind": "Eviction", "metadata": {"name": "web", "namespace": "ns"}})
        );
    }

    #[tokio::test]
    async fn a_listed_kind_is_deleted_and_replaced_but_never_a_node_or_a_namespace() {
        let (url, seen) = recording(200, "{}").await;
        let c = pool(url);
        let w = c.writes(WriteMode::On).unwrap();
        w.delete_resource("c", "Deployment", "ns", "web")
            .await
            .unwrap();
        w.delete_resource("c", "PriorityClass", "", "high")
            .await
            .unwrap();
        w.replace_resource("c", "ConfigMap", "ns", "cfg", &json!({"data": {"a": "1"}}))
            .await
            .unwrap();
        for kind in ["Node", "Namespace", "Nope"] {
            assert!(
                matches!(
                    w.delete_resource("c", kind, "", "x").await,
                    Err(ClusterError::Invalid(_))
                ),
                "{kind}"
            );
            assert!(
                matches!(
                    w.replace_resource("c", kind, "", "x", &json!({})).await,
                    Err(ClusterError::Invalid(_))
                ),
                "{kind}"
            );
        }
        let seen = seen.lock().unwrap().clone();
        assert_eq!(seen.len(), 3, "the refused ones were not sent");
        assert_eq!(
            seen[0].line,
            "DELETE /apis/apps/v1/namespaces/ns/deployments/web HTTP/1.1"
        );
        assert_eq!(
            seen[1].line,
            "DELETE /apis/scheduling.k8s.io/v1/priorityclasses/high HTTP/1.1"
        );
        assert_eq!(
            seen[2].line,
            "PUT /api/v1/namespaces/ns/configmaps/cfg HTTP/1.1"
        );
        assert_eq!(seen[2].content_type, "application/json");
        assert_eq!(seen[2].body, r#"{"data":{"a":"1"}}"#);
    }

    #[tokio::test]
    async fn scaling_is_limited_and_sends_a_merge_patch() {
        let (url, seen) = recording(200, "{}").await;
        let c = pool(url);
        let w = c.writes(WriteMode::On).unwrap();
        for replicas in [-1, MAX_REPLICAS + 1] {
            assert_eq!(
                w.scale_deployment("c", "ns", "web", replicas).await,
                Err(ClusterError::Invalid(
                    "The replicas must be between 0 and 10000".into()
                ))
            );
        }
        w.scale_deployment("c", "ns", "web", 0).await.unwrap();
        w.scale_deployment("c", "ns", "web", MAX_REPLICAS)
            .await
            .unwrap();
        let seen = seen.lock().unwrap().clone();
        assert_eq!(seen.len(), 2);
        assert_eq!(
            seen[0].line,
            "PATCH /apis/apps/v1/namespaces/ns/deployments/web/scale HTTP/1.1"
        );
        assert_eq!(seen[0].content_type, "application/merge-patch+json");
        assert_eq!(seen[0].body, r#"{"spec":{"replicas":0}}"#);
    }

    #[tokio::test]
    async fn a_restart_stamps_the_pod_template_with_a_strategic_patch() {
        let (url, seen) = recording(200, "{}").await;
        let c = pool(url);
        c.writes(WriteMode::On)
            .unwrap()
            .restart_deployment_at("c", "ns", "web", "2026-12-17T12:00:00Z")
            .await
            .unwrap();
        let first = seen.lock().unwrap().clone();
        assert_eq!(
            first[0].content_type,
            "application/strategic-merge-patch+json"
        );
        let patch: Value = serde_json::from_str(&first[0].body).unwrap();
        assert_eq!(
            patch["spec"]["template"]["metadata"]["annotations"][RESTARTED_AT],
            "2026-12-17T12:00:00Z"
        );
        c.writes(WriteMode::On)
            .unwrap()
            .restart_deployment("c", "ns", "web")
            .await
            .unwrap();
        let second = seen.lock().unwrap()[1].body.clone();
        let patch: Value = serde_json::from_str(&second).unwrap();
        let stamp = patch["spec"]["template"]["metadata"]["annotations"][RESTARTED_AT]
            .as_str()
            .unwrap();
        assert!(
            chrono::DateTime::parse_from_rfc3339(stamp).is_ok(),
            "{stamp}"
        );
        assert!(stamp.ends_with('Z') && !stamp.contains('.'), "{stamp}");
    }

    #[tokio::test]
    async fn a_custom_resource_is_patched_with_a_merge_patch_and_a_builtin_group_is_refused() {
        let (url, seen) = recording(200, "{}").await;
        let c = pool(url);
        let w = c.writes(WriteMode::On).unwrap();
        w.patch_custom_resource(
            "c",
            &CustomKind {
                group: "cert-manager.io",
                version: "v1",
                plural: "certificates",
            },
            "ns",
            "web",
            &json!({"spec": {"x": 1}}),
        )
        .await
        .unwrap();
        assert!(matches!(
            w.patch_custom_resource(
                "c",
                &CustomKind {
                    group: "apps",
                    version: "v1",
                    plural: "deployments"
                },
                "ns",
                "web",
                &json!({})
            )
            .await,
            Err(ClusterError::Request(_))
        ));
        let seen = seen.lock().unwrap().clone();
        assert_eq!(seen.len(), 1);
        assert_eq!(
            seen[0].line,
            "PATCH /apis/cert-manager.io/v1/namespaces/ns/certificates/web HTTP/1.1"
        );
        assert_eq!(seen[0].content_type, "application/merge-patch+json");
    }

    #[tokio::test]
    async fn the_cluster_refusing_a_change_is_reported_in_its_words() {
        let forbidden = r#"{"kind":"Status","status":"Failure","code":403,"reason":"Forbidden","message":"pods \"web\" is forbidden"}"#;
        let (url, _) = recording(403, forbidden).await;
        let c = pool(url);
        let error = c
            .writes(WriteMode::On)
            .unwrap()
            .delete_pod("c", "ns", "web")
            .await
            .unwrap_err();
        assert_eq!(
            error,
            ClusterError::Request("pods \"web\" is forbidden".into())
        );
    }

    #[tokio::test]
    async fn the_access_reviews_decide_the_buttons_and_a_failed_review_leaves_its_button_in() {
        let (url, seen) = recording(200, r#"{"status":{"allowed":false}}"#).await;
        let c = pool(url);
        let none = c
            .writes(WriteMode::On)
            .unwrap()
            .allowed_actions("c", "ns")
            .await;
        assert!(none.is_empty());
        let reviews = seen.lock().unwrap().clone();
        assert_eq!(reviews.len(), 7);
        let first: Value = serde_json::from_str(&reviews[0].body).unwrap();
        assert_eq!(
            first["spec"]["resourceAttributes"],
            json!({"namespace": "ns", "verb": "create", "group": "", "resource": "pods", "subresource": "exec"})
        );
        let second: Value = serde_json::from_str(&reviews[2].body).unwrap();
        assert!(
            second["spec"]["resourceAttributes"]
                .get("subresource")
                .is_none()
        );

        let (url, _) = recording(200, r#"{"status":{"allowed":true}}"#).await;
        assert_eq!(c_all(url).await.len(), 7);
        let (url, _) = recording(500, "{}").await;
        assert_eq!(
            c_all(url).await.len(),
            7,
            "a review that fails offers the button"
        );
        let (url, _) = recording(200, r#"{"unexpected":1}"#).await;
        assert_eq!(
            c_all(url).await.len(),
            7,
            "a review that is not understood offers the button"
        );
    }

    async fn c_all(url: String) -> BTreeSet<&'static str> {
        let c = pool(url);
        let w = c.writes(WriteMode::On).unwrap();
        w.allowed_actions("c", "ns").await
    }

    #[tokio::test]
    async fn for_each_goes_on_after_a_failure_and_returns_the_ones_that_failed() {
        let items = vec![
            ("ns".to_string(), "a".to_string()),
            ("ns".to_string(), "b".to_string()),
            ("ns".to_string(), "c".to_string()),
        ];
        let tried = Arc::new(Mutex::new(Vec::new()));
        let seen = tried.clone();
        let failed = for_each(&items, |item| {
            seen.lock().unwrap().push(item.1.clone());
            let refuse = item.1 == "b";
            async move {
                if refuse {
                    Err(ClusterError::Request("refused".into()))
                } else {
                    Ok(())
                }
            }
        })
        .await
        .unwrap();
        assert_eq!(*tried.lock().unwrap(), ["a", "b", "c"]);
        assert_eq!(
            failed,
            [(("ns".to_string(), "b".to_string()), "refused".to_string())]
        );
        let stopped = for_each(&items, |_| async {
            Err(ClusterError::Invalid("wrong".into()))
        })
        .await;
        assert_eq!(stopped, Err(ClusterError::Invalid("wrong".into())));
    }
}
