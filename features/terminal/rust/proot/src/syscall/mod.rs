//! Port of `syscall/syscall.c`: dispatch of the syscall translation.
//!
//! `translate_syscall()` is the single entry point used by the event loop: it
//! dispatches to the "enter" stage on syscall entry, and to the "exit" stage
//! otherwise.

pub mod enter;
pub mod heap;
pub mod rlimit;
pub mod netlink;
pub mod socket;
pub mod statx;
pub mod syscall;
pub mod exit;

pub use syscall::translate_syscall;
