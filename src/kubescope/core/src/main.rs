//! The `kubescope-next` program: the command line, and the window once it has one.

use std::io::{BufRead, IsTerminal};
use std::process::ExitCode;

use kubescope_core::about::VERSION;
use kubescope_core::ansi;
use kubescope_core::app;
use kubescope_core::cli::{Dispatch, Environment, run};
use kubescope_core::cli_cluster::{Io, Terminal};
use kubescope_core::crashreport;
use kubescope_core::settings::Settings;
use kubescope_core::updates::Github;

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
        Dispatch::Window => {
            // the window comes with the Qt layer
            let _ = writeln!(
                io.out,
                "{} {VERSION}: the window is not available in this build yet; try `{} --help`",
                app::NAME,
                app::COMMAND
            );
            ExitCode::SUCCESS
        }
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
