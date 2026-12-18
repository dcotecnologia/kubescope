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
