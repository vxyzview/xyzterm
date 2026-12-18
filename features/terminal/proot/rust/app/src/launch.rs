//! The launch path of the front door, in Rust: the runtime answers the command
//! line (it parses, sets up the tracees and runs the event loop), and the
//! ported CLI answers help, version, usage and option errors.

use std::process::ExitCode;

/// The command line as strings (argv[0] included); `None` when an argument is
/// not UTF-8.
pub fn argv() -> Option<Vec<String>> {
    std::env::args_os()
        .map(|arg| arg.into_string().ok())
        .collect()
}

/// The answer for a command line the port cannot read: the path layer holds
/// strings, so another encoding would be mangled if it were converted.
pub fn refuse() -> ExitCode {
    eprintln!("proot: a command-line argument is not valid UTF-8");
    ExitCode::from(1)
}

/// Answers the `proot` command from the environment's own argv.
pub fn run_from_env() -> ExitCode {
    match argv() {
        Some(argv) => answer(&argv),
        None => refuse(),
    }
}

/// Answers a whole `proot` command line: the runtime first, then the ported
/// CLI for the lines that launch nothing.
pub fn answer(argv: &[String]) -> ExitCode {
    // The C's main() runs the shm helper before anything else (cli/cli.c):
    // the sysvipc extension launches it as `proot --shm-helper`.
    if argv.len() == 2 && argv[1] == "--shm-helper" {
        return crate::shm_helper::main();
    }

    // Tells `rust-anything app replay` this build counts its fallbacks, even
    // when it makes none: the file exists and stays empty.
    if let Some(path) = std::env::var_os("RUST_ANYTHING_FALLBACK_LOG") {
        let _ = std::fs::File::create(path);
    }

    if let Some(code) = crate::runtime::launch(argv) {
        return code;
    }
    if let Some(code) = ported_cli(argv) {
        return code;
    }
    // The runtime declined a command line (an extension it does not
    // implement yet) and the CLI found nothing to answer.
    eprintln!("proot: this command line asks for an extension the Rust runtime does not implement");
    ExitCode::from(1)
}

/// The ported PRoot CLI (the C's `parse_config()`): `Some` with the exit code
/// when the command line was answered without launching anything (help,
/// version, usage, or an option error), `None` when a command has to be
/// launched.
fn ported_cli(argv: &[String]) -> Option<ExitCode> {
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

    let status = cli_rs::proot::parse_argv(&mut state, argv);

    // The notes go to stderr as the C's note() prints them.
    for note in &state.config.notes {
        eprintln!("{}", note.line("proot"));
    }

    if status >= 0 {
        // A command to launch: the runtime's job.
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
