//! What the computer has for talking to clusters, ported from
//! `kubescope.cluster` (`describe_kube`, `kube_problems`).
//!
//! Only names and kinds are read: no token, certificate, key or server address
//! goes into the text, since it is shown in a conversation that is kept.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use kube::config::Kubeconfig;
use serde_json::Value;

use crate::ClusterError;
use crate::login::{Runner, run_command_within};

/// Seconds `kubectl` may take to tell its version.
pub const KUBECTL_TIMEOUT: Duration = Duration::from_secs(10);

/// Something the computer lacks to reach the clusters of the kubeconfig, found
/// before the first request fails.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KubeProblem {
    /// "login_missing": a sign-in program that is not installed.
    pub kind: String,
    pub program: String,
    /// The contexts that need it.
    pub contexts: Vec<String>,
}

impl KubeProblem {
    /// What the settings keep to remember that the person dismissed it.
    pub fn key(&self) -> String {
        format!("{}:{}", self.kind, self.program)
    }
}

fn expand_user(path: &str) -> PathBuf {
    match path.strip_prefix("~/") {
        Some(rest) => std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .map_or_else(|| PathBuf::from(path), |home| Path::new(&home).join(rest)),
        None => PathBuf::from(path),
    }
}

/// The kubeconfig files: the ones set in Settings, or `KUBECONFIG`, or the
/// default one.
pub fn kubeconfig_paths(files: &[String], env: Option<&str>) -> Vec<String> {
    if !files.is_empty() {
        return files.to_vec();
    }
    let joined = env.filter(|e| !e.is_empty()).unwrap_or("~/.kube/config");
    std::env::split_paths(joined)
        .map(|p| p.to_string_lossy().into_owned())
        .collect()
}

/// The kubeconfig files merged into one document; empty when there are none.
pub fn read_kubeconfig(paths: &[String]) -> Result<Kubeconfig, ClusterError> {
    let mut merged = Kubeconfig::default();
    for path in paths {
        let path = expand_user(path);
        if !path.is_file() {
            continue;
        }
        let config =
            Kubeconfig::read_from(&path).map_err(|e| ClusterError::Kubeconfig(e.to_string()))?;
        merged = merged
            .merge(config)
            .map_err(|e| ClusterError::Kubeconfig(e.to_string()))?;
    }
    Ok(merged)
}

/// The full path of a program found on `path_var`, like `which`.
pub fn find_program_in(program: &str, path_var: &std::ffi::OsStr) -> Option<PathBuf> {
    let extensions: Vec<String> = if cfg!(windows) {
        let list = std::env::var("PATHEXT").unwrap_or_else(|_| ".EXE;.CMD;.BAT".into());
        std::iter::once(String::new())
            .chain(list.split(';').map(String::from))
            .collect()
    } else {
        vec![String::new()]
    };
    for folder in std::env::split_paths(path_var) {
        for extension in &extensions {
            let candidate = folder.join(format!("{program}{extension}"));
            if is_program(&candidate) {
                return Some(candidate);
            }
        }
    }
    None
}

fn is_program(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        path.metadata()
            .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    }
    #[cfg(not(unix))]
    {
        path.is_file()
    }
}

/// The full path of a program on the path of the system. (The Python also looks
/// in the folders the Windows installers use; that is not ported.)
pub fn find_program(program: &str) -> Option<PathBuf> {
    find_program_in(program, &std::env::var_os("PATH")?)
}

/// The sign-in programs the contexts run (the `exec` entry of their user) that
/// are not installed or not on the path. Only the name of the program is looked
/// at, never the credentials.
pub fn kube_problems_with(config: &Kubeconfig, find: &dyn Fn(&str) -> bool) -> Vec<KubeProblem> {
    let mut needed: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for entry in &config.contexts {
        let user = entry.context.as_ref().and_then(|c| c.user.as_ref());
        let command = config
            .auth_infos
            .iter()
            .find(|a| Some(&a.name) == user)
            .and_then(|a| a.auth_info.as_ref())
            .and_then(|a| a.exec.as_ref())
            .and_then(|e| e.command.as_deref())
            .unwrap_or("");
        if command.is_empty() || find(command) {
            continue;
        }
        let program = Path::new(command)
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
        needed.entry(program).or_default().push(entry.name.clone());
    }
    needed
        .into_iter()
        .map(|(program, mut contexts)| {
            contexts.sort();
            KubeProblem {
                kind: "login_missing".into(),
                program,
                contexts,
            }
        })
        .collect()
}

/// `kube_problems_with` on the real kubeconfig and the real path. A kubeconfig
/// that cannot be read says nothing here (the lists say it).
pub fn kube_problems(files: &[String]) -> Vec<KubeProblem> {
    let paths = kubeconfig_paths(files, std::env::var("KUBECONFIG").ok().as_deref());
    let Ok(config) = read_kubeconfig(&paths) else {
        return Vec::new();
    };
    kube_problems_with(&config, &|command| {
        if Path::new(command).is_absolute() {
            Path::new(command).is_file()
        } else {
            find_program(command).is_some()
        }
    })
}

/// How a context signs in, in words.
fn credentials_of(user: Option<&kube::config::AuthInfo>) -> String {
    let Some(user) = user else {
        return "no credentials of its own".into();
    };
    if let Some(exec) = &user.exec {
        let command = exec
            .command
            .as_deref()
            .filter(|c| !c.is_empty())
            .unwrap_or("?");
        let name = Path::new(command)
            .file_name()
            .map_or_else(|| command.into(), |n| n.to_string_lossy());
        format!("sign-in program {name}")
    } else if user.auth_provider.is_some() {
        "auth provider".into()
    } else if user.token.is_some() || user.token_file.is_some() {
        "token".into()
    } else if user.client_certificate.is_some() || user.client_certificate_data.is_some() {
        "client certificate".into()
    } else {
        "no credentials of its own".into()
    }
}

/// The program, the files and the contexts, in lines; see `describe_kube`.
pub async fn describe_kube_with(
    files: &[String],
    env: Option<&str>,
    kubectl: Option<PathBuf>,
    run: &Runner,
) -> String {
    let mut lines = Vec::new();
    lines.push(format!(
        "kubectl: {}",
        kubectl.as_ref().map_or_else(
            || "not found on the path".into(),
            |p| p.display().to_string()
        )
    ));
    if kubectl.is_some() {
        let version = run(vec![
            "kubectl".into(),
            "version".into(),
            "--client".into(),
            "-o".into(),
            "json".into(),
        ])
        .await
        .and_then(|out| {
            serde_json::from_str::<Value>(&out).map_err(|e| ClusterError::Request(e.to_string()))
        });
        match version {
            Ok(client) => {
                let info = client.get("clientVersion").unwrap_or(&Value::Null);
                let field = |key: &str| {
                    info.get(key)
                        .and_then(Value::as_str)
                        .unwrap_or("unknown")
                        .to_string()
                };
                lines.push(format!("kubectl version: {}", field("gitVersion")));
                lines.push(format!("kubectl platform: {}", field("platform")));
                if let Some(kustomize) = client
                    .get("kustomizeVersion")
                    .and_then(Value::as_str)
                    .filter(|k| !k.is_empty())
                {
                    lines.push(format!("kustomize: {kustomize}"));
                }
            }
            Err(error) => {
                let first = error.to_string().lines().next().unwrap_or("").to_string();
                lines.push(format!("kubectl version: could not read it ({first})"));
            }
        }
    }
    lines.push("Client of Kubernetes: kube-rs".into());
    let source = if !files.is_empty() {
        "set in Settings"
    } else if env.is_some_and(|e| !e.is_empty()) {
        "KUBECONFIG"
    } else {
        "default"
    };
    lines.push(format!("kubeconfig from: {source}"));
    let paths = kubeconfig_paths(files, env);
    for path in &paths {
        let found = if expand_user(path).is_file() {
            "found"
        } else {
            "missing"
        };
        lines.push(format!("kubeconfig file: {path} ({found})"));
    }
    let config = match read_kubeconfig(&paths) {
        Ok(config) => config,
        Err(error) => {
            lines.push(format!("kubeconfig: {error}"));
            return lines.join("\n");
        }
    };
    lines.push(format!(
        "Current context: {}",
        config
            .current_context
            .as_deref()
            .filter(|c| !c.is_empty())
            .unwrap_or("none")
    ));
    lines.push(format!(
        "Contexts: {}, clusters: {}, users: {}",
        config.contexts.len(),
        config.clusters.len(),
        config.auth_infos.len()
    ));
    for entry in &config.contexts {
        let context = entry.context.as_ref();
        let user_name = context.and_then(|c| c.user.as_ref());
        let user = config
            .auth_infos
            .iter()
            .find(|a| Some(&a.name) == user_name)
            .and_then(|a| a.auth_info.as_ref());
        let mut parts = vec![format!("  {}", entry.name)];
        // the same name is not told again
        for (label, value) in [
            ("cluster", context.map(|c| c.cluster.clone())),
            ("user", user_name.cloned()),
        ] {
            if value.as_deref() != Some(entry.name.as_str()) {
                parts.push(format!(
                    "{label} {}",
                    value.unwrap_or_else(|| "None".into())
                ));
            }
        }
        parts.push(credentials_of(user));
        parts.push(format!(
            "namespace {}",
            context
                .and_then(|c| c.namespace.as_deref())
                .filter(|n| !n.is_empty())
                .unwrap_or("default")
        ));
        lines.push(parts.join(", "));
    }
    lines.join("\n")
}

/// What the computer has for talking to clusters, in lines: kubectl and its
/// version, the kubeconfig files and what is in them.
pub async fn describe_kube(files: &[String]) -> String {
    let run: Box<Runner> = Box::new(|command| run_command_within(command, KUBECTL_TIMEOUT));
    describe_kube_with(
        files,
        std::env::var("KUBECONFIG").ok().as_deref(),
        find_program("kubectl"),
        &*run,
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    const KUBECONFIG: &str = "\
current-context: prod
clusters:
- name: prod
  cluster: {server: 'https://secret.example.com'}
contexts:
- name: prod
  context: {cluster: prod, user: prod, namespace: shop}
- name: dev
  context: {cluster: kind, user: admin}
- name: eks
  context: {cluster: eks, user: aws-user}
- name: eks2
  context: {cluster: eks, user: aws-user}
users:
- name: prod
  user: {token: SECRET-TOKEN}
- name: admin
  user: {client-certificate-data: SECRETDATA}
- name: aws-user
  user:
    exec: {apiVersion: client.authentication.k8s.io/v1beta1, command: /opt/bin/aws, args: [eks, get-token]}
";

    fn file(content: &str) -> tempfile::NamedTempFile {
        let mut file = tempfile::NamedTempFile::new().unwrap();
        file.write_all(content.as_bytes()).unwrap();
        file
    }

    fn fake_runner(answer: Result<&'static str, &'static str>) -> Box<Runner> {
        Box::new(move |_| {
            Box::pin(async move {
                answer
                    .map(String::from)
                    .map_err(|e| ClusterError::Request(e.into()))
            })
        })
    }

    #[test]
    fn the_files_come_from_settings_then_the_variable_then_the_default() {
        let set = vec!["/a".to_string()];
        assert_eq!(kubeconfig_paths(&set, Some("/b")), ["/a"]);
        assert_eq!(kubeconfig_paths(&[], Some("/b:/c")), ["/b", "/c"]);
        assert_eq!(kubeconfig_paths(&[], Some("")), ["~/.kube/config"]);
        assert_eq!(kubeconfig_paths(&[], None), ["~/.kube/config"]);
    }

    #[test]
    fn a_missing_program_is_reported_with_the_contexts_that_need_it() {
        let config = Kubeconfig::from_yaml(KUBECONFIG).unwrap();
        let problems = kube_problems_with(&config, &|_| false);
        assert_eq!(
            problems,
            [KubeProblem {
                kind: "login_missing".into(),
                program: "aws".into(),
                contexts: vec!["eks".into(), "eks2".into()]
            }]
        );
        assert_eq!(problems[0].key(), "login_missing:aws");
        assert_eq!(kube_problems_with(&config, &|_| true), []);
    }

    #[test]
    fn programs_are_found_on_the_path_only_when_they_can_run() {
        let dir = tempfile::tempdir().unwrap();
        let runnable = dir.path().join("tool");
        std::fs::write(&runnable, "#!/bin/sh\n").unwrap();
        std::fs::write(dir.path().join("plain"), "x").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&runnable, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let path = std::env::join_paths([dir.path()]).unwrap();
        assert_eq!(find_program_in("tool", &path), Some(runnable));
        #[cfg(unix)]
        assert_eq!(find_program_in("plain", &path), None);
        assert_eq!(find_program_in("absent", &path), None);
    }

    #[tokio::test]
    async fn the_description_names_things_and_never_tells_secrets() {
        let kubeconfig = file(KUBECONFIG);
        let files = vec![
            kubeconfig.path().to_string_lossy().into_owned(),
            "/nowhere/config".into(),
        ];
        let run = fake_runner(Ok(
            r#"{"clientVersion":{"gitVersion":"v1.31.0","platform":"linux/amd64"},"kustomizeVersion":"v5.4.2"}"#,
        ));
        let text = describe_kube_with(&files, None, Some("/usr/bin/kubectl".into()), &*run).await;
        for line in [
            "kubectl: /usr/bin/kubectl",
            "kubectl version: v1.31.0",
            "kubectl platform: linux/amd64",
            "kustomize: v5.4.2",
            "kubeconfig from: set in Settings",
            "(missing)",
            "Current context: prod",
            "Contexts: 4, clusters: 1, users: 3",
            "  prod, token, namespace shop",
            "  dev, cluster kind, user admin, client certificate, namespace default",
            "  eks, user aws-user, sign-in program aws, namespace default",
        ] {
            assert!(text.contains(line), "{line}\n{text}");
        }
        for secret in ["SECRET-TOKEN", "SECRETDATA", "secret.example.com"] {
            assert!(!text.contains(secret), "{secret}");
        }
    }

    #[tokio::test]
    async fn without_kubectl_or_a_readable_version_the_description_says_so() {
        let run = fake_runner(Err("boom\nsecond line"));
        let text = describe_kube_with(&["/nowhere".into()], None, None, &*run).await;
        assert!(
            text.starts_with("kubectl: not found on the path\n"),
            "{text}"
        );
        let text = describe_kube_with(&["/nowhere".into()], None, Some("/k".into()), &*run).await;
        assert!(
            text.contains("kubectl version: could not read it (boom)"),
            "{text}"
        );
        assert!(
            text.contains("Contexts: 0, clusters: 0, users: 0")
                && text.contains("Current context: none"),
            "{text}"
        );
    }

    #[tokio::test]
    async fn an_unreadable_kubeconfig_is_told_and_stops_there() {
        let broken = file("contexts: [this is: not valid");
        let files = vec![broken.path().to_string_lossy().into_owned()];
        let text = describe_kube_with(&files, None, None, &*fake_runner(Ok("{}"))).await;
        assert!(
            text.contains("kubeconfig: Could not read the kubeconfig:"),
            "{text}"
        );
        assert!(!text.contains("Contexts:"), "{text}");
    }
}
