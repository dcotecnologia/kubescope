//! Turn raw cluster failures into a short title and a hint a person can act on,
//! ported from `kubescope.utils.errors`.

use regex::Regex;

use crate::redact::first_line;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ErrorInfo {
    pub title: String,
    pub hint: String,
    /// The original error text, kept for the "Show details" view.
    pub details: String,
}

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

/// Whether the cluster refused the action for lack of permission.
pub fn is_forbidden(message: &str) -> bool {
    !is_auth_error(message) && message.to_lowercase().contains("forbidden")
}

/// What the user may not do, like "list services", when the cluster names it.
pub fn forbidden_action(message: &str) -> Option<String> {
    let found = Regex::new(r#"cannot (\w+) resource "([^"]+)""#)
        .unwrap()
        .captures(message)?;
    Some(format!("{} {}", &found[1], &found[2]))
}

/// Classify a cluster error message; unknown ones keep their first line.
/// `tr` translates a text of the "Errors" context.
pub fn describe_error(message: &str, tr: &dyn Fn(&str) -> String) -> ErrorInfo {
    let details = message.trim().to_string();
    let lowered = details.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| lowered.contains(w));
    let info = |title: &str, hint: String| ErrorInfo {
        title: tr(title),
        hint,
        details: details.clone(),
    };

    if let Some(plugin) = Regex::new(r"executable (\S+) not found")
        .unwrap()
        .captures(&details)
    {
        return info(
            "Login tool not found",
            tr("Your kubeconfig runs “{tool}” to sign in, but it is not installed or not on the PATH. Install it and refresh.")
                .replace("{tool}", &plugin[1]),
        );
    }
    if has(&["context was not found", "error in configuration"]) {
        return info(
            "Context not found",
            tr("This context is not in your kubeconfig. Check ~/.kube/config."),
        );
    }
    if is_auth_error(&details) {
        return info(
            "Authentication failed",
            tr(
                "Your credentials may have expired. Sign in again (for example “aws sso login”, “gcloud auth login” or “az login”) and refresh.",
            ),
        );
    }
    if has(&["only available for amazon eks"]) {
        return info(
            "Not an Amazon EKS cluster",
            tr(
                "Node Groups, Add-ons and the AWS cards of the Overview exist only on Amazon EKS contexts.",
            ),
        );
    }
    if has(&["answered with something unexpected"]) {
        return info(
            "Unexpected answer from AWS",
            tr("Update the AWS CLI to its latest version and refresh."),
        );
    }
    if has(&["accessdenied", "not authorized to perform"]) {
        let action = Regex::new(r"to perform: ([\w:*]+)")
            .unwrap()
            .captures(&details)
            .map(|c| c[1].to_string());
        let hint = match action {
            None => tr("Your AWS identity is not allowed to read this. The wiki lists the eks: permissions KubeScope needs."),
            Some(action) if lowered.contains("service control policy") => tr(
                "Your AWS identity is not allowed to perform {action}: a service control policy of your organization denies it. Ask your AWS admin.",
            )
            .replace("{action}", &action),
            Some(action) => tr("Your AWS identity is not allowed to perform {action}. Ask your AWS admin for access.")
                .replace("{action}", &action),
        };
        return info("Access denied", hint);
    }
    if has(&["forbidden"]) {
        return info(
            "Access denied",
            tr("Your user is not allowed to read this resource."),
        );
    }
    if has(&[
        "could not connect to the endpoint url",
        "could not resolve host",
        "network is unreachable",
    ]) {
        return info(
            "No network connection",
            tr("Check your internet connection or VPN and refresh."),
        );
    }
    if has(&[
        "timed out",
        "i/o timeout",
        "connection refused",
        "no such host",
        "unable to connect",
        "deadline exceeded",
        "failed to establish a new connection",
        "name or service not known",
        "temporary failure in name resolution",
        "getaddrinfo failed",
        // what the Rust client says when it cannot reach the server
        "client error (connect)",
        "error trying to connect",
    ]) {
        return info(
            "Cluster unreachable",
            tr("Check your network or VPN and that the cluster is running."),
        );
    }
    info("Something went wrong", first_line(&details))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn describe(message: &str) -> ErrorInfo {
        describe_error(message, &|text| text.to_string())
    }

    #[test]
    fn the_failures_are_told_apart() {
        assert!(is_auth_error("Unauthorized") && is_auth_error("the Token is EXPIRED"));
        assert!(!is_auth_error("expired certificate"));
        assert!(is_forbidden("pods is Forbidden") && !is_forbidden("Forbidden: token has expired"));
        assert_eq!(
            forbidden_action(r#"User "a" cannot list resource "services" in API group"#).as_deref(),
            Some("list services")
        );
        assert_eq!(forbidden_action("nothing"), None);
    }

    #[test]
    fn each_kind_has_its_title_and_a_hint() {
        let title = |m: &str| describe(m).title;
        assert_eq!(title("executable aws not found"), "Login tool not found");
        assert!(describe("executable aws not found").hint.contains("“aws”"));
        assert_eq!(
            title("context was not found for specified context: x"),
            "Context not found"
        );
        assert_eq!(title("az login required"), "Authentication failed");
        assert_eq!(
            title(
                "auth error: auth exec command 'aws' failed with status exit status: 255: Output { status: x }"
            ),
            "Authentication failed"
        );
        assert_eq!(title("AccessDenied"), "Access denied");
        assert_eq!(title("pods is forbidden"), "Access denied");
        assert_eq!(title("Could not resolve host: x"), "No network connection");
        assert_eq!(title("dial tcp: i/o timeout"), "Cluster unreachable");
        assert_eq!(
            title("ServiceError: client error (Connect)"),
            "Cluster unreachable"
        );
        assert_eq!(title("boom"), "Something went wrong");
    }

    #[test]
    fn the_hint_names_the_action_and_the_policy() {
        let plain = describe("not authorized to perform: eks:ListClusters");
        assert!(
            plain.hint.contains("perform eks:ListClusters. Ask"),
            "{}",
            plain.hint
        );
        let policy =
            describe("not authorized to perform: eks:X because of a service control policy");
        assert!(
            policy
                .hint
                .contains("service control policy of your organization")
        );
        assert!(
            describe("AccessDenied")
                .hint
                .starts_with("Your AWS identity is not allowed to read")
        );
    }

    #[test]
    fn an_unknown_error_keeps_its_first_line_and_all_the_details() {
        let info = describe("  first\nsecond ");
        assert_eq!(
            (info.hint.as_str(), info.details.as_str()),
            ("first", "first\nsecond")
        );
        let translated = describe_error("Unauthorized", &|t| format!("[{t}]"));
        assert_eq!(translated.title, "[Authentication failed]");
    }
}
