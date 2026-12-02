//! Freestanding loader entry point.
//!
//! Real logic lives in the `loader_lib` rlib; this wrapper only renames the
//! entry so the ELF exports `_start`, like the C loader built with
//! `-nostdlib`.

#![cfg_attr(target_os = "android", no_std)]
#![cfg_attr(target_os = "android", no_main)]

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
