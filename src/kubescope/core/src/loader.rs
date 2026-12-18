//! Run the installed extensions: load the library, call its entry function with
//! the context. Ported from `kubescope.extensions.loader`.
//!
//! An extension is a Rust library built against the SDK (`crate-type =
//! ["cdylib"]`), found in its folder (or in `lib` there) under the platform's name
//! for the library its `entry` names: `acme.tools:activate` is `libacme_tools.so`,
//! `libacme_tools.dylib` or `acme_tools.dll`, and `activate` is the function it
//! exports with `kubescope_sdk::export_extension!`. It runs in the app, so nothing
//! here sandboxes it. One that fails to load never stops the app or the others:
//! the error is logged (its first line is kept to show) and whatever the extension
//! had already added is taken back.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use kubescope_sdk::context::Context;
use kubescope_sdk::{ABI, Activate};
use libloading::Library;

use crate::redact::first_line;
use crate::store::Installed;

/// The context the app makes for one extension: what the SDK describes, and the
/// way to take back everything the extension added. The extension keeps a share of it
/// in what it registers, so `close` must drop every one of those, or the extension
/// would hold the context after its code is gone.
pub trait Session: Context {
    /// Run the callbacks of `on_unload` and remove what the extension added.
    fn close(&self);

    /// The session as what it is, for the app to reach what only it has.
    fn as_any(&self) -> &dyn std::any::Any;
}

/// An extension the loader has seen.
pub struct Loaded {
    pub installed: Installed,
    session: Option<Arc<dyn Session>>,
    /// Why it did not load; empty when it did.
    pub error: String,
    // dropped after the session: the code of the extension must outlive what it made
    library: Option<Library>,
}

impl Loaded {
    pub fn ok(&self) -> bool {
        self.error.is_empty()
    }

    pub fn session(&self) -> Option<&dyn Session> {
        self.session.as_deref()
    }
}

impl Drop for Loaded {
    fn drop(&mut self) {
        if let Some(session) = self.session.take() {
            session.close();
        }
        // the library goes last
        self.library.take();
    }
}

/// Makes the context of an extension.
pub type MakeSession<'a> = dyn Fn(&Installed) -> Arc<dyn Session> + 'a;

/// The name of the library an `entry` names, and the function in it.
pub fn split_entry(entry: &str) -> (String, String) {
    let (module, function) = entry.split_once(':').unwrap_or((entry, ""));
    (module.replace(['.', '-'], "_"), function.to_string())
}

/// Where the code of an extension is: its `lib` folder and its folder.
fn roots(folder: &Path) -> Vec<PathBuf> {
    vec![
        folder.join("lib"),
        folder.to_path_buf(),
        // an extension run from the folder of its author (`make dev`) is built there
        folder.join("target").join("debug"),
        folder.join("target").join("release"),
    ]
}

fn find_library(folder: &Path, module: &str) -> Option<PathBuf> {
    let file = libloading::library_filename(module);
    roots(folder)
        .into_iter()
        .map(|root| root.join(&file))
        .find(|path| path.is_file())
}

/// A copy of the library under a name of its own, so a changed one is loaded again
/// instead of the one the system already mapped, and so the file of the extension
/// is never locked.
fn private_copy(library: &Path) -> std::io::Result<PathBuf> {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let directory =
        std::env::temp_dir().join(format!("kubescope-next-extensions-{}", std::process::id()));
    fs::create_dir_all(&directory)?;
    let name = library
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let copy = directory.join(format!(
        "{}-{name}",
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    fs::copy(library, &copy)?;
    Ok(copy)
}

fn load_library(one: &Installed) -> Result<(Library, Activate), String> {
    let (module, function) = split_entry(&one.manifest.entry);
    let path = find_library(&one.folder, &module)
        .ok_or_else(|| format!("{module} was not found in the folder of the extension"))?;
    let inside = path
        .canonicalize()
        .ok()
        .zip(one.folder.canonicalize().ok())
        .is_some_and(|(p, f)| p.starts_with(f));
    if !inside {
        return Err(format!(
            "{module} is not inside the folder of the extension"
        ));
    }
    let copy = private_copy(&path).map_err(|e| format!("{module} could not be copied: {e}"))?;
    // SAFETY: loading a library runs its initializers; the extension was installed
    // after the person confirmed it, and it runs in the app as the SDK says.
    let library = unsafe { Library::new(&copy) }.map_err(|e| e.to_string())?;
    let _ = fs::remove_file(&copy);
    // SAFETY: the symbol is a `&'static str` that `export_extension!` defines
    let abi: &str = unsafe {
        let symbol = library
            .get::<*const &'static str>(b"KUBESCOPE_ABI\0")
            .map_err(|_| format!("{module} was not built with kubescope-sdk"))?;
        **symbol
    };
    if abi != ABI {
        return Err(format!(
            "{module} was built for {abi:?} and this app is {ABI:?}: build it again"
        ));
    }
    // SAFETY: the ABI matches, so the function has the type of `Activate`
    let activate: Activate = unsafe {
        let symbol = library
            .get::<Activate>(function.as_bytes())
            .map_err(|_| format!("{module} has no function {function}"))?;
        *symbol
    };
    Ok((library, activate))
}

#[derive(Default)]
pub struct ExtensionLoader {
    loaded: BTreeMap<String, Loaded>,
    /// The order they were loaded in, to unload the last one first.
    order: Vec<String>,
}

impl ExtensionLoader {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn loaded(&self) -> impl Iterator<Item = &Loaded> {
        self.order.iter().filter_map(|id| self.loaded.get(id))
    }

    pub fn get(&self, extension: &str) -> Option<&Loaded> {
        self.loaded.get(extension)
    }

    pub fn load_all(&mut self, installed: &[Installed], make: &MakeSession<'_>) {
        for one in installed {
            self.load(one, make);
        }
    }

    /// Load and activate an extension; the result says whether it ran.
    pub fn load(&mut self, one: &Installed, make: &MakeSession<'_>) -> &Loaded {
        let id = one.manifest.id.clone();
        if !self.loaded.contains_key(&id) {
            let result = match load_library(one) {
                Ok((library, activate)) => {
                    let session = make(one);
                    let shared: Arc<dyn Context> = session.clone();
                    match activate(shared) {
                        Ok(()) => Loaded {
                            installed: one.clone(),
                            session: Some(session),
                            error: String::new(),
                            library: Some(library),
                        },
                        Err(error) => {
                            session.close();
                            Loaded {
                                installed: one.clone(),
                                session: None,
                                error: first_line(&error),
                                library: Some(library),
                            }
                        }
                    }
                }
                Err(error) => Loaded {
                    installed: one.clone(),
                    session: None,
                    error: first_line(&error),
                    library: None,
                },
            };
            if result.ok() {
                eprintln!("Loaded the extension {id} {}", one.manifest.version);
            } else {
                eprintln!("The extension {id} could not be loaded: {}", result.error);
            }
            self.loaded.insert(id.clone(), result);
            self.order.push(id.clone());
        }
        &self.loaded[&id]
    }

    /// Unload an extension and load it again from its folder, as the author sees it
    /// now (the manifest is read again by the caller).
    pub fn reload(&mut self, one: &Installed, make: &MakeSession<'_>) -> &Loaded {
        self.unload(&one.manifest.id);
        self.load(one, make)
    }

    /// Stop an extension and forget its code; it can be loaded again.
    pub fn unload(&mut self, extension: &str) {
        self.order.retain(|id| id != extension);
        // dropping it closes the session and then lets the library go
        self.loaded.remove(extension);
    }

    /// Unload every extension, the last one loaded first.
    pub fn unload_all(&mut self) {
        for extension in self.order.clone().into_iter().rev() {
            self.unload(&extension);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_entry_names_a_library_and_a_function() {
        assert_eq!(
            split_entry("acme.tools:activate"),
            ("acme_tools".to_string(), "activate".to_string())
        );
        assert_eq!(split_entry("kubescope_gabi:activate").0, "kubescope_gabi");
    }
}
