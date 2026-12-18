//! The resource lists of the main window: a table with the rows of one kind of the cluster.
//!
//! The page talks to the window through `Table`, so what it does can be tested without Qt.

use crate::pods::{PodInfo, Workload};
use crate::rows::ClusterResource;

/// The table that holds every list.
pub const TABLE: &str = "workloadTable";

/// The lists that read a generic resource, by the menu button that opens them: the kind they
/// ask the cluster for, and the headers between the name and the age.
const KINDS: [(&str, &str, &[&str]); 18] = [
    (
        "navServices",
        "Service",
        &["TYPE", "CLUSTER IP", "EXTERNAL IP", "PORTS"],
    ),
    (
        "navEndpointSlices",
        "EndpointSlice",
        &["ADDRESS TYPE", "PORTS", "ENDPOINTS"],
    ),
    ("navEndpoints", "Endpoints", &["ENDPOINTS"]),
    (
        "navIngresses",
        "Ingress",
        &["CLASS", "HOSTS", "ADDRESS", "PORTS"],
    ),
    (
        "navIngressClasses",
        "IngressClass",
        &["CONTROLLER", "PARAMETERS"],
    ),
    (
        "navNetworkPolicies",
        "NetworkPolicy",
        &["POD SELECTOR", "POLICY TYPES"],
    ),
    ("navConfigMaps", "ConfigMap", &["DATA"]),
    ("navSecrets", "Secret", &["TYPE", "DATA"]),
    ("navResourceQuotas", "ResourceQuota", &["USAGE"]),
    ("navLimitRanges", "LimitRange", &["TYPES"]),
    (
        "navHorizontalPodAutoscalers",
        "HorizontalPodAutoscaler",
        &["REFERENCE", "MIN PODS", "MAX PODS", "REPLICAS"],
    ),
    (
        "navPodDisruptionBudgets",
        "PodDisruptionBudget",
        &["MIN AVAILABLE", "MAX UNAVAILABLE", "ALLOWED DISRUPTIONS"],
    ),
    (
        "navPriorityClasses",
        "PriorityClass",
        &["VALUE", "GLOBAL DEFAULT"],
    ),
    ("navRuntimeClasses", "RuntimeClass", &["HANDLER"]),
    (
        "navEvents",
        "Event",
        &["TYPE", "REASON", "OBJECT", "MESSAGE", "COUNT"],
    ),
    ("navLeases", "Lease", &["HOLDER"]),
    (
        "navMutatingWebhooks",
        "MutatingWebhookConfiguration",
        &["WEBHOOKS"],
    ),
    (
        "navValidatingWebhooks",
        "ValidatingWebhookConfiguration",
        &["WEBHOOKS"],
    ),
];

/// What a list reads from the cluster.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// The Pods, with their use of CPU and memory.
    Pods,
    /// The workloads of one kind (Deployment, Job...).
    Workloads(&'static str),
    /// The generic resources of one kind (Service, ConfigMap...).
    Resources(&'static str),
}

/// The workload lists, by the menu button that opens them.
const WORKLOADS: [(&str, &str); 7] = [
    ("navDeployments", "Deployment"),
    ("navStatefulSets", "StatefulSet"),
    ("navDaemonSets", "DaemonSet"),
    ("navReplicaSets", "ReplicaSet"),
    ("navReplicationControllers", "ReplicationController"),
    ("navJobs", "Job"),
    ("navCronJobs", "CronJob"),
];

/// What the list a menu button opens reads; None when the button opens no list yet.
pub fn source_of(button: &str) -> Option<Source> {
    if button == "navPods" {
        return Some(Source::Pods);
    }
    if let Some((_, kind)) = WORKLOADS.iter().find(|(name, _)| *name == button) {
        return Some(Source::Workloads(kind));
    }
    kind_of(button).map(Source::Resources)
}

/// The kind of resource the menu button lists, when the list reads a generic one.
pub fn kind_of(button: &str) -> Option<&'static str> {
    KINDS
        .iter()
        .find(|(name, _, _)| *name == button)
        .map(|(_, kind, _)| *kind)
}

/// The headers of a list: the name, what the kind shows, the age.
pub fn headers(source: Source, translate: &dyn Fn(&str) -> String) -> Vec<String> {
    let middle: &[&str] = match source {
        Source::Pods => &[
            "READY",
            "STATUS",
            "CPU",
            "MEMORY",
            "RESTARTS",
            "CONTROLLED BY",
            "NODE",
            "QOS",
        ],
        Source::Workloads("Job") => &["COMPLETIONS", "STATUS"],
        Source::Workloads("CronJob") => &["SCHEDULE", "STATUS"],
        Source::Workloads(_) => &["READY", "STATUS"],
        Source::Resources(kind) => KINDS
            .iter()
            .find(|(_, known, _)| *known == kind)
            .map_or(&[][..], |(_, _, headers)| *headers),
    };
    std::iter::once("NAME")
        .chain(middle.iter().copied())
        .chain(std::iter::once("AGE"))
        .map(translate)
        .collect()
}

/// The cells of the rows of a generic resource list: name, values, age.
pub fn resource_rows(rows: &[ClusterResource], columns: usize) -> Vec<Vec<String>> {
    rows.iter()
        .map(|row| {
            let mut values = row.values.clone();
            values.resize(columns.saturating_sub(2), String::new());
            std::iter::once(row.name.clone())
                .chain(values)
                .chain(std::iter::once(row.age.clone()))
                .collect()
        })
        .collect()
}

fn dash(text: Option<String>) -> String {
    text.unwrap_or_else(|| "—".into())
}

/// The cells of the Pods: name, containers up, phase, CPU, memory, restarts, owner, node, QoS, age.
pub fn pod_rows(pods: &[PodInfo]) -> Vec<Vec<String>> {
    pods.iter()
        .map(|pod| {
            vec![
                pod.name.clone(),
                format!("{}/{}", pod.ready, pod.total),
                pod.phase.clone(),
                dash(pod.cpu.map(|cores| format!("{:.0}m", cores * 1000.0))),
                dash(
                    pod.memory
                        .map(|bytes| format!("{:.0}Mi", bytes / 1_048_576.0)),
                ),
                pod.restarts.to_string(),
                dash(
                    pod.owner
                        .as_ref()
                        .map(|(kind, name)| format!("{kind}/{name}")),
                ),
                dash((!pod.node.is_empty()).then(|| pod.node.clone())),
                pod.qos.clone(),
                pod.age.clone(),
            ]
        })
        .collect()
}

/// The cells of the workloads: name, what is ready (or the schedule), status, age.
pub fn workload_rows(workloads: &[Workload]) -> Vec<Vec<String>> {
    workloads
        .iter()
        .map(|one| {
            let second = match (&one.schedule, &one.state) {
                (Some(schedule), _) => schedule.clone(),
                _ => format!("{}/{}", one.ready, one.desired),
            };
            vec![
                one.name.clone(),
                second,
                one.status().to_string(),
                one.age.clone(),
            ]
        })
        .collect()
}

/// The key a row carries, which a row that is opened reports: its kind, namespace and name.
pub fn row_key(kind: &str, namespace: &str, name: &str) -> String {
    format!("{kind}|{namespace}|{name}")
}

/// The kind, namespace and name a key holds.
pub fn parse_key(key: &str) -> Option<(&str, &str, &str)> {
    let mut parts = key.splitn(3, '|');
    match (parts.next(), parts.next(), parts.next()) {
        (Some(kind), Some(namespace), Some(name)) if !kind.is_empty() && !name.is_empty() => {
            Some((kind, namespace, name))
        }
        _ => None,
    }
}

/// The keys of the rows of a generic resource list.
pub fn resource_keys(rows: &[ClusterResource]) -> Vec<String> {
    rows.iter()
        .map(|row| row_key(&row.kind, &row.namespace, &row.name))
        .collect()
}

/// The keys of the Pods.
pub fn pod_keys(pods: &[PodInfo]) -> Vec<String> {
    pods.iter()
        .map(|pod| row_key("Pod", &pod.namespace, &pod.name))
        .collect()
}

/// The keys of the workloads.
pub fn workload_keys(workloads: &[Workload]) -> Vec<String> {
    workloads
        .iter()
        .map(|one| row_key(&one.kind, &one.namespace, &one.name))
        .collect()
}

/// What the page needs from the window.
pub trait Table {
    fn set_row_keys(&self, keys: &[String]);
    fn set_headers(&self, name: &str, labels: &[String]) -> bool;
    fn set_table(&self, name: &str, cells: &[String], columns: i32) -> bool;
    fn set_loading(&self, name: &str, loading: bool) -> bool;
    fn set_text(&self, name: &str, text: &str) -> bool;
    fn filter_table(&self, name: &str, words: &str) -> Option<usize>;
    fn table_rows(&self, name: &str) -> Option<usize>;
    fn set_visible(&self, name: &str, visible: bool) -> bool;
    fn set_empty_message(&self, name: &str, message: &str) -> bool;
}

impl Table for kubescope_ui::MainWindow {
    fn set_row_keys(&self, keys: &[String]) {
        kubescope_ui::MainWindow::set_row_keys(self, keys);
    }

    fn set_headers(&self, name: &str, labels: &[String]) -> bool {
        kubescope_ui::MainWindow::set_headers(self, name, labels)
    }

    fn set_table(&self, name: &str, cells: &[String], columns: i32) -> bool {
        kubescope_ui::MainWindow::set_table(self, name, cells, columns, -1, i32::MAX)
    }

    fn set_loading(&self, name: &str, loading: bool) -> bool {
        kubescope_ui::MainWindow::set_loading(self, name, loading)
    }

    fn set_text(&self, name: &str, text: &str) -> bool {
        kubescope_ui::MainWindow::set_text(self, name, text)
    }

    fn filter_table(&self, name: &str, words: &str) -> Option<usize> {
        kubescope_ui::MainWindow::filter_table(self, name, words)
    }

    fn table_rows(&self, name: &str) -> Option<usize> {
        kubescope_ui::MainWindow::table_rows(self, name)
    }

    fn set_visible(&self, name: &str, visible: bool) -> bool {
        kubescope_ui::MainWindow::set_visible(self, name, visible)
    }

    fn set_empty_message(&self, name: &str, message: &str) -> bool {
        kubescope_ui::MainWindow::set_empty_message(self, name, message)
    }
}

/// A list that starts to load: its columns, no row, and the bars where the rows will be.
pub fn show_loading(table: &dyn Table, source: Source, translate: &dyn Fn(&str) -> String) {
    let labels = headers(source, translate);
    table.set_headers(TABLE, &labels);
    table.set_table(TABLE, &[], i32::try_from(labels.len()).unwrap_or(1));
    table.set_empty_message(TABLE, "");
    table.set_loading(TABLE, true);
    table.set_text("summaryLabel", "");
    // a resource of the generic lists has its details only: no Pods, no Logs
    let generic = matches!(source, Source::Resources(_));
    table.set_visible("podsButton", !generic);
    table.set_visible("logsButton", !generic);
}

/// The rows of the list (one `Vec` of cells each, as many as the headers), or a line that says
/// why there is none.
pub fn show_rows(
    table: &dyn Table,
    source: Source,
    name: &str,
    rows: &[Vec<String>],
    keys: &[String],
    words: &str,
    translate: &dyn Fn(&str) -> String,
) {
    let labels = headers(source, translate);
    let columns = labels.len();
    let cells: Vec<String> = rows.iter().flatten().cloned().collect();
    table.set_loading(TABLE, false);
    table.set_text("summaryLabel", &format!("{0} of {0} {name}", rows.len()));
    table.set_headers(TABLE, &labels);
    table.set_row_keys(keys);
    table.set_table(TABLE, &cells, i32::try_from(columns).unwrap_or(1));
    table.set_empty_message(
        TABLE,
        &if rows.is_empty() {
            translate("Nothing to show here")
        } else {
            String::new()
        },
    );
    if !words.trim().is_empty() {
        filter(table, name, words, translate);
    }
}

/// Hides the rows that do not hold the words and says how many stay.
pub fn filter(table: &dyn Table, name: &str, words: &str, translate: &dyn Fn(&str) -> String) {
    let total = table.table_rows(TABLE).unwrap_or(0);
    let shown = table.filter_table(TABLE, words).unwrap_or(0);
    table.set_text("summaryLabel", &format!("{shown} of {total} {name}"));
    let empty = total > 0 && shown == 0;
    table.set_empty_message(
        TABLE,
        &if empty {
            translate("Nothing matches the filter")
        } else {
            String::new()
        },
    );
}

/// The list could not be read: no row, and the line says why.
pub fn show_error(table: &dyn Table, message: &str) {
    table.set_loading(TABLE, false);
    table.set_table(TABLE, &[], 1);
    table.set_empty_message(TABLE, message);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[derive(Default)]
    struct Fake {
        labels: RefCell<Vec<String>>,
        cells: RefCell<Vec<String>>,
        loading: RefCell<bool>,
        message: RefCell<String>,
        summary: RefCell<String>,
    }

    impl Table for Fake {
        fn set_row_keys(&self, _: &[String]) {}
        fn set_headers(&self, _: &str, labels: &[String]) -> bool {
            *self.labels.borrow_mut() = labels.to_vec();
            true
        }
        fn set_table(&self, _: &str, cells: &[String], _: i32) -> bool {
            *self.cells.borrow_mut() = cells.to_vec();
            true
        }
        fn set_loading(&self, _: &str, loading: bool) -> bool {
            *self.loading.borrow_mut() = loading;
            true
        }
        fn set_text(&self, _: &str, text: &str) -> bool {
            *self.summary.borrow_mut() = text.to_string();
            true
        }
        fn set_visible(&self, _: &str, _: bool) -> bool {
            true
        }
        fn filter_table(&self, _: &str, words: &str) -> Option<usize> {
            Some(usize::from(words == "app"))
        }
        fn table_rows(&self, _: &str) -> Option<usize> {
            Some(2)
        }
        fn set_empty_message(&self, _: &str, message: &str) -> bool {
            *self.message.borrow_mut() = message.to_string();
            true
        }
    }

    fn same(text: &str) -> String {
        text.to_string()
    }

    fn row(name: &str, values: &[&str]) -> ClusterResource {
        ClusterResource {
            namespace: "default".into(),
            kind: "ConfigMap".into(),
            name: name.into(),
            values: values.iter().map(|v| (*v).to_string()).collect(),
            age: "3d".into(),
        }
    }

    #[test]
    fn every_generic_button_has_its_kind_and_headers() {
        assert_eq!(kind_of("navSecrets"), Some("Secret"));
        assert_eq!(kind_of("navPods"), None);
        assert_eq!(
            headers(Source::Resources("Secret"), &same),
            ["NAME", "TYPE", "DATA", "AGE"]
        );
        assert_eq!(source_of("navPods"), Some(Source::Pods));
        assert_eq!(source_of("navJobs"), Some(Source::Workloads("Job")));
        assert_eq!(headers(Source::Workloads("CronJob"), &same)[1], "SCHEDULE");
        for (button, kind, _) in KINDS {
            assert_eq!(kind_of(button), Some(kind));
        }
    }

    #[test]
    fn a_list_that_loads_shows_bars_and_no_row() {
        let table = Fake::default();
        show_loading(&table, Source::Resources("ConfigMap"), &same);
        assert_eq!(*table.labels.borrow(), ["NAME", "DATA", "AGE"]);
        assert!(*table.loading.borrow());
        assert!(table.cells.borrow().is_empty());
    }

    #[test]
    fn the_rows_fill_the_table_and_the_bars_go_away() {
        let table = Fake::default();
        show_loading(&table, Source::Resources("ConfigMap"), &same);
        show_rows(
            &table,
            Source::Resources("ConfigMap"),
            "Config Maps",
            &resource_rows(&[row("app", &["2"])], 3),
            &[],
            "",
            &same,
        );
        assert_eq!(*table.summary.borrow(), "1 of 1 Config Maps");
        assert!(!*table.loading.borrow());
        assert_eq!(*table.cells.borrow(), ["app", "2", "3d"]);
        assert_eq!(*table.message.borrow(), "");
    }

    #[test]
    fn pods_and_workloads_become_cells() {
        let pod = PodInfo {
            namespace: "default".into(),
            name: "web-1".into(),
            phase: "Running".into(),
            ready: 1,
            total: 2,
            age: "5m".into(),
            containers: vec![],
            restarts: 3,
            cpu: Some(0.25),
            memory: Some(2_097_152.0),
            owner: Some(("ReplicaSet".into(), "web".into())),
            init_containers: vec![],
            container_states: vec![],
            node: String::new(),
            qos: "Burstable".into(),
        };
        let cells = pod_rows(&[pod]);
        assert_eq!(
            cells[0],
            [
                "web-1",
                "1/2",
                "Running",
                "250m",
                "2Mi",
                "3",
                "ReplicaSet/web",
                "—",
                "Burstable",
                "5m"
            ]
        );
        assert_eq!(cells[0].len(), headers(Source::Pods, &same).len());
        let workload = Workload {
            namespace: "default".into(),
            kind: "Deployment".into(),
            name: "web".into(),
            ready: 1,
            desired: 2,
            age: "1d".into(),
            state: None,
            schedule: None,
            node_selector: String::new(),
            containers: vec![],
            init_containers: vec![],
        };
        assert_eq!(
            workload_rows(&[workload])[0],
            ["web", "1/2", "Degraded", "1d"]
        );
    }

    #[test]
    fn the_filter_says_how_many_rows_stay() {
        let table = Fake::default();
        filter(&table, "Pods", "app", &same);
        assert_eq!(*table.summary.borrow(), "1 of 2 Pods");
        filter(&table, "Pods", "zzz", &same);
        assert_eq!(*table.summary.borrow(), "0 of 2 Pods");
        assert_eq!(*table.message.borrow(), "Nothing matches the filter");
    }

    #[test]
    fn a_key_names_the_row_it_belongs_to() {
        let key = row_key("Deployment", "shop", "api");
        assert_eq!(parse_key(&key), Some(("Deployment", "shop", "api")));
        assert_eq!(parse_key("Node||ip-10|x"), Some(("Node", "", "ip-10|x")));
        assert_eq!(parse_key("broken"), None);
        assert_eq!(resource_keys(&[row("app", &[])]), ["ConfigMap|default|app"]);
    }

    #[test]
    fn a_list_without_rows_says_so() {
        let table = Fake::default();
        show_rows(
            &table,
            Source::Resources("ConfigMap"),
            "Config Maps",
            &[],
            &[],
            "",
            &same,
        );
        assert_eq!(*table.message.borrow(), "Nothing to show here");
        show_error(&table, "Cluster unreachable");
        assert_eq!(*table.message.borrow(), "Cluster unreachable");
    }
}
