//! The Overview page of the main window: the context box and the cards of a cluster.
//!
//! The page talks to the window through `View`, so what it does can be tested without Qt.

use crate::banner::banner_text;
use crate::errors::is_auth_error;
use crate::overview::ClusterOverview;
use crate::overview_view::{Translate, render};

/// The widget that holds the page; names the page shares with others (`noticeLabel`) are
/// looked for inside it.
const HOST: &str = "overviewHost";

/// What the page needs from the window.
pub trait View {
    fn set_text(&self, name: &str, text: &str) -> bool;
    fn set_bar(&self, name: &str, percent: i32, level: &str) -> bool;
    fn set_choices(&self, name: &str, choices: &[String], selected: &str) -> bool;
    /// Fills a box with (what it shows, the value it stands for); `selected` is a value.
    fn set_entries(&self, name: &str, entries: &[(String, String)], selected: &str) -> bool;
    fn set_visible(&self, name: &str, visible: bool) -> bool;
    fn set_health(&self, state: &str, tooltip: &str);
}

impl View for kubescope_ui::MainWindow {
    fn set_text(&self, name: &str, text: &str) -> bool {
        kubescope_ui::MainWindow::set_text(self, name, text)
    }

    fn set_bar(&self, name: &str, percent: i32, level: &str) -> bool {
        kubescope_ui::MainWindow::set_bar(self, name, percent, level)
    }

    fn set_choices(&self, name: &str, choices: &[String], selected: &str) -> bool {
        kubescope_ui::MainWindow::set_choices(self, name, choices, selected)
    }

    fn set_entries(&self, name: &str, entries: &[(String, String)], selected: &str) -> bool {
        kubescope_ui::MainWindow::set_combo(self, name, entries, selected)
    }

    fn set_visible(&self, name: &str, visible: bool) -> bool {
        kubescope_ui::MainWindow::set_visible(self, name, visible)
    }

    fn set_health(&self, state: &str, tooltip: &str) {
        kubescope_ui::MainWindow::set_health(self, state, tooltip);
    }
}

/// The context to open on: the one the kubeconfig says is current, else the first.
pub fn initial_context(contexts: &[String], current: Option<&str>) -> Option<String> {
    current
        .filter(|name| contexts.iter().any(|context| context == name))
        .or_else(|| contexts.first().map(String::as_str))
        .map(str::to_string)
}

/// The contexts the person left connected, in the order of the kubeconfig.
pub fn visible_contexts(
    contexts: &[String],
    disabled: &std::collections::BTreeSet<String>,
) -> Vec<String> {
    contexts
        .iter()
        .filter(|context| !disabled.contains(*context))
        .cloned()
        .collect()
}

/// The context to ask for first: the last one used, when the person wants it remembered, else
/// the current one of the kubeconfig.
pub fn wanted_context(
    remember: bool,
    last: Option<String>,
    current: Option<String>,
) -> Option<String> {
    if remember { last.or(current) } else { current }
}

/// Fills the context box, each context under the name the person gave it (`label`), and
/// returns the context that is selected.
pub fn show_contexts(
    view: &dyn View,
    contexts: &[String],
    current: Option<&str>,
    label: &dyn Fn(&str) -> String,
) -> Option<String> {
    let selected = initial_context(contexts, current);
    let entries: Vec<(String, String)> = contexts
        .iter()
        .map(|context| (label(context), context.clone()))
        .collect();
    view.set_entries("contextCombo", &entries, selected.as_deref().unwrap_or(""));
    selected
}

/// The cards as they are before a cluster answers: a dash, no caption, empty bars.
pub fn reset(view: &dyn View) {
    for card in ["nodes", "pods", "cpu", "mem"] {
        view.set_text(&format!("{HOST}/{card}Value"), "—");
        view.set_text(&format!("{HOST}/{card}Caption"), "");
    }
    for card in ["namespaces", "deployments", "statefulsets", "daemonsets"] {
        view.set_text(&format!("{HOST}/{card}Value"), "—");
        view.set_text(&format!("{HOST}/{card}Caption"), "");
    }
    for bar in ["podsBar", "cpuBar", "memBar"] {
        view.set_bar(&format!("{HOST}/{bar}"), 0, "");
    }
    view.set_text(&format!("{HOST}/noticeLabel"), "");
}

/// Says that the cluster is being asked.
pub fn show_loading(view: &dyn View, translate: Translate) {
    view.set_text(
        &format!("{HOST}/noticeLabel"),
        &translate("WorkloadWindow", "Loading cluster data..."),
    );
}

/// Shows the totals of a cluster in the cards; the cluster answered, so the dot is green.
pub fn show_overview(view: &dyn View, overview: &ClusterOverview, translate: Translate) {
    let shown = render(overview, translate);
    for (name, text) in &shown.texts {
        view.set_text(&format!("{HOST}/{name}"), text);
    }
    for (name, fill) in &shown.bars {
        let percent = i32::try_from(fill.percent).unwrap_or(100);
        view.set_bar(&format!("{HOST}/{name}"), percent, fill.level);
    }
    view.set_visible("permissionBanner", false);
    view.set_health("ok", &translate("WorkloadWindow", "The cluster answers"));
}

/// Shows the red banner with a line and, one click away, the original text of the error.
pub fn show_banner(view: &dyn View, text: &str, details: &str, retry: bool) {
    view.set_text("permissionLabel", text);
    view.set_text("permissionDetailsText", details);
    view.set_visible("permissionDetailsText", false);
    view.set_text("permissionDetails", "Details");
    view.set_visible("permissionDetails", !details.is_empty() && details != text);
    view.set_visible("permissionRetry", retry);
    view.set_visible("permissionBanner", true);
}

/// Tells that the overview could not be read: the dot, and the banner that says why.
pub fn show_overview_error(view: &dyn View, reason: &str, tr: &dyn Fn(&str) -> String) {
    view.set_text(&format!("{HOST}/noticeLabel"), "");
    let first_line = reason.lines().next().unwrap_or(reason);
    let state = if is_auth_error(reason) {
        "auth"
    } else {
        "error"
    };
    view.set_health(state, first_line);
    show_banner(view, &banner_text(reason, tr), reason.trim(), false);
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;

    #[derive(Default)]
    struct Fake {
        texts: RefCell<Vec<(String, String)>>,
        bars: RefCell<Vec<(String, i32, String)>>,
        choices: RefCell<Vec<(String, Vec<String>, String)>>,
        visible: RefCell<Vec<(String, bool)>>,
        health: RefCell<Vec<(String, String)>>,
    }

    impl View for Fake {
        fn set_text(&self, name: &str, text: &str) -> bool {
            self.texts.borrow_mut().push((name.into(), text.into()));
            true
        }

        fn set_bar(&self, name: &str, percent: i32, level: &str) -> bool {
            self.bars
                .borrow_mut()
                .push((name.into(), percent, level.into()));
            true
        }

        fn set_entries(&self, name: &str, entries: &[(String, String)], selected: &str) -> bool {
            self.choices.borrow_mut().push((
                name.into(),
                entries.iter().map(|(label, _)| label.clone()).collect(),
                selected.into(),
            ));
            true
        }

        fn set_choices(&self, name: &str, choices: &[String], selected: &str) -> bool {
            self.choices
                .borrow_mut()
                .push((name.into(), choices.to_vec(), selected.into()));
            true
        }

        fn set_visible(&self, name: &str, visible: bool) -> bool {
            self.visible.borrow_mut().push((name.into(), visible));
            true
        }

        fn set_health(&self, state: &str, tooltip: &str) {
            self.health
                .borrow_mut()
                .push((state.into(), tooltip.into()));
        }
    }

    impl Fake {
        fn text_of(&self, name: &str) -> Option<String> {
            self.texts
                .borrow()
                .iter()
                .rev()
                .find(|(shown, _)| shown == name)
                .map(|(_, text)| text.clone())
        }
    }

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|name| (*name).to_string()).collect()
    }

    #[test]
    fn the_current_context_opens_first() {
        let contexts = names(&["a", "b", "c"]);
        assert_eq!(initial_context(&contexts, Some("b")), Some("b".into()));
        assert_eq!(initial_context(&contexts, Some("zzz")), Some("a".into()));
        assert_eq!(initial_context(&contexts, None), Some("a".into()));
        assert_eq!(initial_context(&[], Some("a")), None);
    }

    #[test]
    fn the_context_box_is_filled_and_the_selection_returned() {
        let view = Fake::default();
        let selected = show_contexts(&view, &names(&["a", "b"]), Some("b"), &|name| {
            name.to_uppercase()
        });
        assert_eq!(view.choices.borrow()[0].1, ["A", "B"]);
        assert_eq!(selected, Some("b".into()));
        let choices = view.choices.borrow();
        assert_eq!(choices[0].0, "contextCombo");
        assert_eq!(choices[0].2, "b");
    }

    #[test]
    fn the_cards_get_their_texts_and_bars() {
        let view = Fake::default();
        show_overview(&view, &ClusterOverview::default(), &|_, text| text.into());
        let texts = view.texts.borrow();
        assert!(
            texts
                .iter()
                .any(|(name, _)| name == "overviewHost/nodesValue")
        );
        assert!(
            view.bars
                .borrow()
                .iter()
                .any(|(name, ..)| name == "overviewHost/cpuBar")
        );
    }

    #[test]
    fn before_an_answer_the_cards_show_dashes_and_empty_bars() {
        let view = Fake::default();
        reset(&view);
        assert_eq!(
            view.text_of("overviewHost/nodesValue").as_deref(),
            Some("—")
        );
        assert_eq!(
            view.text_of("overviewHost/podsCaption").as_deref(),
            Some("")
        );
        assert!(
            view.bars
                .borrow()
                .iter()
                .all(|(_, percent, _)| *percent == 0)
        );
    }

    #[test]
    fn an_answer_turns_the_dot_green_and_closes_the_banner() {
        let view = Fake::default();
        show_overview(&view, &ClusterOverview::default(), &|_, text| text.into());
        assert_eq!(view.health.borrow()[0].0, "ok");
        assert!(
            view.visible
                .borrow()
                .contains(&("permissionBanner".into(), false))
        );
    }

    #[test]
    fn a_failure_opens_the_banner_and_turns_the_dot_red() {
        let view = Fake::default();
        show_overview_error(&view, "ServiceError: client error (Connect)", &|t| t.into());
        assert_eq!(view.health.borrow()[0].0, "error");
        assert_eq!(
            view.text_of("permissionLabel").as_deref(),
            Some("Cluster unreachable. Check your network or VPN and that the cluster is running.")
        );
        assert!(
            view.visible
                .borrow()
                .contains(&("permissionBanner".into(), true))
        );
    }

    #[test]
    fn a_sign_in_failure_turns_the_dot_amber() {
        let view = Fake::default();
        show_overview_error(&view, "Unauthorized", &|t| t.into());
        assert_eq!(view.health.borrow()[0].0, "auth");
    }

    #[test]
    fn a_disconnected_context_is_left_out() {
        let all = vec!["a".to_string(), "b".to_string(), "c".to_string()];
        let off = std::collections::BTreeSet::from(["b".to_string()]);
        assert_eq!(visible_contexts(&all, &off), ["a", "c"]);
    }

    #[test]
    fn the_last_context_is_asked_for_first_only_when_remembered() {
        let last = Some("old".to_string());
        let current = Some("now".to_string());
        assert_eq!(
            wanted_context(true, last.clone(), current.clone()).as_deref(),
            Some("old")
        );
        assert_eq!(
            wanted_context(false, last, current.clone()).as_deref(),
            Some("now")
        );
        assert_eq!(wanted_context(true, None, current).as_deref(), Some("now"));
    }
}
