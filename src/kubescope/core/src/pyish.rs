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

/// What Python's `json.dumps(document, indent=n)` writes: `indent` spaces and
/// every character outside ASCII as `\uXXXX`. The keys come in the order of
/// the document: sort them first for `sort_keys=True`.
pub(crate) fn dumps(document: &Value, indent: usize) -> String {
    let indent_bytes = " ".repeat(indent);
    let mut buffer = Vec::new();
    let formatter = serde_json::ser::PrettyFormatter::with_indent(indent_bytes.as_bytes());
    let mut serializer = serde_json::Serializer::with_formatter(&mut buffer, formatter);
    serde::Serialize::serialize(document, &mut serializer).expect("a JSON value serializes");
    let text = String::from_utf8(buffer).expect("JSON is UTF-8");
    let mut escaped = String::with_capacity(text.len());
    for character in text.chars() {
        if (character as u32) < 0x7f {
            escaped.push(character);
        } else {
            let mut units = [0u16; 2];
            for unit in character.encode_utf16(&mut units) {
                escaped.push_str(&format!("\\u{unit:04x}"));
            }
        }
    }
    escaped
}
