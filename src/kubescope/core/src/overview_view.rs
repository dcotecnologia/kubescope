//! What the Overview page shows for a cluster: the texts of its cards and the fill of its
//! bars, worked out apart from the widgets so they can be tested without a window.

use kubescope_sdk::models::format_bytes;

use crate::overview::ClusterOverview;

/// Asks for the translation of a text: the context (the page it is on) and the text.
pub type Translate<'a> = &'a dyn Fn(&str, &str) -> String;

/// The cards of the page: the name of the objects that make a card.
const COUNTS: [&str; 4] = ["namespaces", "deployments", "statefulsets", "daemonsets"];

impl ClusterOverview {
    pub fn nodes_ready(&self) -> usize {
        self.nodes.iter().filter(|node| node.ready).count()
    }

    pub fn cpu_allocatable(&self) -> f64 {
        self.nodes.iter().map(|node| node.cpu_allocatable).sum()
    }

    pub fn cpu_requests(&self) -> f64 {
        self.nodes.iter().map(|node| node.cpu_requests).sum()
    }

    /// `None` when the cluster has no metrics.
    pub fn cpu_usage(&self) -> Option<f64> {
        self.metrics_available
            .then(|| self.nodes.iter().filter_map(|node| node.cpu_usage).sum())
    }

    pub fn memory_allocatable(&self) -> f64 {
        self.nodes.iter().map(|node| node.memory_allocatable).sum()
    }

    pub fn memory_requests(&self) -> f64 {
        self.nodes.iter().map(|node| node.memory_requests).sum()
    }

    pub fn memory_usage(&self) -> Option<f64> {
        self.metrics_available
            .then(|| self.nodes.iter().filter_map(|node| node.memory_usage).sum())
    }

    pub fn pods_capacity(&self) -> u64 {
        self.nodes.iter().map(|node| node.pods_allocatable).sum()
    }
}

/// The fill of a bar: the percent and how full that is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fill {
    pub percent: i64,
    /// "high" from 90, "warn" from 75, else empty; the style sheet colors them.
    pub level: &'static str,
}

impl Fill {
    pub fn of(part: f64, whole: f64) -> Self {
        let ratio = if whole == 0.0 {
            0.0
        } else {
            part / whole * 100.0
        };
        let percent = (ratio.round_ties_even() as i64).clamp(0, 100);
        let level = if percent >= 90 {
            "high"
        } else if percent >= 75 {
            "warn"
        } else {
            ""
        };
        Self { percent, level }
    }
}

/// The texts and bars of the page, by the object name of the widget.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct OverviewView {
    pub texts: Vec<(String, String)>,
    pub bars: Vec<(String, Fill)>,
}

impl OverviewView {
    fn text(&mut self, widget: &str, text: impl Into<String>) {
        self.texts.push((widget.to_string(), text.into()));
    }

    /// The text of a widget, if the view sets one.
    pub fn text_of(&self, widget: &str) -> Option<&str> {
        self.texts
            .iter()
            .find(|(name, _)| name == widget)
            .map(|(_, text)| text.as_str())
    }

    pub fn fill_of(&self, widget: &str) -> Option<&Fill> {
        self.bars
            .iter()
            .find(|(name, _)| name == widget)
            .map(|(_, fill)| fill)
    }
}

fn cores(value: f64) -> String {
    format!("{value:.1}")
}

fn count(value: Option<usize>) -> String {
    value.map_or_else(|| "—".to_string(), |value| value.to_string())
}

/// What the page shows for the overview of a cluster.
pub fn render(overview: &ClusterOverview, translate: Translate) -> OverviewView {
    let page = |text: &str| translate("OverviewPage", text);
    let window = |text: &str| translate("WorkloadWindow", text);
    let mut view = OverviewView::default();

    view.text(
        "nodesValue",
        format!("{} / {}", overview.nodes_ready(), overview.nodes.len()),
    );
    view.text("nodesCaption", page("nodes ready"));

    match overview.pods_total {
        None => {
            view.text("podsValue", "—");
            view.text("podsCaption", "");
        }
        Some(_) => {
            view.text(
                "podsValue",
                format!(
                    "{} / {}",
                    overview.pods_running.unwrap_or(0),
                    overview.pods_capacity()
                ),
            );
            view.text(
                "podsCaption",
                window("running · {pending} pending · {failed} failed")
                    .replace("{pending}", &overview.pods_pending.unwrap_or(0).to_string())
                    .replace("{failed}", &overview.pods_failed.unwrap_or(0).to_string()),
            );
        }
    }
    let running = overview.pods_running.unwrap_or(0) as f64;
    view.bars.push((
        "podsBar".into(),
        Fill::of(running, overview.pods_capacity() as f64),
    ));

    let mut cpu = page("cores requested / allocatable");
    if let Some(usage) = overview.cpu_usage() {
        cpu += &window(" · usage {value}").replace("{value}", &cores(usage));
    }
    view.text(
        "cpuValue",
        format!(
            "{} / {}",
            cores(overview.cpu_requests()),
            cores(overview.cpu_allocatable())
        ),
    );
    view.text("cpuCaption", cpu);
    view.bars.push((
        "cpuBar".into(),
        Fill::of(overview.cpu_requests(), overview.cpu_allocatable()),
    ));

    let mut memory = page("requested / allocatable");
    if let Some(usage) = overview.memory_usage() {
        memory += &window(" · usage {value}").replace("{value}", &format_bytes(usage));
    }
    view.text(
        "memValue",
        format!(
            "{} / {}",
            format_bytes(overview.memory_requests()),
            format_bytes(overview.memory_allocatable())
        ),
    );
    view.text("memCaption", memory);
    view.bars.push((
        "memBar".into(),
        Fill::of(overview.memory_requests(), overview.memory_allocatable()),
    ));

    for name in COUNTS {
        let value = match name {
            "namespaces" => overview.namespaces,
            "deployments" => overview.deployments,
            "statefulsets" => overview.statefulsets,
            _ => overview.daemonsets,
        };
        view.text(&format!("{name}Value"), count(value));
        view.text(
            &format!("{name}Caption"),
            if name == "namespaces" {
                page("in the cluster")
            } else {
                page("workloads")
            },
        );
    }

    let mut notices = overview.warnings.clone();
    if !overview.nodes.is_empty() && !overview.metrics_available {
        notices.push(window("Real usage unavailable: metrics-server not found."));
    }
    view.text("noticeLabel", notices.join("  ·  "));
    view
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::overview::NodeInfo;

    fn node(ready: bool) -> NodeInfo {
        NodeInfo {
            name: "n".into(),
            ready,
            roles: "—".into(),
            version: "v1".into(),
            age: "1d".into(),
            cpu_allocatable: 4.0,
            memory_allocatable: 8.0 * 1024.0 * 1024.0 * 1024.0,
            pods_allocatable: 110,
            pods_running: 20,
            cpu_requests: 1.0,
            memory_requests: 2.0 * 1024.0 * 1024.0 * 1024.0,
            cpu_usage: Some(0.5),
            memory_usage: Some(1024.0 * 1024.0 * 1024.0),
        }
    }

    fn same(_context: &str, text: &str) -> String {
        text.to_string()
    }

    fn overview() -> ClusterOverview {
        ClusterOverview {
            nodes: vec![node(true), node(false)],
            namespaces: Some(6),
            deployments: Some(18),
            statefulsets: None,
            daemonsets: Some(4),
            pods_total: Some(50),
            pods_running: Some(42),
            pods_pending: Some(5),
            pods_failed: Some(3),
            metrics_available: true,
            warnings: vec![],
        }
    }

    #[test]
    fn the_totals_add_up_the_nodes() {
        let overview = overview();
        assert_eq!(overview.nodes_ready(), 1);
        assert_eq!(overview.pods_capacity(), 220);
        assert_eq!(overview.cpu_requests(), 2.0);
        assert_eq!(overview.cpu_usage(), Some(1.0));
        assert_eq!(
            ClusterOverview {
                metrics_available: false,
                ..overview
            }
            .memory_usage(),
            None
        );
    }

    #[test]
    fn the_cards_show_the_totals() {
        let view = render(&overview(), &same);
        assert_eq!(view.text_of("nodesValue"), Some("1 / 2"));
        assert_eq!(view.text_of("podsValue"), Some("42 / 220"));
        assert_eq!(
            view.text_of("podsCaption"),
            Some("running · 5 pending · 3 failed")
        );
        assert_eq!(view.text_of("cpuValue"), Some("2.0 / 8.0"));
        assert_eq!(
            view.text_of("cpuCaption"),
            Some("cores requested / allocatable · usage 1.0")
        );
        assert_eq!(view.text_of("memValue"), Some("4.0 GiB / 16.0 GiB"));
        assert_eq!(view.text_of("statefulsetsValue"), Some("—"));
        assert_eq!(view.text_of("namespacesCaption"), Some("in the cluster"));
        assert_eq!(view.text_of("noticeLabel"), Some(""));
    }

    #[test]
    fn pods_that_cannot_be_read_show_a_dash() {
        let view = render(
            &ClusterOverview {
                pods_total: None,
                ..overview()
            },
            &same,
        );
        assert_eq!(view.text_of("podsValue"), Some("—"));
        assert_eq!(view.text_of("podsCaption"), Some(""));
    }

    #[test]
    fn a_cluster_without_metrics_says_so() {
        let view = render(
            &ClusterOverview {
                metrics_available: false,
                warnings: vec!["Pods: forbidden".into()],
                ..overview()
            },
            &same,
        );
        assert_eq!(
            view.text_of("noticeLabel"),
            Some("Pods: forbidden  ·  Real usage unavailable: metrics-server not found.")
        );
    }

    #[test]
    fn the_bars_are_percentages_that_turn_warm_when_full() {
        assert_eq!(
            Fill::of(1.0, 4.0),
            Fill {
                percent: 25,
                level: ""
            }
        );
        assert_eq!(
            Fill::of(3.0, 4.0),
            Fill {
                percent: 75,
                level: "warn"
            }
        );
        assert_eq!(
            Fill::of(9.0, 10.0),
            Fill {
                percent: 90,
                level: "high"
            }
        );
        assert_eq!(Fill::of(30.0, 10.0).percent, 100);
        assert_eq!(Fill::of(5.0, 0.0).percent, 0);
        let view = render(&overview(), &same);
        assert_eq!(view.fill_of("cpuBar").map(|f| f.percent), Some(25));
    }

    #[test]
    fn the_texts_are_translated() {
        let view = render(&overview(), &|context, text| format!("{context}:{text}"));
        assert_eq!(
            view.text_of("nodesCaption"),
            Some("OverviewPage:nodes ready")
        );
    }
}
