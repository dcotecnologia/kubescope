//! The tests of the interface. Qt only lets widgets live on the thread that started the
//! application, and the test harness runs every test on a thread of its own, so this
//! binary has no harness: the tests run one after the other on the main thread.

use kubescope_ui::{
    FORMS, MainWindow, apply_palette, forms_that_open, palette_color, start_application, write_icon,
};

fn the_palette_of_a_theme_reaches_the_application() {
    apply_palette(
        &[("Window", "#101820".into()), ("Text", "#fafafa".into())],
        "#777777",
    );
    assert_eq!(palette_color("Window", false), "#101820");
    assert_eq!(palette_color("Text", false), "#fafafa");
    assert_eq!(palette_color("Text", true), "#777777");
}

fn the_main_window_draws_itself_to_a_file() {
    let folder = std::env::temp_dir().join(format!("kubescope-ui-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let picture = folder.join("window.png");
    assert_eq!(MainWindow::new().run(picture.to_str().unwrap()), 0);
    assert!(std::fs::metadata(&picture).unwrap().len() > 0);
    std::fs::remove_dir_all(folder).unwrap();
}

fn the_icons_of_the_style_sheet_are_drawn() {
    let folder = std::env::temp_dir().join(format!("kubescope-icons-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    for kind in [
        "chevron",
        "sort-up",
        "sort-down",
        "close",
        "check",
        "divider",
    ] {
        let path = folder.join(format!("{kind}.png"));
        assert!(write_icon(kind, "#3220a0", &path), "{kind}");
        assert!(std::fs::metadata(&path).unwrap().len() > 0);
    }
    assert!(!write_icon("unknown", "#000000", &folder.join("x.png")));
    std::fs::remove_dir_all(folder).unwrap();
}

fn the_buttons_of_the_window_take_their_icons() {
    let window = MainWindow::new();
    assert!(window.set_icon("navOverview", "overview", "#4f5966", "#3220a0"));
    assert!(!window.set_icon("noSuchButton", "overview", "#4f5966", "#3220a0"));
}

fn the_side_menu_opens_pages_and_folds_sections() {
    let window = MainWindow::new();
    assert_eq!(window.wire_navigation(), 27 + 4 + 3);
    assert_eq!(window.current_page(), 0);
    assert!(window.click("navForwards"));
    assert_eq!(window.current_page(), 5);
    assert!(window.click("navPods"));
    assert_eq!(window.current_page(), 1);
    assert!(window.click("settingsButton"));
    assert_eq!(window.current_page(), 2);
    assert!(window.click("navOverview"));
    assert_eq!(window.current_page(), 0);
    assert!(window.click("navWorkloads"));
    assert_eq!(window.current_page(), 0, "a section only folds");
}

fn every_form_opens_with_its_promoted_widgets() {
    assert_eq!(forms_that_open(), FORMS);
}

fn main() {
    start_application();
    let tests: [(&str, fn()); 6] = [
        (
            "the_palette_of_a_theme_reaches_the_application",
            the_palette_of_a_theme_reaches_the_application,
        ),
        (
            "the_main_window_draws_itself_to_a_file",
            the_main_window_draws_itself_to_a_file,
        ),
        (
            "the_icons_of_the_style_sheet_are_drawn",
            the_icons_of_the_style_sheet_are_drawn,
        ),
        (
            "the_buttons_of_the_window_take_their_icons",
            the_buttons_of_the_window_take_their_icons,
        ),
        (
            "the_side_menu_opens_pages_and_folds_sections",
            the_side_menu_opens_pages_and_folds_sections,
        ),
        (
            "every_form_opens_with_its_promoted_widgets",
            every_form_opens_with_its_promoted_widgets,
        ),
    ];
    for (name, test) in tests {
        test();
        println!("test {name} ... ok");
    }
}
