//! The colors of the JSON, YAML and log views, ported from
//! `kubescope.utils.json_view` and `kubescope.utils.log_view`.
//!
//! No Qt: this says which stretch of a line gets which role, and the palette of
//! each role. The view paints the spans in order, so a later one wins. Offsets
//! count characters, like the Python code.

use fancy_regex::Regex;

use crate::theme::WHITE;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Palette {
    pub background: String,
    pub text: String,
    pub selection: String,
    pub border: String,
    pub key: String,
    pub string: String,
    pub number: String,
    /// true, false and null
    pub literal: String,
    /// for logs: what is not the message
    pub timestamp: String,
    pub error: String,
    pub warning: String,
    pub info: String,
    pub debug: String,
}

fn palette(values: [&str; 13]) -> Palette {
    let [
        background,
        text,
        selection,
        border,
        key,
        string,
        number,
        literal,
        timestamp,
        error,
        warning,
        info,
        debug,
    ] = values.map(str::to_string);
    Palette {
        background,
        text,
        selection,
        border,
        key,
        string,
        number,
        literal,
        timestamp,
        error,
        warning,
        info,
        debug,
    }
}

/// The palette of the dark themes: VS Code's Dark+.
pub fn dark_plus() -> Palette {
    palette([
        "#1e1e1e", "#d4d4d4", "#264f78", "#3c3c3c", "#9cdcfe", "#ce9178", "#b5cea8", "#569cd6",
        "#6a9955", "#f48771", "#cca700", "#4ec9b0", "#c586c0",
    ])
}

/// Whether a `#rrggbb` color is dark: Qt's lightness, `(max + min) / 2`, below 128.
pub fn is_dark_color(color: &str) -> bool {
    let hex = color.trim_start_matches('#');
    if hex.len() != 6 || !hex.is_ascii() {
        return false;
    }
    let part = |i: usize| u32::from_str_radix(&hex[i..i + 2], 16).ok();
    let (Some(r), Some(g), Some(b)) = (part(0), part(2), part(4)) else {
        return false;
    };
    (r.max(g).max(b) + r.min(g).min(b)) / 2 < 128
}

/// The palette that goes with the theme in use: `themed` gives the color a
/// light-theme color takes there.
pub fn current_palette(themed: impl Fn(&str) -> String) -> Palette {
    if is_dark_color(&themed(WHITE)) {
        return dark_plus();
    }
    let mut light = palette([
        "", "", "", "", "#0451a5", "#a31515", "#098658", "#0000ff", "#008000", "#cd3131",
        "#bf8803", "#267f99", "#af00db",
    ]);
    light.background = themed(WHITE);
    light.text = themed("#242a33");
    light.selection = themed("#d9d3f2");
    light.border = themed("#dfe2e9");
    light
}

pub fn stylesheet(palette: &Palette) -> String {
    format!(
        "QPlainTextEdit {{ background: {}; color: {}; border: 1px solid {}; border-radius: 5px; padding: 8px; selection-background-color: {}; selection-color: {}; }}",
        palette.background, palette.text, palette.border, palette.selection, palette.text
    )
}

/// What a stretch of a line is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Key,
    String,
    Number,
    Literal,
    Timestamp,
    Error,
    Warning,
    Info,
    Debug,
}

impl Role {
    pub fn color(self, palette: &Palette) -> &str {
        match self {
            Self::Key => &palette.key,
            Self::String => &palette.string,
            Self::Number => &palette.number,
            Self::Literal => &palette.literal,
            Self::Timestamp => &palette.timestamp,
            Self::Error => &palette.error,
            Self::Warning => &palette.warning,
            Self::Info => &palette.info,
            Self::Debug => &palette.debug,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    pub start: usize,
    pub end: usize,
    pub role: Role,
}

/// Character offsets of a line, by byte offset.
struct Offsets(Vec<usize>);

impl Offsets {
    fn of(text: &str) -> Self {
        let mut table = vec![0; text.len() + 1];
        let mut chars = 0;
        for (byte, c) in text.char_indices() {
            for slot in &mut table[byte..byte + c.len_utf8()] {
                *slot = chars;
            }
            chars += 1;
        }
        table[text.len()] = chars;
        Self(table)
    }

    fn span(&self, start: usize, end: usize, role: Role) -> Span {
        Span {
            start: self.0[start],
            end: self.0[end],
            role,
        }
    }
}

fn re(pattern: &str) -> Regex {
    Regex::new(pattern).unwrap()
}

/// The stretches of a line of JSON (or YAML, when `yaml`) to color; later wins.
pub struct JsonRules {
    rules: Vec<(Regex, Role, bool, usize)>,
}

impl Default for JsonRules {
    fn default() -> Self {
        let string = r#""(?:\\.|[^"\\])*""#;
        // a key can hold colons (`f:metadata`); only a colon before a space or the end closes it
        let yaml_key = r#"^[ -]*([^\s\-#'"](?:[^:#]|:(?!\s|$))*?)(?=:(?:\s|$))"#;
        Self {
            rules: vec![
                (
                    re(r"-?\d+(?:\.\d+)?(?:[eE][+-]?\d+)?"),
                    Role::Number,
                    false,
                    0,
                ),
                (re(r"\b(?:true|false|null)\b"), Role::Literal, false, 0),
                (re(string), Role::String, false, 0),
                (re(r"'(?:''|[^'])*'"), Role::String, true, 0),
                (re(&format!(r"{string}(?=\s*:)")), Role::Key, false, 0),
                (re(yaml_key), Role::Key, true, 1),
            ],
        }
    }
}

impl JsonRules {
    pub fn spans(&self, text: &str, yaml: bool) -> Vec<Span> {
        let offsets = Offsets::of(text);
        let mut spans = Vec::new();
        for (pattern, role, only_yaml, group) in &self.rules {
            if *only_yaml && !yaml {
                continue;
            }
            for found in pattern.captures_iter(text).flatten() {
                if let Some(m) = found.get(*group) {
                    spans.push(offsets.span(m.start(), m.end(), *role));
                }
            }
        }
        spans
    }
}

fn level_of(word: &str) -> Role {
    match word.to_lowercase().as_str() {
        "error" | "err" | "fatal" | "panic" | "critical" => Role::Error,
        "warn" | "warning" => Role::Warning,
        "info" => Role::Info,
        _ => Role::Debug,
    }
}

/// The stretches of a log line to color: the timestamp the cluster puts first,
/// the level, the keys of `key=value` lines and a JSON object (or a Python dict
/// with single quotes) written in the line. The text is never changed.
pub struct LogRules {
    timestamp: Regex,
    key: Regex,
    quoted: Regex,
    level: Regex,
    object: Regex,
    json: Vec<(Regex, Role)>,
}

impl Default for LogRules {
    fn default() -> Self {
        let mut names = [
            "error", "err", "fatal", "panic", "critical", "warn", "warning", "info", "debug",
            "trace",
        ];
        names.sort_by_key(|n| std::cmp::Reverse(n.len()));
        let names = names.join("|");
        let upper = names.to_uppercase();
        let json_string = r#""(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*'"#;
        Self {
            timestamp: re(r"^\d{4}-\d\d-\d\dT[\d:.]+(?:Z|[+-]\d\d:\d\d)?"),
            key: re(r#"(?<![\w"])[A-Za-z_][\w.-]*(?==)"#),
            quoted: re(r#""(?:\\.|[^"\\])*""#),
            level: re(&format!(
                r#"\b(?:{upper})\b|(?<=\[)(?i:{names})(?=\])|(?<=level=)(?i:{names})\b|(?<="level":")(?i:{names})(?=")"#
            )),
            object: re(r#"\{\s*["']"#),
            json: vec![
                (
                    re(r"(?<![\w.])-?\d+(?:\.\d+)?(?:[eE][+-]?\d+)?\b"),
                    Role::Number,
                ),
                (
                    re(r"\b(?:true|false|null|True|False|None)\b"),
                    Role::Literal,
                ),
                (re(r"[{}\[\],:]"), Role::Timestamp),
                (re(json_string), Role::String),
                (re(&format!(r"(?:{json_string})(?=\s*:)")), Role::Key),
            ],
        }
    }
}

impl LogRules {
    pub fn spans(&self, text: &str) -> Vec<Span> {
        let offsets = Offsets::of(text);
        let mut spans = Vec::new();
        for found in self.key.find_iter(text).flatten() {
            spans.push(offsets.span(found.start(), found.end(), Role::Key));
        }
        for found in self.quoted.find_iter(text).flatten() {
            spans.push(offsets.span(found.start(), found.end(), Role::String));
        }
        self.object_spans(text, &offsets, &mut spans);
        for found in self.level.find_iter(text).flatten() {
            spans.push(offsets.span(found.start(), found.end(), level_of(found.as_str())));
        }
        if let Ok(Some(found)) = self.timestamp.find(text) {
            spans.push(offsets.span(0, found.end(), Role::Timestamp));
        }
        spans
    }

    /// The JSON object of the line, from its first brace to its last one (or the
    /// end of the line when it is cut short).
    fn object_spans(&self, text: &str, offsets: &Offsets, spans: &mut Vec<Span>) {
        let Ok(Some(start)) = self.object.find(text) else {
            return;
        };
        let begin = start.start();
        let end = text.rfind('}').map_or(0, |i| i + 1);
        let body = &text[begin..if end > begin { end } else { text.len() }];
        for (pattern, role) in &self.json {
            for found in pattern.find_iter(body).flatten() {
                spans.push(offsets.span(begin + found.start(), begin + found.end(), *role));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dark_surface_gets_dark_plus_and_a_light_one_follows_the_theme() {
        assert!(is_dark_color("#1e1e1e") && !is_dark_color("#ffffff") && !is_dark_color("rgb"));
        assert_eq!(current_palette(|c| c.to_string()).key, "#0451a5");
        assert_eq!(
            current_palette(|c| if c == WHITE {
                "#101010".into()
            } else {
                c.to_string()
            }),
            dark_plus()
        );
        let themed = |c: &str| {
            if c == "#242a33" {
                "#000001".to_string()
            } else {
                c.to_string()
            }
        };
        assert_eq!(current_palette(themed).text, "#000001");
        assert!(
            stylesheet(&dark_plus())
                .starts_with("QPlainTextEdit { background: #1e1e1e; color: #d4d4d4;")
        );
    }
}
