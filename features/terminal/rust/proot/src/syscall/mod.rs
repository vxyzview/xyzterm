//! Port of `syscall/syscall.c`: dispatch of the syscall translation.
//!
//! `translate_syscall()` is the single entry point used by the event loop: it
//! dispatches to the "enter" stage on syscall entry, and to the "exit" stage
//! otherwise.

pub mod enter;
pub mod exit;

use crate::tracee::Tracee;

/// `translate_syscall()`: translate the current syscall of `tracee`, at its
/// enter or exit stage.
pub fn translate_syscall(tracee: &mut Tracee) {
    if tracee.status == 0 {
        enter::translate_syscall_enter(tracee);
    } else {
        exit::translate_syscall_exit(tracee);
    }
}
