//! Turns every `.ui` file of `src/kubescope/ui` into a C++ header with `uic`, then builds
//! the C++ layer (the widgets the pages promote and the pages themselves) with cxx-qt.

use std::path::{Path, PathBuf};
use std::process::Command;

use cxx_qt_build::CxxQtBuilder;

/// The folder of Qt's helper programs (`uic`, `moc`), asked of qmake.
fn libexec() -> PathBuf {
    let output = Command::new("qmake6")
        .args(["-query", "QT_INSTALL_LIBEXECS"])
        .output()
        .expect("qmake6 is needed to find uic: install the Qt 6 development packages");
    PathBuf::from(String::from_utf8_lossy(&output.stdout).trim())
}

fn main() {
    let out = PathBuf::from(std::env::var("OUT_DIR").expect("cargo sets OUT_DIR"));
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("cargo sets it"));
    let forms = manifest.join("../ui");
    let uic = libexec().join("uic");

    let mut forms_found = 0;
    for entry in std::fs::read_dir(&forms).expect("the .ui folder is next to this crate") {
        let path = entry.expect("a readable entry").path();
        if path.extension().is_none_or(|extension| extension != "ui") {
            continue;
        }
        let stem = path
            .file_stem()
            .expect("a file name")
            .to_string_lossy()
            .into_owned();
        generate(&uic, &path, &out.join(format!("ui_{stem}.h")));
        forms_found += 1;
    }
    assert!(forms_found > 0, "no .ui file found in {}", forms.display());
    println!("cargo:rerun-if-changed={}", forms.display());
    println!("cargo:rerun-if-changed=cpp");

    let builder = CxxQtBuilder::new().qt_module("Widgets").file("src/lib.rs");
    // SAFETY: the closure only adds source files and include folders to the C++ build,
    // which is what the builder documents as fine to do
    let builder = unsafe {
        builder.cc_builder(move |cc| {
            cc.file("cpp/pages.cpp");
            cc.file("cpp/theme.cpp");
            cc.file("cpp/icons.cpp");
            cc.file("cpp/kubescope/views/widgets.cpp");
            cc.file("cpp/kubescope/views/window_frame.cpp");
            cc.file("cpp/kubescope/views/loading_shimmer.cpp");
            cc.include(&out);
            cc.include("cpp");
        })
    };
    builder.build();
}

fn generate(uic: &Path, form: &Path, header: &Path) {
    let status = Command::new(uic)
        .args(["-g", "cpp"])
        .arg(form)
        .arg("-o")
        .arg(header)
        .status()
        .expect("uic runs");
    assert!(status.success(), "uic failed on {}", form.display());
    let text = std::fs::read_to_string(header).expect("uic wrote the header");
    std::fs::write(header, promoted_includes(&text)).expect("the header is writable");
    println!("cargo:rerun-if-changed={}", form.display());
}

/// The forms name the widget they promote by its Python module (`kubescope.views.widgets`);
/// the C++ header of that module is `kubescope/views/widgets.h`.
fn promoted_includes(header: &str) -> String {
    header
        .lines()
        .map(|line| match line.strip_prefix("#include \"kubescope.") {
            Some(rest) if rest.ends_with('"') => {
                let module = rest.trim_end_matches('"').replace('.', "/");
                format!("#include \"kubescope/{module}.h\"")
            }
            _ => line.to_string(),
        })
        .collect::<Vec<_>>()
        .join("\n")
        + "\n"
}
