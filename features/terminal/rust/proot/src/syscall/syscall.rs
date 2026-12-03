//! Port of `syscall/syscall.c`: syscall argument access and the enter/exit
//! dispatch of the translation.

#![allow(dead_code, non_snake_case)]

use std::os::raw::c_int;

#[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
use crate::abi::is_32on64_mode;
use crate::chain::{has_chained_syscalls, restart_current_syscall_as_chained};
use crate::compat::{PATH_MAX, SYSCALL_AVOIDER, Word};
use crate::extension::{notify_extensions, Event};
use crate::mem::{alloc_mem, read_string, write_data};
use crate::note;
use crate::note::{ERROR, SYSTEM, WARNING};
use crate::reg::{
    fetch_regs, peek_reg, poke_reg, print_current_regs, push_specific_regs,
    save_current_regs, Reg, SYSARG_1, SYSARG_2, SYSARG_3, SYSARG_4, SYSARG_5,
    SYSARG_6, SYSARG_NUM, SYSARG_RESULT, STACK_POINTER,
};
use crate::syscall::enter::translate_syscall_enter;
use crate::syscall::exit::translate_syscall_exit;
use crate::sysnum::{get_sysnum, set_sysnum, PR_brk, PR_void};
use crate::tracee::{RegVersion, SysnumWorkaround, Tracee};

/// `read_path()` from `tracee/mem.h`.
pub fn read_path(tracee: &Tracee, dest_tracer: &mut Vec<u8>, src_tracee: Word) -> c_int {
    let mut buf = vec![0u8; PATH_MAX];
    let status = read_string(tracee, buf.as_mut_ptr(), src_tracee, PATH_MAX as Word);
    if status < 0 {
        return status;
    }
    if status as usize >= PATH_MAX {
        return -libc::ENAMETOOLONG;
    }
    *dest_tracer = buf[..status as usize].to_vec();
    status
}

/// Copy in `path` a C string (at most `PATH_MAX` bytes) from `tracee`'s memory
/// space pointed to by `reg`. Returns the size put into `path`.
pub fn get_sysarg_path(tracee: &Tracee, path: &mut Vec<u8>, reg: Reg) -> c_int {
    let src = peek_reg(tracee, RegVersion::Current, reg);

    // Check whether the parameter is NULL; that value is allowed for some
    // syscalls, utimensat(2) for instance.
    if src == 0 {
        *path = b"\0".to_vec();
        return 0;
    }

    read_path(tracee, path, src)
}

/// Copy `data` into a `tracee`'s memory block and make `reg` of the current
/// syscall point to this new block.
pub fn set_sysarg_data(tracee: &mut Tracee, data: &[u8], reg: Reg) -> c_int {
    let tracee_ptr = alloc_mem(tracee, data.len() as isize);
    if tracee_ptr == 0 {
        return -libc::EFAULT;
    }

    let status = write_data(tracee, tracee_ptr, data.as_ptr(), data.len() as Word);
    if status < 0 {
        return status;
    }

    poke_reg(tracee, reg, tracee_ptr);
    0
}

/// Copy `path` to a `tracee`'s memory block and make `reg` point to it.
pub fn set_sysarg_path(tracee: &mut Tracee, path: &[u8], reg: Reg) -> c_int {
    let mut data = path.to_vec();
    data.push(0);
    set_sysarg_data(tracee, &data, reg)
}

/// Whether the syscall number `tracee` holds in `version` is the avoider.
pub fn is_voided_syscall(tracee: &Tracee, version: RegVersion) -> bool {
    #[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
    let avoider = if is_32on64_mode(tracee) {
        SYSCALL_AVOIDER & 0xFFFF_FFFF
    } else {
        SYSCALL_AVOIDER
    };
    #[cfg(not(any(target_arch = "aarch64", target_arch = "x86_64")))]
    let avoider = SYSCALL_AVOIDER;

    peek_reg(tracee, version, SYSARG_NUM) == avoider
        && peek_reg(tracee, RegVersion::Original, SYSARG_NUM) != avoider
}

/// Whether the host kernel cancels a syscall PRoot voided instead of letting
/// the avoider it was replaced with run.
fn kernel_cancels_voided_syscall() -> bool {
    (SYSCALL_AVOIDER as isize) < 0
}

/// `IS_IN_SYSENTER(tracee)`.
fn is_in_sysenter(tracee: &Tracee) -> bool {
    tracee.status == 0
}

/// Translate the current syscall of `tracee`, at its enter or exit stage.
pub fn translate_syscall(tracee: &mut Tracee) {
    let is_enter_stage = is_in_sysenter(tracee);
    let mut status: c_int;

    assert!(!tracee.exe.is_empty());

    if !tracee.regs_fetched_at_stop {
        status = fetch_regs(tracee);
        if status < 0 {
            return;
        }
    }
    tracee.regs_fetched_at_stop = false;

    let mut suppressed_syscall_status: c_int = 0;

    if is_enter_stage {
        // Never restore original register values at the end of this stage.
        tracee.restore_original_regs = false;
        tracee.voided_syscall_cancelled = false;

        print_current_regs(tracee, 3, "sysenter start");

        if tracee.pokedata_workaround_relaunched_syscall {
            tracee.pokedata_workaround_relaunched_syscall = false;
            tracee.status = 1;
            tracee.restart_how = crate::compat::PTRACE_SYSCALL as c_int;
            return;
        }

        // Translate the syscall only if it was actually requested by the
        // tracee, not one chained by PRoot.
        if !has_chained_syscalls(tracee) {
            save_current_regs(tracee, RegVersion::Original);
            status = translate_syscall_enter(tracee);
            save_current_regs(tracee, RegVersion::Modified);
        } else {
            if tracee.chain.sysnum_workaround_state
                != SysnumWorkaround::ProcessReplacedCall
            {
                let _ = notify_extensions(tracee, Event::SyscallChainedEnter);
            }
            tracee.restart_how = crate::compat::PTRACE_SYSCALL as c_int;
            status = 0;
        }

        // Remember the tracee status for the "exit" stage and avoid the
        // actual syscall if an error was reported by the translation.
        if status < 0 {
            set_sysnum(tracee, PR_void);
            poke_reg(tracee, SYSARG_RESULT, status as Word);
            tracee.status = status;
        } else {
            tracee.status = 1;

            if is_voided_syscall(tracee, RegVersion::Current)
                && !kernel_cancels_voided_syscall()
            {
                tracee.sysexit_pending = true;
                tracee.restart_how = crate::compat::PTRACE_SYSCALL as c_int;
            }
        }

        if tracee.pokedata_workaround_cancelled_syscall {
            tracee.pokedata_workaround_cancelled_syscall = false;
            tracee.pokedata_workaround_relaunched_syscall = true;
            tracee.restart_how = crate::compat::PTRACE_SYSCALL as c_int;
            tracee.status = 0;
            let ip = peek_reg(tracee, RegVersion::Current, crate::reg::INSTR_POINTER);
            poke_reg(tracee, crate::reg::INSTR_POINTER, ip - crate::compat::SYSTRAP_SIZE);
            push_specific_regs(tracee, false);
            return;
        }

        // Restore tracee's stack pointer now if it won't hit the sysexit
        // stage (i.e. when seccomp is enabled and there's nothing else).
        if tracee.restart_how == crate::compat::PTRACE_CONT as c_int {
            suppressed_syscall_status = tracee.status;
            tracee.status = 0;
            let sp = peek_reg(tracee, RegVersion::Original, STACK_POINTER);
            poke_reg(tracee, STACK_POINTER, sp);
        }
    } else {
        // By default, restore original register values at the end of this
        // stage.
        tracee.restore_original_regs = true;

        print_current_regs(tracee, 5, "sysexit start");

        if !has_chained_syscalls(tracee)
            || tracee.chain.sysnum_workaround_state
                == SysnumWorkaround::ProcessReplacedCall
        {
            tracee.chain.sysnum_workaround_state = SysnumWorkaround::Inactive;
            translate_syscall_exit(tracee);
        } else if tracee.chain.sysnum_workaround_state
            == SysnumWorkaround::ProcessFaultyCall
        {
            tracee.chain.sysnum_workaround_state =
                SysnumWorkaround::ProcessReplacedCall;
        } else {
            let _ = notify_extensions(tracee, Event::SyscallChainedExit);
        }

        // Reset the tracee's status.
        tracee.status = 0;

        // Insert the next chained syscall, if any.
        if has_chained_syscalls(tracee) {
            crate::chain::chain_next_syscall(tracee);
        }
    }

    let override_sysnum = is_enter_stage && !has_chained_syscalls(tracee);
    let mut push_regs_status = push_specific_regs(tracee, override_sysnum);

    // Whether the syscall number PRoot chose is the one the tracee is really
    // going to enter the kernel with.
    let sysnum_pushed = override_sysnum && push_regs_status == 0;

    // Handle inability to change the syscall number.
    if push_regs_status < 0 && override_sysnum {
        let orig_sysnum = peek_reg(tracee, RegVersion::Original, SYSARG_NUM);
        let current_sysnum = peek_reg(tracee, RegVersion::Current, SYSARG_NUM);
        print_current_regs(tracee, 4, "pre_push");
        if orig_sysnum != current_sysnum {
            // Restart the current syscall as chained.
            if current_sysnum != SYSCALL_AVOIDER {
                restart_current_syscall_as_chained(tracee);
            } else if suppressed_syscall_status != 0 {
                // We decided to fail this syscall with a no-op, but the
                // syscall number can't be changed: restore tracee->status and
                // intercept the syscall exit.
                tracee.status = suppressed_syscall_status;
                tracee.restart_how = crate::compat::PTRACE_SYSCALL as c_int;
            }

            // Make the syscall fail.
            poke_reg(tracee, SYSARG_1, !0);
            poke_reg(tracee, SYSARG_2, !0);
            poke_reg(tracee, SYSARG_3, !0);
            poke_reg(tracee, SYSARG_4, !0);
            poke_reg(tracee, SYSARG_5, !0);
            poke_reg(tracee, SYSARG_6, !0);

            if get_sysnum(tracee, RegVersion::Original) == PR_brk {
                poke_reg(tracee, SYSARG_1, 0);
            }

            push_regs_status = push_specific_regs(tracee, false);
            if push_regs_status != 0 {
                note::note(
                    Some(tracee),
                    WARNING,
                    SYSTEM,
                    "can't set tracee registers in workaround",
                );
            }
        }
    }
    let _ = ERROR;

    if is_enter_stage {
        // Tell the event loop that the host kernel is about to drop this
        // syscall on the floor, hence that it reports no sysenter stop.
        tracee.voided_syscall_cancelled = sysnum_pushed
            && kernel_cancels_voided_syscall()
            && is_voided_syscall(tracee, RegVersion::Current);

        print_current_regs(tracee, 5, "sysenter end");
    } else {
        print_current_regs(tracee, 4, "sysexit end");
    }
}
