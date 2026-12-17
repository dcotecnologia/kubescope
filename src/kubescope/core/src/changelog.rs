//! The changelog of the installed version, ported from `kubescope.utils.changelog`.

use regex::Regex;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Version {
    /// "0.6.2" or "Unreleased"
    pub name: String,
    pub date: String,
    /// Each section (Added, Changed, Fixed...) with its items.
    pub sections: Vec<(String, Vec<String>)>,
}

/// The versions of a Keep a Changelog file, newest first, each with its
/// sections and their items. The introduction and the link references at the
/// end are left out.
pub fn parse_changelog(text: &str) -> Vec<Version> {
    let heading = Regex::new(r"^## \[([^\]]+)\](?: - (\S+))?\s*$").unwrap();
    let reference = Regex::new(r"^\[[^\]]+\]: ").unwrap();
    let mut versions: Vec<Version> = Vec::new();
    for line in text.lines() {
        if reference.is_match(line) {
            break;
        }
        if let Some(found) = heading.captures(line) {
            versions.push(Version {
                name: found[1].to_string(),
                date: found.get(2).map_or("", |m| m.as_str()).to_string(),
                sections: Vec::new(),
            });
            continue;
        }
        let Some(current) = versions.last_mut() else {
            continue;
        };
        if let Some(title) = line.strip_prefix("### ") {
            current
                .sections
                .push((title.trim().to_string(), Vec::new()));
        } else if let Some(item) = line.strip_prefix("- ") {
            if let Some(section) = current.sections.last_mut() {
                section.1.push(item.trim().to_string());
            }
        } else if line.starts_with("  ") && !line.trim().is_empty() {
            // a wrapped line belongs to the item before it
            if let Some(last) = current.sections.last_mut().and_then(|s| s.1.last_mut()) {
                last.push(' ');
                last.push_str(line.trim());
            }
        }
    }
    versions
}

fn number(name: &str) -> Option<Vec<u64>> {
    let name = name.strip_prefix('v').unwrap_or(name);
    name.split('.')
        .map(|part| {
            if part.chars().all(|c| c.is_ascii_digit()) {
                part.parse().ok()
            } else {
                None
            }
        })
        .collect()
}

/// The released versions after `previous` up to `current`, newest first: what
/// is new to someone who updated from one to the other. Nothing when there was
/// no `previous` or it is not a version.
pub fn news_since(versions: &[Version], previous: &str, current: &str) -> Vec<Version> {
    let (Some(before), Some(now)) = (number(previous), number(current)) else {
        return Vec::new();
    };
    versions
        .iter()
        .filter(|one| number(&one.name).is_some_and(|n| before < n && n <= now))
        .cloned()
        .collect()
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// The inline Markdown of an item (bold, code, links and the author at the
/// end) as rich text. Everything else is escaped.
pub fn inline_html(text: &str, muted: &str, code: &str) -> String {
    let escaped = escape(text);
    let ticks = Regex::new(r"`([^`]+)`").unwrap();
    let escaped = ticks.replace_all(
        &escaped,
        format!(
            r#"<span style="font-family: monospace; color: {};">${{1}}</span>"#,
            code.replace('$', "$$")
        )
        .as_str(),
    );
    let bold = Regex::new(r"\*\*([^*]+)\*\*").unwrap();
    let escaped = bold.replace_all(&escaped, "<b>${1}</b>");
    let link = Regex::new(r"\[([^\]]+)\]\((https?://[^)\s]+)\)").unwrap();
    let escaped = link.replace_all(&escaped, r#"<a href="${2}">${1}</a>"#);
    let by = Regex::new(r"\s+by (@[\w-]+)$").unwrap();
    by.replace(
        &escaped,
        format!(
            r#" <span style="color: {};">by ${{1}}</span>"#,
            muted.replace('$', "$$")
        )
        .as_str(),
    )
    .into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = "# Changelog\n\nintro\n\n## [Unreleased]\n\n### Added\n\n- one thing\n  that wraps\n\n## [2.1.0] - 2026-01-02\n\n### Fixed\n\n- a bug by @someone\n\n## [2.0.0] - 2025-12-01\n\n### Changed\n\n- old\n\n[Unreleased]: https://x\n## [1.0.0]\n";

    #[test]
    fn the_versions_come_with_their_sections_and_stop_at_the_references() {
        let versions = parse_changelog(TEXT);
        let names: Vec<_> = versions.iter().map(|v| v.name.as_str()).collect();
        assert_eq!(names, ["Unreleased", "2.1.0", "2.0.0"]);
        assert_eq!(
            versions[0].sections,
            [(
                "Added".to_string(),
                vec!["one thing that wraps".to_string()]
            )]
        );
        assert_eq!(versions[1].date, "2026-01-02");
    }

    #[test]
    fn the_news_are_the_released_versions_after_the_previous_one() {
        let versions = parse_changelog(TEXT);
        let news = |a, b| {
            news_since(&versions, a, b)
                .into_iter()
                .map(|v| v.name)
                .collect::<Vec<_>>()
        };
        assert_eq!(news("2.0.0", "2.1.0"), ["2.1.0"]);
        assert_eq!(news("1.0.0", "v2.1.0"), ["2.1.0", "2.0.0"]);
        assert!(news("", "2.1.0").is_empty());
        assert!(news("dev", "2.1.0").is_empty());
    }

    #[test]
    fn the_inline_markdown_becomes_rich_text_and_the_rest_is_escaped() {
        let html = inline_html(
            "**bold** `a<b` [site](https://x.io) <i> by @ana",
            "#999",
            "#0a0",
        );
        assert_eq!(
            html,
            "<b>bold</b> <span style=\"font-family: monospace; color: #0a0;\">a&lt;b</span> <a href=\"https://x.io\">site</a> &lt;i&gt; <span style=\"color: #999;\">by @ana</span>"
        );
    }
}
