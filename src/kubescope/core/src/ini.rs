//! The files of the AWS CLI are read as Python's `configparser.RawConfigParser`
//! reads them (strict, no interpolation, `#` and `;` comment lines, values that
//! go on in indented lines), so a file means the same to both.

use std::collections::HashMap;
use std::sync::LazyLock;

use regex::Regex;

static SECTION: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\[(.+)\]").unwrap());
static OPTION: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(.*?)\s*([=:])\s*(.*)$").unwrap());

const DEFAULT_SECTION: &str = "DEFAULT";

/// Why a file is not valid, as it matters to the caller: it is skipped.
#[derive(Debug, PartialEq, Eq)]
pub struct IniError;

#[derive(Debug, Default)]
pub struct Ini {
    defaults: HashMap<String, String>,
    sections: Vec<(String, HashMap<String, String>)>,
}

/// A section being read: `None` is the defaults.
type Place = Option<usize>;

impl Ini {
    pub fn parse(text: &str) -> Result<Self, IniError> {
        let mut ini = Self::default();
        let mut current: Option<Place> = None;
        let mut option: Option<String> = None;
        let mut lines: HashMap<(Place, String), Vec<String>> = HashMap::new();
        let mut order: Vec<(Place, String)> = Vec::new();
        let mut seen_sections: Vec<String> = Vec::new();
        let mut seen_options: Vec<(String, String)> = Vec::new();
        let mut section_name = String::new();
        let mut indent_level = usize::MAX;
        let mut failed = false;
        for line in python_lines(text) {
            if line.trim_start().starts_with(['#', ';']) {
                continue; // a comment line: nothing of it is kept, not even as an empty line
            }
            let value = line.trim();
            if value.is_empty() {
                if let (Some(place), Some(name)) = (current, &option)
                    && let Some(list) = lines.get_mut(&(place, name.clone()))
                {
                    list.push(String::new());
                }
                continue;
            }
            let indent = line.chars().take_while(|c| c.is_whitespace()).count();
            if let (Some(place), Some(name)) = (current, &option)
                && indent > indent_level
                && let Some(list) = lines.get_mut(&(place, name.clone()))
            {
                list.push(value.to_string());
                continue;
            }
            indent_level = indent;
            if let Some(found) = SECTION.captures(value) {
                let name = found[1].to_string();
                if name == DEFAULT_SECTION {
                    current = Some(None);
                } else {
                    if seen_sections.contains(&name) {
                        return Err(IniError); // a section twice
                    }
                    seen_sections.push(name.clone());
                    ini.sections.push((name.clone(), HashMap::new()));
                    current = Some(Some(ini.sections.len() - 1));
                }
                section_name = name;
                option = None;
            } else if current.is_none() {
                return Err(IniError); // an option before any section
            } else if let Some(found) = OPTION.captures(value) {
                let name = found[1].trim_end().to_lowercase();
                if name.is_empty() {
                    failed = true;
                    continue;
                }
                let key = (section_name.clone(), name.clone());
                if seen_options.contains(&key) {
                    return Err(IniError); // an option twice
                }
                seen_options.push(key);
                let place = current.unwrap_or(None);
                lines.insert((place, name.clone()), vec![found[3].trim().to_string()]);
                order.push((place, name.clone()));
                option = Some(name);
            } else {
                failed = true; // a line that is not a section nor an option
            }
        }
        if failed {
            return Err(IniError);
        }
        for (place, name) in order {
            let joined = lines[&(place, name.clone())]
                .join("\n")
                .trim_end()
                .to_string();
            match place {
                None => ini.defaults.insert(name, joined),
                Some(at) => ini.sections[at].1.insert(name, joined),
            };
        }
        Ok(ini)
    }

    /// The names of the sections, in the order of the file, without the defaults.
    pub fn sections(&self) -> Vec<&str> {
        self.sections
            .iter()
            .map(|(name, _)| name.as_str())
            .collect()
    }

    /// An option of a section, the one of the defaults when the section has
    /// none; `fallback` when there is neither.
    pub fn get(&self, section: &str, option: &str, fallback: &str) -> String {
        let option = option.to_lowercase();
        let own = self
            .sections
            .iter()
            .find(|(name, _)| name == section)
            .and_then(|(_, options)| options.get(&option));
        own.or_else(|| self.defaults.get(&option))
            .map_or_else(|| fallback.to_string(), Clone::clone)
    }
}

/// The lines of a text as Python's `for line in file` gives them: only `\n`,
/// `\r` and `\r\n` end a line.
fn python_lines(text: &str) -> Vec<&str> {
    let mut lines = Vec::new();
    let mut start = 0;
    let bytes = text.as_bytes();
    let mut at = 0;
    while at < bytes.len() {
        match bytes[at] {
            b'\n' => {
                lines.push(&text[start..at]);
                start = at + 1;
            }
            b'\r' => {
                lines.push(&text[start..at]);
                if bytes.get(at + 1) == Some(&b'\n') {
                    at += 1;
                }
                start = at + 1;
            }
            _ => {}
        }
        at += 1;
    }
    if start < text.len() {
        lines.push(&text[start..]);
    }
    lines
}
