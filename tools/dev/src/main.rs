//! Run Kubescope Next and restart it whenever its source changes (`make dev`).
//!
//! Saving a `.rs`, `.toml`, `.ui` or language `.json` file builds the app again
//! and restarts it. It polls file times, so it needs nothing else installed. Stop
//! it with Ctrl+C.
//!
//! Before it starts the app it links every extension in a folder next to this one
//! (`../kubescope-*` with a `kubescope-extension.toml`) to run from that folder, so
//! the app always runs with the extensions as they are in their checkouts; the app
//! follows the changes in them.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitCode};
use std::thread::sleep;
use std::time::{Duration, SystemTime};

use kubescope_core::about::VERSION;
use kubescope_core::paths::config_directory;
use kubescope_core::store::ExtensionStore;

const INTERVAL: Duration = Duration::from_millis(500);
const BINARY: &str = "kubescope-next";
/// The files whose change means a restart.
const EXTENSIONS: [&str; 4] = ["rs", "toml", "ui", "json"];
/// Folders that are not the source of the app.
const SKIPPED: [&str; 3] = ["target", "tests", ".git"];

type Times = BTreeMap<PathBuf, SystemTime>;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap_or_else(|_| PathBuf::from("."))
}

fn collect(folder: &Path, found: &mut Times) {
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if path.is_dir() {
            if !SKIPPED.contains(&name.as_str()) {
                collect(&path, found);
            }
        } else if path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| EXTENSIONS.contains(&e))
            && let Ok(time) = entry.metadata().and_then(|m| m.modified())
        {
            found.insert(path, time);
        }
    }
}

/// Every file whose change means a restart, with its modification time.
fn watched(root: &Path) -> Times {
    let mut found = Times::new();
    collect(&root.join("src"), &mut found);
    for file in ["Cargo.toml", "Cargo.lock"] {
        if let Ok(time) = root.join(file).metadata().and_then(|m| m.modified()) {
            found.insert(root.join(file), time);
        }
    }
    found
}

fn changed(known: &Times, current: &Times) -> Vec<PathBuf> {
    let mut paths: Vec<PathBuf> = current
        .iter()
        .filter(|(path, time)| known.get(*path) != Some(*time))
        .map(|(path, _)| path.clone())
        .collect();
    paths.extend(
        known
            .keys()
            .filter(|path| !current.contains_key(*path))
            .cloned(),
    );
    paths
}

/// Link the extensions of the folders next to this one, to run from them.
fn link_extensions(root: &Path) {
    let mut store = ExtensionStore::new(&config_directory().join("extensions"), None, VERSION);
    let Some(parent) = root.parent() else { return };
    let mut folders: Vec<PathBuf> = std::fs::read_dir(parent)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .collect();
    folders.sort();
    for folder in folders {
        let name = folder
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        if !name.starts_with("kubescope-") || !folder.join("kubescope-extension.toml").is_file() {
            continue;
        }
        // an extension written in Rust is built where it is, for the app to load it
        if folder.join("Cargo.toml").is_file() {
            let built = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()))
                .arg("build")
                .current_dir(&folder)
                .status();
            if !built.is_ok_and(|status| status.success()) {
                println!("dev: {name} did not build; it will not load");
            }
        }
        // one that does not link must not stop the app
        match store
            .prepare_link(&folder)
            .and_then(|candidate| store.install(&candidate).map(|_| candidate))
        {
            Ok(candidate) => println!(
                "dev: linked {} from {}",
                candidate.manifest.id,
                folder.display()
            ),
            Err(error) => println!("dev: {name} not linked: {error}"),
        }
    }
}

/// Build the app; false if that failed.
fn build(root: &Path) -> bool {
    Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()))
        .args(["build", "-p", "kubescope-core", "--bin", BINARY])
        .current_dir(root)
        .status()
        .is_ok_and(|status| status.success())
}

fn start(root: &Path) -> Option<Child> {
    println!("dev: starting Kubescope Next");
    let program = root
        .join("target")
        .join("debug")
        .join(format!("{BINARY}{}", std::env::consts::EXE_SUFFIX));
    match Command::new(program).spawn() {
        Ok(child) => Some(child),
        Err(error) => {
            println!("dev: could not start it: {error}");
            None
        }
    }
}

fn stop(app: &mut Child) {
    let _ = app.kill();
    let _ = app.wait();
}

fn running(app: &mut Option<Child>) -> bool {
    app.as_mut()
        .is_some_and(|child| child.try_wait().ok().flatten().is_none())
}

fn main() -> ExitCode {
    let root = root();
    link_extensions(&root);
    let mut known = watched(&root);
    let mut app = if build(&root) { start(&root) } else { None };
    loop {
        sleep(INTERVAL);
        let current = watched(&root);
        let mut paths = changed(&known, &current);
        if paths.is_empty() && running(&mut app) {
            known = current;
            continue;
        }
        if paths.is_empty() {
            // the app closed or crashed, or did not build: wait for the next edit
            println!("dev: Kubescope Next is not running; waiting for a change");
            while watched(&root) == current {
                sleep(INTERVAL);
            }
            paths = changed(&current, &watched(&root));
        }
        let names: Vec<String> = paths
            .iter()
            .map(|p| {
                p.file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default()
            })
            .collect();
        println!("dev: changed {}", names.join(", "));
        if let Some(child) = app.as_mut() {
            stop(child);
        }
        app = if build(&root) { start(&root) } else { None };
        known = watched(&root);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_is_a_new_file_a_touched_one_or_one_that_went() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("src/a/tests")).unwrap();
        std::fs::create_dir_all(dir.path().join("src/target")).unwrap();
        std::fs::write(dir.path().join("src/a/x.rs"), "1").unwrap();
        std::fs::write(dir.path().join("src/a/y.txt"), "1").unwrap();
        std::fs::write(dir.path().join("src/a/tests/t.rs"), "1").unwrap();
        std::fs::write(dir.path().join("src/target/z.rs"), "1").unwrap();
        std::fs::write(dir.path().join("Cargo.toml"), "").unwrap();
        let before = watched(dir.path());
        let names: Vec<_> = before
            .keys()
            .map(|p| p.strip_prefix(dir.path()).unwrap().to_path_buf())
            .collect();
        assert_eq!(
            names,
            [PathBuf::from("Cargo.toml"), PathBuf::from("src/a/x.rs")]
        );
        assert!(changed(&before, &before).is_empty());
        std::fs::write(dir.path().join("src/a/new.rs"), "2").unwrap();
        std::fs::remove_file(dir.path().join("src/a/x.rs")).unwrap();
        let after = watched(dir.path());
        let paths = changed(&before, &after);
        assert_eq!(paths.len(), 2);
    }
}
