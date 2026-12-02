//! Port of `ptrace/wait.c`: emulation of `wait*` for the ptracers of PRoot.

use std::os::raw::c_int;

use crate::chain::{chain_next_syscall, restart_original_syscall};
use crate::compat::Word;
use crate::mem::{errno, poke_int32, set_errno};
use crate::note;
use crate::ptrace::detach_from_ptracer;
use crate::reg::{peek_reg, poke_reg, push_regs, Reg};
use crate::sysnum::{set_sysnum, PR_void};
use crate::tracee::{
    get_stopped_ptracee, get_tracee, has_ptracees, RegVersion, Tracee, WaitsIn,
};

/// `stringify_event()`: the name of a wait status, for the notes.
pub fn stringify_event(event: c_int) -> &'static str {
    if wifexited(event) {
        "exited"
    } else if wifsignaled(event) {
        "signaled"
    } else if wifcontinued(event) {
        "continued"
    } else if wifstopped(event) {
        match (event & 0xfff00) >> 8 {
            libc::SIGTRAP => "stopped: SIGTRAP",
            x if x == libc::SIGTRAP | 0x80 => "stopped: SIGTRAP: 0x80",
            x if x == libc::SIGTRAP | ((crate::compat::PTRACE_EVENT_VFORK as c_int) << 8) => {
                "stopped: SIGTRAP: PTRACE_EVENT_VFORK"
            }
            x if x == libc::SIGTRAP | ((crate::compat::PTRACE_EVENT_FORK as c_int) << 8) => {
                "stopped: SIGTRAP: PTRACE_EVENT_FORK"
            }
            x if x == libc::SIGTRAP | ((crate::compat::PTRACE_EVENT_VFORK_DONE as c_int) << 8) => {
                "stopped: SIGTRAP: PTRACE_EVENT_VFORK_DONE"
            }
            x if x == libc::SIGTRAP | ((crate::compat::PTRACE_EVENT_CLONE as c_int) << 8) => {
                "stopped: SIGTRAP: PTRACE_EVENT_CLONE"
            }
            x if x == libc::SIGTRAP | ((crate::compat::PTRACE_EVENT_EXEC as c_int) << 8) => {
                "stopped: SIGTRAP: PTRACE_EVENT_EXEC"
            }
            x if x == libc::SIGTRAP | ((crate::compat::PTRACE_EVENT_EXIT as c_int) << 8) => {
                "stopped: SIGTRAP: PTRACE_EVENT_EXIT"
            }
            x if x == libc::SIGTRAP | ((crate::compat::PTRACE_EVENT_SECCOMP2 as c_int) << 8) => {
                "stopped: SIGTRAP: PTRACE_EVENT_SECCOMP2"
            }
            x if x == libc::SIGTRAP | ((crate::compat::PTRACE_EVENT_SECCOMP as c_int) << 8) => {
                "stopped: SIGTRAP: PTRACE_EVENT_SECCOMP"
            }
            libc::SIGSTOP => "stopped: SIGSTOP",
            _ => "stopped: unknown",
        }
    } else {
        "unknown"
    }
}

pub(crate) fn wifexited(status: c_int) -> bool {
    (status & 0x7f) == 0
}

pub(crate) fn wifsignaled(status: c_int) -> bool {
    ((status & 0x7f) + 1) as i8 >> 1 > 0
}

pub(crate) fn wifstopped(status: c_int) -> bool {
    (status & 0xff) == 0x7f
}

pub(crate) fn wifcontinued(status: c_int) -> bool {
    status == 0xffff
}

/// `translate_wait_enter()`: translate the `wait` syscall made by `ptracer`
/// into a "void" syscall when the expected pid is one of its ptracees.
pub fn translate_wait_enter(ptracer: &mut Tracee) -> c_int {
    ptracer.as_ptracer.waits_in = WaitsIn::WaitsInKernel;

    if ptracer.as_ptracer.nb_ptracees == 0 {
        return 0;
    }

    let pid = peek_reg(ptracer, RegVersion::Original, Reg::Sysarg1) as i32;
    if pid != -1 {
        let ptracee = unsafe { get_tracee(ptracer, pid, false) };
        if ptracee.is_null() || unsafe { (*ptracee).as_ptracee.ptracer != ptracer } {
            return 0;
        }
    }

    set_sysnum(ptracer, PR_void);
    ptracer.as_ptracer.waits_in = WaitsIn::WaitsInProot;
    0
}

/// `update_wait_status()`: update the pid and wait status of `ptracer`'s
/// `wait(2)` for the given `ptracee`.
///
/// # Safety
/// `ptracee` must be a live tracee of the registry.
unsafe fn update_wait_status(ptracer: &mut Tracee, ptracee: *mut Tracee) -> c_int {
    if (*ptracee).as_ptracee.ptracer == (*ptracee).parent
        && (wifexited((*ptracee).as_ptracee.event4_ptracer.value)
            || wifsignaled((*ptracee).as_ptracee.event4_ptracer.value))
    {
        restart_original_syscall(ptracer);
        detach_from_ptracer(&mut *ptracee);

        if (*ptracee).as_ptracee.is_zombie {
            crate::talloc::talloc_free(ptracee as crate::talloc::Ctx);
        }

        return 0;
    }

    let address = peek_reg(ptracer, RegVersion::Original, Reg::Sysarg2);
    if address != 0 {
        poke_int32(ptracer, address, (*ptracee).as_ptracee.event4_ptracer.value);
        if errno() != 0 {
            return -errno();
        }
    }

    (*ptracee).as_ptracee.event4_ptracer.pending = false;

    let result = (*ptracee).pid;

    if (*ptracee).as_ptracee.is_zombie {
        detach_from_ptracer(&mut *ptracee);
        crate::talloc::talloc_free(ptracee as crate::talloc::Ctx);
    }

    result
}

/// `translate_wait_exit()`: emulate the `wait*` syscall made by `ptracer`.
pub fn translate_wait_exit(ptracer: &mut Tracee) -> c_int {
    debug_assert!(ptracer.as_ptracer.waits_in == WaitsIn::WaitsInProot);
    ptracer.as_ptracer.waits_in = WaitsIn::DoesntWait;

    let pid = peek_reg(ptracer, RegVersion::Original, Reg::Sysarg1) as i32;
    let options = peek_reg(ptracer, RegVersion::Original, Reg::Sysarg3);

    let ptracee = get_stopped_ptracee(ptracer, pid, true, options);
    if ptracee.is_null() {
        if ptracer.as_ptracer.nb_ptracees == 0 {
            return -libc::ECHILD;
        }

        if (options & libc::WNOHANG as Word) != 0 {
            return if has_ptracees(ptracer, pid, options) {
                0
            } else {
                -libc::ECHILD
            };
        }

        ptracer.as_ptracer.wait_pid = pid;
        ptracer.as_ptracer.wait_options = options;
        return 0;
    }

    unsafe { update_wait_status(ptracer, ptracee) }
}

/// `handle_ptracee_event()`: pass the current `event` of `ptracee` to its
/// ptracer when this one is waiting for it, otherwise put `ptracee` in the
/// "waiting for ptracer" state. Returns whether `ptracee` shall be kept
/// stopped.
pub fn handle_ptracee_event(ptracee: &mut Tracee, mut event: c_int) -> bool {
    let mut handled_by_proot_first = false;
    let mut handled_by_proot_first_may_suppress = false;
    let ptracer = ptracee.as_ptracee.ptracer;
    let mut keep_stopped = true;

    debug_assert!(!ptracer.is_null());

    ptracee.as_ptracee.event4_proot.value = event;
    ptracee.as_ptracee.event4_proot.pending = true;

    if wifstopped(event) {
        match (event & 0xfff00) >> 8 {
            x if x == libc::SIGTRAP | 0x80 => {
                if ptracee.as_ptracee.ignore_syscalls
                    || ptracee.as_ptracee.ignore_loader_syscalls
                {
                    return false;
                }
                if (ptracee.as_ptracee.options & libc::PTRACE_O_TRACESYSGOOD as Word) == 0 {
                    event &= !(0x80 << 8);
                }
                handled_by_proot_first = ptracee.status != 0;
            }
            x if x == libc::SIGTRAP | ((crate::compat::PTRACE_EVENT_FORK as c_int) << 8) => {
                if (ptracee.as_ptracee.options & libc::PTRACE_O_TRACEFORK as Word) == 0 {
                    return false;
                }
                ptracee.as_ptracee.tracing_started = true;
                handled_by_proot_first = true;
            }
            x if x == libc::SIGTRAP | ((crate::compat::PTRACE_EVENT_VFORK as c_int) << 8) => {
                if (ptracee.as_ptracee.options & libc::PTRACE_O_TRACEVFORK as Word) == 0 {
                    return false;
                }
                ptracee.as_ptracee.tracing_started = true;
                handled_by_proot_first = true;
            }
            x if x == libc::SIGTRAP | ((crate::compat::PTRACE_EVENT_VFORK_DONE as c_int) << 8) => {
                if (ptracee.as_ptracee.options & libc::PTRACE_O_TRACEVFORKDONE as Word) == 0 {
                    return false;
                }
                ptracee.as_ptracee.tracing_started = true;
                handled_by_proot_first = true;
            }
            x if x == libc::SIGTRAP | ((crate::compat::PTRACE_EVENT_CLONE as c_int) << 8) => {
                if (ptracee.as_ptracee.options & libc::PTRACE_O_TRACECLONE as Word) == 0 {
                    return false;
                }
                ptracee.as_ptracee.tracing_started = true;
                handled_by_proot_first = true;
            }
            x if x == libc::SIGTRAP | ((crate::compat::PTRACE_EVENT_EXIT as c_int) << 8) => {
                if (ptracee.as_ptracee.options & libc::PTRACE_O_TRACEEXIT as Word) == 0 {
                    return false;
                }
                ptracee.as_ptracee.tracing_started = true;
                handled_by_proot_first = true;
            }
            x if x == libc::SIGTRAP | ((crate::compat::PTRACE_EVENT_EXEC as c_int) << 8) => {
                if (ptracee.as_ptracee.options & libc::PTRACE_O_TRACEEXEC as Word) == 0 {
                    return false;
                }
                ptracee.as_ptracee.tracing_started = true;
                handled_by_proot_first = true;
            }
            x if x == libc::SIGTRAP | ((crate::compat::PTRACE_EVENT_SECCOMP2 as c_int) << 8)
                || x == libc::SIGTRAP | ((crate::compat::PTRACE_EVENT_SECCOMP as c_int) << 8) =>
            {
                return false;
            }
            libc::SIGSYS => {
                handled_by_proot_first = true;
                handled_by_proot_first_may_suppress = true;
            }
            _ => {
                ptracee.as_ptracee.tracing_started = true;
            }
        }
    } else if wifexited(event) || wifsignaled(event) {
        ptracee.as_ptracee.tracing_started = true;
        keep_stopped = false;
    }

    if !ptracee.as_ptracee.tracing_started {
        return false;
    }

    if handled_by_proot_first {
        let mut signal = unsafe { crate::event::handle_tracee_event(ptracee, ptracee.as_ptracee.event4_proot.value) };
        ptracee.as_ptracee.event4_proot.value = signal;

        if handled_by_proot_first_may_suppress {
            if signal == 0 {
                if crate::event::seccomp_event_happens_after_enter_sigtrap() {
                    if ptracee.as_ptracee.ignore_syscalls {
                        crate::event::restart_tracee(ptracee, 0);
                        return true;
                    }
                    ptracee.as_ptracee.event4_proot.value = 0;
                    if (ptracee.as_ptracee.options & libc::PTRACE_O_TRACESYSGOOD as Word) != 0 {
                        event = ((libc::SIGTRAP | 0x80) << 8) | 0x7f;
                    } else {
                        event = (libc::SIGTRAP << 8) | 0x7f;
                    }
                } else {
                    crate::event::restart_tracee(ptracee, 0);
                    return true;
                }
            }
        } else {
            debug_assert_eq!(signal, 0);
        }
        let _ = &mut signal;
    }

    ptracee.as_ptracee.event4_ptracer.value = event;
    ptracee.as_ptracee.event4_ptracer.pending = true;

    unsafe { libc::kill((*ptracer).pid, libc::SIGCHLD) };

    let expected_wait_clone = unsafe {
        ((*ptracer).as_ptracer.wait_pid == -1 || (*ptracer).as_ptracer.wait_pid == ptracee.pid)
            && expected_wait_clone((*ptracer).as_ptracer.wait_options, ptracee)
    };

    if expected_wait_clone {
        let status = unsafe { update_wait_status(&mut *ptracer, ptracee) };
        if status == 0 {
            chain_next_syscall(unsafe { &mut *ptracer });
        } else {
            unsafe { poke_reg(&mut *ptracer, Reg::SysargResult, status as Word) };
        }

        unsafe { push_regs(&mut *ptracer) };

        unsafe { (*ptracer).as_ptracer.wait_pid = 0 };
        let restarted = crate::event::restart_tracee(unsafe { &mut *ptracer }, 0);
        if !restarted {
            keep_stopped = false;
        }

        return keep_stopped;
    }

    keep_stopped
}

/// `EXPECTED_WAIT_CLONE()`.
pub fn expected_wait_clone(wait_options: Word, tracee: &Tracee) -> bool {
    (wait_options & crate::compat::__WALL as Word) != 0
        || ((wait_options & crate::compat::__WCLONE as Word) != 0 && tracee.clone)
        || ((wait_options & crate::compat::__WCLONE as Word) == 0 && !tracee.clone)
}

#[allow(dead_code)]
fn _keep_imports(_: &mut Tracee) {
    let _ = note::SYSTEM;
    let _ = set_errno;
}
