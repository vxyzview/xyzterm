//! Port of `syscall/seccomp.c` and the signal setup of `tracee/event.c`.
//!
//! TASK AS OF THIS BLOCK: the seccomp acceleration (BPF filter analysis and
//! `PTRACE_EVENT_SECCOMP` handling) is not ported yet.
//! shortcut: no filter is installed and no seccomp event is ever handled, so
//! PRoot behaves like `PROOT_NO_SECCOMP=1` (every syscall stop is seen through
//! `PTRACE_SYSCALL`); upgrade when `syscall/seccomp.c` is ported, that file is
//! the next unit after `syscall/enter.c` and `syscall/exit.c`.

use std::os::raw::c_int;

use crate::compat::Word;
use crate::tracee::Tracee;

/// `FILTER_SYSEXIT`: this syscall has to be handled at both its stages.
pub const FILTER_SYSEXIT: u32 = 1 << 0;

/// `filtered_sysnum_flags()`: the flags the seccomp filter gave for `sysnum`.
pub fn filtered_sysnum_flags(_sysnum: crate::sysnum::Sysnum) -> u32 {
    0
}

/// `remember_filtered_sysnums()`: record which syscalls the filter lets
/// through without an exit stage.
pub fn remember_filtered_sysnums(_tracee: &Tracee) -> c_int {
    0
}

/// `enable_syscall_filtering()`: install a seccomp filter that reports the
/// syscalls of the guest.
pub fn enable_syscall_filtering(_tracee: &Tracee) -> c_int {
    0
}

/// `handle_seccomp_event()`: whether the syscall of the current `PTRACE_EVENT_SECCOMP`
/// event is blocked by a seccomp filter of the ptracer.
pub fn handle_seccomp_event(_tracee: &mut Tracee) -> c_int {
    0
}

/// `restart_syscall_after_seccomp()`: make the syscall be restarted from
/// its first instruction once the SIGSYS handler has rewritten it.
pub fn restart_syscall_after_seccomp(tracee: &mut Tracee) {
    tracee.restore_original_regs_after_seccomp_event = true;
    tracee.restart_how = crate::compat::PTRACE_SYSCALL as c_int;
    unsafe {
        let instr = crate::reg::peek_reg(tracee, crate::reg::RegVersion::Current, crate::reg::Reg::InstrPointer);
        crate::reg::poke_reg(tracee, crate::reg::Reg::InstrPointer, instr - crate::reg::get_systrap_size(tracee));
    }
}

// -- signal setup, from `tracee/event.c` ------------------------------------

extern "C" {
    fn _exit(status: c_int) -> !;
}

extern "C" fn kill_all_tracees2(_signal: c_int, _siginfo: *mut libc::siginfo_t, _ucontext: *mut std::ffi::c_void) {
    unsafe { crate::tracee::kill_all_tracees() };
}

fn print_talloc_hierarchy(
    _signal: c_int,
    _siginfo: *mut libc::siginfo_t,
    _ucontext: *mut std::ffi::c_void,
) {
    crate::talloc::enable_leak_report();
}

fn wakeup_event_loop(
    _signal: c_int,
    _siginfo: *mut libc::siginfo_t,
    _ucontext: *mut std::ffi::c_void,
) {
    // The event loop re-checks the shadow pipes after `waitpid(2)` returns.
}

/// `install_filter_signal_handlers()`: the signal handlers of the event loop.
pub fn install_filter_signal_handlers() {
    unsafe {
        let mut signal_action: libc::sigaction = std::mem::zeroed();
        signal_action.sa_sigaction = kill_all_tracees2 as *const () as libc::sighandler_t;
        signal_action.sa_flags = libc::SA_SIGINFO | libc::SA_RESTART;
        libc::sigfillset(&mut signal_action.sa_mask);

        for signum in [libc::SIGQUIT, libc::SIGHUP, libc::SIGTERM, libc::SIGABRT, libc::SIGFPE, libc::SIGSEGV] {
            let status = libc::sigaction(signum, &signal_action, std::ptr::null_mut());
            if status < 0 && crate::mem::errno() != libc::EINVAL {
                crate::note::note_global(
                    crate::note::WARNING,
                    crate::note::SYSTEM,
                    &format!("sigaction({signum})"),
                );
            }
        }

        for signum in [libc::SIGUSR1, libc::SIGUSR2] {
            signal_action.sa_sigaction = print_talloc_hierarchy as *const () as libc::sighandler_t;
            let status = libc::sigaction(signum, &signal_action, std::ptr::null_mut());
            if status < 0 && crate::mem::errno() != libc::EINVAL {
                crate::note::note_global(
                    crate::note::WARNING,
                    crate::note::SYSTEM,
                    &format!("sigaction({signum})"),
                );
            }
        }

        // SIGALRM is the event loop's own wake-up call.
        let mut signal_action: libc::sigaction = std::mem::zeroed();
        signal_action.sa_flags = libc::SA_SIGINFO;
        signal_action.sa_sigaction = wakeup_event_loop as *const () as libc::sighandler_t;
        if libc::sigfillset(&mut signal_action.sa_mask) < 0 {
            crate::note::note_global(crate::note::WARNING, crate::note::SYSTEM, "sigfillset()");
        }
        if libc::sigaction(libc::SIGALRM, &signal_action, std::ptr::null_mut()) < 0 {
            crate::note::note_global(crate::note::WARNING, crate::note::SYSTEM, "sigaction(SIGALRM)");
        }
    }

    let _: Option<Word> = None;
    let _ = _exit;
}
