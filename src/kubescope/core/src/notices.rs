//! The third-party notices of the installed version, ported from
//! `kubescope.utils.notices`: what the app uses and each license, split to be
//! read one at a time.

use regex::Regex;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub title: String,
    pub text: String,
}

/// The notices one by one, in the order of the file: first the overview, then a
/// heading and a text for each.
pub fn parse_notices(text: &str) -> Vec<Notice> {
    let heading = Regex::new(r"(?m)^={20,}\n([^\n]+)\n={20,}\n").unwrap();
    let headings: Vec<_> = heading.captures_iter(text).collect();
    let first = if text.trim().is_empty() {
        ""
    } else {
        text.lines().next().unwrap_or("").trim()
    };
    let start = headings
        .first()
        .map_or(text.len(), |h| h.get(0).unwrap().start());
    let mut notices = Vec::new();
    if !first.is_empty() {
        notices.push(Notice {
            title: first.to_string(),
            text: text[..start].trim_matches('\n').to_string(),
        });
    }
    for (index, found) in headings.iter().enumerate() {
        let end = headings
            .get(index + 1)
            .map_or(text.len(), |h| h.get(0).unwrap().start());
        notices.push(Notice {
            title: found[1].trim().to_string(),
            text: text[found.get(0).unwrap().end()..end]
                .trim_matches('\n')
                .to_string(),
        });
    }
    notices
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_overview_comes_first_and_then_one_notice_per_heading() {
        let bar = "=".repeat(24);
        let text = format!(
            "Overview\nline\n\n{bar}\nserde 1.0\n{bar}\nMIT text\n\n{bar}\nQt\n{bar}\nLGPL\n"
        );
        let notices = parse_notices(&text);
        let titles: Vec<_> = notices.iter().map(|n| n.title.as_str()).collect();
        assert_eq!(titles, ["Overview", "serde 1.0", "Qt"]);
        assert_eq!(notices[0].text, "Overview\nline");
        assert_eq!(notices[1].text, "MIT text");
        assert!(parse_notices("  \n").is_empty());
    }
}
