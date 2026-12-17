//! The commands the app builds for the person's own terminal, ported from
//! `kubescope.writes` (`shell_commands`, `forward_commands`, `node_shell_*`,
//! `service_ports`, `container_ports`).
//!
//! Nothing here touches a cluster and nothing is run: it only builds text and
//! lists of arguments, so it does not need the write mode.

use std::collections::HashMap;

use serde_json::Value;

/// bash where the image has it, the plain shell where it does not
const SHELL: &str = "command -v bash >/dev/null 2>&1 && exec bash || exec sh";

/// A command line as (shell, command) pairs: one for a POSIX shell (no shell
/// name) on Linux and macOS, and on Windows one for PowerShell and one for cmd.
pub type Lines = Vec<(String, String)>;

/// A program and its arguments, with the variables it needs to read the
/// kubeconfig files the app was set to read.
pub type Run = (Vec<String>, HashMap<String, String>);

/// Quote one argument for a POSIX shell, as Python's `shlex.quote`.
pub fn quote_posix(argument: &str) -> String {
    let plain = |c: char| {
        c.is_alphanumeric()
            || matches!(c, '_' | '@' | '%' | '+' | '=' | ':' | ',' | '.' | '/' | '-')
    };
    if argument.is_empty() {
        "''".into()
    } else if argument.chars().all(plain) {
        argument.into()
    } else {
        format!("'{}'", argument.replace('\'', "'\"'\"'"))
    }
}

fn join_posix(arguments: &[String]) -> String {
    arguments
        .iter()
        .map(|a| quote_posix(a))
        .collect::<Vec<_>>()
        .join(" ")
}

/// One argument for PowerShell: as it is when plain, otherwise in single quotes,
/// where nothing expands and a quote is doubled.
pub fn quote_powershell(argument: &str) -> String {
    let safe = |c: char| {
        c.is_ascii_alphanumeric()
            || matches!(c, '_' | '.' | '/' | ':' | '=' | '@' | '%' | '+' | ',' | '-')
    };
    if !argument.is_empty() && argument.chars().all(safe) {
        argument.into()
    } else {
        format!("'{}'", argument.replace('\'', "''"))
    }
}

/// The arguments as one Windows command line, as Python's
/// `subprocess.list2cmdline`.
pub fn windows_command_line(arguments: &[String]) -> String {
    let mut result = String::new();
    for (index, argument) in arguments.iter().enumerate() {
        if index > 0 {
            result.push(' ');
        }
        let need_quote = argument.is_empty() || argument.contains(' ') || argument.contains('\t');
        if need_quote {
            result.push('"');
        }
        let mut backslashes = 0;
        for c in argument.chars() {
            match c {
                '\\' => backslashes += 1,
                '"' => {
                    result.push_str(&"\\".repeat(backslashes * 2));
                    backslashes = 0;
                    result.push_str("\\\"");
                }
                other => {
                    result.push_str(&"\\".repeat(backslashes));
                    backslashes = 0;
                    result.push(other);
                }
            }
        }
        result.push_str(&"\\".repeat(backslashes));
        if need_quote {
            result.push_str(&"\\".repeat(backslashes));
            result.push('"');
        }
    }
    result
}

/// Builds the commands for the system of the person and the kubeconfig files
/// the app was set to read.
#[derive(Debug, Clone)]
pub struct Commands {
    files: Vec<String>,
    windows: bool,
}

impl Commands {
    /// For this system, with the kubeconfig files set in Settings (none when it
    /// is the default).
    pub fn new(files: &[String]) -> Self {
        Self::for_system(files, cfg!(windows))
    }

    pub fn for_system(files: &[String], windows: bool) -> Self {
        Self {
            files: files.to_vec(),
            windows,
        }
    }

    fn separator(&self) -> &'static str {
        if self.windows { ";" } else { ":" }
    }

    /// A kubectl command as (shell, command) pairs, quoted for their system.
    /// The kubeconfig files go along when they are not the default. One file
    /// goes in `--kubeconfig`, which every shell understands. Several can only
    /// be given in the KUBECONFIG variable, which each shell sets in its own
    /// way.
    fn kubectl_lines(&self, mut arguments: Vec<String>) -> Lines {
        if let [file] = self.files.as_slice() {
            arguments.splice(1..1, ["--kubeconfig".to_string(), file.clone()]);
        }
        let paths = self.files.join(self.separator());
        let several = self.files.len() > 1;
        if !self.windows {
            let line = join_posix(&arguments);
            let line = if several {
                format!("KUBECONFIG={} {line}", quote_posix(&paths))
            } else {
                line
            };
            return vec![(String::new(), line)];
        }
        let mut powershell = arguments
            .iter()
            .map(|a| quote_powershell(a))
            .collect::<Vec<_>>()
            .join(" ");
        let mut cmd = windows_command_line(&arguments);
        if several {
            powershell = format!(
                "$env:KUBECONFIG = {}; {powershell}",
                quote_powershell(&paths)
            );
            cmd = format!("set \"KUBECONFIG={paths}\" && {cmd}");
        }
        vec![("PowerShell".into(), powershell), ("cmd".into(), cmd)]
    }

    /// The program and arguments with the variable that reads the kubeconfig
    /// files the app was set to read.
    fn kubectl_run(&self, mut arguments: Vec<String>) -> Run {
        match self.files.as_slice() {
            [] => (arguments, HashMap::new()),
            [file] => {
                arguments.splice(1..1, ["--kubeconfig".to_string(), file.clone()]);
                (arguments, HashMap::new())
            }
            several => (
                arguments,
                HashMap::from([("KUBECONFIG".to_string(), several.join(self.separator()))]),
            ),
        }
    }

    /// The complete kubectl commands that open a shell in a container, for the
    /// person to run in their own terminal. They name the context, the
    /// namespace and the container.
    pub fn shell_commands(
        &self,
        context: &str,
        namespace: &str,
        pod: &str,
        container: &str,
    ) -> Lines {
        self.kubectl_lines(shell_arguments(context, namespace, pod, container))
    }

    /// The kubectl command that opens a shell in a container, as the program and
    /// its arguments: what the app opens in a terminal when the person asks.
    pub fn shell_run(&self, context: &str, namespace: &str, pod: &str, container: &str) -> Run {
        self.kubectl_run(shell_arguments(context, namespace, pod, container))
    }

    /// The complete kubectl commands that forward a local port to a port of a
    /// Service, a Pod or a StatefulSet (named by `kind`).
    pub fn forward_commands(
        &self,
        context: &str,
        namespace: &str,
        service: &str,
        remote: u16,
        local: u16,
        kind: &str,
    ) -> Lines {
        self.kubectl_lines(forward_arguments(
            context, namespace, service, remote, local, kind,
        ))
    }

    /// The kubectl command that forwards a local port, as the program and its
    /// arguments: what the app runs when the person presses Run.
    pub fn forward_run(
        &self,
        context: &str,
        namespace: &str,
        service: &str,
        remote: u16,
        local: u16,
        kind: &str,
    ) -> Run {
        self.kubectl_run(forward_arguments(
            context, namespace, service, remote, local, kind,
        ))
    }

    /// The complete AWS CLI commands that open a shell on a node, for the person
    /// to run in their own terminal.
    pub fn node_shell_commands(&self, instance: &str, region: &str, profile: &str) -> Lines {
        let arguments = node_shell_arguments(instance, region, profile);
        if !self.windows {
            return vec![(String::new(), join_posix(&arguments))];
        }
        let powershell = arguments
            .iter()
            .map(|a| quote_powershell(a))
            .collect::<Vec<_>>()
            .join(" ");
        vec![
            ("PowerShell".into(), powershell),
            ("cmd".into(), windows_command_line(&arguments)),
        ]
    }
}

fn strings(parts: &[&str]) -> Vec<String> {
    parts.iter().map(|p| p.to_string()).collect()
}

fn shell_arguments(context: &str, namespace: &str, pod: &str, container: &str) -> Vec<String> {
    strings(&[
        "kubectl",
        "--context",
        context,
        "--namespace",
        namespace,
        "exec",
        "-it",
        pod,
        "-c",
        container,
        "--",
        "sh",
        "-c",
        SHELL,
    ])
}

fn forward_arguments(
    context: &str,
    namespace: &str,
    service: &str,
    remote: u16,
    local: u16,
    kind: &str,
) -> Vec<String> {
    let target = format!("{kind}/{service}");
    let ports = format!("{local}:{remote}");
    strings(&[
        "kubectl",
        "--context",
        context,
        "--namespace",
        namespace,
        "port-forward",
        &target,
        &ports,
    ])
}

/// The AWS CLI command that opens a shell on an EC2 instance, a node, with AWS
/// Systems Manager.
pub fn node_shell_arguments(instance: &str, region: &str, profile: &str) -> Vec<String> {
    let mut arguments = strings(&[
        "aws",
        "ssm",
        "start-session",
        "--target",
        instance,
        "--region",
        region,
    ]);
    if !profile.is_empty() {
        arguments.extend(strings(&["--profile", profile]));
    }
    arguments
}

fn is_tcp(port: &Value) -> bool {
    match port.get("protocol") {
        None | Some(Value::Null) => true,
        Some(Value::String(p)) => p.is_empty() || p == "TCP",
        Some(_) => false,
    }
}

fn label(number: i64, name: Option<&str>) -> String {
    match name {
        Some(name) if !name.is_empty() => format!("{number} ({name})"),
        _ => number.to_string(),
    }
}

/// The ports of a Service that can be forwarded, as (number, label): only TCP
/// ones, which is all `kubectl port-forward` does.
pub fn service_ports(document: &Value) -> Vec<(i64, String)> {
    document
        .pointer("/spec/ports")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|port| is_tcp(port))
        .filter_map(|port| {
            let number = port.get("port")?.as_i64()?;
            Some((
                number,
                label(number, port.get("name").and_then(Value::as_str)),
            ))
        })
        .collect()
}

fn present(value: Option<&Value>) -> Option<&Value> {
    value.filter(|v| !v.is_null() && v.as_object().is_none_or(|o| !o.is_empty()))
}

/// The TCP ports a Pod, or the Pod template of a workload, can be reached on,
/// as (number, label) without repeats: the ones its containers declare, then
/// the ones the Services that select it send to (their target port).
pub fn container_ports(document: &Value, services: &[Value]) -> Vec<(i64, String)> {
    let spec = document.get("spec").unwrap_or(&Value::Null);
    let template = spec.get("template").unwrap_or(&Value::Null);
    let pod_spec = present(template.get("spec")).unwrap_or(spec);
    let meta = present(template.get("metadata")).or_else(|| document.get("metadata"));
    let labels = meta
        .and_then(|m| m.get("labels"))
        .and_then(Value::as_object);

    let mut ports: Vec<(i64, String)> = Vec::new();
    let mut names: HashMap<String, i64> = HashMap::new();
    let add = |ports: &mut Vec<(i64, String)>, number: i64, text: String| {
        if !ports.iter().any(|(n, _)| *n == number) {
            ports.push((number, text));
        }
    };
    for container in pod_spec
        .get("containers")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        for port in container
            .get("ports")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let Some(number) = port
                .get("containerPort")
                .and_then(Value::as_i64)
                .filter(|_| is_tcp(port))
            else {
                continue;
            };
            let name = port
                .get("name")
                .and_then(Value::as_str)
                .filter(|n| !n.is_empty());
            if let Some(name) = name {
                names.insert(name.into(), number);
            }
            add(&mut ports, number, label(number, name));
        }
    }
    for service in services {
        let selector = present(service.pointer("/spec/selector")).and_then(Value::as_object);
        let Some(selector) = selector else { continue };
        if selector
            .iter()
            .any(|(key, value)| labels.and_then(|l| l.get(key)) != Some(value))
        {
            continue;
        }
        for port in service
            .pointer("/spec/ports")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            // the key counts even when it is null, as `dict.get(key, default)` does
            let target = port.get("targetPort").or_else(|| port.get("port"));
            let number = match target {
                Some(Value::String(name)) => names.get(name).copied(),
                Some(other) => other.as_i64(),
                None => None,
            };
            let Some(number) = number.filter(|_| is_tcp(port)) else {
                continue;
            };
            let via = service
                .pointer("/metadata/name")
                .and_then(Value::as_str)
                .unwrap_or("");
            add(&mut ports, number, format!("{number} (Service {via})"));
        }
    }
    ports
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn posix(files: &[&str]) -> Commands {
        Commands::for_system(
            &files.iter().map(|f| f.to_string()).collect::<Vec<_>>(),
            false,
        )
    }

    fn windows(files: &[&str]) -> Commands {
        Commands::for_system(
            &files.iter().map(|f| f.to_string()).collect::<Vec<_>>(),
            true,
        )
    }

    #[test]
    fn posix_quoting_is_the_one_of_shlex() {
        assert_eq!(quote_posix("plain-1.2/x:y=z,@%+"), "plain-1.2/x:y=z,@%+");
        assert_eq!(quote_posix(""), "''");
        assert_eq!(quote_posix("a b"), "'a b'");
        assert_eq!(quote_posix("it's"), "'it'\"'\"'s'");
        assert_eq!(quote_posix("$(rm -rf /)"), "'$(rm -rf /)'");
        assert_eq!(quote_posix("naïve"), "naïve");
    }

    #[test]
    fn powershell_quoting_doubles_the_quotes_and_leaves_plain_arguments() {
        assert_eq!(quote_powershell("kubectl"), "kubectl");
        assert_eq!(quote_powershell("a b"), "'a b'");
        assert_eq!(quote_powershell("it's"), "'it''s'");
        assert_eq!(quote_powershell(""), "''");
        assert_eq!(quote_powershell("$x"), "'$x'");
    }

    #[test]
    fn the_windows_command_line_follows_list2cmdline() {
        let line = |parts: &[&str]| {
            windows_command_line(&parts.iter().map(|p| p.to_string()).collect::<Vec<_>>())
        };
        assert_eq!(line(&["a", "b c", ""]), r#"a "b c" """#);
        assert_eq!(line(&[r#"say "hi""#]), r#""say \"hi\"""#);
        assert_eq!(line(&[r#"x\"y"#]), r#"x\\\"y"#);
        assert_eq!(line(&[r"C:\dir\ x\"]), r#""C:\dir\ x\\""#);
        assert_eq!(line(&[r"C:\dir\file"]), r"C:\dir\file");
    }

    #[test]
    fn the_shell_command_names_the_context_namespace_and_container() {
        let lines = posix(&[]).shell_commands("prod", "shop", "web-1", "app");
        assert_eq!(
            lines,
            [(
                String::new(),
                "kubectl --context prod --namespace shop exec -it web-1 -c app -- sh -c 'command -v bash >/dev/null 2>&1 && exec bash || exec sh'"
                    .to_string()
            )]
        );
    }

    #[test]
    fn one_kubeconfig_goes_in_a_flag_and_several_in_the_variable() {
        let one =
            posix(&["/home/me/my config"]).forward_commands("c", "ns", "svc", 80, 8080, "service");
        assert_eq!(
            one[0].1,
            "kubectl --kubeconfig '/home/me/my config' --context c --namespace ns port-forward service/svc 8080:80"
        );
        let several = posix(&["/a", "/b c"]).forward_commands("c", "ns", "svc", 80, 8080, "pod");
        assert_eq!(
            several[0].1,
            "KUBECONFIG='/a:/b c' kubectl --context c --namespace ns port-forward pod/svc 8080:80"
        );
        let (arguments, env) =
            posix(&["/a", "/b"]).forward_run("c", "ns", "svc", 80, 8080, "service");
        assert_eq!(arguments[0], "kubectl");
        assert_eq!(env["KUBECONFIG"], "/a:/b");
        let (arguments, env) = posix(&["/a"]).shell_run("c", "ns", "p", "x");
        assert_eq!(arguments[..3], ["kubectl", "--kubeconfig", "/a"]);
        assert!(env.is_empty());
        assert!(posix(&[]).shell_run("c", "ns", "p", "x").1.is_empty());
    }

    #[test]
    fn windows_gets_a_line_for_powershell_and_one_for_cmd() {
        let lines =
            windows(&["C:\\a", "D:\\b c"]).forward_commands("c", "ns", "svc", 80, 8080, "service");
        assert_eq!(lines[0].0, "PowerShell");
        assert_eq!(
            lines[0].1,
            "$env:KUBECONFIG = 'C:\\a;D:\\b c'; kubectl --context c --namespace ns port-forward service/svc 8080:80"
        );
        assert_eq!(lines[1].0, "cmd");
        assert_eq!(
            lines[1].1,
            "set \"KUBECONFIG=C:\\a;D:\\b c\" && kubectl --context c --namespace ns port-forward service/svc 8080:80"
        );
        let (_, env) = windows(&["C:\\a", "D:\\b"]).shell_run("c", "ns", "p", "x");
        assert_eq!(env["KUBECONFIG"], "C:\\a;D:\\b");
    }

    #[test]
    fn the_node_shell_uses_ssm_and_the_profile_when_there_is_one() {
        let lines = posix(&[]).node_shell_commands("i-0abc", "us-east-1", "dev");
        assert_eq!(
            lines[0].1,
            "aws ssm start-session --target i-0abc --region us-east-1 --profile dev"
        );
        assert_eq!(
            node_shell_arguments("i-1", "sa-east-1", ""),
            [
                "aws",
                "ssm",
                "start-session",
                "--target",
                "i-1",
                "--region",
                "sa-east-1"
            ]
        );
        let windows_lines = windows(&[]).node_shell_commands("i-1", "r", "my profile");
        assert_eq!(
            windows_lines[0].1,
            "aws ssm start-session --target i-1 --region r --profile 'my profile'"
        );
        assert_eq!(
            windows_lines[1].1,
            "aws ssm start-session --target i-1 --region r --profile \"my profile\""
        );
    }

    #[test]
    fn only_tcp_ports_of_a_service_can_be_forwarded() {
        let service = json!({"spec": {"ports": [
            {"port": 80, "name": "http"}, {"port": 53, "protocol": "UDP"}, {"port": 443, "protocol": "TCP"}, {"port": "x"}, {"name": "none"}]}});
        assert_eq!(
            service_ports(&service),
            [(80, "80 (http)".to_string()), (443, "443".to_string())]
        );
        assert_eq!(service_ports(&json!({})), []);
    }

    #[test]
    fn the_ports_of_a_pod_are_its_own_then_the_ones_a_service_sends_to() {
        let pod = json!({"metadata": {"labels": {"app": "web"}}, "spec": {"containers": [
            {"ports": [{"containerPort": 8080, "name": "http"}, {"containerPort": 9090, "protocol": "UDP"}]},
            {"ports": [{"containerPort": 9000}]}]}});
        let services = vec![
            json!({"metadata": {"name": "web"}, "spec": {"selector": {"app": "web"}, "ports": [
                {"port": 80, "targetPort": "http"}, {"port": 8080, "targetPort": 8080}, {"port": 81, "targetPort": 8081}, {"port": 82, "targetPort": "missing"}, {"port": 9091}]}}),
            json!({"metadata": {"name": "other"}, "spec": {"selector": {"app": "db"}, "ports": [{"port": 5432}]}}),
            json!({"metadata": {"name": "all"}, "spec": {"selector": {}, "ports": [{"port": 1}]}}),
        ];
        assert_eq!(
            container_ports(&pod, &services),
            [
                (8080, "8080 (http)".to_string()),
                (9000, "9000".to_string()),
                (8081, "8081 (Service web)".to_string()),
                (9091, "9091 (Service web)".to_string()),
            ]
        );
    }

    #[test]
    fn the_ports_of_a_workload_come_from_its_pod_template() {
        let deployment = json!({"metadata": {"labels": {"app": "ignored"}}, "spec": {"template": {
            "metadata": {"labels": {"app": "web"}}, "spec": {"containers": [{"ports": [{"containerPort": 3000}]}]}}}});
        let service = json!({"metadata": {"name": "web"}, "spec": {"selector": {"app": "web"}, "ports": [{"port": 80, "targetPort": 3001}]}});
        assert_eq!(
            container_ports(&deployment, &[service]),
            [
                (3000, "3000".to_string()),
                (3001, "3001 (Service web)".to_string())
            ]
        );
    }
}
