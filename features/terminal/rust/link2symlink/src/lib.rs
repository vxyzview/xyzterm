//! link2symlink — LD_PRELOAD shim that turns `link(2)`/`linkat(2)` into
//! symlink creation, because the Android storage sandbox refuses hard links
//! across the paths termux-style guests use.
//!
//! Ported from `link2symlink.cpp`. Behavior, including the absolute-target
//! rewrite and the log messages, is kept identical.

use std::ffi::{CStr, CString};

const PATH_MAX: usize = 4096;

// Kept local on purpose: the C original defines them when the platform
// headers do not (old NDK levels).
const AT_EMPTY_PATH: libc::c_int = 0x1000;
const AT_SYMLINK_FOLLOW: libc::c_int = 0x400;

#[cfg(target_os = "android")]
#[link(name = "log")]
extern "C" {
    fn __android_log_print(
        prio: libc::c_int,
        tag: *const libc::c_char,
        fmt: *const libc::c_char,
        ...
    ) -> libc::c_int;
}

#[cfg(target_os = "android")]
const ANDROID_LOG_INFO: libc::c_int = 4;
#[cfg(target_os = "android")]
const ANDROID_LOG_ERROR: libc::c_int = 6;
#[cfg(target_os = "android")]
const LOG_TAG: &[u8] = b"link2symlink\0";

#[cfg(target_os = "android")]
fn log_line(prio: libc::c_int, prefix: &str, message: &str) {
    // The C macros expand to a printf format with a literal newline in it.
    let text = format!("{prefix}{message}");
    let fmt = c"%s";
    if let Ok(c_text) = CString::new(text) {
        unsafe {
            __android_log_print(
                prio,
                LOG_TAG.as_ptr().cast(),
                fmt.as_ptr(),
                c_text.as_ptr(),
            );
        }
    }
}

#[cfg(not(target_os = "android"))]
fn log_line(_prio: libc::c_int, prefix: &str, message: &str) {
    eprintln!("{prefix}{message}");
}

fn info(message: &str) {
    #[cfg(target_os = "android")]
    log_line(ANDROID_LOG_INFO, "[link2symlink] INFO: ", message);
    #[cfg(not(target_os = "android"))]
    log_line(0, "[link2symlink] INFO: ", message);
}

fn error(message: &str) {
    #[cfg(target_os = "android")]
    log_line(ANDROID_LOG_ERROR, "[link2symlink] ERROR: ", message);
    #[cfg(not(target_os = "android"))]
    log_line(0, "[link2symlink] ERROR: ", message);
}

unsafe fn errno_location() -> *mut libc::c_int {
    #[cfg(target_os = "android")]
    {
        libc::__errno()
    }
    #[cfg(not(target_os = "android"))]
    {
        libc::__errno_location()
    }
}

unsafe fn errno() -> libc::c_int {
    *errno_location()
}

unsafe fn set_errno(value: libc::c_int) {
    unsafe { *errno_location() = value };
}

unsafe fn errno_text(code: libc::c_int) -> String {
    let ptr = libc::strerror(code);
    if ptr.is_null() {
        return format!("Unknown error {code}");
    }
    CStr::from_ptr(ptr).to_string_lossy().into_owned()
}

unsafe fn c_string(ptr: *const libc::c_char) -> String {
    if ptr.is_null() {
        "(null)".to_owned()
    } else {
        CStr::from_ptr(ptr).to_string_lossy().into_owned()
    }
}

/// `strncpy(dst, src, max)` followed by a terminating NUL at `max`, matching
/// the original's buffer discipline (silent truncation).
unsafe fn copy_c_str(dst: &mut [u8; PATH_MAX], src: *const libc::c_char) {
    let bytes = CStr::from_ptr(src).to_bytes();
    let len = bytes.len().min(PATH_MAX - 1);
    dst[..len].copy_from_slice(&bytes[..len]);
    dst[len] = 0;
}

/// Copy the bytes of a Rust string into a PATH_MAX buffer, `snprintf` style:
/// at most PATH_MAX-1 bytes and always NUL terminated.
fn copy_bytes(dst: &mut [u8; PATH_MAX], bytes: &[u8]) {
    let len = bytes.len().min(PATH_MAX - 1);
    dst[..len].copy_from_slice(&bytes[..len]);
    dst[len] = 0;
}

fn c_bytes(buf: &[u8; PATH_MAX]) -> &[u8] {
    buf.iter().position(|&b| b == 0).map_or(buf, |n| &buf[..n])
}

unsafe fn readlink_into(path: *const libc::c_char, out: &mut [u8]) -> libc::ssize_t {
    libc::readlink(path, out.as_mut_ptr().cast(), out.len())
}

/// Resolve `path` to an absolute path for the symlink target.
///
/// * `AT_EMPTY_PATH` with an empty path resolves the `dirfd` itself through
///   `/proc/self/fd`.
/// * An absolute path is copied as is.
/// * Anything else is joined to the current directory (or to `dirfd`).
unsafe fn resolve_to_absolute(
    dirfd: libc::c_int,
    path: *const libc::c_char,
    flags: libc::c_int,
    out_path: &mut [u8; PATH_MAX],
) -> libc::c_int {
    if path.is_null() {
        set_errno(libc::EINVAL);
        return -1;
    }

    // Handle AT_EMPTY_PATH: if path is empty, reference the fd directly.
    if (flags & AT_EMPTY_PATH) != 0 && *path == 0 {
        let fd_path = CString::new(format!("/proc/self/fd/{dirfd}")).unwrap_or_default();
        let len = readlink_into(fd_path.as_ptr(), &mut out_path[..PATH_MAX - 1]);
        if len == -1 {
            return -1;
        }
        out_path[len as usize] = 0;
        return 0;
    }

    // If path is already absolute, just copy it.
    if *path == b'/' as libc::c_char {
        copy_c_str(out_path, path);
        return 0;
    }

    let mut base_path = [0u8; PATH_MAX];
    if dirfd == libc::AT_FDCWD {
        if libc::getcwd(base_path.as_mut_ptr().cast(), PATH_MAX).is_null() {
            return -1;
        }
    } else {
        let fd_path = CString::new(format!("/proc/self/fd/{dirfd}")).unwrap_or_default();
        let len = readlink_into(fd_path.as_ptr(), &mut base_path[..PATH_MAX - 1]);
        if len == -1 {
            return -1;
        }
        base_path[len as usize] = 0;
    }

    // Concatenate base_path and path.
    let base = c_bytes(&base_path);
    let mut joined = Vec::with_capacity(base.len() + 1 + 1024);
    joined.extend_from_slice(base);
    if base.last() != Some(&b'/') {
        joined.push(b'/');
    }
    joined.extend_from_slice(CStr::from_ptr(path).to_bytes());
    copy_bytes(out_path, &joined);

    0
}

/// `link(2)` replacement: create `newpath` as a symlink to the absolute form
/// of `oldpath`.
#[no_mangle]
pub unsafe extern "C" fn link(
    oldpath: *const libc::c_char,
    newpath: *const libc::c_char,
) -> libc::c_int {
    info(&format!(
        "link: Intercepted call link(\"{}\", \"{}\")",
        c_string(oldpath),
        c_string(newpath)
    ));

    // Verify source exists.
    let mut st: libc::stat = std::mem::zeroed();
    if libc::fstatat(libc::AT_FDCWD, oldpath, &mut st, libc::AT_SYMLINK_NOFOLLOW) != 0 {
        let code = errno();
        error(&format!(
            "link: Source file verification failed (errno: {}, {})",
            code,
            errno_text(code)
        ));
        return -1;
    }

    let mut target = [0u8; PATH_MAX];
    if resolve_to_absolute(libc::AT_FDCWD, oldpath, 0, &mut target) != 0 {
        let code = errno();
        error(&format!(
            "link: Failed to resolve path \"{}\" (errno: {}, {})",
            c_string(oldpath),
            code,
            errno_text(code)
        ));
        return -1;
    }

    info(&format!(
        "link: Redirecting to symlink(\"{}\", \"{}\")",
        String::from_utf8_lossy(c_bytes(&target)),
        c_string(newpath)
    ));
    let ret = libc::symlink(target.as_ptr().cast(), newpath);
    if ret == -1 {
        let code = errno();
        error(&format!(
            "link: symlink failed (errno: {}, {})",
            code,
            errno_text(code)
        ));
    } else {
        info("link: symlink succeeded");
    }
    ret
}

/// `linkat(2)` replacement. The target is always written as an absolute
/// symlink, resolved from `olddirfd` (or the process cwd for `AT_FDCWD`).
#[no_mangle]
pub unsafe extern "C" fn linkat(
    olddirfd: libc::c_int,
    oldpath: *const libc::c_char,
    newdirfd: libc::c_int,
    newpath: *const libc::c_char,
    flags: libc::c_int,
) -> libc::c_int {
    info(&format!(
        "linkat: Intercepted call linkat({}, \"{}\", {}, \"{}\", 0x{:x})",
        olddirfd,
        c_string(oldpath),
        newdirfd,
        c_string(newpath),
        flags
    ));

    // Verify source exists.
    let mut st: libc::stat = std::mem::zeroed();
    let mut fstat_flags = 0;
    if (flags & AT_SYMLINK_FOLLOW) == 0 {
        fstat_flags |= libc::AT_SYMLINK_NOFOLLOW;
    }
    if (flags & AT_EMPTY_PATH) != 0 {
        fstat_flags |= AT_EMPTY_PATH;
    }
    if libc::fstatat(olddirfd, oldpath, &mut st, fstat_flags) != 0 {
        let code = errno();
        error(&format!(
            "linkat: Source file verification failed (errno: {}, {})",
            code,
            errno_text(code)
        ));
        return -1;
    }

    let mut target = [0u8; PATH_MAX];
    if resolve_to_absolute(olddirfd, oldpath, flags, &mut target) != 0 {
        let code = errno();
        error(&format!(
            "linkat: Failed to resolve oldpath (errno: {}, {})",
            code,
            errno_text(code)
        ));
        return -1;
    }

    if (flags & AT_SYMLINK_FOLLOW) != 0 {
        let mut final_target = [0u8; PATH_MAX];
        if !libc::realpath(target.as_ptr().cast(), final_target.as_mut_ptr().cast()).is_null() {
            copy_c_str(&mut target, final_target.as_ptr().cast());
        }
    }

    info(&format!(
        "linkat: Redirecting to symlinkat(\"{}\", {}, \"{}\")",
        String::from_utf8_lossy(c_bytes(&target)),
        newdirfd,
        c_string(newpath)
    ));
    let ret = libc::symlinkat(target.as_ptr().cast(), newdirfd, newpath);
    if ret == -1 {
        let code = errno();
        error(&format!(
            "linkat: symlinkat failed (errno: {}, {})",
            code,
            errno_text(code)
        ));
    } else {
        info("linkat: symlinkat succeeded");
    }
    ret
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::CStr;
    use std::path::PathBuf;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            let mut path = std::env::temp_dir();
            path.push(format!(
                "l2s-{tag}-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            std::fs::create_dir_all(&path).unwrap();
            TempDir(path)
        }

        fn file(&self, name: &str) -> PathBuf {
            let p = self.0.join(name);
            std::fs::write(&p, b"x").unwrap();
            p
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn c(path: &std::path::Path) -> CString {
        CString::new(path.to_str().unwrap()).unwrap()
    }

    #[test]
    fn link_creates_symlink_to_absolute_target() {
        let dir = TempDir::new("link");
        let src = dir.file("src");
        let dst = dir.0.join("dst");
        let (csrc, cdst) = (c(&src), c(&dst));
        let ret = unsafe { link(csrc.as_ptr(), cdst.as_ptr()) };
        assert_eq!(ret, 0, "errno={}", unsafe { errno() });
        let meta = std::fs::symlink_metadata(&dst).unwrap();
        assert!(meta.file_type().is_symlink());
        assert_eq!(std::fs::read_link(&dst).unwrap(), src);
        assert!(std::fs::metadata(&dst).unwrap().is_file());
    }

    #[test]
    fn link_fails_when_source_missing() {
        let dir = TempDir::new("missing");
        let src = dir.0.join("nope");
        let dst = dir.0.join("dst");
        let (csrc, cdst) = (c(&src), c(&dst));
        let ret = unsafe { link(csrc.as_ptr(), cdst.as_ptr()) };
        assert_eq!(ret, -1);
        assert_eq!(unsafe { errno() }, libc::ENOENT);
        assert!(!dst.exists());
    }

    #[test]
    fn linkat_resolves_relative_to_dirfd() {
        let dir = TempDir::new("linkat");
        let src = dir.file("sub");
        let dst = dir.0.join("dst");
        let name = CString::new("sub").unwrap();
        let cdst = c(&dst);
        let dirfd = unsafe {
            libc::open(
                c(&dir.0).as_ptr(),
                libc::O_DIRECTORY | libc::O_RDONLY,
            )
        };
        assert!(dirfd >= 0);
        let ret = unsafe { linkat(dirfd, name.as_ptr(), libc::AT_FDCWD, cdst.as_ptr(), 0) };
        unsafe { libc::close(dirfd) };
        assert_eq!(ret, 0, "errno={}", unsafe { errno() });
        assert_eq!(std::fs::read_link(&dst).unwrap(), src);
    }

    #[test]
    fn linkat_empty_path_links_the_fd_itself() {
        let dir = TempDir::new("emptypath");
        let src = dir.file("src");
        let dst = dir.0.join("dst");
        let src_fd = unsafe { libc::open(c(&src).as_ptr(), libc::O_RDONLY) };
        assert!(src_fd >= 0);
        let empty = CString::new("").unwrap();
        let cdst = c(&dst);
        let ret = unsafe {
            linkat(
                src_fd,
                empty.as_ptr(),
                libc::AT_FDCWD,
                cdst.as_ptr(),
                AT_EMPTY_PATH,
            )
        };
        unsafe { libc::close(src_fd) };
        assert_eq!(ret, 0, "errno={}", unsafe { errno() });
        let target = std::fs::read_link(&dst).unwrap();
        assert_eq!(target, src);
    }

    #[test]
    fn linkat_follow_resolves_realpath() {
        let dir = TempDir::new("follow");
        let src = dir.file("src");
        let mid = dir.0.join("mid");
        std::os::unix::fs::symlink(&src, &mid).unwrap();
        let dst = dir.0.join("dst");
        let cmid = c(&mid);
        let cdst = c(&dst);
        let ret = unsafe {
            linkat(
                libc::AT_FDCWD,
                cmid.as_ptr(),
                libc::AT_FDCWD,
                cdst.as_ptr(),
                AT_SYMLINK_FOLLOW,
            )
        };
        assert_eq!(ret, 0, "errno={}", unsafe { errno() });
        assert_eq!(std::fs::read_link(&dst).unwrap(), src);
    }

    #[test]
    fn resolve_rejects_null_path() {
        let mut out = [0u8; PATH_MAX];
        let ret = unsafe { resolve_to_absolute(libc::AT_FDCWD, std::ptr::null(), 0, &mut out) };
        assert_eq!(ret, -1);
        assert_eq!(unsafe { errno() }, libc::EINVAL);
    }

    #[test]
    fn absolute_path_is_copied_verbatim() {
        let mut out = [0u8; PATH_MAX];
        let path = CString::new("/a/b/c").unwrap();
        let ret = unsafe { resolve_to_absolute(libc::AT_FDCWD, path.as_ptr(), 0, &mut out) };
        assert_eq!(ret, 0);
        assert_eq!(unsafe { CStr::from_ptr(out.as_ptr().cast()) }.to_bytes(), b"/a/b/c");
    }
}
