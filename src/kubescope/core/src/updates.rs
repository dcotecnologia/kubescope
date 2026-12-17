//! Look for a newer version on GitHub, ported from `kubescope.utils.updates`.
//!
//! This is the one network call the app makes on its own. It asks the public
//! GitHub API for the latest release (or, when there is none, for the tags) and
//! sends nothing but a User-Agent with the app version. It never fails: when the
//! check cannot be done, there is simply nothing to report. Settings can turn it
//! off.

use std::sync::LazyLock;
use std::time::Duration;

use regex::Regex;
use serde_json::Value;

use crate::about::{PROJECT_URL, VERSION};
use crate::pyish::plain;
use crate::redact::first_line;

pub const API_URL: &str = "https://api.github.com/repos/dcotecnologia/kubescope";
pub const TIMEOUT: Duration = Duration::from_secs(10);
/// The stage of a release that is not a pre-release.
pub const FINAL: i64 = 3;
/// Characters of release notes kept.
pub const MAX_NOTES: usize = 20000;

/// major, minor, patch, stage, number
pub type Key = (u64, u64, u64, i64, u64);

static VERSION_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^v?([0-9]+)\.([0-9]+)\.([0-9]+)$").unwrap());
// a version, final or not: 1.3.0, v1.3.0-rc1, 1.3.0rc1, 1.3.0-rc.1, 1.3.0a2, 1.3.0-beta1
static RELEASE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^v?([0-9]+)\.([0-9]+)\.([0-9]+)(?:[-.]?(dev|alpha|a|beta|b|rc|c)[-.]?([0-9]*))?$")
        .unwrap()
});
static DIGEST: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^sha256:([0-9a-f]{64})$").unwrap());

/// How far along a version is: a dev build, an alpha, a beta, a candidate.
fn stage(word: &str) -> i64 {
    match word {
        "dev" => -1,
        "a" | "alpha" => 0,
        "b" | "beta" => 1,
        _ => 2,
    }
}

/// As the package writes the stages.
fn spelled(stage: i64) -> &'static str {
    match stage {
        -1 => "dev",
        0 => "a",
        1 => "b",
        _ => "rc",
    }
}

/// As the tag writes the stages.
fn tagged(stage: i64) -> &'static str {
    match stage {
        -1 => "dev",
        0 => "alpha",
        1 => "beta",
        _ => "rc",
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asset {
    /// "kubescope_0.3.0_amd64.deb"
    pub name: String,
    /// Where GitHub serves the file, built here from the project.
    pub url: String,
    /// The digest GitHub published for the file.
    pub sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    /// "0.3.0"
    pub version: String,
    /// The page of the release on GitHub.
    pub url: String,
    /// The changelog of the release, in Markdown.
    pub notes: String,
    /// The files that carry a published digest.
    pub assets: Vec<Asset>,
}

/// Why GitHub could not be asked.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum FetchError {
    #[error("HTTP Error {code}")]
    Http {
        code: u16,
        /// `X-RateLimit-Remaining`
        remaining: Option<String>,
        /// `X-RateLimit-Reset`
        reset: Option<String>,
    },
    #[error("{0}")]
    Network(String),
    #[error("{0}")]
    Json(String),
}

/// Asks GitHub for a path of the API of the project.
pub trait Fetch {
    fn get(&self, path: &str) -> Result<Value, FetchError>;
}

/// The real thing: the public API, with the version of the app as User-Agent.
pub struct Github;

impl Fetch for Github {
    fn get(&self, path: &str) -> Result<Value, FetchError> {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_global(Some(TIMEOUT))
            .http_status_as_error(false)
            .build()
            .into();
        let mut response = agent
            .get(format!("{API_URL}{path}"))
            .header("Accept", "application/vnd.github+json")
            .header("User-Agent", format!("{}/{VERSION}", crate::app::COMMAND))
            .call()
            .map_err(|error| FetchError::Network(error.to_string()))?;
        let code = response.status().as_u16();
        if code >= 400 {
            let header = |name: &str| {
                response
                    .headers()
                    .get(name)
                    .and_then(|v| v.to_str().ok())
                    .map(String::from)
            };
            return Err(FetchError::Http {
                code,
                remaining: header("X-RateLimit-Remaining"),
                reset: header("X-RateLimit-Reset"),
            });
        }
        response
            .body_mut()
            .read_json()
            .map_err(|error| FetchError::Json(error.to_string()))
    }
}

/// A "v1.2.3" or "1.2.3" tag as numbers; anything else (a pre-release such as
/// "v1.2.3-rc1", or a tag that is not a version) is `None`.
pub fn parse_version(text: &str) -> Option<(u64, u64, u64)> {
    let found = VERSION_RE.captures(text.trim())?;
    let number = |at: usize| found[at].parse().ok();
    Some((number(1)?, number(2)?, number(3)?))
}

/// A version, final or not, as numbers that order it: 1.3.0rc1 comes after
/// 1.3.0b2 and before 1.3.0; `None` when it is not a version.
pub fn release_key(text: &str) -> Option<Key> {
    let found = RELEASE_RE.captures(text.trim())?;
    let number = |at: usize| found[at].parse::<u64>().ok();
    let (major, minor, patch) = (number(1)?, number(2)?, number(3)?);
    let Some(word) = found.get(4) else {
        return Some((major, minor, patch, FINAL, 0));
    };
    let count = found.get(5).map_or("", |m| m.as_str());
    let count = if count.is_empty() {
        0
    } else {
        count.parse().ok()?
    };
    Some((major, minor, patch, stage(word.as_str()), count))
}

pub fn is_pre_release(key: Key) -> bool {
    key.3 != FINAL
}

fn base(key: Key) -> String {
    format!("{}.{}.{}", key.0, key.1, key.2)
}

/// The version as the package spells it, such as 1.3.0rc2: what the names of the
/// files of a release carry.
pub fn package_version(key: Key) -> String {
    if key.3 == FINAL {
        base(key)
    } else {
        format!("{}{}{}", base(key), spelled(key.3), key.4)
    }
}

/// The names a release of this version may have been tagged with.
fn tags_of(key: Key) -> Vec<String> {
    let tag = if key.3 == FINAL {
        base(key)
    } else {
        format!("{}-{}{}", base(key), tagged(key.3), key.4)
    };
    vec![format!("v{tag}"), tag]
}

/// `urllib.parse.quote`: everything but letters, digits and `_.-~/` is escaped.
fn quote(text: &str) -> String {
    text.bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'_' | b'.' | b'-' | b'~' | b'/' => {
                (byte as char).to_string()
            }
            _ => format!("%{byte:02X}"),
        })
        .collect()
}

fn tag_name(release: &Value) -> Option<&str> {
    release.get("tag_name").and_then(Value::as_str)
}

fn truthy(value: Option<&Value>) -> bool {
    crate::pyish::truthy(value).is_some()
}

/// Whether GitHub describes a release that is out and has a version in its tag.
fn published_release(release: &Value) -> bool {
    release.is_object()
        && !truthy(release.get("draft"))
        && tag_name(release).is_some_and(|t| release_key(t).is_some())
}

/// Whether GitHub describes a release of a plain version: not a draft, not marked
/// as a pre-release and not tagged as one (v1.3.0-rc1).
fn stable(release: &Value) -> bool {
    published_release(release)
        && !truthy(release.get("prerelease"))
        && tag_name(release).is_some_and(|t| parse_version(t).is_some())
}

/// A release for a tag name. The link is built here, not taken from the answer,
/// so it always points at this project; the version is the one of the package,
/// which names the files.
fn release(tag: &str) -> Option<Release> {
    let key = release_key(tag)?;
    Some(Release {
        version: package_version(key),
        url: format!("{PROJECT_URL}/releases/tag/{}", quote(tag.trim())),
        notes: String::new(),
        assets: Vec::new(),
    })
}

/// The files of a release that GitHub gave a sha256 for. The download link is
/// built here, so it always points at this project.
fn assets(tag: &str, items: Option<&Value>) -> Vec<Asset> {
    let mut found = Vec::new();
    for item in items.and_then(Value::as_array).into_iter().flatten() {
        let Some(item) = item.as_object() else {
            continue;
        };
        let name = item
            .get("name")
            .and_then(Value::as_str)
            .filter(|n| !n.is_empty() && !n.contains('/'));
        let digest = item.get("digest").map_or_else(|| "None".to_string(), plain);
        if let (Some(name), Some(digest)) = (name, DIGEST.captures(&digest)) {
            found.push(Asset {
                name: name.into(),
                url: format!(
                    "{PROJECT_URL}/releases/download/{}/{}",
                    quote(tag.trim()),
                    quote(name)
                ),
                sha256: digest[1].into(),
            });
        }
    }
    found
}

/// The release GitHub described, with its notes and files; `None` when the
/// answer is not a release of a plain version.
fn published(data: &Value) -> Option<Release> {
    let tag = tag_name(data)?;
    let mut found = release(tag)?;
    if let Some(body) = data.get("body").and_then(Value::as_str) {
        found.notes = body.trim().chars().take(MAX_NOTES).collect();
    }
    found.assets = assets(tag, data.get("assets"));
    Some(found)
}

/// The published release of a version such as "0.9.1" or "1.3.0rc1"; `None` when
/// the project has none. Network errors are returned.
pub fn release_of(fetch: &dyn Fetch, version: &str) -> Result<Option<Release>, FetchError> {
    let Some(wanted) = release_key(version) else {
        return Ok(None);
    };
    for name in tags_of(wanted) {
        match fetch.get(&format!("/releases/tags/{}", quote(&name))) {
            Ok(document) => {
                if let Some(found) = published(&document) {
                    return Ok(Some(found));
                }
            }
            Err(FetchError::Http { code: 404, .. }) => {}
            Err(error) => return Err(error),
        }
    }
    Ok(None)
}

/// The first of the items with the highest key, as Python's `max` finds it.
fn best<'a>(
    items: impl Iterator<Item = &'a Value>,
    key: impl Fn(&Value) -> Key,
) -> Option<&'a Value> {
    items.fold(None, |best: Option<&Value>, item| match best {
        Some(current) if key(item) <= key(current) => Some(current),
        _ => Some(item),
    })
}

fn listed(fetch: &dyn Fetch) -> Result<Vec<Value>, FetchError> {
    let document = fetch.get("/releases?per_page=30")?;
    Ok(document.as_array().cloned().unwrap_or_default())
}

/// The newest stable release; when the project has none, the highest version
/// among its tags. With `pre_releases`, the newest release of any kind: an alpha,
/// a beta or a release candidate counts, for whoever runs one.
pub fn latest_release(
    fetch: &dyn Fetch,
    pre_releases: bool,
) -> Result<Option<Release>, FetchError> {
    if pre_releases {
        let usable: Vec<Value> = listed(fetch)?
            .into_iter()
            .filter(published_release)
            .collect();
        let key = |item: &Value| {
            tag_name(item)
                .and_then(release_key)
                .unwrap_or((0, 0, 0, 0, 0))
        };
        return Ok(best(usable.iter(), key).and_then(published));
    }
    let latest = fetch.get("/releases/latest")?;
    if latest.is_object() && tag_name(&latest).is_some() {
        if stable(&latest) {
            return Ok(published(&latest));
        }
        // the newest release is an alpha, a beta or a release candidate, which a
        // stable installation never updates to: look for the newest stable one
        let stable_ones: Vec<Value> = listed(fetch)?.into_iter().filter(stable).collect();
        let key = |item: &Value| {
            let (a, b, c) = tag_name(item).and_then(parse_version).unwrap_or((0, 0, 0));
            (a, b, c, 0, 0)
        };
        return Ok(best(stable_ones.iter(), key).and_then(published));
    }
    let tags = fetch.get("/tags")?;
    let versions: Vec<&str> = tags
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|tag| tag.get("name").and_then(Value::as_str))
        .filter(|name| parse_version(name).is_some())
        .collect();
    let mut newest: Option<&str> = None;
    for name in versions {
        if newest.is_none_or(|current| parse_version(name) > parse_version(current)) {
            newest = Some(name);
        }
    }
    Ok(newest.and_then(release))
}

/// The newest release that the running version may update to: a pre-release is
/// offered the newest of any kind, a stable one only a stable one.
pub fn latest_release_for(fetch: &dyn Fetch, current: &str) -> Result<Option<Release>, FetchError> {
    let installed = release_key(current);
    latest_release(fetch, installed.is_some_and(is_pre_release))
}

#[derive(Debug, Clone, PartialEq)]
pub struct UpdateCheck {
    /// "current", "available" or "failed"
    pub status: &'static str,
    /// The newer release, when there is one.
    pub release: Option<Release>,
    /// When GitHub lets this address ask again.
    pub limited_until: Option<f64>,
}

/// When GitHub lets the address ask again, if it refused for asking too often
/// (the time it gives, in seconds since the epoch).
fn limited_until(error: &FetchError) -> Option<f64> {
    let FetchError::Http {
        code: 403 | 429,
        remaining,
        reset,
    } = error
    else {
        return None;
    };
    if remaining.as_deref().unwrap_or("0") != "0" {
        return None;
    }
    reset.as_deref()?.trim().parse().ok()
}

/// Whether a release newer than the running version exists. A stable
/// installation is offered only stable releases. An alpha, a beta or a release
/// candidate is offered the next pre-release as well as the stable release. A
/// version that cannot be compared counts as current.
pub fn check_for_update(fetch: &dyn Fetch, current: &str) -> UpdateCheck {
    let installed = release_key(current);
    let release = match latest_release_for(fetch, current) {
        Ok(release) => release,
        Err(error) => {
            // offline, rate limited, bad answer
            let _detail = first_line(&error.to_string());
            return UpdateCheck {
                status: "failed",
                release: None,
                limited_until: limited_until(&error),
            };
        }
    };
    let newest = release.as_ref().and_then(|r| release_key(&r.version));
    match (release, installed, newest) {
        (Some(release), Some(installed), Some(newest)) if newest > installed => UpdateCheck {
            status: "available",
            release: Some(release),
            limited_until: None,
        },
        _ => UpdateCheck {
            status: "current",
            release: None,
            limited_until: None,
        },
    }
}
