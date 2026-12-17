//! The languages of the Rust port read the same files the Python app reads and
//! give the same names, choices and resolutions. `golden.json` was made by
//! `kubescope.i18n` of the Python app (see
//! `tests/fixtures/i18n/make_i18n_fixtures.py`), for the real languages of the
//! app and for a scenario of folders: the shipped ones, the ones of the person
//! on top and the ones of two extensions.

use std::path::PathBuf;

use kubescope_core::i18n::{Languages, builtin_english_name};
use serde_json::{Map, Value, json};

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/i18n")
}

/// The summary the generator writes for a set of languages.
fn summary(languages: &mut Languages) -> Value {
    let name = |code: &str| builtin_english_name(code);
    let mut found = Map::new();
    for (code, language) in languages.all() {
        let strings = &language.strings;
        let sample: Map<String, Value> = strings
            .iter()
            .take(3)
            .map(|(context, texts)| {
                let two: Map<String, Value> = texts
                    .iter()
                    .take(2)
                    .map(|(k, v)| (k.clone(), json!(v)))
                    .collect();
                (context.clone(), Value::Object(two))
            })
            .collect();
        found.insert(
            code.clone(),
            json!({
                "name": language.name, "rtl": language.right_to_left, "contexts": strings.len(),
                "strings": strings.values().map(|t| t.len()).sum::<usize>(),
                "chars": strings.values().flat_map(|t| t.values()).map(|t| t.chars().count()).sum::<usize>(),
                "sample": sample,
            }),
        );
    }
    let pairs = |list: Vec<(String, String)>| -> Value {
        list.into_iter().map(|(c, n)| json!([c, n])).collect()
    };
    let mut language_names = Map::new();
    for choice in ["en_US", "pt", "pt_BR", "zh_TW", "xx_YY", "ja"] {
        let available: Vec<String> = languages.available().into_iter().map(|(c, _)| c).collect();
        if available.contains(&languages.resolve(choice, "en_US")) {
            language_names.insert(
                choice.to_string(),
                json!(languages.language_name(choice, "en_US", &name)),
            );
        }
    }
    let choices = [
        "auto", "en", "en_US", "en_GB", "pt", "pt_BR", "pt_PT", "zh", "zh_HK", "zh_CN", "zh_TW",
        "zh_MO", "fr_CA", "de_AT", "xx", "", "ES", "es_419", "he", "ja_JP",
    ];
    let systems = [
        "en_US", "pt_BR", "pt_PT", "zh_HK", "zh_MO", "zh_CN", "de_AT", "C", "ja_JP", "es_MX",
        "he_IL", "xx_YY",
    ];
    let mut resolve = Map::new();
    for choice in choices {
        for system in systems {
            resolve.insert(
                format!("{choice}|{system}"),
                json!(languages.resolve(choice, system)),
            );
        }
    }
    json!({
        "languages": found,
        "available": pairs(languages.available()),
        "choices": pairs(languages.choices(&name)),
        "english_names": languages.english_names(&name),
        "language_names": language_names,
        "resolve": resolve,
    })
}

fn golden(part: &str) -> Value {
    let text = std::fs::read_to_string(fixtures().join("golden.json")).unwrap();
    serde_json::from_str::<Value>(&text).unwrap()[part].clone()
}

fn same(actual: &Value, expected: &Value) {
    for (key, wanted) in expected.as_object().unwrap() {
        assert_eq!(&actual[key], wanted, "{key}");
    }
    assert_eq!(
        actual.as_object().unwrap().len(),
        expected.as_object().unwrap().len()
    );
}

#[test]
fn the_languages_that_ship_with_the_app() {
    let bundled = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../src/kubescope/languages");
    assert!(
        bundled.is_dir(),
        "the languages of the app moved: update this path, {}",
        bundled.display()
    );
    let mut languages = Languages::in_folders(&bundled, &fixtures().join("no-such-folder"));
    same(&summary(&mut languages), &golden("real"));
    assert!(languages.warnings.is_empty(), "{:?}", languages.warnings);
}

#[test]
fn a_scenario_of_the_shipped_the_personal_and_the_extension_folders() {
    let scenario = fixtures().join("scenario");
    let mut languages = Languages::in_folders(
        &scenario.join("bundled"),
        &scenario.join("config/languages"),
    );
    assert!(languages.set_extension_languages("a.ext", Some(&scenario.join("ext1"))));
    assert!(languages.set_extension_languages("b.ext", Some(&scenario.join("ext2"))));
    same(&summary(&mut languages), &golden("scenario"));
}
