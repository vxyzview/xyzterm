//! The Rust-owned tracee runtime of the front door.
//!
//! Ownership (the MAP.md open question): the Rust side owns every tracee and
//! extension in the registries of this module; the C that still runs behind
//! the front door only ever receives opaque handles (a pid), never a pointer
//! into Rust state.
//!
//! This is the first milestone of `main()`'s runtime: the guest is launched
//! and supervised by the ported event loop. The syscall translation stages
//! are not wired yet, so the loop changes nothing (the runtime has no exe):
//! for a guest rootfs of `/` with no binding that is what the C does, and the
//! C stays the default for everything else (ADR-005).

use std::ffi::CString;
use std::process::ExitCode;

use chain_rs::Chain;
use cli_rs::proot::{Environment, ExtensionKind, ProotState, StartupHooks, StartupOutcome};
use cli_rs::{Note, Origin, Severity};
use extension_rs::ExtensionRegistry;
use live_rs::event_context::EventRuntime;
use live_rs::event_loop::LiveEventLoop;
use reg_rs::Arch;
use syscall_rs::{ExtensionEvent, SyscallHost};
use tracee_registry_rs::Tracees;

/// The architecture of the host this binary runs on.
pub const HOST_ARCH: Arch = if cfg!(target_arch = "aarch64") {
    Arch::Arm64
} else {
    Arch::X86_64
};

/// The tool name of the diagnostics.
const TOOL: &str = "proot";

/// The runtime of one proot process: the registries the C keeps global, plus
/// the per-tracee state of the syscall stages.
pub struct Runtime {
    /// The architecture of the tracees, for the register I/O.
    pub arch: Arch,
    /// `global_verbose_level`.
    pub verbose: i32,
    /// `tracees`: every tracee, by pid (the handle the C side would see).
    pub tracees: Tracees,
    /// `tracee->extensions`, by pid.
    pub extensions: ExtensionRegistry,
    /// The command `launch_process()` execs (the C's `tracee->exe`), for the
    /// execve help.
    exe: Option<String>,
    /// `tracee->chain`, the chained syscalls.
    chain: Chain,
    /// `tracee->status`.
    status: i32,
    /// `tracee->restart_how`.
    restart_how: i32,
    /// `tracee->sysexit_pending`.
    sysexit_pending: bool,
    /// `tracee->restore_original_regs`.
    restore_original_regs: bool,
    /// `tracee->voided_syscall_cancelled`.
    voided_syscall_cancelled: bool,
}

impl Default for Runtime {
    fn default() -> Self {
        Runtime {
            arch: HOST_ARCH,
            verbose: 0,
            tracees: Tracees::default(),
            extensions: ExtensionRegistry::new(),
            exe: None,
            chain: Chain::default(),
            status: 0,
            restart_how: 0,
            sysexit_pending: false,
            restore_original_regs: false,
            voided_syscall_cancelled: false,
        }
    }
}

/// `strerror(errno)` without the standard library's " (os error N)" suffix.
fn strerror(errno: i32) -> String {
    let text = std::io::Error::from_raw_os_error(errno).to_string();
    text.split(" (os error").next().unwrap_or("").to_string()
}

impl Runtime {
    /// The text `note()` writes for one diagnostic, without its newline.
    fn note_line(severity: Severity, origin: Origin, message: &str, errno: Option<i32>) -> String {
        Note {
            severity,
            origin,
            message: message.to_string(),
            errno: errno.map(strerror),
        }
        .line(TOOL)
    }

    fn note_here(&self, severity: Severity, origin: Origin, message: &str) {
        eprintln!("{}", Runtime::note_line(severity, origin, message, None));
    }

    /// `print_execve_help(tracee, tracee->exe, status)`.
    fn execve_help(&self, status: i32) {
        execve_help(self.exe.as_deref().unwrap_or_default(), status);
    }
}

/// `print_execve_help(tracee, argv0, status)` (`cli/cli.c`), for a tracee
/// whose exec failed: the message, then the causes (or the known workaround).
fn execve_help(exe: &str, status: i32) {
    eprintln!(
        "{}",
        Runtime::note_line(
            Severity::Error,
            Origin::System,
            &format!("execve(\"{exe}\")"),
            Some(-status),
        )
    );

    // termux-exec replaced execve with a path that does not exist inside proot.
    if status == -libc::ENOENT
        && std::env::var("LD_PRELOAD")
            .map(|value| value.contains("libtermux-exec.so"))
            .unwrap_or(false)
    {
        eprintln!(
            "{}",
            Runtime::note_line(
                Severity::Info,
                Origin::User,
                "It seems that termux-exec is active and is prepending /data/data/com.termux/... to executable paths\nIf this is path is not available inside proot, please \"unset LD_PRELOAD\"",
                None,
            )
        );
        return;
    }

    // Ubuntu kernel bug.
    if status == -libc::EPERM && std::env::var_os("PROOT_NO_SECCOMP").is_none() {
        eprintln!(
            "{}",
            Runtime::note_line(
                Severity::Info,
                Origin::User,
                "It seems your kernel contains this bug: https://bugs.launchpad.net/ubuntu/+source/linux/+bug/1202161\nTo workaround it, set the env. variable PROOT_NO_SECCOMP to 1.",
                None,
            )
        );
        return;
    }

    eprintln!(
        "{}",
        Runtime::note_line(
            Severity::Info,
            Origin::User,
            "possible causes:\n  * the program is a script but its interpreter (eg. /bin/sh) was not found;\n  * the program is an ELF but its interpreter (eg. ld-linux.so) was not found;\n  * the program is a foreign binary but qemu was not specified;\n  * qemu does not work correctly (if specified);\n  * the loader was not found or doesn't work.",
            None,
        )
    );
}

impl StartupHooks for Runtime {
    fn create_first_tracee(&mut self) -> i32 {
        // main(): get_tracee(NULL, 0, true) then tracee->pid = getpid().
        // Creating it under our own pid is that same tracee.
        let pid = std::process::id() as i32;
        self.tracees.new_tracee(pid);
        pid
    }

    fn set_tracee_pid(&mut self, _tracee: i32, _pid: i32) {
        // Already created with it, see create_first_tracee().
    }

    fn getpid(&self) -> i32 {
        std::process::id() as i32
    }

    fn set_verbose(&mut self, _tracee: i32, level: i32) {
        self.verbose = level;
    }

    fn initialize_extension(
        &mut self,
        _tracee: i32,
        callback: ExtensionKind,
        _cli: Option<&str>,
    ) -> i32 {
        match callback {
            // The mountinfo callback is a MountinfoHost over the app's path
            // translation, not wired yet: it only fixes up /proc/self/mountinfo
            // displays (PROOT_NO_MOUNTINFO skips it in the C too).
            ExtensionKind::Mountinfo => 0,
        }
    }

    fn note(&mut self, _tracee: i32, message: &str) {
        self.note_here(Severity::Warning, Origin::Internal, message);
    }

    fn launch_process(&mut self, tracee: i32, argv: &[String]) -> (i32, bool) {
        // execvp(tracee->exe, argv[0] != NULL ? argv : default_argv): with
        // no command, tracee->exe is the default shell of initialize_exe()
        // and the shell's argv[0] is "-sh".
        let (exe, argv) = if argv.is_empty() {
            ("/bin/sh".to_string(), vec!["-sh".to_string()])
        } else {
            (argv[0].clone(), argv.to_vec())
        };
        self.exe = Some(exe.clone());
        let Ok(exe) = CString::new(exe) else {
            return (-libc::EINVAL, false);
        };
        let Ok(args) = argv
            .iter()
            .map(|arg| CString::new(arg.as_str()))
            .collect::<Result<Vec<_>, _>>()
        else {
            return (-libc::EINVAL, false);
        };
        let args: Vec<&std::ffi::CStr> = args.iter().map(|arg| arg.as_c_str()).collect();

        let parent = self.getpid();
        let exe_for_help = self.exe.clone().unwrap_or_default();
        let program = std::env::args().next().unwrap_or_else(|| TOOL.to_string());
        let basename = std::path::Path::new(&program)
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| TOOL.to_string());
        match live_rs::launch_process(
            &exe,
            &args,
            || {},
            |errno| {
                // The child of the C's main(): the help, then the fatal line.
                execve_help(&exe_for_help, -errno);
                eprintln!("fatal error: see `{basename} --help`.");
            },
        ) {
            Ok(child) => {
                // The first tracee is the child from now on.
                self.tracees.set_pid(tracee, child);
                (0, false)
            }
            Err(errno) => {
                // Only the parent gets here (the child execs or ends).
                debug_assert_eq!(self.getpid(), parent);
                (-errno, false)
            }
        }
    }

    fn print_execve_help(&mut self, _tracee: i32, status: i32) {
        self.execve_help(status);
    }

    fn event_loop(&mut self) -> i32 {
        // The registries move into the loop, which owns them while tracing;
        // the runtime goes with them and fills the app-level hooks.
        let mut live = LiveEventLoop::new(self.arch);
        live.tracees = std::mem::take(&mut self.tracees);
        live.extensions = std::mem::take(&mut self.extensions);
        live.runtime = std::mem::take(self);
        event_rs::port::event_loop_with(&mut live)
    }

    fn free_tracee(&mut self, tracee: i32) {
        // TALLOC_FREE(tracee): the registry forgets it.
        self.tracees.remove(tracee);
    }
}

impl EventRuntime for Runtime {
    fn resolve_pending_child(&mut self, _tracees: &mut Tracees, _pid: i32) {
        // No child is registered yet: the ported new_child() of
        // tracee-child-rs needs the app's held-children bookkeeping wired.
    }

    fn new_child(
        &mut self,
        _tracees: &mut Tracees,
        _extensions: &mut ExtensionRegistry,
        _pid: i32,
        _clone_flags: u64,
    ) {
        // Not wired yet: a guest that forks is not handled by this milestone.
    }

    fn adopt_held_children(&mut self, _tracees: &mut Tracees) {}

    fn check_architecture(&mut self, _tracees: &mut Tracees, _pid: i32) {}

    fn handle_ptracee_event(
        &mut self,
        _tracees: &mut Tracees,
        _pid: i32,
        _tracee_status: i32,
    ) -> bool {
        false
    }

    fn handle_seccomp_event(
        &mut self,
        _tracees: &mut Tracees,
        _extensions: &mut ExtensionRegistry,
        _pid: i32,
    ) -> i32 {
        0
    }

    fn note(&mut self, _pid: i32, message: &str) {
        self.note_here(Severity::Warning, Origin::Internal, message);
    }
}

impl SyscallHost for Runtime {
    // The tracee's own fields (has_exe, is_enter_stage, status,
    // restart_how, ...) are answered by live-rs' ContextHost over the
    // EventTracee; these impls satisfy the trait for direct use, where the
    // runtime has no tracee.

    fn has_exe(&self) -> bool {
        // The translation stages are the next piece: until they are wired the
        // enter/exit stages change nothing.
        false
    }

    fn is_enter_stage(&self) -> bool {
        self.status == 0
    }

    fn fetch_regs_if_needed(&mut self) -> Result<(), i32> {
        // The register cache and its "fetched at stop" flag are the live
        // loop's; translate_syscall_regs() fetches them before this.
        Ok(())
    }

    fn chain(&mut self) -> &mut Chain {
        &mut self.chain
    }

    fn notify_extensions(&mut self, _event: ExtensionEvent) -> i32 {
        0
    }

    fn translate_syscall_enter(&mut self) -> i32 {
        0
    }

    fn translate_syscall_exit(&mut self) {}

    fn chain_next_syscall(&mut self) {}

    fn restart_current_syscall_as_chained(&mut self) -> i32 {
        0
    }

    fn restart_how(&self) -> i32 {
        self.restart_how
    }

    fn set_restart_how(&mut self, how: i32) {
        self.restart_how = how;
    }

    fn status(&self) -> i32 {
        self.status
    }

    fn set_status(&mut self, status: i32) {
        self.status = status;
    }

    fn set_sysexit_pending(&mut self, pending: bool) {
        self.sysexit_pending = pending;
    }

    fn set_restore_original_regs(&mut self, restore: bool) {
        self.restore_original_regs = restore;
    }

    fn set_voided_syscall_cancelled(&mut self, cancelled: bool) {
        self.voided_syscall_cancelled = cancelled;
    }

    fn print_current_regs(&mut self, _verbose_level: i32, _message: &str) {}

    fn is_32on64_mode(&self) -> bool {
        false
    }

    fn kernel_cancels_voided_syscall(&self) -> bool {
        syscall_rs::kernel_cancels_voided_syscall(syscall_rs::SYSCALL_AVOIDER)
    }
}

/// Run the guest command through the Rust runtime, or `None` when the C
/// should keep it.
///
/// This is the opt-in milestone path (`PROOT_RUST_LAUNCH`): the C stays the
/// default until the app cases prove the Rust runtime.
pub fn launch(argv: &[String]) -> Option<ExitCode> {
    let vars = || std::env::vars().map(|(name, value)| format!("{name}={value}"));
    let environment = Environment::from_vars(vars());
    let mut state = ProotState::new(
        TOOL,
        Environment::from_vars(vars()),
        Box::new(cli_rs::proot::LiveFs),
    );
    let mut runtime = Runtime::default();

    let outcome = cli_rs::proot::startup(&mut state, &mut runtime, argv, &environment);

    // The C's note() prints each diagnostic as it happens; the ones the CLI
    // collected come out here.
    for note in &state.config.notes {
        eprintln!("{}", note.line(TOOL));
    }

    match outcome {
        StartupOutcome::Exit(status) => Some(ExitCode::from(status as u8)),
        StartupOutcome::Error { exit_failure } => {
            if exit_failure {
                let name = argv
                    .first()
                    .and_then(|arg0| std::path::Path::new(arg0).file_name())
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_else(|| TOOL.to_string());
                eprintln!("fatal error: see `{name} --help`.");
                Some(ExitCode::FAILURE)
            } else {
                Some(ExitCode::SUCCESS)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The whole startup of main() runs a guest command from Rust: launch,
    /// trace, exit status.
    #[test]
    fn a_guest_command_runs_through_the_runtime() {
        let argv: Vec<String> = ["proot", "-r", "/", "/bin/true"]
            .iter()
            .map(|arg| arg.to_string())
            .collect();
        assert_eq!(launch(&argv), Some(ExitCode::SUCCESS));
    }
}
