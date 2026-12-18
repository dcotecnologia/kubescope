//! The title and the subtitle at the top of each page of the main window.

/// Asks for the translation of a text of the window.
pub type Translate<'a> = &'a dyn Fn(&str) -> String;

/// The lists of resources, by the object name of the menu button that opens them and the
/// name the title gives them.
const LISTS: [(&str, &str); 27] = [
    ("navPods", "Pods"),
    ("navDeployments", "Deployments"),
    ("navStatefulSets", "StatefulSets"),
    ("navDaemonSets", "DaemonSets"),
    ("navReplicaSets", "ReplicaSets"),
    ("navReplicationControllers", "ReplicationControllers"),
    ("navJobs", "Jobs"),
    ("navCronJobs", "CronJobs"),
    ("navServices", "Services"),
    ("navEndpointSlices", "Endpoint Slices"),
    ("navEndpoints", "Endpoints"),
    ("navIngresses", "Ingresses"),
    ("navIngressClasses", "Ingress Classes"),
    ("navNetworkPolicies", "Network Policies"),
    ("navConfigMaps", "Config Maps"),
    ("navSecrets", "Secrets"),
    ("navResourceQuotas", "Resource Quotas"),
    ("navLimitRanges", "Limit Ranges"),
    ("navHorizontalPodAutoscalers", "Horizontal Pod Autoscalers"),
    ("navPodDisruptionBudgets", "Pod Disruption Budgets"),
    ("navPriorityClasses", "Priority Classes"),
    ("navRuntimeClasses", "Runtime Classes"),
    ("navEvents", "Events"),
    ("navLeases", "Leases"),
    ("navMutatingWebhooks", "Mutating Webhook Configurations"),
    ("navValidatingWebhooks", "Validating Webhook Configurations"),
    ("navNodeGroups", "Node Groups"),
];

/// The name the title gives the list a menu button opens.
pub fn list_name(button: &str) -> Option<&'static str> {
    LISTS
        .iter()
        .find(|(name, _)| *name == button)
        .map(|(_, title)| *title)
}

/// The title and the subtitle of the page the stack shows. `button` is the menu button that
/// opened it, `monitoring` the name of the Monitoring section and `workloads` the name of
/// the Workloads entry, as the menu spells them.
pub fn titles(
    page: i32,
    button: &str,
    monitoring: &str,
    workloads: &str,
    tr: Translate,
) -> (String, String) {
    match page {
        0 => (
            format!("{monitoring}: {}", tr("Overview")),
            tr("Cluster resources and capacity"),
        ),
        2 => (tr("Settings"), tr("Preferences and context names")),
        3 => (
            tr("Details"),
            tr("Resource details and Pod logs, one tab each"),
        ),
        4 => (
            format!("{workloads}: {}", tr("Overview")),
            tr("Health of every workload kind and the latest events"),
        ),
        5 => (
            format!("{monitoring}: {}", tr("Port forwards")),
            tr("The forwards started from KubeScope"),
        ),
        _ => {
            let name = LISTS
                .iter()
                .find(|(object, _)| *object == button)
                .map_or(button, |(_, name)| *name);
            let title = tr(name);
            let subtitle = tr(&format!("{name} of the cluster"));
            (title, subtitle)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn same(text: &str) -> String {
        text.to_string()
    }

    #[test]
    fn the_overview_is_named_after_the_section() {
        assert_eq!(
            titles(0, "navOverview", "Monitoring", "Workloads", &same),
            (
                "Monitoring: Overview".to_string(),
                "Cluster resources and capacity".to_string()
            )
        );
    }

    #[test]
    fn a_list_is_named_after_its_resource() {
        assert_eq!(
            titles(
                1,
                "navPodDisruptionBudgets",
                "Monitoring",
                "Workloads",
                &same
            ),
            (
                "Pod Disruption Budgets".to_string(),
                "Pod Disruption Budgets of the cluster".to_string()
            )
        );
    }

    #[test]
    fn the_workloads_overview_and_the_forwards_have_their_own() {
        assert_eq!(
            titles(4, "navWorkloadsOverview", "Monitoring", "Workloads", &same).0,
            "Workloads: Overview"
        );
        assert_eq!(
            titles(5, "navForwards", "Monitoring", "Workloads", &same).0,
            "Monitoring: Port forwards"
        );
    }

    #[test]
    fn every_list_button_has_a_title() {
        for (button, name) in LISTS {
            assert_eq!(titles(1, button, "M", "W", &same).0, name);
        }
    }
}
