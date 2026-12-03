//! Freestanding loader entry point.
//!
//! Real logic lives in the `loader_lib` rlib; this wrapper only renames the
//! entry so the ELF exports `_start`, like the C loader built with
//! `-nostdlib`.

#![cfg_attr(target_os = "android", no_std)]
#![cfg_attr(target_os = "android", no_main)]

#[cfg(target_os = "android")]
#[allow(suspicious_runtime_symbol_definitions)]
#[allow(suspicious_runtime_symbol_definitions)]
#[no_mangle]
pub unsafe extern "C" fn memset(dest: *mut u8, value: i32, count: usize) -> *mut u8 {
    let mut i = 0;
    while i < count {
        core::ptr::write_volatile(dest.add(i), value as u8);
        i += 1;
    }
    dest
}

#[cfg(target_os = "android")]
#[allow(suspicious_runtime_symbol_definitions)]
#[no_mangle]
pub unsafe extern "C" fn wcslen(text: *const i32) -> usize {
    let mut len = 0;
    while core::ptr::read_volatile(text.add(len)) != 0 {
        len += 1;
    }
    len
}

#[cfg(target_os = "android")]
#[allow(suspicious_runtime_symbol_definitions)]
#[no_mangle]
pub unsafe extern "C" fn strlen(text: *const u8) -> usize {
    let mut len = 0;
    while core::ptr::read_volatile(text.add(len)) != 0 {
        len += 1;
    }
    len
}

#[cfg(target_os = "android")]
#[no_mangle]
pub unsafe extern "C" fn _start(cursor: *mut loader_lib::LoadStatement) -> ! {
    loader_lib::raw::run(cursor)
}

#[cfg(not(target_os = "android"))]
fn main() {
    // The loader only runs inside a tracee on Android; the host binary exists
    // so `cargo test`/`cargo check` can build the whole workspace.
}
