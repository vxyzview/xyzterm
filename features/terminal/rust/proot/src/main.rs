// PRoot, ported to Rust: `cli/cli.c`'s `main()`.

#![allow(non_upper_case_globals)]

mod abi;
mod aoxp;
mod auxv;
mod chain;
mod cli;
mod compat;
mod elf;
mod event;
mod execve;
mod extension;
mod mem;
mod netlink_fds;
mod note;
mod path;
mod pipe_shadow;
mod proot_cli;
mod ptrace;
mod reg;
mod seccomp;
mod syscall;
mod sysnum;
mod sysnum_tables;
mod talloc;
mod tracee;
mod wait;

use std::os::raw::{c_char, c_int};
use std::os::unix::ffi::OsStrExt;

fn main() {
    // Configure the memory allocator.
    talloc::enable_leak_report();

    let args: Vec<Vec<u8>> = std::env::args_os()
        .map(|arg| arg.as_bytes().to_vec())
        .collect();

    if args.len() == 2 && args[1] == b"--shm-helper" {
        // shortcut: the sysvipc extension (and its shm helper) is not ported
        // yet; the option keeps the same shape so the Kotlin side works.
    }

    // Pre-create the first tracee (pid == 0).
    let tracee = unsafe { tracee::get_tracee(std::ptr::null_mut(), 0, true) };
    if tracee.is_null() {
        fail(&args);
    }
    unsafe {
        (*tracee).pid = libc::getpid();

        // Set verboseness from env variable, may be overridden by an option.
        if let Some(verbose) = std::env::var_os("PROOT_VERBOSE") {
            if let Ok(verbose) = verbose.to_string_lossy().parse::<c_int>() {
                (*tracee).verbose = verbose;
                note::GLOBAL_VERBOSE_LEVEL = verbose;
            }
        }
    }

    let tracee_ref = unsafe { &mut *tracee };
    let cli = proot_cli::get_proot_cli();

    // Pre-configure the first tracee.
    let status = cli::parse_config(tracee_ref, cli, &args);
    if status < 0 {
        fail(&args);
    }

    if std::env::var_os("PROOT_NO_MOUNTINFO").is_none() {
        extension::initialize_extension(tracee_ref, extension::Callback::Mountinfo, None);
    }

    // Start the first tracee.
    let pid = unsafe { libc::getpid() };
    let mut argv: Vec<Option<&std::ffi::CStr>> = Vec::new();
    let status = unsafe {
        let argv_c: Vec<std::ffi::CString> = args[status as usize..]
            .iter()
            .map(|arg| std::ffi::CString::new(arg.clone()).unwrap_or_default())
            .collect();
        argv.extend(argv_c.iter().map(|arg| Some(arg.as_c_str())));
        event::launch_process(tracee_ref, &argv)
    };
    if status < 0 {
        cli::print_execve_help_for_main(tracee_ref, &tracee_ref.exe.clone(), status);

        // This is the child of launch_process() if it could not execute the
        // program; the parent removes the glue and placeholders.
        if unsafe { libc::getpid() } != pid {
            eprintln!(
                "fatal error: see `{} --help`.",
                std::path::Path::new(String::from_utf8_lossy(&args[0]).as_ref())
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default()
            );
            std::process::exit(libc::EXIT_FAILURE);
        }
        fail(&args);
    }

    // Start tracing the first tracee and all its children.
    std::process::exit(event::event_loop());
}

fn fail(args: &[Vec<u8>]) -> ! {
    let exit_failure = unsafe { cli::EXIT_FAILURE_ON_ERROR };
    if exit_failure {
        eprintln!(
            "fatal error: see `{} --help`.",
            String::from_utf8_lossy(args.first().map(|arg| arg.as_slice()).unwrap_or(b""))
        );
        std::process::exit(libc::EXIT_FAILURE);
    }
    std::process::exit(libc::EXIT_SUCCESS)
}

// `c_char` is used by the modules above; keep the import meaningful.
#[allow(dead_code)]
fn _assert_c_char(_: *const c_char) {}
