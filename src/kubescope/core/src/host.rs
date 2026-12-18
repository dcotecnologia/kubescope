//! The context the app gives each extension, and what the extensions add to the app.
//!
//! An extension is Rust code in a library that runs in the app (see `loader`). It never sees the
//! app: it sees one [`AppSession`], which answers the calls of the SDK (the cluster, the AWS
//! account, the forwards, the changes, the settings of the extension) and keeps what the
//! extension adds (pages, panels, commands, shortcuts) in the shared [`Registry`], where the
//! window reads it. The calls are made off the UI thread, so each waits for the async code of
//! the app on its runtime.
//!
//! What the app cannot do yet answers with an error that says so; the extension shows it.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use kubescope_sdk::context::{
    App, AwsAccess, AwsScope, Cli, ClusterAccess, Command, Context, CustomKind, Forwards,
    LogOptions, Settings, Usage, Writes,
};
use kubescope_sdk::contributions::{Action, Factory, PageSpec, Run};
use kubescope_sdk::errors::{
    Access, AccessError, ClusterError as SdkError, CommandError, PermissionDenied, WriteModeOff,
};
use kubescope_sdk::events::{Events, Handler, Payload};
use kubescope_sdk::models::{ClusterEvent, ClusterResource, PodInfo, SearchHit, Workload};
use serde_json::Value;
use tokio::runtime::Handle;

use crate::client::Clusters;
use crate::loader::Session;
use crate::login;
use crate::logs::LogQuery;
use crate::store::Installed;
use crate::writes::{CustomKind as AppCustomKind, WriteMode};

/// A page an extension added to the side menu.
#[derive(Clone)]
pub struct Page {
    pub extension: String,
    pub spec: PageSpec,
}

/// A panel an extension added to the corner of the window.
#[derive(Clone)]
pub struct Dock {
    pub extension: String,
    pub key: String,
    pub factory: Factory,
    pub shortcut: String,
}

/// What the extensions added, for the window to read.
#[derive(Default)]
pub struct Registry {
    pages: Mutex<Vec<Page>>,
    docks: Mutex<Vec<Dock>>,
    cli: Mutex<BTreeMap<String, (String, Run)>>,
    chats: Mutex<Vec<(String, kubescope_sdk::ui::ChatPanel)>>,
    commands: Mutex<BTreeMap<String, Command>>,
    handlers: Mutex<Vec<(u64, String, String, Handler)>>,
    next: AtomicU64,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl Registry {
    pub fn pages(&self) -> Vec<Page> {
        lock(&self.pages).clone()
    }

    pub fn docks(&self) -> Vec<Dock> {
        lock(&self.docks).clone()
    }

    /// The chat panels the extensions added.
    pub fn chats(&self) -> Vec<kubescope_sdk::ui::ChatPanel> {
        lock(&self.chats).iter().map(|(_, panel)| panel.clone()).collect()
    }

    /// The command of the command line an extension added with this name.
    pub fn cli_command(&self, name: &str) -> Option<Run> {
        lock(&self.cli).get(name).map(|(_, run)| run.clone())
    }

    pub fn cli_names(&self) -> Vec<String> {
        lock(&self.cli).keys().cloned().collect()
    }

    /// A command an extension offered, by its full name.
    pub fn command(&self, name: &str) -> Option<Command> {
        lock(&self.commands).get(name).cloned()
    }

    /// Tell the extensions that subscribed to `event`; one that fails never stops the others.
    pub fn emit(&self, event: &str, payload: &Payload) {
        for (_, _, name, handler) in lock(&self.handlers).iter() {
            if name == event {
                let handler: &Handler = handler;
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| handler(payload)));
            }
        }
    }

    /// Take back everything an extension added.
    fn forget(&self, extension: &str) {
        lock(&self.pages).retain(|page| page.extension != extension);
        lock(&self.docks).retain(|dock| dock.extension != extension);
        lock(&self.chats).retain(|(owner, _)| owner != extension);
        lock(&self.cli).retain(|_, (owner, _)| owner != extension);
        let prefix = format!("{extension}.");
        lock(&self.commands).retain(|name, _| !name.starts_with(&prefix));
        lock(&self.handlers).retain(|(_, owner, _, _)| owner != extension);
    }
}

/// What the extensions share of the app.
pub struct Shared {
    pub registry: Arc<Registry>,
    pub clusters: Arc<Clusters>,
    pub runtime: Handle,
    /// Whether the person turned the write mode on, kept by the window.
    pub write_mode: Arc<std::sync::atomic::AtomicBool>,
    pub language: Arc<Mutex<String>>,
    /// The context in use, kept by the window.
    pub current: Arc<Mutex<Option<String>>>,
    /// Where the extensions keep their files.
    pub data: PathBuf,
}

fn cluster_error(error: &crate::ClusterError) -> AccessError {
    match error {
        crate::ClusterError::WriteModeOff => AccessError::WriteModeOff(WriteModeOff),
        other => AccessError::Cluster(SdkError(other.to_string())),
    }
}

fn not_yet(what: &str) -> AccessError {
    AccessError::Cluster(SdkError(format!(
        "{what} is not available in this version of the app yet"
    )))
}

/// How much of a log the app reads at most in one go.
const LOG_WINDOW_BYTES: usize = 5 * 1024 * 1024;

struct ClusterBridge {
    shared: Arc<Shared>,
}

impl ClusterBridge {
    fn wait<T>(
        &self,
        work: impl std::future::Future<Output = Result<T, crate::ClusterError>>,
    ) -> Access<T> {
        self.shared.runtime.block_on(work).map_err(|e| cluster_error(&e))
    }
}

impl ClusterAccess for ClusterBridge {
    fn log_window_bytes(&self) -> usize {
        LOG_WINDOW_BYTES
    }

    fn get_workloads(
        &self,
        context: &str,
        namespace: Option<&str>,
        kinds: &[&str],
    ) -> Access<(Vec<String>, Vec<Workload>)> {
        let kinds = (!kinds.is_empty()).then_some(kinds);
        self.wait(self.shared.clusters.workloads(context, namespace, kinds))
    }

    fn get_pods(
        &self,
        context: &str,
        namespace: Option<&str>,
    ) -> Access<(Vec<String>, Vec<PodInfo>)> {
        self.wait(self.shared.clusters.pods(context, namespace))
    }

    fn get_pod_logs(
        &self,
        context: &str,
        namespace: &str,
        pod_name: &str,
        container: &str,
        options: &LogOptions,
    ) -> Access<String> {
        let query = LogQuery {
            tail_lines: (options.tail_lines > 0).then_some(options.tail_lines),
            since_time: options.since_time.clone(),
            since_seconds: options.since_seconds,
            limit_bytes: options.limit_bytes as u64,
            previous: false,
        };
        self.wait(
            self.shared
                .clusters
                .pod_logs(context, namespace, pod_name, container, &query),
        )
    }

    fn get_pod_container_usage(
        &self,
        _context: &str,
        _namespace: &str,
        _pod_name: &str,
    ) -> Access<Option<HashMap<String, (f64, f64)>>> {
        Ok(None) // no metrics: the extension says so
    }

    fn get_usage(&self, _context: &str, _namespace: Option<&str>) -> Access<Usage> {
        Ok(Usage::new())
    }

    fn get_resources(
        &self,
        context: &str,
        namespace: Option<&str>,
        kind: &str,
    ) -> Access<(Vec<String>, Vec<ClusterResource>)> {
        self.wait(self.shared.clusters.cluster_resources(context, namespace, kind))
    }

    fn get_resource_details(
        &self,
        context: &str,
        kind: &str,
        namespace: &str,
        name: &str,
    ) -> Access<Value> {
        self.wait(
            self.shared
                .clusters
                .resource_details(context, kind, namespace, name),
        )
    }

    fn search_resources(&self, context: &str) -> Access<Vec<SearchHit>> {
        self.wait(self.shared.clusters.search_resources(context))
    }

    fn list_contexts(&self) -> Access<Vec<String>> {
        crate::list_contexts()
            .map(|(names, _)| names)
            .map_err(|e| cluster_error(&e))
    }

    fn get_events(&self, context: &str, types: &[&str]) -> Access<Vec<ClusterEvent>> {
        self.wait(self.shared.clusters.events(context, types))
    }

    fn get_custom_resources(
        &self,
        context: &str,
        group: &str,
        version: &str,
        plural: &str,
        namespace: Option<&str>,
    ) -> Access<Value> {
        self.wait(
            self.shared
                .clusters
                .custom_resources(context, group, version, plural, namespace),
        )
    }

    fn environment(&self, _context: &str) -> Access<HashMap<String, String>> {
        Ok(HashMap::new())
    }

    fn helm_chart_name(&self, _context: &str, _namespace: &str, release: &str) -> Access<String> {
        Ok(release.to_string())
    }

    fn helm_chart_repository(
        &self,
        _context: &str,
        _namespace: &str,
        _release: &str,
    ) -> Access<String> {
        Ok(String::new())
    }

    fn eks_target(&self, context: &str) -> Access<Vec<String>> {
        let scope = aws_scope(context)?;
        let name = eks_cluster_name(context)
            .ok_or_else(|| AccessError::Cluster(SdkError("Not an Amazon EKS context".into())))?;
        let mut target = vec!["--cluster-name".to_string(), name, "--region".into(), scope.region];
        if !scope.profile.is_empty() {
            target.extend(["--profile".to_string(), scope.profile]);
        }
        Ok(target)
    }

    fn aks_cluster(&self, _context: &str) -> Access<(String, String)> {
        Err(not_yet("Azure AKS"))
    }

    fn describe_kube(&self) -> Access<String> {
        Ok("the kubeconfig of the app, read in Rust".to_string())
    }
}

/// The exec entry of the context, as the kubeconfig names the program that signs in.
fn exec_of(context: &str) -> Option<kube::config::ExecConfig> {
    let config = kube::config::Kubeconfig::read().ok()?;
    login::sign_in_program(&config, context)
}

fn uses_aws_program(context: &str) -> bool {
    login::aws_profile(exec_of(context).as_ref()).0
}

/// `arn:aws:eks:<region>:<account>:cluster/<name>` of a context named like the ARN.
fn arn_parts(context: &str) -> Option<(String, String, String)> {
    let rest = context.strip_prefix("arn:aws:eks:")?;
    let mut parts = rest.splitn(3, ':');
    let region = parts.next()?.to_string();
    let account = parts.next()?.to_string();
    let name = parts.next()?.strip_prefix("cluster/")?.to_string();
    Some((region, account, name))
}

fn eks_cluster_name(context: &str) -> Option<String> {
    let exec = exec_of(context);
    exec.as_ref()
        .and_then(|exec| login::flag(exec.args.as_deref().unwrap_or(&[]), "--cluster-name"))
        .or_else(|| arn_parts(context).map(|(_, _, name)| name))
}

fn aws_scope(context: &str) -> Access<AwsScope> {
    let exec = exec_of(context);
    let (uses, profile) = login::aws_profile(exec.as_ref());
    let args: Vec<String> = exec
        .as_ref()
        .and_then(|exec| exec.args.clone())
        .unwrap_or_default();
    let arn = arn_parts(context);
    if !uses && arn.is_none() {
        return Err(AccessError::Cluster(SdkError(
            "Not an Amazon EKS context".into(),
        )));
    }
    let profile = profile.unwrap_or_default();
    let region = login::flag(&args, "--region")
        .or_else(|| arn.as_ref().map(|(region, _, _)| region.clone()))
        .or_else(|| std::env::var("AWS_REGION").ok())
        .or_else(|| std::env::var("AWS_DEFAULT_REGION").ok())
        .unwrap_or_else(|| "us-east-1".to_string());
    let account = arn
        .map(|(_, account, _)| account)
        .unwrap_or_else(|| profile.clone());
    Ok(AwsScope {
        region,
        profile,
        account,
    })
}

/// The AWS CLI services and the verbs that only read, which `run` lets through.
const READ_SERVICES: [&str; 5] = ["rds", "ssm", "ec2", "eks", "sts"];

fn reads_only(command: &[String]) -> bool {
    let (Some(service), Some(verb)) = (command.first(), command.get(1)) else {
        return false;
    };
    READ_SERVICES.contains(&service.as_str())
        && (verb.starts_with("describe-")
            || verb.starts_with("list-")
            || verb.starts_with("get-")
            || verb == "download-db-log-file-portion")
        && !command.iter().any(|word| {
            matches!(
                word.as_str(),
                "--profile" | "--region" | "--endpoint-url" | "--output" | "--cli-input-json"
            )
        })
}

struct AwsBridge {
    shared: Arc<Shared>,
}

impl AwsAccess for AwsBridge {
    fn uses_aws(&self, context: Option<&str>) -> Access<bool> {
        Ok(match context {
            Some(context) => uses_aws_program(context) || arn_parts(context).is_some(),
            None => false,
        })
    }

    fn scope(&self, context: &str) -> Access<AwsScope> {
        aws_scope(context)
    }

    fn regions(&self) -> Vec<String> {
        [
            "us-east-1",
            "us-east-2",
            "us-west-1",
            "us-west-2",
            "sa-east-1",
            "eu-west-1",
            "eu-west-2",
            "eu-west-3",
            "eu-central-1",
            "eu-north-1",
            "ap-south-1",
            "ap-southeast-1",
            "ap-southeast-2",
            "ap-northeast-1",
            "ap-northeast-2",
            "ca-central-1",
        ]
        .iter()
        .map(|name| (*name).to_string())
        .collect()
    }

    fn run(&self, context: &str, command: &[String], region: &str) -> Access<Value> {
        if !reads_only(command) {
            return Err(AccessError::Cluster(SdkError(
                "That AWS command is not one the app lets an extension run".into(),
            )));
        }
        let scope = aws_scope(context)?;
        let region = if region.is_empty() {
            scope.region
        } else {
            region.to_string()
        };
        let mut line = vec!["aws".to_string()];
        line.extend(command.iter().cloned());
        line.extend(["--region".to_string(), region, "--output".into(), "json".into()]);
        if !scope.profile.is_empty() {
            line.extend(["--profile".to_string(), scope.profile]);
        }
        let text = self
            .shared
            .runtime
            .block_on(login::run_command(line))
            .map_err(|e| cluster_error(&e))?;
        if text.trim().is_empty() {
            return Ok(Value::Object(serde_json::Map::new()));
        }
        serde_json::from_str(&text)
            .map_err(|_| AccessError::Cluster(SdkError("The AWS CLI did not answer JSON".into())))
    }
}

struct ForwardBridge;

impl Forwards for ForwardBridge {
    fn port_in_use(&self, port: u16) -> bool {
        crate::forwards::port_in_use(port)
    }

    fn start_ssm(
        &self,
        _context: &str,
        _title: &str,
        _command: &[String],
        _local: u16,
        _target: &str,
    ) -> Access<bool> {
        Err(not_yet("The Forwards page"))
    }
}

struct WriteBridge {
    shared: Arc<Shared>,
}

impl WriteBridge {
    fn mode(&self) -> WriteMode {
        if self.shared.write_mode.load(Ordering::SeqCst) {
            WriteMode::On
        } else {
            WriteMode::Off
        }
    }

    /// The handle for changes; it is refused at once when the write mode is off.
    fn handle(&self) -> Access<crate::writes::Writes<'_>> {
        self.shared
            .clusters
            .writes(self.mode())
            .map_err(|e| cluster_error(&e))
    }

    fn wait(
        &self,
        work: impl std::future::Future<Output = Result<(), crate::ClusterError>>,
    ) -> Access<()> {
        self.shared.runtime.block_on(work).map_err(|e| cluster_error(&e))
    }
}

impl Writes for WriteBridge {
    fn scale_deployment(&self, context: &str, namespace: &str, name: &str, replicas: i64) -> Access<()> {
        let writes = self.handle()?;
        self.wait(writes.scale_deployment(context, namespace, name, replicas))
    }

    fn restart_deployment(&self, context: &str, namespace: &str, name: &str) -> Access<()> {
        let writes = self.handle()?;
        self.wait(writes.restart_deployment(context, namespace, name))
    }

    fn evict_pod(&self, context: &str, namespace: &str, name: &str) -> Access<()> {
        let writes = self.handle()?;
        self.wait(writes.evict_pod(context, namespace, name))
    }

    fn delete_pod(&self, context: &str, namespace: &str, name: &str) -> Access<()> {
        let writes = self.handle()?;
        self.wait(writes.delete_pod(context, namespace, name))
    }

    fn delete_resource(&self, context: &str, kind: &str, namespace: &str, name: &str) -> Access<()> {
        let writes = self.handle()?;
        self.wait(writes.delete_resource(context, kind, namespace, name))
    }

    fn replace_resource(
        &self,
        context: &str,
        kind: &str,
        namespace: &str,
        name: &str,
        document: &Value,
    ) -> Access<()> {
        let writes = self.handle()?;
        self.wait(writes.replace_resource(context, kind, namespace, name, document))
    }

    fn patch_custom_resource(
        &self,
        context: &str,
        kind: &CustomKind,
        namespace: &str,
        name: &str,
        patch: &Value,
    ) -> Access<()> {
        let writes = self.handle()?;
        let kind = AppCustomKind {
            group: &kind.group,
            version: &kind.version,
            plural: &kind.plural,
        };
        self.wait(writes.patch_custom_resource(context, &kind, namespace, name, patch))
    }

    fn run_update(&self, _context: &str, _arguments: &[String]) -> Access<String> {
        Err(not_yet("Updating an add-on"))
    }

    fn run_remove(&self, _context: &str, _arguments: &[String]) -> Access<String> {
        Err(not_yet("Removing an add-on"))
    }
}

struct AppInfo {
    shared: Arc<Shared>,
}

impl App for AppInfo {
    fn write_mode(&self) -> bool {
        self.shared.write_mode.load(Ordering::SeqCst)
    }

    fn language(&self) -> String {
        lock(&self.shared.language).clone()
    }

    fn resolved_language(&self) -> String {
        let chosen = self.language();
        if chosen.is_empty() || chosen == "auto" {
            "en".to_string()
        } else {
            chosen
        }
    }

    fn language_names(&self) -> Vec<String> {
        vec!["English".to_string()]
    }

    fn language_name(&self) -> String {
        "English".to_string()
    }
}

/// The settings of one extension, kept in a file of its own folder.
struct Saved {
    path: PathBuf,
    values: Mutex<BTreeMap<String, Value>>,
}

impl Saved {
    fn open(folder: PathBuf) -> Self {
        let path = folder.join("settings.json");
        let values = std::fs::read_to_string(&path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        Self {
            path,
            values: Mutex::new(values),
        }
    }
}

impl Settings for Saved {
    fn get(&self, key: &str) -> Option<Value> {
        lock(&self.values).get(key).cloned()
    }

    fn set(&self, key: &str, value: Value) {
        let mut values = lock(&self.values);
        values.insert(key.to_string(), value);
        if let Some(folder) = self.path.parent() {
            let _ = std::fs::create_dir_all(folder);
        }
        if let Ok(text) = serde_json::to_string_pretty(&*values) {
            let _ = std::fs::write(&self.path, text);
        }
    }
}

struct Subscriptions {
    id: String,
    shared: Arc<Shared>,
}

impl Events for Subscriptions {
    fn on(&self, event: &str, handler: Handler) -> Box<dyn FnOnce() + Send> {
        let registry = self.shared.registry.clone();
        let number = registry.next.fetch_add(1, Ordering::SeqCst);
        lock(&registry.handlers).push((number, self.id.clone(), event.to_string(), handler));
        Box::new(move || lock(&registry.handlers).retain(|(n, _, _, _)| *n != number))
    }
}

/// The context of one extension.
pub struct AppSession {
    id: String,
    permissions: Vec<String>,
    shared: Arc<Shared>,
    cluster: ClusterBridge,
    aws: AwsBridge,
    forwards: ForwardBridge,
    writes: WriteBridge,
    app: AppInfo,
    saved: Saved,
    events: Subscriptions,
    unload: Mutex<Vec<Action>>,
}

impl AppSession {
    pub fn new(installed: &Installed, shared: &Arc<Shared>) -> Self {
        let id = installed.manifest.id.clone();
        Self {
            permissions: installed.manifest.permissions.iter().cloned().collect(),
            cluster: ClusterBridge { shared: shared.clone() },
            aws: AwsBridge { shared: shared.clone() },
            forwards: ForwardBridge,
            writes: WriteBridge { shared: shared.clone() },
            app: AppInfo { shared: shared.clone() },
            saved: Saved::open(shared.data.join(&id)),
            events: Subscriptions {
                id: id.clone(),
                shared: shared.clone(),
            },
            unload: Mutex::new(Vec::new()),
            shared: shared.clone(),
            id,
        }
    }

    fn needs(&self, permission: &str) -> Access<()> {
        if self.permissions.iter().any(|p| p == permission) {
            Ok(())
        } else {
            Err(AccessError::PermissionDenied(PermissionDenied(format!(
                "{} did not ask for {permission}",
                self.id
            ))))
        }
    }
}

impl Session for AppSession {
    fn close(&self) {
        let callbacks = std::mem::take(&mut *lock(&self.unload));
        for callback in callbacks.into_iter().rev() {
            callback();
        }
        self.shared.registry.forget(&self.id);
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

impl Context for AppSession {
    fn id(&self) -> &str {
        &self.id
    }

    fn permissions(&self) -> &[String] {
        &self.permissions
    }

    fn events(&self) -> &dyn Events {
        &self.events
    }

    fn settings(&self) -> &dyn Settings {
        &self.saved
    }

    fn cluster(&self) -> Access<&dyn ClusterAccess> {
        self.needs("cluster.read")?;
        Ok(&self.cluster)
    }

    fn aws(&self) -> Access<&dyn AwsAccess> {
        self.needs("aws.read")?;
        Ok(&self.aws)
    }

    fn forwards(&self) -> Access<&dyn Forwards> {
        self.needs("forward")?;
        Ok(&self.forwards)
    }

    fn writes(&self) -> Access<&dyn Writes> {
        self.needs("cluster.write")?;
        Ok(&self.writes)
    }

    fn current_context(&self) -> Option<String> {
        lock(&self.shared.current).clone()
    }

    fn snapshot(&self) -> String {
        match self.current_context() {
            Some(context) => format!("Context in use: {context}"),
            None => "No context is in use".to_string(),
        }
    }

    fn invoke(&self, command: &str, arguments: &Value) -> Result<Value, CommandError> {
        let run = self
            .shared
            .registry
            .command(command)
            .ok_or_else(|| CommandError(format!("there is no command {command}")))?;
        run(arguments).map_err(CommandError)
    }

    fn cli(&self) -> Option<&dyn Cli> {
        None
    }

    fn data_directory(&self) -> PathBuf {
        self.shared.data.join(&self.id)
    }

    fn app(&self) -> &dyn App {
        &self.app
    }

    fn register_command(&self, name: &str, command: Command) {
        lock(&self.shared.registry.commands).insert(format!("{}.{name}", self.id), command);
    }

    fn add_shortcut(
        &self,
        _action: &str,
        _label: &str,
        _default: &str,
        _handler: Action,
        _application: bool,
    ) -> Access<()> {
        self.needs("ui.window")
    }

    fn on_unload(&self, callback: Action) {
        lock(&self.unload).push(callback);
    }

    fn add_dock(&self, key: &str, factory: Factory, shortcut: &str) -> Access<()> {
        self.needs("ui.dock")?;
        lock(&self.shared.registry.docks).push(Dock {
            extension: self.id.clone(),
            key: key.to_string(),
            factory,
            shortcut: shortcut.to_string(),
        });
        Ok(())
    }

    fn add_chat_panel(&self, panel: kubescope_sdk::ui::ChatPanel) -> Access<()> {
        self.needs("ui.dock")?;
        lock(&self.shared.registry.chats).push((self.id.clone(), panel));
        Ok(())
    }

    fn add_page(&self, page: PageSpec) -> Access<()> {
        self.needs("ui.page")?;
        lock(&self.shared.registry.pages).push(Page {
            extension: self.id.clone(),
            spec: page,
        });
        Ok(())
    }

    fn set_pages(&self, _key: &str, pages: Vec<PageSpec>) -> Access<()> {
        self.needs("ui.page")?;
        let mut all = lock(&self.shared.registry.pages);
        all.retain(|page| page.extension != self.id);
        all.extend(pages.into_iter().map(|spec| Page {
            extension: self.id.clone(),
            spec,
        }));
        Ok(())
    }

    fn add_tab_kind(&self, _key: &str, _factory: Factory) -> Access<()> {
        self.needs("ui.tab")
    }

    fn add_settings_section(&self, _title: &str, _factory: Factory) -> Access<()> {
        self.needs("ui.settings")
    }

    fn add_theme(&self, _theme_id: &str, _document: &Value) -> Access<()> {
        self.needs("ui.theme")
    }

    fn add_cli_command(&self, name: &str, run: Run) -> Access<()> {
        self.needs("cli")?;
        lock(&self.shared.registry.cli).insert(name.to_string(), (self.id.clone(), run));
        Ok(())
    }
}

/// Load the installed extensions into sessions of the app, once; the loader is kept for as
/// long as the app runs, since the code of an extension must outlive what it made.
pub fn start(shared: &Arc<Shared>, installed: &[Installed]) -> crate::loader::ExtensionLoader {
    let mut loader = crate::loader::ExtensionLoader::new();
    let make = |one: &Installed| -> Arc<dyn Session> { Arc::new(AppSession::new(one, shared)) };
    loader.load_all(installed, &make);
    loader
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_eks_context_named_by_its_arn_has_its_parts() {
        assert_eq!(
            arn_parts("arn:aws:eks:us-east-1:123456789012:cluster/shop"),
            Some(("us-east-1".into(), "123456789012".into(), "shop".into()))
        );
        assert_eq!(arn_parts("kind-dev"), None);
    }

    #[test]
    fn only_commands_that_read_run() {
        let words = |text: &str| -> Vec<String> { text.split(' ').map(str::to_string).collect() };
        assert!(reads_only(&words("rds describe-db-instances")));
        assert!(reads_only(&words("rds download-db-log-file-portion --log-file-name x")));
        assert!(!reads_only(&words("rds delete-db-instance --db-instance-identifier x")));
        assert!(!reads_only(&words("s3 ls")));
        assert!(!reads_only(&words("rds describe-db-instances --profile other")));
        assert!(!reads_only(&words("rds")));
    }
}

