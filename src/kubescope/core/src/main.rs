//! The `kubescope-next` program: the command line, and the window once it has one.

use std::io::{BufRead, IsTerminal};
use std::process::ExitCode;

use kubescope_core::ansi;
use kubescope_core::app;
use kubescope_core::cli::{Dispatch, Environment, run};
use kubescope_core::cli_cluster::{Io, Terminal};
use kubescope_core::crashreport;
use kubescope_core::settings::Settings;
use kubescope_core::theme::Themes;
use kubescope_core::updates::Github;
use kubescope_core::window_style;

struct Stdin;

impl Terminal for Stdin {
    fn is_terminal(&self) -> bool {
        std::io::stdin().is_terminal()
    }

    fn read_line(&mut self) -> Option<String> {
        let mut line = String::new();
        match std::io::stdin().lock().read_line(&mut line) {
            Ok(0) | Err(_) => None,
            Ok(_) => Some(line.trim_end_matches(['\r', '\n']).to_string()),
        }
    }
}

/// The folder of the files that ship with the app (themes, languages, icons): the one in
/// `KUBESCOPE_RESOURCES`, else the source tree the program was built from.
fn resources() -> std::path::PathBuf {
    std::env::var_os("KUBESCOPE_RESOURCES").map_or_else(
        || std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(".."),
        std::path::PathBuf::from,
    )
}

/// Opens the window with the theme of the settings. `KUBESCOPE_PICTURE` names a file to
/// draw the window to instead of running it (the tests and screenshots use it).
fn open_window(io: &mut Io) -> ExitCode {
    let settings = Settings::open();
    let mut themes = match Themes::new(&resources().join("themes")) {
        Ok(themes) => themes,
        Err(error) => {
            let _ = writeln!(io.err, "{}: {error}", app::COMMAND);
            return ExitCode::FAILURE;
        }
    };
    themes.set_theme(&settings.theme());
    let (roles, disabled) = themes.palette();
    kubescope_ui::apply_palette(&roles, &disabled);
    let window = kubescope_ui::MainWindow::new();
    let theme = themes.active_theme().to_string();
    let icons = |kind: &str, color: &str, name: &str| {
        let path = std::env::temp_dir().join(format!("{}-{theme}-{name}.png", app::COMMAND));
        kubescope_ui::write_icon(kind, color, &path);
        path.to_string_lossy().replace('\\', "/")
    };
    window.set_style(&window_style::stylesheet(
        &themes,
        &window.style_template(),
        settings.text_size(),
        &icons,
    ));
    window_style::set_icons(&themes, &|button, shape, off, on| {
        window.set_icon(button, shape, off, on)
    });
    window.wire_navigation();
    let picture = std::env::var("KUBESCOPE_PICTURE").unwrap_or_default();
    match window.run(&picture) {
        0 => ExitCode::SUCCESS,
        _ => ExitCode::FAILURE,
    }
}

fn main() -> ExitCode {
    crashreport::install();
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("Could not start: {error}");
            return ExitCode::FAILURE;
        }
    };
    let color = ansi::enabled(std::io::stdout().is_terminal());
    let environment = Environment::from_settings(&Settings::open(), color);
    let (mut out, mut err, mut term) = (std::io::stdout(), std::io::stderr(), Stdin);
    let mut io = Io {
        out: &mut out,
        err: &mut err,
        term: &mut term,
    };
    match runtime.block_on(run(&arguments, &environment, &mut io, &Github)) {
        Dispatch::Done(code) => ExitCode::from(u8::try_from(code).unwrap_or(1)),
        Dispatch::Window => open_window(&mut io),
        Dispatch::Extension(arguments) => {
            let _ = writeln!(
                io.err,
                "{}: no command {:?}; try `{} --help`",
                app::COMMAND,
                arguments[0],
                app::COMMAND
            );
            ExitCode::from(2)
        }
    }
}
