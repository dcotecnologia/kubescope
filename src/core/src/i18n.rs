//! Language handling, ported from `kubescope.i18n`: source strings are English,
//! the other languages are JSON files: the ones that ship with the app, and any
//! in the `languages` folder of the settings, which add a language or replace a
//! shipped one by its code.
//!
//! What needs Qt stays out of here (the `QTranslator`, the translations of Qt's
//! own dialogs and the layout direction): the window asks for the texts and the
//! direction through `Languages`. The English name of a language and the
//! locale of the system come from Qt in the app, so they are parameters, with
//! `builtin_english_name` and `system_locale` for what runs without it.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::paths::config_directory;

/// The language of the source texts.
pub const ENGLISH: &str = "en_US";

/// System locales that use a language file of another territory.
const LOCALE_ALIASES: [(&str, &str); 2] = [("zh_HK", "zh_TW"), ("zh_MO", "zh_TW")];

/// context -> English text -> translation.
pub type Strings = BTreeMap<String, BTreeMap<String, String>>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Language {
    /// In the language itself.
    pub name: String,
    pub right_to_left: bool,
    pub strings: Strings,
}

impl Language {
    /// The translation of a text, `None` when it has none, so the English shows.
    pub fn translate(&self, context: &str, source_text: &str) -> Option<&str> {
        self.strings
            .get(context)?
            .get(source_text)
            .map(String::as_str)
    }
}

/// A language from its JSON document; the error says why it is not one.
pub fn parse_language(document: &Value) -> Result<Language, String> {
    let object = document.as_object().ok_or("it is not an object")?;
    let name = object
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .ok_or("it has no name")?;
    let strings = object
        .get("strings")
        .and_then(Value::as_object)
        .ok_or("it has no strings")?;
    let strings: Strings = strings
        .iter()
        .filter_map(|(context, texts)| {
            let texts: BTreeMap<String, String> = texts
                .as_object()?
                .iter()
                .filter_map(|(text, translation)| {
                    translation
                        .as_str()
                        .filter(|t| !t.is_empty())
                        .map(|t| (text.clone(), t.to_string()))
                })
                .collect();
            Some((context.clone(), texts))
        })
        .collect();
    Ok(Language {
        name: name.into(),
        right_to_left: object.get("rtl") == Some(&Value::Bool(true)),
        strings,
    })
}

/// The languages the app has, read from the folders when first asked.
#[derive(Debug, Clone)]
pub struct Languages {
    bundled: PathBuf,
    user: PathBuf,
    /// extension id -> its `languages` folder, in the order they were added
    extensions: Vec<(String, PathBuf)>,
    cache: Option<Vec<(String, Language)>>,
    /// What was skipped, and why: a file that is not a language.
    pub warnings: Vec<String>,
}

/// The folder of the languages of the person, in the config folder.
pub fn languages_directory() -> PathBuf {
    config_directory().join("languages")
}

/// Puts a language in a list: it replaces the one of the same code, keeping its
/// place, or goes last.
fn put(into: &mut Vec<(String, Language)>, code: String, language: Language) {
    match into.iter_mut().find(|(existing, _)| *existing == code) {
        Some(slot) => slot.1 = language,
        None => into.push((code, language)),
    }
}

impl Languages {
    /// `bundled` is the folder of the languages that ship with the app.
    pub fn new(bundled: &Path) -> Self {
        Self::in_folders(bundled, &languages_directory())
    }

    pub fn in_folders(bundled: &Path, user: &Path) -> Self {
        Self {
            bundled: bundled.into(),
            user: user.into(),
            extensions: Vec::new(),
            cache: None,
            warnings: Vec::new(),
        }
    }

    fn read_folder(&mut self, directory: &Path, into: &mut Vec<(String, Language)>) {
        let Ok(entries) = std::fs::read_dir(directory) else {
            return;
        };
        let mut paths: Vec<PathBuf> = entries
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().is_some_and(|x| x == "json"))
            .collect();
        paths.sort();
        for path in paths {
            let Some(code) = path.file_stem().and_then(|s| s.to_str()).map(String::from) else {
                continue;
            };
            // English is the source
            if code.split('_').next().unwrap_or("").to_lowercase() == "en" {
                continue;
            }
            let read = std::fs::read_to_string(&path)
                .map_err(|e| e.to_string())
                .and_then(|text| serde_json::from_str::<Value>(&text).map_err(|e| e.to_string()))
                .and_then(|document| parse_language(&document));
            match read {
                Ok(language) => put(into, code, language),
                Err(error) => {
                    let name = path
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    self.warnings
                        .push(format!("Skipping language {name}: {error}"));
                }
            }
        }
    }

    /// Take the translations of an extension (the JSON files of its `languages`
    /// folder, with contexts of its own) into the languages of the app, or take
    /// them back with `None`; true when that changed something.
    pub fn set_extension_languages(&mut self, extension: &str, folder: Option<&Path>) -> bool {
        let position = self.extensions.iter().position(|(id, _)| id == extension);
        let changed = match folder.filter(|f| f.is_dir()) {
            None => position.map(|p| self.extensions.remove(p)).is_some(),
            Some(folder) => match position {
                Some(p) => {
                    let changed = self.extensions[p].1 != folder;
                    self.extensions[p].1 = folder.into();
                    changed
                }
                None => {
                    self.extensions.push((extension.into(), folder.into()));
                    true
                }
            },
        };
        if changed {
            self.reload();
        }
        changed
    }

    /// The texts of the extensions, in the languages the app has; a context of
    /// the app is never replaced by one of an extension.
    fn add_extensions(&mut self, into: &mut [(String, Language)]) {
        for (_, folder) in self.extensions.clone() {
            let mut found = Vec::new();
            self.read_folder(&folder, &mut found);
            for (code, extra) in found {
                let Some((_, own)) = into.iter_mut().find(|(known, _)| *known == code) else {
                    continue;
                };
                let mut merged = extra.strings;
                merged.extend(std::mem::take(&mut own.strings));
                own.strings = merged;
            }
        }
    }

    /// The languages besides English: the ones that ship with the app, and the
    /// files of the languages folder on top of them, which win by code, with the
    /// texts of the extensions that are loaded.
    pub fn all(&mut self) -> &[(String, Language)] {
        if self.cache.is_none() {
            let mut found = Vec::new();
            let (bundled, user) = (self.bundled.clone(), self.user.clone());
            self.read_folder(&bundled, &mut found);
            self.read_folder(&user, &mut found);
            self.add_extensions(&mut found);
            self.cache = Some(found);
        }
        self.cache.as_deref().unwrap_or_default()
    }

    pub fn get(&mut self, code: &str) -> Option<&Language> {
        self.all()
            .iter()
            .find(|(known, _)| known == code)
            .map(|(_, language)| language)
    }

    /// Read the folders again, after a file was added or edited.
    pub fn reload(&mut self) {
        self.cache = None;
    }

    /// Every language by code, each named in itself, English first.
    pub fn available(&mut self) -> Vec<(String, String)> {
        let mut available = vec![(ENGLISH.to_string(), "English".to_string())];
        available.extend(
            self.all()
                .iter()
                .map(|(code, language)| (code.clone(), language.name.clone())),
        );
        available
    }

    /// The language to use for a stored choice; see `resolve_language`.
    pub fn resolve(&mut self, choice: &str, system: &str) -> String {
        let codes: Vec<String> = self.available().into_iter().map(|(code, _)| code).collect();
        resolve_language(choice, &codes, system)
    }

    /// The English name of the language in use for a stored choice, such as
    /// "Portuguese"; the name the language file gives when `english_name` does
    /// not know it.
    pub fn language_name(
        &mut self,
        choice: &str,
        system: &str,
        english_name: &dyn Fn(&str) -> String,
    ) -> String {
        let code = self.resolve(choice, system);
        if code == ENGLISH {
            return "English".into();
        }
        let known = english_name(&code);
        if !known.is_empty() {
            return known;
        }
        self.available()
            .into_iter()
            .find(|(c, _)| *c == code)
            .map(|(_, name)| name)
            .unwrap_or_default()
    }

    /// The languages for a list: English first, then the others by their
    /// English name, each shown as its own name followed by the English one, so
    /// a language can be found without reading its script.
    pub fn choices(&mut self, english_name: &dyn Fn(&str) -> String) -> Vec<(String, String)> {
        let mut named: Vec<(String, String, String)> = self
            .available()
            .into_iter()
            .filter(|(code, _)| code != ENGLISH)
            .map(|(code, name)| {
                let english = english_name(&code);
                let known = !english.is_empty() && english != name;
                let label = if known {
                    format!("{name} · {english}")
                } else {
                    name.clone()
                };
                (if known { english } else { name }, code, label)
            })
            .collect();
        named.sort_by_key(|(key, _, _)| key.to_lowercase());
        let mut choices = vec![(ENGLISH.to_string(), "English".to_string())];
        choices.extend(named.into_iter().map(|(_, code, label)| (code, label)));
        choices
    }

    /// The English name of every language of the app, English first, then in
    /// alphabetical order: "Portuguese (Brazil)", "Chinese (Taiwan)".
    pub fn english_names(&mut self, english_name: &dyn Fn(&str) -> String) -> Vec<String> {
        let mut others: Vec<String> = self
            .available()
            .into_iter()
            .filter(|(code, _)| code != ENGLISH)
            .map(|(code, name)| {
                Some(english_name(&code))
                    .filter(|n| !n.is_empty())
                    .unwrap_or(name)
            })
            .collect();
        others.sort_by_key(|name| name.to_lowercase());
        let mut names = vec!["English".to_string()];
        names.extend(others);
        names
    }
}

/// A language of the app that is the language of a code in another territory:
/// `pt` and `pt_PT` read `pt_BR`.
fn same_language<'a>(code: &str, available: &'a [String]) -> Option<&'a str> {
    let base = code.split('_').next().unwrap_or("").to_lowercase();
    available
        .iter()
        .map(String::as_str)
        .find(|other| other.split('_').next().unwrap_or("").to_lowercase() == base)
}

/// Map a stored choice ("auto", "en_US", "pt_BR", or a code from an older
/// version such as "en" or "pt") to a supported language code, among
/// `available`. A language the app has only for another territory is used for
/// the territories it lacks, so a computer set to Portuguese of Portugal reads
/// Brazilian Portuguese. `system` is the locale of the system, like `pt_BR`.
pub fn resolve_language(choice: &str, available: &[String], system: &str) -> String {
    if available.iter().any(|code| code == choice) {
        return choice.into();
    }
    if let Some(same) = same_language(choice, available) {
        return same.into();
    }
    let alias = LOCALE_ALIASES
        .iter()
        .find(|(from, _)| *from == system)
        .map_or("", |(_, to)| *to);
    let base = system.split('_').next().unwrap_or("").to_lowercase();
    let candidates = [
        system,
        alias,
        &base,
        same_language(system, available).unwrap_or(""),
    ];
    for candidate in candidates {
        if available.iter().any(|code| code == candidate) {
            return candidate.into();
        }
    }
    ENGLISH.into()
}

/// The locale of the system, like `pt_BR`, from the variables of the
/// environment given: the first of `LC_ALL`, `LC_MESSAGES` and `LANG` that is
/// set, without its encoding or modifier. `C` is what a system with no locale
/// is.
pub fn system_locale_from(variable: impl Fn(&str) -> Option<String>) -> String {
    let chosen = ["LC_ALL", "LC_MESSAGES", "LANG"]
        .iter()
        .filter_map(|name| variable(name))
        .find(|v| !v.is_empty());
    let Some(value) = chosen else {
        return "C".into();
    };
    let name = value.split(['.', '@']).next().unwrap_or("");
    if name.is_empty() || name == "POSIX" {
        "C".into()
    } else {
        name.into()
    }
}

pub fn system_locale() -> String {
    system_locale_from(|name| std::env::var(name).ok())
}

/// The English name of a language, with the territory for a code such as
/// `zh_TW`; empty when it is not one the app knows. In the app Qt gives these
/// names; this is the same for the languages that ship with it.
pub fn builtin_english_name(code: &str) -> String {
    let (language, territory) = match code.split_once('_') {
        Some((language, territory)) => (language, Some(territory)),
        None => (code, None),
    };
    let name = match language {
        "ar" => "Arabic",
        "de" => "German",
        "en" => "English",
        "es" => "Spanish",
        "fa" => "Persian",
        "fr" => "French",
        "he" => "Hebrew",
        "hi" => "Hindi",
        "id" => "Indonesian",
        "it" => "Italian",
        "ja" => "Japanese",
        "ko" => "Korean",
        "nl" => "Dutch",
        "pl" => "Polish",
        "pt" => "Portuguese",
        "ru" => "Russian",
        "th" => "Thai",
        "tr" => "Turkish",
        "uk" => "Ukrainian",
        "vi" => "Vietnamese",
        "zh" => "Chinese",
        _ => return String::new(),
    };
    match territory {
        None => name.into(),
        Some(territory) => {
            let territory = match territory {
                "AR" => "Argentina",
                "AT" => "Austria",
                "BR" => "Brazil",
                "CA" => "Canada",
                "CH" => "Switzerland",
                "CN" => "China",
                "DE" => "Germany",
                "ES" => "Spain",
                "FR" => "France",
                "GB" => "United Kingdom",
                "HK" => "Hong Kong",
                "IN" => "India",
                "MO" => "Macao",
                "MX" => "Mexico",
                "PT" => "Portugal",
                "TW" => "Taiwan",
                "US" => "United States",
                other => other,
            };
            format!("{name} ({territory})")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn write(folder: &Path, code: &str, document: &Value) {
        std::fs::create_dir_all(folder).unwrap();
        std::fs::write(folder.join(format!("{code}.json")), document.to_string()).unwrap();
    }

    fn language(name: &str, strings: Value) -> Value {
        json!({"name": name, "strings": strings})
    }

    fn codes(list: &[(String, Language)]) -> Vec<&str> {
        list.iter().map(|(code, _)| code.as_str()).collect()
    }

    #[test]
    fn a_language_document_needs_a_name_and_strings_and_keeps_only_translations() {
        let parsed = parse_language(&json!({"name": "  Português ", "rtl": true,
            "strings": {"Ctx": {"Hello": "Olá", "Empty": "", "Number": 3}, "Bad": "x"}}))
        .unwrap();
        assert_eq!(parsed.name, "Português");
        assert!(parsed.right_to_left);
        assert_eq!(parsed.translate("Ctx", "Hello"), Some("Olá"));
        assert_eq!(parsed.translate("Ctx", "Empty"), None);
        assert_eq!(parsed.translate("Ctx", "Number"), None);
        assert_eq!(parsed.translate("Bad", "x"), None);
        assert_eq!(parsed.translate("Nope", "Hello"), None);
        assert!(
            !parse_language(&language("x", json!({})))
                .unwrap()
                .right_to_left
        );
        assert!(
            !parse_language(&json!({"name": "x", "rtl": "yes", "strings": {}}))
                .unwrap()
                .right_to_left
        );
        assert_eq!(
            parse_language(&json!([])),
            Err("it is not an object".into())
        );
        assert_eq!(
            parse_language(&json!({"name": " ", "strings": {}})),
            Err("it has no name".into())
        );
        assert_eq!(
            parse_language(&json!({"name": "x"})),
            Err("it has no strings".into())
        );
    }

    #[test]
    fn the_folder_of_the_person_wins_by_code_and_adds_languages_and_english_is_skipped() {
        let root = tempfile::tempdir().unwrap();
        let (bundled, user) = (root.path().join("b"), root.path().join("u"));
        write(
            &bundled,
            "de",
            &language("Deutsch", json!({"C": {"a": "b"}})),
        );
        write(&bundled, "fr", &language("Français", json!({})));
        write(&bundled, "en", &language("English", json!({})));
        write(&bundled, "en_GB", &language("English UK", json!({})));
        write(
            &user,
            "de",
            &language("Deutsch (meu)", json!({"C": {"a": "c"}})),
        );
        write(&user, "xx_YY", &language("Xish", json!({})));
        std::fs::write(user.join("broken.json"), "{ not json").unwrap();
        write(&user, "empty", &json!({"name": ""}));
        std::fs::write(user.join("note.txt"), "x").unwrap();
        let mut languages = Languages::in_folders(&bundled, &user);
        assert_eq!(
            codes(languages.all()),
            ["de", "fr", "xx_YY"],
            "de keeps its place"
        );
        assert_eq!(languages.get("de").unwrap().name, "Deutsch (meu)");
        assert_eq!(languages.get("de").unwrap().translate("C", "a"), Some("c"));
        assert_eq!(languages.warnings.len(), 2, "{:?}", languages.warnings);
        assert!(
            languages
                .warnings
                .iter()
                .any(|w| w.starts_with("Skipping language broken.json: "))
        );
        assert!(
            languages
                .warnings
                .contains(&"Skipping language empty.json: it has no name".to_string())
        );
        assert_eq!(
            languages.available()[0],
            (ENGLISH.to_string(), "English".to_string())
        );
        assert_eq!(languages.available().len(), 4);
    }

    #[test]
    fn the_texts_of_an_extension_join_a_language_the_app_has_but_never_replace_a_context() {
        let root = tempfile::tempdir().unwrap();
        let (bundled, ext, ext2) = (
            root.path().join("b"),
            root.path().join("e"),
            root.path().join("e2"),
        );
        write(
            &bundled,
            "de",
            &language("Deutsch", json!({"App": {"a": "app"}})),
        );
        write(
            &ext,
            "de",
            &language("Deutsch", json!({"App": {"a": "ext"}, "Ext": {"x": "1"}})),
        );
        write(
            &ext,
            "fr",
            &language("Français", json!({"Ext": {"x": "2"}})),
        );
        write(
            &ext2,
            "de",
            &language(
                "Deutsch",
                json!({"Ext": {"x": "other"}, "Ext2": {"y": "3"}}),
            ),
        );
        let mut languages = Languages::in_folders(&bundled, &root.path().join("none"));
        assert!(languages.set_extension_languages("a.ext", Some(&ext)));
        assert!(languages.set_extension_languages("b.ext", Some(&ext2)));
        assert!(
            !languages.set_extension_languages("a.ext", Some(&ext)),
            "the same folder changes nothing"
        );
        assert_eq!(
            codes(languages.all()),
            ["de"],
            "a language the app lacks is not added by an extension"
        );
        let german = languages.get("de").unwrap();
        assert_eq!(german.translate("App", "a"), Some("app"));
        assert_eq!(
            german.translate("Ext", "x"),
            Some("1"),
            "the first extension keeps its context"
        );
        assert_eq!(german.translate("Ext2", "y"), Some("3"));
        assert!(languages.set_extension_languages("a.ext", None));
        assert_eq!(
            languages.get("de").unwrap().translate("Ext", "x"),
            Some("other")
        );
        assert!(!languages.set_extension_languages("gone.ext", None));
        assert!(
            !languages.set_extension_languages("c.ext", Some(&root.path().join("missing"))),
            "a folder that is not there"
        );
    }

    #[test]
    fn a_choice_resolves_to_the_same_language_or_the_one_of_the_system_or_english() {
        let available: Vec<String> = ["en_US", "de", "pt_BR", "zh", "zh_TW", "fr"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let resolve = |choice: &str, system: &str| resolve_language(choice, &available, system);
        assert_eq!(resolve("pt_BR", "en_US"), "pt_BR");
        assert_eq!(resolve("pt", "en_US"), "pt_BR");
        assert_eq!(resolve("pt_PT", "en_US"), "pt_BR");
        assert_eq!(resolve("en", "pt_BR"), "en_US");
        assert_eq!(resolve("zh_HK", "en_US"), "zh");
        assert_eq!(resolve("xx", "en_US"), "en_US");
        assert_eq!(resolve("auto", "de_AT"), "de");
        assert_eq!(resolve("auto", "fr_CA"), "fr");
        assert_eq!(
            resolve("auto", "zh_HK"),
            "zh_TW",
            "a system locale with an alias"
        );
        assert_eq!(resolve("auto", "zh_CN"), "zh");
        assert_eq!(resolve("auto", "C"), "en_US");
        assert_eq!(resolve("auto", "ja_JP"), "en_US");
        assert_eq!(resolve("auto", "pt_PT"), "pt_BR");
    }

    #[test]
    fn the_locale_of_the_system_comes_from_the_environment() {
        let with = |pairs: &'static [(&'static str, &'static str)]| {
            system_locale_from(move |name| {
                pairs
                    .iter()
                    .find(|(k, _)| *k == name)
                    .map(|(_, v)| v.to_string())
            })
        };
        assert_eq!(with(&[("LANG", "pt_BR.UTF-8")]), "pt_BR");
        assert_eq!(
            with(&[("LANG", "de_DE@euro"), ("LC_ALL", "fr_FR.UTF-8")]),
            "fr_FR",
            "LC_ALL comes first"
        );
        assert_eq!(
            with(&[("LC_ALL", ""), ("LANG", "it_IT")]),
            "it_IT",
            "an empty one is not set"
        );
        assert_eq!(with(&[("LANG", "C")]), "C");
        assert_eq!(with(&[("LANG", "POSIX")]), "C");
        assert_eq!(with(&[]), "C");
    }

    #[test]
    fn the_names_for_the_lists_use_the_english_name_when_it_is_known() {
        let root = tempfile::tempdir().unwrap();
        let bundled = root.path().join("b");
        write(&bundled, "pt_BR", &language("Português", json!({})));
        write(&bundled, "de", &language("Deutsch", json!({})));
        write(&bundled, "zh_TW", &language("繁體中文", json!({})));
        write(&bundled, "xx", &language("Xish", json!({})));
        write(&bundled, "ar", &language("Arabic", json!({})));
        let mut languages = Languages::in_folders(&bundled, &root.path().join("none"));
        let name = |code: &str| builtin_english_name(code);
        assert_eq!(
            languages.choices(&name),
            [
                ("en_US", "English"),
                ("ar", "Arabic"),
                ("zh_TW", "繁體中文 · Chinese (Taiwan)"),
                ("de", "Deutsch · German"),
                ("pt_BR", "Português · Portuguese (Brazil)"),
                ("xx", "Xish"),
            ]
            .map(|(c, l)| (c.to_string(), l.to_string())),
            "sorted by the English name; one whose own name is its English one, or that is not known, shows once"
        );
        assert_eq!(
            languages.english_names(&name),
            [
                "English",
                "Arabic",
                "Chinese (Taiwan)",
                "German",
                "Portuguese (Brazil)",
                "Xish"
            ]
        );
        assert_eq!(
            languages.language_name("pt", "en_US", &name),
            "Portuguese (Brazil)"
        );
        assert_eq!(languages.language_name("xx", "en_US", &name), "Xish");
        assert_eq!(languages.language_name("auto", "en_US", &name), "English");
    }
}
