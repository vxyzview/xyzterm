//! C ABI for `link2symlink.cpp`: drop-in replacements with the original names
//! and signatures. All of the crate's `unsafe` code lives in this file.

pub mod port;

use std::ffi::{c_char, c_int, CStr};
use std::mem::MaybeUninit;

#[cfg(target_os = "android")]
unsafe extern "C" {
    /// bionic's errno accessor.
    fn __errno() -> *mut c_int;
}

#[cfg(not(target_os = "android"))]
unsafe extern "C" {
    /// glibc/musl's errno accessor.
    fn __errno_location() -> *mut c_int;
}

/// This thread's `errno` cell.
#[cfg(target_os = "android")]
fn errno_cell() -> *mut c_int {
    // SAFETY: `__errno` returns this thread's valid errno cell.
    unsafe { __errno() }
}

/// This thread's `errno` cell.
#[cfg(not(target_os = "android"))]
fn errno_cell() -> *mut c_int {
    // SAFETY: `__errno_location` returns this thread's valid errno cell.
    unsafe { __errno_location() }
}

/// The C's `errno`: the last system call error of this thread.
fn errno() -> c_int {
    std::io::Error::last_os_error().raw_os_error().unwrap_or(0)
}

/// Writes the C's `errno`, as the C's failure paths do: formatting the log
/// line may have changed it, and callers read it after the return.
fn set_errno(value: c_int) {
    // SAFETY: the accessor above returns this thread's valid errno cell.
    unsafe { *errno_cell() = value };
}

/// A `const char *` argument as bytes; `None` for `NULL`.
fn c_str<'a>(ptr: *const c_char) -> Option<&'a [u8]> {
    if ptr.is_null() {
        return None;
    }

    // SAFETY: the C API takes NUL-terminated strings that stay valid for the call;
    // NULL is handled above.
    Some(unsafe { CStr::from_ptr(ptr) }.to_bytes())
}

/// A `const char *` argument as the C's `%s` would print it (`NULL` for null).
fn log_str(ptr: *const c_char) -> String {
    c_str(ptr).map_or_else(
        || "NULL".to_owned(),
        |bytes| String::from_utf8_lossy(bytes).into_owned(),
    )
}

/// The C's `LOGE(...); return -1;`: logs the errno, restores it, and fails.
fn fail(context: &str, errno: c_int) -> c_int {
    port::log_error(&format!(
        "{context} (errno: {errno}, {})",
        port::errno_message(errno)
    ));
    set_errno(errno);
    -1
}

/// The C's `link()`: verify the source, resolve it, and `symlink(2)` it.
fn link_impl(oldpath: *const c_char, newpath: *const c_char) -> c_int {
    port::log_info(&format!(
        "link: Intercepted call link(\"{}\", \"{}\")",
        log_str(oldpath),
        log_str(newpath)
    ));

    // Verify the source exists, without following a final symlink.
    let mut st = MaybeUninit::<libc::stat>::zeroed();
    // SAFETY: `st` points to a writable `struct stat`, and `oldpath` is the
    // caller's C string (NULL is rejected by the kernel with EFAULT, as in C).
    if unsafe {
        libc::fstatat(
            libc::AT_FDCWD,
            oldpath,
            st.as_mut_ptr(),
            libc::AT_SYMLINK_NOFOLLOW,
        )
    } != 0
    {
        return fail("link: Source file verification failed", errno());
    }

    let target = match port::resolve_to_absolute(libc::AT_FDCWD, c_str(oldpath), 0) {
        Ok(target) => target,
        Err(errno) => {
            port::log_error(&format!(
                "link: Failed to resolve path \"{}\" (errno: {errno}, {})",
                log_str(oldpath),
                port::errno_message(errno)
            ));
            set_errno(errno);
            return -1;
        }
    };

    port::log_info(&format!(
        "link: Redirecting to symlink(\"{}\", \"{}\")",
        target.to_string_lossy(),
        log_str(newpath)
    ));
    // SAFETY: `target` is a valid C string and `newpath` is the caller's C
    // string (NULL is rejected by the kernel with EFAULT, as in C).
    let ret = unsafe { libc::symlink(target.as_ptr(), newpath) };
    if ret == -1 {
        let errno = errno();
        port::log_error(&format!(
            "link: symlink failed (errno: {errno}, {})",
            port::errno_message(errno)
        ));
        set_errno(errno);
    } else {
        port::log_info("link: symlink succeeded");
    }
    ret
}

/// The C's `linkat()`: the `link()` flow with dirfds and flags.
fn linkat_impl(
    olddirfd: c_int,
    oldpath: *const c_char,
    newdirfd: c_int,
    newpath: *const c_char,
    flags: c_int,
) -> c_int {
    port::log_info(&format!(
        "linkat: Intercepted call linkat({olddirfd}, \"{}\", {newdirfd}, \"{}\", 0x{flags:x})",
        log_str(oldpath),
        log_str(newpath)
    ));

    // Verify the source exists, following it only when asked to.
    let mut st = MaybeUninit::<libc::stat>::zeroed();
    // SAFETY: `st` points to a writable `struct stat`, and `oldpath` is the
    // caller's C string (NULL is rejected by the kernel with EFAULT, as in C).
    if unsafe {
        libc::fstatat(
            olddirfd,
            oldpath,
            st.as_mut_ptr(),
            port::fstatat_flags(flags),
        )
    } != 0
    {
        return fail("linkat: Source file verification failed", errno());
    }

    let target = match port::resolve_to_absolute(olddirfd, c_str(oldpath), flags) {
        Ok(target) => target,
        Err(errno) => {
            port::log_error(&format!(
                "linkat: Failed to resolve oldpath (errno: {errno}, {})",
                port::errno_message(errno)
            ));
            set_errno(errno);
            return -1;
        }
    };

    let target = if flags & libc::AT_SYMLINK_FOLLOW != 0 {
        port::follow_symlinks(target)
    } else {
        target
    };

    port::log_info(&format!(
        "linkat: Redirecting to symlinkat(\"{}\", {newdirfd}, \"{}\")",
        target.to_string_lossy(),
        log_str(newpath)
    ));
    // SAFETY: `target` is a valid C string and `newpath` is the caller's C
    // string (NULL is rejected by the kernel with EFAULT, as in C).
    let ret = unsafe { libc::symlinkat(target.as_ptr(), newdirfd, newpath) };
    if ret == -1 {
        let errno = errno();
        port::log_error(&format!(
            "linkat: symlinkat failed (errno: {errno}, {})",
            port::errno_message(errno)
        ));
        set_errno(errno);
    } else {
        port::log_info("linkat: symlinkat succeeded");
    }
    ret
}

/// `int link(const char *oldpath, const char *newpath)` (`link2symlink.cpp:78`).
#[cfg(not(feature = "shadow"))]
// SAFETY: exported under the C name it replaces: link it instead of the original object.
#[unsafe(no_mangle)]
pub extern "C" fn link(oldpath: *const c_char, newpath: *const c_char) -> c_int {
    link_impl(oldpath, newpath)
}

/// `link` as `rust_anything_link`, for shadow builds beside the original.
// SAFETY: a name no C code defines.
#[unsafe(no_mangle)]
pub extern "C" fn rust_anything_link(oldpath: *const c_char, newpath: *const c_char) -> c_int {
    link_impl(oldpath, newpath)
}

/// `int linkat(int olddirfd, const char *oldpath, int newdirfd, const char
/// *newpath, int flags)` (`link2symlink.cpp:105`).
#[cfg(not(feature = "shadow"))]
// SAFETY: exported under the C name it replaces: link it instead of the original object.
#[unsafe(no_mangle)]
pub extern "C" fn linkat(
    olddirfd: c_int,
    oldpath: *const c_char,
    newdirfd: c_int,
    newpath: *const c_char,
    flags: c_int,
) -> c_int {
    linkat_impl(olddirfd, oldpath, newdirfd, newpath, flags)
}

/// `linkat` as `rust_anything_linkat`, for shadow builds beside the original.
// SAFETY: a name no C code defines.
#[unsafe(no_mangle)]
pub extern "C" fn rust_anything_linkat(
    olddirfd: c_int,
    oldpath: *const c_char,
    newdirfd: c_int,
    newpath: *const c_char,
    flags: c_int,
) -> c_int {
    linkat_impl(olddirfd, oldpath, newdirfd, newpath, flags)
}
