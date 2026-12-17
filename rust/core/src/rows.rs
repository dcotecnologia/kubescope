//! The rows of the resource lists, ported from `kubescope.cluster`
//! (`_parse_resource` and the `_*_values` of each kind).

use chrono::{DateTime, Utc};
use serde_json::Value;

use crate::ClusterError;
use crate::client::Clusters;
use crate::overview::{item_age, items, text};
use crate::quantity::age_seconds;
use crate::resources::is_cluster_wide;

const NO_VALUE: &str = "—";
/// A long list of addresses shows its first ones and a count.
const LISTED_VALUES: usize = 3;

/// One row of a resource list.
#[derive(Debug, Clone, PartialEq)]
pub struct ClusterResource {
    /// Empty for the kinds that belong to the whole cluster.
    pub namespace: String,
    pub kind: String,
    pub name: String,
    /// What the kind shows between its name and its age.
    pub values: Vec<String>,
    pub age: String,
}

/// Python's idea of "has a value": not null, false, zero, empty text or empty
/// collection.
fn truthy(value: Option<&Value>) -> Option<&Value> {
    value.filter(|v| match v {
        Value::Null | Value::Bool(false) => false,
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
        Value::Bool(true) => true,
    })
}

/// The value as Python's `str` shows it.
fn plain(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Bool(true) => "True".into(),
        Value::Bool(false) => "False".into(),
        Value::Null => "None".into(),
        other => other.to_string(),
    }
}

/// The value, or a dash when there is none.
fn optional(value: Option<&Value>) -> String {
    value
        .filter(|v| !v.is_null())
        .map_or_else(|| NO_VALUE.into(), plain)
}

/// The text of a field, or a dash when it is empty.
fn or_dash(item: &Value, pointer: &str) -> String {
    truthy(item.pointer(pointer)).map_or_else(|| NO_VALUE.into(), plain)
}

fn array<'a>(item: &'a Value, pointer: &str) -> &'a [Value] {
    item.pointer(pointer)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

/// The first few values, then how many more there are.
fn listed(values: &[String]) -> String {
    if values.is_empty() {
        return NO_VALUE.into();
    }
    let shown = values
        .iter()
        .take(LISTED_VALUES)
        .cloned()
        .collect::<Vec<_>>()
        .join(", ");
    match values.len().saturating_sub(LISTED_VALUES) {
        0 => shown,
        hidden => format!("{shown} +{hidden} more"),
    }
}

fn protocol(port: &Value) -> String {
    truthy(port.get("protocol")).map_or_else(|| "TCP".into(), plain)
}

fn port_names(ports: &[Value]) -> Vec<String> {
    ports
        .iter()
        .filter(|p| p.get("port").is_some_and(|v| !v.is_null()))
        .map(|p| format!("{}/{}", plain(&p["port"]), protocol(p)))
        .collect()
}

fn load_balancer_addresses(item: &Value) -> Vec<String> {
    array(item, "/status/loadBalancer/ingress")
        .iter()
        .filter(|entry| truthy(Some(entry)).is_some())
        .filter_map(|e| truthy(e.get("hostname")).or_else(|| truthy(e.get("ip"))))
        .map(plain)
        .collect()
}

fn label_terms(selector: Option<&Value>) -> String {
    let Some(selector) = selector else {
        return "*".into();
    };
    let mut terms: Vec<String> = Vec::new();
    if let Some(labels) = selector.get("matchLabels").and_then(Value::as_object) {
        let mut pairs: Vec<(&String, &Value)> = labels.iter().collect();
        pairs.sort_by(|a, b| a.0.cmp(b.0));
        terms.extend(
            pairs
                .into_iter()
                .map(|(key, value)| format!("{key}={}", plain(value))),
        );
    }
    for expression in array(selector, "/matchExpressions") {
        let operator = expression
            .get("operator")
            .map_or_else(|| "none".into(), |o| plain(o).to_lowercase());
        terms.push(format!(
            "{} {operator}",
            expression.get("key").map_or_else(|| "None".into(), plain)
        ));
    }
    // an empty selector picks everything
    if terms.is_empty() {
        "*".into()
    } else {
        terms.join(",")
    }
}

fn reference(object: Option<&Value>, kind_field: &str) -> String {
    let field = |name: &str| object.and_then(|o| truthy(o.get(name))).map(plain);
    match (field(kind_field), field("name")) {
        (Some(kind), Some(name)) => format!("{kind}/{name}"),
        _ => NO_VALUE.into(),
    }
}

fn data_count(item: &Value) -> usize {
    let size = |key: &str| {
        item.get(key)
            .and_then(Value::as_object)
            .map_or(0, |o| o.len())
    };
    size("data") + size("binaryData")
}

fn service_values(item: &Value) -> Vec<String> {
    let service_type = truthy(item.pointer("/spec/type")).map_or_else(|| "ClusterIP".into(), plain);
    let mut external = load_balancer_addresses(item);
    external.extend(array(item, "/spec/externalIPs").iter().map(plain));
    if external.is_empty() && service_type == "LoadBalancer" {
        external.push("pending".into());
    }
    let ports: Vec<String> = array(item, "/spec/ports")
        .iter()
        .filter(|p| p.get("port").is_some_and(|v| !v.is_null()))
        .map(|p| match truthy(p.get("nodePort")) {
            Some(node) => format!("{}:{}/{}", plain(&p["port"]), plain(node), protocol(p)),
            None => format!("{}/{}", plain(&p["port"]), protocol(p)),
        })
        .collect();
    vec![
        service_type,
        or_dash(item, "/spec/clusterIP"),
        listed(&external),
        listed(&ports),
    ]
}

fn endpoints_values(item: &Value) -> Vec<String> {
    let mut addresses = Vec::new();
    for subset in array(item, "/subsets") {
        let ports: Vec<String> = array(subset, "/ports")
            .iter()
            .map(|p| p.get("port").map_or_else(|| "None".into(), plain))
            .collect();
        for address in array(subset, "/addresses") {
            let ip = address.get("ip").map_or_else(|| "None".into(), plain);
            if ports.is_empty() {
                addresses.push(ip);
            } else {
                addresses.extend(ports.iter().map(|port| format!("{ip}:{port}")));
            }
        }
    }
    vec![listed(&addresses)]
}

fn endpoint_slice_values(item: &Value) -> Vec<String> {
    let addresses: Vec<String> = array(item, "/endpoints")
        .iter()
        .filter_map(|e| array(e, "/addresses").first())
        .map(plain)
        .collect();
    vec![
        or_dash(item, "/addressType"),
        listed(&port_names(array(item, "/ports"))),
        listed(&addresses),
    ]
}

fn ingress_values(item: &Value) -> Vec<String> {
    let class = truthy(item.pointer("/spec/ingressClassName"))
        .or_else(|| truthy(item.pointer("/metadata/annotations/kubernetes.io~1ingress.class")))
        .map_or_else(|| NO_VALUE.into(), plain);
    let hosts: Vec<String> = array(item, "/spec/rules")
        .iter()
        .map(|r| truthy(r.get("host")).map_or_else(|| "*".into(), plain))
        .collect();
    let ports = if truthy(item.pointer("/spec/tls")).is_some() {
        "80, 443"
    } else {
        "80"
    };
    vec![
        class,
        listed(&hosts),
        listed(&load_balancer_addresses(item)),
        ports.into(),
    ]
}

fn ingress_class_values(item: &Value) -> Vec<String> {
    vec![
        or_dash(item, "/spec/controller"),
        reference(item.pointer("/spec/parameters"), "kind"),
    ]
}

fn network_policy_values(item: &Value) -> Vec<String> {
    let types = match truthy(item.pointer("/spec/policyTypes")).and_then(Value::as_array) {
        Some(types) => types.iter().map(plain).collect::<Vec<_>>().join(", "),
        None if truthy(item.pointer("/spec/egress")).is_some() => "Ingress, Egress".into(),
        None => "Ingress".into(),
    };
    vec![label_terms(item.pointer("/spec/podSelector")), types]
}

fn resource_quota_values(item: &Value) -> Vec<String> {
    let hard = truthy(item.pointer("/status/hard")).or_else(|| truthy(item.pointer("/spec/hard")));
    let used = item.pointer("/status/used");
    let quantities: Vec<String> = hard
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .map(|(name, limit)| {
            let spent = used
                .and_then(|u| u.get(name))
                .map_or_else(|| "0".into(), plain);
            format!("{name}: {spent}/{}", plain(limit))
        })
        .collect();
    vec![listed(&quantities)]
}

fn limit_range_values(item: &Value) -> Vec<String> {
    let types: Vec<String> = array(item, "/spec/limits")
        .iter()
        .filter_map(|l| truthy(l.get("type")))
        .map(plain)
        .collect();
    vec![listed(&types)]
}

fn autoscaler_values(item: &Value) -> Vec<String> {
    vec![
        reference(item.pointer("/spec/scaleTargetRef"), "kind"),
        truthy(item.pointer("/spec/minReplicas")).map_or_else(|| "1".into(), plain),
        optional(item.pointer("/spec/maxReplicas")),
        optional(item.pointer("/status/currentReplicas")),
    ]
}

/// The values a row of `kind` shows; `None` for a kind that has no list.
pub fn resource_values(kind: &str, item: &Value) -> Option<Vec<String>> {
    Some(match kind {
        "ConfigMap" => vec![data_count(item).to_string()],
        "Secret" => vec![or_dash(item, "/type"), data_count(item).to_string()],
        "ResourceQuota" => resource_quota_values(item),
        "LimitRange" => limit_range_values(item),
        "HorizontalPodAutoscaler" => autoscaler_values(item),
        "PodDisruptionBudget" => vec![
            optional(item.pointer("/spec/minAvailable")),
            optional(item.pointer("/spec/maxUnavailable")),
            optional(item.pointer("/status/disruptionsAllowed")),
        ],
        "PriorityClass" => vec![
            optional(item.get("value")),
            if truthy(item.get("globalDefault")).is_some() {
                "true"
            } else {
                "false"
            }
            .into(),
        ],
        "RuntimeClass" => vec![or_dash(item, "/handler")],
        "Lease" => vec![or_dash(item, "/spec/holderIdentity")],
        "Event" => vec![
            truthy(item.get("type")).map_or_else(|| "Normal".into(), plain),
            or_dash(item, "/reason"),
            format!(
                "{}/{}",
                truthy(item.pointer("/involvedObject/kind")).map_or_else(|| "?".into(), plain),
                truthy(item.pointer("/involvedObject/name")).map_or_else(|| "?".into(), plain)
            ),
            or_dash(item, "/message"),
            truthy(item.get("count"))
                .or_else(|| truthy(item.pointer("/series/count")))
                .map_or_else(|| "1".into(), plain),
        ],
        "MutatingWebhookConfiguration" | "ValidatingWebhookConfiguration" => {
            vec![array(item, "/webhooks").len().to_string()]
        }
        "Service" => service_values(item),
        "EndpointSlice" => endpoint_slice_values(item),
        "Endpoints" => endpoints_values(item),
        "Ingress" => ingress_values(item),
        "IngressClass" => ingress_class_values(item),
        "NetworkPolicy" => network_policy_values(item),
        _ => return None,
    })
}

/// A row of a resource list; `None` without a name or for a kind with no list.
pub fn parse_resource(kind: &str, item: &Value, now: DateTime<Utc>) -> Option<ClusterResource> {
    let name = text(item, "/metadata/name").filter(|n| !n.is_empty())?;
    let namespace = if is_cluster_wide(kind) {
        ""
    } else {
        text(item, "/metadata/namespace")
            .filter(|n| !n.is_empty())
            .unwrap_or("default")
    };
    Some(ClusterResource {
        namespace: namespace.into(),
        kind: kind.into(),
        name: name.into(),
        values: resource_values(kind, item)?,
        age: item_age(item, now),
    })
}

impl Clusters {
    /// The namespaces and the rows of a resource list: by namespace and name,
    /// or, for the events, the youngest first.
    pub async fn cluster_resources(
        &self,
        context: &str,
        namespace: Option<&str>,
        kind: &str,
    ) -> Result<(Vec<String>, Vec<ClusterResource>), ClusterError> {
        let (namespaces, document) = tokio::join!(
            self.namespace_names(context),
            self.resources(context, kind, namespace)
        );
        let (namespaces, document) = (namespaces?, document?);
        let now = Utc::now();
        let mut rows: Vec<ClusterResource> = items(Some(&document))
            .iter()
            .filter_map(|i| parse_resource(kind, i, now))
            .collect();
        if kind == "Event" {
            rows.sort_by(|a, b| {
                age_seconds(&a.age)
                    .total_cmp(&age_seconds(&b.age))
                    .then_with(|| (&a.namespace, &a.name).cmp(&(&b.namespace, &b.name)))
            });
        } else {
            rows.sort_by(|a, b| (&a.namespace, &a.name).cmp(&(&b.namespace, &b.name)));
        }
        Ok((namespaces, rows))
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

    fn values(kind: &str, item: Value) -> Vec<String> {
        resource_values(kind, &item).unwrap()
    }

    fn now() -> DateTime<Utc> {
        DateTime::parse_from_rfc3339("2026-12-17T12:00:00Z")
            .unwrap()
            .with_timezone(&Utc)
    }

    #[test]
    fn a_long_list_shows_its_first_values_and_a_count() {
        let many: Vec<String> = (1..=5).map(|n| n.to_string()).collect();
        assert_eq!(listed(&many), "1, 2, 3 +2 more");
        assert_eq!(listed(&many[..3]), "1, 2, 3");
        assert_eq!(listed(&[]), "—");
    }

    #[test]
    fn a_service_shows_its_type_address_external_and_ports() {
        let service = json!({"spec": {"type": "LoadBalancer", "clusterIP": "10.0.0.1",
            "ports": [{"port": 80, "nodePort": 30080}, {"port": 53, "protocol": "UDP"}, {"name": "no-port"}]}});
        assert_eq!(
            values("Service", service),
            [
                "LoadBalancer",
                "10.0.0.1",
                "pending",
                "80:30080/TCP, 53/UDP"
            ]
        );
        let with_lb = json!({"spec": {"externalIPs": ["1.1.1.1"]}, "status": {"loadBalancer": {"ingress": [{"hostname": "lb.example"}, {"ip": "2.2.2.2"}, {}]}}});
        assert_eq!(
            values("Service", with_lb),
            ["ClusterIP", "—", "lb.example, 2.2.2.2, 1.1.1.1", "—"]
        );
    }

    #[test]
    fn endpoints_pair_each_address_with_each_port() {
        let item = json!({"subsets": [{"addresses": [{"ip": "10.0.0.1"}, {"ip": "10.0.0.2"}], "ports": [{"port": 80}, {"port": 443}]},
                                       {"addresses": [{"ip": "10.0.0.3"}]}]});
        assert_eq!(
            values("Endpoints", item),
            ["10.0.0.1:80, 10.0.0.1:443, 10.0.0.2:80 +2 more"]
        );
        let slice = json!({"addressType": "IPv4", "ports": [{"port": 80}], "endpoints": [{"addresses": ["10.0.0.1", "10.0.0.9"]}, {"addresses": []}]});
        assert_eq!(
            values("EndpointSlice", slice),
            ["IPv4", "80/TCP", "10.0.0.1"]
        );
    }

    #[test]
    fn an_ingress_takes_its_class_from_the_field_or_the_annotation() {
        let by_field = json!({"spec": {"ingressClassName": "nginx", "rules": [{"host": "a.io"}, {}], "tls": [{}]}});
        assert_eq!(
            values("Ingress", by_field),
            ["nginx", "a.io, *", "—", "80, 443"]
        );
        let by_annotation = json!({"metadata": {"annotations": {"kubernetes.io/ingress.class": "alb"}}, "spec": {}});
        assert_eq!(values("Ingress", by_annotation), ["alb", "—", "—", "80"]);
    }

    #[test]
    fn ingress_classes_network_policies_and_selectors() {
        let class = json!({"spec": {"controller": "k8s.io/ingress-nginx", "parameters": {"kind": "Cfg", "name": "x"}}});
        assert_eq!(
            values("IngressClass", class),
            ["k8s.io/ingress-nginx", "Cfg/x"]
        );
        assert_eq!(
            values(
                "IngressClass",
                json!({"spec": {"parameters": {"kind": "Cfg"}}})
            ),
            ["—", "—"]
        );
        let policy = json!({"spec": {"podSelector": {"matchLabels": {"b": "2", "a": "1"}, "matchExpressions": [{"key": "tier", "operator": "In"}]}, "egress": [{}]}});
        assert_eq!(
            values("NetworkPolicy", policy),
            ["a=1,b=2,tier in", "Ingress, Egress"]
        );
        assert_eq!(
            values(
                "NetworkPolicy",
                json!({"spec": {"podSelector": {}, "policyTypes": ["Egress"]}})
            ),
            ["*", "Egress"]
        );
    }

    #[test]
    fn configuration_kinds_count_their_data() {
        assert_eq!(
            values(
                "ConfigMap",
                json!({"data": {"a": "1"}, "binaryData": {"b": "x", "c": "y"}})
            ),
            ["3"]
        );
        assert_eq!(
            values("Secret", json!({"type": "Opaque", "data": {"k": "v"}})),
            ["Opaque", "1"]
        );
        assert_eq!(values("Secret", json!({})), ["—", "0"]);
    }

    #[test]
    fn quotas_ranges_autoscalers_and_budgets() {
        let quota = json!({"status": {"hard": {"pods": "10", "cpu": 4}, "used": {"pods": "3"}}});
        assert_eq!(values("ResourceQuota", quota), ["pods: 3/10, cpu: 0/4"]);
        assert_eq!(
            values("ResourceQuota", json!({"spec": {"hard": {"pods": "5"}}})),
            ["pods: 0/5"]
        );
        assert_eq!(
            values(
                "LimitRange",
                json!({"spec": {"limits": [{"type": "Container"}, {}, {"type": "Pod"}]}})
            ),
            ["Container, Pod"]
        );
        let hpa = json!({"spec": {"scaleTargetRef": {"kind": "Deployment", "name": "web"}, "maxReplicas": 5}, "status": {"currentReplicas": 2}});
        assert_eq!(
            values("HorizontalPodAutoscaler", hpa),
            ["Deployment/web", "1", "5", "2"]
        );
        assert_eq!(
            values(
                "PodDisruptionBudget",
                json!({"spec": {"minAvailable": "50%"}, "status": {"disruptionsAllowed": 0}})
            ),
            ["50%", "—", "0"]
        );
    }

    #[test]
    fn small_kinds() {
        assert_eq!(
            values(
                "PriorityClass",
                json!({"value": 1000, "globalDefault": true})
            ),
            ["1000", "true"]
        );
        assert_eq!(values("PriorityClass", json!({})), ["—", "false"]);
        assert_eq!(values("RuntimeClass", json!({"handler": "runc"})), ["runc"]);
        assert_eq!(
            values("Lease", json!({"spec": {"holderIdentity": "node-1"}})),
            ["node-1"]
        );
        assert_eq!(
            values(
                "MutatingWebhookConfiguration",
                json!({"webhooks": [{}, {}]})
            ),
            ["2"]
        );
        assert_eq!(values("ValidatingWebhookConfiguration", json!({})), ["0"]);
        let event = json!({"reason": "BackOff", "involvedObject": {"kind": "Pod", "name": "p"}, "message": "restarting", "series": {"count": 4}});
        assert_eq!(
            values("Event", event),
            ["Normal", "BackOff", "Pod/p", "restarting", "4"]
        );
        assert_eq!(values("Event", json!({})), ["Normal", "—", "?/?", "—", "1"]);
    }

    #[test]
    fn a_row_has_its_namespace_and_age_and_cluster_wide_kinds_have_none() {
        let item = json!({"metadata": {"name": "x", "namespace": "ns", "creationTimestamp": "2026-12-17T10:00:00Z"}, "handler": "h"});
        let row = parse_resource("RuntimeClass", &item, now()).unwrap();
        assert_eq!((row.namespace.as_str(), row.age.as_str()), ("", "2h"));
        let row = parse_resource("ConfigMap", &json!({"metadata": {"name": "x"}}), now()).unwrap();
        assert_eq!(
            (row.namespace.as_str(), row.age.as_str()),
            ("default", "unknown")
        );
        assert_eq!(
            parse_resource("ConfigMap", &json!({"metadata": {}}), now()),
            None
        );
        assert_eq!(
            parse_resource("Pod", &json!({"metadata": {"name": "x"}}), now()),
            None
        );
    }

    #[tokio::test]
    async fn events_list_the_youngest_first_and_the_rest_by_namespace_and_name() {
        let events = r#"{"items":[
          {"metadata":{"name":"old","namespace":"a","creationTimestamp":"2020-01-01T00:00:00Z"}},
          {"metadata":{"name":"new","namespace":"z","creationTimestamp":"2099-01-01T00:00:00Z"}},
          {"metadata":{"name":"none","namespace":"a"}}]}"#;
        let maps = r#"{"items":[{"metadata":{"name":"b","namespace":"z"}},{"metadata":{"name":"a","namespace":"z"}},{"metadata":{"name":"c","namespace":"a"}}]}"#;
        let (url, _) = server(vec![
            ("/events", 200, events),
            ("/configmaps", 200, maps),
            (
                "/api/v1/namespaces",
                200,
                r#"{"items":[{"metadata":{"name":"a"}}]}"#,
            ),
        ])
        .await;
        let c = clusters(url, Arc::new(AtomicUsize::new(0)));
        let (namespaces, rows) = c.cluster_resources("c", None, "Event").await.unwrap();
        assert_eq!(namespaces, ["a"]);
        assert_eq!(
            rows.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(),
            ["new", "old", "none"]
        );
        let (_, rows) = c.cluster_resources("c", None, "ConfigMap").await.unwrap();
        assert_eq!(
            rows.iter()
                .map(|r| format!("{}/{}", r.namespace, r.name))
                .collect::<Vec<_>>(),
            ["a/c", "z/a", "z/b"]
        );
        assert!(c.cluster_resources("c", None, "Deployment").await.is_err());
    }
}
