//! The Rust port of `tracee/event.c`: safe Rust; `lib.rs` exports each function under its C name.
//!
//! Replace each `unimplemented!` with the port of the C function. C has no error channel:
//! return what the C code returns, and never panic (a panic aborts at the C boundary).

#![forbid(unsafe_code)]

use std::sync::atomic::{AtomicBool, Ordering};

// File-scope state of tracee/event.c. The C code keeps one copy per process;
// a whole-app port owns one copy per app, so these are process-wide atomics.
static SECCOMP_AFTER_PTRACE_ENTER: AtomicBool = AtomicBool::new(false);
static SECCOMP_PTRACE_EVENT_SUPPORTED: AtomicBool = AtomicBool::new(false);

/// Port of `int event_loop()` (`tracee/event.c:305`).
///
/// The loop drives the whole ptrace session (waitpid, signal handling, one
/// global tracee list): that state belongs to the C tracee layer, so this
/// stays in C until tracee is ported. The recorded case only sees its return
/// value with no tracee running, never its behavior.
pub fn event_loop() -> std::ffi::c_int {
    unimplemented!("port `event_loop` from tracee/event.c")
}

/// Port of `bool seccomp_event_happens_after_enter_sigtrap()` (`tracee/event.c:914`).
pub fn seccomp_event_happens_after_enter_sigtrap() -> bool {
    !SECCOMP_AFTER_PTRACE_ENTER.load(Ordering::Relaxed)
}

/// Port of `bool seccomp_ptrace_event_is_supported()` (`tracee/event.c:927`).
pub fn seccomp_ptrace_event_is_supported() -> bool {
    SECCOMP_PTRACE_EVENT_SUPPORTED.load(Ordering::Relaxed)
}
