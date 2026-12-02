//! Port of `syscall/chain.c`: the list of "unrequested" syscalls that are
//! triggered in order once the current syscall is done.

use std::os::raw::c_int;

use crate::abi::get_abi;
use crate::note;
use crate::reg::{peek_reg, poke_reg, push_regs, Reg};
use crate::sysnum::{detranslate_sysnum, get_sysnum, set_sysnum, Sysnum};
use crate::tracee::{RegVersion, SysnumWorkaround, Tracee};
use crate::compat::Word;

#[derive(Clone, Copy)]
pub struct ChainedSyscall {
    pub sysnum: Sysnum,
    pub sysargs: [Word; 6],
}

/// `STAILQ_HEAD(chained_syscalls, chained_syscall)`: a FIFO.
#[derive(Default)]
pub struct ChainedSyscalls {
    pub queue: std::collections::VecDeque<ChainedSyscall>,
}

fn register_chained_syscall_internal(
    tracee: &mut Tracee,
    sysnum: Sysnum,
    sysargs: [Word; 6],
    at_front: bool,
) -> c_int {
    if tracee.chain.syscalls.is_null() {
        tracee.chain.syscalls = crate::talloc::talloc_zero_size(
            tracee as *mut Tracee as crate::talloc::Ctx,
            std::mem::size_of::<ChainedSyscalls>(),
        ) as *mut ChainedSyscalls;
        if tracee.chain.syscalls.is_null() {
            return -libc::ENOMEM;
        }
        unsafe {
            (*tracee.chain.syscalls).queue = std::collections::VecDeque::new();
        }
    }

    let syscall = ChainedSyscall { sysnum, sysargs };
    unsafe {
        if at_front {
            (*tracee.chain.syscalls).queue.push_front(syscall);
        } else {
            (*tracee.chain.syscalls).queue.push_back(syscall);
        }
    }
    0
}

/// `register_chained_syscall()`: append a new syscall to the list of
/// "unrequested" syscalls of `tracee`.
#[allow(clippy::too_many_arguments)]
pub fn register_chained_syscall(
    tracee: &mut Tracee,
    sysnum: Sysnum,
    sysarg_1: Word,
    sysarg_2: Word,
    sysarg_3: Word,
    sysarg_4: Word,
    sysarg_5: Word,
    sysarg_6: Word,
) -> c_int {
    register_chained_syscall_internal(
        tracee,
        sysnum,
        [sysarg_1, sysarg_2, sysarg_3, sysarg_4, sysarg_5, sysarg_6],
        false,
    )
}

/// `has_chained_syscalls()`: whether syscalls were chained to the current one
/// of `tracee` and are still to come.
pub fn has_chained_syscalls(tracee: &Tracee) -> bool {
    !tracee.chain.syscalls.is_null() && unsafe { !(*tracee.chain.syscalls).queue.is_empty() }
}

/// `chain_next_syscall()`: use the first element of the chain to forge a new
/// syscall; called only at the end of the sysexit stage.
pub fn chain_next_syscall(tracee: &mut Tracee) {
    if tracee.chain.syscalls.is_null() {
        return;
    }

    let empty = unsafe { (*tracee.chain.syscalls).queue.is_empty() };
    if empty {
        let syscalls = tracee.chain.syscalls;
        tracee.chain.syscalls = std::ptr::null_mut();
        crate::talloc::talloc_free(syscalls as crate::talloc::Ctx);

        if tracee.chain.force_final_result {
            poke_reg(
                tracee,
                Reg::SysargResult,
                tracee.chain.final_result,
            );
        }

        tracee.chain.force_final_result = false;
        tracee.chain.final_result = 0;

        note::verbose(tracee, 2, "chain_next_syscall finish");
        return;
    }

    note::verbose(tracee, 2, "chain_next_syscall continue");

    tracee.restore_original_regs = false;

    let syscall = unsafe { (*tracee.chain.syscalls).queue.pop_front() };
    let Some(syscall) = syscall else {
        return;
    };

    poke_reg(tracee, Reg::Sysarg1, syscall.sysargs[0]);
    poke_reg(tracee, Reg::Sysarg2, syscall.sysargs[1]);
    poke_reg(tracee, Reg::Sysarg3, syscall.sysargs[2]);
    poke_reg(tracee, Reg::Sysarg4, syscall.sysargs[3]);
    poke_reg(tracee, Reg::Sysarg5, syscall.sysargs[4]);
    poke_reg(tracee, Reg::Sysarg6, syscall.sysargs[5]);

    let sysnum = detranslate_sysnum(get_abi(tracee), syscall.sysnum) as Word;
    poke_reg(tracee, Reg::SysargNum, sysnum);

    let instr_pointer = peek_reg(tracee, RegVersion::Current, Reg::InstrPointer);
    poke_reg(
        tracee,
        Reg::InstrPointer,
        instr_pointer - crate::reg::get_systrap_size(tracee) as Word,
    );

    tracee.restart_how = crate::compat::PTRACE_SYSCALL as c_int;
}

/// `force_chain_final_result()`: force the last result of `tracee`'s current
/// syscall chain.
pub fn force_chain_final_result(tracee: &mut Tracee, forced_result: Word) {
    tracee.chain.force_final_result = true;
    tracee.chain.final_result = forced_result;
}

/// `restart_original_syscall()`: restart the original syscall of `tracee`.
pub fn restart_original_syscall(tracee: &mut Tracee) -> c_int {
    let sysnum = get_sysnum(tracee, RegVersion::Original);
    let args = [
        peek_reg(tracee, RegVersion::Original, Reg::Sysarg1),
        peek_reg(tracee, RegVersion::Original, Reg::Sysarg2),
        peek_reg(tracee, RegVersion::Original, Reg::Sysarg3),
        peek_reg(tracee, RegVersion::Original, Reg::Sysarg4),
        peek_reg(tracee, RegVersion::Original, Reg::Sysarg5),
        peek_reg(tracee, RegVersion::Original, Reg::Sysarg6),
    ];
    register_chained_syscall_internal(tracee, sysnum, args, false)
}

/// `restart_current_syscall_as_chained()`.
pub fn restart_current_syscall_as_chained(tracee: &mut Tracee) -> c_int {
    debug_assert!(tracee.chain.sysnum_workaround_state == SysnumWorkaround::Inactive);
    tracee.chain.sysnum_workaround_state = SysnumWorkaround::ProcessFaultyCall;
    let sysnum = get_sysnum(tracee, RegVersion::Current);
    let args = [
        peek_reg(tracee, RegVersion::Current, Reg::Sysarg1),
        peek_reg(tracee, RegVersion::Current, Reg::Sysarg2),
        peek_reg(tracee, RegVersion::Current, Reg::Sysarg3),
        peek_reg(tracee, RegVersion::Current, Reg::Sysarg4),
        peek_reg(tracee, RegVersion::Current, Reg::Sysarg5),
        peek_reg(tracee, RegVersion::Current, Reg::Sysarg6),
    ];
    register_chained_syscall_internal(tracee, sysnum, args, true)
}

/// `set_sysnum()` for a chained syscall that the kernel must not see.
#[allow(dead_code)]
fn set_void(tracee: &mut Tracee) {
    set_sysnum(tracee, crate::sysnum::PR_void);
}

#[allow(dead_code)]
fn keep_push_regs(tracee: &mut Tracee) {
    push_regs(tracee);
}
