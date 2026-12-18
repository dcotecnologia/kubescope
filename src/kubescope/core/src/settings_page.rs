//! The General tab of the Settings page: the choices of the person, read from `Settings` into
//! the form and saved back from it.
//!
//! The page talks to the window through `Form`, so what it does can be tested without Qt.

use crate::ClusterError;
use crate::settings::{Settings, TEXT_SIZES, TRAY_ICONS, default_context_name};
use crate::shortcuts;
use serde_json::{Map, Value};

/// The widget that holds the page.
const HOST: &str = "settingsHost/";

/// A choice of a combo box: what it shows and the value it stands for.
pub type Entry = (String, String);

/// What the page needs from the window.
pub trait Form {
    fn set_checked(&self, name: &str, checked: bool) -> bool;
    fn is_checked(&self, name: &str) -> Option<bool>;
    fn set_combo(&self, name: &str, entries: &[Entry], selected: &str) -> bool;
    fn combo_value(&self, name: &str) -> String;
    fn set_table(
        &self,
        name: &str,
        cells: &[String],
        columns: i32,
        check_column: i32,
        read_only: i32,
    ) -> bool;
    fn table_cell(&self, name: &str, row: i32, column: i32) -> String;
    fn table_rows(&self, name: &str) -> i32;
    fn set_list(&self, name: &str, items: &[String]) -> bool;
    fn list_items(&self, name: &str) -> Vec<String>;
    fn set_visible(&self, name: &str, visible: bool) -> bool;
}

impl Form for kubescope_ui::MainWindow {
    fn set_checked(&self, name: &str, checked: bool) -> bool {
        kubescope_ui::MainWindow::set_checked(self, name, checked)
    }

    fn is_checked(&self, name: &str) -> Option<bool> {
        kubescope_ui::MainWindow::is_checked(self, name)
    }

    fn set_combo(&self, name: &str, entries: &[Entry], selected: &str) -> bool {
        kubescope_ui::MainWindow::set_combo(self, name, entries, selected)
    }

    fn combo_value(&self, name: &str) -> String {
        kubescope_ui::MainWindow::combo_value(self, name)
    }

    fn set_table(
        &self,
        name: &str,
        cells: &[String],
        columns: i32,
        check_column: i32,
        read_only: i32,
    ) -> bool {
        kubescope_ui::MainWindow::set_table(self, name, cells, columns, check_column, read_only)
    }

    fn table_cell(&self, name: &str, row: i32, column: i32) -> String {
        kubescope_ui::MainWindow::table_cell(self, name, row, column)
    }

    fn table_rows(&self, name: &str) -> i32 {
        kubescope_ui::MainWindow::table_rows(self, name)
            .and_then(|rows| i32::try_from(rows).ok())
            .unwrap_or(0)
    }

    fn set_list(&self, name: &str, items: &[String]) -> bool {
        kubescope_ui::MainWindow::set_list(self, name, items)
    }

    fn list_items(&self, name: &str) -> Vec<String> {
        kubescope_ui::MainWindow::list_items(self, name)
    }

    fn set_visible(&self, name: &str, visible: bool) -> bool {
        kubescope_ui::MainWindow::set_visible(self, name, visible)
    }
}

/// The lists the combo boxes offer; the window knows them, the settings do not.
#[derive(Debug, Clone, Default)]
pub struct Options {
    pub languages: Vec<Entry>,
    pub themes: Vec<Entry>,
    pub terminals: Vec<Entry>,
    pub timezones: Vec<Entry>,
    /// The contexts of the kubeconfig, in the order the table lists them.
    pub contexts: Vec<String>,
}

/// The check boxes of the form and the setting each one holds.
fn checks(settings: &Settings) -> [(&'static str, bool); 8] {
    [
        ("rememberCheck", settings.remember_last_context()),
        ("debugCheck", settings.debug_logging()),
        ("updatesCheck", settings.check_updates()),
        ("writeModeCheck", settings.write_mode()),
        ("backgroundCheck", settings.run_in_background()),
        ("titleBarCheck", settings.system_title_bar()),
        ("animationsCheck", settings.animations()),
        ("welcomeCheck", !settings.welcome_dismissed()),
    ]
}

fn name(widget: &str) -> String {
    format!("{HOST}{widget}")
}

fn sizes() -> Vec<Entry> {
    TEXT_SIZES
        .iter()
        .map(|percent| (format!("{percent}%"), percent.to_string()))
        .collect()
}

fn tray_icons(translate: &dyn Fn(&str) -> String) -> Vec<Entry> {
    let labels = ["Automatic", "Original", "Light", "Dark"];
    TRAY_ICONS
        .iter()
        .zip(labels)
        .map(|(value, label)| (translate(label), (*value).to_string()))
        .collect()
}

/// Puts the saved choices in the form.
pub fn load(
    form: &dyn Form,
    settings: &Settings,
    options: &Options,
    translate: &dyn Fn(&str) -> String,
) {
    for (widget, checked) in checks(settings) {
        form.set_checked(&name(widget), checked);
    }
    form.set_combo(
        &name("languageCombo"),
        &options.languages,
        &settings.language(),
    );
    form.set_combo(&name("themeCombo"), &options.themes, &settings.theme());
    form.set_combo(
        &name("textSizeCombo"),
        &sizes(),
        &settings.text_size().to_string(),
    );
    form.set_combo(
        &name("trayIconCombo"),
        &tray_icons(translate),
        &settings.tray_icon(),
    );
    form.set_combo(
        &name("terminalCombo"),
        &options.terminals,
        &settings.terminal(),
    );
    form.set_combo(
        &name("timezoneCombo"),
        &options.timezones,
        &settings.timezone(),
    );
    load_clusters(form, settings, &options.contexts);
    show_shortcuts(form, &settings.shortcuts_or_defaults());
}

const SHORTCUT_LABELS: [&str; 14] = [
    "Refresh",
    "Refresh (second shortcut)",
    "Go to the cluster overview",
    "Go to Pods",
    "Go to Deployments",
    "Go to Services",
    "Go to Settings",
    "Filter the list",
    "Switch cluster",
    "Show the shortcuts",
    "Open the details of the row",
    "Open the details of the row (second shortcut)",
    "Edit the row",
    "Delete the row",
];

const FIXED_LABELS: [&str; 3] = [
    "Find in a text, like the details or the logs",
    "Close the panel or the search of a text",
    "Send a message to the assistant (Shift+Enter: new line)",
];

/// The defaults of every shortcut of the app, as the reset button puts them back.
pub fn default_shortcuts() -> Map<String, Value> {
    shortcuts::clean(None)
}

/// Fills the table of shortcuts: the ones that can change, then the fixed ones.
pub fn show_shortcuts(form: &dyn Form, keys: &Map<String, Value>) {
    let mut cells = Vec::new();
    for ((action, _), label) in shortcuts::DEFAULTS.iter().zip(SHORTCUT_LABELS) {
        cells.push(label.to_string());
        cells.push(
            keys.get(*action)
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
        );
    }
    for ((_, key), label) in shortcuts::FIXED.iter().zip(FIXED_LABELS) {
        cells.push(label.to_string());
        cells.push((*key).to_string());
    }
    form.set_table(&name("shortcutsTable"), &cells, 2, -1, 1);
}

/// The keys in the table; an error text when two actions share one.
fn shortcuts_of_form(form: &dyn Form, settings: &Settings) -> Result<Map<String, Value>, String> {
    let table = name("shortcutsTable");
    let mut chosen = settings.shortcuts_or_defaults();
    for (row, (action, _)) in shortcuts::DEFAULTS.iter().enumerate() {
        let row = i32::try_from(row).unwrap_or(i32::MAX);
        let key = form.table_cell(&table, row, 1).trim().to_string();
        chosen.insert((*action).to_string(), Value::String(key));
    }
    match shortcuts::duplicate(&chosen) {
        Some(key) => Err(format!("{key} is used by two shortcuts.")),
        None => Ok(chosen),
    }
}

/// The columns of the table of contexts: name, alias, default namespace, connected.
const CONTEXT_COLUMNS: i32 = 4;

fn load_clusters(form: &dyn Form, settings: &Settings, contexts: &[String]) {
    let aliases = settings.context_aliases();
    let disabled = settings.disabled_contexts();
    let mut cells = Vec::new();
    for context in contexts {
        cells.push(context.clone());
        cells.push(
            aliases
                .get(context)
                .cloned()
                .unwrap_or_else(|| default_context_name(context)),
        );
        cells.push(settings.default_namespace(context));
        cells.push(if disabled.contains(context) { "0" } else { "1" }.to_string());
    }
    form.set_table(&name("contextsTable"), &cells, CONTEXT_COLUMNS, 3, 1);
    let files = settings.kubeconfig_files();
    let commands: Vec<String> = settings
        .sign_in_commands()
        .into_iter()
        .flat_map(|(program, command)| [program, command])
        .collect();
    form.set_table(&name("loginTable"), &commands, 2, -1, 0);
    form.set_visible(&name("loginTable"), !commands.is_empty());
    form.set_visible(&name("loginRemoveButton"), !commands.is_empty());
    form.set_list(&name("kubeconfigList"), &files);
    form.set_visible(&name("kubeconfigList"), !files.is_empty());
    form.set_visible(&name("kubeconfigRemoveButton"), !files.is_empty());
}

/// Takes the contexts and the kubeconfig files of the form into the settings.
fn save_clusters(form: &dyn Form, settings: &mut Settings, contexts: &[String]) {
    let table = name("contextsTable");
    let mut aliases = settings.context_aliases();
    let mut namespaces = settings.context_namespaces();
    let mut disabled = settings.disabled_contexts();
    for (row, context) in contexts.iter().enumerate() {
        let row = i32::try_from(row).unwrap_or(i32::MAX);
        let alias = form.table_cell(&table, row, 1);
        if alias == default_context_name(context) || alias.trim().is_empty() {
            aliases.remove(context); // the name it has anyway is not an alias
        } else {
            aliases.insert(context.clone(), alias);
        }
        namespaces.insert(
            context.clone(),
            form.table_cell(&table, row, 2).trim().to_string(),
        );
        if form.table_cell(&table, row, 3) == "1" {
            disabled.remove(context);
        } else {
            disabled.insert(context.clone());
        }
    }
    settings.set_context_aliases(&aliases);
    settings.set_default_namespaces(&namespaces);
    settings.set_disabled_contexts(&disabled);
    let mut commands = std::collections::BTreeMap::new();
    for row in 0..form.table_rows(&name("loginTable")) {
        let program = form.table_cell(&name("loginTable"), row, 0);
        let command = form.table_cell(&name("loginTable"), row, 1);
        if !program.trim().is_empty() && !command.trim().is_empty() {
            commands.insert(program.trim().to_string(), command.trim().to_string());
        }
    }
    settings.set_sign_in_commands(&commands);
    settings.set_kubeconfig_files(&form.list_items(&name("kubeconfigList")));
}

/// Takes the choices of the form into the settings and saves them.
pub fn save(
    form: &dyn Form,
    settings: &mut Settings,
    contexts: &[String],
) -> Result<(), ClusterError> {
    // two actions on one key are refused before anything changes
    let keys = if form.table_rows(&name("shortcutsTable")) > 0 {
        Some(shortcuts_of_form(form, settings).map_err(ClusterError::Invalid)?)
    } else {
        None
    };
    let checked = |widget: &str| form.is_checked(&name(widget));
    if let Some(value) = checked("rememberCheck") {
        settings.set_remember_last_context(value);
    }
    if let Some(value) = checked("debugCheck") {
        settings.set_debug_logging(value);
    }
    if let Some(value) = checked("updatesCheck") {
        settings.set_check_updates(value);
    }
    if let Some(value) = checked("writeModeCheck") {
        settings.set_write_mode(value);
    }
    if let Some(value) = checked("backgroundCheck") {
        settings.set_run_in_background(value);
    }
    if let Some(value) = checked("titleBarCheck") {
        settings.set_system_title_bar(value);
    }
    if let Some(value) = checked("animationsCheck") {
        settings.set_animations(value);
    }
    if let Some(value) = checked("welcomeCheck") {
        settings.set_welcome_dismissed(!value);
    }
    let combo = |widget: &str| form.combo_value(&name(widget));
    let language = combo("languageCombo");
    if !language.is_empty() {
        settings.set_language(&language);
    }
    let theme = combo("themeCombo");
    if !theme.is_empty() {
        settings.set_theme(&theme);
    }
    if let Ok(percent) = combo("textSizeCombo").parse::<i64>() {
        settings.set_text_size(percent);
    }
    let tray = combo("trayIconCombo");
    if !tray.is_empty() {
        settings.set_tray_icon(&tray);
    }
    settings.set_terminal(&combo("terminalCombo"));
    let zone = combo("timezoneCombo");
    if !zone.is_empty() {
        settings.set_timezone(&zone);
    }
    save_clusters(form, settings, contexts);
    if let Some(keys) = keys {
        settings.set_shortcuts(&keys);
    }
    settings.save()
}

/// The zones of the combo box: the local time, then every zone by name.
pub fn timezone_entries(local: &str) -> Vec<Entry> {
    let mut entries = vec![(local.to_string(), "auto".to_string())];
    entries.extend(
        chrono_tz::TZ_VARIANTS
            .iter()
            .map(|zone| (zone.name().to_string(), zone.name().to_string())),
    );
    entries
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::collections::BTreeMap;

    #[derive(Default)]
    struct Fake {
        checks: RefCell<BTreeMap<String, bool>>,
        combos: RefCell<BTreeMap<String, String>>,
        cells: RefCell<BTreeMap<(String, i32, i32), String>>,
        lists: RefCell<Vec<String>>,
    }

    impl Form for Fake {
        fn set_checked(&self, name: &str, checked: bool) -> bool {
            self.checks.borrow_mut().insert(name.into(), checked);
            true
        }
        fn is_checked(&self, name: &str) -> Option<bool> {
            self.checks.borrow().get(name).copied()
        }
        fn set_combo(&self, name: &str, entries: &[Entry], selected: &str) -> bool {
            let chosen = entries
                .iter()
                .find(|(_, value)| value == selected)
                .or_else(|| entries.first())
                .map(|(_, value)| value.clone())
                .unwrap_or_default();
            self.combos.borrow_mut().insert(name.into(), chosen);
            true
        }
        fn combo_value(&self, name: &str) -> String {
            self.combos.borrow().get(name).cloned().unwrap_or_default()
        }
        fn set_table(&self, table: &str, cells: &[String], columns: i32, _: i32, _: i32) -> bool {
            for (index, cell) in cells.iter().enumerate() {
                let index = i32::try_from(index).unwrap();
                self.cells.borrow_mut().insert(
                    (table.into(), index / columns, index % columns),
                    cell.clone(),
                );
            }
            true
        }
        fn table_cell(&self, table: &str, row: i32, column: i32) -> String {
            self.cells
                .borrow()
                .get(&(table.to_string(), row, column))
                .cloned()
                .unwrap_or_default()
        }
        fn table_rows(&self, table: &str) -> i32 {
            self.cells
                .borrow()
                .keys()
                .filter(|(name, _, _)| name == table)
                .map(|(_, row, _)| row + 1)
                .max()
                .unwrap_or(0)
        }
        fn set_list(&self, _: &str, items: &[String]) -> bool {
            *self.lists.borrow_mut() = items.to_vec();
            true
        }
        fn list_items(&self, _: &str) -> Vec<String> {
            self.lists.borrow().clone()
        }
        fn set_visible(&self, _: &str, _: bool) -> bool {
            true
        }
    }

    fn options() -> Options {
        let pair = |a: &str, b: &str| (a.to_string(), b.to_string());
        Options {
            languages: vec![pair("Automatic", "auto"), pair("English", "en")],
            themes: vec![pair("Light", "light"), pair("Dark", "dark")],
            terminals: vec![pair("Automatic", "")],
            timezones: timezone_entries("Local time"),
            contexts: vec!["arn:aws:eks:us-east-1:1:cluster/shop".into(), "kind".into()],
        }
    }

    fn settings() -> (tempfile::TempDir, Settings) {
        let folder = tempfile::tempdir().unwrap();
        let settings = Settings::at(&folder.path().join("settings.json"));
        (folder, settings)
    }

    #[test]
    fn the_form_shows_what_was_saved() {
        let (_folder, mut settings) = settings();
        settings.set_theme("dark");
        settings.set_text_size(130);
        settings.set_debug_logging(true);
        let form = Fake::default();
        load(&form, &settings, &options(), &|text| text.to_string());
        assert_eq!(form.is_checked("settingsHost/debugCheck"), Some(true));
        assert_eq!(form.combo_value("settingsHost/themeCombo"), "dark");
        assert_eq!(form.combo_value("settingsHost/textSizeCombo"), "130");
        assert_eq!(form.combo_value("settingsHost/trayIconCombo"), "auto");
    }

    #[test]
    fn what_the_person_changes_is_saved() {
        let (folder, mut settings) = settings();
        let form = Fake::default();
        load(&form, &settings, &options(), &|text| text.to_string());
        form.set_checked("settingsHost/debugCheck", true);
        form.set_checked("settingsHost/welcomeCheck", false);
        form.set_combo(
            "settingsHost/themeCombo",
            &[("Dark".into(), "dark".into())],
            "dark",
        );
        save(&form, &mut settings, &options().contexts).unwrap();
        let mut again = Settings::at(&folder.path().join("settings.json"));
        again.load();
        assert!(again.debug_logging());
        assert!(again.welcome_dismissed());
        assert_eq!(again.theme(), "dark");
    }

    #[test]
    fn the_contexts_are_named_and_switched_off_from_the_table() {
        let (folder, mut settings) = settings();
        let contexts = options().contexts;
        let form = Fake::default();
        load(&form, &settings, &options(), &|text| text.to_string());
        assert_eq!(form.table_cell("settingsHost/contextsTable", 0, 1), "shop");
        assert_eq!(form.table_cell("settingsHost/contextsTable", 0, 3), "1");
        form.cells.borrow_mut().insert(
            ("settingsHost/contextsTable".into(), 0, 1),
            "Shop prod".into(),
        );
        form.cells
            .borrow_mut()
            .insert(("settingsHost/contextsTable".into(), 1, 2), "dev".into());
        form.cells
            .borrow_mut()
            .insert(("settingsHost/contextsTable".into(), 1, 3), "0".into());
        save(&form, &mut settings, &contexts).unwrap();
        let mut again = Settings::at(&folder.path().join("settings.json"));
        again.load();
        assert_eq!(again.display_name(&contexts[0]), "Shop prod");
        assert_eq!(again.default_namespace("kind"), "dev");
        assert!(again.disabled_contexts().contains("kind"));
        assert!(!again.context_aliases().contains_key("kind"));
        assert!(again.sign_in_commands().is_empty());
    }

    #[test]
    fn the_sign_in_commands_come_and_go_with_the_table() {
        let (_folder, mut settings) = settings();
        settings.set_sign_in_commands(&[("aws".to_string(), "aws sso login".to_string())].into());
        let form = Fake::default();
        load(&form, &settings, &options(), &|text| text.to_string());
        assert_eq!(
            form.table_cell("settingsHost/loginTable", 0, 1),
            "aws sso login"
        );
        form.set_table(
            "settingsHost/loginTable",
            &["az".into(), " ".into()],
            2,
            -1,
            0,
        );
        form.cells
            .borrow_mut()
            .remove(&("settingsHost/loginTable".to_string(), 1, 0));
        save(&form, &mut settings, &[]).unwrap();
        assert!(settings.sign_in_commands().is_empty());
    }

    #[test]
    fn two_actions_on_one_key_are_refused_and_nothing_changes() {
        let (_folder, mut settings) = settings();
        let form = Fake::default();
        load(&form, &settings, &options(), &|text| text.to_string());
        form.set_checked("settingsHost/debugCheck", true);
        form.cells.borrow_mut().insert(
            ("settingsHost/shortcutsTable".into(), 1, 1),
            "Ctrl+R".into(),
        );
        let refused = save(&form, &mut settings, &[]).unwrap_err();
        assert_eq!(refused.to_string(), "Ctrl+R is used by two shortcuts.");
        assert!(!settings.debug_logging());
    }

    #[test]
    fn the_shortcuts_load_with_their_defaults_and_save_back() {
        let (_folder, mut settings) = settings();
        let form = Fake::default();
        load(&form, &settings, &options(), &|text| text.to_string());
        assert_eq!(
            form.table_cell("settingsHost/shortcutsTable", 0, 1),
            "Ctrl+R"
        );
        assert_eq!(
            form.table_cell("settingsHost/shortcutsTable", 14, 1),
            "Ctrl+F"
        );
        form.cells.borrow_mut().insert(
            ("settingsHost/shortcutsTable".into(), 3, 1),
            "Ctrl+Alt+P".into(),
        );
        save(&form, &mut settings, &[]).unwrap();
        assert_eq!(settings.shortcuts_or_defaults()["pods"], "Ctrl+Alt+P");
        show_shortcuts(&form, &default_shortcuts());
        assert_eq!(
            form.table_cell("settingsHost/shortcutsTable", 3, 1),
            "Ctrl+P"
        );
    }

    #[test]
    fn a_form_without_a_widget_leaves_the_setting_alone() {
        let (_folder, mut settings) = settings();
        settings.set_debug_logging(true);
        save(&Fake::default(), &mut settings, &[]).unwrap();
        assert!(settings.debug_logging());
    }

    #[test]
    fn the_zones_start_with_the_local_time() {
        let entries = timezone_entries("Local time");
        assert_eq!(entries[0], ("Local time".to_string(), "auto".to_string()));
        assert!(
            entries
                .iter()
                .any(|(_, value)| value == "America/Sao_Paulo")
        );
    }
}
