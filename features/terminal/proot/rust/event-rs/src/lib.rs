//! C ABI for `tracee/event.c`: drop-in replacements with the original names and signatures, generated
//! by rust-anything from `rust-anything.json`. All of the crate's `unsafe` code lives in this file.

pub mod port;

/// `int event_loop()` (`tracee/event.c:305`).
#[cfg(not(feature = "shadow"))]
// SAFETY: exported under the C name it replaces: link it instead of the original object.
#[unsafe(no_mangle)]
pub extern "C" fn event_loop() -> std::ffi::c_int {
    port::event_loop()
}

/// `event_loop` as `rust_anything_event_loop`, for shadow builds beside the original.
// SAFETY: a name no C code defines.
#[unsafe(no_mangle)]
pub extern "C" fn rust_anything_event_loop() -> std::ffi::c_int {
    port::event_loop()
}

/// `bool seccomp_event_happens_after_enter_sigtrap()` (`tracee/event.c:914`).
#[cfg(not(feature = "shadow"))]
// SAFETY: exported under the C name it replaces: link it instead of the original object.
#[unsafe(no_mangle)]
pub extern "C" fn seccomp_event_happens_after_enter_sigtrap() -> bool {
    port::seccomp_event_happens_after_enter_sigtrap()
}

/// `seccomp_event_happens_after_enter_sigtrap` as `rust_anything_seccomp_event_happens_after_enter_sigtrap`, for shadow builds beside the original.
// SAFETY: a name no C code defines.
#[unsafe(no_mangle)]
pub extern "C" fn rust_anything_seccomp_event_happens_after_enter_sigtrap() -> bool {
    port::seccomp_event_happens_after_enter_sigtrap()
}

/// `bool seccomp_ptrace_event_is_supported()` (`tracee/event.c:927`).
#[cfg(not(feature = "shadow"))]
// SAFETY: exported under the C name it replaces: link it instead of the original object.
#[unsafe(no_mangle)]
pub extern "C" fn seccomp_ptrace_event_is_supported() -> bool {
    port::seccomp_ptrace_event_is_supported()
}

/// `seccomp_ptrace_event_is_supported` as `rust_anything_seccomp_ptrace_event_is_supported`, for shadow builds beside the original.
// SAFETY: a name no C code defines.
#[unsafe(no_mangle)]
pub extern "C" fn rust_anything_seccomp_ptrace_event_is_supported() -> bool {
    port::seccomp_ptrace_event_is_supported()
}
