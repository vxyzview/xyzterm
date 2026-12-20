//! Path string helpers from proot's `path/path.c`, reproduced byte for byte
//! (`detranslate_path()` is here too, over a [`DetranslateHost`], with the
//! `fd_paths[]` table it consults, [`FdPaths`]):
//! (including their corners: `/bin` with the old prefix `/` becomes `bin`).

/// The size of the C `PATH_MAX` buffers.
pub const PATH_MAX: usize = 4096;

/// Port of `chop_finality()`: drop a final "/" or "/.", so the path can be
/// used as a binding key. An empty path and "/" keep their meaning.
///
/// Done on the string, not byte by byte: '/' and '.' are ASCII, so a UTF-8
/// path can only end with them as whole characters, and slicing them off
/// keeps every other byte unchanged (the C works on bytes; the result is the
/// same, but non-ASCII bytes are not re-encoded).
pub fn chop_finality(path: &str) -> String {
    let length = path.len();

    if length >= 2 && path.ends_with("/.") {
        path[..if length > 2 { length - 2 } else { 1 }].to_string()
    } else if length > 1 && path.ends_with('/') {
        path[..length - 1].to_string()
    } else {
        path.to_string()
    }
}

/// Port of `join_paths()` for two or three paths (the C is variadic): the
/// concatenation of the paths, with one separator in between when needed, or
/// `Err(-ENAMETOOLONG)` when it does not fit a `PATH_MAX` buffer. `None`
/// parts are skipped, as the C does.
pub fn join_paths(paths: &[Option<&str>]) -> Result<String, i32> {
    let byte_paths: Vec<Option<&[u8]>> = paths.iter().map(|path| path.map(str::as_bytes)).collect();
    let joined = join_paths_bytes(&byte_paths)?;
    // The inputs are UTF-8 and joining only copies them, so this cannot fail.
    String::from_utf8(joined).map_err(|_| -36 /* -ENAMETOOLONG */)
}

/// Port of `join_paths()` (the variadic C) over byte paths: the same
/// concatenation and the same `-ENAMETOOLONG` checks as [`join_paths`], for
/// paths that are not UTF-8. `None` parts are skipped.
pub fn join_paths_bytes(paths: &[Option<&[u8]>]) -> Result<Vec<u8>, i32> {
    let mut result: Vec<u8> = Vec::new();
    let mut status = 0;

    for path in paths.iter().flatten() {
        let path_length = path.len();
        let length = result.len();

        // A new path separator is needed.
        if length > 0 && !result.ends_with(b"/") && !path.starts_with(b"/") {
            if length + path_length + 1 + 1 >= PATH_MAX {
                status = -36; // -ENAMETOOLONG
                break;
            }
            result.push(b'/');
            result.extend_from_slice(path);
        }
        // There are already two path separators.
        else if length > 0 && result.ends_with(b"/") && path.starts_with(b"/") {
            if length + path_length - 1 + 1 >= PATH_MAX {
                status = -36; // -ENAMETOOLONG
                break;
            }
            result.extend_from_slice(&path[1..]);
        }
        // There's already one path separator, or result is empty.
        else {
            if length + path_length + 1 >= PATH_MAX {
                status = -36; // -ENAMETOOLONG
                break;
            }
            result.extend_from_slice(path);
        }

        status = 0;
    }

    if status < 0 {
        return Err(status);
    }
    Ok(result)
}

/// Port of `substitute_path_prefix()`: replace the first `old_prefix_length`
/// bytes of `path` with `new_prefix`, returning the new length, or
/// `Err(-ENAMETOOLONG)` when the result would not fit a `PATH_MAX` buffer.
pub fn substitute_path_prefix(
    path: &[u8],
    old_prefix_length: usize,
    new_prefix: &[u8],
) -> Result<Vec<u8>, i32> {
    let path_length = path.len();
    let new_prefix_length = new_prefix.len();
    assert!(old_prefix_length < PATH_MAX);
    assert!(new_prefix_length < PATH_MAX);

    let out: Vec<u8> = if new_prefix_length == 1 {
        // Special case: "/foo" -> "/": "/foo/bin" becomes "/bin", not "//bin".
        let new_length = path_length - old_prefix_length;
        if new_length != 0 {
            path[old_prefix_length..].to_vec()
        } else {
            // Special case: "/".
            b"/".to_vec()
        }
    } else if old_prefix_length == 1 {
        // Special case: "/" -> "/foo": "/bin" becomes "/foo/bin", not "/foobin".
        let new_length = new_prefix_length + path_length;
        if new_length >= PATH_MAX {
            return Err(-36); // -ENAMETOOLONG
        }
        if path_length > 1 {
            let mut out = new_prefix.to_vec();
            out.extend_from_slice(path);
            out
        } else {
            // Special case: "/".
            new_prefix.to_vec()
        }
    } else {
        // Generic case.
        let new_length = path_length - old_prefix_length + new_prefix_length;
        if new_length >= PATH_MAX {
            return Err(-36); // -ENAMETOOLONG
        }
        let mut out = new_prefix.to_vec();
        out.extend_from_slice(&path[old_prefix_length..]);
        out
    };

    assert!(out.len() < PATH_MAX);
    Ok(out)
}

/// The two answers of the C `compare_paths()` this module needs.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Comparison {
    PathsAreEqual,
    Path1IsPrefix,
    Other,
}

/// Port of `compare_paths()` (`path/path.c`): both paths canonical, the
/// trailing slash ignored, compared up to the shorter one.
pub fn compare_paths(path1: &[u8], path2: &[u8]) -> Comparison {
    fn trim(path: &[u8]) -> &[u8] {
        match path.split_last() {
            Some((&b'/', rest)) => rest,
            _ => path,
        }
    }
    // The C checks the lengths before removing the trailing '/', so "/"
    // (length 1) is still compared, as a prefix of anything.
    if path1.is_empty() || path2.is_empty() {
        return Comparison::Other;
    }
    let (path1, path2) = (trim(path1), trim(path2));

    let length_min = path1.len().min(path2.len());
    let sentinel = if path1.len() < path2.len() {
        path2.get(length_min).copied().unwrap_or(0)
    } else {
        path1.get(length_min).copied().unwrap_or(0)
    };
    if sentinel != b'/' && sentinel != 0 {
        return Comparison::Other;
    }
    if path1[..length_min] != path2[..length_min] {
        return Comparison::Other;
    }

    if path1.len() == path2.len() {
        Comparison::PathsAreEqual
    } else if path1.len() < path2.len() {
        Comparison::Path1IsPrefix
    } else {
        Comparison::Other
    }
}

/// The root-stripping tail of `detranslate_path()`: turn the host `path`
/// into a guest path by removing `root` in front of it.
///
/// Returns the C length (including the NUL) on success, 0 when the path is
/// not under the root and needs no check, or `-EPERM` (as -1, the C value)
/// when it is not under the root and `sanity_check` asks that it must be.
///
/// Checked against the C on a root that is "/", a prefix of the path, equal
/// to it, or unrelated; the C aborts when `root` is empty, since
/// `compare_paths()` asserts non-empty paths.
pub fn strip_root(path: &mut Vec<u8>, root: &[u8], sanity_check: bool) -> Result<usize, i32> {
    assert!(!root.is_empty(), "the C asserts non-empty paths");
    match compare_paths(root, path) {
        Comparison::Path1IsPrefix => {
            // Remove the leading part, that is, the "root".
            let mut prefix_length = root.len();
            // Special case when path to the guest rootfs == "/".
            if prefix_length == 1 {
                prefix_length = 0;
            }
            let new_length = path.len() - prefix_length;
            path.drain(..prefix_length);
            Ok(new_length + 1)
        }
        Comparison::PathsAreEqual => {
            // Special case when path == root.
            *path = b"/".to_vec();
            Ok(2)
        }
        _ if sanity_check => Err(-1), // -EPERM
        _ => Ok(0),
    }
}

/// Port of `belongs_to_guestfs()`: whether the host path is in the guest
/// rootfs, that is, not from a binding: it is the root or below it.
pub fn belongs_to_guestfs(root: &[u8], host_path: &[u8]) -> bool {
    matches!(
        compare_paths(root, host_path),
        Comparison::PathsAreEqual | Comparison::Path1IsPrefix
    )
}

/// The C `FD_PATHS_SIZE`: the number of descriptors whose guest path is
/// remembered.
pub const FD_PATHS_SIZE: usize = 64;

/// One entry of the C `fd_paths[]`: the guest path the descriptor `fd` of
/// the process `pid` was opened through, where the bindings lead it, and the
/// host path the kernel reports for it.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct FdPathEntry {
    pub pid: i32,
    pub fd: i32,
    /// The path the tracee opened, canonicalized.
    pub guest: Vec<u8>,
    /// Where the bindings lead `guest`.
    pub translated: Vec<u8>,
    /// The host path the kernel reports.
    pub host: Vec<u8>,
}

/// The C `fd_paths[]` and its `fd_paths_next` / `fd_paths_count` statics:
/// a ring of the last [`FD_PATHS_SIZE`] remembered descriptors.
///
/// Entries live as long as PRoot does: descriptors outlive the process that
/// opened them. A closed descriptor number comes to refer to a file again,
/// so an entry is only used for the very descriptor of the very process that
/// opened it, as long as it refers to the same host path and its guest path
/// still leads there (see [`PathFdHost::recall_fd_path`]).
#[derive(Default)]
pub struct FdPaths {
    entries: Vec<Option<FdPathEntry>>,
    next: usize,
    /// Entries in use.
    count: usize,
}

impl FdPaths {
    pub fn new() -> FdPaths {
        FdPaths {
            entries: (0..FD_PATHS_SIZE).map(|_| None).collect(),
            next: 0,
            count: 0,
        }
    }

    /// A copy of the table, for a caller that needs it while a host borrows
    /// the live one (the app's `FsHost` owns a `RefMut` of it).
    pub fn snapshot(&self) -> FdPaths {
        FdPaths {
            entries: self.entries.clone(),
            next: self.next,
            count: self.count,
        }
    }

    /// The entries in use, as the C's `fd_paths_count`.
    pub fn count(&self) -> usize {
        self.count
    }

    /// The entry at `index`, if any.
    pub fn get(&self, index: usize) -> Option<&FdPathEntry> {
        self.entries.get(index).and_then(|entry| entry.as_ref())
    }

    /// Empty the `index`-th entry, as `clear_fd_path()`.
    fn clear(&mut self, index: usize) {
        if self.entries[index].take().is_some() {
            self.count -= 1;
        }
    }

    /// Port of `forget_fd_path()`: forget the guest path the descriptor `fd`
    /// of the process `pid` was opened through, as it's closed, or the ones
    /// of all its descriptors if `fd` is negative.
    pub fn forget(&mut self, pid: i32, fd: i32) {
        for index in 0..self.entries.len() {
            if self.entries[index]
                .as_ref()
                .is_some_and(|entry| entry.pid == pid && (fd < 0 || entry.fd == fd))
            {
                self.clear(index);
            }
        }
    }

    /// Port of `forget_closed_fd_paths()`: forget the guest paths of the
    /// descriptors of the process `pid` that aren't open anymore, or that
    /// refer to another host path now. This has to be done before this
    /// process opens a file: the new descriptor may get the number of one it
    /// closed meanwhile, and close(2) isn't traced.
    ///
    /// `readlink_proc_pid_fd` is the kernel's host path for a descriptor,
    /// `Err(-errno)` when it can't be read.
    pub fn forget_closed<H: FdPathHost>(&mut self, host: &H, pid: i32) {
        if self.count == 0 {
            return;
        }

        let mut real_path = Vec::new();
        for index in 0..self.entries.len() {
            let Some(entry) = &self.entries[index] else {
                continue;
            };
            if entry.pid != pid {
                continue;
            }

            real_path.clear();
            if host
                .readlink_proc_pid_fd(pid, entry.fd, &mut real_path)
                .is_ok()
                && real_path == entry.host
            {
                continue;
            }

            self.clear(index);
        }
    }

    /// Port of `remember_fd_path()`: remember that the descriptor `fd` of the
    /// process `pid` was opened through `guest_path`, a canonicalized guest
    /// path, with the bindings of `host`.
    ///
    /// `substitute_binding_guest` is `substitute_binding(tracee, GUEST,
    /// path)`, the C's status (0 for a symmetric binding, 1 when changed,
    /// -errno when no binding matches); `readlink_proc_pid_fd` is the kernel's
    /// host path for the descriptor. An entry is only remembered when both
    /// succeed and the host path is absolute.
    pub fn remember<H: FdPathHost>(&mut self, host: &H, pid: i32, fd: i32, guest_path: &[u8]) {
        let mut translated_path = guest_path.to_vec();
        let mut real_path = Vec::new();

        // Reuse the entry of this very descriptor, if any: it's stale.
        let existing = self.entries.iter().position(|entry| {
            entry
                .as_ref()
                .is_some_and(|entry| entry.pid == pid && entry.fd == fd)
        });
        let slot = match existing {
            Some(slot) => slot,
            None => {
                let slot = self.next;
                self.next = (self.next + 1) % FD_PATHS_SIZE;
                slot
            }
        };

        let remembered = host.substitute_binding_guest(&mut translated_path).is_ok()
            && host.readlink_proc_pid_fd(pid, fd, &mut real_path).is_ok()
            && real_path.first() == Some(&b'/');

        self.clear(slot);

        self.entries[slot] = if remembered {
            self.count += 1;
            Some(FdPathEntry {
                pid,
                fd,
                guest: guest_path.to_vec(),
                translated: translated_path,
                host: real_path,
            })
        } else {
            None
        };
    }
}

/// What [`FdPaths::remember`] and [`PathFdHost::recall_fd_path`] need from
/// the C `tracee`: its bindings and the kernel's view of a descriptor.
pub trait FdPathHost {
    /// `substitute_binding(tracee, GUEST, path)`: `Ok(0)` for a symmetric
    /// binding (no substitution), `Ok(1)` when the path changed, `Err(-errno)`
    /// when no binding matches.
    fn substitute_binding_guest(&self, path: &mut Vec<u8>) -> Result<i32, i32>;

    /// `readlink_proc_pid_fd(pid, fd, path)`: the host path the descriptor
    /// refers to, or `-errno`.
    fn readlink_proc_pid_fd(&self, pid: i32, fd: i32, path: &mut Vec<u8>) -> Result<(), i32>;
}

/// `recall_fd_path(tracee, pid, fd, path)`: whether a descriptor's guest path
/// replaced the host `path`, which is then set to that guest path.
///
/// The entry has to be the one of this descriptor, to have been made for the
/// same host path, and its guest path, once translated with the current
/// bindings, has to still lead there.
pub fn recall_fd_path<H: FdPathHost>(
    fd_paths: &FdPaths,
    host: &H,
    pid: i32,
    fd: i32,
    path: &mut Vec<u8>,
) -> bool {
    for index in 0..FD_PATHS_SIZE {
        let Some(entry) = fd_paths.get(index) else {
            continue;
        };
        if entry.pid != pid || entry.fd != fd {
            continue;
        }

        // The C compares C strings: the path may carry its NUL.
        let path_len = path
            .iter()
            .position(|&byte| byte == 0)
            .unwrap_or(path.len());
        if entry.host != path[..path_len] {
            return false;
        }

        let mut translated = entry.guest.clone();
        if host.substitute_binding_guest(&mut translated).is_err() || translated != entry.translated
        {
            return false;
        }

        *path = entry.guest.clone();
        return true;
    }

    false
}

/// The file type of a path argument (`Type` in `path/path.h`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Type {
    /// `REGULAR`: the final component is followed.
    Regular,
    /// `SYMLINK`: the final component is not.
    Symlink,
}

/// The `translate_path2(tracee, dir_fd, path, reg, type)` callback of
/// [`translate_sysarg`]: it translates `path` and writes it back itself.
pub type TranslatePath2Callback<'a> =
    &'a mut dyn FnMut(i32, &[u8], Type) -> Result<Option<Vec<u8>>, i32>;

/// Port of `translate_sysarg(Tracee *tracee, Reg reg, Type type)`: extract
/// the path argument at `reg` (`get_sysarg_path`) and translate it relative
/// to AT_FDCWD (see [`translate_path2`]).
pub fn translate_sysarg(
    old_path: &[u8],
    r#type: Type,
    translate_path2: TranslatePath2Callback,
) -> Result<Option<Vec<u8>>, i32> {
    const AT_FDCWD: i32 = -100;
    translate_path2(AT_FDCWD, old_path, r#type)
}

/// The host and guest paths of an unlinked file: what
/// [`translate_unlinked_path`] hands to keep_bound_file().
pub type UnlinkedPaths = (Vec<u8>, Vec<u8>);

/// Port of `translate_unlinked_path(Tracee *tracee, int dir_fd, Reg reg,
/// bool keep, char host_path[PATH_MAX], char guest_path[PATH_MAX])`:
/// translate the path `user_path` of unlink(2) or unlinkat(2), relative to
/// `dir_fd`, as [`translate_path2`] does. If `keep` is true (and the guest
/// made a bind mount), the host and the guest paths of the file to remove
/// may be copied for keep_bound_file().
///
/// `bind_mount_emulated` is the C's global of the same name,
/// `translate_path_guest(dir_fd, user_path, deref)` returns (host, guest)
/// paths, and `set_sysarg_path` writes the host path back at the register.
/// Returns the host/guest pair to keep, if any, or -errno.
pub fn translate_unlinked_path<T, W>(
    dir_fd: i32,
    user_path: &[u8],
    keep: bool,
    bind_mount_emulated: bool,
    translate_path2: T,
    translate_path_guest: W,
    set_sysarg_path: impl FnOnce(&[u8]) -> Result<(), i32>,
) -> Result<Option<UnlinkedPaths>, i32>
where
    T: FnOnce(i32, &[u8], Type) -> Result<Option<Vec<u8>>, i32>,
    W: FnOnce(i32, &[u8], bool) -> Result<UnlinkedPaths, i32>,
{
    // Bind mounts are rare, unlinks are not: look for a binding to the
    // file only once the guest made one. The bindings of the command line
    // are left out until then.
    if !keep || !bind_mount_emulated || user_path.is_empty() {
        translate_path2(dir_fd, user_path, Type::Symlink)?;
        return Ok(None);
    }

    let (host_path, guest_path) = translate_path_guest(dir_fd, user_path, false)?;

    set_sysarg_path(&host_path)?;

    Ok(Some((host_path, guest_path)))
}

/// Port of `translate_path2(Tracee *tracee, int dir_fd, char path[PATH_MAX],
/// Reg reg, Type type)`: translate the path argument `path` of a syscall and
/// write it back in the tracee's memory at `reg`.
///
/// `path` is returned translated (the C's buffer is `new_path`); a NULL
/// argument (an empty path) is left alone. `type` is the [`Type`] of the
/// argument: every type but `Symlink` makes the final component be followed.
///
/// `translate_path` is the C's `translate_path(tracee, new_path, dir_fd,
/// path, deref_final)` and `set_sysarg_path` writes it back.
pub fn translate_path2<P, S>(
    dir_fd: i32,
    path: &[u8],
    r#type: Type,
    translate_path: P,
    set_sysarg_path: S,
) -> Result<Option<Vec<u8>>, i32>
where
    P: FnOnce(i32, &[u8], bool) -> Result<Vec<u8>, i32>,
    S: FnOnce(&[u8]) -> Result<(), i32>,
{
    // Special case where the argument was NULL.
    if path.is_empty() {
        return Ok(None);
    }

    // Translate the original path.
    let new_path = translate_path(dir_fd, path, r#type != Type::Symlink)?;

    set_sysarg_path(&new_path)?;

    Ok(Some(new_path))
}

/// Port of `translate_path2_parent(Tracee *tracee, int dir_fd, char
/// path[PATH_MAX], Reg reg)`: translate `path` without touching its final
/// component, then write it back at `reg`. See [`translate_path_parent_of`]
/// for why; unlike it, this is exactly the C function: the whole path is
/// translated when it ends with "/", "." or "..", and the result is
/// written back with `set_sysarg_path`.
pub fn translate_path2_parent<P, S>(
    dir_fd: i32,
    path: &[u8],
    translate_path: P,
    set_sysarg_path: S,
) -> Result<Option<Vec<u8>>, i32>
where
    P: FnOnce(i32, &[u8], bool) -> Result<Vec<u8>, i32>,
    S: FnOnce(&[u8]) -> Result<(), i32>,
{
    // Special case where the argument was NULL.
    if path.is_empty() {
        return Ok(None);
    }

    if path.ends_with(b"/") {
        return translate_path2(dir_fd, path, Type::Symlink, translate_path, set_sysarg_path);
    }

    let last_slash = path.iter().rposition(|&byte| byte == b'/');
    let (parent, leaf): (&[u8], &[u8]) = match last_slash {
        None => (b".", path),
        Some(0) => (b"/", &path[1..]),
        Some(index) => {
            if index >= PATH_MAX {
                return Err(-36); // -ENAMETOOLONG
            }
            (&path[..index], &path[index + 1..])
        }
    };

    if leaf.is_empty() || leaf == b"." || leaf == b".." {
        return translate_path2(dir_fd, path, Type::Symlink, translate_path, set_sysarg_path);
    }

    let translated_parent = translate_path(dir_fd, parent, true)?;

    let mut translated_path = translated_parent;
    if !translated_path.ends_with(b"/") {
        translated_path.push(b'/');
    }
    translated_path.extend_from_slice(leaf);

    set_sysarg_path(&translated_path)?;

    Ok(Some(translated_path))
}

/// Whether open(2) is given O_PATH: its descriptor is then remembered (see
/// remember_fd_path()). Port of `is_open_path(word_t flags)`
/// (`syscall/enter.c`).
pub fn is_open_path(flags: u64) -> bool {
    const O_PATH: u64 = 0o10000000;
    (flags & O_PATH) != 0
}

/// Port of `is_opening_with_openat2(word_t flags, bool
/// opening_with_openat2)`: whether the descriptor openat(2) returns is
/// remembered -- O_PATH, or the call was an openat2(2) rewritten into it.
pub fn is_opening_with_openat2(flags: u64, opening_with_openat2: bool) -> bool {
    is_open_path(flags) || opening_with_openat2
}

/// Port of `deref_fd_link(Tracee *tracee, char guest_path[PATH_MAX], char
/// host_path[PATH_MAX])`: when `guest_path` is "/proc/<pid>/fd/<fd>", the
/// guest path it refers to is substituted in place (and the kernel's host
/// path written to `host_path` when it is `Some`).
///
/// Returns 0 when the path is not such a link, 1 when it was dereferenced,
/// or -errno. `substitute_binding` maps the guest path to a host path and
/// `detranslate_path(referee, link_path)` maps it back to a guest path.
pub fn deref_fd_link<Sub, Det>(
    guest_path: &mut Vec<u8>,
    mut host_path: Option<&mut Vec<u8>>,
    substitute_binding: Sub,
    detranslate_path: Det,
) -> Result<i32, i32>
where
    Sub: FnOnce(&mut Vec<u8>) -> Result<(), i32>,
    Det: FnOnce(&mut Vec<u8>, &[u8]) -> Result<(), i32>,
{
    // sscanf(guest_path, "/proc/%d/fd/%d%c", &pid, &fd, &extra) == 2: the
    // literal "fd" in between is required, and no character may follow.
    let is_fd_link = match String::from_utf8_lossy(guest_path).strip_prefix("/proc/") {
        Some(rest) => match rest.split_once('/') {
            Some((pid, rest)) => match rest.strip_prefix("fd/") {
                Some(fd) => {
                    let fd = fd.trim_end_matches('/');
                    !pid.is_empty()
                        && !fd.is_empty()
                        && pid.parse::<i64>().is_ok()
                        && fd.parse::<i64>().is_ok()
                        && !rest["fd/".len()..].ends_with('/')
                }
                None => false,
            },
            None => false,
        },
        None => false,
    };
    if !is_fd_link {
        return Ok(0);
    }

    // The C substitutes the binding in link_path itself: it is the host
    // path that is read, and the referrer given to detranslate_path().
    let mut link_path = guest_path.clone();
    substitute_binding(&mut link_path)?;

    let mut referee = match std::fs::read_link(std::path::Path::new(
        std::str::from_utf8(&link_path).map_err(|_| -2)?,
    )) {
        Ok(target) => {
            use std::os::unix::ffi::OsStrExt;
            target.as_os_str().as_bytes().to_vec()
        }
        Err(error) => return Err(-error.raw_os_error().unwrap_or(2)),
    };

    // Pipes, sockets, ... don't belong to the file-system.
    if referee.first() != Some(&b'/') {
        return Err(-20); // -ENOTDIR
    }

    if let Some(host_path) = host_path.as_mut() {
        **host_path = referee.clone();
    }

    // The descriptor may have been opened through another guest path than
    // the one detranslation picks, see remember_fd_path().
    detranslate_path(&mut referee, &link_path)?;

    *guest_path = referee;

    Ok(1)
}

/// Port of `get_fd_guest_path()`: the guest path of the file the descriptor
/// `fd` of the process `pid` of `host` refers to, written in `guest_path`.
///
/// The kernel's host path is looked up, named descriptors (pipes, sockets...)
/// are rejected with -ENOTDIR, the guest path the descriptor was opened through
/// is recalled when possible, and the path is detranslated otherwise. The root
/// is the guestfs root.
pub fn get_fd_guest_path<H: DetranslateHost + FdPathHost>(
    host: &mut H,
    fd_paths: &FdPaths,
    root: &[u8],
    pid: i32,
    fd: i32,
    guest_path: &mut Vec<u8>,
) -> Result<(), i32> {
    const ENOTDIR: i32 = 20;

    // /proc/@pid/fd/@fd -> guest_path.
    FdPathHost::readlink_proc_pid_fd(host, pid, fd, guest_path)?;

    // Named file descriptors may reference special objects like pipes,
    // sockets, inodes, ... Such objects do not belong to the file-system.
    if guest_path.first() != Some(&b'/') {
        return Err(-ENOTDIR);
    }

    if recall_fd_path(fd_paths, host, pid, fd, guest_path) {
        return Ok(());
    }

    // Remove the leading "root" part of the base (required!).
    detranslate_path(host, root, guest_path, None)?;
    Ok(())
}

/// What `detranslate_path()` needs from its environment besides the root:
/// the host bindings and the emulated "/proc" links.
///
/// The C reaches all of these through the `Tracee`; here they are the
/// minimal operations the function performs.
pub trait DetranslateHost {
    /// `substitute_binding(tracee, HOST, path)`: `Ok(0)` for a symmetric
    /// binding (no substitution), `Ok(1)` when the path changed, `Err(-errno)`
    /// when no binding matches.
    fn substitute_binding_host(&mut self, path: &mut Vec<u8>) -> Result<i32, i32>;

    /// `get_path_binding(tracee, HOST, path)`: the binding location the host
    /// path belongs to.
    fn host_binding(&self, path: &[u8]) -> Option<Vec<u8>>;

    /// `readlink_proc2(tracee, proc_path, referrer)`: the emulated content of
    /// a "/proc" link, the new length or 0 when the kernel's content is
    /// right, `-errno` on error.
    fn readlink_proc2(&mut self, proc_path: &mut Vec<u8>, referrer: &[u8]) -> Result<isize, i32>;

    /// `recall_fd_path(tracee, pid, fd, path)`: whether a descriptor's guest
    /// path replaced the host path (see `remember_fd_path()` in the C).
    fn recall_fd_path(&mut self, _pid: i32, _fd: i32, _path: &mut Vec<u8>) -> bool {
        false
    }

    /// `substitute_binding_guest(path)`: `substitute_binding(tracee, GUEST,
    /// path)`, for `remember_fd_path()`: the C's status.
    fn substitute_binding_guest(&self, _path: &mut Vec<u8>) -> Result<i32, i32> {
        Err(-2) // -ENOENT
    }

    /// `readlink_proc_pid_fd(pid, fd, path)`: the kernel's host path for the
    /// descriptor, or `-errno`. A host that can't look descriptors up leaves
    /// the default, which remembers nothing.
    fn readlink_proc_pid_fd(&self, _pid: i32, _fd: i32, _path: &mut Vec<u8>) -> Result<(), i32> {
        Err(-9) // -EBADF
    }
}

/// Port of `detranslate_path()`: remove or substitute the leading part of a
/// "translated" `path`, in place.
///
/// `referrer` is the path of the symbolic link that was followed, when
/// `path` is its target. Returns the C length (including the NUL) when the
/// path was updated, 0 when no transformation is required (a symmetric
/// binding, a relative path), or `-errno` on error.
pub fn detranslate_path<H: DetranslateHost>(
    host: &mut H,
    root: &[u8],
    path: &mut Vec<u8>,
    referrer: Option<&[u8]>,
) -> Result<isize, i32> {
    // Sanity check.
    if path.len() >= PATH_MAX {
        return Err(-36); // -ENAMETOOLONG
    }

    // Don't try to detranslate relative paths (typically the target of a
    // relative symbolic link).
    if path.first() != Some(&b'/') {
        return Ok(0);
    }

    let sanity_check;
    let mut follow_binding;

    // Is it a symlink?
    if let Some(referrer) = referrer {
        sanity_check = false;
        follow_binding = false;

        // In some cases bindings have to be resolved.
        if compare_paths(b"/proc", referrer) == Comparison::Path1IsPrefix {
            // Some links in "/proc" are generated dynamically by the
            // kernel. PRoot has to emulate some of them.

            // A descriptor may have been opened through another guest path
            // than the one picked below, see remember_fd_path().
            if let Some((pid, fd)) = parse_proc_fd(referrer)
                && host.recall_fd_path(pid, fd, path)
            {
                return Ok(path.len() as isize + 1);
            }

            let mut proc_path = path.clone();
            let new_length = host.readlink_proc2(&mut proc_path, referrer)?;
            if new_length < 0 {
                return Ok(new_length);
            }
            if new_length != 0 {
                *path = proc_path;
                return Ok(new_length + 1);
            }

            // Always resolve bindings for symlinks in "/proc", they always
            // point to the emulated file-system namespace by design.
            follow_binding = true;
        } else if !belongs_to_guestfs(root, referrer) {
            let binding_referree = host.host_binding(path);
            let binding_referrer = host.host_binding(referrer);

            // Resolve bindings for symlinks that belong to a binding and
            // point to the same binding.
            if let (Some(referree), Some(referrer)) = (binding_referree, binding_referrer) {
                follow_binding = compare_paths(&referree, &referrer) == Comparison::PathsAreEqual;
            }
        }
    } else {
        sanity_check = true;
        follow_binding = true;
    }

    if follow_binding {
        match host.substitute_binding_host(path) {
            Ok(0) => return Ok(0),
            Ok(_) => return Ok(path.len() as isize + 1),
            Err(_) => {}
        }
    }

    strip_root(path, root, sanity_check).map(|length| length as isize)
}

/// The `%d` and `%d` of `sscanf(referrer, "/proc/%d/fd/%d%c", ...) == 2`: the
/// pid and the descriptor number of a "/proc/<PID>/fd/<FD>" path.
fn parse_proc_fd(referrer: &[u8]) -> Option<(i32, i32)> {
    let referrer = std::str::from_utf8(referrer).ok()?;
    let rest = referrer.strip_prefix("/proc/")?;
    let (pid, rest) = rest.split_once("/fd/")?;
    let pid: i32 = pid.parse().ok()?;
    let fd: i32 = rest.parse().ok()?;
    Some((pid, fd))
}

/// Port of `resolve_openat2_in_root(Tracee *tracee, word_t flags, word_t
/// resolve)` (`syscall/enter.c`): resolve the path of the openat2(2) the tracee
/// is making, with the open flags `flags`, as RESOLVE_IN_ROOT in `resolve`
/// asks -- in the directory its descriptor argument refers to, as if it were
/// the root directory. The kernel can't scope the resolution itself since
/// PRoot translates paths into absolute host paths, so the path argument is
/// replaced with the absolute guest path it resolves to, which is then
/// translated like any other.
///
/// `user_path` is the path argument; `get_root(dir_fd)` is the root: the
/// tracee's working directory when the descriptor is AT_FDCWD (the C's
/// `getcwd2`), the guest path of the descriptor otherwise (the C's
/// `get_fd_guest_path`). `canonicalize_in_root(root, user_path, deref)` is
/// the canonicalization, and `set_sysarg_path` writes the result back.
/// Returns -errno on error, 0 otherwise.
pub fn resolve_openat2_in_root<G, C, S>(
    flags: u64,
    resolve: u64,
    user_path: &[u8],
    dir_fd: i32,
    get_root: G,
    canonicalize_in_root: C,
    set_sysarg_path: S,
) -> Result<(), i32>
where
    G: FnOnce(i32) -> Result<String, i32>,
    C: FnOnce(&str, &str, bool) -> Result<String, i32>,
    S: FnOnce(&[u8]) -> Result<(), i32>,
{
    const RESOLVE_IN_ROOT: u64 = 0x10;
    const RESOLVE_NO_MAGICLINKS: u64 = 0x02;
    const EXDEV: i32 = 18;
    const ELOOP: i32 = 40;

    if (resolve & RESOLVE_IN_ROOT) == 0 {
        return Ok(());
    }

    let user_path = String::from_utf8_lossy(user_path).into_owned();

    // Let the kernel reject an empty path.
    if user_path.is_empty() {
        return Ok(());
    }

    let root = get_root(dir_fd)?;

    let status = canonicalize_in_root(&root, &user_path, open_derefs_final(flags));

    // As the kernel, RESOLVE_NO_MAGICLINKS is checked first.
    let status = match status {
        Err(status) if status == -EXDEV && (resolve & RESOLVE_NO_MAGICLINKS) != 0 => Err(-ELOOP),
        other => other,
    };
    let guest_path = status?;

    set_sysarg_path(guest_path.as_bytes())?;

    Ok(())
}

/// Port of `static bool open_derefs_final(word_t flags)` (`syscall/enter.c`):
/// whether the final component of the path that open(2)-like syscalls open
/// with `flags` is dereferenced when it is a symbolic link.
pub fn open_derefs_final(flags: u64) -> bool {
    const O_NOFOLLOW: u64 = 0o400000;
    const O_EXCL: u64 = 0o200;
    const O_CREAT: u64 = 0o100;
    (flags & O_NOFOLLOW) == 0 && ((flags & O_EXCL) == 0 || (flags & O_CREAT) == 0)
}

/// Port of `is_proc_userns_file()`: whether `path` is one of
/// `/proc/<pid|self>/{uid_map,gid_map,setgroups}`, which sandbox helpers
/// like bubblewrap write to during user-namespace setup.
pub fn is_proc_userns_file(path: &[u8]) -> bool {
    if !path.starts_with(b"/proc/") {
        return false;
    }
    let mut p = &path[6..];

    if p.starts_with(b"self/") {
        p = &p[5..];
    } else {
        let digits = p;
        while p.first().is_some_and(|b| b.is_ascii_digit()) {
            p = &p[1..];
        }
        if p.len() == digits.len() || p.first() != Some(&b'/') {
            return false;
        }
        p = &p[1..];
    }

    // strcmp: the remainder must be exactly the name.
    p == b"uid_map" || p == b"gid_map" || p == b"setgroups"
}

/// Port of `maybe_redirect_userns_file()`: redirect the open of
/// /proc/.../uid_map etc. to /dev/null so that writes appear to succeed.
/// Read-only opens go to the kernel: an empty uid_map tells readers they
/// are in a user namespace without a mapping, so tools that verify file or
/// socket ownership refuse to run.  `host_path` is the already translated
/// path argument.  Returns the path to open instead, if any.
pub fn maybe_redirect_userns_file(host_path: &[u8], flags: u64) -> Option<&'static [u8]> {
    const O_ACCMODE: u64 = 0o3;
    const O_RDONLY: u64 = 0o0;
    if (flags & O_ACCMODE) == O_RDONLY {
        return None;
    }
    if !is_proc_userns_file(host_path) {
        return None;
    }
    Some(b"/dev/null")
}

/// Port of `empty_path_at_cwd()`: with AT_EMPTY_PATH in `flags`, an empty
/// `path` makes the kernel act on `dir_fd` itself, that is on the current
/// working directory when it is AT_FDCWD.  The tracee's actual cwd is
/// still the host directory PRoot was launched from (the guest one is
/// only emulated), so `path` becomes "." in that case: it is then
/// translated against the guest cwd like any other relative path.  A NULL
/// pointer, which `get_sysarg_path()` also reports as an empty `path`, is
/// left as is for the kernel to reject.
///
/// `arg_is_null` is whether the syscall argument was a NULL pointer.
pub fn empty_path_at_cwd(path: &mut Vec<u8>, dir_fd: i32, arg_is_null: bool, flags: u64) {
    const AT_FDCWD: i32 = -100;
    const AT_EMPTY_PATH: u64 = 0x1000;
    if path.is_empty() && dir_fd == AT_FDCWD && (flags & AT_EMPTY_PATH) != 0 && !arg_is_null {
        *path = b".".to_vec();
    }
}

/// What `cover_cwd()` does to the tracee's file-system namespace: the
/// fields of the C `FileSystemNameSpace` it reads and writes.
pub trait CoverCwdHost {
    /// `fs->covered_cwd`: whether the working directory is already covered.
    fn covered_cwd(&self) -> Option<&[u8]>;

    /// `fs->cwd`: the guest working directory.
    fn cwd(&self) -> &[u8];

    /// `translate_path(tracee, host_path, AT_FDCWD, ".", false)`, host_path
    /// being a PATH_MAX buffer: the host path of the working directory, or
    /// -errno.
    fn translate_cwd(&mut self, host_path: &mut [u8]) -> Result<(), i32>;

    /// `lstat(host_path, &statl)`: the mode of the host path, or -errno.
    fn lstat(&mut self, host_path: &[u8]) -> Result<u32, i32>;

    /// `fs->covered_cwd = host_path`.
    fn set_covered_cwd(&mut self, host_path: &[u8]);
}

/// Port of `static void cover_cwd(Tracee *tracee, const char *guest_path)`
/// (`syscall/enter.c`): remember where the working directory of the tracee is
/// on the host if the mount about to be emulated at `guest_path` covers it.
/// Nothing happens on error.
pub fn cover_cwd<H: CoverCwdHost>(host: &mut H, guest_path: &[u8]) {
    if host.covered_cwd().is_some() {
        return;
    }

    let comparison = compare_paths(guest_path, host.cwd());
    if comparison != Comparison::PathsAreEqual && comparison != Comparison::Path1IsPrefix {
        return;
    }

    let mut host_path = vec![0u8; PATH_MAX];
    if host.translate_cwd(&mut host_path).is_err() {
        return;
    }
    let length = host_path
        .iter()
        .position(|&b| b == 0)
        .unwrap_or(host_path.len());
    let host_path = &host_path[..length];

    let Ok(mode) = host.lstat(host_path) else {
        return;
    };
    // S_ISDIR
    if mode & 0o170000 != 0o040000 {
        return;
    }

    host.set_covered_cwd(host_path);
}

/// Port of `translate_path_parent_of()`: translate `path` without touching
/// its final component.  This is needed for creation-style destination
/// arguments such as link(2)'s newpath: the final name must be looked up
/// by the kernel as part of the operation, and probing it from PRoot first
/// can perturb old Android kernels/filesystems.
///
/// `translate(dir_fd, path, deref)` is `translate_path()`: it returns the
/// translated path or `-errno`.  An empty path is returned as is.
pub fn translate_path_parent_of<T: Fn(i32, &[u8], bool) -> Result<Vec<u8>, i32>>(
    path: &[u8],
    dir_fd: i32,
    translate: T,
) -> Result<Vec<u8>, i32> {
    if path.is_empty() {
        return Ok(Vec::new());
    }

    if path.last() == Some(&b'/') {
        return translate(dir_fd, path, false);
    }

    let (parent, leaf): (&[u8], &[u8]) = match path.iter().rposition(|&b| b == b'/') {
        None => (b".", path),
        Some(0) => (b"/", &path[1..]),
        Some(last_slash) => (&path[..last_slash], &path[last_slash + 1..]),
    };

    if leaf.is_empty() || leaf == b"." || leaf == b".." {
        return translate(dir_fd, path, false);
    }

    let translated_parent = translate(dir_fd, parent, true)?;
    let parent = String::from_utf8_lossy(&translated_parent).into_owned();
    let leaf = String::from_utf8_lossy(leaf).into_owned();
    join_paths(&[Some(&parent), Some(&leaf)]).map(|joined| joined.into_bytes())
}

#[cfg(test)]
mod translate_tests {
    use super::*;

    #[test]
    fn chop_finality_keeps_non_ascii_bytes() {
        // A byte-to-char round trip would re-encode these into different UTF-8.
        assert_eq!(chop_finality("/mnt/café/"), "/mnt/café");
        assert_eq!(chop_finality("/mnt/café/."), "/mnt/café");
        assert_eq!(chop_finality("/会话/"), "/会话");
    }

    #[test]
    fn the_cwd_is_covered_only_when_the_mount_covers_it() {
        use std::cell::RefCell;
        use std::rc::Rc;

        /// A host namespace whose lstat answers a directory for anything
        /// but "/not-a-dir".
        struct Host {
            covered: Rc<RefCell<Option<Vec<u8>>>>,
            cwd: Vec<u8>,
        }
        impl CoverCwdHost for Host {
            fn covered_cwd(&self) -> Option<&[u8]> {
                // The borrow is dropped: only the emptiness is reported.
                if self.covered.borrow().is_some() {
                    Some(b"/")
                } else {
                    None
                }
            }
            fn cwd(&self) -> &[u8] {
                &self.cwd
            }
            fn translate_cwd(&mut self, host_path: &mut [u8]) -> Result<(), i32> {
                host_path[..6].copy_from_slice(b"/host\0");
                Ok(())
            }
            fn lstat(&mut self, host_path: &[u8]) -> Result<u32, i32> {
                if host_path == b"/host" {
                    Ok(0o040755)
                } else {
                    Err(-2)
                }
            }
            fn set_covered_cwd(&mut self, host_path: &[u8]) {
                *self.covered.borrow_mut() = Some(host_path.to_vec());
            }
        }
        let covered = Rc::new(RefCell::new(None));

        // The mount covers the cwd (or is above it): covered.
        let mut host = Host {
            covered: covered.clone(),
            cwd: b"/tmp/work".to_vec(),
        };
        cover_cwd(&mut host, b"/tmp");
        assert_eq!(*covered.borrow(), Some(b"/host".to_vec()));

        // Once covered, nothing changes.
        let mut host = Host {
            covered: covered.clone(),
            cwd: b"/tmp/work".to_vec(),
        };
        cover_cwd(&mut host, b"/elsewhere");
        assert_eq!(*covered.borrow(), Some(b"/host".to_vec()));

        // An unrelated mount leaves it as is.
        let uncovered = Rc::new(RefCell::new(None));
        let mut host = Host {
            covered: uncovered.clone(),
            cwd: b"/tmp/work".to_vec(),
        };
        cover_cwd(&mut host, b"/usr");
        assert_eq!(*uncovered.borrow(), None);

        // The mount covers the cwd but the cwd is not a directory.
        struct NoDir(Rc<RefCell<Option<Vec<u8>>>>);
        impl CoverCwdHost for NoDir {
            fn covered_cwd(&self) -> Option<&[u8]> {
                None
            }
            fn cwd(&self) -> &[u8] {
                b"/tmp/work"
            }
            fn translate_cwd(&mut self, host_path: &mut [u8]) -> Result<(), i32> {
                host_path[..10].copy_from_slice(b"/not-a-dir");
                Ok(())
            }
            fn lstat(&mut self, _host_path: &[u8]) -> Result<u32, i32> {
                Ok(0o100644)
            }
            fn set_covered_cwd(&mut self, host_path: &[u8]) {
                *self.0.borrow_mut() = Some(host_path.to_vec());
            }
        }
        let mut host = NoDir(uncovered.clone());
        cover_cwd(&mut host, b"/tmp");
        assert_eq!(*uncovered.borrow(), None);
    }

    #[test]
    fn the_final_component_is_dereferenced_unless_nofollow_or_excl_creat() {
        // Plain opens follow a symlink.
        assert!(open_derefs_final(0));
        // O_NOFOLLOW never does.
        assert!(!open_derefs_final(0o400000));
        // O_EXCL alone (without O_CREAT) still does.
        assert!(open_derefs_final(0o200));
        // O_CREAT alone still does.
        assert!(open_derefs_final(0o100));
        // O_EXCL | O_CREAT does not.
        assert!(!open_derefs_final(0o300));
    }

    #[test]
    fn a_userns_file_is_only_redirected_for_writes() {
        assert!(is_proc_userns_file(b"/proc/self/uid_map"));
        assert!(is_proc_userns_file(b"/proc/1234/gid_map"));
        assert!(is_proc_userns_file(b"/proc/1234/setgroups"));
        assert!(!is_proc_userns_file(b"/proc/self/status"));
        assert!(!is_proc_userns_file(b"/proc/x/uid_map"));
        assert!(!is_proc_userns_file(b"/proc/self/uid_map/x"));
        assert!(!is_proc_userns_file(b"/sys/self/uid_map"));

        // A write is redirected to /dev/null, a read goes to the kernel.
        assert_eq!(
            maybe_redirect_userns_file(b"/proc/self/uid_map", 1),
            Some(b"/dev/null".as_slice())
        );
        assert_eq!(maybe_redirect_userns_file(b"/proc/self/uid_map", 0), None);
        assert_eq!(maybe_redirect_userns_file(b"/proc/self/status", 1), None);
    }

    #[test]
    fn an_empty_path_at_the_cwd_is_dot() {
        let mut path = Vec::new();
        empty_path_at_cwd(&mut path, -100, false, 0x1000);
        assert_eq!(path, b".");

        // Another descriptor, another flag, or a NULL pointer: unchanged.
        let mut path = Vec::new();
        empty_path_at_cwd(&mut path, 3, false, 0x1000);
        assert!(path.is_empty());
        let mut path = Vec::new();
        empty_path_at_cwd(&mut path, -100, false, 0);
        assert!(path.is_empty());
        let mut path = Vec::new();
        empty_path_at_cwd(&mut path, -100, true, 0x1000);
        assert!(path.is_empty());

        // A non-empty path is never touched.
        let mut path = b"file".to_vec();
        empty_path_at_cwd(&mut path, -100, false, 0x1000);
        assert_eq!(path, b"file");
    }

    #[test]
    fn the_parent_of_a_creation_path_is_translated() {
        // The fake translation prefixes the host root and dereferences
        // all but the final component.
        let translate = |dir_fd: i32, path: &[u8], deref: bool| -> Result<Vec<u8>, i32> {
            assert_eq!(dir_fd, -100);
            let mut out = b"/host".to_vec();
            out.extend_from_slice(path);
            if deref {
                out.extend_from_slice(b"!");
            }
            Ok(out)
        };

        // The final component is kept as is, the parent translated.
        assert_eq!(
            translate_path_parent_of(b"/a/b/new", -100, translate),
            Ok(b"/host/a/b!/new".to_vec())
        );
        // A trailing slash, or a final "." / "..": the whole path is
        // translated without dereferencing.
        assert_eq!(
            translate_path_parent_of(b"/a/new/", -100, translate),
            Ok(b"/host/a/new/".to_vec())
        );
        assert_eq!(
            translate_path_parent_of(b"/a/..", -100, translate),
            Ok(b"/host/a/..".to_vec())
        );
        // A bare name has "." for parent.
        assert_eq!(
            translate_path_parent_of(b"new", -100, translate),
            Ok(b"/host.!/new".to_vec())
        );
        // An empty path is left alone.
        assert_eq!(
            translate_path_parent_of(b"", -100, translate),
            Ok(Vec::new())
        );
        // A failed translation is reported.
        assert_eq!(
            translate_path_parent_of(b"/a/new", -100, |_, _, _| Err(-2)),
            Err(-2)
        );
    }
}

#[cfg(test)]
mod detranslate_tests {
    use super::*;
    use std::collections::BTreeMap;

    /// A host with one binding ("/lib" is also "/foo") and an emulated
    /// "/proc/self/exe".
    #[derive(Default)]
    struct FakeHost {
        proc_exe: Option<Vec<u8>>,
        fd_paths: BTreeMap<(i32, i32), Vec<u8>>,
    }

    impl DetranslateHost for FakeHost {
        fn substitute_binding_host(&mut self, path: &mut Vec<u8>) -> Result<i32, i32> {
            if let Some(rest) = path.strip_prefix(b"/lib".as_slice()) {
                *path = [b"/foo".as_slice(), rest].concat();
                return Ok(1);
            }
            Err(-2)
        }

        fn host_binding(&self, path: &[u8]) -> Option<Vec<u8>> {
            if path.starts_with(b"/lib") {
                Some(b"/lib".to_vec())
            } else if path.starts_with(b"/foo") {
                Some(b"/foo".to_vec())
            } else {
                None
            }
        }

        fn readlink_proc2(
            &mut self,
            proc_path: &mut Vec<u8>,
            referrer: &[u8],
        ) -> Result<isize, i32> {
            if referrer == b"/proc/self/exe" {
                match &self.proc_exe {
                    Some(exe) => {
                        *proc_path = exe.clone();
                        Ok(exe.len() as isize)
                    }
                    None => Ok(0),
                }
            } else {
                Ok(0)
            }
        }

        fn recall_fd_path(&mut self, pid: i32, fd: i32, path: &mut Vec<u8>) -> bool {
            match self.fd_paths.get(&(pid, fd)) {
                Some(guest) => {
                    *path = guest.clone();
                    true
                }
                None => false,
            }
        }
    }

    fn detranslate(
        host: &mut FakeHost,
        root: &[u8],
        path: &str,
        referrer: Option<&str>,
    ) -> Result<isize, i32> {
        let mut path = path.as_bytes().to_vec();
        detranslate_path(host, root, &mut path, referrer.map(str::as_bytes))
    }

    fn detranslate_path_out(
        host: &mut FakeHost,
        root: &[u8],
        path: &str,
        referrer: Option<&str>,
    ) -> Vec<u8> {
        let mut bytes = path.as_bytes().to_vec();
        let _ = detranslate_path(host, root, &mut bytes, referrer.map(str::as_bytes));
        bytes
    }

    #[test]
    fn the_root_is_removed() {
        let mut host = FakeHost::default();
        assert_eq!(detranslate(&mut host, b"/root", "/root/bin", None), Ok(5));
        assert_eq!(
            detranslate_path_out(&mut host, b"/root", "/root/bin", None),
            b"/bin"
        );
    }

    #[test]
    fn the_root_itself_is_slash() {
        let mut host = FakeHost::default();
        assert_eq!(detranslate(&mut host, b"/root", "/root", None), Ok(2));
        assert_eq!(
            detranslate_path_out(&mut host, b"/root", "/root", None),
            b"/"
        );
    }

    #[test]
    fn a_root_of_slash_keeps_the_path() {
        let mut host = FakeHost::default();
        // The special case: prefix "/" is length 0.
        assert_eq!(detranslate(&mut host, b"/", "/bin/sh", None), Ok(8));
        assert_eq!(
            detranslate_path_out(&mut host, b"/", "/bin/sh", None),
            b"/bin/sh"
        );
    }

    #[test]
    fn a_relative_path_is_left_alone() {
        let mut host = FakeHost::default();
        assert_eq!(detranslate(&mut host, b"/root", "bin/sh", None), Ok(0));
    }

    #[test]
    fn a_path_outside_the_root_is_an_eperm_without_referrer() {
        let mut host = FakeHost::default();
        assert_eq!(
            detranslate(&mut host, b"/root", "/other/bin", None),
            Err(-1)
        );
    }

    #[test]
    fn a_path_outside_the_root_is_kept_with_a_referrer() {
        let mut host = FakeHost::default();
        // No binding: the path is not under the root, but no sanity check.
        assert_eq!(
            detranslate(&mut host, b"/root", "/other/bin", Some("/other/link")),
            Ok(0)
        );
    }

    #[test]
    fn the_binding_is_substituted() {
        let mut host = FakeHost::default();
        assert_eq!(detranslate(&mut host, b"/root", "/lib/x", None), Ok(7));
        assert_eq!(
            detranslate_path_out(&mut host, b"/root", "/lib/x", None),
            b"/foo/x"
        );
    }

    #[test]
    fn a_proc_link_is_emulated() {
        let mut host = FakeHost {
            proc_exe: Some(b"/root/bin/proot".to_vec()),
            ..FakeHost::default()
        };
        let out = detranslate_path_out(
            &mut host,
            b"/root",
            "/root/bin/proot",
            Some("/proc/self/exe"),
        );
        assert_eq!(out, b"/root/bin/proot");
    }

    #[test]
    fn a_proc_fd_link_remembers_the_guest_path() {
        let mut host = FakeHost::default();
        host.fd_paths.insert((42, 7), b"/guest/dir".to_vec());
        let out = detranslate_path_out(&mut host, b"/root", "/host/dir", Some("/proc/42/fd/7"));
        assert_eq!(out, b"/guest/dir");
    }

    #[test]
    fn a_symlink_in_a_binding_follows_its_binding() {
        let mut host = FakeHost::default();
        // Referrer "/foo/link" is bound, the target "/lib/x" is in the
        // same binding ("/lib" vs "/foo" differ though): not followed.
        let out = detranslate_path_out(&mut host, b"/root", "/lib/x", Some("/foo/link"));
        // The binding substitution is not followed, the root is not a
        // prefix, and there is no sanity check with a referrer.
        assert_eq!(out, b"/lib/x");
    }

    #[test]
    fn a_symlink_of_the_same_binding_is_resolved() {
        let mut host = FakeHost::default();
        // Both belong to the "/lib" binding.
        let out = detranslate_path_out(&mut host, b"/root", "/lib/x", Some("/lib/link"));
        assert_eq!(out, b"/foo/x");
    }

    #[test]
    fn a_too_long_path_is_anametoolong() {
        let mut host = FakeHost::default();
        let long = "/".repeat(PATH_MAX);
        let mut bytes = long.into_bytes();
        assert_eq!(
            detranslate_path(&mut host, b"/root", &mut bytes, None),
            Err(-36)
        );
    }
}

#[cfg(test)]
mod fd_paths_tests {
    use super::*;
    use std::collections::BTreeMap;

    /// A host whose binding maps "/data" to "/host/data", and whose kernel
    /// reports the host path of a few descriptors.
    #[derive(Default)]
    struct FakeHost {
        links: BTreeMap<(i32, i32), Vec<u8>>,
    }

    impl FdPathHost for FakeHost {
        fn substitute_binding_guest(&self, path: &mut Vec<u8>) -> Result<i32, i32> {
            if let Some(rest) = path.strip_prefix(b"/data".as_slice()) {
                *path = [b"/host/data".as_slice(), rest].concat();
                return Ok(1);
            }
            Ok(0)
        }

        fn readlink_proc_pid_fd(&self, pid: i32, fd: i32, path: &mut Vec<u8>) -> Result<(), i32> {
            match self.links.get(&(pid, fd)) {
                Some(link) => {
                    *path = link.clone();
                    Ok(())
                }
                None => Err(-9), // -EBADF
            }
        }
    }

    #[test]
    fn a_remembered_descriptor_is_recalled() {
        let mut host = FakeHost::default();
        host.links.insert((42, 3), b"/host/data/file".to_vec());

        let mut fd_paths = FdPaths::new();
        fd_paths.remember(&host, 42, 3, b"/data/file");
        assert_eq!(fd_paths.count(), 1);
        assert_eq!(
            fd_paths.get(0),
            Some(&FdPathEntry {
                pid: 42,
                fd: 3,
                guest: b"/data/file".to_vec(),
                translated: b"/host/data/file".to_vec(),
                host: b"/host/data/file".to_vec(),
            })
        );

        let mut path = b"/host/data/file".to_vec();
        assert!(recall_fd_path(&fd_paths, &host, 42, 3, &mut path));
        assert_eq!(path, b"/data/file");

        // The caller's path is the C's NUL-terminated buffer.
        let mut path = b"/host/data/file\0".to_vec();
        assert!(recall_fd_path(&fd_paths, &host, 42, 3, &mut path));
        assert_eq!(path, b"/data/file");
    }

    #[test]
    fn a_descriptor_of_another_process_or_file_is_not_recalled() {
        let mut host = FakeHost::default();
        host.links.insert((42, 3), b"/host/data/file".to_vec());

        let mut fd_paths = FdPaths::new();
        fd_paths.remember(&host, 42, 3, b"/data/file");

        let mut path = b"/host/data/file".to_vec();
        assert!(!recall_fd_path(&fd_paths, &host, 43, 3, &mut path));
        assert_eq!(path, b"/host/data/file");

        // The descriptor now refers to another file.
        let mut path = b"/host/data/other".to_vec();
        assert!(!recall_fd_path(&fd_paths, &host, 42, 3, &mut path));
        assert_eq!(path, b"/host/data/other");
    }

    #[test]
    fn a_descriptor_without_a_host_path_is_not_remembered() {
        let host = FakeHost::default();
        let mut fd_paths = FdPaths::new();
        fd_paths.remember(&host, 42, 3, b"/data/file");
        assert_eq!(fd_paths.count(), 0);
        assert_eq!(fd_paths.get(0), None);
    }

    #[test]
    fn forgetting_a_descriptor_or_a_process_empties_its_entries() {
        let mut host = FakeHost::default();
        host.links.insert((1, 5), b"/host/data/one".to_vec());
        host.links.insert((1, 6), b"/host/data/two".to_vec());
        host.links.insert((2, 5), b"/host/data/three".to_vec());

        let mut fd_paths = FdPaths::new();
        fd_paths.remember(&host, 1, 5, b"/data/one");
        fd_paths.remember(&host, 1, 6, b"/data/two");
        fd_paths.remember(&host, 2, 5, b"/data/three");
        assert_eq!(fd_paths.count(), 3);

        // One descriptor of one process.
        fd_paths.forget(1, 5);
        assert_eq!(fd_paths.count(), 2);
        assert_eq!(fd_paths.get(0), None);
        assert_eq!(fd_paths.get(1).map(|entry| entry.fd), Some(6));

        // All the descriptors of a process.
        fd_paths.forget(1, -1);
        assert_eq!(fd_paths.count(), 1);
        assert_eq!(fd_paths.get(2).map(|entry| entry.pid), Some(2));

        // Nothing left: no host path is read.
        fd_paths.forget(2, -1);
        assert_eq!(fd_paths.count(), 0);
        fd_paths.forget_closed(&host, 2);
        assert_eq!(fd_paths.count(), 0);
    }

    #[test]
    fn closed_or_reopened_descriptors_are_forgotten() {
        let mut host = FakeHost::default();
        host.links.insert((1, 5), b"/host/data/one".to_vec());
        host.links.insert((1, 6), b"/host/data/two".to_vec());
        host.links.insert((2, 5), b"/host/data/three".to_vec());

        let mut fd_paths = FdPaths::new();
        fd_paths.remember(&host, 1, 5, b"/data/one");
        fd_paths.remember(&host, 1, 6, b"/data/two");
        fd_paths.remember(&host, 2, 5, b"/data/three");

        // fd 6 is closed, fd 5 now refers to another file.
        host.links.remove(&(1, 6));
        host.links.insert((1, 5), b"/host/other".to_vec());

        fd_paths.forget_closed(&host, 1);
        assert_eq!(fd_paths.count(), 1);
        assert_eq!(fd_paths.get(2).map(|entry| entry.pid), Some(2));
    }

    #[test]
    fn the_ring_reuses_the_entry_of_a_descriptor() {
        let mut host = FakeHost::default();
        host.links.insert((1, 5), b"/host/data/one".to_vec());
        host.links.insert((1, 6), b"/host/data/two".to_vec());

        let mut fd_paths = FdPaths::new();
        fd_paths.remember(&host, 1, 5, b"/data/one");
        fd_paths.remember(&host, 1, 6, b"/data/two");
        assert_eq!(fd_paths.count(), 2);

        // Re-remembering the first descriptor reuses its slot.
        fd_paths.remember(&host, 1, 5, b"/data/one");
        assert_eq!(fd_paths.count(), 2);
        assert_eq!(fd_paths.get(0).map(|entry| entry.fd), Some(5));
        assert_eq!(fd_paths.get(1).map(|entry| entry.fd), Some(6));
    }

    #[test]
    fn the_ring_wraps_around() {
        let mut host = FakeHost::default();
        let mut fd_paths = FdPaths::new();

        for fd in 0..(FD_PATHS_SIZE as i32 + 1) {
            host.links.insert(
                (7, fd),
                [b"/host/data/".as_slice(), &[b'a' + fd as u8]].concat(),
            );
            fd_paths.remember(&host, 7, fd, b"/data/x");
        }

        assert_eq!(fd_paths.count(), FD_PATHS_SIZE);
        // The first entry was overwritten by the last descriptor.
        assert_eq!(
            fd_paths.get(0).map(|entry| entry.fd),
            Some(FD_PATHS_SIZE as i32)
        );
    }
}

#[cfg(test)]
mod fd_guest_path_tests {
    use super::*;
    use std::collections::BTreeMap;

    /// The rootfs is "/root", the "/data" binding leads to "/host/data", and
    /// a few descriptors are known.
    #[derive(Default)]
    struct FakeHost {
        links: BTreeMap<(i32, i32), Vec<u8>>,
    }

    impl DetranslateHost for FakeHost {
        fn substitute_binding_host(&mut self, path: &mut Vec<u8>) -> Result<i32, i32> {
            if let Some(rest) = path.strip_prefix(b"/host/data".as_slice()) {
                *path = [b"/data".as_slice(), rest].concat();
                return Ok(1);
            }
            Ok(0)
        }

        fn host_binding(&self, _path: &[u8]) -> Option<Vec<u8>> {
            None
        }

        fn readlink_proc2(
            &mut self,
            _proc_path: &mut Vec<u8>,
            _referrer: &[u8],
        ) -> Result<isize, i32> {
            Ok(0)
        }
    }

    impl FdPathHost for FakeHost {
        fn readlink_proc_pid_fd(&self, pid: i32, fd: i32, path: &mut Vec<u8>) -> Result<(), i32> {
            match self.links.get(&(pid, fd)) {
                Some(link) => {
                    *path = link.clone();
                    Ok(())
                }
                None => Err(-9), // -EBADF
            }
        }

        fn substitute_binding_guest(&self, path: &mut Vec<u8>) -> Result<i32, i32> {
            if let Some(rest) = path.strip_prefix(b"/data".as_slice()) {
                *path = [b"/host/data".as_slice(), rest].concat();
                return Ok(1);
            }
            Ok(0)
        }
    }

    #[test]
    fn the_guest_path_of_a_descriptor_is_looked_up() {
        let mut host = FakeHost::default();
        host.links.insert((42, 1), b"/etc/passwd".to_vec());
        host.links.insert((42, 2), b"/host/data/file".to_vec());
        host.links.insert((42, 3), b"pipe:[1234]".to_vec());

        let fd_paths = FdPaths::new();

        // A descriptor of the rootfs: the path doesn't lead to a binding,
        // the "root" prefix is removed when it is there.
        let mut path = Vec::new();
        assert_eq!(
            get_fd_guest_path(&mut host, &fd_paths, b"/root", 42, 1, &mut path),
            Ok(())
        );
        assert_eq!(path, b"/etc/passwd");

        // A descriptor of a binding: it is detranslated.
        let mut path = Vec::new();
        assert_eq!(
            get_fd_guest_path(&mut host, &fd_paths, b"/root", 42, 2, &mut path),
            Ok(())
        );
        assert_eq!(path, b"/data/file");

        // A named descriptor doesn't belong to the file system.
        let mut path = Vec::new();
        assert_eq!(
            get_fd_guest_path(&mut host, &fd_paths, b"/root", 42, 3, &mut path),
            Err(-20) // -ENOTDIR
        );

        // No such descriptor.
        let mut path = Vec::new();
        assert_eq!(
            get_fd_guest_path(&mut host, &fd_paths, b"/root", 42, 9, &mut path),
            Err(-9)
        );
    }

    #[test]
    fn a_remembered_descriptor_gives_the_path_it_was_opened_through() {
        let mut host = FakeHost::default();
        // The kernel says /host/data/other, but it was opened as /data/other
        // (through the binding).
        host.links.insert((42, 4), b"/host/data/other".to_vec());

        let mut fd_paths = FdPaths::new();
        fd_paths.remember(&host, 42, 4, b"/data/other");

        let mut path = Vec::new();
        assert_eq!(
            get_fd_guest_path(&mut host, &fd_paths, b"/root", 42, 4, &mut path),
            Ok(())
        );
        assert_eq!(path, b"/data/other");
    }
}

/// Port of `foreach_fd()`: calls `callback` for every file descriptor of
/// `pid` that refers to a path (not a socket or the like), with the kernel's
/// host path. Returns -errno when the callback fails, 0 otherwise (a
/// "/proc/<pid>/fd" that can't be listed is not an error, as `opendir` is
/// silently skipped there).
///
/// `read_dir` is `opendir("/proc/<pid>/fd")` -- it returns the entry names
/// (`dirent->d_name`), `None` on failure -- and `read_link` is
/// `readlink("/proc/<pid>/fd/<name>")`.
pub fn foreach_fd<R, L>(
    pid: i32,
    mut read_dir: R,
    mut read_link: L,
    mut callback: impl FnMut(i32, &[u8]) -> Result<(), i32>,
) -> Result<(), i32>
where
    R: FnMut() -> Option<Vec<Vec<u8>>>,
    L: FnMut(&[u8]) -> Option<Vec<u8>>,
{
    let _ = pid; // the paths are made by read_dir/read_link
    let Some(names) = read_dir() else {
        return Ok(());
    };

    for name in names {
        let Some(path) = read_link(&name) else {
            continue;
        };

        // Ensure it points to a path (not a socket or something like that).
        if path.first() != Some(&b'/') {
            continue;
        }

        // atoi(dirent->d_name).
        let Ok(fd) = String::from_utf8_lossy(&name).parse::<i32>() else {
            continue;
        };

        callback(fd, &path)?;
    }

    Ok(())
}

/// Port of `list_open_fd_callback()`: the warning for one open descriptor.
pub fn list_open_fd_callback(pid: i32, fd: i32, path: &[u8]) -> note_rs::Note<'static> {
    let mut note = note_rs::Note::new(
        note_rs::Severity::Warning,
        note_rs::Origin::User,
        format!(
            "pid {pid}: access to \"{}\" (fd {fd}) won't be translated until closed",
            String::from_utf8_lossy(path)
        ),
    );
    // VERBOSE(tracee, 1, ...).
    note.verbose_level = 1;
    note
}

/// Port of `list_open_fd()`: warns for every file that is open, useful right
/// after PRoot attached a process. The notes are appended to `notes`.
pub fn list_open_fd<R, L>(
    pid: i32,
    read_dir: R,
    read_link: L,
    notes: &mut Vec<note_rs::Note<'static>>,
) -> Result<(), i32>
where
    R: FnMut() -> Option<Vec<Vec<u8>>>,
    L: FnMut(&[u8]) -> Option<Vec<u8>>,
{
    foreach_fd(pid, read_dir, read_link, |fd, path| {
        notes.push(list_open_fd_callback(pid, fd, path));
        Ok(())
    })
}

/// Port of the `tracee != NULL` case of `realpath2()`: canonicalize `path`
/// in the guest namespace of the tracee, as a host path.
///
/// `translate_path` is `translate_path(tracee, host_path, AT_FDCWD, path,
/// deref_final)`, which the caller provides (path-canon-rs's
/// `translate_path_guest()` with the descriptor's guest path resolved by
/// `get_fd_guest_path()`); the nominal case (no tracee) is path-rs's
/// `realpath2()`.
pub fn realpath2<F>(path: &[u8], deref_final: bool, translate_path: F) -> Result<Vec<u8>, i32>
where
    F: FnOnce(&[u8], bool) -> Result<Vec<u8>, i32>,
{
    translate_path(path, deref_final)
}

/// `AT_FDCWD`: a relative path is then relative to the working directory.
pub const AT_FDCWD: i32 = -100;

/// Port of `guest_realpath()`: the canonicalized guest path of `path`,
/// relative to the guest `cwd` when it is relative.
///
/// `canonicalize` is `canonicalize(tracee, joined, deref_final, guest_path,
/// 0)`, the guest-namespace canonicalization of path-canon-rs; when there is
/// no tracee, `nominal` is `realpath2()` of path-rs instead (the C returns it
/// right away).
pub fn guest_realpath<C>(
    cwd: &[u8],
    path: &[u8],
    deref_final: bool,
    canonicalize: C,
) -> Result<Vec<u8>, i32>
where
    C: FnOnce(&[u8], bool, &mut Vec<u8>) -> Result<(), i32>,
{
    let base: &[u8] = if path.first() == Some(&b'/') {
        b"/"
    } else {
        if cwd.len() >= PATH_MAX {
            return Err(-36); // -ENAMETOOLONG
        }
        cwd
    };

    let joined = path_rs::port::join_paths_bytes(base, path)?;

    let mut guest_path = b"/".to_vec();
    canonicalize(&joined, deref_final, &mut guest_path)?;
    Ok(guest_path)
}

/// Port of `getcwd2()`: the guest working directory, from the tracee's
/// file-system when there is one, the real one otherwise.
pub fn getcwd2(tracee_cwd: Option<&[u8]>) -> Result<Vec<u8>, i32> {
    match tracee_cwd {
        Some(cwd) => {
            if cwd.len() >= PATH_MAX {
                return Err(-36); // -ENAMETOOLONG
            }
            Ok(cwd.to_vec())
        }
        None => path_rs::port::getcwd2(),
    }
}

/// What `which()` needs from the tracee's namespace.
pub trait WhichHost {
    /// `realpath2(tracee, host_path, path, true)`: the host path.
    fn realpath2(&mut self, path: &[u8], deref_final: bool) -> Result<Vec<u8>, i32>;
    /// `stat(host_path, &statr)`: the file mode.
    fn stat(&mut self, host_path: &[u8]) -> Result<u32, i32>;
    /// `guest_realpath(tracee, guest_path, path, deref_final)`.
    fn guest_realpath(&mut self, path: &[u8], deref_final: bool) -> Result<Vec<u8>, i32>;
    /// `getcwd2(tracee, path)`, for the error message.
    fn cwd(&mut self) -> Result<Vec<u8>, i32>;
}

/// Port of `which()`: the guest path of the shell `command`, searched in
/// `paths` (`:`-separated) or, when `None`, in `$PATH`.
///
/// Returns 0 with the guest path (the C's status), or -1 with the notes to
/// print (the C's `note()` calls): the command was not found, or an explicit
/// one is not a regular executable file (-EACCES is the C's return then).
pub fn which<H: WhichHost>(
    host: &mut H,
    paths: Option<&str>,
    command: &[u8],
) -> Result<Vec<u8>, (i32, Vec<note_rs::Note<'static>>)> {
    use note_rs::{Note, Origin, Severity};

    const S_IFMT: u32 = 0o170000;
    const S_IFREG: u32 = 0o100000;
    const S_IXUSR: u32 = 0o100;

    let is_explicit = command.contains(&b'/');
    let mut notes = Vec::new();

    // Is the command available without any $PATH look-up?
    let mut found = false;
    let mut guest_path = Vec::new();
    let explicit_host = host.realpath2(command, true).unwrap_or_default();
    let explicit_check = host.stat(&explicit_host).ok();
    if let Some(mode) = explicit_check {
        if is_explicit && mode & S_IFMT != S_IFREG {
            notes.push(Note::new(
                Severity::Error,
                Origin::User,
                format!(
                    "'{}' is not a regular file",
                    String::from_utf8_lossy(command)
                ),
            ));
            return Err((-13, notes)); // -EACCES
        }

        if is_explicit && mode & S_IXUSR == 0 {
            notes.push(Note::new(
                Severity::Error,
                Origin::User,
                format!("'{}' is not executable", String::from_utf8_lossy(command)),
            ));
            return Err((-13, notes)); // -EACCES
        }

        // Don't dereference the final component to preserve argv0 in case it
        // is a symlink to script.
        if let Ok(path) = host.guest_realpath(command, false) {
            guest_path = path;
            found = true;
        }
    }

    // Was the explicit command found?
    if is_explicit {
        if found {
            return Ok(guest_path);
        }
        return Err(not_found(host, command, paths, &mut notes));
    }

    // Otherwise search the command in $PATH.
    let from_env = paths
        .is_none()
        .then(|| std::env::var("PATH").unwrap_or_default());
    let paths = paths.or(from_env.as_deref());
    let Some(paths) = paths else {
        return Err(not_found(host, command, paths, &mut notes));
    };
    if paths.is_empty() {
        return Err(not_found(host, command, Some(paths), &mut notes));
    }

    for dir in paths.split(':') {
        let dir = if dir.is_empty() { "." } else { dir };
        if dir.len() >= PATH_MAX || dir.len() + command.len() + 2 >= PATH_MAX {
            continue;
        }
        let Ok(path) = join_paths_base(dir.as_bytes(), command) else {
            continue;
        };
        let host_path = host.realpath2(&path, true);
        let mode = host.stat(&host_path.unwrap_or_default()).ok();
        if let Some(mode) = mode
            && mode & S_IFMT == S_IFREG
            && mode & S_IXUSR != 0
            // Don't dereference the final component to preserve argv0 in case
            // it is a symlink to script.
            && let Ok(guest) = host.guest_realpath(&path, false)
        {
            return Ok(guest);
        }
    }

    Err(not_found(host, command, Some(paths), &mut notes))
}

/// The `not_found:` label of `which()`: the notes and the C's -1.
fn not_found<H: WhichHost>(
    host: &mut H,
    command: &[u8],
    paths: Option<&str>,
    notes: &mut Vec<note_rs::Note<'static>>,
) -> (i32, Vec<note_rs::Note<'static>>) {
    let cwd = host.cwd().unwrap_or_else(|_| b"<unknown>".to_vec());
    notes.push(note_rs::Note::new(
        note_rs::Severity::Error,
        note_rs::Origin::User,
        format!(
            "'{}' not found (cwd = {}, $PATH={})",
            String::from_utf8_lossy(command),
            String::from_utf8_lossy(&cwd),
            paths.unwrap_or("")
        ),
    ));

    // Check if the command was found without any $PATH look-up but it didn't
    // contain "/".
    if !command.contains(&b'/') && host.realpath2(command, true).is_ok() {
        notes.push(note_rs::Note::new(
            note_rs::Severity::Error,
            note_rs::Origin::User,
            format!(
                "to execute a local program, use the './' prefix, for example: ./{}",
                String::from_utf8_lossy(command)
            ),
        ));
    }

    (-1, std::mem::take(notes))
}

fn join_paths_base(base: &[u8], path: &[u8]) -> Result<Vec<u8>, i32> {
    path_rs::port::join_paths_bytes(base, path)
}

#[cfg(test)]
mod which_tests {
    use super::*;
    use std::collections::BTreeMap;

    #[derive(Default)]
    struct FakeHost {
        files: BTreeMap<Vec<u8>, u32>,
        links: BTreeMap<Vec<u8>, Vec<u8>>,
        cwd: Vec<u8>,
    }

    impl WhichHost for FakeHost {
        fn realpath2(&mut self, path: &[u8], _deref_final: bool) -> Result<Vec<u8>, i32> {
            let path = self
                .links
                .get(path)
                .cloned()
                .unwrap_or_else(|| path.to_vec());
            if self.files.contains_key(&path) {
                Ok(path)
            } else {
                Err(-2)
            }
        }

        fn stat(&mut self, host_path: &[u8]) -> Result<u32, i32> {
            self.files.get(host_path).copied().ok_or(-2)
        }

        fn guest_realpath(&mut self, path: &[u8], deref_final: bool) -> Result<Vec<u8>, i32> {
            // Like realpath(3), a link is followed only when the final
            // component may be dereferenced.
            let path = path.to_vec();
            if self.files.contains_key(&path) {
                return Ok(path);
            }
            match self.links.get(&path) {
                // A final link isn't dereferenced: it is a valid result.
                Some(_) if !deref_final => Ok(path),
                Some(target) => self
                    .files
                    .contains_key(target)
                    .then(|| target.clone())
                    .ok_or(-2),
                None => Err(-2),
            }
        }

        fn cwd(&mut self) -> Result<Vec<u8>, i32> {
            Ok(self.cwd.clone())
        }
    }

    const REGULAR_EXEC: u32 = 0o100755;
    const REGULAR: u32 = 0o100644;
    const DIRECTORY: u32 = 0o040755;

    #[test]
    fn an_explicit_command_must_be_a_regular_executable_file() {
        let mut host = FakeHost::default();
        host.files.insert(b"/bin/ls".to_vec(), REGULAR_EXEC);
        host.files.insert(b"/bin/dir".to_vec(), DIRECTORY);
        host.files.insert(b"/bin/data".to_vec(), REGULAR);
        host.links
            .insert(b"/bin/link".to_vec(), b"/bin/ls".to_vec());

        assert_eq!(
            which(&mut host, None, b"/bin/ls").ok(),
            Some(b"/bin/ls".to_vec())
        );
        // The final component is not dereferenced for argv0.
        assert_eq!(
            which(&mut host, None, b"/bin/link").ok(),
            Some(b"/bin/link".to_vec())
        );

        let (status, notes) = which(&mut host, None, b"/bin/dir").unwrap_err();
        assert_eq!(status, -13);
        assert!(notes[0].message.contains("is not a regular file"));

        let (status, notes) = which(&mut host, None, b"/bin/data").unwrap_err();
        assert_eq!(status, -13);
        assert!(notes[0].message.contains("is not executable"));
    }

    #[test]
    fn a_command_is_searched_in_the_path() {
        let mut host = FakeHost::default();
        host.files.insert(b"/usr/bin/time".to_vec(), REGULAR_EXEC);
        host.files.insert(b"/bin/time".to_vec(), REGULAR);
        host.files.insert(b"/sbin/time".to_vec(), REGULAR_EXEC);

        // The first match must be a regular executable file.
        assert_eq!(
            which(&mut host, Some("/bin:/usr/bin:/sbin"), b"time").ok(),
            Some(b"/usr/bin/time".to_vec())
        );
        // An empty component is the current directory.
        host.files.insert(b"./time".to_vec(), REGULAR_EXEC);
        assert_eq!(
            which(&mut host, Some(":/sbin"), b"time").ok(),
            Some(b"./time".to_vec())
        );
    }

    #[test]
    fn a_missing_command_is_reported() {
        let mut host = FakeHost {
            cwd: b"/root/tmp".to_vec(),
            ..FakeHost::default()
        };

        let (status, notes) = which(&mut host, Some("/bin"), b"nope").unwrap_err();
        assert_eq!(status, -1);
        assert_eq!(notes.len(), 1);
        assert!(
            notes[0]
                .message
                .contains("'nope' not found (cwd = /root/tmp, $PATH=/bin)")
        );

        // A local program that exists but isn't in $PATH: the './' hint.
        host.files.insert(b"hello".to_vec(), REGULAR_EXEC);
        let (status, notes) = which(&mut host, Some("/bin"), b"hello").unwrap_err();
        assert_eq!(status, -1);
        assert_eq!(notes.len(), 2);
        assert!(notes[1].message.contains("use the './' prefix"));
    }
}

#[cfg(test)]
mod realpath_tests {
    use super::*;

    fn canonicalize_with_root(
        joined: &[u8],
        deref_final: bool,
        guest_path: &mut Vec<u8>,
    ) -> Result<(), i32> {
        // A tiny guest namespace: "/bin/sh" is a file, everything else is
        // a directory, links are followed once.
        let _ = deref_final;
        let path = String::from_utf8_lossy(joined);
        if path == "/bin/sh-link" {
            *guest_path = b"/bin/sh".to_vec();
            return Ok(());
        }
        if path.starts_with("/bin/sh") && path != "/bin/sh" {
            return Err(-2); // -ENOENT
        }
        *guest_path = path.into_owned().into_bytes();
        Ok(())
    }

    #[test]
    fn an_absolute_path_is_canonicalized_from_the_root() {
        let path = guest_realpath(b"/tmp", b"/bin/sh", true, canonicalize_with_root);
        assert_eq!(path, Ok(b"/bin/sh".to_vec()));
    }

    #[test]
    fn a_relative_path_is_canonicalized_from_the_cwd() {
        let path = guest_realpath(b"/bin", b"sh", true, canonicalize_with_root);
        assert_eq!(path, Ok(b"/bin/sh".to_vec()));
        let path = guest_realpath(b"/bin", b"sh-link", true, canonicalize_with_root);
        assert_eq!(path, Ok(b"/bin/sh".to_vec()));
        // The canonicalization error is the C's -errno.
        let path = guest_realpath(b"/bin", b"sh/nothing", true, canonicalize_with_root);
        assert_eq!(path, Err(-2));
    }

    #[test]
    fn a_too_long_cwd_is_an_anametoolong() {
        let long = vec![b'a'; PATH_MAX + 1];
        let path = guest_realpath(&long, b"x", true, canonicalize_with_root);
        assert_eq!(path, Err(-36));
    }

    #[test]
    fn the_working_directory_comes_from_the_tracee_or_the_process() {
        assert_eq!(getcwd2(Some(b"/root/tmp")), Ok(b"/root/tmp".to_vec()));
        let real = path_rs::port::getcwd2().unwrap();
        assert_eq!(getcwd2(None), Ok(real));
        assert_eq!(getcwd2(Some(&vec![b'a'; PATH_MAX + 1])), Err(-36));
    }

    #[test]
    fn realpath2_delegates_to_the_translation() {
        let path = realpath2(b"/bin/sh", true, |path, deref| {
            assert_eq!(path, b"/bin/sh");
            assert!(deref);
            Ok(b"/root/bin/sh".to_vec())
        });
        assert_eq!(path, Ok(b"/root/bin/sh".to_vec()));
    }
}

#[cfg(test)]
mod foreach_fd_tests {
    use super::*;

    /// The entries of a "/proc/42/fd": (name, kernel link).
    type FakeProc = (Vec<Vec<u8>>, Vec<(Vec<u8>, Vec<u8>)>);

    /// "/proc/42/fd" with a regular file, a socket, a directory and a
    /// non-numeric entry.
    fn fake_proc() -> FakeProc {
        let names: Vec<Vec<u8>> = ["0", "1", "2", "3", "not-a-fd"]
            .iter()
            .map(|name| name.as_bytes().to_vec())
            .collect();
        let links = vec![
            (b"0".to_vec(), b"/dev/null".to_vec()),
            (b"1".to_vec(), b"pipe:[1234]".to_vec()),
            (b"2".to_vec(), b"/root/tmp".to_vec()),
            (b"3".to_vec(), b"/root/etc/passwd".to_vec()),
        ];
        (names, links)
    }

    #[test]
    fn only_paths_are_listed_with_their_descriptor() {
        let (names, links) = fake_proc();
        let mut seen = Vec::new();
        let status = foreach_fd(
            42,
            || Some(names.clone()),
            |name| {
                links
                    .iter()
                    .find(|(link, _)| link == name)
                    .map(|(_, path)| path.clone())
            },
            |fd, path| {
                seen.push((fd, path.to_vec()));
                Ok(())
            },
        );
        assert_eq!(status, Ok(()));
        // The pipe and the entries without a link are skipped.
        assert_eq!(
            seen,
            [
                (0, b"/dev/null".to_vec()),
                (2, b"/root/tmp".to_vec()),
                (3, b"/root/etc/passwd".to_vec()),
            ]
        );
    }

    #[test]
    fn a_callback_failure_stops_the_listing() {
        let (names, links) = fake_proc();
        let mut count = 0;
        let status = foreach_fd(
            42,
            || Some(names.clone()),
            |name| {
                links
                    .iter()
                    .find(|(link, _)| link == name)
                    .map(|(_, path)| path.clone())
            },
            |_fd, _path| {
                count += 1;
                if count == 2 {
                    Err(-5) // -EIO
                } else {
                    Ok(())
                }
            },
        );
        assert_eq!(status, Err(-5));
        assert_eq!(count, 2);
    }

    #[test]
    fn an_unlistable_proc_directory_is_not_an_error() {
        let status = foreach_fd(42, || None, |_| None, |_, _| Ok(()));
        assert_eq!(status, Ok(()));
    }

    #[test]
    fn the_open_descriptors_are_warned_about() {
        let (names, links) = fake_proc();
        let mut notes = Vec::new();
        let status = list_open_fd(
            42,
            || Some(names.clone()),
            |name| {
                links
                    .iter()
                    .find(|(link, _)| link == name)
                    .map(|(_, path)| path.clone())
            },
            &mut notes,
        );
        assert_eq!(status, Ok(()));
        assert_eq!(notes.len(), 3);
        let message = notes[2].render(None).unwrap();
        assert!(message.contains("pid 42: access to \"/root/etc/passwd\" (fd 3)"));
        assert_eq!(notes[0].severity, note_rs::Severity::Warning);
    }
}

#[cfg(test)]
mod translate_path2_tests {
    use super::*;
    use std::cell::RefCell;

    #[test]
    fn a_null_path_is_left_alone() {
        let calls = RefCell::new(Vec::new());
        let status = translate_path2(
            AT_FDCWD,
            b"",
            Type::Regular,
            |dir_fd, path, deref| {
                calls.borrow_mut().push((dir_fd, path.to_vec(), deref));
                Ok(b"/root".to_vec())
            },
            |_| Ok(()),
        );
        assert_eq!(status, Ok(None));
        assert!(calls.borrow().is_empty());
    }

    #[test]
    fn the_translated_path_is_written_back() {
        let written = RefCell::new(Vec::new());
        let status = translate_path2(
            -100,
            b"bin/sh",
            Type::Symlink,
            |dir_fd, path, deref| {
                assert_eq!((dir_fd, path, deref), (-100, b"bin/sh".as_slice(), false));
                Ok(b"/root/bin/sh".to_vec())
            },
            |path| {
                *written.borrow_mut() = path.to_vec();
                Ok(())
            },
        );
        assert_eq!(status, Ok(Some(b"/root/bin/sh".to_vec())));
        assert_eq!(*written.borrow(), b"/root/bin/sh");

        // A regular argument follows the final component.
        let status = translate_path2(
            -100,
            b"bin/sh",
            Type::Regular,
            |_, _, deref| {
                assert!(deref);
                Ok(b"/root/bin/sh".to_vec())
            },
            |_| Ok(()),
        );
        assert_eq!(status, Ok(Some(b"/root/bin/sh".to_vec())));

        // A failing translation is an -errno, and nothing is written.
        let status = translate_path2(
            -100,
            b"missing",
            Type::Regular,
            |_, _, _| Err(-2),
            |_| {
                *written.borrow_mut() = b"unexpected".to_vec();
                Ok(())
            },
        );
        assert_eq!(status, Err(-2));
        assert_eq!(*written.borrow(), b"/root/bin/sh");
    }

    #[test]
    fn the_parent_of_a_destination_is_translated_alone() {
        // link("a", "b/c"): only "b" is translated.
        let calls = RefCell::new(Vec::new());
        let written = RefCell::new(Vec::new());
        let status = translate_path2_parent(
            -100,
            b"b/c",
            |dir_fd, path, deref| {
                calls.borrow_mut().push((dir_fd, path.to_vec(), deref));
                Ok([b"/root/".as_slice(), path].concat())
            },
            |path| {
                *written.borrow_mut() = path.to_vec();
                Ok(())
            },
        );
        assert_eq!(status, Ok(Some(b"/root/b/c".to_vec())));
        assert_eq!(*calls.borrow(), [(-100, b"b".to_vec(), true)]);
        assert_eq!(*written.borrow(), b"/root/b/c");

        // A path with a trailing "/" or ending in "." / ".." is translated
        // whole, as a symlink type.
        for path in [b"b/c/".as_slice(), b"b/.", b"b/.."] {
            calls.borrow_mut().clear();
            let _ = translate_path2_parent(
                -100,
                path,
                |dir_fd, path, deref| {
                    calls.borrow_mut().push((dir_fd, path.to_vec(), deref));
                    Ok(b"/root".to_vec())
                },
                |_| Ok(()),
            );
            assert_eq!(calls.borrow().len(), 1);
            assert_eq!(calls.borrow()[0].1, path.to_vec());
            assert!(!calls.borrow()[0].2);
        }

        // A bare name has "." as its parent.
        calls.borrow_mut().clear();
        let _ = translate_path2_parent(
            -100,
            b"c",
            |dir_fd, path, deref| {
                calls.borrow_mut().push((dir_fd, path.to_vec(), deref));
                Ok(b"/root".to_vec())
            },
            |_| Ok(()),
        );
        assert_eq!(calls.borrow()[0].1, b".".to_vec());

        // The root as parent, and an empty path.
        calls.borrow_mut().clear();
        let _ = translate_path2_parent(
            -100,
            b"/c",
            |dir_fd, path, deref| {
                calls.borrow_mut().push((dir_fd, path.to_vec(), deref));
                Ok(b"/root".to_vec())
            },
            |_| Ok(()),
        );
        assert_eq!(calls.borrow()[0].1, b"/".to_vec());
        calls.borrow_mut().clear();
        assert_eq!(
            translate_path2_parent(-100, b"", |_, _, _| Ok(Vec::new()), |_| Ok(())),
            Ok(None)
        );
        assert!(calls.borrow().is_empty());
    }
}

#[cfg(test)]
mod deref_fd_link_tests {
    use super::*;

    #[test]
    fn open_flag_dereferencing() {
        // O_RDONLY, O_WRONLY...: followed.
        assert!(open_derefs_final(0));
        assert!(open_derefs_final(0o100)); // O_CREAT
        // O_NOFOLLOW: not followed.
        assert!(!open_derefs_final(0o400000));
        // O_CREAT | O_EXCL: not followed.
        assert!(!open_derefs_final(0o300));
        // O_EXCL alone: followed.
        assert!(open_derefs_final(0o200));
    }

    #[test]
    fn a_non_fd_link_is_left_alone() {
        let mut path = b"/etc/passwd".to_vec();
        let status = deref_fd_link(&mut path, None, |_| Ok(()), |_, _| Ok(()));
        assert_eq!(status, Ok(0));
        assert_eq!(path, b"/etc/passwd");

        // A trailing character after the fd makes sscanf read 3 items.
        let mut path = b"/proc/42/fd/3x".to_vec();
        let status = deref_fd_link(&mut path, None, |_| Ok(()), |_, _| Ok(()));
        assert_eq!(status, Ok(0));
    }

    #[test]
    fn an_fd_link_is_resolved_through_its_binding() {
        let dir = std::env::temp_dir().join(format!("deref-fd-link-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let link = dir.join("fd-link");
        let target = dir.join("data-file");
        std::fs::write(&target, b"x").unwrap();
        if link.exists() {
            std::fs::remove_file(&link).unwrap();
        }
        std::os::unix::fs::symlink(&target, &link).unwrap();

        let host_link = link.to_str().unwrap().as_bytes().to_vec();
        let host_target = target.to_str().unwrap().as_bytes().to_vec();

        let mut path = b"/proc/42/fd/3".to_vec();
        let mut host_path = Vec::new();
        let status = deref_fd_link(
            &mut path,
            Some(&mut host_path),
            |referee| {
                *referee = host_link.clone();
                Ok(())
            },
            |referee, link_path| {
                assert_eq!(link_path, host_link.as_slice());
                // Back to the guest.
                *referee = b"/data/file".to_vec();
                Ok(())
            },
        );
        assert_eq!(status, Ok(1));
        assert_eq!(path, b"/data/file");
        assert_eq!(host_path, host_target);

        // A pipe is not in the file system.
        let pipe = dir.join("pipe-link");
        if pipe.exists() {
            std::fs::remove_file(&pipe).unwrap();
        }
        std::os::unix::fs::symlink("pipe:[1234]", &pipe).unwrap();
        let pipe_host = pipe.to_str().unwrap().as_bytes().to_vec();
        let mut path = b"/proc/42/fd/4".to_vec();
        let status = deref_fd_link(
            &mut path,
            None,
            |referee| {
                *referee = pipe_host.clone();
                Ok(())
            },
            |_, _| Ok(()),
        );
        assert_eq!(status, Err(-20));

        // A missing link: -ENOENT.
        let mut path = b"/proc/42/fd/5".to_vec();
        let status = deref_fd_link(
            &mut path,
            None,
            |referee| {
                *referee = b"/no/such/link".to_vec();
                Ok(())
            },
            |_, _| Ok(()),
        );
        assert_eq!(status, Err(-2));

        std::fs::remove_dir_all(&dir).unwrap();
    }
}

#[cfg(test)]
mod resolve_openat2_in_root_tests {
    use super::*;
    use std::cell::RefCell;

    const RESOLVE_IN_ROOT: u64 = 0x10;
    const RESOLVE_NO_MAGICLINKS: u64 = 0x02;

    #[test]
    fn without_resolve_in_root_nothing_happens() {
        let called = RefCell::new(false);
        let status = resolve_openat2_in_root(
            0,
            0,
            b"/a/b",
            -100,
            |_| {
                *called.borrow_mut() = true;
                Ok("/".to_string())
            },
            |_, _, _| Ok("/resolved".to_string()),
            |_| Ok(()),
        );
        assert_eq!(status, Ok(()));
        assert!(!*called.borrow());
    }

    #[test]
    fn an_empty_path_is_left_to_the_kernel() {
        let status = resolve_openat2_in_root(
            0,
            RESOLVE_IN_ROOT,
            b"",
            -100,
            |_| Ok("/".to_string()),
            |_, _, _| Ok("/resolved".to_string()),
            |_| Ok(()),
        );
        assert_eq!(status, Ok(()));
    }

    #[test]
    fn the_resolved_path_is_written_back() {
        let seen = RefCell::new(Vec::new());
        let written = RefCell::new(Vec::new());
        let status = resolve_openat2_in_root(
            0o400000, // O_NOFOLLOW
            RESOLVE_IN_ROOT,
            b"/a/../b",
            7,
            |dir_fd| {
                seen.borrow_mut().push(format!("root {dir_fd}"));
                Ok("/guest-cwd".to_string())
            },
            |root, user_path, deref| {
                seen.borrow_mut()
                    .push(format!("canon {root} {user_path} {deref}"));
                Ok("/resolved".to_string())
            },
            |path| {
                *written.borrow_mut() = path.to_vec();
                Ok(())
            },
        );
        assert_eq!(status, Ok(()));
        assert_eq!(*seen.borrow(), ["root 7", "canon /guest-cwd /a/../b false"]);
        assert_eq!(*written.borrow(), b"/resolved");
    }

    #[test]
    fn a_magic_link_is_an_eloop_when_asked() {
        let status = resolve_openat2_in_root(
            0,
            RESOLVE_IN_ROOT | RESOLVE_NO_MAGICLINKS,
            b"/proc/self/fd/1",
            -100,
            |_| Ok("/".to_string()),
            |_, _, _| Err(-18), // -EXDEV
            |_| Ok(()),
        );
        assert_eq!(status, Err(-40)); // -ELOOP

        // Without RESOLVE_NO_MAGICLINKS, the -EXDEV is reported as is.
        let status = resolve_openat2_in_root(
            0,
            RESOLVE_IN_ROOT,
            b"/proc/self/fd/1",
            -100,
            |_| Ok("/".to_string()),
            |_, _, _| Err(-18),
            |_| Ok(()),
        );
        assert_eq!(status, Err(-18));

        // Any other error is kept too.
        let status = resolve_openat2_in_root(
            0,
            RESOLVE_IN_ROOT | RESOLVE_NO_MAGICLINKS,
            b"/x",
            -100,
            |_| Ok("/".to_string()),
            |_, _, _| Err(-2),
            |_| Ok(()),
        );
        assert_eq!(status, Err(-2));

        // A failing root lookup stops there.
        let status = resolve_openat2_in_root(
            0,
            RESOLVE_IN_ROOT,
            b"/x",
            -100,
            |_| Err(-9),
            |_, _, _| Ok("/resolved".to_string()),
            |_| Ok(()),
        );
        assert_eq!(status, Err(-9));
    }
}

#[cfg(test)]
mod translate_sysarg_tests {
    use super::*;
    use std::cell::RefCell;

    #[test]
    fn the_path_is_translated_at_the_cwd() {
        let seen = RefCell::new(Vec::new());
        let status = translate_sysarg(b"bin/sh", Type::Regular, &mut |dir_fd, path, r#type| {
            seen.borrow_mut()
                .push((dir_fd, path.to_vec(), r#type == Type::Regular));
            Ok(Some(b"/root/bin/sh".to_vec()))
        });
        assert_eq!(status, Ok(Some(b"/root/bin/sh".to_vec())));
        assert_eq!(*seen.borrow(), [(-100, b"bin/sh".to_vec(), true)]);

        // A NULL argument (an empty path) is passed along.
        let status = translate_sysarg(b"", Type::Symlink, &mut |_, path, _| {
            assert!(path.is_empty());
            Ok(None)
        });
        assert_eq!(status, Ok(None));

        // An error is returned as is.
        let status = translate_sysarg(b"missing", Type::Symlink, &mut |_, _, _| Err(-2));
        assert_eq!(status, Err(-2));
    }

    #[test]
    fn an_unlinked_path_is_kept_only_after_a_bind_mount() {
        // No bind mount yet: the plain translation, nothing kept.
        let kept = translate_unlinked_path(
            -100,
            b"/file",
            true,
            false,
            |dir_fd, path, r#type| {
                assert_eq!(
                    (dir_fd, path, r#type),
                    (-100, b"/file".as_slice(), Type::Symlink)
                );
                Ok(Some(b"/root/file".to_vec()))
            },
            |_, _, _| panic!("translate_path_guest must not be called"),
            |_| panic!("set_sysarg_path must not be called"),
        );
        assert_eq!(kept, Ok(None));

        // After a bind mount: the host and guest paths are kept.
        let written = RefCell::new(Vec::new());
        let kept = translate_unlinked_path(
            -100,
            b"/file",
            true,
            true,
            |_, _, _| panic!("translate_path2 must not be called"),
            |dir_fd, path, deref| {
                assert_eq!((dir_fd, path, deref), (-100, b"/file".as_slice(), false));
                Ok((b"/host/file".to_vec(), b"/guest/file".to_vec()))
            },
            |host_path| {
                *written.borrow_mut() = host_path.to_vec();
                Ok(())
            },
        );
        assert_eq!(
            kept,
            Ok(Some((b"/host/file".to_vec(), b"/guest/file".to_vec())))
        );
        assert_eq!(*written.borrow(), b"/host/file");

        // keep == false: the plain translation again.
        let kept = translate_unlinked_path(
            -100,
            b"/file",
            false,
            true,
            |_, _, _| Ok(None),
            |_, _, _| panic!("translate_path_guest must not be called"),
            |_| panic!("set_sysarg_path must not be called"),
        );
        assert_eq!(kept, Ok(None));

        // A NULL path is translated as such.
        let kept = translate_unlinked_path(
            -100,
            b"",
            true,
            true,
            |_, path, _| {
                assert!(path.is_empty());
                Ok(None)
            },
            |_, _, _| panic!("translate_path_guest must not be called"),
            |_| panic!("set_sysarg_path must not be called"),
        );
        assert_eq!(kept, Ok(None));

        // A failing guest translation: -errno.
        let kept = translate_unlinked_path(
            -100,
            b"/file",
            true,
            true,
            |_, _, _| panic!("translate_path2 must not be called"),
            |_, _, _| Err(-2),
            |_| panic!("set_sysarg_path must not be called"),
        );
        assert_eq!(kept, Err(-2));
    }
}

pub mod open_path;
