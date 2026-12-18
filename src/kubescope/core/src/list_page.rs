//! The resource lists of the main window: a table with the rows of one kind of the cluster.
//!
//! The page talks to the window through `Table`, so what it does can be tested without Qt.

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

/// The kind of resource the menu button lists, when the list reads a generic one.
pub fn kind_of(button: &str) -> Option<&'static str> {
    KINDS
        .iter()
        .find(|(name, _, _)| *name == button)
        .map(|(_, kind, _)| *kind)
}

/// The headers of a list: the name, what the kind shows, the age.
pub fn headers(kind: &str, translate: &dyn Fn(&str) -> String) -> Vec<String> {
    let middle = KINDS
        .iter()
        .find(|(_, known, _)| *known == kind)
        .map_or(&[][..], |(_, _, headers)| *headers);
    std::iter::once("NAME")
        .chain(middle.iter().copied())
        .chain(std::iter::once("AGE"))
        .map(translate)
        .collect()
}

/// What the page needs from the window.
pub trait Table {
    fn set_headers(&self, name: &str, labels: &[String]) -> bool;
    fn set_table(&self, name: &str, cells: &[String], columns: i32) -> bool;
    fn set_loading(&self, name: &str, loading: bool) -> bool;
    fn set_text(&self, name: &str, text: &str) -> bool;
    fn set_visible(&self, name: &str, visible: bool) -> bool;
    fn set_empty_message(&self, name: &str, message: &str) -> bool;
}

impl Table for kubescope_ui::MainWindow {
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

    fn set_visible(&self, name: &str, visible: bool) -> bool {
        kubescope_ui::MainWindow::set_visible(self, name, visible)
    }

    fn set_empty_message(&self, name: &str, message: &str) -> bool {
        kubescope_ui::MainWindow::set_empty_message(self, name, message)
    }
}

/// A list that starts to load: its columns, no row, and the bars where the rows will be.
pub fn show_loading(table: &dyn Table, kind: &str, translate: &dyn Fn(&str) -> String) {
    let labels = headers(kind, translate);
    table.set_headers(TABLE, &labels);
    table.set_table(TABLE, &[], i32::try_from(labels.len()).unwrap_or(1));
    table.set_empty_message(TABLE, "");
    table.set_loading(TABLE, true);
    table.set_text("summaryLabel", "");
    // a resource of these lists has its details only: no Pods, no Logs
    table.set_visible("podsButton", false);
    table.set_visible("logsButton", false);
}

/// The rows of the list, or a line that says why there is none.
pub fn show_rows(
    table: &dyn Table,
    kind: &str,
    name: &str,
    rows: &[ClusterResource],
    translate: &dyn Fn(&str) -> String,
) {
    let labels = headers(kind, translate);
    let columns = labels.len();
    let mut cells = Vec::with_capacity(rows.len() * columns);
    for row in rows {
        cells.push(row.name.clone());
        let mut values = row.values.clone();
        values.resize(columns - 2, String::new());
        cells.extend(values);
        cells.push(row.age.clone());
    }
    table.set_loading(TABLE, false);
    table.set_text("summaryLabel", &format!("{0} of {0} {name}", rows.len()));
    table.set_headers(TABLE, &labels);
    table.set_table(TABLE, &cells, i32::try_from(columns).unwrap_or(1));
    table.set_empty_message(
        TABLE,
        &if rows.is_empty() {
            translate("Nothing to show here")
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
        assert_eq!(headers("Secret", &same), ["NAME", "TYPE", "DATA", "AGE"]);
        for (button, kind, _) in KINDS {
            assert_eq!(kind_of(button), Some(kind));
        }
    }

    #[test]
    fn a_list_that_loads_shows_bars_and_no_row() {
        let table = Fake::default();
        show_loading(&table, "ConfigMap", &same);
        assert_eq!(*table.labels.borrow(), ["NAME", "DATA", "AGE"]);
        assert!(*table.loading.borrow());
        assert!(table.cells.borrow().is_empty());
    }

    #[test]
    fn the_rows_fill_the_table_and_the_bars_go_away() {
        let table = Fake::default();
        show_loading(&table, "ConfigMap", &same);
        show_rows(
            &table,
            "ConfigMap",
            "Config Maps",
            &[row("app", &["2"])],
            &same,
        );
        assert_eq!(*table.summary.borrow(), "1 of 1 Config Maps");
        assert!(!*table.loading.borrow());
        assert_eq!(*table.cells.borrow(), ["app", "2", "3d"]);
        assert_eq!(*table.message.borrow(), "");
    }

    #[test]
    fn a_list_without_rows_says_so() {
        let table = Fake::default();
        show_rows(&table, "ConfigMap", "Config Maps", &[], &same);
        assert_eq!(*table.message.borrow(), "Nothing to show here");
        show_error(&table, "Cluster unreachable");
        assert_eq!(*table.message.borrow(), "Cluster unreachable");
    }
}
