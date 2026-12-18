//! The cluster commands of the command line: what the window shows (contexts,
//! Pods, workloads, nodes, events, one object, a log) answered on the terminal,
//! and, with the write mode on, the actions that change a cluster. Ported from
//! `kubescope.cli_cluster`.

use std::io::Write;

use clap::{Args, Subcommand, ValueEnum};
use serde_json::{Value, json};

use crate::ClusterError;
use crate::client::Clusters;
use crate::config::ClusterConfig;
use crate::integrations::Integrations;
use crate::login::{is_auth_error, run_login_here};
use crate::logs::LogQuery;
use crate::overview::NodeInfo;
use crate::pods::{PodInfo, Workload};
use crate::resources::{is_cluster_wide, known_kinds};
use crate::rows::ClusterResource;
use crate::writes::WriteMode;
use kubescope_sdk::ansi::paint;

pub const DEFAULT_NAMESPACE: &str = "default";
const WORKLOAD_KINDS: [&str; 3] = ["Deployment", "StatefulSet", "DaemonSet"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Output {
    Table,
    Json,
    Yaml,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum WorkloadKind {
    Deployment,
    StatefulSet,
    DaemonSet,
}

/// The kubeconfig context, and how to print.
#[derive(Debug, Clone, Args)]
pub struct Listing {
    /// the kubeconfig context (asked if absent)
    #[arg(long, value_name = "NAME")]
    pub context: Option<String>,
    /// how to print it
    #[arg(short, long, value_enum, default_value = "table")]
    pub output: Output,
}

#[derive(Debug, Clone, Args)]
pub struct Scoped {
    #[command(flatten)]
    pub listing: Listing,
    /// only this namespace
    #[arg(short, long, value_name = "NAME")]
    pub namespace: Option<String>,
}

#[derive(Debug, Clone, Args)]
pub struct Target {
    /// the kubeconfig context (asked if absent)
    #[arg(long, value_name = "NAME")]
    pub context: Option<String>,
    /// the namespace (required for what changes a cluster)
    #[arg(short, long, value_name = "NAME", default_value = DEFAULT_NAMESPACE)]
    pub namespace: String,
}

#[derive(Debug, Clone, Args)]
pub struct Change {
    /// the kubeconfig context (asked if absent)
    #[arg(long, value_name = "NAME")]
    pub context: Option<String>,
    /// the namespace
    #[arg(short, long, value_name = "NAME")]
    pub namespace: String,
    /// do not ask for confirmation
    #[arg(short, long)]
    pub yes: bool,
}

#[derive(Debug, Clone, Subcommand)]
pub enum ClusterCommand {
    /// list the kubeconfig contexts
    Contexts {
        #[arg(short, long, value_enum, default_value = "table")]
        output: Output,
    },
    /// list the Pods
    Pods(Scoped),
    /// list Deployments, StatefulSets and DaemonSets
    Workloads {
        #[command(flatten)]
        scoped: Scoped,
        /// only this kind of workload
        #[arg(long, value_enum)]
        kind: Option<WorkloadKind>,
    },
    /// list the nodes
    Nodes(Listing),
    /// list the events, the newest first
    Events(Scoped),
    /// print one object as YAML (or -o json)
    Get {
        #[command(flatten)]
        listing: Listing,
        /// Pod, Deployment, Service, Node, ConfigMap...
        kind: String,
        name: String,
        /// the namespace
        #[arg(short, long, value_name = "NAME", default_value = DEFAULT_NAMESPACE)]
        namespace: String,
    },
    /// print the end of a Pod's log
    Logs {
        #[command(flatten)]
        target: Target,
        #[arg(value_name = "POD")]
        name: String,
        /// default: the first container
        #[arg(short, long)]
        container: Option<String>,
        /// how many lines (500 at most)
        #[arg(long, default_value_t = 100)]
        tail: i64,
    },
    /// sign in to the cloud of a context (SSO, gcloud, az...); also `auth`
    #[command(alias = "auth")]
    Login {
        /// the kubeconfig context (asked if absent)
        #[arg(long, value_name = "NAME")]
        context: Option<String>,
    },
    /// delete an object (needs the write mode)
    Delete {
        #[command(flatten)]
        change: Change,
        /// Pod, Deployment, Service...
        kind: String,
        name: String,
    },
    /// evict a Pod (needs the write mode)
    Evict {
        #[command(flatten)]
        change: Change,
        name: String,
    },
    /// scale a Deployment (needs the write mode)
    Scale {
        #[command(flatten)]
        change: Change,
        name: String,
        #[arg(long)]
        replicas: i64,
    },
    /// restart a Deployment (needs the write mode)
    Restart {
        #[command(flatten)]
        change: Change,
        name: String,
    },
}

impl ClusterCommand {
    /// The words that name a cluster command on the command line.
    pub const NAMES: [&'static str; 13] = [
        "contexts",
        "pods",
        "workloads",
        "nodes",
        "events",
        "get",
        "logs",
        "login",
        "auth",
        "delete",
        "evict",
        "scale",
        "restart",
    ];

    fn changes_a_cluster(&self) -> bool {
        matches!(
            self,
            Self::Delete { .. } | Self::Evict { .. } | Self::Scale { .. } | Self::Restart { .. }
        )
    }
}

/// The terminal the commands talk to.
pub trait Terminal {
    /// Whether the input is a terminal, where a question can be asked.
    fn is_terminal(&self) -> bool;
    /// One line typed, without its end; `None` at the end of the input.
    fn read_line(&mut self) -> Option<String>;
}

/// What a command needs besides its arguments.
pub struct Services<'a> {
    pub clusters: &'a Clusters,
    pub config: &'a ClusterConfig,
    pub integrations: &'a Integrations,
    pub write_mode: WriteMode,
    /// Whether the output takes colors.
    pub color: bool,
}

pub struct Io<'a> {
    pub out: &'a mut dyn Write,
    pub err: &'a mut dyn Write,
    pub term: &'a mut dyn Terminal,
}

/// Why a command stopped.
enum Stop {
    Failed(ClusterError),
    /// The person closed the input or interrupted: exit quietly.
    Interrupted,
}

impl From<ClusterError> for Stop {
    fn from(error: ClusterError) -> Self {
        Self::Failed(error)
    }
}

type Done = Result<i32, Stop>;

fn invalid<T>(message: impl Into<String>) -> Result<T, Stop> {
    Err(Stop::Failed(ClusterError::Invalid(message.into())))
}

/// The columns of a table, left aligned, separated by three spaces, with no
/// space after the last one.
pub fn table(headers: &[&str], rows: &[Vec<String>]) -> String {
    let width = |column: usize| {
        std::iter::once(headers[column].chars().count())
            .chain(rows.iter().map(|row| row[column].chars().count()))
            .max()
            .unwrap_or(0)
    };
    let widths: Vec<usize> = (0..headers.len()).map(width).collect();
    let line = |cells: Vec<&str>| {
        let padded: Vec<String> = cells
            .iter()
            .zip(&widths)
            .map(|(cell, width)| format!("{cell:<width$}"))
            .collect();
        padded.join("   ").trim_end().to_string()
    };
    std::iter::once(line(headers.to_vec()))
        .chain(
            rows.iter()
                .map(|row| line(row.iter().map(String::as_str).collect())),
        )
        .collect::<Vec<_>>()
        .join("\n")
}

/// `json.dumps(document, ensure_ascii=False, indent=2)`.
fn pretty_json(document: &Value) -> String {
    serde_json::to_string_pretty(document).unwrap_or_default()
}

fn emit(io: &mut Io, output: Output, document: &Value, headers: &[&str], rows: &[Vec<String>]) {
    match output {
        Output::Json => {
            let _ = writeln!(io.out, "{}", pretty_json(document));
        }
        Output::Yaml => {
            let _ = write!(
                io.out,
                "{}",
                serde_yaml::to_string(document).unwrap_or_default()
            );
        }
        Output::Table if !rows.is_empty() => {
            let _ = writeln!(io.out, "{}", table(headers, rows));
        }
        Output::Table => {
            let _ = writeln!(io.err, "No resources found");
        }
    }
}

fn texts(items: &[String]) -> Value {
    json!(items)
}

/// The Pod as `dataclasses.asdict` of the Python one shows it.
pub fn pod_json(pod: &PodInfo) -> Value {
    json!({
        "namespace": pod.namespace, "name": pod.name, "phase": pod.phase, "ready": pod.ready,
        "total": pod.total, "age": pod.age, "containers": texts(&pod.containers),
        "restarts": pod.restarts, "cpu": pod.cpu, "memory": pod.memory,
        "owner": pod.owner.as_ref().map(|(kind, name)| json!([kind, name])),
        "init_containers": texts(&pod.init_containers), "container_states": texts(&pod.container_states),
        "node": pod.node, "qos": pod.qos,
    })
}

pub fn workload_json(workload: &Workload) -> Value {
    json!({
        "namespace": workload.namespace, "kind": workload.kind, "name": workload.name,
        "ready": workload.ready, "desired": workload.desired, "age": workload.age,
        "restarts": 0, "cpu": Value::Null, "memory": Value::Null,
        "state": workload.state, "schedule": workload.schedule, "node_selector": workload.node_selector,
        "containers": texts(&workload.containers), "init_containers": texts(&workload.init_containers),
    })
}

pub fn node_json(node: &NodeInfo) -> Value {
    json!({
        "name": node.name, "ready": node.ready, "roles": node.roles, "version": node.version,
        "age": node.age, "cpu_allocatable": node.cpu_allocatable, "memory_allocatable": node.memory_allocatable,
        "pods_allocatable": node.pods_allocatable, "pods_running": node.pods_running,
        "cpu_requests": node.cpu_requests, "memory_requests": node.memory_requests,
        "cpu_usage": node.cpu_usage, "memory_usage": node.memory_usage,
    })
}

pub fn resource_json(row: &ClusterResource) -> Value {
    json!({
        "namespace": row.namespace, "kind": row.kind, "name": row.name,
        "values": texts(&row.values), "age": row.age,
    })
}

fn ask(io: &mut Io, prompt: &str) -> Result<String, Stop> {
    let _ = write!(io.out, "{prompt}");
    let _ = io.out.flush();
    io.term
        .read_line()
        .map(|line| line.trim().to_string())
        .ok_or(Stop::Interrupted)
}

fn confirm(io: &mut Io, question: &str, yes: bool) -> Result<bool, Stop> {
    if yes {
        return Ok(true);
    }
    if !io.term.is_terminal() {
        return invalid("Pass --yes to confirm without a terminal");
    }
    Ok(matches!(
        ask(io, &format!("{question} [y/N] "))?
            .to_lowercase()
            .as_str(),
        "y" | "yes"
    ))
}

/// The context asked for; without one, ask which, on a terminal.
async fn context_of(
    services: &Services<'_>,
    io: &mut Io<'_>,
    given: Option<&str>,
) -> Result<String, Stop> {
    if let Some(given) = given.filter(|g| !g.is_empty()) {
        return Ok(given.to_string());
    }
    let (contexts, current) = services.config.list_contexts()?;
    if contexts.is_empty() {
        return invalid("There is no context in the kubeconfig");
    }
    if !io.term.is_terminal() {
        return invalid("Pass --context (the choice is asked on a terminal only)");
    }
    for (number, name) in contexts.iter().enumerate() {
        let mark = if Some(name) == current.as_ref() {
            format!("  {}", paint("(current)", &["green"], services.color))
        } else {
            String::new()
        };
        let _ = writeln!(
            io.out,
            "{} {name}{mark}",
            paint(&format!("{:>3})", number + 1), &["cyan"], services.color)
        );
    }
    let suffix = current
        .as_ref()
        .map_or_else(|| ": ".to_string(), |c| format!(" [{c}]: "));
    let answer = ask(io, &format!("Context (number or name){suffix}"))?;
    if answer.is_empty()
        && let Some(current) = current
    {
        return Ok(current);
    }
    if contexts.contains(&answer) {
        return Ok(answer);
    }
    if let Ok(number) = answer.parse::<usize>()
        && (1..=contexts.len()).contains(&number)
    {
        return Ok(contexts[number - 1].clone());
    }
    invalid(format!("There is no context {}", python_repr(&answer)))
}

fn python_repr(text: &str) -> String {
    if text.contains('\'') && !text.contains('"') {
        format!("\"{text}\"")
    } else {
        format!("'{}'", text.replace('\\', "\\\\").replace('\'', "\\'"))
    }
}

fn kind_named(name: &str) -> Result<String, Stop> {
    known_kinds()
        .into_iter()
        .find(|kind| kind.to_lowercase() == name.to_lowercase())
        .map(String::from)
        .ok_or_else(|| {
            Stop::Failed(ClusterError::Invalid(format!(
                "Unknown kind {}",
                python_repr(name)
            )))
        })
}

/// The namespace to ask for: empty for a kind of the whole cluster.
fn scope_of(kind: &str, namespace: &str) -> String {
    if kind == "Node" || kind == "Namespace" || is_cluster_wide(kind) {
        String::new()
    } else {
        namespace.into()
    }
}

fn namespace_filter(namespace: &Option<String>) -> Option<&str> {
    namespace.as_deref().filter(|n| !n.is_empty())
}

async fn contexts(services: &Services<'_>, io: &mut Io<'_>, output: Output) -> Done {
    let (names, current) = services.config.list_contexts()?;
    let document: Vec<Value> = names
        .iter()
        .map(|name| json!({"name": name, "current": Some(name) == current.as_ref()}))
        .collect();
    let rows: Vec<Vec<String>> = names
        .iter()
        .map(|name| {
            vec![
                if Some(name) == current.as_ref() {
                    "*".into()
                } else {
                    String::new()
                },
                name.clone(),
            ]
        })
        .collect();
    emit(
        io,
        output,
        &Value::Array(document),
        &["CURRENT", "NAME"],
        &rows,
    );
    Ok(0)
}

async fn pods(services: &Services<'_>, io: &mut Io<'_>, context: &str, scoped: &Scoped) -> Done {
    let (_, pods) = services
        .clusters
        .pods(context, namespace_filter(&scoped.namespace))
        .await?;
    let rows: Vec<Vec<String>> = pods
        .iter()
        .map(|pod| {
            vec![
                pod.namespace.clone(),
                pod.name.clone(),
                format!("{}/{}", pod.ready, pod.total),
                pod.phase.clone(),
                pod.restarts.to_string(),
                pod.node.clone(),
                pod.age.clone(),
            ]
        })
        .collect();
    let document = Value::Array(pods.iter().map(pod_json).collect());
    emit(
        io,
        scoped.listing.output,
        &document,
        &[
            "NAMESPACE",
            "NAME",
            "READY",
            "STATUS",
            "RESTARTS",
            "NODE",
            "AGE",
        ],
        &rows,
    );
    Ok(0)
}

async fn workloads(
    services: &Services<'_>,
    io: &mut Io<'_>,
    context: &str,
    scoped: &Scoped,
    kind: Option<WorkloadKind>,
) -> Done {
    let chosen = kind.map(|kind| match kind {
        WorkloadKind::Deployment => "Deployment",
        WorkloadKind::StatefulSet => "StatefulSet",
        WorkloadKind::DaemonSet => "DaemonSet",
    });
    let kinds: Vec<&str> = chosen.map_or_else(|| WORKLOAD_KINDS.to_vec(), |kind| vec![kind]);
    let (_, items) = services
        .clusters
        .workloads(context, namespace_filter(&scoped.namespace), Some(&kinds))
        .await?;
    let rows: Vec<Vec<String>> = items
        .iter()
        .map(|item| {
            vec![
                item.namespace.clone(),
                item.kind.clone(),
                item.name.clone(),
                format!("{}/{}", item.ready, item.desired),
                item.age.clone(),
            ]
        })
        .collect();
    let document = Value::Array(items.iter().map(workload_json).collect());
    emit(
        io,
        scoped.listing.output,
        &document,
        &["NAMESPACE", "KIND", "NAME", "READY", "AGE"],
        &rows,
    );
    Ok(0)
}

async fn nodes(services: &Services<'_>, io: &mut Io<'_>, context: &str, output: Output) -> Done {
    let overview = services.clusters.cluster_overview(context).await?;
    let rows: Vec<Vec<String>> = overview
        .nodes
        .iter()
        .map(|node| {
            vec![
                node.name.clone(),
                if node.ready { "Ready" } else { "NotReady" }.into(),
                node.roles.clone(),
                node.version.clone(),
                format!("{}/{}", node.pods_running, node.pods_allocatable),
                node.age.clone(),
            ]
        })
        .collect();
    let document = Value::Array(overview.nodes.iter().map(node_json).collect());
    emit(
        io,
        output,
        &document,
        &["NAME", "STATUS", "ROLES", "VERSION", "PODS", "AGE"],
        &rows,
    );
    for warning in &overview.warnings {
        let _ = writeln!(io.err, "{warning}");
    }
    Ok(0)
}

async fn events(services: &Services<'_>, io: &mut Io<'_>, context: &str, scoped: &Scoped) -> Done {
    let (_, items) = services
        .clusters
        .cluster_resources(context, namespace_filter(&scoped.namespace), "Event")
        .await?;
    let rows: Vec<Vec<String>> = items
        .iter()
        .map(|event| {
            let mut row: Vec<String> = event.values.iter().take(4).cloned().collect();
            row.push(event.age.clone());
            row
        })
        .collect();
    let document = Value::Array(items.iter().map(resource_json).collect());
    emit(
        io,
        scoped.listing.output,
        &document,
        &["TYPE", "REASON", "OBJECT", "MESSAGE", "AGE"],
        &rows,
    );
    Ok(0)
}

async fn get(
    services: &Services<'_>,
    io: &mut Io<'_>,
    context: &str,
    (kind, name, namespace, output): (&str, &str, &str, Output),
) -> Done {
    let kind = kind_named(kind)?;
    let scope = scope_of(&kind, namespace);
    let document = services
        .clusters
        .resource_details(context, &kind, &scope, name)
        .await?;
    let print_as = if output == Output::Table {
        Output::Yaml
    } else {
        output
    };
    emit(io, print_as, &document, &[], &[]);
    Ok(0)
}

async fn logs(
    services: &Services<'_>,
    io: &mut Io<'_>,
    context: &str,
    (pod, namespace, container, tail): (&str, &str, Option<&str>, i64),
) -> Done {
    let container = match container {
        Some(container) => container.to_string(),
        None => {
            let document = services
                .clusters
                .resource_details(context, "Pod", namespace, pod)
                .await?;
            let first = document
                .pointer("/spec/containers/0/name")
                .map(crate::pyish::plain)
                .filter(|_| document.pointer("/spec/containers/0").is_some());
            match first {
                Some(name) => name,
                None => return invalid(format!("The Pod {pod} has no container")),
            }
        }
    };
    let query = LogQuery {
        tail_lines: Some(tail.clamp(1, 500) as u32),
        ..LogQuery::default()
    };
    let text = services
        .clusters
        .pod_logs(context, namespace, pod, &container, &query)
        .await?;
    let _ = write!(io.out, "{text}");
    Ok(0)
}

async fn login(services: &Services<'_>, io: &mut Io<'_>, context: &str) -> Done {
    let action = services
        .config
        .login_action(context, services.integrations, &|command| {
            crate::login::run_command(command)
        })
        .await;
    let Some(action) = action else {
        return invalid(format!(
            "KubeScope does not know how to sign in to {context}; set a sign-in command for its program in Settings"
        ));
    };
    let _ = writeln!(
        io.err,
        "Signing in to {context} with: {}",
        action.command.join(" ")
    );
    run_login_here(services.clusters, &action).await?;
    let _ = writeln!(io.out, "Signed in to {context}");
    Ok(0)
}

async fn change(
    io: &mut Io<'_>,
    description: &str,
    yes: bool,
    done: &str,
    action: impl AsyncFnOnce() -> Result<(), ClusterError>,
) -> Done {
    if !confirm(io, description, yes)? {
        let _ = writeln!(io.err, "Cancelled");
        return Ok(1);
    }
    action().await?;
    let _ = writeln!(io.out, "{done}");
    Ok(0)
}

async fn run_write(
    services: &Services<'_>,
    io: &mut Io<'_>,
    command: &ClusterCommand,
    context: &str,
) -> Done {
    let writes = services.clusters.writes(services.write_mode)?;
    match command {
        ClusterCommand::Delete {
            change: c,
            kind,
            name,
        } => {
            let kind = kind_named(kind)?;
            let scope = scope_of(&kind, &c.namespace);
            let where_ = if scope.is_empty() {
                String::new()
            } else {
                format!(" in {scope}")
            };
            let question = format!("Delete {kind} {name}{where_} on {context}?");
            let done = format!("{kind} {name} deleted");
            change(io, &question, c.yes, &done, async || {
                if kind == "Pod" {
                    writes.delete_pod(context, &scope, name).await
                } else {
                    writes.delete_resource(context, &kind, &scope, name).await
                }
            })
            .await
        }
        ClusterCommand::Evict { change: c, name } => {
            let question = format!("Evict Pod {name} in {} on {context}?", c.namespace);
            change(
                io,
                &question,
                c.yes,
                &format!("Pod {name} evicted"),
                async || writes.evict_pod(context, &c.namespace, name).await,
            )
            .await
        }
        ClusterCommand::Scale {
            change: c,
            name,
            replicas,
        } => {
            let question = format!(
                "Scale Deployment {name} in {} on {context} to {replicas}?",
                c.namespace
            );
            let done = format!("Deployment {name} scaled to {replicas}");
            change(io, &question, c.yes, &done, async || {
                writes
                    .scale_deployment(context, &c.namespace, name, *replicas)
                    .await
            })
            .await
        }
        ClusterCommand::Restart { change: c, name } => {
            let question = format!("Restart Deployment {name} in {} on {context}?", c.namespace);
            change(
                io,
                &question,
                c.yes,
                &format!("Deployment {name} restarting"),
                async || writes.restart_deployment(context, &c.namespace, name).await,
            )
            .await
        }
        _ => Ok(1),
    }
}

/// The `--context` the command line gave, if it did.
fn given_context(command: &ClusterCommand) -> Option<&str> {
    match command {
        ClusterCommand::Pods(s)
        | ClusterCommand::Events(s)
        | ClusterCommand::Workloads { scoped: s, .. } => s.listing.context.as_deref(),
        ClusterCommand::Nodes(l) | ClusterCommand::Get { listing: l, .. } => l.context.as_deref(),
        ClusterCommand::Logs { target, .. } => target.context.as_deref(),
        ClusterCommand::Login { context } => context.as_deref(),
        ClusterCommand::Delete { change, .. }
        | ClusterCommand::Evict { change, .. }
        | ClusterCommand::Scale { change, .. }
        | ClusterCommand::Restart { change, .. } => change.context.as_deref(),
        ClusterCommand::Contexts { .. } => None,
    }
}

async fn dispatch(services: &Services<'_>, io: &mut Io<'_>, command: &ClusterCommand) -> Done {
    if let ClusterCommand::Contexts { output } = command {
        return contexts(services, io, *output).await;
    }
    if command.changes_a_cluster() && services.write_mode == WriteMode::Off {
        return invalid("The write mode is off; turn it on in Settings to change a cluster");
    }
    let given = given_context(command);
    let context = context_of(services, io, given).await?;
    match command {
        ClusterCommand::Login { .. } => login(services, io, &context).await,
        ClusterCommand::Pods(s) => pods(services, io, &context, s).await,
        ClusterCommand::Workloads { scoped, kind } => {
            workloads(services, io, &context, scoped, *kind).await
        }
        ClusterCommand::Nodes(l) => nodes(services, io, &context, l.output).await,
        ClusterCommand::Events(s) => events(services, io, &context, s).await,
        ClusterCommand::Get {
            listing,
            kind,
            name,
            namespace,
        } => {
            get(
                services,
                io,
                &context,
                (kind, name, namespace, listing.output),
            )
            .await
        }
        ClusterCommand::Logs {
            target,
            name,
            container,
            tail,
        } => {
            logs(
                services,
                io,
                &context,
                (name, &target.namespace, container.as_deref(), *tail),
            )
            .await
        }
        _ => run_write(services, io, command, &context).await,
    }
}

/// Run a cluster command; a failure of the cluster is printed, exit 1.
pub async fn run(services: &Services<'_>, io: &mut Io<'_>, command: &ClusterCommand) -> i32 {
    match dispatch(services, io, command).await {
        Ok(code) => code,
        Err(Stop::Interrupted) => {
            let _ = writeln!(io.err);
            130
        }
        Err(Stop::Failed(error)) => {
            let message = error.to_string();
            let _ = writeln!(io.err, "{message}");
            if is_auth_error(&message) {
                let _ = writeln!(
                    io.err,
                    "It looks like a sign-in is needed: run `{} login --context {}`",
                    crate::app::COMMAND,
                    given_context(command)
                        .filter(|c| !c.is_empty())
                        .unwrap_or("<name>")
                );
            }
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::tests::clusters;
    use crate::logs::tests::server;
    use clap::Parser;
    use std::sync::Arc;
    use std::sync::atomic::AtomicUsize;

    #[derive(Parser)]
    struct Line {
        #[command(subcommand)]
        command: ClusterCommand,
    }

    fn parse(words: &[&str]) -> Result<ClusterCommand, clap::Error> {
        Line::try_parse_from(std::iter::once("kubescope-next").chain(words.iter().copied()))
            .map(|l| l.command)
    }

    struct Typed(Vec<&'static str>, bool);

    impl Terminal for Typed {
        fn is_terminal(&self) -> bool {
            self.1
        }

        fn read_line(&mut self) -> Option<String> {
            (!self.0.is_empty()).then(|| self.0.remove(0).to_string())
        }
    }

    struct Outcome {
        code: i32,
        out: String,
        err: String,
    }

    async fn run_with(
        url: &str,
        mode: WriteMode,
        typed: Typed,
        kubeconfig: Option<&str>,
        words: &[&str],
    ) -> Outcome {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("kubeconfig");
        std::fs::write(&file, kubeconfig.unwrap_or("contexts:\n- {name: b, context: {cluster: x, user: u}}\n- {name: a, context: {cluster: x, user: u}}\ncurrent-context: b\n")).unwrap();
        let config = ClusterConfig {
            kubeconfig_files: vec![file.to_string_lossy().into_owned()],
            ..ClusterConfig::default()
        };
        let integrations = Integrations::in_folder(dir.path(), Default::default());
        let cluster = clusters(url.to_string(), Arc::new(AtomicUsize::new(0)));
        let services = Services {
            clusters: &cluster,
            config: &config,
            integrations: &integrations,
            write_mode: mode,
            color: false,
        };
        let (mut out, mut err, mut term) = (Vec::new(), Vec::new(), typed);
        let mut io = Io {
            out: &mut out,
            err: &mut err,
            term: &mut term,
        };
        let command = parse(words).unwrap();
        let code = run(&services, &mut io, &command).await;
        Outcome {
            code,
            out: String::from_utf8(out).unwrap(),
            err: String::from_utf8(err).unwrap(),
        }
    }

    const NOTHING: &str = "http://127.0.0.1:1";
    const POD: &str = r#"{"items":[{"metadata":{"name":"web","namespace":"shop","creationTimestamp":"2026-12-17T09:00:00Z","ownerReferences":[{"kind":"ReplicaSet","name":"web-1","controller":true}]},"spec":{"nodeName":"n1","containers":[{"name":"app"},{"name":"side"}],"initContainers":[{"name":"init"}]},"status":{"phase":"Running","qosClass":"Burstable","containerStatuses":[{"name":"app","ready":true,"restartCount":2,"state":{"running":{}}},{"name":"side","ready":false,"state":{"waiting":{"reason":"CrashLoopBackOff"}}}]}}]}"#;

    #[test]
    fn a_table_lines_up_its_columns_by_characters_as_the_python_one_does() {
        let rows = vec![
            vec!["shop".into(), "web-é".into(), "1/2".into()],
            vec!["a".into(), "b".into(), "10/10".into()],
        ];
        // the answer of the Python `_table` for the same cells
        assert_eq!(
            table(&["NAMESPACE", "NAME", "READY"], &rows),
            "NAMESPACE   NAME    READY\nshop        web-é   1/2\na           b       10/10"
        );
    }

    #[test]
    fn the_pod_is_shown_as_the_python_dataclass_is() {
        let pod = PodInfo {
            namespace: "shop".into(),
            name: "web".into(),
            phase: "Running".into(),
            ready: 1,
            total: 2,
            age: "3h".into(),
            containers: vec!["app".into(), "side".into()],
            restarts: 2,
            cpu: Some(0.5),
            memory: None,
            owner: Some(("ReplicaSet".into(), "web-1".into())),
            init_containers: vec!["init".into()],
            container_states: vec!["running".into(), "error".into()],
            node: "n1".into(),
            qos: "Burstable".into(),
        };
        // `json.dumps([dataclasses.asdict(pod)], indent=2)` of the Python app
        let expected = "[\n  {\n    \"namespace\": \"shop\",\n    \"name\": \"web\",\n    \"phase\": \"Running\",\n    \"ready\": 1,\n    \"total\": 2,\n    \"age\": \"3h\",\n    \"containers\": [\n      \"app\",\n      \"side\"\n    ],\n    \"restarts\": 2,\n    \"cpu\": 0.5,\n    \"memory\": null,\n    \"owner\": [\n      \"ReplicaSet\",\n      \"web-1\"\n    ],\n    \"init_containers\": [\n      \"init\"\n    ],\n    \"container_states\": [\n      \"running\",\n      \"error\"\n    ],\n    \"node\": \"n1\",\n    \"qos\": \"Burstable\"\n  }\n]";
        assert_eq!(pretty_json(&json!([pod_json(&pod)])), expected);
    }

    #[test]
    fn the_command_line_is_the_one_of_the_python_app() {
        assert!(matches!(
            parse(&["pods", "-n", "shop", "-o", "json", "--context", "c"]).unwrap(),
            ClusterCommand::Pods(_)
        ));
        assert!(matches!(
            parse(&["auth"]).unwrap(),
            ClusterCommand::Login { .. }
        ));
        assert!(matches!(
            parse(&["login", "--context", "c"]).unwrap(),
            ClusterCommand::Login { .. }
        ));
        assert!(parse(&["workloads", "--kind", "Job"]).is_err());
        assert!(parse(&["delete", "Pod", "x"]).is_err()); // the namespace is required
        assert!(parse(&["scale", "web", "-n", "shop"]).is_err()); // so is --replicas
        assert!(parse(&["pods", "-o", "xml"]).is_err());
        let ClusterCommand::Logs { tail, target, .. } = parse(&["logs", "web"]).unwrap() else {
            panic!()
        };
        assert_eq!((tail, target.namespace.as_str()), (100, "default"));
        for name in ClusterCommand::NAMES {
            if name != "auth" {
                assert!(Line::command_has(name), "{name}");
            }
        }
    }

    impl Line {
        fn command_has(name: &str) -> bool {
            use clap::CommandFactory;
            Self::command().find_subcommand(name).is_some()
        }
    }

    #[tokio::test]
    async fn the_contexts_are_listed_with_the_current_one_marked() {
        let result = run_with(
            NOTHING,
            WriteMode::Off,
            Typed(vec![], false),
            None,
            &["contexts"],
        )
        .await;
        assert_eq!(
            (result.code, result.out.as_str()),
            (0, "CURRENT   NAME\n          a\n*         b\n")
        );
        let json = run_with(
            NOTHING,
            WriteMode::Off,
            Typed(vec![], false),
            None,
            &["contexts", "-o", "json"],
        )
        .await;
        assert!(json.out.contains("\"current\": true"));
    }

    #[tokio::test]
    async fn the_pods_come_as_a_table_or_as_json() {
        let (url, _) = server(vec![
            ("/api/v1/pods", 200, POD),
            ("/namespaces", 200, r#"{"items":[]}"#),
        ])
        .await;
        let table = run_with(
            &url,
            WriteMode::Off,
            Typed(vec![], false),
            None,
            &["pods", "--context", "a"],
        )
        .await;
        assert_eq!(table.code, 0);
        let lines: Vec<&str> = table.out.lines().collect();
        assert!(lines[0].starts_with("NAMESPACE   NAME   READY   STATUS    RESTARTS   NODE   AGE"));
        assert!(lines[1].starts_with("shop        web    1/2     Running   2          n1"));
        let json = run_with(
            &url,
            WriteMode::Off,
            Typed(vec![], false),
            None,
            &["pods", "--context", "a", "-o", "json"],
        )
        .await;
        assert!(json.out.contains("\"qos\": \"Burstable\""));
    }

    #[tokio::test]
    async fn an_empty_list_says_so_on_the_error_stream() {
        let (url, _) = server(vec![
            ("/api/v1/pods", 200, r#"{"items":[]}"#),
            ("/namespaces", 200, r#"{"items":[]}"#),
        ])
        .await;
        let result = run_with(
            &url,
            WriteMode::Off,
            Typed(vec![], false),
            None,
            &["pods", "--context", "a"],
        )
        .await;
        assert_eq!(
            (result.code, result.out.as_str(), result.err.as_str()),
            (0, "", "No resources found\n")
        );
    }

    #[tokio::test]
    async fn without_a_context_it_is_asked_on_a_terminal_and_never_without_one() {
        let (url, _) = server(vec![
            ("/api/v1/pods", 200, POD),
            ("/namespaces", 200, r#"{"items":[]}"#),
        ])
        .await;
        let asked = run_with(
            &url,
            WriteMode::Off,
            Typed(vec!["1"], true),
            None,
            &["pods"],
        )
        .await;
        assert_eq!(asked.code, 0);
        assert!(
            asked
                .out
                .starts_with("  1) a\n  2) b  (current)\nContext (number or name) [b]: ")
        );
        let by_name = run_with(
            &url,
            WriteMode::Off,
            Typed(vec!["b"], true),
            None,
            &["pods"],
        )
        .await;
        assert_eq!(by_name.code, 0);
        let current = run_with(&url, WriteMode::Off, Typed(vec![""], true), None, &["pods"]).await;
        assert_eq!(current.code, 0);
        let wrong = run_with(
            &url,
            WriteMode::Off,
            Typed(vec!["zz"], true),
            None,
            &["pods"],
        )
        .await;
        assert_eq!(
            (wrong.code, wrong.err.as_str()),
            (1, "There is no context 'zz'\n")
        );
        let piped = run_with(&url, WriteMode::Off, Typed(vec![], false), None, &["pods"]).await;
        assert_eq!(
            (piped.code, piped.err.as_str()),
            (
                1,
                "Pass --context (the choice is asked on a terminal only)\n"
            )
        );
        let closed = run_with(&url, WriteMode::Off, Typed(vec![], true), None, &["pods"]).await;
        assert_eq!((closed.code, closed.err.as_str()), (130, "\n"));
        let none = run_with(
            &url,
            WriteMode::Off,
            Typed(vec![], true),
            Some("contexts: []\n"),
            &["pods"],
        )
        .await;
        assert_eq!(none.err, "There is no context in the kubeconfig\n");
    }

    #[tokio::test]
    async fn an_object_is_printed_as_yaml_unless_json_is_asked() {
        let pod =
            r#"{"kind":"Pod","metadata":{"name":"web"},"spec":{"containers":[{"name":"app"}]}}"#;
        let (url, seen) = server(vec![("/pods/web", 200, pod)]).await;
        let yaml = run_with(
            &url,
            WriteMode::Off,
            Typed(vec![], false),
            None,
            &["get", "pod", "web", "--context", "a"],
        )
        .await;
        assert_eq!(yaml.code, 0);
        assert!(yaml.out.starts_with("kind: Pod\nmetadata:\n  name: web\n"));
        assert!(seen.lock().unwrap()[0].contains("/api/v1/namespaces/default/pods/web"));
        let unknown = run_with(
            &url,
            WriteMode::Off,
            Typed(vec![], false),
            None,
            &["get", "widget", "x", "--context", "a"],
        )
        .await;
        assert_eq!(unknown.err, "Unknown kind 'widget'\n");
        let node = run_with(
            &url,
            WriteMode::Off,
            Typed(vec![], false),
            None,
            &["get", "Node", "n1", "-n", "shop", "--context", "a"],
        )
        .await;
        assert!(
            seen.lock()
                .unwrap()
                .last()
                .unwrap()
                .contains("GET /api/v1/nodes/n1"),
            "{}",
            node.err
        );
    }

    #[tokio::test]
    async fn the_log_of_the_first_container_is_printed_as_it_is() {
        let pod = r#"{"kind":"Pod","metadata":{"name":"web"},"spec":{"containers":[{"name":"app"},{"name":"side"}]}}"#;
        let (url, seen) = server(vec![
            ("/log", 200, "line 1\nline 2\n"),
            ("/pods/web", 200, pod),
        ])
        .await;
        let result = run_with(
            &url,
            WriteMode::Off,
            Typed(vec![], false),
            None,
            &["logs", "web", "--context", "a", "--tail", "20"],
        )
        .await;
        assert_eq!((result.code, result.out.as_str()), (0, "line 1\nline 2\n"));
        let asked = seen.lock().unwrap().last().unwrap().clone();
        assert!(
            asked.contains("container=app") && asked.contains("tailLines=20"),
            "{asked}"
        );
        let empty = r#"{"kind":"Pod","metadata":{"name":"web"},"spec":{"containers":[]}}"#;
        let (url, _) = server(vec![("/pods/web", 200, empty)]).await;
        let none = run_with(
            &url,
            WriteMode::Off,
            Typed(vec![], false),
            None,
            &["logs", "web", "--context", "a"],
        )
        .await;
        assert_eq!(none.err, "The Pod web has no container\n");
    }

    #[tokio::test]
    async fn what_changes_a_cluster_needs_the_write_mode_and_a_confirmation() {
        let (url, seen) = server(vec![
            ("DELETE", 200, "{}"),
            ("PATCH", 200, "{}"),
            ("POST", 200, "{}"),
        ])
        .await;
        let off = run_with(
            &url,
            WriteMode::Off,
            Typed(vec![], false),
            None,
            &["delete", "Pod", "web", "-n", "shop", "--context", "a", "-y"],
        )
        .await;
        assert_eq!(
            (off.code, off.err.as_str()),
            (
                1,
                "The write mode is off; turn it on in Settings to change a cluster\n"
            )
        );
        assert!(seen.lock().unwrap().is_empty());
        let piped = run_with(
            &url,
            WriteMode::On,
            Typed(vec![], false),
            None,
            &["delete", "Pod", "web", "-n", "shop", "--context", "a"],
        )
        .await;
        assert_eq!(
            (piped.code, piped.err.as_str()),
            (1, "Pass --yes to confirm without a terminal\n")
        );
        let no = run_with(
            &url,
            WriteMode::On,
            Typed(vec!["n"], true),
            None,
            &["delete", "Pod", "web", "-n", "shop", "--context", "a"],
        )
        .await;
        assert_eq!((no.code, no.err.as_str()), (1, "Cancelled\n"));
        assert_eq!(no.out, "Delete Pod web in shop on a? [y/N] ");
        assert!(seen.lock().unwrap().is_empty());
        let yes = run_with(
            &url,
            WriteMode::On,
            Typed(vec!["Y"], true),
            None,
            &["delete", "Pod", "web", "-n", "shop", "--context", "a"],
        )
        .await;
        assert_eq!(
            (yes.code, yes.out.as_str()),
            (0, "Delete Pod web in shop on a? [y/N] Pod web deleted\n")
        );
        assert!(seen.lock().unwrap()[0].starts_with("DELETE /api/v1/namespaces/shop/pods/web"));
        let scale = run_with(
            &url,
            WriteMode::On,
            Typed(vec![], false),
            None,
            &[
                "scale",
                "web",
                "-n",
                "shop",
                "--replicas",
                "3",
                "-y",
                "--context",
                "a",
            ],
        )
        .await;
        assert_eq!(
            (scale.code, scale.out.as_str()),
            (0, "Deployment web scaled to 3\n")
        );
        let big = run_with(
            &url,
            WriteMode::On,
            Typed(vec![], false),
            None,
            &[
                "scale",
                "web",
                "-n",
                "shop",
                "--replicas",
                "99999",
                "-y",
                "--context",
                "a",
            ],
        )
        .await;
        assert_eq!(big.code, 1);
        let evict = run_with(
            &url,
            WriteMode::On,
            Typed(vec![], false),
            None,
            &["evict", "web", "-n", "shop", "-y", "--context", "a"],
        )
        .await;
        assert_eq!(evict.out, "Pod web evicted\n");
        let restart = run_with(
            &url,
            WriteMode::On,
            Typed(vec![], false),
            None,
            &["restart", "web", "-n", "shop", "-y", "--context", "a"],
        )
        .await;
        assert_eq!(restart.out, "Deployment web restarting\n");
        let cluster_wide = run_with(
            &url,
            WriteMode::On,
            Typed(vec![], false),
            None,
            &[
                "delete",
                "PriorityClass",
                "high",
                "-n",
                "shop",
                "-y",
                "--context",
                "a",
            ],
        )
        .await;
        assert_eq!(
            cluster_wide.out, "PriorityClass high deleted\n",
            "{}",
            cluster_wide.err
        );
    }

    #[tokio::test]
    async fn a_refused_sign_in_tells_how_to_sign_in_again() {
        let status = r#"{"kind":"Status","status":"Failure","code":401,"reason":"Unauthorized","message":"Unauthorized"}"#;
        let (url, _) = server(vec![
            ("/api/v1/pods", 401, status),
            ("/namespaces", 401, status),
        ])
        .await;
        let result = run_with(
            &url,
            WriteMode::Off,
            Typed(vec![], false),
            None,
            &["pods", "--context", "a"],
        )
        .await;
        assert_eq!(result.code, 1);
        assert!(
            result.err.contains(
                "It looks like a sign-in is needed: run `kubescope-next login --context a`"
            ),
            "{}",
            result.err
        );
    }

    #[tokio::test]
    async fn a_context_without_a_known_sign_in_says_so() {
        let result = run_with(
            NOTHING,
            WriteMode::Off,
            Typed(vec![], false),
            None,
            &["login", "--context", "a"],
        )
        .await;
        assert_eq!(result.code, 1);
        assert!(
            result
                .err
                .starts_with("KubeScope does not know how to sign in to a; set a sign-in command"),
            "{}",
            result.err
        );
    }
}
