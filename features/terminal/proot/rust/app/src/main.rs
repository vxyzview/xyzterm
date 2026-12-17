mod chain_bridge;
mod cli;
mod enter_stage;
mod exec_state;
mod exit_stage;
mod extension_ctx;
mod guest_fs;
mod heap_bridge;
mod original;
mod runtime;
mod tracee_mem;
mod units;

use std::ffi::OsString;
use std::process::ExitCode;

fn main() -> ExitCode {
    original::report_fallbacks();
    let argv: Vec<OsString> = std::env::args_os().collect();

    // The Rust runtime: the whole startup of main() and the live event loop.
    // It is the default now that the app cases pass through it (ADR-005);
    // `PROOT_RUST_LAUNCH=0` opts back into the C, which also answers a
    // command line that is not UTF-8.
    let rust_launch = std::env::var_os("PROOT_RUST_LAUNCH").is_none_or(|value| value != "0");
    if rust_launch {
        let strings: Option<Vec<String>> = argv
            .iter()
            .map(|arg| arg.to_str().map(str::to_owned))
            .collect();
        if let Some(strings) = strings {
            if let Some(code) = runtime::launch(&strings) {
                return code;
            }
            // The runtime declined the command line (an extension it does
            // not implement yet): the C answers it whole, so skip the ported
            // CLI's parse to keep its notes from being printed twice.
            return original::run(&argv[1..]);
        }
    }

    // The ported PRoot CLI answers help, version, usage and option errors.
    if let Some(code) = ported_cli(&argv) {
        return code;
    }

    // A command to launch: nothing is wired into the front door yet, so the
    // clap dispatch has nothing to answer and the original runs it.
    if let Ok(matches) = cli::command().try_get_matches_from(&argv) {
        let (command, sub) = matches.subcommand().unwrap_or((cli::ROOT, &matches));
        if let Some(code) = units::dispatch(command, sub) {
            return code;
        }
    }
    original::run(&argv[1..])
}

/// The ported PRoot CLI (the C's `parse_config()`): `Some` with the exit code
/// when the command line was answered without launching anything (help,
/// version, usage, or an option error), `None` when a command has to be
/// launched.
fn ported_cli(argv: &[OsString]) -> Option<ExitCode> {
    // The port reads UTF-8 strings; anything else goes to the original.
    let argv: Vec<String> = argv
        .iter()
        .map(|arg| arg.to_str().map(str::to_owned))
        .collect::<Option<_>>()?;

    let environment = cli_rs::proot::Environment::from_vars(
        std::env::vars().map(|(name, value)| format!("{name}={value}")),
    );
    let mut state =
        cli_rs::proot::ProotState::new("proot", environment, Box::new(cli_rs::proot::LiveFs));
    // main() sets the verboseness from PROOT_VERBOSE before parsing.
    if let Ok(level) = std::env::var("PROOT_VERBOSE")
        .unwrap_or_default()
        .trim()
        .parse::<i32>()
    {
        state.config.verbose = level;
    }

    let status = cli_rs::proot::parse_argv(&mut state, &argv);

    // The notes go to stderr as the C's note() prints them.
    for note in &state.config.notes {
        eprintln!("{}", note.line("proot"));
    }

    if status >= 0 {
        // A command to launch: still the original's job.
        return None;
    }
    if state.config.exit_success {
        Some(ExitCode::SUCCESS)
    } else {
        // The C's `fatal error` line, with basename(argv[0]).
        let name = argv
            .first()
            .and_then(|arg0| {
                std::path::Path::new(arg0)
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
            })
            .unwrap_or_else(|| "proot".to_string());
        eprintln!("fatal error: see `{name} --help`.");
        Some(ExitCode::FAILURE)
    }
}
