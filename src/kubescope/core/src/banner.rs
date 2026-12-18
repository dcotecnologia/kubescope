//! The red banner at the top of the window: the line that says what went wrong.

use crate::errors::{describe_error, forbidden_action, is_forbidden};

/// The line of the banner for an error of the cluster, the AWS CLI or kubectl: what the
/// person may not do when it is a permission, else the title and the hint of the error.
/// `tr` translates a text of the "Errors" context.
pub fn banner_text(message: &str, tr: &dyn Fn(&str) -> String) -> String {
    if is_forbidden(message) {
        return match forbidden_action(message) {
            Some(action) => {
                tr("Your user is not allowed to {action}. Ask your cluster admin for access.")
                    .replace("{action}", &action)
            }
            None => tr("Your user is not allowed to do this. Ask your cluster admin for access."),
        };
    }
    let info = describe_error(message, tr);
    if info.hint.is_empty() {
        info.title
    } else {
        format!("{}. {}", info.title, info.hint)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn same(text: &str) -> String {
        text.to_string()
    }

    #[test]
    fn an_unreachable_cluster_says_what_to_check() {
        assert_eq!(
            banner_text("dial tcp: i/o timeout", &same),
            "Cluster unreachable. Check your network or VPN and that the cluster is running."
        );
    }

    #[test]
    fn a_permission_names_what_is_not_allowed() {
        let text = banner_text(
            "pods is forbidden: User \"x\" cannot list resource \"pods\" in API group \"\" at the cluster scope",
            &same,
        );
        assert!(text.starts_with("Your user is not allowed to"), "{text}");
    }

    #[test]
    fn an_unknown_error_keeps_its_first_line() {
        assert_eq!(
            banner_text("boom\nmore", &same),
            "Something went wrong. boom"
        );
    }
}
