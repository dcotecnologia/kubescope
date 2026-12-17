//! Where the extensions live: install, uninstall and reinstall them, ported from
//! `kubescope.extensions.store`.
//!
//! An extension comes bundled with the app or is installed from a zip or a
//! repository into the configuration folder. Installing is two steps, so the
//! person decides between them: `prepare` unpacks the archive into a staging
//! folder and reports what it is (its manifest, where it came from, the sha256 of
//! its content, what it replaces) and `install` puts it in place. Nothing of an
//! extension runs here.
//!
//! A bundled extension is part of the app, so uninstalling it only records that
//! the person does not want it, and reinstalling takes that back.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use chrono::{DateTime, Utc};
use regex::Regex;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use crate::archive::{self, IGNORED};
use crate::manifest::{MANIFEST_NAME, Manifest, ManifestError, missing_required, read_manifest};
use crate::pyish::dumps;

pub const REGISTRY: &str = "registry.json";
const SOURCE_MAX: usize = 500;
/// Folders down, where the manifest is looked for.
pub const MAX_DEPTH: usize = 3;

/// What was asked cannot be done; the message says why.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct StoreError(pub String);

fn fail<T>(message: impl Into<String>) -> Result<T, StoreError> {
    Err(StoreError(message.into()))
}

impl From<archive::ArchiveError> for StoreError {
    fn from(error: archive::ArchiveError) -> Self {
        Self(error.0)
    }
}

impl From<ManifestError> for StoreError {
    fn from(error: ManifestError) -> Self {
        Self(error.to_string())
    }
}

/// An extension unpacked and waiting for the person's decision.
#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    pub manifest: Manifest,
    /// "file name.zip" or "github owner/repo@ref"
    pub source: String,
    /// Of the files, from the folder of the manifest.
    pub sha256: String,
    /// Where it is staged.
    pub folder: PathBuf,
    /// The version installed now, if any.
    pub replaces: Option<Manifest>,
    /// It replaces one whose sha256 differs.
    pub content_changed: bool,
    /// Linked, not copied: `folder` is the author's own.
    pub dev: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Installed {
    pub manifest: Manifest,
    pub folder: PathBuf,
    /// "bundled" for the ones that ship with the app.
    pub source: String,
    pub sha256: String,
    pub bundled: bool,
    /// Run from the author's folder, which is watched.
    pub dev: bool,
    /// When it was first installed, UTC; empty for a bundled one.
    pub installed_at: String,
    /// When its files were last put in place.
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Default)]
struct Entry {
    source: String,
    sha256: String,
    path: Option<String>,
    installed_at: Option<String>,
    updated_at: Option<String>,
}

fn moment(time: SystemTime) -> String {
    DateTime::<Utc>::from(time)
        .format("%Y-%m-%dT%H:%M:%S+00:00")
        .to_string()
}

fn now() -> String {
    moment(SystemTime::now())
}

/// When the folder of an extension that was installed before the dates were kept
/// last changed.
fn modified(folder: &Path) -> String {
    folder
        .metadata()
        .and_then(|m| m.modified())
        .map(moment)
        .unwrap_or_default()
}

fn valid_id(id: &str) -> bool {
    Regex::new(r"^[a-z0-9][a-z0-9_.-]{0,99}$")
        .unwrap()
        .is_match(id)
}

fn cut(text: &str, chars: usize) -> String {
    text.chars().take(chars).collect()
}

pub struct ExtensionStore {
    directory: PathBuf,
    bundled: Option<PathBuf>,
    app_version: String,
    installed: BTreeMap<String, Entry>,
    removed: BTreeSet<String>,
    /// Installed, but not made for this app: the reason, by id.
    pub incompatible: BTreeMap<String, String>,
}

fn string_of(entry: &Map<String, Value>, key: &str) -> Option<String> {
    entry.get(key).and_then(Value::as_str).map(str::to_string)
}

impl ExtensionStore {
    pub fn new(directory: &Path, bundled: Option<&Path>, app_version: &str) -> Self {
        let mut store = Self {
            directory: directory.to_path_buf(),
            bundled: bundled.map(Path::to_path_buf),
            app_version: app_version.to_string(),
            installed: BTreeMap::new(),
            removed: BTreeSet::new(),
            incompatible: BTreeMap::new(),
        };
        store.load();
        store
    }

    // the registry of what was installed and what was removed

    fn load(&mut self) {
        let Ok(text) = fs::read_to_string(self.directory.join(REGISTRY)) else {
            return;
        };
        let Ok(Value::Object(document)) = serde_json::from_str::<Value>(&text) else {
            return;
        };
        if let Some(Value::Object(installed)) = document.get("installed") {
            for (key, entry) in installed {
                let Value::Object(entry) = entry else {
                    continue;
                };
                let (Some(source), Some(sha256)) =
                    (string_of(entry, "source"), string_of(entry, "sha256"))
                else {
                    continue;
                };
                if !valid_id(key) {
                    continue;
                }
                self.installed.insert(
                    key.clone(),
                    Entry {
                        source: cut(&source, SOURCE_MAX),
                        sha256: cut(&sha256, 64),
                        path: string_of(entry, "path").map(|p| cut(&p, SOURCE_MAX)),
                        installed_at: string_of(entry, "installed_at").map(|p| cut(&p, 40)),
                        updated_at: string_of(entry, "updated_at").map(|p| cut(&p, 40)),
                    },
                );
            }
        }
        if let Some(Value::Array(removed)) = document.get("removed") {
            self.removed = removed
                .iter()
                .filter_map(Value::as_str)
                .filter(|one| valid_id(one))
                .map(str::to_string)
                .collect();
        }
    }

    fn save(&self) -> Result<(), StoreError> {
        let io = |e: std::io::Error| StoreError(e.to_string());
        fs::create_dir_all(&self.directory).map_err(io)?;
        let installed: Map<String, Value> = self
            .installed
            .iter()
            .map(|(id, e)| {
                let mut entry = Map::new();
                entry.insert("source".into(), json!(e.source));
                entry.insert("sha256".into(), json!(e.sha256));
                for (key, value) in [
                    ("path", &e.path),
                    ("installed_at", &e.installed_at),
                    ("updated_at", &e.updated_at),
                ] {
                    if let Some(value) = value {
                        entry.insert(key.into(), json!(value));
                    }
                }
                (id.clone(), Value::Object(entry))
            })
            .collect();
        let document =
            json!({"installed": installed, "removed": self.removed.iter().collect::<Vec<_>>()});
        let path = self.directory.join(REGISTRY);
        let temporary = path.with_extension("tmp");
        fs::write(&temporary, dumps(&document, 2) + "\n").map_err(io)?;
        fs::rename(&temporary, &path).map_err(io)
    }

    // what is there

    fn folder(&self, extension: &str) -> PathBuf {
        self.directory.join("installed").join(extension)
    }

    fn bundled_ones(&self) -> Vec<Installed> {
        let Some(bundled) = self.bundled.as_ref().filter(|b| b.is_dir()) else {
            return Vec::new();
        };
        let mut folders: Vec<PathBuf> = fs::read_dir(bundled)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .collect();
        folders.sort();
        folders
            .into_iter()
            .filter_map(|folder| {
                // a package that has no manifest is not an extension
                let manifest = read_manifest(&folder, &self.app_version).ok()?;
                Some(Installed {
                    manifest,
                    folder,
                    source: "bundled".into(),
                    sha256: String::new(),
                    bundled: true,
                    dev: false,
                    installed_at: String::new(),
                    updated_at: String::new(),
                })
            })
            .collect()
    }

    /// What the app runs: the installed ones, and the bundled ones the person did
    /// not uninstall and did not replace.
    pub fn installed(&mut self) -> Vec<Installed> {
        let mut found = Vec::new();
        self.incompatible.clear();
        for (extension, entry) in &self.installed {
            let folder = entry
                .path
                .as_ref()
                .map_or_else(|| self.folder(extension), PathBuf::from);
            let manifest = match read_manifest(&folder, &self.app_version) {
                Ok(manifest) => manifest,
                Err(ManifestError::Incompatible(reason)) => {
                    // it stays installed, but does not run on this app
                    self.incompatible.insert(extension.clone(), reason);
                    continue;
                }
                Err(ManifestError::Invalid(_)) => continue,
            };
            found.push(Installed {
                manifest,
                source: entry.source.clone(),
                sha256: entry.sha256.clone(),
                bundled: false,
                dev: entry.path.is_some(),
                installed_at: entry
                    .installed_at
                    .clone()
                    .filter(|t| !t.is_empty())
                    .unwrap_or_else(|| modified(&folder)),
                updated_at: entry
                    .updated_at
                    .clone()
                    .filter(|t| !t.is_empty())
                    .unwrap_or_else(|| modified(&folder)),
                folder,
            });
        }
        let taken: BTreeSet<String> = found.iter().map(|one| one.manifest.id.clone()).collect();
        found.extend(self.bundled_ones().into_iter().filter(|one| {
            !self.removed.contains(&one.manifest.id) && !taken.contains(&one.manifest.id)
        }));
        found.sort_by(|a, b| a.manifest.id.cmp(&b.manifest.id));
        found
    }

    /// Delete from the extensions that were installed with their whole repository
    /// what is only for developing them; one run from its author's folder is never
    /// touched. What was removed, by id.
    pub fn prune_installed(&self) -> BTreeMap<String, Vec<String>> {
        let mut removed = BTreeMap::new();
        for (extension, entry) in &self.installed {
            let folder = self.folder(extension);
            if entry.path.is_some() || !folder.is_dir() {
                continue;
            }
            // damaged: nothing is deleted from what cannot be read
            let Ok(manifest) = read_manifest(&folder, &self.app_version) else {
                continue;
            };
            let names = archive::prune(&folder, &manifest.kept());
            if !names.is_empty() {
                removed.insert(extension.clone(), names);
            }
        }
        removed
    }

    /// The bundled extensions the person uninstalled, to reinstall.
    pub fn removed_bundled(&self) -> Vec<Manifest> {
        self.bundled_ones()
            .into_iter()
            .filter(|one| {
                self.removed.contains(&one.manifest.id)
                    && !self.installed.contains_key(&one.manifest.id)
            })
            .map(|one| one.manifest)
            .collect()
    }

    /// Where an installed extension came from, to fetch it again.
    pub fn source_of(&self, extension: &str) -> Result<String, StoreError> {
        match self.installed.get(extension) {
            Some(entry) => Ok(entry.source.clone()),
            None => fail(format!("{extension} was not installed from an archive")),
        }
    }

    // install

    fn new_staging(&self) -> Result<PathBuf, StoreError> {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let seed = format!(
            "{nanos}-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        );
        let name: String = Sha256::digest(seed.as_bytes())
            .iter()
            .take(16)
            .map(|b| format!("{b:02x}"))
            .collect();
        let staging = self.directory.join("staging").join(name);
        fs::create_dir_all(&staging).map_err(|e| StoreError(e.to_string()))?;
        Ok(staging)
    }

    /// What is in `staging`, with the sha256 of the files from the folder of the
    /// manifest, wherever that folder is and whatever it is called, so that the
    /// same version has the same hash from a folder and from a repository.
    fn describe(&mut self, staging: &Path, source: &str) -> Result<Candidate, StoreError> {
        let root = root_of(staging)?;
        let manifest = read_manifest(&root, &self.app_version)?;
        require(&root)?;
        let digest = archive::tree_digest(&root);
        let current = self
            .installed()
            .into_iter()
            .find(|one| one.manifest.id == manifest.id);
        Ok(Candidate {
            manifest,
            source: cut(source, SOURCE_MAX),
            sha256: digest.clone(),
            folder: root,
            content_changed: current
                .as_ref()
                .is_some_and(|c| !c.sha256.is_empty() && c.sha256 != digest),
            replaces: current.map(|c| c.manifest),
            dev: false,
        })
    }

    /// Unpack `data`, a zip, and say what it is; nothing is installed.
    pub fn prepare(&mut self, data: &[u8], source: &str) -> Result<Candidate, StoreError> {
        let staging = self.new_staging()?;
        let result = archive::extract(data, &staging)
            .map_err(StoreError::from)
            .and_then(|()| self.describe(&staging, source));
        if result.is_err() {
            let _ = fs::remove_dir_all(&staging);
        }
        result
    }

    /// Copy the folder `source` and say what it is; nothing is installed. The
    /// manifest is looked for in it, so any folder of the repository will do.
    pub fn prepare_folder(&mut self, source: &Path) -> Result<Candidate, StoreError> {
        let staging = self.new_staging()?;
        let result = archive::copy_tree(source, &staging)
            .map_err(StoreError::from)
            .and_then(|()| self.describe(&staging, &format!("folder {}", source.display())));
        if result.is_err() {
            let _ = fs::remove_dir_all(&staging);
        }
        result
    }

    /// Say what the folder `source` is, to run it from where it is: nothing is
    /// copied, so the author edits it and the app follows.
    pub fn prepare_link(&mut self, source: &Path) -> Result<Candidate, StoreError> {
        let resolved = source
            .canonicalize()
            .map_err(|e| StoreError(e.to_string()))?;
        let root = root_of(&resolved)?;
        let manifest = read_manifest(&root, &self.app_version)?;
        require(&root)?;
        let current = self
            .installed()
            .into_iter()
            .find(|one| one.manifest.id == manifest.id);
        Ok(Candidate {
            manifest,
            source: cut(&format!("dev {}", root.display()), SOURCE_MAX),
            sha256: String::new(),
            folder: root,
            replaces: current.map(|c| c.manifest),
            content_changed: false,
            dev: true,
        })
    }

    /// The staging folder of a prepared extension; an error for a folder that is
    /// not one of ours.
    fn staging_of(&self, candidate: &Candidate) -> Result<PathBuf, StoreError> {
        let not_ours = || StoreError("That is not a prepared extension".into());
        let base = self
            .directory
            .join("staging")
            .canonicalize()
            .map_err(|_| not_ours())?;
        let folder = candidate.folder.canonicalize().map_err(|_| not_ours())?;
        let first = folder
            .strip_prefix(&base)
            .ok()
            .and_then(|p| p.components().next())
            .ok_or_else(not_ours)?;
        Ok(base.join(first))
    }

    /// Put a prepared extension in place, replacing the one with its id.
    pub fn install(&mut self, candidate: &Candidate) -> Result<Installed, StoreError> {
        let extension = candidate.manifest.id.clone();
        if !valid_id(&extension) {
            return fail("That is not a valid id");
        }
        if candidate.dev {
            return self.link(candidate);
        }
        let io = |e: std::io::Error| StoreError(e.to_string());
        let staged = self.staging_of(candidate)?;
        let target = self.folder(&extension);
        fs::create_dir_all(target.parent().unwrap_or(&self.directory)).map_err(io)?;
        let previous = target.with_file_name(format!("{extension}.old"));
        let _ = fs::remove_dir_all(&previous);
        if target.exists() {
            fs::rename(&target, &previous).map_err(io)?;
        }
        fs::rename(&candidate.folder, &target).map_err(io)?;
        // only production stays; the digest was of everything
        archive::prune(&target, &candidate.manifest.kept());
        let _ = fs::remove_dir_all(&previous);
        let _ = fs::remove_dir_all(&staged);
        let moment = now();
        let first = self
            .installed
            .get(&extension)
            .and_then(|e| e.installed_at.clone())
            .filter(|t| !t.is_empty());
        let installed_at = first.unwrap_or_else(|| moment.clone());
        self.installed.insert(
            extension.clone(),
            Entry {
                source: candidate.source.clone(),
                sha256: candidate.sha256.clone(),
                path: None,
                installed_at: Some(installed_at.clone()),
                updated_at: Some(moment.clone()),
            },
        );
        self.save()?;
        Ok(Installed {
            manifest: candidate.manifest.clone(),
            folder: target,
            source: candidate.source.clone(),
            sha256: candidate.sha256.clone(),
            bundled: false,
            dev: false,
            installed_at,
            updated_at: moment,
        })
    }

    /// Record that an extension runs from the folder of its author.
    fn link(&mut self, candidate: &Candidate) -> Result<Installed, StoreError> {
        let extension = candidate.manifest.id.clone();
        if self
            .installed
            .get(&extension)
            .is_none_or(|e| e.path.is_none())
        {
            let _ = fs::remove_dir_all(self.folder(&extension)); // a copy
        }
        let moment = now();
        let first = self
            .installed
            .get(&extension)
            .and_then(|e| e.installed_at.clone())
            .filter(|t| !t.is_empty());
        let installed_at = first.unwrap_or_else(|| moment.clone());
        self.installed.insert(
            extension,
            Entry {
                source: candidate.source.clone(),
                sha256: String::new(),
                path: Some(candidate.folder.display().to_string()),
                installed_at: Some(installed_at.clone()),
                updated_at: Some(moment.clone()),
            },
        );
        self.save()?;
        Ok(Installed {
            manifest: candidate.manifest.clone(),
            folder: candidate.folder.clone(),
            source: candidate.source.clone(),
            sha256: String::new(),
            bundled: false,
            dev: true,
            installed_at,
            updated_at: moment,
        })
    }

    /// Throw away a prepared extension the person declined (the folder of one that
    /// is linked is the author's, and stays).
    pub fn discard(&self, candidate: &Candidate) -> Result<(), StoreError> {
        if candidate.dev {
            return Ok(());
        }
        let _ = fs::remove_dir_all(self.staging_of(candidate)?);
        Ok(())
    }

    // uninstall and reinstall

    /// Remove an installed extension; a bundled one is only set aside.
    pub fn uninstall(&mut self, extension: &str) -> Result<(), StoreError> {
        if let Some(entry) = self.installed.remove(extension) {
            if entry.path.is_none() {
                // not the author's own
                let _ = fs::remove_dir_all(self.folder(extension));
            }
        } else if self
            .bundled_ones()
            .iter()
            .any(|one| one.manifest.id == extension)
        {
            self.removed.insert(extension.to_string());
        } else {
            return fail(format!("{extension} is not installed"));
        }
        self.save()
    }

    /// Reinstall a bundled extension the person uninstalled.
    pub fn restore_bundled(&mut self, extension: &str) -> Result<(), StoreError> {
        if !self.removed.remove(extension) {
            return fail(format!("{extension} was not uninstalled"));
        }
        self.save()
    }
}

fn require(root: &Path) -> Result<(), StoreError> {
    let missing = missing_required(root);
    if missing.is_empty() {
        Ok(())
    } else {
        fail(format!("It lacks {}", missing.join(", ")))
    }
}

/// The folder with the manifest, looked for from the top: the shallowest one (a
/// repository has its code in a folder, or in a folder of its own).
fn root_of(staging: &Path) -> Result<PathBuf, StoreError> {
    let mut level = vec![staging.to_path_buf()];
    for _ in 0..=MAX_DEPTH {
        let found: Vec<&PathBuf> = level
            .iter()
            .filter(|f| f.join(MANIFEST_NAME).is_file())
            .collect();
        match found.len() {
            1 => return Ok(found[0].clone()),
            0 => {}
            _ => return fail(format!("There is more than one {MANIFEST_NAME} in it")),
        }
        let mut next = Vec::new();
        for folder in &level {
            let mut children: Vec<PathBuf> = fs::read_dir(folder)
                .into_iter()
                .flatten()
                .flatten()
                .map(|e| e.path())
                .collect();
            children.sort();
            next.extend(children.into_iter().filter(|child| {
                let name = child.file_name().and_then(|n| n.to_str()).unwrap_or("");
                child.is_dir() && !child.is_symlink() && !IGNORED.contains(&name)
            }));
        }
        level = next;
    }
    fail(format!("There is no {MANIFEST_NAME} in it"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Cursor, Write};
    use zip::write::SimpleFileOptions;

    const APP: &str = "3.0.0";

    fn manifest(id: &str, version: &str, extra: &str) -> String {
        format!(
            "id = \"{id}\"\nname = \"N\"\nversion = \"{version}\"\napi = \"0\"\nentry = \"m:f\"\n{extra}"
        )
    }

    fn extension_zip(id: &str, version: &str, extra: &str, junk: bool) -> Vec<u8> {
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let options = SimpleFileOptions::default();
        let mut files = vec![
            (
                format!("pack/{MANIFEST_NAME}"),
                manifest(id, version, extra),
            ),
            ("pack/LICENSE".to_string(), "l".to_string()),
            ("pack/README.md".to_string(), "r".to_string()),
            ("pack/src/m.rs".to_string(), "fn f() {}".to_string()),
        ];
        if junk {
            files.push(("pack/Makefile".to_string(), "m".to_string()));
        }
        for (name, content) in files {
            writer.start_file(name, options).unwrap();
            writer.write_all(content.as_bytes()).unwrap();
        }
        writer.finish().unwrap().into_inner()
    }

    fn open(dir: &Path) -> ExtensionStore {
        ExtensionStore::new(&dir.join("ext"), Some(&dir.join("bundled")), APP)
    }

    fn bundled(dir: &Path, id: &str) {
        let folder = dir.join("bundled").join(id);
        fs::create_dir_all(folder.join("src")).unwrap();
        for file in ["LICENSE", "README.md"] {
            fs::write(folder.join(file), "x").unwrap();
        }
        fs::write(folder.join(MANIFEST_NAME), manifest(id, "1.0.0", "")).unwrap();
    }

    #[test]
    fn an_archive_is_prepared_then_installed_with_only_what_is_for_production() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = open(dir.path());
        let candidate = store
            .prepare(
                &extension_zip("acme.tools", "1.0.0", "", true),
                "file t.zip",
            )
            .unwrap();
        assert_eq!(
            (candidate.manifest.id.as_str(), candidate.source.as_str()),
            ("acme.tools", "file t.zip")
        );
        assert!(candidate.replaces.is_none() && !candidate.dev && candidate.sha256.len() == 64);
        let installed = store.install(&candidate).unwrap();
        assert!(
            installed.folder.join("src/m.rs").exists()
                && !installed.folder.join("Makefile").exists()
        );
        assert!(!installed.installed_at.is_empty());
        let mut again = open(dir.path());
        let list = again.installed();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].sha256, candidate.sha256);
        assert_eq!(again.source_of("acme.tools").unwrap(), "file t.zip");
        assert_eq!(
            again.source_of("nope").unwrap_err().0,
            "nope was not installed from an archive"
        );
    }

    #[test]
    fn a_new_version_says_what_it_replaces_and_whether_the_content_changed() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = open(dir.path());
        let first = store
            .prepare(&extension_zip("acme.tools", "1.0.0", "", false), "a")
            .unwrap();
        store.install(&first).unwrap();
        let second = store
            .prepare(&extension_zip("acme.tools", "1.1.0", "", false), "b")
            .unwrap();
        assert_eq!(second.replaces.as_ref().unwrap().version, "1.0.0");
        assert!(second.content_changed);
        store.install(&second).unwrap();
        assert_eq!(store.installed()[0].manifest.version, "1.1.0");
        assert!(!store.directory.join("installed/acme.tools.old").exists());
    }

    #[test]
    fn declining_or_failing_leaves_nothing_behind() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = open(dir.path());
        let candidate = store
            .prepare(&extension_zip("acme.tools", "1.0.0", "", false), "a")
            .unwrap();
        store.discard(&candidate).unwrap();
        assert!(!candidate.folder.exists());
        assert_eq!(
            store.prepare(b"nope", "a").unwrap_err().0,
            "It is not a zip file"
        );
        let staging = store.directory.join("staging");
        assert_eq!(fs::read_dir(staging).unwrap().count(), 0);
        let foreign = Candidate {
            folder: dir.path().to_path_buf(),
            ..candidate
        };
        assert_eq!(
            store.install(&foreign).unwrap_err().0,
            "That is not a prepared extension"
        );
    }

    #[test]
    fn a_folder_that_lacks_what_every_extension_has_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = open(dir.path());
        let source = dir.path().join("src-ext");
        fs::create_dir_all(source.join("inner")).unwrap();
        fs::write(
            source.join("inner").join(MANIFEST_NAME),
            manifest("acme.tools", "1.0.0", ""),
        )
        .unwrap();
        assert_eq!(
            store.prepare_folder(&source).unwrap_err().0,
            "It lacks LICENSE, README.md, src"
        );
        assert_eq!(
            store.prepare_link(&source).unwrap_err().0,
            "It lacks LICENSE, README.md, src"
        );
        assert_eq!(
            store
                .prepare_folder(&dir.path().join("none"))
                .unwrap_err()
                .0,
            "It is not a folder"
        );
        fs::create_dir_all(source.join("other")).unwrap();
        fs::write(source.join("other").join(MANIFEST_NAME), "x").unwrap();
        assert_eq!(
            store.prepare_folder(&source).unwrap_err().0,
            "There is more than one kubescope-extension.toml in it"
        );
    }

    #[test]
    fn an_extension_can_run_from_the_folder_of_its_author() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = open(dir.path());
        let source = dir.path().join("mine");
        fs::create_dir_all(source.join("src")).unwrap();
        for file in ["LICENSE", "README.md"] {
            fs::write(source.join(file), "x").unwrap();
        }
        fs::write(
            source.join(MANIFEST_NAME),
            manifest("acme.mine", "1.0.0", ""),
        )
        .unwrap();
        let candidate = store.prepare_link(&source).unwrap();
        assert!(candidate.dev && candidate.sha256.is_empty());
        let linked = store.install(&candidate).unwrap();
        assert!(linked.dev);
        store.discard(&candidate).unwrap();
        assert!(source.exists());
        store.uninstall("acme.mine").unwrap();
        assert!(source.exists() && store.installed().is_empty());
    }

    #[test]
    fn a_bundled_extension_is_set_aside_and_brought_back() {
        let dir = tempfile::tempdir().unwrap();
        bundled(dir.path(), "kubescope.gabi");
        let mut store = open(dir.path());
        assert_eq!(store.installed()[0].source, "bundled");
        store.uninstall("kubescope.gabi").unwrap();
        assert!(store.installed().is_empty());
        assert_eq!(store.removed_bundled()[0].id, "kubescope.gabi");
        assert_eq!(
            store.restore_bundled("zzz").unwrap_err().0,
            "zzz was not uninstalled"
        );
        store.restore_bundled("kubescope.gabi").unwrap();
        assert_eq!(store.installed().len(), 1);
        assert_eq!(
            store.uninstall("unknown.one").unwrap_err().0,
            "unknown.one is not installed"
        );
    }

    #[test]
    fn one_that_is_not_for_this_app_stays_installed_but_does_not_run() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = open(dir.path());
        let candidate = store
            .prepare(&extension_zip("acme.tools", "1.0.0", "", false), "a")
            .unwrap();
        store.install(&candidate).unwrap();
        let path = store
            .directory
            .join("installed/acme.tools")
            .join(MANIFEST_NAME);
        fs::write(
            path,
            manifest("acme.tools", "1.0.0", "min_app = \"9.0.0\"\n"),
        )
        .unwrap();
        assert!(store.installed().is_empty());
        assert!(store.incompatible["acme.tools"].contains("update the app first"));
    }

    #[test]
    fn what_is_pruned_is_what_the_manifest_does_not_keep() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = open(dir.path());
        let candidate = store
            .prepare(&extension_zip("acme.tools", "1.0.0", "", false), "a")
            .unwrap();
        let installed = store.install(&candidate).unwrap();
        fs::write(installed.folder.join("notes.txt"), "n").unwrap();
        let pruned = store.prune_installed();
        assert_eq!(pruned["acme.tools"], ["notes.txt"]);
        assert!(store.prune_installed().is_empty());
    }

    #[test]
    fn a_damaged_registry_is_ignored() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("ext")).unwrap();
        fs::write(dir.path().join("ext").join(REGISTRY), "{not json").unwrap();
        assert!(open(dir.path()).installed.is_empty());
        fs::write(
            dir.path().join("ext").join(REGISTRY),
            r#"{"installed": {"Bad Id": {"source": "a", "sha256": "b"}, "ok.one": {"source": "a", "sha256": "b"}, "x.y": 3}, "removed": ["ok.two", 4, "BAD"]}"#,
        )
        .unwrap();
        let loaded = open(dir.path());
        assert_eq!(loaded.installed.keys().collect::<Vec<_>>(), ["ok.one"]);
        assert_eq!(loaded.removed.iter().collect::<Vec<_>>(), ["ok.two"]);
    }
}
