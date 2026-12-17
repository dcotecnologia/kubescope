//! The command line: a few commands that answer on the terminal and exit,
//! without opening the window. Ported from `kubescope.cli`.

use std::path::PathBuf;
use std::time::SystemTime;

use clap::{Parser, Subcommand};

use crate::about::VERSION;
use crate::app;
use crate::cli_cluster::{self, ClusterCommand, Io, Services};
use crate::client::Clusters;
use crate::config::{ClusterConfig, ExecEnvironment};
use crate::diagnostics::{self, MAX_AGE_DAYS};
use crate::integrations::Integrations;
use crate::paths::{config_directory, log_directory};
use crate::settings::Settings;
use crate::updates::{Fetch, check_for_update};
use crate::writes::WriteMode;

/// The words that name a command of the app; any other word is for an extension.
pub const COMMANDS: [&str; 5] = ["info", "cleanup", "check-update", "update", "help"];
pub const FLAGS: [&str; 4] = ["--version", "-V", "--help", "-h"];

#[derive(Debug, Parser)]
#[command(
    name = app::COMMAND,
    about = "Without a command, Kubescope Next opens its window.",
    disable_version_flag = true
)]
pub struct Cli {
    /// show the version and exit
    #[arg(short = 'V', long = "version")]
    version: bool,
    #[command(subcommand)]
    pub command: Option<Command>,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// show the version and where the app keeps files
    Info,
    /// delete the debug and crash logs older than 30 days
    Cleanup {
        /// delete all of them
        #[arg(long)]
        all: bool,
        /// only list what would go
        #[arg(short = 'n', long)]
        dry_run: bool,
    },
    /// look for a newer version (exit code 10 when there is one)
    CheckUpdate,
    /// install the latest version, or the one given
    Update {
        /// the version to install (default: latest)
        #[arg(long, value_name = "X.Y.Z")]
        version: Option<String>,
    },
    #[command(flatten)]
    Cluster(ClusterCommand),
}

/// What the command line asked for.
#[derive(Debug, PartialEq, Eq)]
pub enum Dispatch {
    /// Not a command: open the window.
    Window,
    /// A command an extension adds, or one the app does not know: the extensions
    /// are asked.
    Extension(Vec<String>),
    /// A command that answered; the exit code.
    Done(i32),
}

/// What the commands need besides their arguments.
pub struct Environment {
    pub clusters: Clusters,
    pub config: ClusterConfig,
    pub integrations: Integrations,
    pub write_mode: WriteMode,
    pub color: bool,
    pub settings_path: PathBuf,
    pub config_directory: PathBuf,
    pub log_directory: PathBuf,
}

impl Environment {
    /// From the settings of the person. The keys of the accounts are in memory
    /// only, so a command line has none: its programs get what the kubeconfig
    /// gives them.
    pub fn from_settings(settings: &Settings, color: bool) -> Self {
        let mut integrations = Integrations::new();
        integrations.load(&settings.integration_accounts());
        let config = ClusterConfig::from_environment(
            settings.kubeconfig_files(),
            settings.sign_in_commands(),
            integrations.kubeconfig_files(),
            &settings.terminal(),
        );
        let hook: std::sync::Arc<ExecEnvironment> = std::sync::Arc::new(|_| None);
        Self {
            clusters: config.clone().clusters(hook),
            config,
            integrations,
            write_mode: settings.write_mode_setting(),
            color,
            settings_path: settings.path.clone(),
            config_directory: config_directory(),
            log_directory: log_directory(),
        }
    }
}

fn size_of(path: &std::path::Path) -> u64 {
    path.metadata().map_or(0, |m| m.len())
}

fn info(env: &Environment, io: &mut Io) -> i32 {
    let _ = writeln!(
        io.out,
        "{} {VERSION} ({})",
        app::NAME,
        diagnostics::commit()
    );
    let _ = writeln!(
        io.out,
        "Rust on {} {}",
        std::env::consts::OS,
        std::env::consts::ARCH
    );
    let _ = writeln!(io.out, "Settings: {}", env.settings_path.display());
    let _ = writeln!(io.out, "Logs: {}", env.log_directory.display());
    let _ = writeln!(
        io.out,
        "Configuration folder: {}",
        env.config_directory.display()
    );
    0
}

/// Delete the debug log, its backups and the crash log: the ones older than the
/// app's own limit, or all of them with `--all`.
fn cleanup(env: &Environment, io: &mut Io, everything: bool, dry_run: bool) -> i32 {
    let limit = if everything { None } else { Some(MAX_AGE_DAYS) };
    let found = diagnostics::log_files_in(&env.log_directory, limit, SystemTime::now(), &[]);
    let mut freed = 0;
    for path in &found {
        freed += size_of(path);
        if dry_run {
            let _ = writeln!(io.out, "Would delete {}", path.display());
            continue;
        }
        match std::fs::remove_file(path) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                let reason = error.to_string();
                let reason = reason.split(" (os error").next().unwrap_or(&reason);
                let _ = writeln!(io.err, "Could not delete {}: {reason}", path.display());
                return 1;
            }
        }
        let _ = writeln!(io.out, "Deleted {}", path.display());
    }
    let verb = if dry_run { "Would free" } else { "Freed" };
    let _ = writeln!(
        io.out,
        "{} files; {verb} {:.1} KiB",
        found.len(),
        freed as f64 / 1024.0
    );
    0
}

/// Exit 0 when up to date, 10 when a newer version exists, 1 when the check
/// failed.
fn check_update(io: &mut Io, fetch: &dyn Fetch) -> i32 {
    let result = check_for_update(fetch, VERSION);
    match (result.status, result.release) {
        ("available", Some(release)) => {
            let _ = writeln!(
                io.out,
                "{} {} is available: {}",
                app::NAME,
                release.version,
                release.url
            );
            10
        }
        ("current", _) => {
            let _ = writeln!(io.out, "{} {VERSION} is up to date", app::NAME);
            0
        }
        _ => {
            let _ = writeln!(io.err, "Could not check for updates");
            1
        }
    }
}

/// Kubescope Next has no package to update itself from yet: it is built from
/// source, with git and cargo.
fn update(io: &mut Io) -> i32 {
    let _ = writeln!(
        io.err,
        "This installation cannot update itself (a source tree is updated with git and built with cargo)."
    );
    1
}

/// Run a command line command and say what to do with the arguments.
pub async fn run(
    arguments: &[String],
    env: &Environment,
    io: &mut Io<'_>,
    fetch: &dyn Fetch,
) -> Dispatch {
    let Some(first) = arguments.first() else {
        return Dispatch::Window;
    };
    let known = COMMANDS.contains(&first.as_str())
        || FLAGS.contains(&first.as_str())
        || ClusterCommand::NAMES.contains(&first.as_str());
    if !known {
        return Dispatch::Extension(arguments.to_vec());
    }
    if first == "--version" || first == "-V" {
        let _ = writeln!(io.out, "{} {VERSION}", app::NAME);
        return Dispatch::Done(0);
    }
    let parsed = match Cli::try_parse_from(
        std::iter::once(app::COMMAND.to_string()).chain(arguments.iter().cloned()),
    ) {
        Ok(parsed) => parsed,
        Err(error) => {
            // `--help` and `--version` are answered on the output, a mistake on the error
            let code = error.exit_code();
            let text = error.render().to_string();
            let _ = if code == 0 {
                write!(io.out, "{text}")
            } else {
                write!(io.err, "{text}")
            };
            return Dispatch::Done(code);
        }
    };
    let code = match parsed.command {
        None => return Dispatch::Window,
        Some(Command::Info) => info(env, io),
        Some(Command::Cleanup { all, dry_run }) => cleanup(env, io, all, dry_run),
        Some(Command::CheckUpdate) => check_update(io, fetch),
        Some(Command::Update { .. }) => update(io),
        Some(Command::Cluster(command)) => {
            let services = Services {
                clusters: &env.clusters,
                config: &env.config,
                integrations: &env.integrations,
                write_mode: env.write_mode,
                color: env.color,
            };
            cli_cluster::run(&services, io, &command).await
        }
    };
    Dispatch::Done(code)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli_cluster::Terminal;
    use crate::updates::FetchError;
    use serde_json::{Value, json};

    struct NoTerminal;

    impl Terminal for NoTerminal {
        fn is_terminal(&self) -> bool {
            false
        }

        fn read_line(&mut self) -> Option<String> {
            None
        }
    }

    struct Github(Result<Value, FetchError>);

    impl Fetch for Github {
        fn get(&self, _path: &str) -> Result<Value, FetchError> {
            self.0.clone()
        }
    }

    fn environment(dir: &std::path::Path) -> Environment {
        let config = ClusterConfig::default();
        Environment {
            clusters: Clusters::with_factory(|_| {
                Box::pin(async { Err(crate::ClusterError::Request("none".into())) })
            }),
            config,
            integrations: Integrations::in_folder(dir, Default::default()),
            write_mode: WriteMode::Off,
            color: false,
            settings_path: dir.join("settings.json"),
            config_directory: dir.to_path_buf(),
            log_directory: dir.join("logs"),
        }
    }

    async fn go(
        words: &[&str],
        dir: &std::path::Path,
        github: Github,
    ) -> (Dispatch, String, String) {
        let env = environment(dir);
        let args: Vec<String> = words.iter().map(ToString::to_string).collect();
        let (mut out, mut err, mut term) = (Vec::new(), Vec::new(), NoTerminal);
        let mut io = Io {
            out: &mut out,
            err: &mut err,
            term: &mut term,
        };
        let result = run(&args, &env, &mut io, &github).await;
        (
            result,
            String::from_utf8(out).unwrap(),
            String::from_utf8(err).unwrap(),
        )
    }

    fn offline() -> Github {
        Github(Err(FetchError::Network("offline".into())))
    }

    #[tokio::test]
    async fn without_a_command_the_window_opens_and_an_unknown_word_is_for_the_extensions() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(go(&[], dir.path(), offline()).await.0, Dispatch::Window);
        let (result, ..) = go(&["--style", "fusion"], dir.path(), offline()).await;
        assert_eq!(
            result,
            Dispatch::Extension(vec!["--style".into(), "fusion".into()])
        );
        let (result, ..) = go(&["hello", "world"], dir.path(), offline()).await;
        assert_eq!(
            result,
            Dispatch::Extension(vec!["hello".into(), "world".into()])
        );
    }

    #[tokio::test]
    async fn the_version_and_the_help_answer_on_the_output() {
        let dir = tempfile::tempdir().unwrap();
        let (result, out, _) = go(&["--version"], dir.path(), offline()).await;
        assert_eq!(
            (result, out),
            (Dispatch::Done(0), format!("Kubescope Next {VERSION}\n"))
        );
        let (result, out, _) = go(&["--help"], dir.path(), offline()).await;
        assert_eq!(result, Dispatch::Done(0));
        assert!(
            out.contains("Without a command, Kubescope Next opens its window.")
                && out.contains("cleanup"),
            "{out}"
        );
        let (result, out, _) = go(&["help", "pods"], dir.path(), offline()).await;
        assert_eq!(result, Dispatch::Done(0));
        assert!(out.contains("--namespace"), "{out}");
        let (result, _, err) = go(&["pods", "--output", "xml"], dir.path(), offline()).await;
        assert_eq!(result, Dispatch::Done(2));
        assert!(err.contains("invalid value"), "{err}");
    }

    #[tokio::test]
    async fn info_says_the_version_and_where_the_files_are() {
        let dir = tempfile::tempdir().unwrap();
        let (result, out, _) = go(&["info"], dir.path(), offline()).await;
        assert_eq!(result, Dispatch::Done(0));
        let lines: Vec<&str> = out.lines().collect();
        assert!(
            lines[0].starts_with(&format!("Kubescope Next {VERSION} (")),
            "{out}"
        );
        let root = dir.path().display().to_string();
        assert_eq!(lines[2], format!("Settings: {root}/settings.json"));
        assert_eq!(lines[3], format!("Logs: {root}/logs"));
        assert_eq!(lines[4], format!("Configuration folder: {root}"));
    }

    #[tokio::test]
    async fn the_cleanup_deletes_the_old_logs_or_only_says_what_it_would() {
        let dir = tempfile::tempdir().unwrap();
        let logs = dir.path().join("logs");
        std::fs::create_dir(&logs).unwrap();
        let old = logs.join("kubescope-next.log.1");
        let fresh = logs.join("kubescope-next.log");
        std::fs::write(&old, vec![b'x'; 2048]).unwrap();
        std::fs::write(&fresh, "y").unwrap();
        let aged = std::fs::File::options().write(true).open(&old).unwrap();
        aged.set_modified(SystemTime::now() - std::time::Duration::from_secs(40 * 86400))
            .unwrap();
        let (_, out, _) = go(&["cleanup", "-n"], dir.path(), offline()).await;
        assert_eq!(
            out,
            format!(
                "Would delete {}\n1 files; Would free 2.0 KiB\n",
                old.display()
            )
        );
        assert!(old.exists());
        let (_, out, _) = go(&["cleanup"], dir.path(), offline()).await;
        assert_eq!(
            out,
            format!("Deleted {}\n1 files; Freed 2.0 KiB\n", old.display())
        );
        assert!(!old.exists() && fresh.exists());
        let (_, out, _) = go(&["cleanup", "--all"], dir.path(), offline()).await;
        assert_eq!(
            out,
            format!("Deleted {}\n1 files; Freed 0.0 KiB\n", fresh.display())
        );
    }

    #[tokio::test]
    async fn the_check_for_an_update_has_an_exit_code_for_each_answer() {
        let dir = tempfile::tempdir().unwrap();
        let release = |tag: &str| json!({"tag_name": tag, "draft": false, "prerelease": false, "body": "", "assets": []});
        let (result, out, _) = go(
            &["check-update"],
            dir.path(),
            Github(Ok(release("v999.0.0"))),
        )
        .await;
        assert_eq!(result, Dispatch::Done(10));
        assert!(
            out.starts_with("Kubescope Next 999.0.0 is available: https://github.com/"),
            "{out}"
        );
        let (result, out, _) =
            go(&["check-update"], dir.path(), Github(Ok(release("v0.0.1")))).await;
        assert_eq!(
            (result, out),
            (
                Dispatch::Done(0),
                format!("Kubescope Next {VERSION} is up to date\n")
            )
        );
        let (result, _, err) = go(&["check-update"], dir.path(), offline()).await;
        assert_eq!(
            (result, err.as_str()),
            (Dispatch::Done(1), "Could not check for updates\n")
        );
    }

    #[tokio::test]
    async fn this_installation_does_not_update_itself_yet() {
        let dir = tempfile::tempdir().unwrap();
        let (result, _, err) = go(&["update", "--version", "1.0.0"], dir.path(), offline()).await;
        assert_eq!(result, Dispatch::Done(1));
        assert!(err.starts_with("This installation cannot update itself"));
    }

    #[tokio::test]
    async fn the_cluster_commands_are_run_here() {
        let dir = tempfile::tempdir().unwrap();
        let (result, _, err) = go(
            &["delete", "Pod", "web", "-n", "shop", "--context", "a", "-y"],
            dir.path(),
            offline(),
        )
        .await;
        assert_eq!(result, Dispatch::Done(1));
        assert_eq!(
            err,
            "The write mode is off; turn it on in Settings to change a cluster\n"
        );
    }
}
