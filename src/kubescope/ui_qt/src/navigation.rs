//! How the side menu moves around the main window: which page each button opens and which
//! buttons only fold a section.
//!
//! The pages of the stack, in order: the overview, the list of a resource, the settings, the
//! viewer (details and logs), the workloads overview and the port forwards.

use std::collections::BTreeSet;

pub const OVERVIEW: i32 = 0;
pub const LIST: i32 = 1;
pub const SETTINGS: i32 = 2;
pub const WORKLOADS_OVERVIEW: i32 = 4;
pub const FORWARDS: i32 = 5;

/// The buttons that open a page other than the list of a resource.
const OTHER_PAGES: [(&str, i32); 4] = [
    ("navOverview", OVERVIEW),
    ("settingsButton", SETTINGS),
    ("navWorkloadsOverview", WORKLOADS_OVERVIEW),
    ("navForwards", FORWARDS),
];

/// The buttons that fold a section of the menu, with the frame they fold.
pub const SECTIONS: [(&str, &str); 3] = [
    ("navWorkloads", "workloadsSubmenu"),
    ("navNetwork", "networkSubmenu"),
    ("navConfig", "configSubmenu"),
];

/// The buttons of the menu that open the list of a resource (everything that is neither
/// a section nor one of the other pages).
const VIEWS: [&str; 27] = [
    "navEvents",
    "navNodeGroups",
    "navPods",
    "navDeployments",
    "navStatefulSets",
    "navDaemonSets",
    "navReplicaSets",
    "navReplicationControllers",
    "navJobs",
    "navCronJobs",
    "navServices",
    "navEndpoints",
    "navEndpointSlices",
    "navIngresses",
    "navIngressClasses",
    "navNetworkPolicies",
    "navConfigMaps",
    "navSecrets",
    "navResourceQuotas",
    "navLimitRanges",
    "navHorizontalPodAutoscalers",
    "navPodDisruptionBudgets",
    "navPriorityClasses",
    "navRuntimeClasses",
    "navLeases",
    "navMutatingWebhooks",
    "navValidatingWebhooks",
];

/// Every button that opens a page, with the page.
pub fn pages() -> Vec<(&'static str, i32)> {
    let seen: BTreeSet<&str> = VIEWS.into_iter().collect();
    OTHER_PAGES
        .into_iter()
        .chain(seen.into_iter().map(|name| (name, LIST)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_button_opens_one_page() {
        let all = pages();
        let names: BTreeSet<&str> = all.iter().map(|(name, _)| *name).collect();
        assert_eq!(names.len(), all.len());
        assert!(all.contains(&("navPods", LIST)));
        assert!(all.contains(&("navForwards", FORWARDS)));
        assert!(all.contains(&("settingsButton", SETTINGS)));
    }

    #[test]
    fn a_section_button_opens_no_page() {
        let all = pages();
        for (section, _) in SECTIONS {
            assert!(all.iter().all(|(name, _)| *name != section));
        }
    }
}
