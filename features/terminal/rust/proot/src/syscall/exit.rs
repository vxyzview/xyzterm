//! Port of `syscall/exit.c`: the syscall exit stage.
//!
//! TASK AS OF THIS BLOCK: the exit handlers of `syscall/exit.c` (977 lines) are
//! not ported yet.
//! shortcut: the exit stage only chains the next chained syscall, if any;
//! upgrade when `exit.c` is ported (it follows `enter.c`).

use crate::chain::chain_next_syscall;
use crate::reg::RegVersion;
use crate::sysnum::{get_sysnum, PR_execve};
use crate::tracee::Tracee;

/// `translate_syscall_exit()`.
pub fn translate_syscall_exit(tracee: &mut Tracee) {
    if get_sysnum(tracee, RegVersion::Original) == PR_execve {
        crate::execve::translate_execve_exit(tracee);
    }

    chain_next_syscall(tracee);
}
