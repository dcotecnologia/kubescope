//! The settings file of the Rust port is the one of the Python app, so loading
//! a file and saving it again must give the same bytes. The `*.expected.json`
//! files were made by `kubescope.settings.Settings` of the Python app from the
//! `*.in.json` ones (see `tests/fixtures/settings/README.md`).

use std::path::PathBuf;

use kubescope_core::settings::Settings;

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/settings")
}

fn saved_after_loading(name: &str) -> String {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("settings.json");
    std::fs::copy(fixtures().join(format!("{name}.in.json")), &path).unwrap();
    let settings = Settings::at(&path);
    settings.save().unwrap();
    std::fs::read_to_string(&path).unwrap()
}

fn expected(name: &str) -> String {
    std::fs::read_to_string(fixtures().join(format!("{name}.expected.json"))).unwrap()
}

macro_rules! parity {
    ($($name:ident),* $(,)?) => {$(
        #[test]
        fn $name() {
            let name = stringify!($name);
            assert_eq!(saved_after_loading(name), expected(name), "{name}");
        }
    )*};
}

parity!(
    empty,
    not_a_mapping,
    invalid_json,
    valid_full,
    damaged,
    old_assistant,
    old_search,
    accounts,
    unicode
);

#[test]
fn every_fixture_has_a_test() {
    let mut names: Vec<String> = std::fs::read_dir(fixtures())
        .unwrap()
        .filter_map(|e| {
            e.unwrap()
                .file_name()
                .to_str()?
                .strip_suffix(".in.json")
                .map(String::from)
        })
        .collect();
    names.sort();
    assert_eq!(
        names,
        [
            "accounts",
            "damaged",
            "empty",
            "invalid_json",
            "not_a_mapping",
            "old_assistant",
            "old_search",
            "unicode",
            "valid_full"
        ]
    );
}
