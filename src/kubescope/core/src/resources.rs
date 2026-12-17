//! Resource kinds, lists and details, ported from `kubescope.cluster`
//! (`_API_PATHS`, `get_resources`, `get_resource_details`,
//! `custom_resource_path`, `_redact_secret`).

use serde_json::Value;

use crate::client::Clusters;
use crate::{ClusterError, encode, resource_path};

/// kind, plural name of its resource, API group path.
const KINDS: &[(&str, &str, &str)] = &[
    ("Pod", "pods", "/api/v1"),
    ("Node", "nodes", "/api/v1"),
    ("Namespace", "namespaces", "/api/v1"),
    ("Event", "events", "/api/v1"),
    ("Service", "services", "/api/v1"),
    ("Endpoints", "endpoints", "/api/v1"),
    ("ReplicationController", "replicationcontrollers", "/api/v1"),
    ("ConfigMap", "configmaps", "/api/v1"),
    ("Secret", "secrets", "/api/v1"),
    ("ResourceQuota", "resourcequotas", "/api/v1"),
    ("LimitRange", "limitranges", "/api/v1"),
    ("Deployment", "deployments", "/apis/apps/v1"),
    ("StatefulSet", "statefulsets", "/apis/apps/v1"),
    ("DaemonSet", "daemonsets", "/apis/apps/v1"),
    ("ReplicaSet", "replicasets", "/apis/apps/v1"),
    ("Job", "jobs", "/apis/batch/v1"),
    ("CronJob", "cronjobs", "/apis/batch/v1"),
    (
        "EndpointSlice",
        "endpointslices",
        "/apis/discovery.k8s.io/v1",
    ),
    ("Ingress", "ingresses", "/apis/networking.k8s.io/v1"),
    (
        "IngressClass",
        "ingressclasses",
        "/apis/networking.k8s.io/v1",
    ),
    (
        "NetworkPolicy",
        "networkpolicies",
        "/apis/networking.k8s.io/v1",
    ),
    (
        "HorizontalPodAutoscaler",
        "horizontalpodautoscalers",
        "/apis/autoscaling/v2",
    ),
    (
        "PodDisruptionBudget",
        "poddisruptionbudgets",
        "/apis/policy/v1",
    ),
    (
        "PriorityClass",
        "priorityclasses",
        "/apis/scheduling.k8s.io/v1",
    ),
    ("RuntimeClass", "runtimeclasses", "/apis/node.k8s.io/v1"),
    ("Lease", "leases", "/apis/coordination.k8s.io/v1"),
    (
        "MutatingWebhookConfiguration",
        "mutatingwebhookconfigurations",
        "/apis/admissionregistration.k8s.io/v1",
    ),
    (
        "ValidatingWebhookConfiguration",
        "validatingwebhookconfigurations",
        "/apis/admissionregistration.k8s.io/v1",
    ),
];

/// The kinds a workload list asks for.
pub const WORKLOAD_KINDS: [&str; 7] = [
    "Deployment",
    "StatefulSet",
    "DaemonSet",
    "ReplicaSet",
    "ReplicationController",
    "Job",
    "CronJob",
];
/// The workload kinds that have replicas.
pub const REPLICATED_KINDS: [&str; 3] = ["Deployment", "StatefulSet", "DaemonSet"];
/// Kinds that belong to no namespace.
const CLUSTER_WIDE: [&str; 5] = [
    "IngressClass",
    "PriorityClass",
    "RuntimeClass",
    "MutatingWebhookConfiguration",
    "ValidatingWebhookConfiguration",
];
/// What a resource list (not a workload list) shows.
const LISTED_KINDS: [&str; 18] = [
    "Event",
    "Service",
    "EndpointSlice",
    "Endpoints",
    "Ingress",
    "IngressClass",
    "NetworkPolicy",
    "ConfigMap",
    "Secret",
    "ResourceQuota",
    "LimitRange",
    "HorizontalPodAutoscaler",
    "PodDisruptionBudget",
    "PriorityClass",
    "RuntimeClass",
    "Lease",
    "MutatingWebhookConfiguration",
    "ValidatingWebhookConfiguration",
];

fn entry(kind: &str) -> Option<&'static (&'static str, &'static str, &'static str)> {
    KINDS.iter().find(|(k, _, _)| *k == kind)
}

/// Every kind the app lists and shows, by name.
pub fn known_kinds() -> Vec<&'static str> {
    KINDS.iter().map(|(kind, _, _)| *kind).collect()
}

/// The plural name of the resource of a kind, like `deployments`.
pub fn plural_of(kind: &str) -> Option<&'static str> {
    entry(kind).map(|(_, plural, _)| *plural)
}

/// The API path of a kind's resource, in one namespace or in all of them, or of
/// one object.
pub fn kind_path(kind: &str, namespace: Option<&str>, name: Option<&str>) -> Option<String> {
    entry(kind).map(|(_, plural, api)| resource_path(api, plural, namespace, name))
}

/// Whether a kind belongs to no namespace.
pub fn is_cluster_wide(kind: &str) -> bool {
    CLUSTER_WIDE.contains(&kind)
}

const REDACTED: &str = "<redacted>";
const LAST_APPLIED: &str = "kubectl.kubernetes.io/last-applied-configuration";

/// A Secret without its values: the keys stay, so you can see what it holds.
/// The last-applied annotation is dropped too, as it repeats the values.
pub fn redact_secret(mut document: Value) -> Value {
    for field in ["data", "stringData"] {
        if let Some(Value::Object(values)) = document.get_mut(field) {
            for value in values.values_mut() {
                *value = Value::String(REDACTED.into());
            }
        }
    }
    if let Some(Value::Object(annotations)) = document.pointer_mut("/metadata/annotations") {
        annotations.remove(LAST_APPLIED);
    }
    document
}

fn is_crd_part(part: &str) -> bool {
    let bytes = part.as_bytes();
    let edge = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit();
    !bytes.is_empty()
        && edge(bytes[0])
        && edge(bytes[bytes.len() - 1])
        && bytes.iter().all(|&b| edge(b) || b == b'-' || b == b'.')
}

/// The API path of a custom resource (a CRD) or of one object of it.
///
/// The group must have a dot, as a CRD's does: that keeps this away from the
/// built-in groups (Secrets, Pods, RBAC are not reached through it).
pub fn custom_resource_path(
    group: &str,
    version: &str,
    plural: &str,
    namespace: Option<&str>,
    name: Option<&str>,
) -> Result<String, ClusterError> {
    if !group.contains('.') || ![group, version, plural].into_iter().all(is_crd_part) {
        return Err(ClusterError::Request(format!(
            "Not a custom resource: {group}/{version} {plural}"
        )));
    }
    let mut parts = vec![format!("/apis/{group}/{version}")];
    if let Some(ns) = namespace.filter(|n| !n.is_empty()) {
        parts.push("namespaces".into());
        parts.push(encode(ns));
    }
    parts.push(plural.into());
    if let Some(n) = name.filter(|n| !n.is_empty()) {
        parts.push(encode(n));
    }
    Ok(parts.join("/"))
}

impl Clusters {
    /// Every object of a kind, in a namespace or in all of them; a cluster-wide
    /// kind ignores the namespace.
    pub async fn list_kind(
        &self,
        context: &str,
        kind: &str,
        namespace: Option<&str>,
        selector: Option<&str>,
    ) -> Result<Value, ClusterError> {
        let scope = if is_cluster_wide(kind) {
            None
        } else {
            namespace
        };
        let path = kind_path(kind, scope, None)
            .ok_or_else(|| ClusterError::Request(format!("Unsupported resource kind: {kind}")))?;
        self.list(context, &path, kind, selector).await
    }

    /// The objects of several kinds, listed at the same time, in one document.
    pub async fn list_kinds(
        &self,
        context: &str,
        kinds: &[&str],
        namespace: Option<&str>,
    ) -> Result<Value, ClusterError> {
        for kind in kinds {
            if !WORKLOAD_KINDS.contains(kind) {
                return Err(ClusterError::Request(format!(
                    "Unsupported workload kind: {kind}"
                )));
            }
        }
        let documents = futures_util::future::try_join_all(
            kinds
                .iter()
                .map(|kind| self.list_kind(context, kind, namespace, None)),
        )
        .await?;
        let items: Vec<Value> = documents
            .into_iter()
            .flat_map(|mut d| match d["items"].take() {
                Value::Array(items) => items,
                _ => Vec::new(),
            })
            .collect();
        Ok(serde_json::json!({ "items": items }))
    }

    /// The list document of a kind a resource list shows.
    pub async fn resources(
        &self,
        context: &str,
        kind: &str,
        namespace: Option<&str>,
    ) -> Result<Value, ClusterError> {
        if !LISTED_KINDS.contains(&kind) {
            return Err(ClusterError::Request(format!(
                "Unsupported resource kind: {kind}"
            )));
        }
        self.list_kind(context, kind, namespace, None).await
    }

    /// One object, as the cluster gives it; a Secret has its values hidden.
    pub async fn resource_details(
        &self,
        context: &str,
        kind: &str,
        namespace: &str,
        name: &str,
    ) -> Result<Value, ClusterError> {
        let path = kind_path(kind, Some(namespace), Some(name))
            .ok_or_else(|| ClusterError::Request(format!("Unsupported resource kind: {kind}")))?;
        let text = self.fetch(context, &path, &[]).await?;
        let document: Value = serde_json::from_str(&text).map_err(|_| {
            ClusterError::Request("The cluster returned an unexpected response".into())
        })?;
        if !document.is_object() {
            return Err(ClusterError::Request(
                "The cluster returned an unexpected JSON document".into(),
            ));
        }
        Ok(if kind == "Secret" {
            redact_secret(document)
        } else {
            document
        })
    }

    /// The list document of a custom resource, as the cluster gives it.
    pub async fn custom_resources(
        &self,
        context: &str,
        group: &str,
        version: &str,
        plural: &str,
        namespace: Option<&str>,
    ) -> Result<Value, ClusterError> {
        let path = custom_resource_path(group, version, plural, namespace, None)?;
        let text = self.fetch(context, &path, &[]).await?;
        serde_json::from_str(&text).map_err(|_| {
            ClusterError::Request("The cluster returned an unexpected response".into())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::tests::{clusters, server};
    use serde_json::json;
    use std::sync::Arc;
    use std::sync::atomic::AtomicUsize;

    #[test]
    fn kinds_have_their_api_group() {
        assert_eq!(plural_of("Deployment"), Some("deployments"));
        assert_eq!(
            kind_path("Deployment", Some("ns"), None).unwrap(),
            "/apis/apps/v1/namespaces/ns/deployments"
        );
        assert_eq!(
            kind_path("Node", None, Some("n1")).unwrap(),
            "/api/v1/nodes/n1"
        );
        assert_eq!(kind_path("Nope", None, None), None);
        assert!(is_cluster_wide("PriorityClass") && !is_cluster_wide("Service"));
    }

    #[test]
    fn every_listed_and_workload_kind_is_known() {
        for kind in LISTED_KINDS.iter().chain(WORKLOAD_KINDS.iter()) {
            assert!(entry(kind).is_some(), "{kind}");
        }
    }

    #[test]
    fn a_secret_keeps_its_keys_and_loses_its_values() {
        let secret = json!({
            "data": {"password": "c2VjcmV0"},
            "stringData": {"token": "abc"},
            "metadata": {"name": "s", "annotations": {LAST_APPLIED: "{\"data\":\"x\"}", "keep": "1"}}
        });
        let hidden = redact_secret(secret);
        assert_eq!(hidden["data"], json!({"password": REDACTED}));
        assert_eq!(hidden["stringData"], json!({"token": REDACTED}));
        assert_eq!(hidden["metadata"]["annotations"], json!({"keep": "1"}));
    }

    #[test]
    fn custom_resources_need_a_dotted_group_and_clean_parts() {
        assert_eq!(
            custom_resource_path(
                "cert-manager.io",
                "v1",
                "certificates",
                Some("ns"),
                Some("c")
            )
            .unwrap(),
            "/apis/cert-manager.io/v1/namespaces/ns/certificates/c"
        );
        for (g, v, p) in [
            ("apps", "v1", "deployments"),
            ("a.io", "v1", "../secrets"),
            ("a.io", "V1", "x"),
            ("a.io", "v1", "-x"),
            ("a.io", "v1", ""),
        ] {
            assert!(
                custom_resource_path(g, v, p, None, None).is_err(),
                "{g} {v} {p}"
            );
        }
    }

    #[tokio::test]
    async fn the_details_of_a_secret_come_redacted() {
        let body = r#"{"kind":"Secret","data":{"k":"dg=="}}"#;
        let (url, _) = server(vec![(200, body)]).await;
        let c = clusters(url, Arc::new(AtomicUsize::new(0)));
        let doc = c.resource_details("c", "Secret", "ns", "s").await.unwrap();
        assert_eq!(doc["data"], json!({"k": REDACTED}));
    }

    #[tokio::test]
    async fn an_unknown_kind_is_refused_before_asking_the_cluster() {
        let (url, hits) = server(vec![(200, "{}")]).await;
        let c = clusters(url, Arc::new(AtomicUsize::new(0)));
        let error = c
            .resource_details("c", "Nope", "ns", "x")
            .await
            .unwrap_err();
        assert_eq!(
            error,
            ClusterError::Request("Unsupported resource kind: Nope".into())
        );
        assert_eq!(hits.load(std::sync::atomic::Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn several_kinds_come_in_one_document() {
        let (url, _) = server(vec![(200, r#"{"items":[{"metadata":{"name":"a"}}]}"#)]).await;
        let c = clusters(url, Arc::new(AtomicUsize::new(0)));
        let doc = c
            .list_kinds("c", &["Deployment", "StatefulSet"], None)
            .await
            .unwrap();
        let kinds: Vec<&str> = doc["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|i| i["kind"].as_str().unwrap())
            .collect();
        assert_eq!(kinds, ["Deployment", "StatefulSet"]);
    }

    #[tokio::test]
    async fn a_resource_list_refuses_a_workload_kind() {
        let (url, _) = server(vec![(200, "{}")]).await;
        let c = clusters(url, Arc::new(AtomicUsize::new(0)));
        assert!(c.resources("c", "Deployment", None).await.is_err());
        assert!(c.resources("c", "Service", None).await.is_ok());
    }

    #[test]
    fn the_kinds_known_are_the_ones_of_the_python_app() {
        let mut kinds = known_kinds();
        kinds.sort_unstable();
        // `sorted(cli_cluster._kinds().values())` of the Python app
        let expected = [
            "ConfigMap",
            "CronJob",
            "DaemonSet",
            "Deployment",
            "EndpointSlice",
            "Endpoints",
            "Event",
            "HorizontalPodAutoscaler",
            "Ingress",
            "IngressClass",
            "Job",
            "Lease",
            "LimitRange",
            "MutatingWebhookConfiguration",
            "Namespace",
            "NetworkPolicy",
            "Node",
            "Pod",
            "PodDisruptionBudget",
            "PriorityClass",
            "ReplicaSet",
            "ReplicationController",
            "ResourceQuota",
            "RuntimeClass",
            "Secret",
            "Service",
            "StatefulSet",
            "ValidatingWebhookConfiguration",
        ];
        assert_eq!(kinds, expected);
    }
}
