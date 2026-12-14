//! Port of `translate_open_path()` and `canonicalize_mount_target()`
//! (`syscall/enter.c`), the two path helpers of the enter stage that nothing
//! else in `path-string-rs` covers yet.

#![forbid(unsafe_code)]

use crate::{Type, open_derefs_final};

/// What `translate_open_path()` needs from the tracee and its namespace.
pub trait OpenPathTracee {
    /// `set_sysarg_path(tracee, path, reg)`: write the path argument, or
    /// -errno.
    fn set_sysarg_path(&mut self, path: &[u8]) -> Result<(), i32>;
    /// `translate_path2(tracee, dir_fd, path, reg, type)`: the plain
    /// translation, or -errno.
    fn translate_path2(&mut self, dir_fd: i32, path: &[u8], kind: Type) -> Result<Vec<u8>, i32>;
    /// `translate_path_guest(tracee, host_path, guest_path, dir_fd, path,
    /// deref_final)`: both paths, or -errno.
    fn translate_path_guest(
        &mut self,
        dir_fd: i32,
        path: &[u8],
        deref_final: bool,
    ) -> Result<(Vec<u8>, Vec<u8>), i32>;
    /// `deref_fd_link(tracee, guest_path, NULL)`: -errno on error.
    fn deref_fd_link(&mut self, guest_path: &mut Vec<u8>) -> Result<i32, i32>;
    /// `tracee->opened_guest_path = guest_path` (NULL for none).
    fn set_opened_guest_path(&mut self, guest_path: Option<&[u8]>);
    /// `tracee->sysexit_pending = true`.
    fn set_sysexit_pending(&mut self);
    /// `tracee->restart_how = PTRACE_SYSCALL`.
    fn set_restart_how_syscall(&mut self);
}

/// Port of `translate_open_path()`: translate the `path` argument of the
/// open(2)-like syscall the tracee is entering, with the open `flags`.
/// When `remember` is true, the descriptor the syscall returns is
/// remembered along with the guest path it was opened through, at the exit
/// stage.
///
/// Returns -errno on error, 0 otherwise.
pub fn translate_open_path<T: OpenPathTracee>(
    tracee: &mut T,
    dir_fd: i32,
    path: &[u8],
    flags: u64,
    remember: bool,
) -> Result<(), i32> {
    // TALLOC_FREE(tracee->opened_guest_path)
    tracee.set_opened_guest_path(None);

    let deref_final = open_derefs_final(flags);

    if !remember {
        let kind = if deref_final {
            Type::Regular
        } else {
            Type::Symlink
        };
        let translated = tracee.translate_path2(dir_fd, path, kind)?;
        return tracee.set_sysarg_path(&translated);
    }

    // Special case where the argument was NULL.
    if path.is_empty() {
        return Ok(());
    }

    let (host_path, mut guest_path) = tracee.translate_path_guest(dir_fd, path, deref_final)?;

    tracee.set_sysarg_path(&host_path)?;

    // Not remembering a descriptor is harmless.
    if guest_path.is_empty() {
        return Ok(());
    }

    // Opened through "/proc/self/fd/<FD>", it refers to the same file as the
    // descriptor <FD>.
    let _ = tracee.deref_fd_link(&mut guest_path);

    tracee.set_opened_guest_path(Some(&guest_path));

    // The descriptor is only known at the exit stage.
    tracee.set_sysexit_pending();
    tracee.set_restart_how_syscall();
    Ok(())
}

/// Port of `canonicalize_mount_target()`: the guest path of `user_path`,
/// canonicalized in the guest namespace, then with its final
/// "/proc/pid/fd/N" component dereferenced. `guest_canonicalize` is
/// `guest_canonicalize(tracee, user_path, guest_path)`, the guest path or
/// -errno; the dereference failure is ignored, as the C does with a
/// `deref_fd_link()` error that is not a translation one.
pub fn canonicalize_mount_target<T, C>(
    tracee: &mut T,
    user_path: &[u8],
    guest_canonicalize: C,
) -> Result<Vec<u8>, i32>
where
    T: OpenPathTracee,
    C: FnOnce(&[u8]) -> Result<Vec<u8>, i32>,
{
    let mut guest_path = guest_canonicalize(user_path)?;
    let _ = tracee.deref_fd_link(&mut guest_path);
    Ok(guest_path)
}
