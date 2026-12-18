//! The style sheet of the main window for the active theme: the one the form carries,
//! written with the light colors, recolored, scaled to the text size, with the small
//! images it points at drawn in the colors of the theme.

use crate::theme::{Themes, scale_stylesheet};

/// How the window asks for one of its small images: the kind, the color and the name of
/// the file; it answers with the path of the image (`/`-separated, as a style sheet wants).
pub type Icons<'a> = &'a dyn Fn(&str, &str, &str) -> String;

const DIVIDER_STYLE: &str = "
QHeaderView::section:horizontal {
    background-image: url(DIVIDER_ICON); background-repeat: no-repeat;
    background-position: right center;
}
QHeaderView::section:horizontal:last { background-image: none; }
";

/// The style sheet of the window: `template` is the one of the form.
pub fn stylesheet(themes: &Themes, template: &str, text_size: i64, icons: Icons) -> String {
    let themed = |color: &str| themes.themed(color, false);
    let sheet = scale_stylesheet(&themes.themed_stylesheet(template), text_size);
    // the longer names first: CHEVRON_LIGHT and CLOSE_ICON_HOVER contain the shorter ones
    let sheet = sheet
        .replace("SORT_UP", &icons("sort-up", &themed("#3220a0"), "sort-up"))
        .replace(
            "SORT_DOWN",
            &icons("sort-down", &themed("#3220a0"), "sort-down"),
        )
        .replace(
            "CHEVRON_LIGHT",
            &icons("chevron", &themed("#b8c7dc"), "chevron-light"),
        )
        .replace(
            "CHEVRON",
            &icons("chevron", &themed("#6b7380"), "chevron-down"),
        )
        .replace("CHECK_ICON", &icons("check", "#ffffff", "check"))
        .replace(
            "CLOSE_ICON_HOVER",
            &icons("close", &themed("#3220a0"), "close-hover"),
        )
        .replace("CLOSE_ICON", &icons("close", &themed("#6b7380"), "close"));
    let divider = icons("divider", &themed("#8a919c"), "divider");
    sheet + &DIVIDER_STYLE.replace("DIVIDER_ICON", &divider)
}

/// The badge in the footer: the name of the access, its color, whether the padlock is open
/// and the tip. Read-only is green; the write mode takes the warm color of the theme.
pub fn access_badge(
    themes: &Themes,
    write_mode: bool,
    translate: &dyn Fn(&str) -> String,
) -> (String, String, bool, String) {
    if write_mode {
        (
            translate("Write mode"),
            themes.themed("#985415", false),
            true,
            translate("WRITE MODE: Actions that change the cluster are on"),
        )
    } else {
        (
            translate("Read-only"),
            "#2f9e5b".to_string(),
            false,
            translate("SECURE ACCESS: Resources in read-only mode"),
        )
    }
}

/// How the window gives a button an icon: the button, the shape, the resting color and the
/// checked color; it says whether the button exists.
pub type SetIcon<'a> = &'a dyn Fn(&str, &str, &str, &str) -> bool;

/// The icons of the side menu and of the buttons of the main window, in the theme's colors:
/// muted at rest and the accent while the page is open; on the filled (accent) buttons
/// the icon is the on-accent color, and on the light buttons the accent.
pub fn set_icons(themes: &Themes, set: SetIcon) {
    let muted = themes.themed("#4f5966", false);
    let accent = themes.themed("#3220a0", false);
    for (button, shape) in [
        ("navOverview", "overview"),
        ("navWorkloads", "workloads"),
        ("navEvents", "events"),
        ("navNodeGroups", "nodegroups"),
        ("navNetwork", "network"),
        ("navConfig", "config"),
        ("navForwards", "forward"),
    ] {
        set(button, shape, &muted, &accent);
    }
    // the top bar is dark in every theme, so its icons are white
    let white = themes.themed("#ffffff", true);
    set("settingsButton", "gear", &white, &white);
    for (button, shape) in [
        ("minimizeButton", "minimize"),
        ("maximizeButton", "maximize"),
        ("windowCloseButton", "close"),
    ] {
        set(button, shape, "#ffffff", "#ffffff");
    }
    let sidebar = themes.themed("#4f5966", true);
    set("sidebarToggleButton", "sidebar-shown", &sidebar, &sidebar);
    // the update check has not run: the muted reload arrow
    let muted_text = themes.themed("#6b7380", true);
    set("updateButton", "update-idle", &muted_text, &muted_text);
    let on_accent = themes.themed("#ffffff", true);
    for button in [
        "workloadsRefreshButton",
        "overviewRefreshButton",
        "refreshButton",
    ] {
        set(button, "reload", &on_accent, &on_accent);
    }
    for (button, shape) in [
        ("podsButton", "pods"),
        ("detailsButton", "details"),
        ("logsButton", "document"),
    ] {
        set(button, shape, &accent, &accent);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn themes() -> Themes {
        let bundled = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../themes");
        let mut themes = Themes::new(&bundled).unwrap();
        themes.set_theme("light");
        themes
    }

    fn named(_kind: &str, _color: &str, name: &str) -> String {
        format!("/icons/{name}.png")
    }

    #[test]
    fn every_placeholder_becomes_the_path_of_an_image() {
        let template = "a { image: url(CHEVRON); } b { image: url(CHEVRON_LIGHT); } \
                        c { image: url(CLOSE_ICON); } d { image: url(CLOSE_ICON_HOVER); } \
                        e { image: url(SORT_UP); } f { image: url(SORT_DOWN); } \
                        g { image: url(CHECK_ICON); }";
        let sheet = stylesheet(&themes(), template, 100, &named);
        for name in [
            "chevron-down",
            "chevron-light",
            "close",
            "close-hover",
            "sort-up",
            "sort-down",
            "check",
        ] {
            assert!(sheet.contains(&format!("url(/icons/{name}.png)")), "{name}");
        }
        assert!(!sheet.contains("CHEVRON") && !sheet.contains("CLOSE_ICON"));
    }

    #[test]
    fn the_menu_and_the_buttons_get_their_icons() {
        let given = std::cell::RefCell::new(Vec::new());
        set_icons(&themes(), &|button, shape, _, _| {
            given
                .borrow_mut()
                .push((button.to_string(), shape.to_string()));
            true
        });
        let given = given.into_inner();
        assert!(given.contains(&("navEvents".to_string(), "events".to_string())));
        assert!(given.contains(&("refreshButton".to_string(), "reload".to_string())));
        assert!(given.contains(&("podsButton".to_string(), "pods".to_string())));
        assert_eq!(given.len(), 19);
    }

    #[test]
    fn the_badge_follows_the_write_mode() {
        let themes = themes();
        let same = |text: &str| text.to_string();
        let (text, tone, unlocked, _) = access_badge(&themes, false, &same);
        assert_eq!(
            (text.as_str(), tone.as_str(), unlocked),
            ("Read-only", "#2f9e5b", false)
        );
        let (text, _, unlocked, tip) = access_badge(&themes, true, &same);
        assert_eq!(text, "Write mode");
        assert!(unlocked);
        assert!(tip.starts_with("WRITE MODE"));
    }

    #[test]
    fn the_header_divider_is_added_at_the_end() {
        let sheet = stylesheet(&themes(), "", 100, &named);
        assert!(sheet.contains("background-image: url(/icons/divider.png)"));
    }

    #[test]
    fn the_colors_and_the_text_size_follow_the_settings() {
        let sheet = stylesheet(
            &themes(),
            "x { color: #20232a; font-size: 10px; }",
            150,
            &named,
        );
        assert!(sheet.contains("font-size: 15px"));
    }
}
