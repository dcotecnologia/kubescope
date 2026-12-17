//! The keyboard shortcuts of the app and their defaults, ported from
//! `kubescope.utils.shortcuts`.
//!
//! A shortcut is the text Qt writes for a key, like `Ctrl+K`, or for two keys
//! one after the other, like `G, P`; an empty one is off.

use serde_json::{Map, Value};

/// id -> default key, in the order the Settings page shows them.
pub const DEFAULTS: [(&str, &str); 14] = [
    ("refresh", "Ctrl+R"),
    ("refresh_alt", "F5"),
    ("overview", "Ctrl+O"),
    ("pods", "Ctrl+P"),
    ("deployments", "Ctrl+D"),
    ("services", "Ctrl+Shift+S"),
    ("settings", "Ctrl+Shift+C"),
    ("filter", "Ctrl+Shift+F"),
    ("context", "Ctrl+Shift+L"),
    ("help", "?"),
    // the keys of the list, while it has the focus
    ("row_details", "Return"),
    ("row_details_alt", "Enter"),
    ("row_edit", "Ctrl+E"),
    ("row_delete", "Delete"),
];

/// id -> key of what the app does with a key that cannot be changed. They are
/// listed in the Settings with the others.
pub const FIXED: [(&str, &str); 3] = [
    ("find_in_text", "Ctrl+F"),
    ("close", "Esc"),
    ("send_message", "Enter"),
];

/// The longest key an extension's action may have.
pub const MAX_KEY: usize = 60;

/// Named after the extension, so it has a dot: a typo of an action of the app
/// has none. `[a-z0-9][a-z0-9_-]*(\.[a-z0-9][a-z0-9_-]*)+`.
fn is_extension_action(action: &str) -> bool {
    let mut parts = 0;
    for part in action.split('.') {
        let mut chars = part.chars();
        let first_ok = chars
            .next()
            .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit());
        if !first_ok
            || !chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
        {
            return false;
        }
        parts += 1;
    }
    parts >= 2
}

/// The saved shortcuts with every known action, a missing or damaged one
/// falling back to its default. What an extension added is kept as it was saved
/// (the action is named after the extension), so that its key is still there
/// when it is installed again.
pub fn clean(stored: Option<&Value>) -> Map<String, Value> {
    let empty = Map::new();
    let given = stored.and_then(Value::as_object).unwrap_or(&empty);
    let mut kept = Map::new();
    for (action, default) in DEFAULTS {
        let key = given
            .get(action)
            .and_then(Value::as_str)
            .map_or(default, str::trim);
        kept.insert(action.into(), Value::String(key.into()));
    }
    for (action, key) in given {
        let Some(key) = key.as_str().map(str::trim) else {
            continue;
        };
        if !DEFAULTS.iter().any(|(known, _)| known == action)
            && is_extension_action(action)
            && key.chars().count() <= MAX_KEY
        {
            kept.insert(action.clone(), Value::String(key.into()));
        }
    }
    kept
}

/// The first key that two actions share, `None` when each is its own.
pub fn duplicate(shortcuts: &Map<String, Value>) -> Option<String> {
    let mut seen = std::collections::HashSet::new();
    for key in shortcuts.values().filter_map(Value::as_str) {
        if !key.is_empty() && seen.contains(key) {
            return Some(key.into());
        }
        seen.insert(key);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn every_known_action_is_there_with_its_default() {
        let kept = clean(None);
        assert_eq!(kept.len(), DEFAULTS.len());
        assert_eq!(kept["refresh"], "Ctrl+R");
        assert_eq!(kept.keys().next().unwrap(), "refresh");
        assert_eq!(clean(Some(&json!([1, 2]))), kept);
    }

    #[test]
    fn a_saved_key_is_trimmed_and_a_damaged_one_falls_back() {
        let kept = clean(Some(
            &json!({"refresh": "  Ctrl+Y ", "pods": 7, "help": "", "unknown": "X"}),
        ));
        assert_eq!(kept["refresh"], "Ctrl+Y");
        assert_eq!(kept["pods"], "Ctrl+P");
        assert_eq!(kept["help"], "", "an empty key turns the action off");
        assert!(
            !kept.contains_key("unknown"),
            "a typo of an action of the app has no dot"
        );
    }

    #[test]
    fn what_an_extension_added_is_kept_in_the_order_it_was_saved() {
        let long = "K".repeat(MAX_KEY + 1);
        let kept = clean(Some(&json!({
            "kubescope.search.open": " Ctrl+K ", "b.c": "G, P", "a.b": "x", "Bad.Name": "x", "x.": "y", ".x": "y",
            "ok.too_long": long, "n.d": 5
        })));
        let extra: Vec<&str> = kept
            .keys()
            .skip(DEFAULTS.len())
            .map(String::as_str)
            .collect();
        assert_eq!(extra, ["kubescope.search.open", "b.c", "a.b"]);
        assert_eq!(kept["kubescope.search.open"], "Ctrl+K");
    }

    #[test]
    fn the_first_shared_key_is_found_and_empty_keys_do_not_count() {
        let shared = json!({"a": "Ctrl+A", "b": "", "c": "", "d": "Ctrl+A"});
        assert_eq!(
            duplicate(shared.as_object().unwrap()),
            Some("Ctrl+A".into())
        );
        let each = json!({"a": "Ctrl+A", "b": "", "c": ""});
        assert_eq!(duplicate(each.as_object().unwrap()), None);
    }
}
