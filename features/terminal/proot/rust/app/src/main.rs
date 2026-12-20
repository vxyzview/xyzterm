mod ashmem_ctx;
mod chain_bridge;
mod cli;
mod crash;
mod enter_stage;
mod exec_state;
mod exit_stage;
mod extension_ctx;
mod guest_fs;
mod heap_bridge;
mod launch;
mod link2symlink_ctx;
mod memfd_probe;
mod netlink_ctx;
mod ptrace_ctx;
mod runtime;
mod seccomp_ctx;
mod shm_helper;
mod sysvipc_ctx;
mod tmpfs_ctx;
mod tracee_mem;
mod units;

use std::process::ExitCode;

fn main() -> ExitCode {
    // A device crash leaves only this line on stderr, which the app keeps.
    crash::install();

    let Some(argv) = launch::argv() else {
        return launch::refuse();
    };

    // The routing point: every command is handed to a unit's glue, which is
    // where the Rust code answering it lives (`units::dispatch`).
    let Ok(matches) = cli::command().try_get_matches_from(&argv) else {
        return launch::answer(&argv);
    };
    let (command, sub) = matches.subcommand().unwrap_or((cli::ROOT, &matches));
    units::dispatch(command, sub).unwrap_or_else(|| {
        eprintln!("{}: no handler for `{command}`", cli::ROOT);
        ExitCode::from(2)
    })
}
