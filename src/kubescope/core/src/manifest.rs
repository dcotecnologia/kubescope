//! The manifest of an extension: `kubescope-extension.toml`, ported from
//! `kubescope.extensions.manifest`.
//!
//! It is the only thing read from an extension before the person agrees to
//! install it, so it is checked strictly: a manifest that does not fit is refused
//! with a message that says which field is wrong.

use std::collections::BTreeSet;
use std::fmt;
use std::path::Path;

use regex::Regex;
use toml::Table;
use toml::Value;

pub const MANIFEST_NAME: &str = "kubescope-extension.toml";
pub const MAX_MANIFEST_BYTES: u64 = 16 * 1024;
/// What every extension has, and what its manifest does not need to list.
pub const REQUIRED: [&str; 4] = [MANIFEST_NAME, "LICENSE", "README.md", "src"];
/// What is for production when it is there, so the manifest does not list it.
pub const OPTIONAL: [&str; 1] = ["languages"];
const MAX_PRODUCTION: usize = 20;
const MAX_TEXT: usize = 300;
const MAX_COMMANDS: usize = 8;

/// The version of the extension API the app offers; unstable until it is 1.
pub const API_VERSION: &str = "0";

/// What an extension may ask for.
pub const PERMISSIONS: [&str; 12] = [
    "cluster.read",
    "cluster.write",
    "aws.read",
    "forward",
    "subprocess",
    "ui.dock",
    "ui.tab",
    "ui.page",
    "ui.settings",
    "ui.theme",
    "ui.window",
    "cli",
];

/// The manifest cannot be used; the message says why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ManifestError {
    Invalid(String),
    /// The extension is not made for this version of the app: it needs a newer
    /// one (`min_app`) or works only up to an older one (`max_app`).
    Incompatible(String),
}

impl fmt::Display for ManifestError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invalid(message) | Self::Incompatible(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for ManifestError {}

fn invalid(message: impl Into<String>) -> ManifestError {
    ManifestError::Invalid(message.into())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Manifest {
    pub id: String,
    pub name: String,
    pub version: String,
    /// "package.module:function", looked up in the extension folder.
    pub entry: String,
    pub permissions: BTreeSet<String>,
    pub description: String,
    pub author: String,
    /// The commands it adds to the app, so the app knows them without running it.
    pub commands: Vec<String>,
    /// What else, at the top of its folder, is for production and stays when it
    /// is installed.
    pub production: Vec<String>,
    /// The oldest version of the app it works with, such as 2.4.0; empty when any.
    pub min_app: String,
    /// The newest version of the app it works with; empty when any.
    pub max_app: String,
}

impl Manifest {
    /// The names at the top of the folder that stay once installed.
    pub fn kept(&self) -> BTreeSet<String> {
        REQUIRED
            .iter()
            .chain(OPTIONAL.iter())
            .map(|s| (*s).to_string())
            .chain(self.production.iter().cloned())
            .collect()
    }
}

fn text(document: &Table, key: &str, required: bool) -> Result<String, ManifestError> {
    let value = match document.get(key) {
        Some(Value::String(s)) => s.as_str(),
        None if !required => "",
        _ => return Err(invalid(format!("{key} must be a text"))),
    };
    if required && value.trim().is_empty() {
        return Err(invalid(format!("{key} must be a text")));
    }
    if value.chars().count() > MAX_TEXT {
        return Err(invalid(format!("{key} is too long")));
    }
    Ok(value.trim().to_string())
}

fn full(pattern: &str, value: &str) -> bool {
    Regex::new(&format!("^(?:{pattern})$"))
        .unwrap()
        .is_match(value)
}

fn production(value: Option<&Value>) -> Result<Vec<String>, ManifestError> {
    let empty = Vec::new();
    let list = match value {
        None => &empty,
        Some(Value::Array(list)) if list.len() <= MAX_PRODUCTION => list,
        _ => return Err(invalid("production must be a list of at most 20 names")),
    };
    let mut names: Vec<String> = Vec::new();
    for one in list {
        let name = one.as_str().map_or("", |s| s.trim_end_matches('/'));
        if !full(r"[A-Za-z0-9_.][A-Za-z0-9_. -]{0,99}", name) || name == "." || name == ".." {
            return Err(invalid(
                "production must list names at the top of the extension, like assets",
            ));
        }
        if !REQUIRED.contains(&name)
            && !OPTIONAL.contains(&name)
            && !names.iter().any(|n| n == name)
        {
            names.push(name.to_string());
        }
    }
    Ok(names)
}

/// The numbers of a version such as 2.4.0, `None` when it is not one (a
/// development build, say).
fn numbers(version: &str) -> Option<[u32; 3]> {
    let version = version.trim();
    if !full(r"[0-9]{1,6}\.[0-9]{1,6}\.[0-9]{1,6}", version) {
        return None;
    }
    let mut parts = version.split('.').map(|p| p.parse().ok());
    Some([parts.next()??, parts.next()??, parts.next()??])
}

fn document_of(content: &[u8]) -> Option<Table> {
    toml::from_str(std::str::from_utf8(content).ok()?).ok()
}

/// The `min_app` of a manifest when this app is older than it, and an empty text
/// when the app is enough or the manifest says nothing; a manifest that cannot
/// be read is left to the install, which refuses it with the reason.
pub fn needs_newer_app(content: &[u8], app_version: &str) -> String {
    let Some(Value::String(wanted)) = document_of(content).and_then(|d| d.get("min_app").cloned())
    else {
        return String::new();
    };
    match (numbers(&wanted), numbers(app_version)) {
        (Some(needed), Some(have)) if have < needed => wanted,
        _ => String::new(),
    }
}

/// The `max_app` of a manifest when this app is newer than it, and an empty text
/// when the app is not or the manifest says nothing.
pub fn needs_older_app(content: &[u8], app_version: &str) -> String {
    let Some(Value::String(allowed)) = document_of(content).and_then(|d| d.get("max_app").cloned())
    else {
        return String::new();
    };
    match (numbers(&allowed), numbers(app_version)) {
        (Some(newest), Some(have)) if have > newest => allowed,
        _ => String::new(),
    }
}

fn max_app(document: &Table, app_version: &str) -> Result<String, ManifestError> {
    let allowed = text(document, "max_app", false)?;
    if allowed.is_empty() {
        return Ok(allowed);
    }
    let newest = numbers(&allowed).ok_or_else(|| invalid("max_app must look like 2.9.0"))?;
    if numbers(app_version).is_some_and(|have| have > newest) {
        return Err(ManifestError::Incompatible(format!(
            "it works up to Kubescope Next {allowed} and this is Kubescope Next {app_version}: look for a newer version of the extension"
        )));
    }
    Ok(allowed)
}

fn min_app(document: &Table, app_version: &str) -> Result<String, ManifestError> {
    let wanted = text(document, "min_app", false)?;
    if wanted.is_empty() {
        return Ok(wanted);
    }
    let needed = numbers(&wanted).ok_or_else(|| invalid("min_app must look like 2.4.0"))?;
    if numbers(app_version).is_some_and(|have| have < needed) {
        return Err(ManifestError::Incompatible(format!(
            "it needs Kubescope Next {wanted} or later and this is Kubescope Next {app_version}: update the app first"
        )));
    }
    Ok(wanted)
}

fn strings(value: Option<&Value>) -> Option<Vec<String>> {
    match value {
        None => Some(Vec::new()),
        Some(Value::Array(list)) => list
            .iter()
            .map(|v| v.as_str().map(str::to_string))
            .collect(),
        Some(_) => None,
    }
}

/// The manifest in `content`, checked against the version of the app.
pub fn parse_manifest(content: &[u8], app_version: &str) -> Result<Manifest, ManifestError> {
    if content.len() as u64 > MAX_MANIFEST_BYTES {
        return Err(invalid("the manifest is too big"));
    }
    let source = std::str::from_utf8(content)
        .map_err(|e| invalid(format!("it is not a valid TOML file: {e}")))?;
    let document: Table = toml::from_str(source)
        .map_err(|e| invalid(format!("it is not a valid TOML file: {}", e.message())))?;
    let id = text(&document, "id", true)?;
    if !full(r"[a-z0-9][a-z0-9_-]*(\.[a-z0-9][a-z0-9_-]*)+", &id) {
        return Err(invalid("id must look like author.name, in lowercase"));
    }
    let version = text(&document, "version", true)?;
    if !full(r"[0-9]{1,6}\.[0-9]{1,6}\.[0-9]{1,6}", &version) {
        return Err(invalid("version must look like 1.2.3"));
    }
    let api = text(&document, "api", true)?;
    if api != API_VERSION {
        return Err(invalid(format!(
            "it needs the API {api} and this app offers the API {API_VERSION}"
        )));
    }
    let entry = text(&document, "entry", true)?;
    if !full(r"([A-Za-z_]\w*)(\.[A-Za-z_]\w*)*:[A-Za-z_]\w*", &entry) {
        return Err(invalid("entry must look like package.module:function"));
    }
    let permissions = strings(document.get("permissions"))
        .ok_or_else(|| invalid("permissions must be a list of texts"))?;
    let unknown: BTreeSet<&String> = permissions
        .iter()
        .filter(|p| !PERMISSIONS.contains(&p.as_str()))
        .collect();
    if !unknown.is_empty() {
        let names: Vec<&str> = unknown.iter().map(|s| s.as_str()).collect();
        return Err(invalid(format!(
            "unknown permissions: {}",
            names.join(", ")
        )));
    }
    let commands_error =
        || invalid("commands must be a list of at most 8 different names, like chat");
    let commands = strings(document.get("commands")).ok_or_else(commands_error)?;
    let distinct: BTreeSet<&String> = commands.iter().collect();
    if !commands.iter().all(|c| full(r"[a-z][a-z0-9-]{0,29}", c))
        || commands.len() > MAX_COMMANDS
        || distinct.len() != commands.len()
    {
        return Err(commands_error());
    }
    if !commands.is_empty() && !permissions.iter().any(|p| p == "cli") {
        return Err(invalid("commands need the permission cli"));
    }
    let production = production(document.get("production"))?;
    let min_app = min_app(&document, app_version)?;
    let max_app = max_app(&document, app_version)?;
    Ok(Manifest {
        id,
        name: text(&document, "name", true)?,
        version,
        entry,
        permissions: permissions.into_iter().collect(),
        description: text(&document, "description", false)?,
        author: text(&document, "author", false)?,
        commands,
        production,
        min_app,
        max_app,
    })
}

/// The manifest of the extension in `folder`.
pub fn read_manifest(folder: &Path, app_version: &str) -> Result<Manifest, ManifestError> {
    let path = folder.join(MANIFEST_NAME);
    let unreadable = || invalid(format!("{MANIFEST_NAME} could not be read"));
    let size = path.metadata().map_err(|_| unreadable())?.len();
    if size > MAX_MANIFEST_BYTES {
        return Err(invalid("the manifest is too big"));
    }
    parse_manifest(
        &std::fs::read(&path).map_err(|_| unreadable())?,
        app_version,
    )
}

/// What every extension must have and `folder` does not.
pub fn missing_required(folder: &Path) -> Vec<String> {
    REQUIRED
        .iter()
        .filter(|name| !folder.join(name).exists())
        .map(|s| (*s).to_string())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const APP: &str = "3.0.0";
    const BASE: &str = "id = \"acme.tools\"\nname = \"Tools\"\nversion = \"1.2.3\"\napi = \"0\"\nentry = \"tools.main:activate\"\n";

    fn parse(extra: &str) -> Result<Manifest, ManifestError> {
        parse_manifest(format!("{BASE}{extra}").as_bytes(), APP)
    }

    fn refused(extra: &str) -> String {
        parse(extra).unwrap_err().to_string()
    }

    #[test]
    fn a_valid_manifest_is_read_with_its_defaults() {
        let m = parse("description = \" d \"\nauthor = \"a\"\npermissions = [\"cli\", \"ui.page\"]\ncommands = [\"chat\"]\nproduction = [\"assets/\", \"languages\", \"assets\"]\nmin_app = \"2.4.0\"\nmax_app = \"3.9.0\"\n").unwrap();
        assert_eq!(
            (m.id.as_str(), m.description.as_str(), m.entry.as_str()),
            ("acme.tools", "d", "tools.main:activate")
        );
        assert_eq!(m.production, ["assets"]);
        assert!(
            m.kept().contains("assets")
                && m.kept().contains("languages")
                && m.kept().contains("src")
        );
        let bare = parse("").unwrap();
        assert!(bare.permissions.is_empty() && bare.commands.is_empty() && bare.min_app.is_empty());
    }

    #[test]
    fn each_wrong_field_is_named() {
        let bad = |from: &str, to: &str| {
            parse_manifest(BASE.replace(from, to).as_bytes(), APP)
                .unwrap_err()
                .to_string()
        };
        assert_eq!(
            bad("acme.tools", "Acme"),
            "id must look like author.name, in lowercase"
        );
        assert_eq!(bad("1.2.3", "1.2"), "version must look like 1.2.3");
        assert_eq!(
            bad("api = \"0\"", "api = \"1\""),
            "it needs the API 1 and this app offers the API 0"
        );
        assert_eq!(
            bad("tools.main:activate", "tools"),
            "entry must look like package.module:function"
        );
        assert_eq!(
            bad("name = \"Tools\"\n", "name = \"\"\n"),
            "name must be a text"
        );
        assert_eq!(bad("id = \"acme.tools\"\n", ""), "id must be a text");
        assert_eq!(
            refused("permissions = [\"cli\", \"zeta\", \"alpha\"]\n"),
            "unknown permissions: alpha, zeta"
        );
        assert_eq!(
            refused("permissions = \"cli\"\n"),
            "permissions must be a list of texts"
        );
        assert_eq!(
            refused("commands = [\"chat\"]\n"),
            "commands need the permission cli"
        );
        assert_eq!(
            refused("permissions = [\"cli\"]\ncommands = [\"a\", \"a\"]\n"),
            "commands must be a list of at most 8 different names, like chat"
        );
        assert_eq!(
            refused("production = [\"..\"]\n"),
            "production must list names at the top of the extension, like assets"
        );
    }

    #[test]
    fn a_manifest_that_is_not_for_this_app_is_incompatible() {
        assert_eq!(
            parse("min_app = \"3.1.0\"\n").unwrap_err(),
            ManifestError::Incompatible("it needs Kubescope Next 3.1.0 or later and this is Kubescope Next 3.0.0: update the app first".into())
        );
        assert!(matches!(
            parse("max_app = \"2.9.0\"\n"),
            Err(ManifestError::Incompatible(_))
        ));
        assert_eq!(refused("max_app = \"x\"\n"), "max_app must look like 2.9.0");
        assert_eq!(
            needs_newer_app(format!("{BASE}min_app = \"3.1.0\"").as_bytes(), APP),
            "3.1.0"
        );
        assert_eq!(needs_newer_app(b"not toml [", APP), "");
        assert_eq!(
            needs_older_app(format!("{BASE}max_app = \"2.0.0\"").as_bytes(), APP),
            "2.0.0"
        );
        assert_eq!(needs_older_app(BASE.as_bytes(), APP), "");
        assert!(parse_manifest(&vec![b'#'; 20000], APP).is_err());
    }

    #[test]
    fn the_folder_is_read_and_checked_for_what_every_extension_has() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(
            read_manifest(dir.path(), APP).unwrap_err().to_string(),
            "kubescope-extension.toml could not be read"
        );
        std::fs::write(dir.path().join(MANIFEST_NAME), BASE).unwrap();
        std::fs::write(dir.path().join("LICENSE"), "").unwrap();
        assert_eq!(read_manifest(dir.path(), APP).unwrap().id, "acme.tools");
        assert_eq!(missing_required(dir.path()), ["README.md", "src"]);
    }
}
