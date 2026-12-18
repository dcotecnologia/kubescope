//! The Sign in button of the top bar, and what the footer says while a context needs one.
//! Ported from `_show_login` of the old window.

use crate::login::LoginAction;

/// What the page needs from the window.
pub trait View {
    fn set_text(&self, name: &str, text: &str) -> bool;
    fn set_visible(&self, name: &str, visible: bool) -> bool;
}

impl View for kubescope_ui::MainWindow {
    fn set_text(&self, name: &str, text: &str) -> bool {
        kubescope_ui::MainWindow::set_text(self, name, text)
    }

    fn set_visible(&self, name: &str, visible: bool) -> bool {
        kubescope_ui::MainWindow::set_visible(self, name, visible)
    }
}

/// The text of the button and the line of the footer for a sign-in that is needed.
pub fn texts(action: &LoginAction, tr: &dyn Fn(&str) -> String) -> (String, String) {
    let provider = action.provider.as_str();
    let profile = action
        .profile
        .clone()
        .or_else(|| (provider == "AWS").then(|| "default".to_string()));
    if action.interactive {
        let profile = profile.unwrap_or_default();
        return (
            tr("Configure AWS credentials ({profile})").replace("{profile}", &profile),
            tr("AWS credentials for profile {profile} are missing or invalid")
                .replace("{profile}", &profile),
        );
    }
    match profile {
        None => (
            tr("Sign in"),
            tr("Not signed in to {provider}").replace("{provider}", provider),
        ),
        Some(profile) => (
            tr("Sign in"),
            tr("Not signed in to {provider} (profile {profile})")
                .replace("{provider}", provider)
                .replace("{profile}", &profile),
        ),
    }
}

/// Shows the button and says in the footer why.
pub fn show(view: &dyn View, action: &LoginAction, tr: &dyn Fn(&str) -> String) {
    let (button, status) = texts(action, tr);
    view.set_text("loginButton", &button);
    view.set_text("statusLabel", &status);
    view.set_visible("loginButton", true);
}

/// Takes the button away.
pub fn hide(view: &dyn View) {
    view.set_visible("loginButton", false);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn same(text: &str) -> String {
        text.to_string()
    }

    fn action(provider: &str, profile: Option<&str>, interactive: bool) -> LoginAction {
        LoginAction {
            command: vec![],
            profile: profile.map(str::to_string),
            interactive,
            provider: provider.into(),
        }
    }

    #[test]
    fn an_sso_profile_says_which_profile() {
        let (button, status) = texts(&action("AWS", Some("work"), false), &same);
        assert_eq!(button, "Sign in");
        assert_eq!(status, "Not signed in to AWS (profile work)");
    }

    #[test]
    fn aws_without_a_profile_uses_the_default_one() {
        let (_, status) = texts(&action("AWS", None, false), &same);
        assert_eq!(status, "Not signed in to AWS (profile default)");
    }

    #[test]
    fn other_clouds_name_only_the_provider() {
        let (button, status) = texts(&action("Azure", None, false), &same);
        assert_eq!((&*button, &*status), ("Sign in", "Not signed in to Azure"));
    }

    #[test]
    fn access_keys_are_configured_in_a_terminal() {
        let (button, status) = texts(&action("AWS", Some("dev"), true), &same);
        assert_eq!(button, "Configure AWS credentials (dev)");
        assert_eq!(
            status,
            "AWS credentials for profile dev are missing or invalid"
        );
    }
}
