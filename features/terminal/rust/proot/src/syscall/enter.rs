//! Port of `syscall/enter.c`: the syscall enter stage.
//!
//! TASK AS OF THIS BLOCK: the large per-syscall translation table of
//! `syscall/enter.c` (3,969 lines) is not ported yet.
//! shortcut: enter stage copies the syscall number and arguments into the
//! "original" register bank, then leaves the syscall to run unmodified; upgrade
//! when the translators of `enter.c` are ported (that file is the next unit).

use crate::reg::{peek_reg, poke_reg, Reg};
use crate::sysnum::{get_sysnum, set_sysnum};
use crate::tracee::{RegVersion, Tracee};

/// `translate_syscall_enter()`.
pub fn translate_syscall_enter(tracee: &mut Tracee) -> std::os::raw::c_int {
    tracee._regs[RegVersion::Original as usize] = tracee._regs[RegVersion::Current as usize];
    tracee.restore_original_regs = true;

    for reg in [
        Reg::SysargNum,
        Reg::Sysarg1,
        Reg::Sysarg2,
        Reg::Sysarg3,
        Reg::Sysarg4,
        Reg::Sysarg5,
        Reg::Sysarg6,
        Reg::InstrPointer,
        Reg::StackPointer,
    ] {
        poke_reg(tracee, reg, peek_reg(tracee, RegVersion::Current, reg));
    }

    let sysnum = get_sysnum(tracee, RegVersion::Current);
    set_sysnum(tracee, sysnum);

    if sysnum == crate::sysnum::PR_execve {
        return crate::execve::translate_execve_enter(tracee);
    }

    0
}
