//! Python's idea of a value, for the places where the app reads files and
//! clusters that Python wrote and read: what "has a value" means and how
//! `str()` shows one.

use serde_json::Value;

/// Python's idea of "has a value": not null, false, zero, empty text or empty
/// collection.
pub(crate) fn truthy(value: Option<&Value>) -> Option<&Value> {
    value.filter(|v| match v {
        Value::Null | Value::Bool(false) => false,
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
        Value::Bool(true) => true,
    })
}

/// The value as Python's `str` shows it.
pub(crate) fn plain(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Bool(true) => "True".into(),
        Value::Bool(false) => "False".into(),
        Value::Null => "None".into(),
        other => other.to_string(),
    }
}
