//! Port of `features/terminal/link2symlink/src/main/cpp/link2symlink.cpp`:
//! the path resolution and the decisions behind the `link`/`linkat` shims.
//!
//! The C++ shim never calls `link(2)`: once the source is verified it resolves
//! the source to an absolute path and creates a symbolic link instead
//! (`symlink` in `link`, `symlinkat` in `linkat`). The C ABI and the syscall
//! layer live in `lib.rs`; this module stays safe so it can be tested.

use std::ffi::{c_int, CString, OsStr};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

/// The size of the C `PATH_MAX` buffers.
pub const PATH_MAX: usize = 4096;

/// `EINVAL`, the errno the C sets for a NULL path argument.
const EINVAL: c_int = libc::EINVAL;

/// The C's `LOGI`: an informational line on stderr.
pub fn log_info(message: &str) {
    eprintln!("[link2symlink] INFO: {message}");
}

/// The C's `LOGE`: an error line on stderr.
pub fn log_error(message: &str) {
    eprintln!("[link2symlink] ERROR: {message}");
}

/// The C's `strerror(errno)`: std's text without its " (os error N)".
pub fn errno_message(errno: c_int) -> String {
    let message = std::io::Error::from_raw_os_error(errno).to_string();
    match message.split_once(" (os error ") {
        Some((text, _)) => text.to_owned(),
        None => message,
    }
}

/// Port of `resolve_to_absolute()` (`link2symlink.cpp:34`): `path` as an
/// absolute path, resolved against `dirfd` when it is relative.
///
/// The C writes into a `char out_path[PATH_MAX]` and always NUL-terminates, so
/// every result is truncated to `PATH_MAX - 1` bytes: a too-long path is
/// silently shortened instead of failing with ENAMETOOLONG.
///
/// - `AT_EMPTY_PATH` with an empty `path` reads `/proc/self/fd/<dirfd>`.
/// - an absolute `path` is copied as is.
/// - a relative `path` is appended to `getcwd()` when `dirfd` is `AT_FDCWD`,
///   else to `readlink("/proc/self/fd/<dirfd>")`; a '/' separates them unless
///   the base already ends with one.
///
/// `None` is the C's NULL `path` (`EINVAL`); a `readlink`/`getcwd` failure is
/// its errno.
pub fn resolve_to_absolute(
    dirfd: c_int,
    path: Option<&[u8]>,
    flags: c_int,
) -> Result<CString, c_int> {
    let Some(path) = path else {
        return Err(EINVAL);
    };

    // AT_EMPTY_PATH: the empty path names the descriptor itself.
    if flags & libc::AT_EMPTY_PATH != 0 && path.is_empty() {
        return to_c_string(read_link(format!("/proc/self/fd/{dirfd}").as_bytes())?);
    }

    // An absolute path is already resolved.
    if path.first() == Some(&b'/') {
        return to_c_string(path.to_vec());
    }

    let mut base = if dirfd == libc::AT_FDCWD {
        getcwd()?
    } else {
        read_link(format!("/proc/self/fd/{dirfd}").as_bytes())?
    };

    // The C's snprintf(out_path, PATH_MAX, "%s%s" or "%s/%s", base, path).
    if base.last() != Some(&b'/') {
        base.push(b'/');
    }
    base.extend_from_slice(path);
    to_c_string(base)
}

/// The C's `out_path[PATH_MAX - 1] = '\0'`: at most `PATH_MAX - 1` bytes, then
/// a C string. An interior NUL cannot come from a C path; `EINVAL` if it does.
fn to_c_string(mut path: Vec<u8>) -> Result<CString, c_int> {
    path.truncate(PATH_MAX - 1);
    CString::new(path).map_err(|_| EINVAL)
}

/// The C's `getcwd(base_path, sizeof(base_path))`: the working directory, or
/// `ERANGE` when it does not fit in `PATH_MAX` bytes (the C's failure).
fn getcwd() -> Result<Vec<u8>, c_int> {
    let cwd = std::env::current_dir().map_err(io_errno)?;
    let bytes = cwd.as_os_str().as_bytes();
    if bytes.len() >= PATH_MAX {
        return Err(libc::ERANGE);
    }
    Ok(bytes.to_vec())
}

/// The C's `readlink(path, buffer, size - 1)`: the link content, or its errno.
fn read_link(path: &[u8]) -> Result<Vec<u8>, c_int> {
    std::fs::read_link(Path::new(OsStr::from_bytes(path)))
        .map(|target| target.as_os_str().as_bytes().to_vec())
        .map_err(io_errno)
}

/// The errno std kept from a failed system call.
fn io_errno(error: std::io::Error) -> c_int {
    error.raw_os_error().unwrap_or(libc::EIO)
}

/// The `fstatat` flags of `linkat`: the C follows the source only when the
/// caller asked for `AT_SYMLINK_FOLLOW`, and passes `AT_EMPTY_PATH` through.
pub fn fstatat_flags(flags: c_int) -> c_int {
    let mut fstat_flags = 0;
    if flags & libc::AT_SYMLINK_FOLLOW == 0 {
        fstat_flags |= libc::AT_SYMLINK_NOFOLLOW;
    }
    if flags & libc::AT_EMPTY_PATH != 0 {
        fstat_flags |= libc::AT_EMPTY_PATH;
    }
    fstat_flags
}

/// The C's `AT_SYMLINK_FOLLOW` step of `linkat`: `realpath(target)`, or
/// `target` unchanged when it fails.
///
/// The C calls `realpath(target, final_target)` on a `PATH_MAX` buffer and
/// then copies with `strncpy`: glibc's `realpath` does not know that size and
/// can overflow it. Here the resolved path is truncated to `PATH_MAX - 1`
/// bytes instead.
pub fn follow_symlinks(target: CString) -> CString {
    let path = Path::new(OsStr::from_bytes(target.as_bytes()));
    match std::fs::canonicalize(path) {
        Ok(resolved) => to_c_string(resolved.as_os_str().as_bytes().to_vec()).unwrap_or(target),
        Err(_) => target,
    }
}

/// Whether a failed `link(2)`/`linkat(2)` is retried as a symlink: `EPERM`
/// (a filesystem or policy that refuses hard links), `EOPNOTSUPP` (no hard
/// links), `EXDEV` (across mounts) and `EMLINK` (link count limit).
///
/// The C++ shim never calls `link(2)` -- it always makes a symlink -- so this
/// is the decision it embodies, kept testable rather than a branch it takes.
pub fn should_fallback_to_symlink(errno: c_int) -> bool {
    matches!(
        errno,
        libc::EPERM | libc::EOPNOTSUPP | libc::EXDEV | libc::EMLINK
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::fd::AsRawFd;

    /// A descriptor on `/`, to resolve relative paths against a real dirfd.
    fn root_fd() -> std::fs::File {
        std::fs::File::open("/").expect("/ opens")
    }

    #[test]
    fn absolute_path_is_copied_as_is() {
        assert_eq!(
            resolve_to_absolute(libc::AT_FDCWD, Some(b"/usr/bin/tool"), 0).unwrap(),
            CString::new("/usr/bin/tool").unwrap()
        );
    }

    #[test]
    fn relative_path_resolves_against_the_dirfd() {
        let fd = root_fd();
        assert_eq!(
            resolve_to_absolute(fd.as_raw_fd(), Some(b"tmp/file"), 0).unwrap(),
            CString::new("/tmp/file").unwrap()
        );
    }

    #[test]
    fn relative_path_resolves_against_the_cwd() {
        let cwd = std::env::current_dir().unwrap();
        let mut expected = cwd.as_os_str().as_bytes().to_vec();
        if expected.last() != Some(&b'/') {
            expected.push(b'/');
        }
        expected.extend_from_slice(b"relative");
        assert_eq!(
            resolve_to_absolute(libc::AT_FDCWD, Some(b"relative"), 0)
                .unwrap()
                .as_bytes(),
            expected.as_slice()
        );
    }

    #[test]
    fn empty_path_with_at_empty_path_resolves_the_descriptor() {
        let fd = root_fd();
        let expected = std::fs::read_link(format!("/proc/self/fd/{}", fd.as_raw_fd())).unwrap();
        assert_eq!(
            resolve_to_absolute(fd.as_raw_fd(), Some(b""), libc::AT_EMPTY_PATH)
                .unwrap()
                .as_bytes(),
            expected.as_os_str().as_bytes()
        );
    }

    #[test]
    fn empty_path_without_at_empty_path_is_the_base_directory() {
        let fd = root_fd();
        assert_eq!(
            resolve_to_absolute(fd.as_raw_fd(), Some(b""), 0)
                .unwrap()
                .as_bytes(),
            b"/"
        );
    }

    #[test]
    fn nonexistent_dirfd_is_enoent() {
        // /proc/self/fd/<closed fd> does not exist: procfs reports ENOENT, not EBADF.
        assert_eq!(
            resolve_to_absolute(999_999, Some(b"file"), 0),
            Err(libc::ENOENT)
        );
    }

    #[test]
    fn null_path_is_einval() {
        assert_eq!(
            resolve_to_absolute(libc::AT_FDCWD, None, 0),
            Err(libc::EINVAL)
        );
    }

    #[test]
    fn too_long_absolute_path_is_truncated() {
        let mut path = vec![b'/'];
        path.extend(vec![b'a'; PATH_MAX + 10]);
        let resolved = resolve_to_absolute(libc::AT_FDCWD, Some(&path), 0).unwrap();
        assert_eq!(resolved.as_bytes().len(), PATH_MAX - 1);
        assert_eq!(resolved.as_bytes(), &path[..PATH_MAX - 1]);
    }

    #[test]
    fn too_long_relative_path_is_truncated() {
        let fd = root_fd();
        let name = vec![b'a'; PATH_MAX + 10];
        let resolved = resolve_to_absolute(fd.as_raw_fd(), Some(&name), 0).unwrap();
        assert_eq!(resolved.as_bytes().len(), PATH_MAX - 1);
    }

    #[test]
    fn fstatat_flags_follow_the_c() {
        assert_eq!(fstatat_flags(0), libc::AT_SYMLINK_NOFOLLOW);
        assert_eq!(fstatat_flags(libc::AT_SYMLINK_FOLLOW), 0);
        assert_eq!(
            fstatat_flags(libc::AT_EMPTY_PATH),
            libc::AT_SYMLINK_NOFOLLOW | libc::AT_EMPTY_PATH
        );
        assert_eq!(
            fstatat_flags(libc::AT_SYMLINK_FOLLOW | libc::AT_EMPTY_PATH),
            libc::AT_EMPTY_PATH
        );
    }

    #[test]
    fn follow_symlinks_keeps_the_target_when_realpath_fails() {
        let target = CString::new("/definitely/not/here").unwrap();
        assert_eq!(follow_symlinks(target.clone()), target);
    }

    #[test]
    fn symlink_fallback_covers_the_errnos_of_unsupported_hard_links() {
        for errno in [libc::EPERM, libc::EOPNOTSUPP, libc::EXDEV, libc::EMLINK] {
            assert!(should_fallback_to_symlink(errno), "errno {errno}");
        }
        for errno in [0, libc::ENOENT, libc::EEXIST, libc::EACCES] {
            assert!(!should_fallback_to_symlink(errno), "errno {errno}");
        }
    }
}
