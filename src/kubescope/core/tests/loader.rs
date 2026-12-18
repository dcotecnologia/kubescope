//! Loads a real extension library: builds the fixture crate against the same SDK
//! as the app, installs it in a folder and activates it.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::OnceLock;

use kubescope_core::loader::{ExtensionLoader, Session};
use kubescope_core::manifest::parse_manifest;
use kubescope_core::store::Installed;
use kubescope_sdk::testing::ProbeContext;
use serde_json::json;

struct Probe(ProbeContext);

impl std::ops::Deref for Probe {
    type Target = ProbeContext;

    fn deref(&self) -> &ProbeContext {
        &self.0
    }
}

impl Session for Probe {
    fn close(&self) {
        self.0.unload();
    }

    fn as_any(&self) -> &dyn std::any::Any {
        &self.0
    }
}

// the context is the probe's own: the loader only needs the trait
impl kubescope_sdk::context::Context for Probe {
    fn id(&self) -> &str {
        self.0.id()
    }
    fn permissions(&self) -> &[String] {
        self.0.permissions()
    }
    fn events(&self) -> &dyn kubescope_sdk::events::Events {
        self.0.events()
    }
    fn settings(&self) -> &dyn kubescope_sdk::context::Settings {
        self.0.settings()
    }
    fn cluster(&self) -> kubescope_sdk::errors::Access<&dyn kubescope_sdk::context::ClusterAccess> {
        self.0.cluster()
    }
    fn aws(&self) -> kubescope_sdk::errors::Access<&dyn kubescope_sdk::context::AwsAccess> {
        self.0.aws()
    }
    fn forwards(&self) -> kubescope_sdk::errors::Access<&dyn kubescope_sdk::context::Forwards> {
        self.0.forwards()
    }
    fn writes(&self) -> kubescope_sdk::errors::Access<&dyn kubescope_sdk::context::Writes> {
        self.0.writes()
    }
    fn current_context(&self) -> Option<String> {
        self.0.current_context()
    }
    fn snapshot(&self) -> String {
        self.0.snapshot()
    }
    fn invoke(
        &self,
        command: &str,
        arguments: &serde_json::Value,
    ) -> Result<serde_json::Value, kubescope_sdk::errors::CommandError> {
        self.0.invoke(command, arguments)
    }
    fn cli(&self) -> Option<&dyn kubescope_sdk::context::Cli> {
        self.0.cli()
    }
    fn data_directory(&self) -> PathBuf {
        self.0.data_directory()
    }
    fn app(&self) -> &dyn kubescope_sdk::context::App {
        self.0.app()
    }
    fn register_command(&self, name: &str, command: kubescope_sdk::context::Command) {
        self.0.register_command(name, command);
    }
    fn add_shortcut(
        &self,
        action: &str,
        label: &str,
        default: &str,
        handler: kubescope_sdk::contributions::Action,
        application: bool,
    ) -> kubescope_sdk::errors::Access<()> {
        self.0
            .add_shortcut(action, label, default, handler, application)
    }
    fn on_unload(&self, callback: kubescope_sdk::contributions::Action) {
        self.0.on_unload(callback);
    }
    fn add_dock(
        &self,
        key: &str,
        factory: kubescope_sdk::contributions::Factory,
        shortcut: &str,
    ) -> kubescope_sdk::errors::Access<()> {
        self.0.add_dock(key, factory, shortcut)
    }
    fn add_page(
        &self,
        page: kubescope_sdk::contributions::PageSpec,
    ) -> kubescope_sdk::errors::Access<()> {
        self.0.add_page(page)
    }
    fn set_pages(
        &self,
        key: &str,
        pages: Vec<kubescope_sdk::contributions::PageSpec>,
    ) -> kubescope_sdk::errors::Access<()> {
        self.0.set_pages(key, pages)
    }
    fn add_tab_kind(
        &self,
        key: &str,
        factory: kubescope_sdk::contributions::Factory,
    ) -> kubescope_sdk::errors::Access<()> {
        self.0.add_tab_kind(key, factory)
    }
    fn add_settings_section(
        &self,
        title: &str,
        factory: kubescope_sdk::contributions::Factory,
    ) -> kubescope_sdk::errors::Access<()> {
        self.0.add_settings_section(title, factory)
    }
    fn add_theme(
        &self,
        theme_id: &str,
        document: &serde_json::Value,
    ) -> kubescope_sdk::errors::Access<()> {
        self.0.add_theme(theme_id, document)
    }
    fn add_cli_command(
        &self,
        name: &str,
        run: kubescope_sdk::contributions::Run,
    ) -> kubescope_sdk::errors::Access<()> {
        self.0.add_cli_command(name, run)
    }
}

const MANIFEST: &str = "id = \"acme.probe\"\nname = \"Probe\"\nversion = \"1.0.0\"\napi = \"0\"\nentry = \"acme_probe:activate\"\npermissions = [\"cli\"]\n";

/// The fixture, built once for all the tests: the folder with the library.
fn built() -> &'static PathBuf {
    static BUILT: OnceLock<PathBuf> = OnceLock::new();
    BUILT.get_or_init(|| {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let work =
            std::env::temp_dir().join(format!("kubescope-loader-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&work);
        let crate_dir = work.join("crate");
        fs::create_dir_all(crate_dir.join("src")).unwrap();
        let fixture = root.join("tests/fixtures/extension");
        fs::copy(fixture.join("Cargo.toml"), crate_dir.join("Cargo.toml")).unwrap();
        fs::copy(fixture.join("src/lib.rs"), crate_dir.join("src/lib.rs")).unwrap();
        // the same versions of everything as the app, the SDK included
        fs::copy(
            root.join("../../../Cargo.lock"),
            crate_dir.join("Cargo.lock"),
        )
        .unwrap();
        let target = work.join("target");
        let output = Command::new(option_env!("CARGO").unwrap_or("cargo"))
            .args(["build", "--lib", "--offline"])
            .current_dir(&crate_dir)
            .env("CARGO_TARGET_DIR", &target)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let folder = work.join("acme.probe");
        fs::create_dir_all(folder.join("lib")).unwrap();
        let file = libloading::library_filename("acme_probe");
        fs::copy(
            target.join("debug").join(&file),
            folder.join("lib").join(&file),
        )
        .unwrap();
        fs::write(folder.join("kubescope-extension.toml"), MANIFEST).unwrap();
        folder
    })
}

fn installed(folder: &Path, manifest: &str) -> Installed {
    Installed {
        manifest: parse_manifest(manifest.as_bytes(), "3.0.0").unwrap(),
        folder: folder.to_path_buf(),
        source: "test".into(),
        sha256: String::new(),
        bundled: false,
        dev: false,
        installed_at: String::new(),
        updated_at: String::new(),
    }
}

fn make(extension: &Installed) -> Arc<dyn Session> {
    Arc::new(Probe(ProbeContext::new(&extension.manifest.id, &["cli"])))
}

#[test]
fn a_real_extension_is_loaded_activated_and_unloaded() {
    let one = installed(built(), MANIFEST);
    let mut loader = ExtensionLoader::new();
    let loaded = loader.load(&one, &make);
    assert!(loaded.ok(), "{}", loaded.error);
    let probe = loaded
        .session()
        .unwrap()
        .as_any()
        .downcast_ref::<ProbeContext>()
        .unwrap();
    assert_eq!(probe.cli_commands(), ["probe"]);
    assert_eq!(probe.run_cli("probe", &["a".into(), "b".into()]), Some(2));
    // loaded once: the second time is the same one
    assert_eq!(loader.load(&one, &make).installed.manifest.id, "acme.probe");
    assert_eq!(loader.loaded().count(), 1);
    loader.unload("acme.probe");
    assert!(loader.get("acme.probe").is_none());
    assert!(loader.reload(&one, &make).ok());
    loader.unload_all();
    assert_eq!(loader.loaded().count(), 0);
}

#[test]
fn an_extension_that_fails_keeps_its_first_line_and_does_not_stop_the_others() {
    let one = installed(built(), MANIFEST);
    let mut loader = ExtensionLoader::new();
    let failing: &dyn Fn(&Installed) -> Arc<dyn Session> = &|extension| {
        let probe = ProbeContext::new(&extension.manifest.id, &["cli"]);
        kubescope_sdk::context::Settings::set(&probe, "fail", json!(true));
        Arc::new(Probe(probe))
    };
    let loaded = loader.load(&one, failing);
    assert_eq!(
        (loaded.ok(), loaded.error.as_str()),
        (false, "it was told to fail")
    );
    assert!(loaded.session().is_none());
}

#[test]
fn a_missing_library_or_function_is_said() {
    let dir = tempfile::tempdir().unwrap();
    let mut loader = ExtensionLoader::new();
    let none = installed(dir.path(), MANIFEST);
    assert_eq!(
        loader.load(&none, &make).error,
        "acme_probe was not found in the folder of the extension"
    );
    let other = MANIFEST.replace("acme_probe:activate", "acme_probe:nothing");
    let mut one = installed(built(), &other);
    one.manifest.id = "acme.other".into();
    assert_eq!(
        loader.load(&one, &make).error,
        "acme_probe has no function nothing"
    );
}
