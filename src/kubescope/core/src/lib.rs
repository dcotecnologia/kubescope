//! Kubernetes core of kubescope, ported from `kubescope.cluster`.

pub mod about;

pub mod app;
pub mod archive;
pub mod banner;
pub mod changelog;
pub mod cli;
pub mod cli_cluster;
pub mod client;
pub mod cluster_info;
pub mod commands;
pub mod config;
pub mod crashreport;
pub mod diagnostics;
pub mod errors;
pub mod forwards;
pub mod forwards_page;
pub mod highlight;
pub mod host;
pub mod i18n;
pub mod ini;
pub mod integrations;
pub mod kubeconfig;
pub mod list_page;
pub mod loader;
pub mod login;
pub mod logs;
pub mod manifest;
pub mod notices;
pub mod overview;
pub mod overview_page;
pub mod overview_view;
pub mod page_titles;
pub mod paths;
pub mod pods;
pub(crate) mod pyish;
pub mod settings_page;
pub mod sign_in_page;
pub use kubescope_sdk::ansi;
pub use kubescope_sdk::quantity;
pub use kubescope_sdk::redact;
pub mod replacement;
pub mod resources;
pub mod rows;
pub mod search;
pub mod settings;
pub mod shortcuts;
pub mod store;
pub mod theme;
pub mod updates;
pub mod window_style;
pub mod writes;

use kube::config::Kubeconfig;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ClusterError {
    #[error("Could not read the kubeconfig: {0}")]
    Kubeconfig(String),
    /// The sign-in program of the kubeconfig failed; not retried at once.
    #[error("{0}")]
    SignInFailed(String),
    /// The cluster refused or could not answer; carries its own message.
    #[error("{0}")]
    Request(String),
    /// A change was asked for while the write mode is off: nothing was sent.
    #[error("The write mode is off; turn it on in Settings to change a cluster")]
    WriteModeOff,
    /// The call itself is wrong (a kind that cannot be written, a number out of
    /// range): nothing was sent.
    #[error("{0}")]
    Invalid(String),
}

/// Sort key matching Python's `(name.casefold(), name)`.
fn sort_key(name: &str) -> (String, String) {
    (name.to_lowercase(), name.to_string())
}

/// Context names of a kubeconfig, sorted, and the current one if it exists.
pub fn contexts_of(config: &Kubeconfig) -> (Vec<String>, Option<String>) {
    let mut names: Vec<String> = config
        .contexts
        .iter()
        .map(|c| c.name.clone())
        .filter(|n| !n.is_empty())
        .collect();
    names.sort_by_key(|n| sort_key(n));
    let current = config.current_context.clone().filter(|c| names.contains(c));
    (names, current)
}

/// Reads the merged kubeconfig (`KUBECONFIG` or `~/.kube/config`).
pub fn list_contexts() -> Result<(Vec<String>, Option<String>), ClusterError> {
    let config = Kubeconfig::read().map_err(|e| ClusterError::Kubeconfig(e.to_string()))?;
    Ok(contexts_of(&config))
}

/// API path of a resource type or one object; names are percent-encoded.
pub fn resource_path(
    api_path: &str,
    resource: &str,
    namespace: Option<&str>,
    name: Option<&str>,
) -> String {
    let mut parts = vec![api_path.to_string()];
    if let Some(ns) = namespace.filter(|n| !n.is_empty()) {
        parts.push("namespaces".into());
        parts.push(encode(ns));
    }
    parts.push(resource.into());
    if let Some(n) = name.filter(|n| !n.is_empty()) {
        parts.push(encode(n));
    }
    parts.join("/")
}

pub(crate) fn encode(text: &str) -> String {
    text.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(yaml: &str) -> Kubeconfig {
        Kubeconfig::from_yaml(yaml).unwrap()
    }

    #[test]
    fn contexts_are_sorted_casefolded_and_current_kept() {
        let c = config(
            "contexts:\n- name: b\n  context: {cluster: x, user: y}\n- name: A\n  context: {cluster: x, user: y}\ncurrent-context: b\n",
        );
        assert_eq!(
            contexts_of(&c),
            (vec!["A".into(), "b".into()], Some("b".into()))
        );
    }

    #[test]
    fn unknown_current_context_is_dropped() {
        let c = config(
            "contexts:\n- name: a\n  context: {cluster: x, user: y}\ncurrent-context: gone\n",
        );
        assert_eq!(contexts_of(&c).1, None);
    }

    #[test]
    fn resource_path_encodes_names() {
        assert_eq!(
            resource_path("/api/v1", "pods", Some("ns"), Some("a/b")),
            "/api/v1/namespaces/ns/pods/a%2Fb"
        );
        assert_eq!(
            resource_path("/api/v1", "nodes", None, None),
            "/api/v1/nodes"
        );
    }
}
