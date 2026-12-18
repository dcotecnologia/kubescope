//! The tests of the interface. Qt only lets widgets live on the thread that started the
//! application, and the test harness runs every test on a thread of its own, so this
//! binary has no harness: the tests run one after the other on the main thread.

use kubescope_ui::{
    FORMS, apply_palette, forms_that_open, palette_color, run_main_window, start_application,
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
    assert_eq!(run_main_window(picture.to_str().unwrap()), 0);
    assert!(std::fs::metadata(&picture).unwrap().len() > 0);
    std::fs::remove_dir_all(folder).unwrap();
}

fn every_form_opens_with_its_promoted_widgets() {
    assert_eq!(forms_that_open(), FORMS);
}

fn main() {
    start_application();
    let tests: [(&str, fn()); 3] = [
        (
            "the_palette_of_a_theme_reaches_the_application",
            the_palette_of_a_theme_reaches_the_application,
        ),
        (
            "the_main_window_draws_itself_to_a_file",
            the_main_window_draws_itself_to_a_file,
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
