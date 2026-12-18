//! The General tab of the Settings page: the choices of the person, read from `Settings` into
//! the form and saved back from it.
//!
//! The page talks to the window through `Form`, so what it does can be tested without Qt.

use crate::ClusterError;
use crate::settings::{Settings, TEXT_SIZES, TRAY_ICONS};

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
}

/// The lists the combo boxes offer; the window knows them, the settings do not.
#[derive(Debug, Clone, Default)]
pub struct Options {
    pub languages: Vec<Entry>,
    pub themes: Vec<Entry>,
    pub terminals: Vec<Entry>,
    pub timezones: Vec<Entry>,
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
}

/// Takes the choices of the form into the settings and saves them.
pub fn save(form: &dyn Form, settings: &mut Settings) -> Result<(), ClusterError> {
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
    }

    fn options() -> Options {
        let pair = |a: &str, b: &str| (a.to_string(), b.to_string());
        Options {
            languages: vec![pair("Automatic", "auto"), pair("English", "en")],
            themes: vec![pair("Light", "light"), pair("Dark", "dark")],
            terminals: vec![pair("Automatic", "")],
            timezones: timezone_entries("Local time"),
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
        save(&form, &mut settings).unwrap();
        let mut again = Settings::at(&folder.path().join("settings.json"));
        again.load();
        assert!(again.debug_logging());
        assert!(again.welcome_dismissed());
        assert_eq!(again.theme(), "dark");
    }

    #[test]
    fn a_form_without_a_widget_leaves_the_setting_alone() {
        let (_folder, mut settings) = settings();
        settings.set_debug_logging(true);
        save(&Fake::default(), &mut settings).unwrap();
        assert!(settings.debug_logging());
    }

    #[test]
    fn the_zones_start_with_the_local_time() {
        let entries = timezone_entries("Local time");
        assert_eq!(entries[0], ("Local time".to_string(), "auto".to_string()));
        assert!(entries.iter().any(|(_, value)| value == "America/Sao_Paulo"));
    }
}
