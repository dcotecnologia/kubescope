//! Sign-in detection and the command that signs in, ported from
//! `kubescope.cluster` (`login_action`, `check_login`) and
//! `kubescope.utils.errors.is_auth_error`.
//!
//! Not ported yet: the commands the person set in Settings and the accounts of
//! the integrations, which need the settings layer.

use std::future::Future;
use std::path::Path;
use std::pin::Pin;
use std::time::Duration;

use kube::config::{ExecConfig, Kubeconfig};

use crate::ClusterError;
use crate::client::Clusters;

/// Seconds an AWS CLI call may take.
pub const AWS_TIMEOUT: Duration = Duration::from_secs(30);

const AUTH_WORDS: [&str; 17] = [
    "unauthorized",
    "you must be logged in",
    "token has expired",
    "sso session",
    "error loading sso token",
    "unable to locate credentials",
    "invalidclienttokenid",
    "security token included in the request",
    "signaturedoesnotmatch",
    "expiredtoken",
    "gcloud auth login",
    "reauthentication",
    "invalid_grant",
    "could not automatically determine credentials",
    "aadsts",
    "az login",
    "interactive authentication is needed",
];

/// Whether the failure means the user has to sign in again.
pub fn is_auth_error(message: &str) -> bool {
    let lowered = message.to_lowercase();
    AUTH_WORDS.iter().any(|word| lowered.contains(word))
        // the sign-in program of the kubeconfig (`aws eks get-token`...) ran and failed
        || (lowered.contains("auth exec command") && lowered.contains("failed with status"))
        || (lowered.contains("expired")
            && (lowered.contains("credential") || lowered.contains("token")))
}

/// How to sign in to a context's cloud account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoginAction {
    pub command: Vec<String>,
    pub profile: Option<String>,
    /// Access keys are typed in a terminal; SSO uses the browser.
    pub interactive: bool,
    pub provider: String,
}

impl LoginAction {
    fn new(command: &[&str], profile: Option<String>, interactive: bool, provider: &str) -> Self {
        Self {
            command: command.iter().map(|s| s.to_string()).collect(),
            profile,
            interactive,
            provider: provider.into(),
        }
    }
}

/// Runs a program and returns its output; replaceable in tests.
pub type Runner = dyn Fn(Vec<String>) -> Pin<Box<dyn Future<Output = Result<String, ClusterError>> + Send>>
    + Send
    + Sync;

/// Runs a real program, with `AWS_TIMEOUT`.
pub fn run_command(
    command: Vec<String>,
) -> Pin<Box<dyn Future<Output = Result<String, ClusterError>> + Send>> {
    run_command_within(command, AWS_TIMEOUT)
}

/// Runs a real program and waits for it at most `timeout`.
pub fn run_command_within(
    command: Vec<String>,
    timeout: Duration,
) -> Pin<Box<dyn Future<Output = Result<String, ClusterError>> + Send>> {
    Box::pin(async move {
        let Some((program, arguments)) = command.split_first() else {
            return Err(ClusterError::Request("no command".into()));
        };
        let run = tokio::process::Command::new(program)
            .args(arguments)
            .kill_on_drop(true)
            .output();
        let output = match tokio::time::timeout(timeout, run).await {
            Err(_) => return Err(ClusterError::Request(format!("{program} timed out"))),
            Ok(Err(error)) => {
                return Err(ClusterError::Request(format!(
                    "Could not start {program}: {error}"
                )));
            }
            Ok(Ok(output)) => output,
        };
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
            let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
            let detail = if stderr.is_empty() { stdout } else { stderr };
            return Err(ClusterError::Request(if detail.is_empty() {
                format!(
                    "{program} exited with {}",
                    output.status.code().unwrap_or(-1)
                )
            } else {
                detail
            }));
        }
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    })
}

/// The sign-in program (the `exec` entry) of the context's user. Only that
/// entry is read; the credentials are not touched.
pub fn sign_in_program(config: &Kubeconfig, context: &str) -> Option<ExecConfig> {
    let user = config
        .contexts
        .iter()
        .find(|c| c.name == context)
        .and_then(|c| c.context.as_ref())
        .and_then(|c| c.user.clone());
    config
        .auth_infos
        .iter()
        .find(|a| Some(&a.name) == user.as_ref())
        .and_then(|a| a.auth_info.as_ref())
        .and_then(|a| a.exec.clone())
}

fn program_name(exec: Option<&ExecConfig>) -> String {
    Path::new(exec.and_then(|e| e.command.as_deref()).unwrap_or(""))
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// The value after a command-line flag, if the flag is there.
pub fn flag(arguments: &[String], name: &str) -> Option<String> {
    arguments
        .windows(2)
        .find(|pair| pair[0] == name)
        .map(|pair| pair[1].clone())
}

/// Whether the context signs in through the AWS CLI, and with which profile.
pub fn aws_profile(exec: Option<&ExecConfig>) -> (bool, Option<String>) {
    if program_name(exec) != "aws" {
        return (false, None);
    }
    let exec = exec.expect("an aws program has an exec entry");
    let mut profile = flag(exec.args.as_deref().unwrap_or(&[]), "--profile");
    for variable in exec.env.iter().flatten() {
        if variable.get("name").map(String::as_str) == Some("AWS_PROFILE") && profile.is_none() {
            profile = variable.get("value").cloned();
        }
    }
    (true, profile)
}

fn profile_arguments(profile: &Option<String>) -> Vec<String> {
    profile
        .iter()
        .flat_map(|p| ["--profile".to_string(), p.clone()])
        .collect()
}

/// SSO profiles sign in through the browser; the others use access keys.
async fn is_sso_profile(profile: &Option<String>, run: &Runner) -> bool {
    for key in ["sso_session", "sso_start_url"] {
        let mut command = vec![
            "aws".to_string(),
            "configure".into(),
            "get".into(),
            key.into(),
        ];
        command.extend(profile_arguments(profile));
        if let Ok(value) = run(command).await
            && !value.trim().is_empty()
        {
            return true;
        }
    }
    false
}

/// The sign-in for a context: `aws sso login` for an AWS SSO profile, `aws
/// configure` in a terminal for an access-key profile, `gcloud auth login` for
/// Google Cloud and `az login` for Azure. Other tools return `None`.
pub async fn login_action(exec: Option<&ExecConfig>, run: &Runner) -> Option<LoginAction> {
    let (uses_aws, profile) = aws_profile(exec);
    if !uses_aws {
        return match program_name(exec).as_str() {
            "gke-gcloud-auth-plugin" | "gcloud" => Some(LoginAction::new(
                &["gcloud", "auth", "login"],
                None,
                false,
                "Google Cloud",
            )),
            "kubelogin" | "az" => Some(LoginAction::new(&["az", "login"], None, false, "Azure")),
            _ => None,
        };
    }
    let mut command = vec!["aws".to_string()];
    if is_sso_profile(&profile, run).await {
        command.extend(["sso".to_string(), "login".into()]);
        command.extend(profile_arguments(&profile));
        return Some(LoginAction {
            command,
            profile,
            interactive: false,
            provider: "AWS".into(),
        });
    }
    command.push("configure".into());
    command.extend(profile_arguments(&profile));
    Some(LoginAction {
        command,
        profile,
        interactive: true,
        provider: "AWS".into(),
    })
}

/// Sign in on the terminal the app was started from: the program keeps the
/// terminal, so its prompts, links and codes are seen and answered there, and the
/// app never reads what is typed. The clients are forgotten so that the next
/// request picks up the new credentials.
pub async fn run_login_here(clusters: &Clusters, action: &LoginAction) -> Result<(), ClusterError> {
    let Some((program, arguments)) = action.command.split_first() else {
        return Err(ClusterError::SignInFailed("no command".into()));
    };
    let program_path = crate::kubeconfig::find_program(program).map_or_else(
        || program.clone(),
        |path| path.to_string_lossy().into_owned(),
    );
    let status = tokio::process::Command::new(program_path)
        .args(arguments)
        .status()
        .await
        .map_err(|error| {
            ClusterError::SignInFailed(format!("Could not start {program}: {error}"))
        })?;
    if !status.success() {
        let code = status.code().unwrap_or(-1);
        return Err(ClusterError::SignInFailed(format!(
            "{program} exited with {code}"
        )));
    }
    clusters.forget_clients().await;
    Ok(())
}

/// The failure of a sign-in program, worded for the person.
pub fn sign_in_failure(message: &str, program: &str) -> String {
    let lowered = message.to_lowercase();
    if !program.is_empty()
        && (lowered.contains("no such file or directory")
            || lowered.contains("is not recognized")
            || lowered.contains("program not found"))
    {
        return format!("exec: executable {program} not found");
    }
    message.to_string()
}

/// Whether the context needs a sign-in, and how to do it.
///
/// The cluster request catches an expired SSO session. Rotated or revoked
/// access keys only fail at the cluster because `aws eks get-token` signs
/// locally, so AWS contexts are also checked with STS. Other failures (an
/// unreachable cluster, denied access) are not a login problem and report as
/// signed in.
pub async fn check_login(
    clusters: &Clusters,
    config: &Kubeconfig,
    context: &str,
    run: &Runner,
) -> (bool, Option<LoginAction>) {
    let exec = sign_in_program(config, context);
    let exec = exec.as_ref();
    let mut failure: Option<ClusterError> = clusters.fetch(context, "/version", &[]).await.err();
    if failure.is_none() && aws_profile(exec).0 {
        let (_, profile) = aws_profile(exec);
        let mut command = vec![
            "aws".to_string(),
            "sts".into(),
            "get-caller-identity".into(),
        ];
        command.extend(profile_arguments(&profile));
        failure = run(command).await.err();
    }
    match failure {
        Some(error) if is_auth_error(&error.to_string()) => (true, login_action(exec, run).await),
        Some(_) | None => (false, None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(yaml: &str) -> Kubeconfig {
        Kubeconfig::from_yaml(yaml).unwrap()
    }

    fn eks(extra: &str) -> Kubeconfig {
        config(&format!(
            "contexts:\n- name: c\n  context: {{cluster: x, user: u}}\nusers:\n- name: u\n  user:\n    exec:\n      apiVersion: client.authentication.k8s.io/v1beta1\n      command: /usr/bin/aws\n      args: [eks, get-token, --cluster-name, prod, --region, us-east-1{extra}]\n"
        ))
    }

    fn runner(answers: &'static [(&'static str, &'static str)]) -> Box<Runner> {
        Box::new(move |command: Vec<String>| {
            let line = command.join(" ");
            Box::pin(async move {
                answers
                    .iter()
                    .find(|(prefix, _)| line.starts_with(prefix))
                    .map(|(_, out)| Ok(out.to_string()))
                    .unwrap_or_else(|| Err(ClusterError::Request("not found".into())))
            })
        })
    }

    #[test]
    fn auth_errors_are_recognised() {
        assert!(is_auth_error("Unauthorized"));
        assert!(is_auth_error("Error loading SSO Token: expired"));
        assert!(is_auth_error("the credentials have expired"));
        assert!(!is_auth_error("connection refused"));
        assert!(!is_auth_error("pods is forbidden"));
    }

    #[test]
    fn flag_reads_the_value_after_it() {
        let args: Vec<String> = ["a", "--profile", "dev"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert_eq!(flag(&args, "--profile"), Some("dev".into()));
        assert_eq!(flag(&args, "--region"), None);
        assert_eq!(flag(&["--profile".to_string()], "--profile"), None);
    }

    #[test]
    fn aws_profile_comes_from_flag_or_env() {
        let c = eks(", --profile, dev");
        assert_eq!(
            aws_profile(sign_in_program(&c, "c").as_ref()),
            (true, Some("dev".into()))
        );
        assert_eq!(
            aws_profile(sign_in_program(&eks(""), "c").as_ref()),
            (true, None)
        );
        let other = config(
            "contexts:\n- name: c\n  context: {cluster: x, user: u}\nusers:\n- name: u\n  user:\n    exec: {apiVersion: v1, command: gke-gcloud-auth-plugin}\n",
        );
        assert_eq!(
            aws_profile(sign_in_program(&other, "c").as_ref()),
            (false, None)
        );
    }

    #[tokio::test]
    async fn sso_profile_signs_in_with_the_browser() {
        let exec = sign_in_program(&eks(", --profile, dev"), "c");
        let run = runner(&[("aws configure get sso_session", "my-sso\n")]);
        let action = login_action(exec.as_ref(), &*run).await.unwrap();
        assert_eq!(action.command, ["aws", "sso", "login", "--profile", "dev"]);
        assert!(!action.interactive);
    }

    #[tokio::test]
    async fn access_key_profile_asks_in_a_terminal() {
        let exec = sign_in_program(&eks(", --profile, dev"), "c");
        let action = login_action(exec.as_ref(), &*runner(&[])).await.unwrap();
        assert_eq!(action.command, ["aws", "configure", "--profile", "dev"]);
        assert!(action.interactive);
    }

    #[tokio::test]
    async fn other_clouds_and_unknown_tools() {
        let gke = config(
            "contexts:\n- name: c\n  context: {cluster: x, user: u}\nusers:\n- name: u\n  user:\n    exec: {apiVersion: v1, command: gke-gcloud-auth-plugin}\n",
        );
        let action = login_action(sign_in_program(&gke, "c").as_ref(), &*runner(&[]))
            .await
            .unwrap();
        assert_eq!(
            (action.command, action.provider),
            (
                vec!["gcloud".into(), "auth".into(), "login".into()],
                "Google Cloud".into()
            )
        );
        let none = config(
            "contexts:\n- name: c\n  context: {cluster: x, user: u}\nusers:\n- name: u\n  user:\n    exec: {apiVersion: v1, command: custom}\n",
        );
        assert_eq!(
            login_action(sign_in_program(&none, "c").as_ref(), &*runner(&[])).await,
            None
        );
    }

    #[test]
    fn missing_program_is_named() {
        assert_eq!(
            sign_in_failure("No such file or directory (os error 2)", "aws"),
            "exec: executable aws not found"
        );
        assert_eq!(sign_in_failure("boom", "aws"), "boom");
    }

    async fn checked(code: u16, body: &'static str, aws: bool) -> (bool, Option<LoginAction>) {
        use crate::client::tests::{clusters, server};
        use std::sync::Arc;
        use std::sync::atomic::AtomicUsize;
        let (url, _) = server(vec![(code, body)]).await;
        let c = clusters(url, Arc::new(AtomicUsize::new(0)));
        let kubeconfig = if aws {
            eks(", --profile, dev")
        } else {
            config(
                "contexts:\n- name: c\n  context: {cluster: x, user: u}\nusers:\n- name: u\n  user:\n    exec: {apiVersion: v1, command: gke-gcloud-auth-plugin}\n",
            )
        };
        check_login(&c, &kubeconfig, "c", &*runner(&[])).await
    }

    const UNAUTHORIZED: &str = r#"{"kind":"Status","status":"Failure","code":401,"reason":"Unauthorized","message":"Unauthorized"}"#;
    const FORBIDDEN: &str = r#"{"kind":"Status","status":"Failure","code":403,"reason":"Forbidden","message":"pods is forbidden"}"#;

    #[tokio::test]
    async fn a_refused_token_needs_a_sign_in() {
        let (needed, action) = checked(401, UNAUTHORIZED, false).await;
        assert!(needed);
        assert_eq!(action.unwrap().provider, "Google Cloud");
    }

    #[tokio::test]
    async fn denied_access_is_not_a_login_problem() {
        assert_eq!(checked(403, FORBIDDEN, false).await, (false, None));
    }

    #[tokio::test]
    async fn revoked_aws_keys_are_caught_by_sts() {
        // the cluster answers, but the runner has no answer for sts: it fails
        // with "not found", which is not an auth error, so no sign-in is asked
        assert_eq!(checked(200, "{}", true).await, (false, None));
    }

    #[tokio::test]
    async fn aws_sts_auth_failure_needs_a_sign_in() {
        use crate::client::tests::{clusters, server};
        use std::sync::Arc;
        use std::sync::atomic::AtomicUsize;
        let (url, _) = server(vec![(200, "{}")]).await;
        let c = clusters(url, Arc::new(AtomicUsize::new(0)));
        let run: Box<Runner> = Box::new(|command: Vec<String>| {
            Box::pin(async move {
                if command.get(1).map(String::as_str) == Some("sts") {
                    Err(ClusterError::Request("InvalidClientTokenId".into()))
                } else {
                    Ok(String::new())
                }
            })
        });
        let (needed, action) = check_login(&c, &eks(", --profile, dev"), "c", &*run).await;
        assert!(needed);
        assert_eq!(
            action.unwrap().command,
            ["aws", "configure", "--profile", "dev"]
        );
    }
}
