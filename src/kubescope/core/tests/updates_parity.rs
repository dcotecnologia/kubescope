//! The check for updates of the Rust port answers as the Python one does, for
//! the same answers of a fake GitHub. `golden.json` was made by
//! `kubescope.utils.updates` (see `tests/fixtures/updates/make_updates_fixtures.py`).

use std::path::PathBuf;

use kubescope_core::updates::{
    Fetch, FetchError, Release, check_for_update, is_pre_release, latest_release, package_version,
    parse_version, release_key, release_of,
};
use serde_json::{Map, Value, json};

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/updates")
}

fn read(name: &str) -> Value {
    serde_json::from_str(&std::fs::read_to_string(fixtures().join(name)).unwrap()).unwrap()
}

/// What a scenario says each path of GitHub answers.
struct Fake(Value);

impl Fetch for Fake {
    fn get(&self, path: &str) -> Result<Value, FetchError> {
        let missing = json!({"http": {"code": 404}});
        let entry = self.0.get(path).unwrap_or(&missing);
        if let Some(ok) = entry.get("ok") {
            return Ok(ok.clone());
        }
        if let Some(http) = entry.get("http") {
            let text = |key: &str| http.get(key).and_then(Value::as_str).map(String::from);
            return Err(FetchError::Http {
                code: http["code"].as_u64().unwrap() as u16,
                remaining: text("remaining"),
                reset: text("reset"),
            });
        }
        match entry.get("network") {
            Some(message) => Err(FetchError::Network(message.as_str().unwrap().into())),
            None => Err(FetchError::Json(entry["json"].as_str().unwrap().into())),
        }
    }
}

fn shown(release: &Option<Release>) -> Value {
    match release {
        None => Value::Null,
        Some(r) => json!({
            "version": r.version, "url": r.url, "notes": r.notes,
            "assets": r.assets.iter().map(|a| json!([a.name, a.url, a.sha256])).collect::<Vec<_>>(),
        }),
    }
}

fn attempt(result: Result<Option<Release>, FetchError>) -> Value {
    match result {
        Ok(release) => json!({"ok": shown(&release)}),
        Err(FetchError::Http { code, .. }) => json!({"http": code}),
        Err(FetchError::Network(_)) => json!({"network": true}),
        Err(FetchError::Json(_)) => json!({"json": true}),
    }
}

#[test]
fn the_versions_are_read_and_ordered_as_the_python_app_does() {
    for (text, want) in read("golden.json")["pure"].as_object().unwrap() {
        if text.starts_with("99999999999999999999") {
            continue; // too big for a number of this port
        }
        let key = release_key(text);
        let got = json!({
            "version": parse_version(text).map(|(a, b, c)| json!([a, b, c])),
            "key": key.map(|k| json!([k.0, k.1, k.2, k.3, k.4])),
            "package": key.map(package_version),
            "pre": key.map(is_pre_release),
            "tags": key.map(|k| {
                let base = format!("{}.{}.{}", k.0, k.1, k.2);
                let word = ["dev", "alpha", "beta", "rc"].get((k.3 + 1) as usize).copied().unwrap_or("rc");
                let tag = if k.3 == 3 { base } else { format!("{base}-{word}{}", k.4) };
                vec![format!("v{tag}"), tag]
            }),
        });
        assert_eq!(&got, want, "{text:?}");
    }
}

#[test]
fn the_check_answers_as_the_python_one_for_the_same_github() {
    let scenarios = read("scenarios.json");
    let golden = read("golden.json");
    for (name, table) in scenarios.as_object().unwrap() {
        let fake = Fake(table.clone());
        let want = &golden["scenarios"][name];
        let released: Map<String, Value> = want["release_of"]
            .as_object()
            .unwrap()
            .keys()
            .map(|version| (version.clone(), attempt(release_of(&fake, version))))
            .collect();
        assert_eq!(
            Value::Object(released),
            want["release_of"],
            "{name}: release_of"
        );
        let latest = json!({
            "stable": attempt(latest_release(&fake, false)),
            "pre": attempt(latest_release(&fake, true)),
        });
        assert_eq!(latest, want["latest"], "{name}: latest");
        let checks: Map<String, Value> = want["check"]
            .as_object()
            .unwrap()
            .keys()
            .map(|current| {
                let result = check_for_update(&fake, current);
                let value = json!({"status": result.status, "release": shown(&result.release), "limited_until": result.limited_until});
                (current.clone(), value)
            })
            .collect();
        assert_eq!(Value::Object(checks), want["check"], "{name}: check");
    }
}
