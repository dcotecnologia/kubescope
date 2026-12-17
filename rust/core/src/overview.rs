//! The cluster overview and the events, ported from `kubescope.cluster`
//! (`get_cluster_overview`, `_build_overview`, `get_events`).

use std::collections::HashMap;

use chrono::{DateTime, Utc};
use serde_json::Value;

use crate::ClusterError;
use crate::client::Clusters;
use crate::quantity::{format_age, parse_cpu, parse_memory};
use crate::resources::REPLICATED_KINDS;

pub(crate) const METRICS_PATH: &str = "/apis/metrics.k8s.io/v1beta1";
/// The most recent events are the useful ones.
pub const EVENT_LIMIT: usize = 200;

#[derive(Debug, Clone, PartialEq)]
pub struct NodeInfo {
    pub name: String,
    pub ready: bool,
    pub roles: String,
    pub version: String,
    pub age: String,
    pub cpu_allocatable: f64,
    pub memory_allocatable: f64,
    pub pods_allocatable: u64,
    pub pods_running: u64,
    pub cpu_requests: f64,
    pub memory_requests: f64,
    /// `None` when the cluster has no metrics for the node.
    pub cpu_usage: Option<f64>,
    pub memory_usage: Option<f64>,
}

/// Cluster-wide totals. A section the person cannot read is `None` and shows
/// as a warning.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ClusterOverview {
    pub nodes: Vec<NodeInfo>,
    pub namespaces: Option<usize>,
    pub deployments: Option<usize>,
    pub statefulsets: Option<usize>,
    pub daemonsets: Option<usize>,
    pub pods_total: Option<usize>,
    pub pods_running: Option<usize>,
    pub pods_pending: Option<usize>,
    pub pods_failed: Option<usize>,
    pub metrics_available: bool,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ClusterEvent {
    pub uid: String,
    pub kind_of_event: String,
    pub reason: String,
    pub namespace: String,
    pub kind: String,
    pub name: String,
    pub message: String,
    pub count: u64,
    /// Seconds since the epoch.
    pub first_seen: f64,
    pub last_seen: f64,
}

const SECTIONS: [(&str, &str); 4] = [
    ("nodes", "Nodes"),
    ("pods", "Pods"),
    ("namespaces", "Namespaces"),
    ("workloads", "Workloads"),
];

pub(crate) fn items(document: Option<&Value>) -> &[Value] {
    document
        .and_then(|d| d.get("items"))
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

pub(crate) fn text<'a>(value: &'a Value, pointer: &str) -> Option<&'a str> {
    value.pointer(pointer).and_then(Value::as_str)
}

fn seconds_since(timestamp: Option<&str>, now: DateTime<Utc>) -> Option<f64> {
    let moment = DateTime::parse_from_rfc3339(timestamp.filter(|t| !t.is_empty())?).ok()?;
    Some((now - moment.with_timezone(&Utc)).num_milliseconds() as f64 / 1000.0)
}

pub(crate) fn item_age(item: &Value, now: DateTime<Utc>) -> String {
    seconds_since(text(item, "/metadata/creationTimestamp"), now)
        .map_or_else(|| "unknown".into(), format_age)
}

fn node_roles(item: &Value) -> String {
    let prefix = "node-role.kubernetes.io/";
    let mut roles: Vec<&str> = item
        .pointer("/metadata/labels")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter_map(|(key, _)| key.strip_prefix(prefix))
        .collect();
    roles.sort_unstable();
    if roles.is_empty() {
        "—".into()
    } else {
        roles.join(", ")
    }
}

fn pod_requests(pod: &Value) -> (f64, f64) {
    let containers = pod.pointer("/spec/containers").and_then(Value::as_array);
    containers
        .into_iter()
        .flatten()
        .fold((0.0, 0.0), |(cpu, memory), c| {
            (
                cpu + parse_cpu(text(c, "/resources/requests/cpu")),
                memory + parse_memory(text(c, "/resources/requests/memory")),
            )
        })
}

/// The overview from the documents each section returned; a section that
/// failed is absent from `results` and named in `errors`.
pub fn build_overview(
    results: &HashMap<&str, Value>,
    errors: &HashMap<&str, String>,
    now: DateTime<Utc>,
) -> ClusterOverview {
    let mut usage: HashMap<String, (f64, f64)> = HashMap::new();
    for item in items(results.get("metrics")) {
        usage.insert(
            text(item, "/metadata/name").unwrap_or("").to_string(),
            (
                parse_cpu(text(item, "/usage/cpu")),
                parse_memory(text(item, "/usage/memory")),
            ),
        );
    }

    let mut running_on: HashMap<String, u64> = HashMap::new();
    let mut requests_on: HashMap<String, (f64, f64)> = HashMap::new();
    let (mut running, mut pending, mut failed) = (0, 0, 0);
    let pod_items = items(results.get("pods"));
    for pod in pod_items {
        let phase = text(pod, "/status/phase");
        match phase {
            Some("Running") => running += 1,
            Some("Pending") => pending += 1,
            Some("Failed") => failed += 1,
            _ => {}
        }
        if matches!(phase, Some("Succeeded" | "Failed")) {
            continue;
        }
        let Some(node) = text(pod, "/spec/nodeName").filter(|n| !n.is_empty()) else {
            continue;
        };
        *running_on.entry(node.to_string()).or_default() += 1;
        let (cpu, memory) = pod_requests(pod);
        let old = requests_on.entry(node.to_string()).or_default();
        *old = (old.0 + cpu, old.1 + memory);
    }

    let mut nodes: Vec<NodeInfo> = items(results.get("nodes"))
        .iter()
        .map(|item| {
            let name = text(item, "/metadata/name").unwrap_or("").to_string();
            let ready = item
                .pointer("/status/conditions")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .any(|c| text(c, "/type") == Some("Ready") && text(c, "/status") == Some("True"));
            let used = usage.get(&name);
            let (requested_cpu, requested_memory) =
                requests_on.get(&name).copied().unwrap_or_default();
            NodeInfo {
                ready,
                roles: node_roles(item),
                version: text(item, "/status/nodeInfo/kubeletVersion")
                    .unwrap_or("")
                    .into(),
                age: item_age(item, now),
                cpu_allocatable: parse_cpu(text(item, "/status/allocatable/cpu")),
                memory_allocatable: parse_memory(text(item, "/status/allocatable/memory")),
                pods_allocatable: text(item, "/status/allocatable/pods")
                    .and_then(|p| p.parse().ok())
                    .unwrap_or(0),
                pods_running: running_on.get(&name).copied().unwrap_or(0),
                cpu_requests: requested_cpu,
                memory_requests: requested_memory,
                cpu_usage: used.map(|u| u.0),
                memory_usage: used.map(|u| u.1),
                name,
            }
        })
        .collect();
    nodes.sort_by(|a, b| a.name.cmp(&b.name));

    let count_kind = |kind: &str| {
        items(results.get("workloads"))
            .iter()
            .filter(|i| text(i, "/kind") == Some(kind))
            .count()
    };
    let workloads = results.contains_key("workloads");
    let pods = results.contains_key("pods");
    ClusterOverview {
        nodes,
        namespaces: results.get("namespaces").map(|d| items(Some(d)).len()),
        deployments: workloads.then(|| count_kind("Deployment")),
        statefulsets: workloads.then(|| count_kind("StatefulSet")),
        daemonsets: workloads.then(|| count_kind("DaemonSet")),
        pods_total: pods.then_some(pod_items.len()),
        pods_running: pods.then_some(running),
        pods_pending: pods.then_some(pending),
        pods_failed: pods.then_some(failed),
        metrics_available: results.contains_key("metrics"),
        warnings: SECTIONS
            .iter()
            .filter_map(|(key, label)| errors.get(key).map(|e| format!("{label}: {e}")))
            .collect(),
    }
}

fn epoch(timestamp: Option<&str>) -> Option<f64> {
    let moment = DateTime::parse_from_rfc3339(timestamp.filter(|t| !t.is_empty())?).ok()?;
    Some(moment.timestamp_millis() as f64 / 1000.0)
}

/// An event with its identity and its times; `None` when it has no message or
/// no usable time.
pub fn parse_cluster_event(item: &Value) -> Option<ClusterEvent> {
    let created = epoch(text(item, "/metadata/creationTimestamp"));
    let last_seen = [
        epoch(text(item, "/lastTimestamp")),
        epoch(text(item, "/series/lastObservedTime")),
        epoch(text(item, "/eventTime")),
        created,
    ]
    .into_iter()
    .flatten()
    .next()?;
    let message = text(item, "/message").filter(|m| !m.is_empty())?;
    let count = [item.pointer("/count"), item.pointer("/series/count")]
        .into_iter()
        .flatten()
        .filter_map(Value::as_u64)
        .find(|c| *c > 0)
        .unwrap_or(1);
    let namespace = text(item, "/metadata/namespace")
        .filter(|n| !n.is_empty())
        .or_else(|| text(item, "/involvedObject/namespace"))
        .unwrap_or("");
    Some(ClusterEvent {
        uid: text(item, "/metadata/uid").unwrap_or("").into(),
        kind_of_event: text(item, "/type")
            .filter(|t| !t.is_empty())
            .unwrap_or("Normal")
            .into(),
        reason: text(item, "/reason").unwrap_or("").into(),
        namespace: namespace.into(),
        kind: text(item, "/involvedObject/kind").unwrap_or("").into(),
        name: text(item, "/involvedObject/name").unwrap_or("").into(),
        message: message.into(),
        count,
        first_seen: epoch(text(item, "/firstTimestamp"))
            .or(created)
            .unwrap_or(last_seen),
        last_seen,
    })
}

impl Clusters {
    /// Cluster-wide totals; sections the person cannot read become warnings.
    /// It fails only when none of the four main sections could be read.
    pub async fn cluster_overview(&self, context: &str) -> Result<ClusterOverview, ClusterError> {
        let (nodes, pods, namespaces, workloads, metrics) = tokio::join!(
            self.list_kind(context, "Node", None, None),
            self.list_kind(context, "Pod", None, None),
            self.list_kind(context, "Namespace", None, None),
            self.list_kinds(context, &REPLICATED_KINDS, None),
            async {
                let text = self
                    .fetch(context, &format!("{METRICS_PATH}/nodes"), &[])
                    .await?;
                serde_json::from_str::<Value>(&text).map_err(|_| {
                    ClusterError::Request("The cluster returned an unexpected response".into())
                })
            },
        );
        let mut results: HashMap<&str, Value> = HashMap::new();
        let mut errors: HashMap<&str, String> = HashMap::new();
        for (name, outcome) in [
            ("nodes", nodes),
            ("pods", pods),
            ("namespaces", namespaces),
            ("workloads", workloads),
            ("metrics", metrics),
        ] {
            match outcome {
                Ok(document) => {
                    results.insert(name, document);
                }
                Err(error) => {
                    errors.insert(name, error.to_string());
                }
            }
        }
        if !SECTIONS.iter().any(|(key, _)| results.contains_key(key)) {
            return Err(ClusterError::Request(
                errors
                    .values()
                    .next()
                    .cloned()
                    .unwrap_or_else(|| "No data returned".into()),
            ));
        }
        errors.remove("metrics");
        Ok(build_overview(&results, &errors, Utc::now()))
    }

    /// The most recent events of every namespace of the given types, the newest
    /// first.
    pub async fn events(
        &self,
        context: &str,
        types: &[&str],
    ) -> Result<Vec<ClusterEvent>, ClusterError> {
        let document = self.list_kind(context, "Event", None, None).await?;
        let mut events: Vec<ClusterEvent> = items(Some(&document))
            .iter()
            .filter_map(parse_cluster_event)
            .filter(|e| types.contains(&e.kind_of_event.as_str()))
            .collect();
        events.sort_by(|a, b| b.last_seen.total_cmp(&a.last_seen));
        events.truncate(EVENT_LIMIT);
        Ok(events)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::tests::clusters;
    use crate::logs::tests::server;
    use serde_json::json;
    use std::sync::Arc;
    use std::sync::atomic::AtomicUsize;

    fn now() -> DateTime<Utc> {
        DateTime::parse_from_rfc3339("2026-12-17T12:00:00Z")
            .unwrap()
            .with_timezone(&Utc)
    }

    #[test]
    fn nodes_sum_the_requests_of_their_pods_and_skip_finished_ones() {
        let mut results = HashMap::new();
        results.insert(
            "nodes",
            json!({"items": [{
                "metadata": {"name": "n1", "creationTimestamp": "2026-12-17T08:00:00Z",
                             "labels": {"node-role.kubernetes.io/worker": "", "node-role.kubernetes.io/gpu": ""}},
                "status": {"allocatable": {"cpu": "4", "memory": "8Gi", "pods": "110"},
                           "nodeInfo": {"kubeletVersion": "v1.31.0"},
                           "conditions": [{"type": "Ready", "status": "True"}]}}]}),
        );
        let pod = |phase: &str, node: &str, cpu: &str| {
            json!({"status": {"phase": phase},
                   "spec": {"nodeName": node, "containers": [{"resources": {"requests": {"cpu": cpu, "memory": "1Gi"}}}]}})
        };
        results.insert(
            "pods",
            json!({"items": [pod("Running", "n1", "500m"), pod("Running", "n1", "1"), pod("Succeeded", "n1", "2"),
                             pod("Failed", "n1", "2"), pod("Pending", "", "1")]}),
        );
        results.insert("metrics", json!({"items": [{"metadata": {"name": "n1"}, "usage": {"cpu": "250m", "memory": "2Gi"}}]}));
        let overview = build_overview(&results, &HashMap::new(), now());
        let node = &overview.nodes[0];
        assert_eq!(
            (node.ready, node.roles.as_str(), node.age.as_str()),
            (true, "gpu, worker", "4h")
        );
        assert_eq!((node.pods_running, node.pods_allocatable), (2, 110));
        assert_eq!(node.cpu_requests, 1.5);
        assert_eq!(node.memory_requests, 2.0 * 1073741824.0);
        assert_eq!(
            (node.cpu_usage, node.memory_usage),
            (Some(0.25), Some(2.0 * 1073741824.0))
        );
        assert_eq!(
            (
                overview.pods_total,
                overview.pods_running,
                overview.pods_pending,
                overview.pods_failed
            ),
            (Some(5), Some(2), Some(1), Some(1))
        );
        assert_eq!((overview.namespaces, overview.deployments), (None, None));
        assert!(overview.metrics_available);
    }

    #[test]
    fn a_section_that_failed_is_a_warning_not_a_zero() {
        let mut errors = HashMap::new();
        errors.insert("pods", "pods is forbidden".to_string());
        errors.insert("nodes", "nodes is forbidden".to_string());
        let overview = build_overview(&HashMap::new(), &errors, now());
        assert_eq!(
            overview.warnings,
            ["Nodes: nodes is forbidden", "Pods: pods is forbidden"]
        );
        assert_eq!(overview.pods_total, None);
        assert!(!overview.metrics_available);
    }

    #[test]
    fn an_event_takes_its_last_seen_from_the_first_time_it_has() {
        let event = parse_cluster_event(&json!({
            "metadata": {"uid": "u", "namespace": "ns", "creationTimestamp": "2026-12-17T10:00:00Z"},
            "series": {"lastObservedTime": "2026-12-17T11:00:00.000000Z", "count": 7},
            "involvedObject": {"kind": "Pod", "name": "p"},
            "type": "Warning", "reason": "BackOff", "message": "back-off restarting"
        }))
        .unwrap();
        assert_eq!(event.count, 7);
        assert_eq!(event.last_seen, 1_797_505_200.0);
        assert_eq!(event.first_seen, 1_797_501_600.0);
        assert_eq!((event.kind.as_str(), event.name.as_str()), ("Pod", "p"));
    }

    #[test]
    fn an_event_without_message_or_time_is_dropped() {
        assert_eq!(
            parse_cluster_event(
                &json!({"metadata": {"creationTimestamp": "2026-12-17T10:00:00Z"}})
            ),
            None
        );
        assert_eq!(
            parse_cluster_event(&json!({"message": "x", "metadata": {}})),
            None
        );
    }

    #[tokio::test]
    async fn events_are_filtered_by_type_and_newest_first() {
        let body = r#"{"items":[
          {"message":"old","type":"Warning","lastTimestamp":"2026-12-17T08:00:00Z"},
          {"message":"new","type":"Warning","lastTimestamp":"2026-12-17T09:00:00Z"},
          {"message":"fine","type":"Normal","lastTimestamp":"2026-12-17T10:00:00Z"}]}"#;
        let (url, _) = server(vec![("/events", 200, body)]).await;
        let c = clusters(url, Arc::new(AtomicUsize::new(0)));
        let events = c.events("c", &["Warning"]).await.unwrap();
        let messages: Vec<&str> = events.iter().map(|e| e.message.as_str()).collect();
        assert_eq!(messages, ["new", "old"]);
    }

    #[tokio::test]
    async fn the_overview_survives_a_section_and_the_metrics_failing() {
        let forbidden = r#"{"kind":"Status","status":"Failure","code":403,"reason":"Forbidden","message":"nodes is forbidden"}"#;
        let (url, _) = server(vec![
            ("/metrics.k8s.io", 404, "{}"),
            ("/api/v1/nodes", 403, forbidden),
            (
                "/api/v1/pods",
                200,
                r#"{"items":[{"status":{"phase":"Running"}}]}"#,
            ),
            ("/api/v1/namespaces", 200, r#"{"items":[{},{}]}"#),
            ("/deployments", 200, r#"{"items":[{}]}"#),
            ("/statefulsets", 200, r#"{"items":[]}"#),
            ("/daemonsets", 200, r#"{"items":[]}"#),
        ])
        .await;
        let c = clusters(url, Arc::new(AtomicUsize::new(0)));
        let overview = c.cluster_overview("c").await.unwrap();
        assert_eq!(overview.warnings, ["Nodes: nodes is forbidden"]);
        assert_eq!(
            (
                overview.pods_total,
                overview.namespaces,
                overview.deployments
            ),
            (Some(1), Some(2), Some(1))
        );
        assert!(!overview.metrics_available);
    }

    #[tokio::test]
    async fn the_overview_fails_when_nothing_can_be_read() {
        let denied = r#"{"kind":"Status","status":"Failure","code":403,"reason":"Forbidden","message":"denied"}"#;
        let (url, _) = server(vec![("/", 403, denied)]).await;
        let c = clusters(url, Arc::new(AtomicUsize::new(0)));
        let error = c.cluster_overview("c").await.unwrap_err();
        assert_eq!(error, ClusterError::Request("denied".into()));
    }
}
