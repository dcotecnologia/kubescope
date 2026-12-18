//! User preferences stored as JSON in the config directory, ported from
//! `kubescope.settings`.
//!
//! The file is the one the Python app wrote and reads, so it must load and save
//! the same way: the same keys in the same order, the same cleaning of what is
//! damaged, and an atomic save. `tests/settings_parity.rs` checks it against
//! files the Python code produced.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

use crate::ClusterError;
use crate::paths::{config_directory, settings_file};
use crate::pyish::plain;
use crate::shortcuts;

/// The narrowest and the widest a column of a list is kept at.
pub const MIN_COLUMN: i64 = 20;
pub const MAX_COLUMN: i64 = 2000;
/// The screens opened last that the app remembers.
pub const MAX_RECENT: usize = 8;
/// Follow the desktop, or keep one.
pub const TRAY_ICONS: [&str; 4] = ["auto", "original", "light", "dark"];
/// Percent of the usual size of the text.
pub const TEXT_SIZES: [i64; 5] = [85, 100, 115, 130, 150];

/// The extension that has the settings of the assistant.
pub const GABI: &str = "kubescope.gabi";
pub const GABI_SHORTCUT: &str = "kubescope.gabi.ask";
/// The keys of the global search, which became the extension kubescope.search.
const SEARCH_SHORTCUTS: [(&str, &str); 2] = [
    ("search", "kubescope.search.open"),
    ("search_alt", "kubescope.search.open_alt"),
];
/// The keys of the assistant, as the app kept them, and what she calls them now.
const GABI_KEYS: [(&str, &str); 7] = [
    ("assistant_enabled", "enabled"),
    ("assistant_panel", "panel"),
    ("assistant_programs", "programs"),
    ("assistant_models", "models"),
    ("assistant_efforts", "efforts"),
    ("assistant", "assistant"),
    ("assistant_consent", "consent"),
];

/// The settings and their defaults, in the order they are saved.
fn defaults() -> Vec<(&'static str, Value)> {
    vec![
        ("language", json!("auto")),
        ("timezone", json!("auto")),
        ("theme", json!("dark")),
        ("remember_last_context", json!(true)),
        ("last_context", Value::Null),
        ("last_screen", json!([0, ""])),
        ("context_namespaces", json!({})),
        ("context_aliases", json!({})),
        ("disabled_contexts", json!([])),
        ("hidden_columns", json!({})),
        ("list_sort", json!({})),
        ("pinned_views", json!([])),
        ("recent_screens", json!([])),
        ("column_widths", json!({})),
        ("debug_logging", json!(false)),
        ("check_updates", json!(true)),
        ("wrap_log_lines", json!(false)),
        ("last_update_notice", json!("")),
        ("update_checked_at", json!(0.0)),
        ("update_checked_for", json!("")),
        ("write_mode", json!(false)),
        ("animations", json!(true)),
        ("text_size", json!(100)),
        ("sidebar_width", json!(0)),
        ("sidebar_collapsed", json!(false)),
        ("menu_collapsed", json!([])),
        ("folded_sections", json!([])),
        ("section_order", json!([])),
        ("run_in_background", json!(true)),
        ("tray_icon", json!("auto")),
        ("system_title_bar", json!(false)),
        ("welcome_dismissed", json!(false)),
        ("dismissed_checks", json!([])),
        ("last_seen_version", json!("")),
        ("window_geometry", json!("")),
        ("kubeconfig_files", json!([])),
        ("sign_in_commands", json!({})),
        ("terminal", json!("")),
        ("shortcuts", json!({})),
        ("integration_accounts", json!([])),
        ("extensions", json!({})),
        ("extensions_offered", json!([])),
        ("extension_updates_checked_at", json!(0.0)),
        ("extension_updates_seen", json!([])),
    ]
}

/// `[a-z]{2,3}(_[A-Za-z0-9]+)?`
fn is_language_code(value: &str) -> bool {
    let (code, region) = match value.split_once('_') {
        Some((code, region)) => (code, Some(region)),
        None => (value, None),
    };
    (2..=3).contains(&code.len())
        && code.chars().all(|c| c.is_ascii_lowercase())
        && region.is_none_or(|r| !r.is_empty() && r.chars().all(|c| c.is_ascii_alphanumeric()))
}

/// What Kubernetes accepts as a namespace name: a DNS label,
/// `[a-z0-9]([-a-z0-9]*[a-z0-9])?`, up to 63 characters.
pub fn is_namespace_name(value: &str) -> bool {
    let alnum = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit();
    let (first, last) = (value.chars().next(), value.chars().last());
    value.len() <= 63
        && first.is_some_and(alnum)
        && last.is_some_and(alnum)
        && value.chars().all(|c| alnum(c) || c == '-')
}

/// `[a-z0-9][a-z0-9_.-]{0,99}`
fn is_extension_id(value: &str) -> bool {
    let mut chars = value.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        && value.len() <= 100
        && chars
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '_' | '.' | '-'))
}

/// An IANA zone name the system has data for; "auto" is not one.
pub fn is_timezone(name: &str) -> bool {
    !name.is_empty() && name != "auto" && name.parse::<chrono_tz::Tz>().is_ok()
}

/// The name a context shows with when it has no alias of its own: the last part
/// of it, so `arn:aws:eks:us-east-1:123:cluster/shop-prd` is `shop-prd`.
pub fn default_context_name(context: &str) -> String {
    let last = context.rsplit('/').next().unwrap_or(context);
    let last = last.rsplit(':').next().unwrap_or(last);
    if last.is_empty() {
        context.into()
    } else {
        last.into()
    }
}

/// An integer that is not a boolean: Python's `type(x) is int`.
fn int_of(value: &Value) -> Option<i64> {
    value.as_i64()
}

fn strings(value: Option<&Value>) -> Option<Vec<&str>> {
    value
        .and_then(Value::as_array)
        .map(|items| items.iter().filter_map(Value::as_str).collect())
}

/// The cloud accounts saved, each with an id, a cloud, a name and the fields
/// that are not secret; what cannot be read is left out.
fn clean_accounts(stored: Option<&Value>) -> Vec<Value> {
    let mut accounts: Vec<Value> = Vec::new();
    for item in stored.and_then(Value::as_array).into_iter().flatten() {
        let Some(item) = item.as_object() else {
            continue;
        };
        let text = |key: &str| {
            item.get(key)
                .and_then(Value::as_str)
                .filter(|t| !t.is_empty())
        };
        let (Some(id), Some(provider), Some(name)) = (text("id"), text("provider"), text("name"))
        else {
            continue;
        };
        if accounts.iter().any(|saved| saved["id"] == id) {
            continue;
        }
        let fields: Map<String, Value> = item
            .get("fields")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
            .filter(|(_, value)| value.is_string())
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();
        accounts.push(json!({"id": id, "provider": provider, "name": name, "fields": fields}));
    }
    accounts
}

fn sorted_strings(items: &BTreeSet<String>) -> Value {
    Value::Array(items.iter().map(|s| Value::String(s.clone())).collect())
}

/// What the app kept for the assistant before Gabi became an extension moves
/// under her id, so that nobody loses the preferences, the consent or the key
/// of the shortcut; what she already has there is not replaced.
fn adopt_assistant_keys(stored: &mut Map<String, Value>) {
    let extensions = stored
        .get("extensions")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let mut mine = extensions
        .get(GABI)
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    for (old, new) in GABI_KEYS {
        if let Some(value) = stored.get(old)
            && !mine.contains_key(new)
        {
            mine.insert(new.into(), value.clone());
        }
    }
    if let Some(pressed) = stored.get("shortcuts").and_then(Value::as_object)
        && pressed.contains_key("assistant")
    {
        let mut kept = pressed.clone();
        let asked = kept.shift_remove("assistant").unwrap_or(Value::Null);
        kept.entry(GABI_SHORTCUT).or_insert(asked);
        stored.insert("shortcuts".into(), Value::Object(kept));
    }
    if !mine.is_empty() {
        let mut all = extensions;
        all.insert(GABI.into(), Value::Object(mine));
        stored.insert("extensions".into(), Value::Object(all));
    }
}

/// The keys the person chose for the global search, before it became an
/// extension, move under the actions of the extension; what it already has
/// there is not replaced.
fn adopt_search_keys(stored: &mut Map<String, Value>) {
    let Some(pressed) = stored.get("shortcuts").and_then(Value::as_object) else {
        return;
    };
    let mut kept = pressed.clone();
    for (old, new) in SEARCH_SHORTCUTS {
        if let Some(asked) = kept.shift_remove(old) {
            kept.entry(new).or_insert(asked);
        }
    }
    stored.insert("shortcuts".into(), Value::Object(kept));
}

/// Loads tolerant of missing or damaged files and saves atomically.
#[derive(Debug, Clone)]
pub struct Settings {
    pub path: PathBuf,
    data: Map<String, Value>,
}

impl Settings {
    /// The settings of the config directory.
    pub fn open() -> Self {
        Self::at(&settings_file(&config_directory()))
    }

    /// The settings in a file; a missing or damaged one gives the defaults.
    pub fn at(path: &Path) -> Self {
        let mut settings = Self {
            path: path.into(),
            data: Map::new(),
        };
        settings.load();
        settings
    }

    pub fn load(&mut self) {
        let mut stored = std::fs::read_to_string(&self.path)
            .ok()
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
            .and_then(|document| match document {
                Value::Object(map) => Some(map),
                _ => None,
            })
            .unwrap_or_default();
        adopt_assistant_keys(&mut stored);
        adopt_search_keys(&mut stored);
        let mut data = Map::new();
        for (key, default) in defaults() {
            data.insert(key.into(), stored.get(key).cloned().unwrap_or(default));
        }
        self.data = data;
        self.clean();
    }

    /// Every rule that makes what was read safe to use.
    fn clean(&mut self) {
        let aliases = self.clean_map("context_aliases", |_, value| {
            let alias = plain(value);
            let alias = alias.trim();
            (!alias.is_empty()).then(|| Value::String(alias.into()))
        });
        self.data.insert("context_aliases".into(), aliases);

        let disabled: BTreeSet<String> = strings(self.data.get("disabled_contexts"))
            .unwrap_or_default()
            .into_iter()
            .map(String::from)
            .collect();
        self.data
            .insert("disabled_contexts".into(), sorted_strings(&disabled));

        let hidden = self.clean_map("hidden_columns", |_, columns| {
            let columns = columns.as_array()?;
            let numbers: Option<BTreeSet<i64>> = columns
                .iter()
                .map(|c| int_of(c).filter(|n| *n >= 0))
                .collect();
            Some(Value::Array(
                numbers?.into_iter().map(Value::from).collect(),
            ))
        });
        self.data.insert("hidden_columns".into(), hidden);

        let sort = self.clean_map("list_sort", |_, sort| {
            let [column, direction] = sort.as_array()?.as_slice() else {
                return None;
            };
            let column = int_of(column).filter(|c| *c >= 0)?;
            let direction = direction
                .as_str()
                .filter(|d| matches!(*d, "asc" | "desc"))?;
            Some(json!([column, direction]))
        });
        self.data.insert("list_sort".into(), sort);

        let widths = self.clean_map("column_widths", |_, widths| {
            let widths = widths.as_object()?;
            let kept: Map<String, Value> = widths
                .iter()
                .filter(|(column, width)| {
                    !column.is_empty()
                        && column.chars().all(|c| c.is_ascii_digit())
                        && int_of(width).is_some_and(|w| (MIN_COLUMN..=MAX_COLUMN).contains(&w))
                })
                .map(|(column, width)| (column.clone(), width.clone()))
                .collect();
            Some(Value::Object(kept))
        });
        self.data.insert("column_widths".into(), widths);

        let dismissed: BTreeSet<String> = strings(self.data.get("dismissed_checks"))
            .unwrap_or_default()
            .into_iter()
            .filter(|key| !key.trim().is_empty())
            .map(String::from)
            .collect();
        self.data
            .insert("dismissed_checks".into(), sorted_strings(&dismissed));

        let recent = unique(
            strings(self.data.get("recent_screens"))
                .unwrap_or_default()
                .into_iter()
                .filter(|k| !k.trim().is_empty()),
        );
        self.data.insert(
            "recent_screens".into(),
            json!(recent.into_iter().take(MAX_RECENT).collect::<Vec<_>>()),
        );

        let pinned = unique(
            strings(self.data.get("pinned_views"))
                .unwrap_or_default()
                .into_iter()
                .filter(|v| !v.trim().is_empty()),
        );
        self.data.insert("pinned_views".into(), json!(pinned));

        let files: Vec<String> = strings(self.data.get("kubeconfig_files"))
            .unwrap_or_default()
            .into_iter()
            .map(|p| p.trim().to_string())
            .filter(|p| !p.is_empty())
            .collect();
        self.data.insert("kubeconfig_files".into(), json!(files));

        let commands = self.clean_map("sign_in_commands", |program, command| {
            let command = command.as_str()?.trim();
            (!program.trim().is_empty() && !command.is_empty())
                .then(|| Value::String(command.into()))
        });
        let commands: Map<String, Value> = commands
            .as_object()
            .into_iter()
            .flatten()
            .map(|(program, command)| (program.trim().to_string(), command.clone()))
            .collect();
        self.data
            .insert("sign_in_commands".into(), Value::Object(commands));

        let kept = shortcuts::clean(self.data.get("shortcuts"));
        self.data.insert("shortcuts".into(), Value::Object(kept));
        let accounts = clean_accounts(self.data.get("integration_accounts"));
        self.data
            .insert("integration_accounts".into(), Value::Array(accounts));

        let extensions = self.clean_map("extensions", |name, data| {
            (is_extension_id(name) && data.is_object()).then(|| data.clone())
        });
        self.data.insert("extensions".into(), extensions);

        let namespaces = self.clean_map("context_namespaces", |_, namespace| {
            namespace
                .as_str()
                .filter(|n| is_namespace_name(n))
                .map(|n| Value::String(n.into()))
        });
        self.data.insert("context_namespaces".into(), namespaces);

        // the setters choose a valid value for what is not one
        let (language, timezone, theme) = (
            self.str_of("language"),
            self.str_of("timezone"),
            self.str_of("theme"),
        );
        self.set_language(&language);
        self.set_timezone(&timezone);
        self.set_theme(&theme);
    }

    /// A mapping of the data with each entry kept, changed or dropped by `keep`;
    /// anything that is not a mapping gives an empty one.
    fn clean_map(&self, key: &str, keep: impl Fn(&str, &Value) -> Option<Value>) -> Value {
        let kept: Map<String, Value> = self
            .data
            .get(key)
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
            .filter_map(|(name, value)| keep(name, value).map(|v| (name.clone(), v)))
            .collect();
        Value::Object(kept)
    }

    fn str_of(&self, key: &str) -> String {
        self.data
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string()
    }

    fn is_true(&self, key: &str) -> bool {
        self.data.get(key) == Some(&Value::Bool(true))
    }

    fn is_not_false(&self, key: &str) -> bool {
        self.data.get(key) != Some(&Value::Bool(false))
    }

    /// Python's `bool(x)` of what is saved.
    fn is_truthy(&self, key: &str) -> bool {
        crate::pyish::truthy(self.data.get(key)).is_some()
    }

    fn set(&mut self, key: &str, value: impl Into<Value>) {
        self.data.insert(key.into(), value.into());
    }

    fn number(&self, key: &str) -> f64 {
        self.data
            .get(key)
            .filter(|v| v.is_number())
            .and_then(Value::as_f64)
            .unwrap_or(0.0)
    }

    /// Saves the file, atomically: written beside it and then moved over it.
    pub fn save(&self) -> Result<(), ClusterError> {
        let wrong =
            |e: std::io::Error| ClusterError::Invalid(format!("Could not save the settings: {e}"));
        if let Some(folder) = self.path.parent() {
            std::fs::create_dir_all(folder).map_err(wrong)?;
        }
        let temporary = self.path.with_extension("tmp");
        let text = serde_json::to_string_pretty(&self.data)
            .map_err(|e| ClusterError::Invalid(e.to_string()))?;
        std::fs::write(&temporary, format!("{text}\n")).map_err(wrong)?;
        std::fs::rename(&temporary, &self.path).map_err(wrong)
    }

    /// The whole document, as it is saved.
    pub fn document(&self) -> &Map<String, Value> {
        &self.data
    }

    // ---- language, time and look ----

    pub fn language(&self) -> String {
        self.str_of("language")
    }

    /// A language code (a file of `languages/`), or "auto" for the system's.
    pub fn set_language(&mut self, value: &str) {
        let valid = is_language_code(value);
        self.set(
            "language",
            if valid || value == "auto" {
                value
            } else {
                "auto"
            },
        );
    }

    /// The local time ("auto") or an IANA zone name.
    pub fn timezone(&self) -> String {
        self.str_of("timezone")
    }

    pub fn set_timezone(&mut self, value: &str) {
        self.set("timezone", if is_timezone(value) { value } else { "auto" });
    }

    pub fn theme(&self) -> String {
        self.str_of("theme")
    }

    /// The id of a built-in or custom theme; one that no longer exists falls
    /// back to the default when it is applied.
    pub fn set_theme(&mut self, value: &str) {
        self.set(
            "theme",
            if value.trim().is_empty() {
                "dark"
            } else {
                value
            },
        );
    }

    pub fn animations(&self) -> bool {
        self.is_not_false("animations")
    }

    pub fn set_animations(&mut self, value: bool) {
        self.set("animations", value);
    }

    /// The size of the text of the app, as a percentage of the usual one; one
    /// of `TEXT_SIZES`, else 100.
    pub fn text_size(&self) -> i64 {
        self.data
            .get("text_size")
            .and_then(int_of)
            .filter(|v| TEXT_SIZES.contains(v))
            .unwrap_or(100)
    }

    pub fn set_text_size(&mut self, value: i64) {
        self.set(
            "text_size",
            if TEXT_SIZES.contains(&value) {
                value
            } else {
                100
            },
        );
    }

    /// Which tray icon shows: "auto" follows the theme of the desktop,
    /// "original" keeps the logo, "light" and "dark" the one made for a light or
    /// a dark panel.
    pub fn tray_icon(&self) -> String {
        self.data
            .get("tray_icon")
            .and_then(Value::as_str)
            .unwrap_or("auto")
            .to_string()
    }

    pub fn set_tray_icon(&mut self, value: &str) {
        self.set(
            "tray_icon",
            if TRAY_ICONS.contains(&value) {
                value
            } else {
                "auto"
            },
        );
    }

    /// Whether the window keeps the title bar of the system instead of drawing
    /// its own in the top bar; off unless the setting is exactly true.
    pub fn system_title_bar(&self) -> bool {
        self.is_true("system_title_bar")
    }

    pub fn set_system_title_bar(&mut self, value: bool) {
        self.set("system_title_bar", value);
    }

    /// The size, position and maximized state of the window, as the base64 text
    /// Qt saved it; empty until the window has been closed once.
    pub fn window_geometry(&self) -> String {
        self.str_of("window_geometry")
    }

    pub fn set_window_geometry(&mut self, value: &str) {
        self.set("window_geometry", value);
    }

    // ---- behaviour ----

    pub fn remember_last_context(&self) -> bool {
        self.is_truthy("remember_last_context")
    }

    pub fn set_remember_last_context(&mut self, value: bool) {
        self.set("remember_last_context", value);
    }

    pub fn debug_logging(&self) -> bool {
        self.is_true("debug_logging")
    }

    pub fn set_debug_logging(&mut self, value: bool) {
        self.set("debug_logging", value);
    }

    pub fn check_updates(&self) -> bool {
        self.is_not_false("check_updates")
    }

    pub fn set_check_updates(&mut self, value: bool) {
        self.set("check_updates", value);
    }

    /// Whether the logs break long lines to the width of the view.
    pub fn wrap_log_lines(&self) -> bool {
        self.is_true("wrap_log_lines")
    }

    pub fn set_wrap_log_lines(&mut self, value: bool) {
        self.set("wrap_log_lines", value);
    }

    /// Whether closing the window leaves the app running in the system tray; on
    /// unless the person turned it off.
    pub fn run_in_background(&self) -> bool {
        self.is_not_false("run_in_background")
    }

    pub fn set_run_in_background(&mut self, value: bool) {
        self.set("run_in_background", value);
    }

    /// True when the person allowed the actions that change a cluster; off
    /// unless the setting is exactly true.
    pub fn write_mode(&self) -> bool {
        self.is_true("write_mode")
    }

    pub fn set_write_mode(&mut self, value: bool) {
        self.set("write_mode", value);
    }

    /// The write mode as the type the cluster calls ask for.
    pub fn write_mode_setting(&self) -> crate::writes::WriteMode {
        if self.write_mode() {
            crate::writes::WriteMode::On
        } else {
            crate::writes::WriteMode::Off
        }
    }

    /// The terminal the person chose to open the programs that need one: the
    /// name of one the app knows, or a command line of their own (like
    /// `alacritty -e`); empty uses the first one found.
    pub fn terminal(&self) -> String {
        match self.data.get("terminal").and_then(Value::as_str) {
            Some(value) if value.chars().count() <= 300 => value.trim().to_string(),
            _ => String::new(),
        }
    }

    pub fn set_terminal(&mut self, value: &str) {
        self.set("terminal", value.trim());
    }

    // ---- the clusters ----

    /// Kubeconfig files to read instead of KUBECONFIG; empty means the default
    /// ones.
    pub fn kubeconfig_files(&self) -> Vec<String> {
        strings(self.data.get("kubeconfig_files"))
            .unwrap_or_default()
            .into_iter()
            .map(String::from)
            .collect()
    }

    pub fn set_kubeconfig_files(&mut self, value: &[String]) {
        let kept: Vec<&str> = value
            .iter()
            .map(|p| p.trim())
            .filter(|p| !p.is_empty())
            .collect();
        self.set("kubeconfig_files", json!(kept));
    }

    /// Sign-in program of a kubeconfig (like `oci`) -> the command that signs in
    /// (like `oci session authenticate`).
    pub fn sign_in_commands(&self) -> BTreeMap<String, String> {
        self.map_of_strings("sign_in_commands")
    }

    pub fn set_sign_in_commands(&mut self, value: &BTreeMap<String, String>) {
        let kept: Map<String, Value> = value
            .iter()
            .filter(|(program, command)| !program.trim().is_empty() && !command.trim().is_empty())
            .map(|(program, command)| {
                (
                    program.trim().to_string(),
                    Value::String(command.trim().into()),
                )
            })
            .collect();
        self.set("sign_in_commands", kept);
    }

    fn map_of_strings(&self, key: &str) -> BTreeMap<String, String> {
        self.data
            .get(key)
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
            .filter_map(|(name, value)| value.as_str().map(|v| (name.clone(), v.to_string())))
            .collect()
    }

    pub fn last_context(&self) -> Option<String> {
        self.data
            .get("last_context")
            .and_then(Value::as_str)
            .map(String::from)
    }

    pub fn set_last_context(&mut self, value: Option<&str>) {
        self.set(
            "last_context",
            value.map_or(Value::Null, |v| Value::String(v.into())),
        );
    }

    /// The page number and the list the app was left on.
    pub fn last_screen(&self) -> (i64, String) {
        match self
            .data
            .get("last_screen")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
        {
            Some([page, name]) if page.is_i64() && name.is_string() => (
                page.as_i64().unwrap_or(0),
                name.as_str().unwrap_or("").into(),
            ),
            _ => (0, String::new()),
        }
    }

    pub fn set_last_screen(&mut self, page: i64, name: &str) {
        self.set("last_screen", json!([page, name]));
    }

    pub fn context_namespaces(&self) -> BTreeMap<String, String> {
        self.map_of_strings("context_namespaces")
    }

    /// The namespace a context opens on; empty for all of them.
    pub fn default_namespace(&self, context: &str) -> String {
        self.context_namespaces()
            .remove(context)
            .unwrap_or_default()
    }

    /// Replace the namespace each context opens on; an invalid or empty name
    /// leaves that context on all namespaces.
    pub fn set_default_namespaces(&mut self, namespaces: &BTreeMap<String, String>) {
        let kept: Map<String, Value> = namespaces
            .iter()
            .filter(|(_, namespace)| is_namespace_name(namespace))
            .map(|(context, namespace)| (context.clone(), Value::String(namespace.clone())))
            .collect();
        self.set("context_namespaces", kept);
    }

    pub fn context_aliases(&self) -> BTreeMap<String, String> {
        self.map_of_strings("context_aliases")
    }

    pub fn set_context_aliases(&mut self, aliases: &BTreeMap<String, String>) {
        let kept: Map<String, Value> = aliases
            .iter()
            .filter(|(_, alias)| !alias.trim().is_empty())
            .map(|(context, alias)| (context.clone(), Value::String(alias.trim().into())))
            .collect();
        self.set("context_aliases", kept);
    }

    /// The name a context shows with: its alias, or the last part of it.
    pub fn display_name(&self, context: &str) -> String {
        self.context_aliases()
            .remove(context)
            .filter(|alias| !alias.is_empty())
            .unwrap_or_else(|| default_context_name(context))
    }

    /// The contexts the person disconnected: the app leaves them out of the
    /// selector at the top.
    pub fn disabled_contexts(&self) -> BTreeSet<String> {
        strings(self.data.get("disabled_contexts"))
            .unwrap_or_default()
            .into_iter()
            .map(String::from)
            .collect()
    }

    pub fn set_disabled_contexts(&mut self, contexts: &BTreeSet<String>) {
        self.set("disabled_contexts", sorted_strings(contexts));
    }

    // ---- the lists ----

    pub fn hidden_columns(&self, view: &str) -> BTreeSet<i64> {
        self.data
            .get("hidden_columns")
            .and_then(|v| v.get(view))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_i64)
            .collect()
    }

    pub fn set_hidden_columns(&mut self, view: &str, columns: &BTreeSet<i64>) {
        self.entry_of("hidden_columns")
            .insert(view.into(), json!(columns));
    }

    /// The column a list was sorted by and whether it was descending, as the
    /// person left it.
    pub fn list_sort(&self, view: &str) -> Option<(i64, bool)> {
        let sort = self.data.get("list_sort")?.get(view)?.as_array()?;
        match sort.as_slice() {
            [column, direction] => Some((column.as_i64()?, direction.as_str()? == "desc")),
            _ => None,
        }
    }

    pub fn set_list_sort(&mut self, view: &str, column: i64, descending: bool) {
        let direction = if descending { "desc" } else { "asc" };
        self.entry_of("list_sort")
            .insert(view.into(), json!([column, direction]));
    }

    pub fn pinned_views(&self) -> Vec<String> {
        strings(self.data.get("pinned_views"))
            .unwrap_or_default()
            .into_iter()
            .map(String::from)
            .collect()
    }

    pub fn set_pinned_views(&mut self, views: &[String]) {
        self.set(
            "pinned_views",
            json!(unique(views.iter().map(String::as_str))),
        );
    }

    /// The widths the person gave the columns of a list, by column.
    pub fn column_widths(&self, view: &str) -> BTreeMap<i64, i64> {
        self.data
            .get("column_widths")
            .and_then(|v| v.get(view))
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
            .filter_map(|(column, width)| Some((column.parse().ok()?, width.as_i64()?)))
            .collect()
    }

    pub fn set_column_width(&mut self, view: &str, column: i64, width: i64) {
        let width = width.clamp(MIN_COLUMN, MAX_COLUMN);
        let widths = self
            .entry_of("column_widths")
            .entry(view)
            .or_insert_with(|| json!({}));
        if let Some(widths) = widths.as_object_mut() {
            widths.insert(column.to_string(), json!(width));
        }
    }

    pub fn reset_column_widths(&mut self, view: &str) {
        self.entry_of("column_widths").shift_remove(view);
    }

    /// The mapping under `key`, made if it is not one.
    fn entry_of(&mut self, key: &str) -> &mut Map<String, Value> {
        let slot = self.data.entry(key).or_insert_with(|| json!({}));
        if !slot.is_object() {
            *slot = json!({});
        }
        slot.as_object_mut().expect("it was just made an object")
    }

    /// The lists and pages of extensions opened last, the latest first.
    pub fn recent_screens(&self) -> Vec<String> {
        strings(self.data.get("recent_screens"))
            .unwrap_or_default()
            .into_iter()
            .map(String::from)
            .collect()
    }

    /// Put a screen first among the ones opened last.
    pub fn add_recent_screen(&mut self, key: &str) {
        let mut screens = vec![key.to_string()];
        screens.extend(self.recent_screens().into_iter().filter(|one| one != key));
        screens.truncate(MAX_RECENT);
        self.set("recent_screens", json!(screens));
    }

    // ---- the side menu ----

    /// Whether the side menu was hidden with the button of the header.
    pub fn sidebar_collapsed(&self) -> bool {
        self.is_true("sidebar_collapsed")
    }

    pub fn set_sidebar_collapsed(&mut self, value: bool) {
        self.set("sidebar_collapsed", value);
    }

    /// The sections of the side menu the person closed; every one is open until
    /// they do. Only the known ones are read.
    pub fn menu_collapsed(&self) -> Vec<String> {
        let known = ["workloads", "network", "config"];
        let names: BTreeSet<&str> = strings(self.data.get("menu_collapsed"))
            .unwrap_or_default()
            .into_iter()
            .filter(|n| known.contains(n))
            .collect();
        names.into_iter().map(String::from).collect()
    }

    pub fn set_menu_collapsed(&mut self, value: &[String]) {
        self.set("menu_collapsed", json!(value));
    }

    /// The blocks of the side menu (MONITORING, AWS, ...) the person folded from
    /// their title, by name; every one is open until they do.
    pub fn folded_sections(&self) -> Vec<String> {
        let names: BTreeSet<&str> = strings(self.data.get("folded_sections"))
            .unwrap_or_default()
            .into_iter()
            .filter(|n| !n.is_empty() && n.chars().count() <= 80)
            .collect();
        names.into_iter().map(String::from).collect()
    }

    pub fn set_folded_sections(&mut self, value: &[String]) {
        self.set("folded_sections", json!(value));
    }

    /// The blocks of the side menu in the order the person gave them, by name;
    /// the ones not named come after, in the usual order.
    pub fn section_order(&self) -> Vec<String> {
        let names = strings(self.data.get("section_order")).unwrap_or_default();
        unique(
            names
                .into_iter()
                .filter(|n| !n.is_empty() && n.chars().count() <= 80),
        )
    }

    pub fn set_section_order(&mut self, value: &[String]) {
        self.set("section_order", json!(value));
    }

    /// The width the person gave the side menu; 0 when they gave none, so it
    /// keeps its usual one.
    pub fn sidebar_width(&self) -> i64 {
        self.data
            .get("sidebar_width")
            .and_then(int_of)
            .filter(|v| (150..=800).contains(v))
            .unwrap_or(0)
    }

    pub fn set_sidebar_width(&mut self, value: i64) {
        self.set("sidebar_width", value);
    }

    // ---- shortcuts ----

    /// Action -> key, every action present; an empty key turns it off.
    pub fn shortcuts(&self) -> Map<String, Value> {
        self.data
            .get("shortcuts")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default()
    }

    /// The shortcuts, with the default of every one that was not set.
    pub fn shortcuts_or_defaults(&self) -> Map<String, Value> {
        shortcuts::clean(self.data.get("shortcuts"))
    }

    pub fn set_shortcuts(&mut self, value: &Map<String, Value>) {
        let kept = shortcuts::clean(Some(&Value::Object(value.clone())));
        self.set("shortcuts", kept);
    }

    // ---- welcome, notices and updates ----

    /// Whether the person dismissed the notice of a check of the first use.
    pub fn check_dismissed(&self, key: &str) -> bool {
        strings(self.data.get("dismissed_checks")).is_some_and(|keys| keys.contains(&key))
    }

    pub fn dismiss_check(&mut self, key: &str) {
        let mut keys: BTreeSet<String> = strings(self.data.get("dismissed_checks"))
            .unwrap_or_default()
            .into_iter()
            .map(String::from)
            .collect();
        keys.insert(key.into());
        self.set("dismissed_checks", sorted_strings(&keys));
    }

    /// True once the person chose never to see the welcome message again.
    pub fn welcome_dismissed(&self) -> bool {
        self.is_true("welcome_dismissed")
    }

    pub fn set_welcome_dismissed(&mut self, value: bool) {
        self.set("welcome_dismissed", value);
    }

    /// The version of the app that last showed the welcome page; empty when none
    /// did, which is also what an update is told from.
    pub fn last_seen_version(&self) -> String {
        match self.data.get("last_seen_version").and_then(Value::as_str) {
            Some(value) if value.chars().count() <= 40 => value.into(),
            _ => String::new(),
        }
    }

    pub fn set_last_seen_version(&mut self, value: &str) {
        self.set("last_seen_version", value);
    }

    /// The day (YYYY-MM-DD) the system was last told of a new version.
    pub fn last_update_notice(&self) -> String {
        self.str_of("last_update_notice")
    }

    pub fn set_last_update_notice(&mut self, value: &str) {
        self.set("last_update_notice", value);
    }

    /// Note that a check found `version` to be the newest, at `now` (seconds
    /// since the epoch).
    pub fn record_update_check(&mut self, version: &str, now: f64) {
        self.set("update_checked_at", now);
        self.set("update_checked_for", version);
    }

    /// When a check last found the running version to be the newest, in seconds
    /// since the epoch; 0 when it never did.
    pub fn update_checked_at(&self) -> f64 {
        self.number("update_checked_at")
    }

    /// The version that check found to be the newest.
    pub fn update_checked_for(&self) -> String {
        self.str_of("update_checked_for")
    }

    /// Whether a check made less than `within` seconds ago found `version` to be
    /// the newest, so asking GitHub again would only spend its limit.
    pub fn update_check_is_fresh(&self, version: &str, now: f64, within: f64) -> bool {
        let at = self.update_checked_at();
        self.update_checked_for() == version && at > 0.0 && (0.0..within).contains(&(now - at))
    }

    // ---- extensions and integrations ----

    /// The extensions the app already offered to install, so that it asks once
    /// and does not ask again after the person said no (or uninstalled one).
    pub fn extensions_offered(&self) -> Vec<String> {
        unique(
            strings(self.data.get("extensions_offered"))
                .unwrap_or_default()
                .into_iter()
                .filter(|e| is_extension_id(e)),
        )
    }

    /// Remember that `extension` was offered.
    pub fn offered(&mut self, extension: &str) {
        let mut offered = self.extensions_offered();
        if !offered.iter().any(|one| one == extension) {
            offered.push(extension.into());
            self.set("extensions_offered", json!(offered));
        }
    }

    /// When the extensions were last looked at for a newer version, in seconds
    /// since the epoch; 0 when never.
    pub fn extension_updates_checked_at(&self) -> f64 {
        let value = self.number("extension_updates_checked_at");
        if value > 0.0 { value } else { 0.0 }
    }

    pub fn record_extension_updates_check(&mut self, now: f64) {
        self.set("extension_updates_checked_at", now);
    }

    /// The newer versions of extensions that the person was told about, as
    /// `id@version`, so that the window that offers them shows once for each,
    /// not at every start.
    pub fn extension_updates_seen(&self) -> Vec<String> {
        let seen: Vec<String> = strings(self.data.get("extension_updates_seen"))
            .unwrap_or_default()
            .into_iter()
            .filter(|one| one.chars().count() <= 120)
            .map(String::from)
            .collect();
        seen[seen.len().saturating_sub(200)..].to_vec()
    }

    pub fn see_extension_updates(&mut self, keys: &[String]) {
        let all = unique(
            self.extension_updates_seen()
                .iter()
                .map(String::as_str)
                .chain(keys.iter().map(String::as_str)),
        );
        self.set(
            "extension_updates_seen",
            json!(all[all.len().saturating_sub(200)..]),
        );
    }

    /// The preferences of one extension: a mapping that is saved with the rest
    /// of the settings, and that no other extension sees. What the extension
    /// puts in it must be something JSON can hold.
    pub fn extension_data(
        &mut self,
        extension: &str,
    ) -> Result<&mut Map<String, Value>, ClusterError> {
        if !is_extension_id(extension) {
            return Err(ClusterError::Invalid(format!(
                "{extension:?} is not the id of an extension"
            )));
        }
        let all = self.entry_of("extensions");
        let slot = all.entry(extension).or_insert_with(|| json!({}));
        Ok(slot.as_object_mut().expect("an extension keeps a mapping"))
    }

    /// The cloud accounts plugged in: id, cloud, name and the fields that are not
    /// secret. The secrets are never saved.
    pub fn integration_accounts(&self) -> Vec<Value> {
        self.data
            .get("integration_accounts")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    }

    pub fn set_integration_accounts(&mut self, value: &[Value]) {
        let kept = clean_accounts(Some(&Value::Array(value.to_vec())));
        self.set("integration_accounts", kept);
    }
}

/// The values without repeats, in the order they came.
fn unique<'a>(values: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let mut seen = BTreeSet::new();
    values
        .into_iter()
        .filter(|v| seen.insert(*v))
        .map(String::from)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fresh() -> (tempfile::TempDir, Settings) {
        let folder = tempfile::tempdir().unwrap();
        let settings = Settings::at(&folder.path().join("sub").join("settings.json"));
        (folder, settings)
    }

    fn names(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn the_defaults_are_what_the_python_app_starts_with() {
        let (_folder, s) = fresh();
        assert_eq!(
            (
                s.language().as_str(),
                s.timezone().as_str(),
                s.theme().as_str()
            ),
            ("auto", "auto", "dark")
        );
        assert!(
            s.remember_last_context()
                && s.animations()
                && s.check_updates()
                && s.run_in_background()
        );
        assert!(
            !s.write_mode() && !s.debug_logging() && !s.system_title_bar() && !s.wrap_log_lines()
        );
        assert_eq!(
            (
                s.text_size(),
                s.sidebar_width(),
                s.last_screen(),
                s.last_context()
            ),
            (100, 0, (0, String::new()), None)
        );
        assert_eq!(s.write_mode_setting(), crate::writes::WriteMode::Off);
    }

    #[test]
    fn saving_makes_the_folder_and_leaves_no_temporary_file() {
        let (_folder, mut s) = fresh();
        s.set_write_mode(true);
        s.save().unwrap();
        assert!(s.path.is_file());
        assert!(!s.path.with_extension("tmp").exists());
        let again = Settings::at(&s.path);
        assert!(again.write_mode());
        assert_eq!(again.write_mode_setting(), crate::writes::WriteMode::On);
    }

    #[test]
    fn the_setters_choose_a_valid_value_for_what_is_not_one() {
        let (_folder, mut s) = fresh();
        s.set_language("pt_BR");
        assert_eq!(s.language(), "pt_BR");
        for wrong in ["português", "PT", "p", "pt_", "abcd", "pt-BR", ""] {
            s.set_language(wrong);
            assert_eq!(s.language(), "auto", "{wrong}");
        }
        s.set_timezone("America/Sao_Paulo");
        assert_eq!(s.timezone(), "America/Sao_Paulo");
        for wrong in ["Mars/Base", "auto", ""] {
            s.set_timezone(wrong);
            assert_eq!(s.timezone(), "auto", "{wrong}");
        }
        s.set_theme("light");
        assert_eq!(s.theme(), "light");
        s.set_theme("  ");
        assert_eq!(s.theme(), "dark");
        s.set_text_size(130);
        assert_eq!(s.text_size(), 130);
        s.set_text_size(99);
        assert_eq!(s.text_size(), 100);
        s.set_tray_icon("light");
        assert_eq!(s.tray_icon(), "light");
        s.set_tray_icon("neon");
        assert_eq!(s.tray_icon(), "auto");
    }

    #[test]
    fn contexts_have_aliases_namespaces_and_a_default_name() {
        let (_folder, mut s) = fresh();
        assert_eq!(
            s.display_name("arn:aws:eks:us-east-1:123:cluster/shop-prd"),
            "shop-prd"
        );
        assert_eq!(s.display_name("plain"), "plain");
        assert_eq!(s.display_name("trailing/"), "trailing/");
        let aliases = BTreeMap::from([
            ("a".to_string(), " Alpha ".to_string()),
            ("b".to_string(), "  ".to_string()),
        ]);
        s.set_context_aliases(&aliases);
        assert_eq!(s.display_name("a"), "Alpha");
        assert_eq!(s.display_name("b"), "b");
        let namespaces = BTreeMap::from([
            ("a".to_string(), "shop".to_string()),
            ("b".to_string(), "Bad_Name".to_string()),
        ]);
        s.set_default_namespaces(&namespaces);
        assert_eq!(
            (
                s.default_namespace("a").as_str(),
                s.default_namespace("b").as_str()
            ),
            ("shop", "")
        );
        s.set_disabled_contexts(&BTreeSet::from(["z".to_string(), "a".to_string()]));
        assert_eq!(
            s.disabled_contexts().into_iter().collect::<Vec<_>>(),
            ["a", "z"]
        );
    }

    #[test]
    fn namespace_names_are_dns_labels() {
        for ok in ["a", "shop", "a-b", "a1", "0"] {
            assert!(is_namespace_name(ok), "{ok}");
        }
        for wrong in ["", "-a", "a-", "A", "a_b", "a.b", &"a".repeat(64)] {
            assert!(!is_namespace_name(wrong), "{wrong}");
        }
        assert!(is_namespace_name(&"a".repeat(63)));
    }

    #[test]
    fn a_list_remembers_its_sort_columns_and_widths() {
        let (_folder, mut s) = fresh();
        assert_eq!(s.list_sort("pods"), None);
        s.set_list_sort("pods", 2, true);
        assert_eq!(s.list_sort("pods"), Some((2, true)));
        s.set_list_sort("pods", 1, false);
        assert_eq!(s.list_sort("pods"), Some((1, false)));
        s.set_hidden_columns("pods", &BTreeSet::from([3, 1]));
        assert_eq!(
            s.hidden_columns("pods").into_iter().collect::<Vec<_>>(),
            [1, 3]
        );
        assert!(s.hidden_columns("nodes").is_empty());
        s.set_column_width("pods", 0, 5);
        s.set_column_width("pods", 1, 99_999);
        s.set_column_width("pods", 2, 150);
        assert_eq!(
            s.column_widths("pods"),
            BTreeMap::from([(0, MIN_COLUMN), (1, MAX_COLUMN), (2, 150)])
        );
        s.reset_column_widths("pods");
        assert!(s.column_widths("pods").is_empty());
        s.set_pinned_views(&names(&["b", "a", "b"]));
        assert_eq!(s.pinned_views(), ["b", "a"]);
    }

    #[test]
    fn the_screens_opened_last_come_first_and_are_limited() {
        let (_folder, mut s) = fresh();
        for n in 0..12 {
            s.add_recent_screen(&format!("s{n}"));
        }
        s.add_recent_screen("s5");
        let recent = s.recent_screens();
        assert_eq!(recent.len(), MAX_RECENT);
        assert_eq!((recent[0].as_str(), recent[1].as_str()), ("s5", "s11"));
        assert_eq!(recent.iter().filter(|r| r.as_str() == "s5").count(), 1);
    }

    #[test]
    fn the_settings_of_an_extension_are_private_and_need_a_valid_id() {
        let (_folder, mut s) = fresh();
        s.extension_data("kubescope.gabi")
            .unwrap()
            .insert("enabled".into(), json!(true));
        s.extension_data("other.ext")
            .unwrap()
            .insert("k".into(), json!(1));
        assert_eq!(
            s.extension_data("kubescope.gabi").unwrap()["enabled"],
            json!(true)
        );
        assert!(
            s.extension_data("other.ext")
                .unwrap()
                .get("enabled")
                .is_none()
        );
        for wrong in ["", "Bad", "-x", "a b"] {
            assert!(
                matches!(s.extension_data(wrong), Err(ClusterError::Invalid(_))),
                "{wrong}"
            );
        }
        s.offered("a.b");
        s.offered("a.b");
        assert_eq!(s.extensions_offered(), ["a.b"]);
    }

    #[test]
    fn the_extension_updates_seen_are_kept_without_repeats_and_limited_to_the_last_200() {
        let (_folder, mut s) = fresh();
        s.see_extension_updates(&names(&["a@1", "b@1", "a@1"]));
        assert_eq!(s.extension_updates_seen(), ["a@1", "b@1"]);
        let many: Vec<String> = (0..250).map(|n| format!("x@{n}")).collect();
        s.see_extension_updates(&many);
        let seen = s.extension_updates_seen();
        assert_eq!(
            (seen.len(), seen.last().map(String::as_str)),
            (200, Some("x@249"))
        );
        s.record_extension_updates_check(12.5);
        assert_eq!(s.extension_updates_checked_at(), 12.5);
    }

    #[test]
    fn an_update_check_is_fresh_for_the_same_version_within_the_time() {
        let (_folder, mut s) = fresh();
        assert!(!s.update_check_is_fresh("2.14.1", 1000.0, 60.0));
        s.record_update_check("2.14.1", 1000.0);
        assert!(s.update_check_is_fresh("2.14.1", 1030.0, 60.0));
        assert!(
            !s.update_check_is_fresh("2.14.1", 1060.0, 60.0),
            "the limit is not included"
        );
        assert!(!s.update_check_is_fresh("2.15.0", 1030.0, 60.0));
        assert!(
            !s.update_check_is_fresh("2.14.1", 900.0, 60.0),
            "a clock that went back is not fresh"
        );
    }

    #[test]
    fn the_checks_the_person_dismissed_are_remembered() {
        let (_folder, mut s) = fresh();
        assert!(!s.check_dismissed("login_missing:aws"));
        s.dismiss_check("login_missing:aws");
        s.dismiss_check("login_missing:aws");
        assert!(s.check_dismissed("login_missing:aws"));
        assert_eq!(
            s.document()["dismissed_checks"],
            json!(["login_missing:aws"])
        );
    }

    #[test]
    fn the_last_screen_and_the_menu_are_read_tolerantly() {
        let (_folder, mut s) = fresh();
        s.set_last_screen(3, "pods");
        assert_eq!(s.last_screen(), (3, "pods".to_string()));
        s.set_menu_collapsed(&names(&["network", "bogus", "workloads"]));
        assert_eq!(s.menu_collapsed(), ["network", "workloads"]);
        s.set_folded_sections(&names(&["B", "", "A", "B"]));
        assert_eq!(s.folded_sections(), ["A", "B"]);
        s.set_section_order(&names(&["b", "a", "b", ""]));
        assert_eq!(s.section_order(), ["b", "a"]);
        s.set_sidebar_width(100);
        assert_eq!(s.sidebar_width(), 0);
        s.set_sidebar_width(300);
        assert_eq!(s.sidebar_width(), 300);
        s.set_terminal("  alacritty -e ");
        assert_eq!(s.terminal(), "alacritty -e");
    }

    #[test]
    fn kubeconfig_files_and_sign_in_commands_are_trimmed() {
        let (_folder, mut s) = fresh();
        s.set_kubeconfig_files(&names(&[" /a ", "", "/b"]));
        assert_eq!(s.kubeconfig_files(), ["/a", "/b"]);
        s.set_sign_in_commands(&BTreeMap::from([
            (
                " oci ".to_string(),
                " oci session authenticate ".to_string(),
            ),
            ("x".to_string(), " ".to_string()),
        ]));
        assert_eq!(
            s.sign_in_commands(),
            BTreeMap::from([("oci".to_string(), "oci session authenticate".to_string())])
        );
    }

    #[test]
    fn integration_accounts_keep_only_the_fields_that_are_text() {
        let (_folder, mut s) = fresh();
        s.set_integration_accounts(&[
            json!({"id": "a", "provider": "aws", "name": "Prod", "fields": {"profile": "p", "n": 1}}),
            json!({"id": "a", "provider": "aws", "name": "Dup"}),
            json!("junk"),
        ]);
        let accounts = s.integration_accounts();
        assert_eq!(accounts.len(), 1);
        assert_eq!(accounts[0]["fields"], json!({"profile": "p"}));
    }

    #[test]
    fn the_shortcuts_always_have_every_known_action() {
        let (_folder, mut s) = fresh();
        let mut pressed = Map::new();
        pressed.insert("refresh".into(), json!(" F9 "));
        s.set_shortcuts(&pressed);
        let shortcuts = s.shortcuts();
        assert_eq!(shortcuts["refresh"], "F9");
        assert_eq!(shortcuts["pods"], "Ctrl+P");
    }
}
