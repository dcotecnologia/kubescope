//! The Qt Widgets interface of Kubescope Next.
//!
//! The windows are the `.ui` files of the project, turned into C++ by `uic` at build time,
//! so the look stays the one the Python application had. Behavior is written in Rust and
//! reaches the widgets through cxx-qt.

use cxx_qt_lib as _;

#[cxx_qt::bridge]
mod ffi {
    unsafe extern "C++" {
        include!("kubescope/pages.h");

        fn kubescope_ui_forms_that_open() -> i32;
        fn kubescope_ui_application();
        fn kubescope_ui_run_main_window(picture: &str) -> i32;

        include!("kubescope/theme.h");

        fn kubescope_ui_apply_palette(roles: &Vec<String>, disabled: &str);
        fn kubescope_ui_set_stylesheet(stylesheet: &str);
        fn kubescope_ui_palette_color(role: &str, disabled: bool) -> String;
    }
}

/// The number of forms the application ships.
pub const FORMS: i32 = 8;

/// Starts the Qt application (once) so widgets can be created.
pub fn start_application() {
    cxx_qt::init_crate!(cxx_qt_lib);
    cxx_qt::init_crate!(kubescope_ui);
    ffi::kubescope_ui_application();
}

/// How many forms open on a host widget. All of them should.
pub fn forms_that_open() -> i32 {
    start_application();
    ffi::kubescope_ui_forms_that_open()
}

/// Opens the main window and runs the application until it closes. With a file name in
/// `picture` it draws the window to that file and returns, which is what the tests use.
pub fn run_main_window(picture: &str) -> i32 {
    start_application();
    ffi::kubescope_ui_run_main_window(picture)
}

/// Applies a theme to the whole application: Fusion, the palette (Qt role names with
/// their colors) and the color of disabled text. Starts the application if it is not.
pub fn apply_palette(roles: &[(&str, String)], disabled: &str) {
    start_application();
    let flat: Vec<String> = roles
        .iter()
        .flat_map(|(role, color)| [(*role).to_string(), color.clone()])
        .collect();
    ffi::kubescope_ui_apply_palette(&flat, disabled);
}

/// Sets the style sheet of the whole application.
pub fn set_stylesheet(stylesheet: &str) {
    start_application();
    ffi::kubescope_ui_set_stylesheet(stylesheet);
}

/// The color of a palette role as `#rrggbb`; `disabled` asks for the disabled group.
pub fn palette_color(role: &str, disabled: bool) -> String {
    start_application();
    ffi::kubescope_ui_palette_color(role, disabled)
}
