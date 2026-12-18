//! The Overview page of the main window: the context box and the cards of a cluster.
//!
//! The page talks to the window through `View`, so what it does can be tested without Qt.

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
}

/// The context to open on: the one the kubeconfig says is current, else the first.
pub fn initial_context(contexts: &[String], current: Option<&str>) -> Option<String> {
    current
        .filter(|name| contexts.iter().any(|context| context == name))
        .or_else(|| contexts.first().map(String::as_str))
        .map(str::to_string)
}

/// Fills the context box and returns the context that is selected.
pub fn show_contexts(
    view: &dyn View,
    contexts: &[String],
    current: Option<&str>,
) -> Option<String> {
    let selected = initial_context(contexts, current);
    view.set_choices("contextCombo", contexts, selected.as_deref().unwrap_or(""));
    selected
}

/// Shows the totals of a cluster in the cards.
pub fn show_overview(view: &dyn View, overview: &ClusterOverview, translate: Translate) {
    let shown = render(overview, translate);
    for (name, text) in &shown.texts {
        view.set_text(&format!("{HOST}/{name}"), text);
    }
    for (name, fill) in &shown.bars {
        let percent = i32::try_from(fill.percent).unwrap_or(100);
        view.set_bar(&format!("{HOST}/{name}"), percent, fill.level);
    }
}

/// Tells that the overview could not be read: the notice under the cards says why.
pub fn show_overview_error(view: &dyn View, reason: &str) {
    let first_line = reason.lines().next().unwrap_or(reason);
    view.set_text(&format!("{HOST}/noticeLabel"), first_line);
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

        fn set_choices(&self, name: &str, choices: &[String], selected: &str) -> bool {
            self.choices
                .borrow_mut()
                .push((name.into(), choices.to_vec(), selected.into()));
            true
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
        let selected = show_contexts(&view, &names(&["a", "b"]), Some("b"));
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
    fn an_error_shows_its_first_line_under_the_cards() {
        let view = Fake::default();
        show_overview_error(&view, "forbidden\nmore details");
        assert_eq!(
            view.texts.borrow()[0],
            ("overviewHost/noticeLabel".into(), "forbidden".into())
        );
    }
}
