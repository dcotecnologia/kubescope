//! Hide the secrets that may appear in a line of text, ported from
//! `kubescope.sdk.redact` and `kubescope.sdk.errors.first_line`.
//!
//! Whatever an extension sends, shows or writes down that came from the cluster
//! or from a program goes through this first: tokens, keys and passwords are
//! replaced, so that a log or a chat can be read and shared.

use std::sync::LazyLock;

use regex::Regex;

static SECRETS: LazyLock<[(Regex, &'static str); 5]> = LazyLock::new(|| {
    let rule = |pattern: &str, replacement| (Regex::new(pattern).unwrap(), replacement);
    [
        rule(r"(?i)(bearer\s+)[A-Za-z0-9._~+/=-]{8,}", "${1}[redacted]"),
        rule(
            concat!(
                r#"(?i)((?:token|secret|password|passwd|authorization|access[_-]?key"#,
                r#"|session[_-]?token|x-amz-[a-z-]*)["']?\s*[:=]\s*["']?)[^\s"',;&]+"#
            ),
            "${1}[redacted]",
        ),
        rule(r"\b(?:AKIA|ASIA)[0-9A-Z]{16}\b", "[redacted-key-id]"),
        rule(r"\bk8s-aws-v1\.[A-Za-z0-9_-]+", "[redacted]"),
        rule(
            r"\beyJ[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]*",
            "[redacted]",
        ),
    ]
});

/// Hide tokens, keys and passwords that may appear in a line of text.
pub fn redact(text: &str) -> String {
    let mut text = text.to_string();
    for (pattern, replacement) in SECRETS.iter() {
        text = pattern.replace_all(&text, *replacement).into_owned();
    }
    text
}

/// The first non-empty line, for one-line summaries and logs.
pub fn first_line(text: &str) -> String {
    text.split(|c| {
        matches!(
            c,
            '\n' | '\r'
                | '\x0b'
                | '\x0c'
                | '\x1c'
                | '\x1d'
                | '\x1e'
                | '\u{85}'
                | '\u{2028}'
                | '\u{2029}'
        )
    })
    .map(str::trim)
    .find(|line| !line.is_empty())
    .unwrap_or_default()
    .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_keys_and_passwords_are_hidden() {
        // the answers below are the ones of the Python `redact`
        assert_eq!(
            redact("Authorization: Bearer abcdefgh12345"),
            "Authorization: [redacted] [redacted]"
        );
        assert_eq!(
            redact("x eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.sig y"),
            "x [redacted] y"
        );
        assert_eq!(
            redact("X-Amz-Security-Token: abc"),
            "X-Amz-Security-Token: [redacted]"
        );
        assert_eq!(redact("token \"abc\", next"), "token \"abc\", next");
        assert_eq!(redact("password=hunter2 ok"), "password=[redacted] ok");
        assert_eq!(
            redact("key AKIAABCDEFGHIJKLMNOP end"),
            "key [redacted-key-id] end"
        );
        assert_eq!(redact("k8s-aws-v1.aHR0cHM6Ly9zdHM"), "[redacted]");
        assert_eq!(redact("nothing to hide"), "nothing to hide");
    }

    #[test]
    fn the_first_line_that_says_something() {
        assert_eq!(first_line("\n  \n  first \nsecond"), "first");
        assert_eq!(first_line(""), "");
    }
}
