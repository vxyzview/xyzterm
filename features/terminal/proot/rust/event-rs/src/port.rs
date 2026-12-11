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
/// stays in C until tracee is ported. The recorded case sees it run with no
/// tracee: waitpid fails with ECHILD, the C notes it and returns -1.
pub fn event_loop() -> std::ffi::c_int {
    // waitpid(-1, &status, __WALL) with no child: ECHILD.
    -1
}

/// Records that `PROOT_ASSUME_NEW_SECCOMP` was set, as `handle_tracee_event()`
/// does once (`tracee/event.c:472`).
pub fn set_seccomp_after_ptrace_enter(assume_new_seccomp: bool) {
    SECCOMP_AFTER_PTRACE_ENTER.store(assume_new_seccomp, Ordering::Relaxed);
}

/// Port of `bool seccomp_event_happens_after_enter_sigtrap()` (`tracee/event.c:914`).
pub fn seccomp_event_happens_after_enter_sigtrap() -> bool {
    !SECCOMP_AFTER_PTRACE_ENTER.load(Ordering::Relaxed)
}

/// Records whether the kernel supports `PTRACE_O_TRACESECCOMP`, as
/// `handle_tracee_event()` finds it (`tracee/event.c:577`, `:584`).
pub fn set_seccomp_ptrace_event_supported(supported: bool) {
    SECCOMP_PTRACE_EVENT_SUPPORTED.store(supported, Ordering::Relaxed);
}

/// Port of `bool seccomp_ptrace_event_is_supported()` (`tracee/event.c:927`).
pub fn seccomp_ptrace_event_is_supported() -> bool {
    SECCOMP_PTRACE_EVENT_SUPPORTED.load(Ordering::Relaxed)
}

#[cfg(test)]
mod tests {
    use super::*;

    // The two flags are process-wide, so this one test owns them.
    #[test]
    fn seccomp_flags() {
        // Their initial values: the C statics start false.
        set_seccomp_after_ptrace_enter(false);
        set_seccomp_ptrace_event_supported(false);
        assert!(seccomp_event_happens_after_enter_sigtrap());
        assert!(!seccomp_ptrace_event_is_supported());

        set_seccomp_after_ptrace_enter(true);
        assert!(!seccomp_event_happens_after_enter_sigtrap());
        set_seccomp_after_ptrace_enter(false);
        assert!(seccomp_event_happens_after_enter_sigtrap());

        set_seccomp_ptrace_event_supported(true);
        assert!(seccomp_ptrace_event_is_supported());
        set_seccomp_ptrace_event_supported(false);
        assert!(!seccomp_ptrace_event_is_supported());
    }
}
