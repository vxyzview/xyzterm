//! C ABI for `syscall/sysnum.c`: drop-in replacements with the original names and signatures, generated
//! by rust-anything from `rust-anything.json`. All of the crate's `unsafe` code lives in this file.

pub mod port;
pub mod sysnum;
pub mod tables;

/// `word_t detranslate_sysnum(Abi abi, Sysnum sysnum)` (`syscall/sysnum.c:104`).
#[cfg(not(feature = "shadow"))]
// SAFETY: exported under the C name it replaces: link it instead of the original object.
#[unsafe(no_mangle)]
pub extern "C" fn detranslate_sysnum(
    abi: std::ffi::c_int,
    sysnum: std::ffi::c_int,
) -> std::ffi::c_ulong {
    port::detranslate_sysnum(abi, sysnum)
}

/// `detranslate_sysnum` as `rust_anything_detranslate_sysnum`, for shadow builds beside the original.
// SAFETY: a name no C code defines.
#[unsafe(no_mangle)]
pub extern "C" fn rust_anything_detranslate_sysnum(
    abi: std::ffi::c_int,
    sysnum: std::ffi::c_int,
) -> std::ffi::c_ulong {
    port::detranslate_sysnum(abi, sysnum)
}

/// Whether the architecture of `abi` has a number for `sysnum`: a helper of
/// the port (`detranslate_sysnum` answering SYSCALL_AVOIDER).
pub fn has_arch_sysnum(abi: std::ffi::c_int, sysnum: sysnum::Sysnum) -> bool {
    port::has_arch_sysnum(abi, sysnum)
}

/// `translate_sysnum` as `rust_anything_translate_sysnum`, for shadow builds beside the
/// original.
#[cfg(feature = "shadow")]
// SAFETY: a name no C code defines.
#[unsafe(no_mangle)]
pub extern "C" fn rust_anything_translate_sysnum(
    abi: std::ffi::c_int,
    sysnum: std::ffi::c_ulong,
) -> std::ffi::c_int {
    port::translate_sysnum(abi, sysnum) as std::ffi::c_int
}
