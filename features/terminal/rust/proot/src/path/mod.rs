//! Path handling: translation between the guest and host namespaces.
//!
//! This is the port of `path/path.c`. The C code passes `char path[PATH_MAX]`
//! buffers around; the port returns `Vec<u8>` (paths are bytes, not UTF-8) and
//! uses the same `-errno` error convention.

#![allow(dead_code)]

pub mod binding;
pub mod canon;
pub mod f2fs;
pub mod glue;
pub mod proc;
pub mod temp;

use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_int, c_ulong};

use crate::compat::{PATH_MAX, PATH_SEPARATOR};
use crate::note::{self, ERROR, INTERNAL, SYSTEM, WARNING};
use crate::tracee::{FileSystemNameSpace, Tracee};

use binding::Binding;

pub use binding::{get_binding, get_path_binding, get_root, substitute_binding};

/// `AT_FDCWD`.
pub const AT_FDCWD: c_int = -100;

const ENOENT: i32 = libc::ENOENT;
const ENAMETOOLONG: i32 = libc::ENAMETOOLONG;
const ENOTDIR: i32 = libc::ENOTDIR;
const EPEM: i32 = libc::EPERM;
const EACCES: i32 = libc::EACCES;
const ELOOP: i32 = libc::ELOOP;
const EXDEV: i32 = libc::EXDEV;

/// Which side of a binding a path belongs to (`Side` in `path.h`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Side {
    Guest,
    Host,
    Pending,
}

/// Kind of a path component (`Type` in `path.h`).
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Type {
    Regular,
    Symlink,
}

/// Result of `compare_paths()` (`Comparison` in `path.h`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Comparison {
    PathsAreEqual,
    Path1IsPrefix,
    Path2IsPrefix,
    PathsAreNotComparable,
}

/// Whether a component is the last one, and how it ends (`Finality` in
/// `path.h`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Finality {
    NotFinal,
    FinalNormal,
    FinalSlash,
    FinalDot,
}

impl Finality {
    /// `IS_FINAL(finality)`.
    pub fn is_final(self) -> bool {
        self != Finality::NotFinal
    }
}

/// The C `Path` struct, with the path as bytes.
#[derive(Clone, Debug)]
pub struct Path {
    pub path: Vec<u8>,
    pub side: Side,
}

impl Path {
    pub fn new(path: Vec<u8>, side: Side) -> Path {
        Path { path, side }
    }

    pub fn len(&self) -> usize {
        self.path.len()
    }
}

/// Bytes of a C string, or an empty slice for NULL.
pub fn bytes(ptr: *const c_char) -> Vec<u8> {
    if ptr.is_null() {
        return Vec::new();
    }
    unsafe { CStr::from_ptr(ptr) }.to_bytes().to_vec()
}

fn show(path: &[u8]) -> String {
    String::from_utf8_lossy(path).into_owned()
}

fn errno() -> i32 {
    unsafe { *crate::compat::errno_location() }
}

/// `FD_PATHS_SIZE`.
pub const FD_PATHS_SIZE: usize = 64;

struct FdPath {
    pid: i32,
    fd: c_int,
    guest: Vec<u8>,
    translated: Vec<u8>,
    host: Vec<u8>,
}

impl FdPath {
    const EMPTY: Option<FdPath> = None;
}

struct FdPaths {
    entries: [Option<FdPath>; FD_PATHS_SIZE],
    next: usize,
    count: usize,
}

static mut FD_PATHS: FdPaths = FdPaths {
    entries: [FdPath::EMPTY; FD_PATHS_SIZE],
    next: 0,
    count: 0,
};

#[allow(static_mut_refs)]
fn fd_paths() -> &'static mut FdPaths {
    unsafe { &mut *std::ptr::addr_of_mut!(FD_PATHS) }
}

/// `tracee->fs`, borrowed.
pub fn tracee_fs(tracee: &Tracee) -> &FileSystemNameSpace {
    assert!(!tracee.fs.is_null());
    unsafe { &*tracee.fs }
}

/// `tracee->fs`, borrowed mutably.
pub fn tracee_fs_mut(tracee: &Tracee) -> &mut FileSystemNameSpace {
    assert!(!tracee.fs.is_null());
    unsafe { &mut *tracee.fs }
}

/// `join_paths()`: join `parts` with single separators, adding no leading one.
///
/// Returns -ENAMETOOLONG when the result would not fit in `PATH_MAX`.
pub fn join_paths(parts: &[&[u8]]) -> Result<Vec<u8>, i32> {
    let mut result: Vec<u8> = Vec::new();

    for part in parts {
        let length = result.len();
        if length > 0 && result[length - 1] != PATH_SEPARATOR && part.first() != Some(&PATH_SEPARATOR) {
            // A new separator is needed.
            if length + part.len() + 2 >= PATH_MAX as usize {
                return Err(-ENAMETOOLONG);
            }
            result.push(PATH_SEPARATOR);
            result.extend_from_slice(part);
        } else if length > 0 && result[length - 1] == PATH_SEPARATOR && part.first() == Some(&PATH_SEPARATOR) {
            // Both sides already have a separator.
            if length + part.len() >= PATH_MAX as usize {
                return Err(-ENAMETOOLONG);
            }
            result.extend_from_slice(&part[1..]);
        } else {
            if length + part.len() + 1 >= PATH_MAX as usize {
                return Err(-ENAMETOOLONG);
            }
            result.extend_from_slice(part);
        }
    }

    Ok(result)
}

/// `compare_paths2()`: compare two canonical paths of known length.
pub fn compare_paths2(path1: &[u8], path2: &[u8]) -> Comparison {
    let mut length1 = path1.len();
    let mut length2 = path2.len();

    if length1 == 0 || length2 == 0 {
        return Comparison::PathsAreNotComparable;
    }

    // Remove potential trailing '/'.
    if path1[length1 - 1] == PATH_SEPARATOR {
        length1 -= 1;
    }
    if path2[length2 - 1] == PATH_SEPARATOR {
        length2 -= 1;
    }

    // Compare the common part. The sentinel check mirrors the C
    // implementation: the component boundary of the shorter path must be a
    // separator or the end of the longer one.
    let (length_min, sentinel) = if length1 < length2 {
        (length1, path2.get(length1).copied())
    } else {
        (length2, path1.get(length2).copied())
    };

    if sentinel.is_some() && sentinel != Some(PATH_SEPARATOR) {
        return Comparison::PathsAreNotComparable;
    }

    if path1[..length_min] != path2[..length_min] {
        return Comparison::PathsAreNotComparable;
    }

    match length1.cmp(&length2) {
        std::cmp::Ordering::Equal => Comparison::PathsAreEqual,
        std::cmp::Ordering::Less => Comparison::Path1IsPrefix,
        std::cmp::Ordering::Greater => Comparison::Path2IsPrefix,
    }
}

/// `compare_paths()`.
pub fn compare_paths(path1: &[u8], path2: &[u8]) -> Comparison {
    compare_paths2(path1, path2)
}

/// `which()`: canonicalize `command` to an absolute host path.
///
/// Returns -errno when the command cannot be found or run.
pub fn which(
    mut tracee: Option<&mut Tracee>,
    paths: Option<&[&[u8]]>,
    command: &[u8],
) -> Result<Vec<u8>, i32> {
    let mut explicit = false;
    let mut absolute_used = Vec::new();
    let mut result = Vec::new();
    let mut first = true;

    // Quick check to see if the command is likely to exist.
    let mut search_paths: Vec<Vec<u8>> = Vec::new();
    if let Some(paths) = paths {
        for path in paths {
            search_paths.push(path.to_vec());
        }
    } else {
        // Use $PATH when the command is not an explicit path.
        if command.contains(&PATH_SEPARATOR) {
            explicit = true;
            search_paths.push(b"/".to_vec());
        } else {
            let path_env = std::env::var_os("PATH")
                .map(|value| {
                    use std::os::unix::ffi::OsStrExt;
                    value.as_bytes().to_vec()
                })
                .unwrap_or_else(|| b"/bin:/usr/bin".to_vec());
            for path in path_env.split(|&byte| byte == b':') {
                search_paths.push(if path.is_empty() { b".".to_vec() } else { path.to_vec() });
            }
        }
    }

    for path in search_paths {
        let joined = join_paths(&[&path, command])?;
        let host_path = match realpath2(tracee.as_deref_mut(), &joined, true) {
            Ok(path) => path,
            Err(error) if error == -EACCES => continue,
            Err(error) => return Err(error),
        };

        // Check this is a regular file.
        let c_path = CString::new(host_path.clone()).unwrap_or_default();
        let mut statl: libc::stat = unsafe { std::mem::zeroed() };
        if unsafe { libc::stat(c_path.as_ptr(), &mut statl) } < 0 {
            continue;
        }
        if (statl.st_mode as u32) & crate::compat::S_IFMT != crate::compat::S_IFREG {
            if let Some(tracee) = tracee.as_deref_mut() {
                note::note(
                    Some(tracee),
                    WARNING,
                    note::USER,
                    &format!("\"{}\" is not a regular file", show(&host_path)),
                );
            }
            continue;
        }
        if (statl.st_mode as u32) & 0o100 == 0 {
            if let Some(tracee) = tracee.as_deref_mut() {
                note::note(
                    Some(tracee),
                    WARNING,
                    note::USER,
                    &format!("\"{}\" is not executable", show(&host_path)),
                );
            }
            continue;
        }

        if explicit {
            return Ok(host_path);
        }

        // Keep the first absolute path found.
        if absolute_used.is_empty() {
            absolute_used = host_path.clone();
        }

        // The command must be an absolute path, and keep its own name when
        // following a symlink, so argv[0] stays the command.
        let guest_path = guest_realpath(tracee.as_deref_mut(), &joined, false)?;
        if guest_path == command || guest_path.ends_with(command) || command.starts_with(b"./") {
            result = host_path;
            break;
        }
        let _ = first;
        first = false;
        result = host_path;
        break;
    }

    if result.is_empty() {
        if explicit {
            return Err(-ENOENT);
        }
        if !absolute_used.is_empty() {
            return Ok(absolute_used);
        }
        if let Some(tracee) = tracee.as_deref_mut() {
            let root = binding::get_root(tracee);
            let cwd = getcwd2(tracee).unwrap_or_else(|_| b"?".to_vec());
            note::note(
                Some(tracee),
                WARNING,
                note::USER,
                &format!(
                    "'{}' not found (root = {}, cwd = {}, $PATH={})",
                    show(command),
                    show(&root),
                    show(&cwd),
                    std::env::var("PATH").unwrap_or_else(|_| "<unset>".into())
                ),
            );
        }
        return Err(-EACCES);
    }

    Ok(result)
}

/// Resolve `path` as a guest path (helper for `which`).
fn guest_realpath(
    mut tracee: Option<&mut Tracee>,
    path: &[u8],
    deref_final: bool,
) -> Result<Vec<u8>, i32> {
    let base = if path.first() == Some(&PATH_SEPARATOR) {
        b"/".to_vec()
    } else {
        match tracee.as_deref_mut() {
            Some(tracee) => getcwd2(tracee)?,
            None => {
                let mut buffer = vec![0u8; PATH_MAX as usize];
                let status = unsafe { libc::getcwd(buffer.as_mut_ptr() as *mut c_char, buffer.len()) };
                if status.is_null() {
                    return Err(-errno());
                }
                buffer
            }
        }
    };
    let joined = join_paths(&[&base, path])?;
    let mut result = b"/".to_vec();
    match tracee.as_deref_mut() {
        Some(tracee) => {
            let mut guest = joined.clone();
            let status = canon::canonicalize_full(tracee, &mut guest, deref_final, &mut result);
            if status < 0 {
                return Err(status);
            }
        }
        None => result = joined,
    }
    Ok(result)
}

/// `realpath2()`: canonicalize `path` as a host path.
pub fn realpath2(tracee: Option<&mut Tracee>, path: &[u8], deref_final: bool) -> Result<Vec<u8>, i32> {
    if let Some(tracee) = tracee {
        return translate_path(tracee, AT_FDCWD, path, deref_final);
    }

    let name_offset = match path.iter().rposition(|&byte| byte == PATH_SEPARATOR) {
        Some(offset) => offset + 1,
        None => 0,
    };
    let name = &path[name_offset..];

    // realpath(3) dereferences the final component in any case: a symbolic
    // link to a multi-call program would be run under the name of that
    // program.
    if deref_final || name.is_empty() || name == b"." || name == b".." {
        return temp::realpath(path).ok_or_else(|| -errno());
    }

    if name_offset >= PATH_MAX as usize {
        return Err(-ENAMETOOLONG);
    }
    let parent = &path[..name_offset.saturating_sub(1).min(path.len())];
    let parent = if parent.is_empty() { b".".to_vec() } else { parent.to_vec() };
    let resolved_parent = temp::realpath(&parent).ok_or_else(|| -errno())?;
    join_paths(&[&resolved_parent, name])
}

/// `getcwd2()`: the guest current working directory of `tracee`, or the host
/// one when `tracee` is NULL.
pub fn getcwd2(tracee: &Tracee) -> Result<Vec<u8>, i32> {
    let cwd = &tracee_fs(tracee).cwd;
    if cwd.len() >= PATH_MAX as usize {
        return Err(-ENAMETOOLONG);
    }
    Ok(cwd.clone())
}

/// `chop_finality()`: drop the trailing "/" or "/." that `canonicalize()`
/// keeps.
pub fn chop_finality(path: &mut Vec<u8>) {
    let length = path.len();
    if length >= 2 && path[length - 2] == PATH_SEPARATOR && path[length - 1] == b'.' {
        let keep = if length > 2 { length - 2 } else { 1 };
        path.truncate(keep);
    } else if length > 1 && path[length - 1] == PATH_SEPARATOR {
        path.pop();
    }
}

/// `guest_canonicalize()`: canonicalize `user_path` as a guest path, with the
/// finality stripped.
pub fn guest_canonicalize(tracee: &mut Tracee, user_path: &[u8]) -> Result<Vec<u8>, i32> {
    let base = if user_path.first() == Some(&PATH_SEPARATOR) {
        b"/".to_vec()
    } else {
        getcwd2(tracee)?
    };
    let mut guest_path = base;
    let mut canonical = guest_path.clone();
    let mut user_path = user_path.to_vec();
    let status = canon::canonicalize_full(tracee, &mut user_path, true, &mut canonical);
    if status < 0 {
        return Err(status);
    }
    guest_path = canonical;
    chop_finality(&mut guest_path);
    Ok(guest_path)
}

fn guest_path_bytes(user_path: &[u8]) -> Vec<u8> {
    user_path.to_vec()
}

/// `readlink_proc_pid_fd()`: the value of `/proc/<pid>/fd/<fd>`.
pub fn readlink_proc_pid_fd(pid: i32, fd: c_int, path: &mut Vec<u8>) -> i32 {
    let link = format!("/proc/{pid}/fd/{fd}");
    let mut buffer = vec![0u8; PATH_MAX as usize];
    let status = unsafe {
        libc::readlink(
            link.as_ptr() as *const c_char,
            buffer.as_mut_ptr() as *mut c_char,
            buffer.len(),
        )
    };
    if status < 0 {
        return -libc::EBADF;
    }
    if status as usize >= PATH_MAX as usize {
        return -ENAMETOOLONG;
    }
    buffer.truncate(status as usize);
    *path = buffer;
    0
}

/// `clear_fd_path()`.
fn clear_fd_path(index: usize) {
    let paths = fd_paths();
    if paths.entries[index].is_some() {
        paths.count = paths.count.saturating_sub(1);
    }
    paths.entries[index] = None;
}

/// `remember_fd_path()`: remember that `fd` of `pid` was opened through
/// `guest_path`, a canonicalized guest path.
pub fn remember_fd_path(tracee: &Tracee, pid: i32, fd: c_int, guest_path: &[u8]) {
    let mut translated_path = guest_path.to_vec();
    let mut real_path = Vec::new();

    let valid = substitute_binding(tracee, Side::Guest, &mut translated_path) >= 0
        && readlink_proc_pid_fd(pid, fd, &mut real_path) == 0
        && real_path.first() == Some(&PATH_SEPARATOR);

    let (guest, translated, host) = if valid {
        (guest_path.to_vec(), translated_path, real_path)
    } else {
        (Vec::new(), Vec::new(), Vec::new())
    };

    let paths = fd_paths();

    // Reuse the entry of this very descriptor, if any: it is stale.
    let mut slot = FD_PATHS_SIZE;
    for index in 0..FD_PATHS_SIZE {
        if let Some(entry) = &paths.entries[index] {
            if entry.pid == pid && entry.fd == fd {
                slot = index;
                break;
            }
        }
    }
    if slot == FD_PATHS_SIZE {
        slot = paths.next;
        paths.next = (paths.next + 1) % FD_PATHS_SIZE;
    }

    clear_fd_path(slot);

    if !guest.is_empty() && !translated.is_empty() && !host.is_empty() {
        paths.count += 1;
        paths.entries[slot] = Some(FdPath {
            pid,
            fd,
            guest,
            translated,
            host,
        });
    } else {
        paths.entries[slot] = None;
    }
}

/// `forget_fd_path()`: drop the entry of `fd`, or of all the descriptors of
/// `pid` when `fd` is negative.
pub fn forget_fd_path(pid: i32, fd: c_int) {
    let paths = fd_paths();
    for index in 0..FD_PATHS_SIZE {
        let matches = match &paths.entries[index] {
            Some(entry) => entry.pid == pid && (fd < 0 || entry.fd == fd),
            None => false,
        };
        if matches {
            clear_fd_path(index);
        }
    }
}

/// `forget_closed_fd_paths()`: drop the entries of the descriptors of `pid`
/// that are closed or now refer to another host path.
pub fn forget_closed_fd_paths(pid: i32) {
    if fd_paths().count == 0 {
        return;
    }

    let mut to_clear = Vec::new();
    {
        let paths = fd_paths();
        for index in 0..FD_PATHS_SIZE {
            let Some(entry) = &paths.entries[index] else {
                continue;
            };
            if entry.pid != pid {
                continue;
            }
            let mut real_path = Vec::new();
            if readlink_proc_pid_fd(pid, entry.fd, &mut real_path) == 0
                && real_path == entry.host
            {
                continue;
            }
            to_clear.push(index);
        }
    }
    for index in to_clear {
        clear_fd_path(index);
    }
}

/// `recall_fd_path()`: replace `path` with the guest path `fd` was opened
/// through, when it still leads there.
fn recall_fd_path(tracee: &Tracee, pid: i32, fd: c_int, path: &mut Vec<u8>) -> bool {
    let paths = fd_paths();
    for index in 0..FD_PATHS_SIZE {
        let Some(entry) = &paths.entries[index] else {
            continue;
        };
        if entry.pid != pid || entry.fd != fd {
            continue;
        }
        if entry.host != *path {
            return false;
        }
        let mut translated = entry.guest.clone();
        if substitute_binding(tracee, Side::Guest, &mut translated) < 0
            || translated != entry.translated
        {
            return false;
        }
        *path = entry.guest.clone();
        return true;
    }
    false
}

/// `get_fd_guest_path()`: the guest path of the file `fd` refers to.
pub fn get_fd_guest_path(tracee: &Tracee, fd: c_int, guest_path: &mut Vec<u8>) -> i32 {
    let status = readlink_proc_pid_fd(tracee.pid, fd, guest_path);
    if status < 0 {
        return status;
    }

    // Named file descriptors may reference special objects like pipes,
    // sockets, inodes, ... Such objects do not belong to the file-system.
    if guest_path.first() != Some(&PATH_SEPARATOR) {
        return -ENOTDIR;
    }

    if recall_fd_path(tracee, tracee.pid, fd, guest_path) {
        return 0;
    }

    // Remove the leading "root" part of the base.
    detranslate_path(tracee, guest_path, None)
}

/// `translate_path()`: the host path of `user_path`, resolved from `dir_fd`.
pub fn translate_path(
    tracee: &mut Tracee,
    dir_fd: c_int,
    user_path: &[u8],
    deref_final: bool,
) -> Result<Vec<u8>, i32> {
    let (result, _guest) = translate_path_guest(tracee, dir_fd, user_path, deref_final)?;
    Ok(result)
}

/// `translate_path_guest()`: like `translate_path()`, and also returns the
/// canonicalized guest path.
pub fn translate_path_guest(
    tracee: &mut Tracee,
    dir_fd: c_int,
    user_path: &[u8],
    deref_final: bool,
) -> Result<(Vec<u8>, Vec<u8>), i32> {
    let mut result;

    if user_path.first() == Some(&PATH_SEPARATOR) {
        result = b"/".to_vec();
    } else if dir_fd != AT_FDCWD {
        result = Vec::new();
        let status = get_fd_guest_path(tracee, dir_fd, &mut result);
        if status < 0 {
            return Err(status);
        }
    } else {
        result = getcwd2(tracee)?;
    }

    note::verbose(tracee,
        2,
        &format!(
            "vpid {}: translate(\"{}\" + \"{}\")",
            tracee.vpid,
            show(&result),
            show(user_path)
        ),
    );

    let mut guest_path = Vec::new();
    let joined = join_paths(&[&result, user_path])?;
    result = b"/".to_vec();

    // Canonicalize regarding the new root.
    let mut joined = joined;
    let status = canon::canonicalize_full(tracee, &mut joined, deref_final, &mut result);
    if status < 0 {
        return Err(status);
    }

    // Without the final "/" or "/." canonicalize() keeps to tell a directory
    // is expected.
    guest_path = result.clone();
    chop_finality(&mut guest_path);

    // Final binding substitution, since canonicalize() works from the guest
    // point-of-view.
    let status = substitute_binding(tracee, Side::Guest, &mut result);
    if status < 0 {
        return Err(status);
    }

    note::verbose(tracee,
        2,
        &format!("vpid {}:          -> \"{}\"", tracee.vpid, show(&result)),
    );

    Ok((result, guest_path))
}

/// `detranslate_path()`: strip the root prefix from `path` and apply the host
/// bindings.
///
/// Returns 0 when nothing was done, otherwise the length of the new path
/// including its terminator, or -errno.
pub fn detranslate_path(
    tracee: &Tracee,
    path: &mut Vec<u8>,
    t_referrer: Option<&[u8]>,
) -> i32 {
    if path.len() >= PATH_MAX as usize {
        return -ENAMETOOLONG;
    }
    if path.first() != Some(&PATH_SEPARATOR) {
        return 0;
    }

    let mut sanity_check;
    let mut follow_binding;

    match t_referrer {
        Some(referrer) => {
            sanity_check = false;
            follow_binding = false;

            if compare_paths(b"/proc", referrer) == Comparison::Path1IsPrefix {
                // Some links in "/proc" are generated dynamically by the
                // kernel; PRoot has to emulate some of them.
                let mut fd_pid = 0i32;
                let mut fd_number = 0i32;
                if parse_proc_fd(referrer, &mut fd_pid, &mut fd_number)
                    && recall_fd_path(tracee, fd_pid, fd_number, path)
                {
                    return path.len() as i32 + 1;
                }

                let new_length = proc::readlink_proc2(tracee, path, referrer);
                if new_length < 0 {
                    return new_length;
                }
                if new_length != 0 {
                    return new_length + 1;
                }

                // Always resolve bindings for symlinks in "/proc": they
                // always point to the emulated file-system namespace.
                follow_binding = true;
            } else if !belongs_to_guestfs(tracee, referrer) {
                let binding_referree = get_path_binding(tracee, Side::Host, path);
                let binding_referrer = get_path_binding(tracee, Side::Host, referrer);
                let Some(binding_referrer) = binding_referrer else {
                    return -EACCES;
                };

                // Resolve bindings for symlinks that belong to a binding and
                // point to the same binding.
                if let Some(referree) = binding_referree {
                    follow_binding =
                        compare_paths(&referree, &binding_referrer) == Comparison::PathsAreEqual;
                }
            }
        }
        None => {
            sanity_check = true;
            follow_binding = true;
        }
    }

    if follow_binding {
        match substitute_binding(tracee, Side::Host, path) {
            0 => return 0,
            1 => return path.len() as i32 + 1,
            _ => {}
        }
    }

    let root = binding::get_root(tracee);
    match compare_paths(&root, path) {
        Comparison::Path1IsPrefix => {
            // Remove the leading part, that is, the "root".
            let prefix_length = if root.len() == 1 { 0 } else { root.len() };
            let new_length = path.len() - prefix_length;
            path.drain(..prefix_length);
            debug_assert_eq!(path.len(), new_length);
            sanity_check = false;
            return new_length as i32 + 1;
        }
        Comparison::PathsAreEqual => {
            *path = b"/".to_vec();
            return 2;
        }
        _ => {
            // Ensure the path is within the new root.
            if sanity_check {
                return -EPEM;
            }
            return 0;
        }
    }
}

fn parse_proc_fd(referrer: &[u8], pid: &mut i32, fd: &mut i32) -> bool {
    let text = String::from_utf8_lossy(referrer);
    let mut parts = text.split('/');
    // "", "proc", pid, "fd", number
    let _ = parts.next();
    if parts.next() != Some("proc") {
        return false;
    }
    let Ok(pid_value) = parts.next().unwrap_or("x").parse::<i32>() else {
        return false;
    };
    if parts.next() != Some("fd") {
        return false;
    }
    let Some(fd_part) = parts.next() else {
        return false;
    };
    let digits: String = fd_part.chars().take_while(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() {
        return false;
    }
    let Ok(fd_value) = digits.parse::<i32>() else {
        return false;
    };
    *pid = pid_value;
    *fd = fd_value;
    true
}

/// `belongs_to_guestfs()`: whether `host_path` is inside the guest rootfs and
/// not part of a binding.
pub fn belongs_to_guestfs(tracee: &Tracee, host_path: &[u8]) -> bool {
    let root = binding::get_root(tracee);
    let comparison = compare_paths(&root, host_path);
    comparison == Comparison::PathsAreEqual || comparison == Comparison::Path1IsPrefix
}

/// `foreach_fd()`: call `callback` on every open file descriptor of the
/// tracee.
fn foreach_fd(tracee: &Tracee, callback: &mut dyn FnMut(&Tracee, c_int, &[u8]) -> i32) -> i32 {
    let proc_fd = format!("/proc/{}/fd", tracee.pid);
    let c_proc_fd = CString::new(proc_fd.clone()).unwrap_or_default();
    let dir = unsafe { libc::opendir(c_proc_fd.as_ptr()) };
    if dir.is_null() {
        return 0;
    }

    let mut status = 0;
    loop {
        unsafe { *crate::compat::errno_location() = 0 };
        let entry = unsafe { libc::readdir(dir) };
        if entry.is_null() {
            break;
        }
        let name = unsafe { CStr::from_ptr((*entry).d_name.as_ptr()) }.to_bytes();
        if name == b"." || name == b".." {
            continue;
        }
        let link = format!("{proc_fd}/{}", String::from_utf8_lossy(name));
        let mut buffer = vec![0u8; PATH_MAX as usize];
        let length = unsafe {
            libc::readlink(
                link.as_ptr() as *const c_char,
                buffer.as_mut_ptr() as *mut c_char,
                buffer.len(),
            )
        };
        if length < 0 || length as usize >= PATH_MAX as usize {
            continue;
        }
        buffer.truncate(length as usize);
        if buffer.first() != Some(&PATH_SEPARATOR) {
            continue;
        }
        let fd: c_int = String::from_utf8_lossy(name).parse().unwrap_or(0);
        status = callback(tracee, fd, &buffer);
        if status < 0 {
            break;
        }
    }
    unsafe { libc::closedir(dir) };
    status
}

/// `list_open_fd()`: warn about the files that were already open when PRoot
/// attached.
pub fn list_open_fd(tracee: &Tracee) -> i32 {
    foreach_fd(tracee, &mut |tracee, fd, path| {
        note::verbose(tracee,
            1,
            &format!(
                "pid {}: access to \"{}\" (fd {}) won't be translated until closed",
                tracee.pid,
                show(path),
                fd
            ),
        );
        0
    })
}

/// `substitute_path_prefix()`: replace the first `old_prefix` bytes of `path`
/// with `new_prefix`.
///
/// Returns the new length, or -ENAMETOOLONG.
pub fn substitute_path_prefix(
    path: &mut Vec<u8>,
    old_prefix: &[u8],
    new_prefix: &[u8],
) -> i32 {
    let path_length = path.len();
    let old_prefix_length = old_prefix.len();
    let new_prefix_length = new_prefix.len();

    let mut new_length;

    if new_prefix_length == 1 {
        // "/foo" -> "/": substitute "/foo/bin" with "/bin", not "//bin".
        let tail = path_length.saturating_sub(old_prefix_length);
        if tail != 0 {
            path.drain(..old_prefix_length.min(path_length));
            new_length = tail;
        } else {
            *path = vec![PATH_SEPARATOR];
            new_length = 1;
        }
    } else if old_prefix_length == 1 {
        // "/" -> "/foo": substitute "/bin" with "/foo/bin", not "/foobin".
        new_length = new_prefix_length + path_length;
        if new_length >= PATH_MAX as usize {
            return -ENAMETOOLONG;
        }
        if path_length > 1 {
            let tail = path.clone();
            path.clear();
            path.extend_from_slice(new_prefix);
            path.extend_from_slice(&tail);
        } else {
            path.clear();
            path.extend_from_slice(new_prefix);
            new_length = new_prefix_length;
        }
    } else {
        // Generic case.
        new_length = path_length - old_prefix_length + new_prefix_length;
        if new_length >= PATH_MAX as usize {
            return -ENAMETOOLONG;
        }
        let tail = path[old_prefix_length.min(path_length)..].to_vec();
        path.truncate(new_prefix_length);
        path.clear();
        path.extend_from_slice(new_prefix);
        path.extend_from_slice(&tail);
    }

    debug_assert!(new_length < PATH_MAX as usize);
    new_length as i32
}

/// `open_fd`-style helper used by extensions: the guest path of a descriptor.
pub fn get_fd_path(tracee: &Tracee, fd: c_int) -> Result<Vec<u8>, i32> {
    let mut path = Vec::new();
    let status = get_fd_guest_path(tracee, fd, &mut path);
    if status < 0 {
        return Err(status);
    }
    Ok(path)
}

/// `open_fd`-style helper: the host path of a descriptor.
pub fn get_host_path(tracee: &Tracee, fd: c_int) -> Result<Vec<u8>, i32> {
    let mut path = Vec::new();
    let status = readlink_proc_pid_fd(tracee.pid, fd, &mut path);
    if status < 0 {
        return Err(status);
    }
    Ok(path)
}

/// `Path::length` equivalent.
pub fn path_length(path: &Path) -> usize {
    path.len()
}

/// `Path::path` as a slice.
pub fn path_bytes(path: &Path) -> &[u8] {
    &path.path
}

/// The path a `Binding` points to on `side`, as bytes.
pub fn binding_path(binding: &Binding, side: Side) -> &[u8] {
    match side {
        Side::Guest | Side::Pending => &binding.guest,
        Side::Host => &binding.host,
    }
}

/// `c_ulong` view of a syscall argument, for extension callbacks.
pub fn word_of(value: c_ulong) -> crate::compat::Word {
    value as crate::compat::Word
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn join_paths_inserts_single_separators() {
        assert_eq!(join_paths(&[b"/tmp", b"x"]).unwrap(), b"/tmp/x");
        assert_eq!(join_paths(&[b"/tmp/", b"/x/"]).unwrap(), b"/tmp/x/");
        assert_eq!(join_paths(&[b"", b"tmp"]).unwrap(), b"tmp");
    }

    #[test]
    fn join_paths_reports_long_paths() {
        let long = vec![b'a'; PATH_MAX as usize];
        assert_eq!(join_paths(&[b"/", &long]), Err(-ENAMETOOLONG));
    }

    #[test]
    fn compare_paths_follows_component_boundaries() {
        assert_eq!(compare_paths(b"/a/b", b"/a/b"), Comparison::PathsAreEqual);
        assert_eq!(compare_paths(b"/a", b"/a/b"), Comparison::Path1IsPrefix);
        assert_eq!(compare_paths(b"/a/b", b"/a"), Comparison::Path2IsPrefix);
        assert_eq!(
            compare_paths(b"/ab", b"/abc"),
            Comparison::PathsAreNotComparable
        );
        assert_eq!(compare_paths(b"/a/", b"/a"), Comparison::PathsAreEqual);
    }

    #[test]
    fn chop_finality_strips_only_finality() {
        let mut path = b"/a/b/".to_vec();
        chop_finality(&mut path);
        assert_eq!(path, b"/a/b");

        let mut path = b"/a/.".to_vec();
        chop_finality(&mut path);
        assert_eq!(path, b"/a");

        let mut path = b"/.".to_vec();
        chop_finality(&mut path);
        assert_eq!(path, b"/");

        let mut path = b"foo.".to_vec();
        chop_finality(&mut path);
        assert_eq!(path, b"foo.");
    }

    #[test]
    fn substitute_path_prefix_keeps_single_separator() {
        let mut path = b"/foo/bin".to_vec();
        assert_eq!(substitute_path_prefix(&mut path, b"/foo", b"/"), 4);
        assert_eq!(path, b"/bin");

        let mut path = b"/bin".to_vec();
        assert_eq!(substitute_path_prefix(&mut path, b"/", b"/foo"), 8);
        assert_eq!(path, b"/foo/bin");

        let mut path = b"/old/x".to_vec();
        assert_eq!(substitute_path_prefix(&mut path, b"/old", b"/new"), 6);
        assert_eq!(path, b"/new/x");
    }

    #[test]
    fn substitute_path_prefix_handles_root_alone() {
        let mut path = b"/".to_vec();
        substitute_path_prefix(&mut path, b"/", b"/foo");
        assert_eq!(path, b"/foo");
    }

    #[test]
    fn proc_fd_referrer_is_parsed() {
        let mut pid = 0;
        let mut fd = 0;
        assert!(parse_proc_fd(b"/proc/123/fd/7", &mut pid, &mut fd));
        assert_eq!((pid, fd), (123, 7));
        assert!(!parse_proc_fd(b"/proc/123/fd/", &mut pid, &mut fd));
        assert!(!parse_proc_fd(b"/etc/passwd", &mut pid, &mut fd));
    }
}

/// `detranslate_path()` reporting "nothing changed" as `None`.
pub fn detranslate_path_opt(
    tracee: &Tracee,
    path: &[u8],
    t_referrer: Option<&[u8]>,
) -> Option<Vec<u8>> {
    let mut path = path.to_vec();
    if detranslate_path(tracee, &mut path, t_referrer) == 0 {
        None
    } else {
        Some(path)
    }
}
