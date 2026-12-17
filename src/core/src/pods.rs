//! The rows of the pod and workload lists, ported from `kubescope.cluster`
//! (`_parse_pod`, `_parse_workload`, `get_pods`, `get_workloads`) and from
//! `kubescope.sdk.models` (`PodInfo`, `Workload`, `KindSummary`).

use std::collections::HashMap;
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use serde_json::Value;

use crate::client::Clusters;
use crate::overview::{METRICS_PATH, item_age, items, text};
use crate::quantity::{parse_cpu, parse_memory};
use crate::resources::{REPLICATED_KINDS, WORKLOAD_KINDS};
use crate::{ClusterError, encode};

/// Namespaces come and go rarely: a list is not read every tick.
pub const NAMESPACES_TTL: Duration = Duration::from_secs(60);
/// metrics-server samples every 15 to 60 seconds.
pub const METRICS_TTL: Duration = Duration::from_secs(15);
/// The most squares a workload shows, one for each replica.
pub const MAX_REPLICA_SQUARES: i64 = 5;

/// Live (cores, bytes) of each Pod, by (namespace, name).
pub type PodUsage = HashMap<(String, String), (f64, f64)>;

#[derive(Debug, Clone, PartialEq)]
pub struct PodInfo {
    pub namespace: String,
    pub name: String,
    pub phase: String,
    pub ready: usize,
    pub total: usize,
    pub age: String,
    pub containers: Vec<String>,
    pub restarts: u64,
    /// Cores in use; `None` without metrics-server.
    pub cpu: Option<f64>,
    pub memory: Option<f64>,
    /// (kind, name) of the controlling workload.
    pub owner: Option<(String, String)>,
    pub init_containers: Vec<String>,
    /// One per container: running, pending, error or terminated.
    pub container_states: Vec<String>,
    /// Where it runs, empty until it is scheduled.
    pub node: String,
    /// Guaranteed, Burstable or BestEffort.
    pub qos: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Workload {
    pub namespace: String,
    pub kind: String,
    pub name: String,
    pub ready: i64,
    pub desired: i64,
    pub age: String,
    /// Jobs and CronJobs name their own state.
    pub state: Option<String>,
    /// CronJobs only.
    pub schedule: Option<String>,
    /// "key=value, ..." the Pods are placed by.
    pub node_selector: String,
    /// Of the Pod template.
    pub containers: Vec<String>,
    pub init_containers: Vec<String>,
}

impl Workload {
    pub fn status(&self) -> &str {
        if let Some(state) = &self.state {
            state
        } else if self.desired == 0 {
            "Scaled to zero"
        } else if self.ready == self.desired {
            "Healthy"
        } else if self.ready > 0 {
            "Degraded"
        } else {
            "Unavailable"
        }
    }

    /// One state for each replica, as the colored squares of the list show
    /// them: running, pending, error or terminated. A Job or CronJob has one,
    /// for its own state.
    pub fn states(&self) -> Vec<&'static str> {
        if let Some(state) = &self.state {
            return vec![match state.as_str() {
                "Running" | "Active" => "running",
                "Pending" => "pending",
                "Failed" => "error",
                _ => "terminated",
            }];
        }
        if self.desired == 0 {
            return vec!["terminated"];
        }
        let shown = self.desired.min(MAX_REPLICA_SQUARES);
        let mut running = self.ready.min(self.desired) * shown / self.desired;
        if self.ready != 0 && running == 0 {
            running = 1; // some replicas are up, however many there are
        }
        let missing = if self.ready != 0 { "pending" } else { "error" };
        let mut states = vec!["running"; running.max(0) as usize];
        states.extend(vec![missing; (shown - running).max(0) as usize]);
        states
    }
}

/// How many resources of one kind there are, and how many are healthy (ok),
/// still coming up or degraded (warning), or failing (bad). The rest are idle
/// on purpose, such as a Deployment scaled to zero.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct KindSummary {
    pub total: usize,
    pub ok: usize,
    pub warning: usize,
    pub bad: usize,
}

const OK_STATUSES: [&str; 5] = ["Healthy", "Complete", "Running", "Active", "Scheduled"];
const WARNING_STATUSES: [&str; 2] = ["Degraded", "Pending"];
const BAD_STATUSES: [&str; 2] = ["Unavailable", "Failed"];
const FAILED_WAITING: [&str; 5] = [
    "CrashLoopBackOff",
    "Error",
    "ImagePull",
    "ErrImage",
    "Create",
];

fn count(item: &Value, pointer: &str) -> i64 {
    item.pointer(pointer).and_then(Value::as_i64).unwrap_or(0)
}

fn names(item: &Value, pointer: &str) -> Vec<String> {
    item.pointer(pointer)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|c| c.get("name").and_then(Value::as_str))
        .filter(|n| !n.is_empty())
        .map(String::from)
        .collect()
}

/// Running, pending, error or terminated, from a `containerStatuses` entry; a
/// container with none yet is still pending.
fn container_state(status: Option<&Value>) -> &'static str {
    let Some(state) = status
        .and_then(|s| s.get("state"))
        .and_then(Value::as_object)
    else {
        return "pending";
    };
    if state.contains_key("running") {
        return "running";
    }
    if let Some(terminated) = state
        .get("terminated")
        .and_then(Value::as_object)
        .filter(|t| !t.is_empty())
    {
        return if terminated.get("exitCode").and_then(Value::as_i64) == Some(0) {
            "terminated"
        } else {
            "error"
        };
    }
    let reason = state
        .get("waiting")
        .and_then(|w| w.get("reason"))
        .and_then(Value::as_str)
        .unwrap_or("");
    if FAILED_WAITING
        .iter()
        .any(|prefix| reason.starts_with(prefix))
    {
        "error"
    } else {
        "pending"
    }
}

/// The workload that controls a Pod; ReplicaSets map back to their Deployment.
pub fn pod_owner(item: &Value) -> Option<(String, String)> {
    for reference in item
        .pointer("/metadata/ownerReferences")
        .and_then(Value::as_array)?
    {
        let kind = reference.get("kind").and_then(Value::as_str).unwrap_or("");
        let name = reference.get("name").and_then(Value::as_str).unwrap_or("");
        let controller = reference
            .get("controller")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        if kind.is_empty() || name.is_empty() || !controller {
            continue;
        }
        if kind == "ReplicaSet"
            && let Some((deployment, _)) = name.rsplit_once('-')
        {
            return Some(("Deployment".into(), deployment.into()));
        }
        return Some((kind.into(), name.into()));
    }
    None
}

pub fn parse_pod(item: &Value, now: DateTime<Utc>) -> Option<PodInfo> {
    let name = text(item, "/metadata/name").filter(|n| !n.is_empty())?;
    let containers = names(item, "/spec/containers");
    let statuses = item
        .pointer("/status/containerStatuses")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    let state_of = |container: &String| {
        container_state(
            statuses
                .iter()
                .find(|s| s.get("name").and_then(Value::as_str) == Some(container)),
        )
    };
    Some(PodInfo {
        namespace: text(item, "/metadata/namespace")
            .filter(|n| !n.is_empty())
            .unwrap_or("default")
            .into(),
        name: name.into(),
        phase: text(item, "/status/phase")
            .filter(|p| !p.is_empty())
            .unwrap_or("Unknown")
            .into(),
        ready: statuses
            .iter()
            .filter(|s| s.get("ready").and_then(Value::as_bool) == Some(true))
            .count(),
        total: containers.len(),
        age: item_age(item, now),
        restarts: statuses
            .iter()
            .map(|s| s.get("restartCount").and_then(Value::as_u64).unwrap_or(0))
            .sum(),
        owner: pod_owner(item),
        init_containers: names(item, "/spec/initContainers"),
        node: text(item, "/spec/nodeName").unwrap_or("").into(),
        qos: text(item, "/status/qosClass").unwrap_or("").into(),
        container_states: containers.iter().map(|c| state_of(c).to_string()).collect(),
        containers,
        cpu: None,
        memory: None,
    })
}

fn job_state(item: &Value) -> &'static str {
    let has = |kind: &str| {
        item.pointer("/status/conditions")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .any(|c| text(c, "/type") == Some(kind) && text(c, "/status") == Some("True"))
    };
    if has("Failed") {
        "Failed"
    } else if has("Complete") {
        "Complete"
    } else if item.pointer("/spec/suspend").and_then(Value::as_bool) == Some(true) {
        "Suspended"
    } else if count(item, "/status/active") > 0 {
        "Running"
    } else {
        "Pending"
    }
}

pub fn parse_workload(item: &Value, now: DateTime<Utc>) -> Option<Workload> {
    let kind = text(item, "/kind").filter(|k| WORKLOAD_KINDS.contains(k))?;
    let name = text(item, "/metadata/name").filter(|n| !n.is_empty())?;
    let (mut state, mut schedule) = (None, None);
    let (desired, ready) = match kind {
        "DaemonSet" => (
            count(item, "/status/desiredNumberScheduled"),
            count(item, "/status/numberReady"),
        ),
        "Job" => {
            state = Some(job_state(item).to_string());
            (
                Some(count(item, "/spec/completions"))
                    .filter(|c| *c != 0)
                    .unwrap_or(1),
                count(item, "/status/succeeded"),
            )
        }
        "CronJob" => {
            let active = item
                .pointer("/status/active")
                .and_then(Value::as_array)
                .map_or(0, Vec::len) as i64;
            schedule = text(item, "/spec/schedule").map(String::from);
            let suspended = item.pointer("/spec/suspend").and_then(Value::as_bool) == Some(true);
            state = Some(
                if suspended {
                    "Suspended"
                } else if active > 0 {
                    "Active"
                } else {
                    "Scheduled"
                }
                .into(),
            );
            (0, active)
        }
        _ => (
            count(item, "/spec/replicas"),
            count(item, "/status/readyReplicas"),
        ),
    };
    let spec = item.get("spec").unwrap_or(&Value::Null);
    let template = item
        .pointer("/spec/jobTemplate/spec")
        .filter(|s| s.as_object().is_some_and(|o| !o.is_empty()))
        .unwrap_or(spec);
    let pod_spec = template.pointer("/template/spec").unwrap_or(&Value::Null);
    let node_selector = pod_spec
        .get("nodeSelector")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .map(|(key, value)| format!("{key}={}", value.as_str().unwrap_or("")))
        .collect::<Vec<_>>()
        .join(", ");
    Some(Workload {
        namespace: text(item, "/metadata/namespace")
            .filter(|n| !n.is_empty())
            .unwrap_or("default")
            .into(),
        kind: kind.into(),
        name: name.into(),
        ready,
        desired,
        age: item_age(item, now),
        state,
        schedule,
        node_selector,
        containers: names(pod_spec, "/containers"),
        init_containers: names(pod_spec, "/initContainers"),
    })
}

pub fn summarize_workloads(documents: &[Value], now: DateTime<Utc>) -> KindSummary {
    let mut summary = KindSummary::default();
    for workload in documents.iter().filter_map(|i| parse_workload(i, now)) {
        summary.total += 1;
        let status = workload.status();
        if OK_STATUSES.contains(&status) {
            summary.ok += 1;
        } else if WARNING_STATUSES.contains(&status) {
            summary.warning += 1;
        } else if BAD_STATUSES.contains(&status) {
            summary.bad += 1;
        }
    }
    summary
}

pub fn summarize_pods(documents: &[Value], now: DateTime<Utc>) -> KindSummary {
    let mut summary = KindSummary::default();
    for pod in documents.iter().filter_map(|i| parse_pod(i, now)) {
        summary.total += 1;
        if pod.phase == "Succeeded" || (pod.phase == "Running" && pod.ready >= pod.total) {
            summary.ok += 1;
        } else if pod.phase == "Pending" || pod.phase == "Running" {
            summary.warning += 1;
        } else {
            summary.bad += 1;
        }
    }
    summary
}

fn sum_usage(item: &Value) -> (f64, f64) {
    item.get("containers")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .fold((0.0, 0.0), |(cpu, memory), c| {
            (
                cpu + parse_cpu(text(c, "/usage/cpu")),
                memory + parse_memory(text(c, "/usage/memory")),
            )
        })
}

impl Clusters {
    /// The names of the namespaces, sorted; kept for `NAMESPACES_TTL`.
    pub async fn namespace_names(&self, context: &str) -> Result<Vec<String>, ClusterError> {
        if let Some((at, names)) = self.caches.lock().await.namespaces.get(context)
            && at.elapsed() < NAMESPACES_TTL
        {
            return Ok(names.clone());
        }
        let document = self.list_kind(context, "Namespace", None, None).await?;
        let mut names: Vec<String> = items(Some(&document))
            .iter()
            .filter_map(|i| text(i, "/metadata/name"))
            .map(String::from)
            .collect();
        names.sort();
        self.caches
            .lock()
            .await
            .namespaces
            .insert(context.into(), (Instant::now(), names.clone()));
        Ok(names)
    }

    /// Live usage of each Pod; `None` when metrics-server is unavailable. Kept
    /// for `METRICS_TTL`.
    pub async fn pod_metrics(&self, context: &str, namespace: Option<&str>) -> Option<PodUsage> {
        let key = (context.to_string(), namespace.map(String::from));
        if let Some((at, usage)) = self.caches.lock().await.metrics.get(&key)
            && at.elapsed() < METRICS_TTL
        {
            return usage.clone();
        }
        let scope = namespace
            .filter(|n| !n.is_empty())
            .map(|n| format!("/namespaces/{}", encode(n)))
            .unwrap_or_default();
        let usage = match self
            .fetch(context, &format!("{METRICS_PATH}{scope}/pods"), &[])
            .await
        {
            Ok(body) => serde_json::from_str::<Value>(&body).ok().map(|document| {
                items(Some(&document))
                    .iter()
                    .map(|item| {
                        let namespace = text(item, "/metadata/namespace")
                            .filter(|n| !n.is_empty())
                            .unwrap_or("default");
                        let name = text(item, "/metadata/name").unwrap_or("");
                        ((namespace.to_string(), name.to_string()), sum_usage(item))
                    })
                    .collect::<PodUsage>()
            }),
            Err(_) => None,
        };
        self.caches
            .lock()
            .await
            .metrics
            .insert(key, (Instant::now(), usage.clone()));
        usage
    }

    /// The namespaces and the pods of one or all of them, with their usage when
    /// the cluster has metrics.
    pub async fn pods(
        &self,
        context: &str,
        namespace: Option<&str>,
    ) -> Result<(Vec<String>, Vec<PodInfo>), ClusterError> {
        let (namespaces, document, metrics) = tokio::join!(
            self.namespace_names(context),
            self.list_kind(context, "Pod", namespace, None),
            self.pod_metrics(context, namespace),
        );
        let (namespaces, document) = (namespaces?, document?);
        let now = Utc::now();
        let mut pods: Vec<PodInfo> = items(Some(&document))
            .iter()
            .filter_map(|i| parse_pod(i, now))
            .collect();
        if let Some(usage) = metrics {
            for pod in &mut pods {
                let used = usage.get(&(pod.namespace.clone(), pod.name.clone()));
                (pod.cpu, pod.memory) = (used.map(|u| u.0), used.map(|u| u.1));
            }
        }
        pods.sort_by(|a, b| (&a.namespace, &a.name).cmp(&(&b.namespace, &b.name)));
        Ok((namespaces, pods))
    }

    /// The namespaces and the workloads of the given kinds (the ones with
    /// replicas by default).
    pub async fn workloads(
        &self,
        context: &str,
        namespace: Option<&str>,
        kinds: Option<&[&str]>,
    ) -> Result<(Vec<String>, Vec<Workload>), ClusterError> {
        let (namespaces, document) = tokio::join!(
            self.namespace_names(context),
            self.list_kinds(context, kinds.unwrap_or(&REPLICATED_KINDS), namespace),
        );
        let (namespaces, document) = (namespaces?, document?);
        let now = Utc::now();
        let mut workloads: Vec<Workload> = items(Some(&document))
            .iter()
            .filter_map(|i| parse_workload(i, now))
            .collect();
        workloads.sort_by(|a, b| {
            (&a.namespace, &a.kind, &a.name).cmp(&(&b.namespace, &b.kind, &b.name))
        });
        Ok((namespaces, workloads))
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

    fn pod() -> Value {
        json!({
            "metadata": {"name": "web-7d9-abc", "namespace": "shop", "creationTimestamp": "2026-12-17T09:00:00Z",
                         "ownerReferences": [{"kind": "ReplicaSet", "name": "web-7d9", "controller": true}]},
            "spec": {"nodeName": "n1", "containers": [{"name": "app"}, {"name": "side"}, {"name": "job"}, {"name": "new"}],
                     "initContainers": [{"name": "init"}]},
            "status": {"phase": "Running", "qosClass": "Burstable", "containerStatuses": [
                {"name": "app", "ready": true, "restartCount": 2, "state": {"running": {}}},
                {"name": "side", "ready": false, "restartCount": 5, "state": {"waiting": {"reason": "CrashLoopBackOff"}}},
                {"name": "job", "ready": false, "state": {"terminated": {"exitCode": 0}}}]}
        })
    }

    #[test]
    fn a_pod_has_its_containers_states_and_owner() {
        let p = parse_pod(&pod(), now()).unwrap();
        assert_eq!(
            (p.namespace.as_str(), p.phase.as_str(), p.age.as_str()),
            ("shop", "Running", "3h")
        );
        assert_eq!((p.ready, p.total, p.restarts), (1, 4, 7));
        assert_eq!(
            p.container_states,
            ["running", "error", "terminated", "pending"]
        );
        assert_eq!(p.owner, Some(("Deployment".into(), "web".into())));
        assert_eq!(
            (p.node.as_str(), p.qos.as_str(), p.init_containers),
            ("n1", "Burstable", vec!["init".to_string()])
        );
    }

    #[test]
    fn a_pod_without_a_name_is_dropped_and_defaults_apply() {
        assert_eq!(parse_pod(&json!({"metadata": {}}), now()), None);
        let p = parse_pod(&json!({"metadata": {"name": "x"}}), now()).unwrap();
        assert_eq!(
            (p.namespace.as_str(), p.phase.as_str(), p.age.as_str()),
            ("default", "Unknown", "unknown")
        );
    }

    #[test]
    fn the_owner_skips_references_that_do_not_control() {
        let owned = |refs: Value| pod_owner(&json!({"metadata": {"ownerReferences": refs}}));
        assert_eq!(
            owned(
                json!([{"kind": "Node", "name": "n", "controller": false}, {"kind": "Job", "name": "j"}])
            ),
            Some(("Job".into(), "j".into()))
        );
        assert_eq!(
            owned(json!([{"kind": "ReplicaSet", "name": "solo"}])),
            Some(("ReplicaSet".into(), "solo".into()))
        );
        assert_eq!(owned(json!([])), None);
    }

    fn workload(kind: &str, spec: Value, status: Value) -> Value {
        json!({"kind": kind, "metadata": {"name": "w", "namespace": "ns", "creationTimestamp": "2026-12-16T12:00:00Z"}, "spec": spec, "status": status})
    }

    #[test]
    fn a_deployment_is_healthy_degraded_unavailable_or_scaled_to_zero() {
        let w = |replicas: i64, ready: i64| {
            parse_workload(
                &workload(
                    "Deployment",
                    json!({"replicas": replicas}),
                    json!({"readyReplicas": ready}),
                ),
                now(),
            )
            .unwrap()
        };
        assert_eq!(
            (w(3, 3).status().to_string(), w(3, 1).status().to_string()),
            ("Healthy".into(), "Degraded".into())
        );
        assert_eq!(
            (w(3, 0).status().to_string(), w(0, 0).status().to_string()),
            ("Unavailable".into(), "Scaled to zero".into())
        );
        assert_eq!(w(3, 0).age, "1d");
    }

    #[test]
    fn replica_squares_are_capped_and_show_what_is_missing() {
        let w = |desired, ready| Workload {
            desired,
            ready,
            ..parse_workload(&workload("Deployment", json!({}), json!({})), now()).unwrap()
        };
        assert_eq!(
            w(10, 5).states(),
            ["running", "running", "pending", "pending", "pending"]
        );
        assert_eq!(
            w(10, 1).states(),
            ["running", "pending", "pending", "pending", "pending"]
        );
        assert_eq!(w(2, 0).states(), ["error", "error"]);
        assert_eq!(w(0, 0).states(), ["terminated"]);
    }

    #[test]
    fn jobs_and_cronjobs_name_their_own_state() {
        let job = |status: Value, spec: Value| {
            parse_workload(&workload("Job", spec, status), now()).unwrap()
        };
        assert_eq!(
            job(
                json!({"conditions": [{"type": "Failed", "status": "True"}]}),
                json!({})
            )
            .status(),
            "Failed"
        );
        assert_eq!(
            job(
                json!({"conditions": [{"type": "Complete", "status": "True"}], "succeeded": 1}),
                json!({})
            )
            .status(),
            "Complete"
        );
        assert_eq!(
            job(json!({}), json!({"suspend": true})).status(),
            "Suspended"
        );
        assert_eq!(
            job(json!({"active": 1}), json!({"completions": 4})).desired,
            4
        );
        assert_eq!(job(json!({"active": 1}), json!({})).status(), "Running");
        assert_eq!(job(json!({}), json!({})).states(), ["pending"]);
        let cron = |spec: Value, status: Value| {
            parse_workload(&workload("CronJob", spec, status), now()).unwrap()
        };
        assert_eq!(
            cron(json!({"schedule": "*/5 * * * *"}), json!({})).status(),
            "Scheduled"
        );
        assert_eq!(
            cron(json!({"suspend": true}), json!({})).status(),
            "Suspended"
        );
        let active = cron(json!({}), json!({"active": [{}]}));
        assert_eq!(
            (active.status(), active.ready, active.desired),
            ("Active", 1, 0)
        );
    }

    #[test]
    fn the_template_of_a_cronjob_is_read_from_its_job_template_in_order() {
        let spec = json!({"jobTemplate": {"spec": {"template": {"spec": {
            "nodeSelector": {"zone": "a", "disk": "ssd"}, "containers": [{"name": "c"}], "initContainers": [{"name": "i"}]}}}}});
        let w = parse_workload(&workload("CronJob", spec, json!({})), now()).unwrap();
        assert_eq!(w.node_selector, "zone=a, disk=ssd");
        assert_eq!(
            (w.containers, w.init_containers),
            (vec!["c".to_string()], vec!["i".to_string()])
        );
    }

    #[test]
    fn unknown_kinds_and_nameless_workloads_are_dropped() {
        assert_eq!(
            parse_workload(&json!({"kind": "Pod", "metadata": {"name": "x"}}), now()),
            None
        );
        assert_eq!(
            parse_workload(&json!({"kind": "Deployment", "metadata": {}}), now()),
            None
        );
    }

    #[test]
    fn summaries_count_ok_warning_bad_and_idle() {
        let deployments = vec![
            workload(
                "Deployment",
                json!({"replicas": 1}),
                json!({"readyReplicas": 1}),
            ),
            workload(
                "Deployment",
                json!({"replicas": 2}),
                json!({"readyReplicas": 1}),
            ),
            workload("Deployment", json!({"replicas": 2}), json!({})),
            workload("Deployment", json!({"replicas": 0}), json!({})),
        ];
        assert_eq!(
            summarize_workloads(&deployments, now()),
            KindSummary {
                total: 4,
                ok: 1,
                warning: 1,
                bad: 1
            }
        );
        let pods = vec![
            pod(),
            json!({"metadata": {"name": "p"}, "status": {"phase": "Failed"}}),
            json!({"metadata": {"name": "q"}, "status": {"phase": "Succeeded"}}),
        ];
        assert_eq!(
            summarize_pods(&pods, now()),
            KindSummary {
                total: 3,
                ok: 1,
                warning: 1,
                bad: 1
            }
        );
    }

    #[tokio::test]
    async fn pods_come_sorted_with_their_usage() {
        let (url, _) = server(vec![
            ("metrics.k8s.io", 200, r#"{"items":[{"metadata":{"name":"b","namespace":"ns"},"containers":[{"usage":{"cpu":"100m","memory":"1Mi"}},{"usage":{"cpu":"150m","memory":"1Mi"}}]}]}"#),
            ("/api/v1/pods", 200, r#"{"items":[{"metadata":{"name":"b","namespace":"ns"}},{"metadata":{"name":"a","namespace":"ns"}}]}"#),
            ("/api/v1/namespaces", 200, r#"{"items":[{"metadata":{"name":"z"}},{"metadata":{"name":"ns"}}]}"#),
        ])
        .await;
        let c = clusters(url, Arc::new(AtomicUsize::new(0)));
        let (namespaces, pods) = c.pods("c", None).await.unwrap();
        assert_eq!(namespaces, ["ns", "z"]);
        assert_eq!(
            pods.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(),
            ["a", "b"]
        );
        assert_eq!(
            (pods[0].cpu, pods[1].cpu, pods[1].memory),
            (None, Some(0.25), Some(2.0 * 1048576.0))
        );
    }

    #[tokio::test]
    async fn without_metrics_the_pods_still_list() {
        let (url, _) = server(vec![
            ("metrics.k8s.io", 404, "{}"),
            (
                "/api/v1/pods",
                200,
                r#"{"items":[{"metadata":{"name":"a"}}]}"#,
            ),
            ("/api/v1/namespaces", 200, r#"{"items":[]}"#),
        ])
        .await;
        let c = clusters(url, Arc::new(AtomicUsize::new(0)));
        let (_, pods) = c.pods("c", None).await.unwrap();
        assert_eq!((pods.len(), pods[0].cpu), (1, None));
    }

    #[tokio::test]
    async fn namespaces_and_metrics_are_read_once_while_they_are_fresh() {
        let (url, seen) = server(vec![
            ("metrics.k8s.io", 200, r#"{"items":[]}"#),
            ("/api/v1/pods", 200, r#"{"items":[]}"#),
            ("/api/v1/namespaces", 200, r#"{"items":[]}"#),
        ])
        .await;
        let c = clusters(url, Arc::new(AtomicUsize::new(0)));
        c.pods("c", None).await.unwrap();
        c.pods("c", None).await.unwrap();
        let lines = seen.lock().unwrap().clone();
        assert_eq!(
            lines.iter().filter(|l| l.contains("/api/v1/pods")).count(),
            2
        );
        assert_eq!(
            lines
                .iter()
                .filter(|l| l.contains("/api/v1/namespaces"))
                .count(),
            1
        );
        assert_eq!(
            lines
                .iter()
                .filter(|l| l.contains("metrics.k8s.io"))
                .count(),
            1
        );
        c.forget_clients().await;
        c.pods("c", None).await.unwrap();
        assert_eq!(
            seen.lock()
                .unwrap()
                .iter()
                .filter(|l| l.contains("/api/v1/namespaces"))
                .count(),
            2
        );
    }

    #[tokio::test]
    async fn workloads_come_sorted_by_namespace_kind_and_name() {
        let (url, _) = server(vec![
            ("/deployments", 200, r#"{"items":[{"metadata":{"name":"b","namespace":"ns"}},{"metadata":{"name":"a","namespace":"ns"}}]}"#),
            ("/statefulsets", 200, r#"{"items":[{"metadata":{"name":"s","namespace":"ns"}}]}"#),
            ("/daemonsets", 200, r#"{"items":[]}"#),
            ("/api/v1/namespaces", 200, r#"{"items":[]}"#),
        ])
        .await;
        let c = clusters(url, Arc::new(AtomicUsize::new(0)));
        let (_, workloads) = c.workloads("c", None, None).await.unwrap();
        let rows: Vec<String> = workloads
            .iter()
            .map(|w| format!("{}/{}", w.kind, w.name))
            .collect();
        assert_eq!(rows, ["Deployment/a", "Deployment/b", "StatefulSet/s"]);
    }
}
