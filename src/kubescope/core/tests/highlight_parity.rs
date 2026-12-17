//! The spans the Rust rules give match the ones the Python highlighters paint,
//! for the lines in `tests/fixtures/highlight/golden.json`.

use kubescope_core::highlight::{JsonRules, LogRules, Role, Span};
use serde_json::Value;

fn name(role: Role) -> &'static str {
    match role {
        Role::Key => "key",
        Role::String => "string",
        Role::Number => "number",
        Role::Literal => "literal",
        Role::Timestamp => "timestamp",
        Role::Error => "error",
        Role::Warning => "warning",
        Role::Info => "info",
        Role::Debug => "debug",
    }
}

/// The Python log highlighter calls strings "quoted".
fn expected(value: &Value) -> Vec<(u64, u64, String)> {
    value
        .as_array()
        .unwrap()
        .iter()
        .map(|s| {
            let role = s[2].as_str().unwrap();
            let role = if role == "quoted" { "string" } else { role };
            (
                s[0].as_u64().unwrap(),
                s[1].as_u64().unwrap(),
                role.to_string(),
            )
        })
        .collect()
}

fn actual(spans: Vec<Span>) -> Vec<(u64, u64, String)> {
    spans
        .into_iter()
        .map(|s| (s.start as u64, s.end as u64, name(s.role).to_string()))
        .collect()
}

fn golden() -> Value {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/highlight/golden.json"
    );
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

#[test]
fn the_json_and_yaml_lines_are_colored_alike() {
    let rules = JsonRules::default();
    for case in golden()["json"].as_array().unwrap() {
        let text = case["text"].as_str().unwrap();
        let yaml = case["yaml"].as_bool().unwrap();
        assert_eq!(
            actual(rules.spans(text, yaml)),
            expected(&case["spans"]),
            "{text} (yaml: {yaml})"
        );
    }
}

#[test]
fn the_log_lines_are_colored_alike() {
    let rules = LogRules::default();
    for case in golden()["log"].as_array().unwrap() {
        let text = case["text"].as_str().unwrap();
        assert_eq!(
            actual(rules.spans(text)),
            expected(&case["spans"]),
            "{text}"
        );
    }
}
