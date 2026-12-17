//! Glue from the front door to `path-rs` for the `proot` command: the ported
//! runtime answers it, calling path-rs (and the other ported crates) while it
//! translates the guest's paths and supervises its syscalls.

use std::process::ExitCode;

use clap::ArgMatches;

pub fn run(_command: &str, _matches: &ArgMatches) -> ExitCode {
    crate::launch::run_from_env()
}
