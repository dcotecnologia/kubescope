//! The preferences that change how clusters are reached, ported from
//! `kubescope.cluster.configure` and what hangs from it: the kubeconfig files
//! to read, the commands that sign in for programs the app does not know, the
//! kubeconfigs the integrations wrote, and the terminal the person chose.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use kube::Client;
use kube::config::{Config, KubeConfigOptions, Kubeconfig};

use crate::client::{Built, Clusters};
use crate::integrations::{ACCOUNT_VARIABLE, Account, Integrations, Values};
use crate::kubeconfig::{kubeconfig_paths, read_kubeconfig};
use crate::login::{LoginAction, Runner, login_action, sign_in_program};
use crate::{ClusterError, contexts_of};

/// Hands the keys of an integration account to a sign-in program: given the
/// environment its kubeconfig sets, the environment it must get.
pub type ExecEnvironment = dyn Fn(&Values) -> Option<Values> + Send + Sync;

#[derive(Debug, Clone, Default)]
pub struct ClusterConfig {
    /// The kubeconfig files to read; none means `KUBECONFIG`, or `~/.kube/config`.
    pub kubeconfig_files: Vec<String>,
    /// Program of a sign-in -> the command that signs in.
    pub sign_in_commands: BTreeMap<String, String>,
    /// The kubeconfigs the integrations wrote, read besides the others.
    pub integration_files: Vec<String>,
    /// The terminal the person chose; empty is the first found.
    pub terminal: String,
    /// `KUBECONFIG`, as the environment has it.
    pub environment: Option<String>,
}

impl ClusterConfig {
    /// With `KUBECONFIG` read from the environment of the process.
    pub fn from_environment(
        kubeconfig_files: Vec<String>,
        sign_in_commands: BTreeMap<String, String>,
        integration_files: Vec<String>,
        terminal: &str,
    ) -> Self {
        Self {
            kubeconfig_files,
            sign_in_commands,
            integration_files,
            terminal: terminal.into(),
            environment: std::env::var("KUBECONFIG").ok(),
        }
    }

    /// The files read, in order: the chosen ones, then the integrations'.
    pub fn paths(&self) -> Vec<String> {
        let mut paths = kubeconfig_paths(&self.kubeconfig_files, self.environment.as_deref());
        paths.extend(self.integration_files.iter().cloned());
        paths
    }

    /// The kubeconfig files merged into one document.
    pub fn kubeconfig(&self) -> Result<Kubeconfig, ClusterError> {
        read_kubeconfig(&self.paths())
    }

    /// Context names, sorted, and the current one if it exists.
    pub fn list_contexts(&self) -> Result<(Vec<String>, Option<String>), ClusterError> {
        Ok(contexts_of(&self.kubeconfig()?))
    }

    /// The environment variables the kubeconfig sets for the sign-in program of
    /// a context.
    pub fn sign_in_variables(&self, context: &str) -> Values {
        let Ok(config) = self.kubeconfig() else {
            return Values::new();
        };
        sign_in_program(&config, context)
            .and_then(|exec| exec.env)
            .unwrap_or_default()
            .into_iter()
            .filter_map(|entry| Some((entry.get("name")?.clone(), entry.get("value")?.clone())))
            .collect()
    }

    /// The cloud account whose clusters include this context, if one does.
    pub fn integration_account(
        &self,
        context: &str,
        integrations: &Integrations,
    ) -> Option<Account> {
        let variables = self.sign_in_variables(context);
        integrations
            .account_named(variables.get(ACCOUNT_VARIABLE)?)
            .cloned()
    }

    /// What a program the app starts for a context needs in its environment:
    /// the keys of its integration account, or nothing.
    pub fn context_environment(&self, context: &str, integrations: &Integrations) -> Values {
        let variables = self.sign_in_variables(context);
        if !variables.contains_key(ACCOUNT_VARIABLE) {
            return Values::new();
        }
        integrations
            .exec_environment(Some(&variables))
            .unwrap_or_default()
    }

    /// The sign-in for a context: the command set for its program, the profile
    /// of an integration account, or the one the app knows for its cloud.
    pub async fn login_action(
        &self,
        context: &str,
        integrations: &Integrations,
        run: &Runner,
    ) -> Option<LoginAction> {
        let config = self.kubeconfig().ok();
        let exec = config.as_ref().and_then(|c| sign_in_program(c, context));
        if !self.sign_in_commands.is_empty() {
            let program = program_stem(exec.as_ref().and_then(|e| e.command.as_deref()));
            if let Some(text) = self.sign_in_commands.get(&program) {
                let command = parse_command(text).ok()?;
                return Some(LoginAction {
                    command,
                    profile: None,
                    interactive: false,
                    provider: program,
                });
            }
        }
        if let Some(account) = self.integration_account(context, integrations) {
            // its keys are asked for in Settings, but a profile of the AWS CLI signs in here
            let profile = account.fields.get("profile").filter(|p| !p.is_empty())?;
            if account.provider != "aws" {
                return None;
            }
            let command = ["aws", "sso", "login", "--profile", profile];
            return Some(LoginAction {
                command: command.iter().map(ToString::to_string).collect(),
                profile: Some(profile.clone()),
                interactive: false,
                provider: "AWS".into(),
            });
        }
        login_action(exec.as_ref(), run).await
    }

    /// Whether the sign-in program of the context failed and the person set a
    /// command to sign in with it: its error text is not for the app to guess.
    pub fn custom_sign_in_failed(&self, error: &ClusterError, context: &str) -> bool {
        if self.sign_in_commands.is_empty() || !error.to_string().starts_with("exec:") {
            return false;
        }
        let Ok(config) = self.kubeconfig() else {
            return false;
        };
        let program = program_stem(
            sign_in_program(&config, context)
                .and_then(|e| e.command)
                .as_deref(),
        );
        self.sign_in_commands.contains_key(&program)
    }

    /// The clients of this configuration: the kubeconfig is read when a client
    /// is made, and the sign-in programs of an integration account get its keys.
    pub fn clusters(self, exec_environment: Arc<ExecEnvironment>) -> Clusters {
        let config = Arc::new(self);
        Clusters::with_factory(move |context| {
            configured_client(config.clone(), exec_environment.clone(), context)
        })
    }
}

fn program_stem(command: Option<&str>) -> String {
    Path::new(command.unwrap_or(""))
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// A command line as a list of arguments; it is never run through a shell.
pub fn parse_command(text: &str) -> Result<Vec<String>, String> {
    let words = if cfg!(windows) {
        split_windows(text)
    } else {
        shlex::split(text)
    };
    let arguments: Vec<String> = words
        .ok_or_else(|| "No closing quotation".to_string())?
        .into_iter()
        .map(|argument| argument.trim_matches('"').to_string())
        .collect();
    if arguments.is_empty() {
        return Err("The command is empty".into());
    }
    Ok(arguments)
}

/// `shlex.split(posix=False)`: quotes stay in the word.
fn split_windows(text: &str) -> Option<Vec<String>> {
    let (mut words, mut word, mut quote) = (Vec::new(), String::new(), None::<char>);
    for character in text.chars() {
        match quote {
            Some(open) if character == open => {
                word.push(character);
                quote = None;
            }
            Some(_) => word.push(character),
            None if character == '"' || character == '\'' => {
                word.push(character);
                quote = Some(character);
            }
            None if character.is_whitespace() => {
                if !word.is_empty() {
                    words.push(std::mem::take(&mut word));
                }
            }
            None => word.push(character),
        }
    }
    if quote.is_some() {
        return None;
    }
    if !word.is_empty() {
        words.push(word);
    }
    Some(words)
}

fn configured_client(
    config: Arc<ClusterConfig>,
    exec_environment: Arc<ExecEnvironment>,
    context: String,
) -> Built {
    Box::pin(async move {
        let mut kubeconfig = config.kubeconfig()?;
        for user in &mut kubeconfig.auth_infos {
            let Some(exec) = user.auth_info.as_mut().and_then(|a| a.exec.as_mut()) else {
                continue;
            };
            let variables: Values = exec
                .env
                .iter()
                .flatten()
                .filter_map(|entry| Some((entry.get("name")?.clone(), entry.get("value")?.clone())))
                .collect();
            if !variables.contains_key(ACCOUNT_VARIABLE) {
                continue;
            }
            if let Some(full) = exec_environment(&variables) {
                exec.env = Some(
                    full.into_iter()
                        .map(|(name, value)| {
                            [("name".to_string(), name), ("value".to_string(), value)].into()
                        })
                        .collect(),
                );
            }
        }
        if !kubeconfig.contexts.iter().any(|c| c.name == context) {
            return Err(ClusterError::Request(format!(
                "context was not found for specified context: {context}"
            )));
        }
        let options = KubeConfigOptions {
            context: Some(context),
            ..Default::default()
        };
        let built = Config::from_custom_kubeconfig(kubeconfig, &options)
            .await
            .map_err(|e| ClusterError::SignInFailed(e.to_string()))?;
        Client::try_from(built).map_err(|e| ClusterError::Request(e.to_string()))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(items: &[&str]) -> Vec<String> {
        items.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn a_command_is_split_like_a_shell_does_and_never_run_by_one() {
        assert_eq!(
            parse_command("my-login --sso \"a b\"").unwrap(),
            words(&["my-login", "--sso", "a b"])
        );
        assert_eq!(parse_command("  x   y ").unwrap(), words(&["x", "y"]));
        assert!(parse_command("   ").is_err());
        assert!(parse_command("x \"open").is_err());
    }

    #[test]
    fn the_files_read_are_the_chosen_ones_or_the_environment_then_the_integrations() {
        let mut config = ClusterConfig {
            environment: Some("/a:/b".into()),
            ..Default::default()
        };
        config.integration_files = words(&["/i"]);
        assert_eq!(config.paths(), words(&["/a", "/b", "/i"]));
        config.kubeconfig_files = words(&["/mine"]);
        assert_eq!(config.paths(), words(&["/mine", "/i"]));
    }

    fn written(dir: &std::path::Path, name: &str, text: &str) -> String {
        let path = dir.join(name);
        std::fs::write(&path, text).unwrap();
        path.to_string_lossy().into_owned()
    }

    const EKS: &str = "contexts:\n- name: c\n  context: {cluster: x, user: u}\nusers:\n- name: u\n  user:\n    exec:\n      apiVersion: client.authentication.k8s.io/v1beta1\n      command: /usr/bin/my-login\n      args: []\n      env:\n      - {name: KUBESCOPE_ACCOUNT, value: acc}\n";

    fn nothing() -> Box<Runner> {
        Box::new(|_| Box::pin(async { Err(ClusterError::Request("none".into())) }))
    }

    fn config_of(file: String) -> ClusterConfig {
        ClusterConfig {
            kubeconfig_files: vec![file],
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn the_command_set_for_a_program_signs_in_and_one_that_does_not_parse_does_not() {
        let dir = tempfile::tempdir().unwrap();
        let mut config = config_of(written(dir.path(), "kc", EKS));
        let integrations = Integrations::in_folder(dir.path(), Default::default());
        assert_eq!(
            config.login_action("c", &integrations, &nothing()).await,
            None
        );
        config
            .sign_in_commands
            .insert("my-login".into(), "my-login --sso 'a b'".into());
        let action = config
            .login_action("c", &integrations, &nothing())
            .await
            .unwrap();
        assert_eq!(action.command, words(&["my-login", "--sso", "a b"]));
        assert_eq!(
            (action.profile, action.interactive, action.provider.as_str()),
            (None, false, "my-login")
        );
        config
            .sign_in_commands
            .insert("my-login".into(), "  ".into());
        assert_eq!(
            config.login_action("c", &integrations, &nothing()).await,
            None
        );
        let failure = ClusterError::SignInFailed("exec: executable my-login not found".into());
        assert!(!config.custom_sign_in_failed(&ClusterError::Request("boom".into()), "c"));
        assert!(config.custom_sign_in_failed(&failure, "c"));
        assert!(!config.custom_sign_in_failed(&failure, "other"));
    }

    #[tokio::test]
    async fn an_integration_account_with_a_profile_signs_in_with_it_and_without_one_does_not() {
        let dir = tempfile::tempdir().unwrap();
        let config = config_of(written(dir.path(), "kc", EKS));
        let mut integrations = Integrations::in_folder(dir.path(), Default::default());
        integrations.load(&[serde_json::json!({"id": "acc", "provider": "aws", "name": "n", "fields": {"profile": "dev"}})]);
        let action = config
            .login_action("c", &integrations, &nothing())
            .await
            .unwrap();
        assert_eq!(
            action.command,
            words(&["aws", "sso", "login", "--profile", "dev"])
        );
        assert_eq!(action.profile.as_deref(), Some("dev"));
        integrations.load(&[
            serde_json::json!({"id": "acc", "provider": "gcp", "name": "n", "fields": {}}),
        ]);
        assert_eq!(
            config.login_action("c", &integrations, &nothing()).await,
            None
        );
        assert_eq!(
            config.integration_account("c", &integrations).map(|a| a.id),
            Some("acc".into())
        );
    }

    #[test]
    fn the_keys_of_an_account_reach_only_the_contexts_that_name_it() {
        let dir = tempfile::tempdir().unwrap();
        let config = config_of(written(dir.path(), "kc", EKS));
        let mut integrations = Integrations::in_folder(dir.path(), Default::default());
        integrations
            .add_account(
                "aws",
                "n",
                &Values::from([
                    ("access_key_id".into(), "A".into()),
                    ("secret_access_key".into(), "S".into()),
                ]),
                Some("acc"),
            )
            .unwrap();
        let env = config.context_environment("c", &integrations);
        assert_eq!(
            env.get("AWS_SECRET_ACCESS_KEY").map(String::as_str),
            Some("S")
        );
        assert!(
            config
                .context_environment("other", &integrations)
                .is_empty()
        );
    }

    #[test]
    fn the_contexts_come_from_every_file_and_a_missing_one_is_skipped() {
        let dir = tempfile::tempdir().unwrap();
        let first = written(
            dir.path(),
            "a",
            "contexts:\n- {name: zeta, context: {cluster: x, user: u}}\ncurrent-context: zeta\n",
        );
        let second = written(
            dir.path(),
            "b",
            "contexts:\n- {name: Alpha, context: {cluster: x, user: u}}\n",
        );
        let config = ClusterConfig {
            kubeconfig_files: vec![
                first,
                dir.path().join("missing").to_string_lossy().into_owned(),
            ],
            integration_files: vec![second],
            ..Default::default()
        };
        assert_eq!(
            config.list_contexts().unwrap(),
            (words(&["Alpha", "zeta"]), Some("zeta".into()))
        );
    }

    #[tokio::test]
    async fn a_context_that_is_not_in_the_files_is_named_in_the_error() {
        let dir = tempfile::tempdir().unwrap();
        let config = config_of(written(dir.path(), "kc", EKS));
        let clusters = config.clusters(Arc::new(|_| None));
        let Err(error) = clusters.client("nope", false).await else {
            panic!("a context that is not there has no client");
        };
        assert_eq!(
            error.to_string(),
            "context was not found for specified context: nope"
        );
    }
}
