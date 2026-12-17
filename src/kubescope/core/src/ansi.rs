//! Colors for the terminal, only when the terminal can show them, and the bit
//! of Markdown the assistant writes (bold, code, headings, lists, code blocks),
//! ported from `kubescope.sdk.ansi`.

use std::sync::LazyLock;

use regex::{Captures, Regex};

pub const RESET: &str = "\x1b[0m";

fn code_of(style: &str) -> Option<&'static str> {
    Some(match style {
        "bold" => "1",
        "dim" => "2",
        "red" => "31",
        "green" => "32",
        "yellow" => "33",
        "blue" => "34",
        "magenta" => "35",
        "cyan" => "36",
        _ => return None,
    })
}

/// Whether a stream is a terminal that takes colors: `NO_COLOR` and a dumb
/// terminal turn them off, `FORCE_COLOR` turns them on. `variable` reads the
/// environment.
pub fn enabled_with(
    is_terminal: bool,
    windows: bool,
    variable: impl Fn(&str) -> Option<String>,
) -> bool {
    let set = |name: &str| variable(name).is_some_and(|v| !v.is_empty());
    if set("NO_COLOR") {
        return false;
    }
    if set("FORCE_COLOR") {
        return true;
    }
    if variable("TERM").as_deref() == Some("dumb") || !is_terminal {
        return false;
    }
    !windows || variable("WT_SESSION").is_some()
}

/// `enabled_with` for the environment of the process.
pub fn enabled(is_terminal: bool) -> bool {
    enabled_with(is_terminal, cfg!(windows), |name| std::env::var(name).ok())
}

/// The text in the styles (names such as "bold" or "green"), or as it is when
/// `on` is false.
pub fn paint(text: &str, styles: &[&str], on: bool) -> String {
    if !on || text.is_empty() || styles.is_empty() {
        return text.to_string();
    }
    let codes: Vec<&str> = styles.iter().filter_map(|style| code_of(style)).collect();
    format!("\x1b[{}m{text}{RESET}", codes.join(";"))
}

static BOLD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\*\*(.+?)\*\*").unwrap());
static CODE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"`([^`]+)`").unwrap());
static HEADING: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(#{1,6})\s+(.*)$").unwrap());
static BULLET: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(\s*)[-*]\s+(.*)$").unwrap());

/// Paints the answer one line at a time, remembering whether a code block is
/// open.
pub struct Markdown {
    pub on: bool,
    pub in_code: bool,
}

impl Markdown {
    pub fn new(on: bool) -> Self {
        Self { on, in_code: false }
    }

    pub fn line(&mut self, text: &str) -> String {
        if !self.on {
            return text.to_string();
        }
        let stripped = text.trim();
        if let Some(language) = stripped.strip_prefix("```") {
            if self.in_code {
                self.in_code = false;
                return paint(&format!("└{}", "─".repeat(20)), &["dim"], true);
            }
            self.in_code = true;
            let language = language.trim();
            let top = if language.is_empty() {
                format!("┌{}", "─".repeat(20))
            } else {
                format!("┌─ {language}")
            };
            return paint(&top, &["dim"], true);
        }
        if self.in_code {
            return paint("│ ", &["dim"], true) + &paint(text, &["green"], true);
        }
        if let Some(heading) = HEADING.captures(text) {
            return paint(&heading[2], &["bold", "magenta"], true);
        }
        let text = match BULLET.captures(text) {
            Some(bullet) => format!(
                "{}{} {}",
                &bullet[1],
                paint("•", &["cyan"], true),
                &bullet[2]
            ),
            None => text.to_string(),
        };
        let text = BOLD.replace_all(&text, |found: &Captures| paint(&found[1], &["bold"], true));
        CODE.replace_all(&text, |found: &Captures| paint(&found[1], &["cyan"], true))
            .into_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
        move |name| {
            pairs
                .iter()
                .find(|(k, _)| *k == name)
                .map(|(_, v)| v.to_string())
        }
    }

    #[test]
    fn colors_follow_the_terminal_and_the_variables() {
        assert!(enabled_with(true, false, env(&[])));
        assert!(!enabled_with(false, false, env(&[])));
        assert!(!enabled_with(true, false, env(&[("NO_COLOR", "1")])));
        assert!(!enabled_with(true, false, env(&[("TERM", "dumb")])));
        assert!(enabled_with(false, false, env(&[("FORCE_COLOR", "1")])));
        assert!(!enabled_with(
            true,
            false,
            env(&[("NO_COLOR", "1"), ("FORCE_COLOR", "1")])
        ));
        assert!(!enabled_with(true, true, env(&[])));
        assert!(enabled_with(true, true, env(&[("WT_SESSION", "x")])));
    }

    #[test]
    fn text_is_painted_only_when_on() {
        assert_eq!(paint("hi", &["bold", "red"], true), "\x1b[1;31mhi\x1b[0m");
        assert_eq!(paint("hi", &["bold"], false), "hi");
        assert_eq!(paint("", &["bold"], true), "");
        assert_eq!(paint("hi", &[], true), "hi");
    }

    #[test]
    fn markdown_is_painted_a_line_at_a_time() {
        let mut off = Markdown::new(false);
        assert_eq!(off.line("**x**"), "**x**");
        let mut on = Markdown::new(true);
        assert_eq!(on.line("# Title"), "\x1b[1;35mTitle\x1b[0m");
        assert_eq!(
            on.line("- item **b** `c`"),
            "\x1b[36m•\x1b[0m item \x1b[1mb\x1b[0m \x1b[36mc\x1b[0m"
        );
        assert_eq!(on.line("```rust"), "\x1b[2m┌─ rust\x1b[0m");
        assert!(on.in_code);
        assert_eq!(on.line("let x;"), "\x1b[2m│ \x1b[0m\x1b[32mlet x;\x1b[0m");
        assert_eq!(on.line("```"), format!("\x1b[2m└{}\x1b[0m", "─".repeat(20)));
        assert!(!on.in_code);
    }
}
