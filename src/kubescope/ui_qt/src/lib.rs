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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_form_opens_with_its_promoted_widgets() {
        assert_eq!(forms_that_open(), FORMS);
    }
}
