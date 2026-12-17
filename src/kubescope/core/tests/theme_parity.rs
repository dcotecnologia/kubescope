//! The themes of the Rust port read the same files and draw the same colors as
//! the Python app. `golden.json` was made by `kubescope.theme` (see
//! `tests/fixtures/theme/make_theme_fixtures.py`) running one fixed sequence of
//! steps over a scenario of folders; this runs the same sequence.

use std::path::{Path, PathBuf};

use kubescope_core::theme::{Theme, Themes, scale_stylesheet, slugify};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/theme")
}

fn dump(t: &Theme) -> Value {
    json!({"id": t.id, "name": t.name, "base": t.base, "colors": t.colors, "on_accent": t.on_accent,
           "builtin": t.builtin, "opacity": t.opacity})
}

fn attempt(result: Result<Value, String>) -> Value {
    match result {
        Ok(v) => json!({"ok": v}),
        Err(e) => json!({"error": e}),
    }
}

fn sha(text: &str) -> String {
    Sha256::digest(text.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn files(folder: &Path, only_json: bool) -> Map<String, Value> {
    let mut paths: Vec<PathBuf> = std::fs::read_dir(folder)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    paths.sort();
    paths
        .into_iter()
        .filter(|p| !only_json || p.extension().is_some_and(|e| e == "json"))
        .map(|p| {
            (
                p.file_name().unwrap().to_string_lossy().into_owned(),
                json!(std::fs::read_to_string(&p).unwrap()),
            )
        })
        .collect()
}

fn pairs(tokens: Vec<(String, String)>) -> Value {
    Value::Object(tokens.into_iter().map(|(k, v)| (k, json!(v))).collect())
}

fn tokens(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    pairs
        .iter()
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect()
}

fn opacity(pairs: &[(&str, f64)]) -> Vec<(String, f64)> {
    pairs.iter().map(|(a, b)| (a.to_string(), *b)).collect()
}

fn ids(themes: Vec<Theme>) -> Value {
    json!(themes.iter().map(|t| &t.id).collect::<Vec<_>>())
}

fn id_names(themes: Vec<Theme>) -> Value {
    json!(
        themes
            .iter()
            .map(|t| json!([t.id, t.name]))
            .collect::<Vec<_>>()
    )
}

type Save<'a> = (
    &'a str,
    &'a str,
    Vec<(String, String)>,
    Option<&'a str>,
    Option<Vec<(String, f64)>>,
);

const SHEET: &str = "QWidget { background: #f7f7fa; color: #20232a; border: 1px solid #E1E3E9; }\n\
QPushButton:hover{background-color:#ffffff;color:#FFFFFF;selection-color:#ffffff}\n\
QLabel { font-size: 12px; min-height: 20px; border-color : #3220a0 ; background: qlineargradient(x1:0, stop:0 #ffffff, stop:1 #f3f4f7) }\n\
QFrame { color: #ffffff; padding: 2px; margin: 0px #fffffff; }";

fn docs() -> Vec<(&'static str, Value)> {
    vec![
        ("min", json!({"name": "A"})),
        (
            "dark",
            json!({"name": " Spaced ", "base": "dark", "colors": {"page": "#0A0B0C", "on_accent": "#ABCDEF"}}),
        ),
        ("nobase", json!({"name": "x", "base": "nope"})),
        ("colors-list", json!({"name": "x", "colors": []})),
        ("short", json!({"name": "x", "colors": {"page": "#12345"}})),
        ("long", json!({"name": "x", "colors": {"page": "#abcdef1"}})),
        ("word", json!({"name": "x", "colors": {"page": "red"}})),
        (
            "token",
            json!({"name": "x", "colors": {"nothing": "#000000"}}),
        ),
        ("num", json!({"name": "x", "colors": {"page": 5}})),
        ("op-list", json!({"name": "x", "opacity": []})),
        ("op-bool", json!({"name": "x", "opacity": {"page": true}})),
        ("op-big", json!({"name": "x", "opacity": {"page": 1.5}})),
        ("op-neg", json!({"name": "x", "opacity": {"page": -0.1}})),
        ("op-role", json!({"name": "x", "opacity": {"nothing": 0.5}})),
        (
            "op-int",
            json!({"name": "x", "opacity": {"page": 1, "text": 0}}),
        ),
        ("op-str", json!({"name": "x", "opacity": {"page": "0.5"}})),
        ("op-on", json!({"name": "x", "opacity": {"on_accent": 0.5}})),
        ("blank", json!({"name": "   "})),
        ("name-num", json!({"name": 3})),
        ("list", json!([1])),
        ("none", Value::Null),
        ("str", json!("x")),
        (
            "all",
            json!({"name": "All", "base": "light", "colors": {"surface_alt": "#010203", "border": "#040506", "topbar_text": "#070809"}, "opacity": {"topbar": 0.9}}),
        ),
    ]
}

#[test]
fn the_themes_do_what_the_python_ones_do() {
    let golden: Value =
        serde_json::from_str(&std::fs::read_to_string(fixtures().join("golden.json")).unwrap())
            .unwrap();
    let expected = &golden["steps"];
    let scenario = fixtures().join("scenario");
    let work = tempfile::tempdir().unwrap();
    let user = work.path().join("themes");
    std::fs::create_dir(&user).unwrap();
    for entry in std::fs::read_dir(scenario.join("user")).unwrap() {
        let path = entry.unwrap().path();
        std::fs::copy(&path, user.join(path.file_name().unwrap())).unwrap();
    }
    let mut themes = Themes::in_folders(&scenario.join("bundled"), &user).unwrap();
    let check = |name: &str, value: Value| assert_eq!(value, expected[name], "step {name}");

    check(
        "builtins",
        json!({"light": dump(themes.light()), "dark": dump(themes.dark()), "surface": themes.surface()}),
    );
    check(
        "tokens",
        json!({"light": pairs(Themes::theme_tokens(themes.light())), "dark": pairs(Themes::theme_tokens(themes.dark()))}),
    );
    let op = |t: &Theme| {
        Value::Object(
            Themes::theme_opacity(t)
                .into_iter()
                .map(|(k, v)| (k, json!(v)))
                .collect(),
        )
    };
    check(
        "opacity",
        json!({"light": op(themes.light()), "dark": op(themes.dark())}),
    );

    let parsed: Map<String, Value> = docs()
        .into_iter()
        .map(|(id, doc)| {
            (
                id.to_string(),
                attempt(themes.parse_theme(id, &doc).map(|t| dump(&t))),
            )
        })
        .collect();
    check("parse", Value::Object(parsed));

    let custom: Map<String, Value> = themes
        .load_custom_themes()
        .iter()
        .map(|(k, v)| (k.clone(), dump(v)))
        .collect();
    check("custom_loaded", Value::Object(custom));
    check("available_1", ids(themes.available_themes()));

    let offered: Vec<(String, Value)> = vec![
        ("zeta".into(), json!({"name": "Zeta", "base": "dark"})),
        ("light".into(), json!({"name": "Not light"})),
        ("bad".into(), json!({"name": 1})),
        ("mine".into(), json!({"name": "Contributed mine"})),
        ("Ångström".into(), json!({"name": "ångström"})),
    ];
    themes.set_contributed_themes(&offered);
    let contributed: Map<String, Value> = ["zeta", "light", "bad", "mine", "dark", "Ångström"]
        .iter()
        .map(|id| (id.to_string(), json!(themes.is_contributed(id))))
        .collect();
    check("contributed", Value::Object(contributed));
    check("available_2", id_names(themes.available_themes()));
    check("bundled_ids", json!(themes.bundled_theme_ids()));
    check("install_1", json!(themes.install_bundled_themes(None)));
    check("install_2", json!(themes.install_bundled_themes(None)));
    check("files_after_install", Value::Object(files(&user, false)));
    let can: Map<String, Value> = [
        "dark", "light", "alpha", "beta", "zeta", "mine", "zebra", "nope", "broken",
    ]
    .iter()
    .map(|id| (id.to_string(), json!(themes.can_delete_theme(id))))
    .collect();
    check("can_delete", Value::Object(can));
    check("available_3", id_names(themes.available_themes()));

    let colors = [
        "#ffffff", "#FFFFFF", "#f7f7fa", "#F7F7FA", "#20232a", "#3220a0", "#123456", "#e1e3e9",
        "#fff",
    ];
    let mut ui_files: Vec<PathBuf> =
        std::fs::read_dir(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../ui"))
            .expect("the .ui files of the app moved: update this path")
            .map(|e| e.unwrap().path())
            .filter(|p| p.extension().is_some_and(|e| e == "ui"))
            .collect();
    ui_files.sort();
    let mut active = Map::new();
    for name in ["dark", "light", "nope", "mine", "zeta", "alpha", "beta"] {
        themes.set_theme(name);
        let ui: Map<String, Value> = ui_files
            .iter()
            .map(|p| {
                (
                    p.file_name().unwrap().to_string_lossy().into_owned(),
                    json!(sha(
                        &themes.themed_stylesheet(&std::fs::read_to_string(p).unwrap())
                    )),
                )
            })
            .collect();
        active.insert(
            name.into(),
            json!({
                "id": themes.active_theme(),
                "themed": colors.iter().map(|c| json!([c, themes.themed(c, false), themes.themed(c, true)])).collect::<Vec<_>>(),
                "translucent": themes.translucent(),
                "sheet": themes.themed_stylesheet(SHEET),
                "ui": ui,
            }),
        );
    }
    check("active", Value::Object(active));

    let big = format!("{SHEET} QX {{ font-size: 13px; min-height: 7px; font-size:0px}}");
    let scale: Map<String, Value> = [-5, 0, 1, 33, 50, 99, 100, 101, 110, 125, 150, 250]
        .iter()
        .map(|p| (p.to_string(), json!(scale_stylesheet(&big, *p))))
        .collect();
    check("scale", Value::Object(scale));
    let scale_ui: Map<String, Value> = [90, 100, 115, 140]
        .iter()
        .map(|p| {
            let each: Map<String, Value> = ui_files
                .iter()
                .map(|f| {
                    (
                        f.file_name().unwrap().to_string_lossy().into_owned(),
                        json!(sha(&scale_stylesheet(
                            &std::fs::read_to_string(f).unwrap(),
                            *p
                        ))),
                    )
                })
                .collect();
            (p.to_string(), Value::Object(each))
        })
        .collect();
    check("scale_ui", Value::Object(scale_ui));
    let slugs: Map<String, Value> = [
        "Midnight Blue",
        "  --x--  ",
        "",
        "Ünï Çode",
        "ß straße",
        "日本語",
        "a_b.c",
        "ſ K Kelvin",
        "UPPER 42",
    ]
    .iter()
    .map(|n| (n.to_string(), json!(slugify(n))))
    .collect();
    check("slugify", Value::Object(slugs));

    themes.set_theme("dark");
    let op_all = opacity(&[
        ("page", 0.5),
        ("surface", 1.0),
        ("text", 0.0),
        ("topbar", 0.125),
        ("border", 0.285),
        ("good", 0.995),
        ("bad", 0.333333),
    ]);
    let light_tokens = Themes::theme_tokens(&themes.light().clone());
    let dark_tokens = Themes::theme_tokens(&themes.dark().clone());
    let saves: Vec<Save> = vec![
        (
            "New one",
            "dark",
            tokens(&[("page", "#000000"), ("text", "#E6E9EE")]),
            None,
            None,
        ),
        (
            "New one",
            "dark",
            tokens(&[("page", "#101010"), ("on_accent", "#ffffff")]),
            None,
            Some(op_all),
        ),
        (
            "New one",
            "light",
            vec![],
            None,
            Some(opacity(&[("page", 1.0)])),
        ),
        (
            "Ünï ✓ 𝄞",
            "light",
            tokens(&[("accent", "#ABCDEF")]),
            None,
            Some(opacity(&[("page", 0.7)])),
        ),
        (
            "Replaced",
            "dark",
            tokens(&[("page", "#111111")]),
            Some("mine"),
            Some(opacity(&[("topbar", 0.4)])),
        ),
        ("Plain", "light", light_tokens, None, None),
        (
            "Dark again",
            "dark",
            dark_tokens,
            Some("dark-again"),
            Some(vec![]),
        ),
        (
            "Bad",
            "light",
            tokens(&[("page", "bad")]),
            Some("bad-one"),
            None,
        ),
        ("Nobase", "none", vec![], None, None),
        ("Dark", "dark", vec![], None, None),
    ];
    for (i, (name, base, toks, id, op)) in saves.iter().enumerate() {
        let result = themes.save_custom_theme(name, base, toks, *id, op.as_deref());
        let result = match (*base, result) {
            ("none", _) => json!({"keyerror": "'none'"}),
            (_, r) => attempt(r.map(|t| dump(&t))),
        };
        let expected_save = &expected["saves"][i];
        assert_eq!(result, expected_save["result"], "save {i} result");
        let now = Value::Object(files(&user, true));
        assert_eq!(now, expected_save["files"], "save {i} files");
    }
    let deleted: Map<String, Value> = [
        "new-one",
        "alpha",
        "dark",
        "mine",
        "zeta",
        "never-there",
        "new-one-2",
    ]
    .iter()
    .map(|id| {
        (
            id.to_string(),
            attempt(themes.delete_custom_theme(id).map(|()| json!(true))),
        )
    })
    .collect();
    check("delete", Value::Object(deleted));
    let mut left: Vec<String> = std::fs::read_dir(&user)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    left.sort();
    check("files_end", json!(left));
}

#[test]
fn only_a_copy_that_is_exactly_what_the_app_made_goes() {
    let scenario = fixtures().join("scenario");
    let user = tempfile::tempdir().unwrap();
    std::fs::write(user.path().join("abyss.json"), "made by the app").unwrap();
    std::fs::write(user.path().join("sepia.json"), "edited by the person").unwrap();
    let themes = Themes::in_folders(&scenario.join("bundled"), user.path()).unwrap();
    let digest = sha("made by the app");
    let removed =
        themes.remove_copies_of(&[("abyss", &digest), ("sepia", &digest), ("monokai", &digest)]);
    assert_eq!(removed, ["abyss"]);
    assert!(!user.path().join("abyss.json").exists());
    assert!(user.path().join("sepia.json").exists());
}
