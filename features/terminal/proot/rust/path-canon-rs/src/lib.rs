//! Port of proot's path canonicalization (`path/canon.c`): resolving a guest
//! path component by component, in the guest namespace, following the
//! symbolic links through a [`Host`] that owns the tracee's bindings.
//!
//! The C works on mutable NUL-terminated buffers; here the path is a Rust
//! string that stays absolute, and the C string operations (trailing slash
//! skipping, the "don't pop over /" rule) are reproduced as they are.
//!
//! Ported: `pop_component()`, `next_component()`, `substitute_binding_stat()`
//! (as [`canonicalize_in`]'s host calls), `canonicalize_in()`,
//! `canonicalize()` and `canonicalize_in_root()`, with the `HOST_PATH` and
//! `SYMLINK_DEREFERENCED` extension notifications.
//!
//! Not ported here: the `build_glue()` call at binding initialization, which
//! is `glue-rs` (`path/glue.c`).

#![forbid(unsafe_code)]

use extension_rs::HostPathAccess;
use path_rs::port::compare_paths;
use path_rs::port::{join_paths, Comparison, PATH_MAX};

/// How a component ends the path, as `Finality` in `path/path.h`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Finality {
    /// More components follow.
    NotFinal,
    /// The last component.
    FinalNormal,
    /// The last component, and a directory was expected (a trailing slash).
    FinalSlash,
    /// The last component was ".": keep the trailing "/.".
    FinalDot,
}

impl Finality {
    /// The C `IS_FINAL()`.
    pub fn is_final(self) -> bool {
        self != Finality::NotFinal
    }
}

/// Port of `pop_component()`: remove the last component of an absolute
/// path, keeping the leading "/". Trailing slashes are skipped first, and
/// "/" itself stays "/".
pub fn pop_component(path: &mut String) {
    debug_assert!(path.starts_with('/'), "the C asserts path[0] == '/'");
    let bytes = path.as_bytes();
    let mut offset = bytes.len().wrapping_sub(1);

    // Don't pop over "/", it doesn't mean anything.
    if offset == 0 {
        return;
    }

    // Skip trailing path separators.
    while offset > 1 && bytes[offset] == b'/' {
        offset -= 1;
    }

    // Search for the previous path separator.
    while offset > 1 && bytes[offset] != b'/' {
        offset -= 1;
    }

    // Cut the end of the string before the last component. The offset is a
    // '/' or 1, both ASCII: always a char boundary.
    path.truncate(offset);
}

/// Port of `next_component()`: read the next component of `cursor`, updating
/// it past the component and its trailing separators. A component of
/// `NAME_MAX` bytes or more is `Err(-ENAMETOOLONG)`, like the C.
pub fn next_component<'a>(cursor: &mut &'a str) -> Result<(&'a str, Finality), i32> {
    const NAME_MAX: usize = 255;
    let bytes = cursor.as_bytes();
    let mut at = 0;

    // Skip leading path separators.
    while at < bytes.len() && bytes[at] == b'/' {
        at += 1;
    }

    // Find the next component.
    let start = at;
    while at < bytes.len() && bytes[at] != b'/' {
        at += 1;
    }
    let length = at - start;
    if length >= NAME_MAX {
        return Err(-36); // -ENAMETOOLONG
    }
    let component = &cursor[start..at];

    // A [link to a] directory is expected when a separator follows.
    let want_dir = at < bytes.len() && bytes[at] == b'/';

    // Skip trailing path separators.
    while at < bytes.len() && bytes[at] == b'/' {
        at += 1;
    }
    *cursor = &cursor[at..];

    let finality = if at == bytes.len() {
        if want_dir {
            Finality::FinalSlash
        } else {
            Finality::FinalNormal
        }
    } else {
        Finality::NotFinal
    };
    Ok((component, finality))
}

/// The actions of `readlink_proc()`.
pub const DEFAULT: i32 = 0;
/// The link was emulated: its content is already the guest path to
/// canonicalize.
pub const CANONICALIZE: i32 = 1;
/// The link was emulated and must not be dereferenced (nor canonicalized)
/// when it is the very final component.
pub const DONT_CANONICALIZE: i32 = 2;

/// What `substitute_binding_stat()` asks of the tracee: resolve bindings and
/// say what a path component is on the host side. A caller that owns the
/// tracee implements them, or resolves nothing for a plain path.
pub trait Host {
    /// `substitute_binding(tracee, GUEST, path)`: map a guest path to its
    /// host path (bindings applied), in place.
    fn substitute_binding(&mut self, guest_path: &mut String) -> Result<(), i32>;

    /// The `lstat(2)` part of `substitute_binding_stat()`: the mode of the
    /// host path, or `Err(-errno)` when it can not be read (`-ENOENT` when it
    /// does not exist or must be skipped, the f2fs bug). The `/linkerconfig`
    /// special case and the extension notifications belong to the caller.
    fn lstat(&mut self, host_path: &str) -> Result<u32, i32>;

    /// `readlink(host_path)`: the content of the symbolic link, `None` when
    /// it can not be read as one or is too long.
    fn readlink(&mut self, host_path: &str) -> Option<String>;

    /// `readlink_proc(tracee, scratch_path, proc_base, component, comparison)`:
    /// `(status, path)` where status is [`DEFAULT`], [`CANONICALIZE`],
    /// [`DONT_CANONICALIZE`] or `-errno`, as the C returns it.
    fn readlink_proc(
        &mut self,
        scratch_path: &str,
        proc_base: &str,
        component: &str,
        comparison: Comparison,
    ) -> (i32, Option<String>);

    /// `detranslate_path(tracee, path, referrer)`: remove the leading "root"
    /// part from a host path, in place. Errors are `-errno`.
    fn detranslate_path(&mut self, path: &mut String, referrer: &str) -> Result<(), i32>;

    /// `get_fd_guest_path(tracee, fd, path)`: the guest path of what the
    /// descriptor is open on. The default answers `-ENOTDIR`, for a caller
    /// without descriptors (no tracee): the C reads
    /// `/proc/<pid>/fd/<fd>` and needs a live process.
    fn fd_guest_path(&mut self, _fd: i32) -> Result<String, i32> {
        Err(-20) // -ENOTDIR
    }

    /// Whether the extensions are initialized: the C skips the HOST_PATH
    /// and SYMLINK_DEREFERENCED notifications while `tracee->glue_type`
    /// is not 0, which is the case during the initialization of a binding.
    fn extensions_initialized(&self) -> bool {
        true
    }

    /// `notify_extensions(tracee, GUEST_PATH, result, user_path)`: a guest
    /// path is about to be canonicalized. `result` is the base it starts
    /// from (the guest root, a descriptor's guest path or the cwd), which
    /// the extension may rewrite, and `user_path` what the tracee asked
    /// for. Returns the C's status: a negative one stops the translation,
    /// a positive one skips it (an extension translated the path itself).
    fn guest_path(&mut self, _result: &mut String, _user_path: &str) -> i32 {
        0
    }

    /// `notify_extensions(tracee, HOST_PATH, host_path, access)`: a
    /// canonicalized host path is being accessed; `access` is what lstat(2)
    /// reported for it, as the C passes it.
    fn host_path(&mut self, _host_path: &str, _access: HostPathAccess) -> i32 {
        0
    }

    /// `notify_extensions(tracee, SYMLINK_DEREFERENCED, host_path, content)`:
    /// a symbolic link is being dereferenced. `host_path` is its host path and
    /// `content` its content: the C hands the content as a mutable string,
    /// extensions may rewrite it and the canonicalization goes on with the
    /// result.
    fn symlink_dereferenced(&mut self, _host_path: &str, _content: &mut String) -> i32 {
        0
    }

    /// `notify_extensions(tracee, TRANSLATED_PATH, result, 0)`: the path was
    /// translated to `result`, which an extension may rewrite in place.
    fn translated_path(&mut self, _result: &mut String) -> i32 {
        0
    }

    /// The file system access the HOST_PATH event carries: the lstat(2)
    /// result, as the device and inode the C's `struct stat` gives.
    fn lstat_identity(&mut self, _host_path: &str) -> Option<(u64, u64)> {
        None
    }

    /// `build_glue(tracee, guest_path, host_path, finality)`: the type of
    /// the bound path created in the glue, or 0. The default builds nothing,
    /// for a caller without a glue.
    fn build_glue(
        &mut self,
        _guest_path: &str,
        _host_path: &mut String,
        _finality: Finality,
    ) -> u32 {
        0
    }
}

/// `S_IFLNK`, `S_IFDIR` and `S_IFMT` from the C headers, without libc.
const S_IFMT: u32 = 0o170000;
const S_IFDIR: u32 = 0o040000;
const S_IFLNK: u32 = 0o120000;

/// The C `MAXSYMLINKS`.
const MAXSYMLINKS: u32 = 32;

/// Port of `substitute_binding_stat()` as the loop uses it: returns
/// `Ok(true)` for a symlink, `Ok(false)` for anything else.
fn substitute_binding_stat<H: Host>(
    host: &mut H,
    finality: Finality,
    resolves_final: bool,
    guest_path: &str,
    host_path: &mut String,
) -> Result<bool, i32> {
    *host_path = guest_path.to_string();
    host.substitute_binding(host_path)?;

    let mut mode = 0;
    let mut status = 0;
    match host.lstat(host_path) {
        Ok(mode_of_file) => mode = mode_of_file,
        Err(error) => status = error,
    }

    // Don't notify the extensions during the initialization of a binding.
    // They are notified after lstat(2) so they can reuse its result.
    if host.extensions_initialized() {
        let is_final = finality.is_final() && resolves_final;
        let lstat = if status == 0 {
            host.lstat_identity(host_path)
        } else {
            None
        };
        let access = HostPathAccess {
            is_final,
            lstat,
            mode: if status == 0 { Some(mode) } else { None },
        };
        let code = host.host_path(host_path, access);
        if code < 0 {
            return Err(code);
        }
    }

    // Build the glue between the hostfs and the guestfs during the
    // initialization of a binding.
    if status < 0 && !host.extensions_initialized() {
        let mut glued = host_path.clone();
        let kind = host.build_glue(guest_path, &mut glued, finality);
        *host_path = glued;
        mode = kind;
        if mode == 0 {
            status = -1;
        }
    }

    // Return an error if a non-final component isn't a directory nor a
    // symlink. The error is "No such file or directory" if this component
    // doesn't exist, otherwise the error is "Not a directory".
    if !finality.is_final() && mode & S_IFMT != S_IFDIR && mode & S_IFMT != S_IFLNK {
        return Err(if status < 0 { -2 } else { -20 }); // -ENOENT / -ENOTDIR
    }

    Ok(mode & S_IFMT == S_IFLNK)
}

/// Port of `canonicalize_in()`: canonicalize `user_path` into `guest_path`,
/// like `man 3 realpath`, scoped to `root` when it is given (openat2's
/// RESOLVE_IN_ROOT), resolving "." and ".." and following symbolic links
/// through `host`. `deref_final` is false for syscalls like lstat(2).
///
/// `recursion_level` is 0 at the first level, `resolves_final` says whether
/// the final component is the final one of the whole translation (see the C).
pub fn canonicalize_in<H: Host>(
    host: &mut H,
    root: Option<&str>,
    user_path: &str,
    deref_final: bool,
    guest_path: &mut String,
    recursion_level: u32,
    resolves_final: bool,
) -> Result<(), i32> {
    // Avoid infinite loop on circular links.
    if recursion_level > MAXSYMLINKS {
        return Err(-40); // -ELOOP
    }
    if guest_path.len() >= PATH_MAX {
        return Err(-36); // -ENAMETOOLONG
    }

    if !user_path.starts_with('/') {
        // Ensure guest_path contains an absolute base of the relative path.
        if !guest_path.starts_with('/') {
            return Err(-22); // -EINVAL
        }
    } else {
        *guest_path = root.unwrap_or("/").to_string();
    }

    let mut symlinks_followed = 0u32;
    let mut cursor = user_path;
    let mut finality = Finality::NotFinal;
    while !finality.is_final() {
        let (component, step_finality) = next_component(&mut cursor)?;
        finality = step_finality;

        if component == "." {
            // The C keeps a final ".": see the end of canonicalize_in().
            if finality.is_final() {
                finality = Finality::FinalDot;
            }
            continue;
        }

        if component == ".." {
            // As "/..", ".." from the root is the root.
            let at_root = root.is_some_and(|root| {
                compare_paths(Some(root.as_bytes()), Some(guest_path.as_bytes()))
                    == Comparison::PathsAreEqual
            });
            if !at_root {
                pop_component(guest_path);
            }
            if finality.is_final() {
                finality = Finality::FinalSlash;
            }
            continue;
        }

        let scratch_path = join_paths(&[Some(guest_path.as_str()), Some(component)])?;

        // Resolve bindings and check that a non-final component exists and
        // is a directory or a symlink.
        let mut host_path = String::new();
        let is_link = substitute_binding_stat(
            host,
            finality,
            resolves_final,
            &scratch_path,
            &mut host_path,
        )?;

        // Nothing special to do if it's not a link, or if we explicitly ask
        // to not dereference the final one (lstat(2)).
        if !is_link || (finality == Finality::FinalNormal && !deref_final) {
            *guest_path = scratch_path;
            continue;
        }

        // It's a link, so we have to dereference *and* canonicalize to
        // ensure we are not going outside the new root.
        // Some links in /proc are generated by the kernel: emulate them.
        let mut comparison = compare_paths(Some(b"/proc"), Some(guest_path.as_bytes()));
        let mut proc_base = guest_path.clone();

        // If guest_path is not under /proc directly, check whether it aliases
        // /proc via a binding (e.g. /oldroot/proc when /oldroot is bound to
        // /). Otherwise links like /oldroot/proc/self would be resolved by
        // the real kernel readlink and return PRoot's own pid.
        if comparison != Comparison::PathsAreEqual && comparison != Comparison::Path1IsPrefix {
            let mut alias_base = guest_path.clone();
            let _ = host.substitute_binding(&mut alias_base);
            if alias_base != *guest_path {
                comparison = compare_paths(Some(b"/proc"), Some(alias_base.as_bytes()));
                proc_base = alias_base;
            }
        }

        if matches!(
            comparison,
            Comparison::PathsAreEqual | Comparison::Path1IsPrefix
        ) {
            let (action, path) =
                host.readlink_proc(&scratch_path, &proc_base, component, comparison);

            // The links of a process, like "/proc/<PID>/fd/<FD>", are
            // "magic": the kernel doesn't follow them in a scoped resolution.
            // "/proc/self" isn't, its content is "<PID>", relative to the
            // directory it lies in, not to root.
            if root.is_some()
                && comparison == Comparison::Path1IsPrefix
                && (action == CANONICALIZE || action == DONT_CANONICALIZE)
            {
                return Err(-18); // -EXDEV
            }

            let referee_path = if root.is_some() && action == CANONICALIZE {
                path.as_ref().map(|referee| {
                    referee
                        .rsplit_once('/')
                        .map(|(_, last)| last.to_string())
                        .unwrap_or_else(|| referee.clone())
                })
            } else {
                path.clone()
            };

            match action {
                CANONICALIZE => {
                    // The symlink is already dereferenced, now canonicalize it.
                    let Some(referee) = referee_path else {
                        return Err(-5); // -EIO
                    };
                    symlinks_followed += 1;
                    canonicalize_in(
                        host,
                        root,
                        &referee,
                        true,
                        guest_path,
                        recursion_level + symlinks_followed,
                        resolves_final && finality.is_final(),
                    )?;
                    // Check that a non-final canonicalized symlink is a
                    // directory.
                    let mut host_path = String::new();
                    substitute_binding_stat(
                        host,
                        finality,
                        resolves_final,
                        guest_path,
                        &mut host_path,
                    )?;
                    continue;
                }
                DONT_CANONICALIZE => {
                    // If and only very final, this symlink shouldn't be
                    // dereferenced nor canonicalized.
                    if finality == Finality::FinalNormal {
                        *guest_path = path.ok_or(-5)?;
                        return Ok(());
                    }
                }
                // -errno: the C returns the status as it is.
                _ if action < 0 => return Err(action),
                _ => {}
            }
        }

        let Some(mut referee) = host.readlink(&host_path) else {
            return Err(-2); // -ENOENT
        };
        if referee.len() >= PATH_MAX {
            return Err(-36); // -ENAMETOOLONG
        }

        // Don't notify extensions during the initialization of a binding.
        if host.extensions_initialized() {
            // The C passes the host path and the link's content read so far;
            // extensions may rewrite the content in place.
            let code = host.symlink_dereferenced(&host_path, &mut referee);
            if code < 0 {
                return Err(code);
            }
        }

        // Remove the leading "root" part if needed, it's useful for
        // "/proc/self/cwd/" for instance.
        host.detranslate_path(&mut referee, &host_path)?;

        // The referee may be relative: it is then relative to guest_path.
        symlinks_followed += 1;
        canonicalize_in(
            host,
            root,
            &referee,
            true,
            guest_path,
            recursion_level + symlinks_followed,
            resolves_final && finality.is_final(),
        )?;

        // Check that a non-final canonicalized/dereferenced symlink exists
        // and is a directory.
        let mut host_path = String::new();
        substitute_binding_stat(host, finality, resolves_final, guest_path, &mut host_path)?;
    }

    // At the first level, keep the initial semantic of user_path: a
    // terminating '/' or '.'.
    if recursion_level == 0 {
        match finality {
            Finality::FinalNormal => {}
            Finality::FinalSlash => {
                *guest_path = join_paths(&[Some(guest_path.as_str()), Some("")])?
            }
            Finality::FinalDot => {
                *guest_path = join_paths(&[Some(guest_path.as_str()), Some(".")])?
            }
            _ => unreachable!("the loop ends on a final component"),
        }
    }

    Ok(())
}

/// Port of `canonicalize()`: canonicalize `user_path` relative to
/// `guest_path`, regarding to the tracee's root (through `host`).
pub fn canonicalize<H: Host>(
    host: &mut H,
    user_path: &str,
    deref_final: bool,
    guest_path: &mut String,
    recursion_level: u32,
) -> Result<(), i32> {
    canonicalize_in(
        host,
        None,
        user_path,
        deref_final,
        guest_path,
        recursion_level,
        recursion_level == 0,
    )
}

/// Port of `guest_canonicalize()`: canonicalize `user_path` in the guest
/// namespace -- relative to the working directory `cwd` when it is relative --
/// and chop the final "/" or "/." so the result can be used as a binding key.
pub fn guest_canonicalize<H: Host>(
    host: &mut H,
    cwd: &str,
    user_path: &str,
) -> Result<String, i32> {
    let mut guest_path = if user_path.starts_with('/') {
        "/".to_string()
    } else {
        cwd.to_string()
    };

    canonicalize(host, user_path, true, &mut guest_path, 0)?;
    // Remove the trailing "/" or "/." canonicalize() keeps to tell a
    // directory is expected, "/" and "/." becoming "/".
    let bytes = guest_path.as_bytes();
    let length = bytes.len();
    let chopped = if length >= 2 && bytes[length - 2] == b'/' && bytes[length - 1] == b'.' {
        &bytes[..if length > 2 { length - 2 } else { 1 }]
    } else if length > 1 && bytes[length - 1] == b'/' {
        &bytes[..length - 1]
    } else {
        bytes
    };
    Ok(String::from_utf8_lossy(chopped).into_owned())
}

/// Port of `canonicalize_in_root()`: canonicalize `user_path` as if `root`,
/// a canonicalized guest path, were the root directory, like openat(2) with
/// RESOLVE_IN_ROOT.
pub fn canonicalize_in_root<H: Host>(
    host: &mut H,
    root: &str,
    user_path: &str,
    deref_final: bool,
    guest_path: &mut String,
) -> Result<(), i32> {
    if root.len() >= PATH_MAX {
        return Err(-36); // -ENAMETOOLONG
    }
    *guest_path = root.to_string();
    canonicalize_in(
        host,
        Some(root),
        user_path,
        deref_final,
        guest_path,
        0,
        true,
    )
}

/// A [`Host`] with no bindings and the real filesystem: every guest path is
/// its own host path. This is proot running with its rootfs at "/", which is
/// how the loop is checked against the real behaviour.
pub struct RealFilesystemHost;

impl Host for RealFilesystemHost {
    fn substitute_binding(&mut self, _guest_path: &mut String) -> Result<(), i32> {
        Ok(())
    }

    fn lstat(&mut self, host_path: &str) -> Result<u32, i32> {
        use std::os::unix::ffi::OsStrExt;
        use std::os::unix::fs::MetadataExt;
        std::fs::symlink_metadata(std::ffi::OsStr::from_bytes(host_path.as_bytes()))
            .map(|metadata| metadata.mode())
            .map_err(|error| -error.raw_os_error().unwrap_or(5))
    }

    fn readlink(&mut self, host_path: &str) -> Option<String> {
        std::fs::read_link(host_path)
            .ok()
            .map(|path| path.to_string_lossy().into_owned())
    }

    fn readlink_proc(
        &mut self,
        _scratch_path: &str,
        _proc_base: &str,
        _component: &str,
        _comparison: Comparison,
    ) -> (i32, Option<String>) {
        // No /proc emulation here: the real kernel links are read instead.
        (DEFAULT, None)
    }

    fn detranslate_path(&mut self, _path: &mut String, _referrer: &str) -> Result<(), i32> {
        // No bindings, no root: nothing to remove.
        Ok(())
    }
}

/// `AT_FDCWD`: a relative path is then relative to the working directory.
pub const AT_FDCWD: i32 = -100;

/// What `translate_path_guest()` produced.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Translated {
    /// The host path (`result` in the C).
    pub host_path: String,
    /// The canonicalized guest path, without finality, or an empty string
    /// when an extension translated the path by itself (`guest_path` in the
    /// C, `None` there).
    pub guest_path: String,
}

/// Port of `translate_path()` / `translate_path_guest()`: the equivalent of
/// `tracee->root + canon(dir_fd + user_path)`.
///
/// `cwd` is what `getcwd2()` returns for a relative path; `dir_fd` is the
/// descriptor a relative path may be relative to instead ([`AT_FDCWD`]
/// for none). `deref_final` is passed to `canonicalize()`. The
/// `GUEST_PATH` and `TRANSLATED_PATH` extension notifications go through
/// `host.extensions()`.
///
/// Returns `-errno` like the C.
pub fn translate_path_guest<H: Host>(
    host: &mut H,
    cwd: &str,
    dir_fd: i32,
    user_path: &str,
    deref_final: bool,
    guest_path: bool,
) -> Result<Translated, i32> {
    let mut result: String;

    // Use "/" as the base if it is an absolute guest path.
    if user_path.starts_with('/') {
        result = "/".to_string();
    }
    // It is relative to a directory referred by a descriptor, see
    // openat(2) for details.
    else if dir_fd != AT_FDCWD {
        // It is relative to a directory referred by a descriptor: its guest
        // path, through /proc/@pid/fd/@fd, is the host's business.
        result = host.fd_guest_path(dir_fd)?;
    }
    // It is relative to the current working directory.
    else {
        if cwd.len() >= PATH_MAX {
            return Err(-36); // -ENAMETOOLONG
        }
        result = cwd.to_string();
    }

    // notify_extensions(tracee, GUEST_PATH, result, user_path): a negative
    // status is an error, a positive one skips the translation.
    let status = host.guest_path(&mut result, user_path);
    if status < 0 {
        return Err(status);
    }
    let skip = status > 0;

    if !skip {
        // So far "result" was used as a base path, it's time to join it to
        // the user path.
        if !result.starts_with('/') {
            return Err(-22); // -EINVAL, the C asserts
        }
        let joined = join_paths(&[Some(&result), Some(user_path)])?;
        result = "/".to_string();

        // Canonicalize regarding the new root.
        canonicalize(host, &joined, deref_final, &mut result, 0)?;

        // Without the final "/" or "/." canonicalize() keeps to tell a
        // directory is expected.
        if guest_path {
            // Only the guest copy loses the finality: the host path keeps
            // the trailing "/" or "/.", so the kernel still reports ENOTDIR
            // (or EISDIR for a creation) as the C does.
            let guest = path_string_rs::chop_finality(&result);
            // Final binding substitution to convert "result" into a host
            // path, since canonicalize() works from the guest point of view.
            let mut host_result = result;
            host.substitute_binding(&mut host_result)?;
            let mut translated = Translated {
                host_path: host_result,
                guest_path: guest,
            };
            notify_translated(host, &mut translated)?;
            return Ok(translated);
        }

        let mut host_result = result;
        host.substitute_binding(&mut host_result)?;
        let mut translated = Translated {
            host_path: host_result,
            guest_path: String::new(),
        };
        notify_translated(host, &mut translated)?;
        return Ok(translated);
    }

    let mut translated = Translated {
        host_path: result,
        guest_path: String::new(),
    };
    notify_translated(host, &mut translated)?;
    Ok(translated)
}

/// The `TRANSLATED_PATH` notification at the end of `translate_path_guest()`:
/// an extension may rewrite the host path in place, -errno fails the
/// translation.
fn notify_translated<H: Host>(host: &mut H, translated: &mut Translated) -> Result<(), i32> {
    let status = host.translated_path(&mut translated.host_path);
    if status < 0 {
        return Err(status);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::collections::BTreeMap;

    /// A host with a small in-memory tree: paths are the real ones of the
    /// test's temporary directory, relative to a fake root.
    #[derive(Default)]
    struct FakeHost {
        /// path -> (mode, link content)
        tree: BTreeMap<String, (u32, Option<String>)>,
        /// Guest path -> host path bindings.
        bindings: BTreeMap<String, String>,
        /// The guest root, removed by detranslate_path.
        root: String,
        /// What readlink_proc answers for the given base.
        proc: BTreeMap<String, (i32, Option<String>)>,
        detranslated: RefCell<Vec<String>>,
        /// What the path hooks were notified of, in order.
        notified: Vec<Notified>,
        /// The glue type when a binding is being initialized.
        glue: Option<u32>,
        /// The (guest, host) paths given to build_glue.
        glued: Vec<(String, String)>,
    }

    /// What a test host was notified of by the path hooks.
    #[derive(Clone, PartialEq, Eq, Debug)]
    enum Notified {
        HostPath(String, HostPathAccess),
        SymlinkDereferenced(String, String),
    }

    const DIR: u32 = 0o040755;
    const FILE: u32 = 0o100644;
    const LINK: u32 = 0o120777;

    impl FakeHost {
        fn with(root: &str) -> FakeHost {
            FakeHost {
                root: root.to_string(),
                ..FakeHost::default()
            }
        }

        fn dir(&mut self, path: &str) {
            self.tree.insert(path.to_string(), (DIR, None));
        }

        fn file(&mut self, path: &str) {
            self.tree.insert(path.to_string(), (FILE, None));
        }

        fn link(&mut self, path: &str, target: &str) {
            self.tree
                .insert(path.to_string(), (LINK, Some(target.to_string())));
        }

        fn bind(&mut self, guest: &str, host: &str) {
            self.bindings.insert(guest.to_string(), host.to_string());
        }
    }

    impl Host for FakeHost {
        fn substitute_binding(&mut self, guest_path: &mut String) -> Result<(), i32> {
            for (guest, host) in &self.bindings {
                if guest_path == guest || guest_path.starts_with(&format!("{guest}/")) {
                    *guest_path = format!("{host}{}", &guest_path[guest.len()..]);
                    return Ok(());
                }
            }
            // The guest rootfs itself is a binding of "/" to the root.
            *guest_path = format!("{}{}", self.root, guest_path);
            Ok(())
        }

        fn lstat(&mut self, host_path: &str) -> Result<u32, i32> {
            self.tree.get(host_path).map(|(mode, _)| *mode).ok_or(-2)
        }

        fn readlink(&mut self, host_path: &str) -> Option<String> {
            self.tree
                .get(host_path)
                .and_then(|(_, target)| target.clone())
        }

        fn readlink_proc(
            &mut self,
            _scratch_path: &str,
            proc_base: &str,
            _component: &str,
            _comparison: Comparison,
        ) -> (i32, Option<String>) {
            self.proc.get(proc_base).cloned().unwrap_or((DEFAULT, None))
        }

        fn detranslate_path(&mut self, path: &mut String, _referrer: &str) -> Result<(), i32> {
            self.detranslated.borrow_mut().push(path.clone());
            if path == &self.root {
                *path = "/".to_string();
            } else if let Some(rest) = path.strip_prefix(&format!("{}/", self.root)) {
                *path = format!("/{rest}");
            }
            Ok(())
        }

        fn host_path(&mut self, host_path: &str, access: HostPathAccess) -> i32 {
            self.notified
                .push(Notified::HostPath(host_path.to_string(), access));
            0
        }

        fn symlink_dereferenced(&mut self, host_path: &str, content: &mut String) -> i32 {
            self.notified.push(Notified::SymlinkDereferenced(
                host_path.to_string(),
                content.clone(),
            ));
            0
        }

        fn extensions_initialized(&self) -> bool {
            self.glue.is_none()
        }

        fn lstat_identity(&mut self, host_path: &str) -> Option<(u64, u64)> {
            self.tree
                .get(host_path)
                .map(|_| (0, host_path.len() as u64))
        }

        fn build_glue(
            &mut self,
            guest_path: &str,
            host_path: &mut String,
            _finality: Finality,
        ) -> u32 {
            self.glued.push((guest_path.to_string(), host_path.clone()));
            let kind = self.glue.unwrap_or(0);
            // The glue rootfs becomes a binding of the guest path.
            self.bindings
                .insert(guest_path.to_string(), host_path.clone());
            self.tree.insert(host_path.clone(), (kind, None));
            kind
        }
    }

    fn canon(host: &mut FakeHost, user_path: &str, deref_final: bool) -> Result<String, i32> {
        let mut guest_path = String::new();
        canonicalize(host, user_path, deref_final, &mut guest_path, 0)?;
        Ok(guest_path)
    }

    #[test]
    fn the_extensions_are_notified_of_the_host_paths() {
        let mut host = FakeHost::with("/rootfs");
        host.dir("/rootfs");
        host.dir("/rootfs/etc");
        host.file("/rootfs/etc/passwd");
        assert_eq!(
            canon(&mut host, "/etc/passwd", true).unwrap(),
            "/etc/passwd"
        );
        let host_paths: Vec<_> = host
            .notified
            .iter()
            .filter_map(|notified| match notified {
                Notified::HostPath(path, access) => Some((path.clone(), *access)),
                Notified::SymlinkDereferenced(..) => None,
            })
            .collect();
        assert_eq!(host_paths.len(), 2); // /etc and /etc/passwd
                                         // The lstat result travels with the access: a directory, then the file.
        let modes: Vec<_> = host_paths.iter().map(|(_, access)| access.mode).collect();
        assert_eq!(modes, [Some(DIR), Some(FILE)]);
        // The last component is final only for the final translation.
        let finals: Vec<bool> = host_paths
            .iter()
            .map(|(_, access)| access.is_final)
            .collect();
        assert_eq!(finals, [false, true]);
    }

    #[test]
    fn a_binding_initialization_skips_the_notifications_and_builds_the_glue() {
        let mut host = FakeHost::with("/rootfs");
        host.dir("/rootfs");
        host.glue = Some(S_IFDIR);
        assert_eq!(canon(&mut host, "/black", true).unwrap(), "/black");
        assert!(host
            .notified
            .iter()
            .all(|notified| !matches!(notified, Notified::HostPath(..))));
        assert_eq!(
            host.glued,
            vec![("/black".to_string(), "/rootfs/black".to_string())]
        );
    }

    #[test]
    fn a_symlink_dereference_is_notified() {
        let mut host = FakeHost::with("/rootfs");
        host.dir("/rootfs");
        host.dir("/rootfs/usr");
        host.link("/rootfs/link", "/usr");
        assert_eq!(canon(&mut host, "/link", true).unwrap(), "/usr");
        assert!(host.notified.contains(&Notified::SymlinkDereferenced(
            "/rootfs/link".to_string(),
            "/usr".to_string()
        )));
    }

    #[test]
    fn a_plain_path_is_kept() {
        let mut host = FakeHost::with("/rootfs");
        host.dir("/rootfs");
        host.dir("/rootfs/etc");
        host.file("/rootfs/etc/passwd");
        assert_eq!(
            canon(&mut host, "/etc/passwd", true).unwrap(),
            "/etc/passwd"
        );
    }

    #[test]
    fn dot_and_dotdot_are_resolved() {
        let mut host = FakeHost::with("/rootfs");
        host.dir("/rootfs");
        host.dir("/rootfs/a");
        host.dir("/rootfs/a/b");
        // A final ".." keeps a terminating "/", as the C does (FINAL_SLASH).
        assert_eq!(canon(&mut host, "/a/b/..", true).unwrap(), "/a/");
        assert_eq!(canon(&mut host, "/a/./b/../b", true).unwrap(), "/a/b");
        // ".." from the root is the root.
        assert_eq!(canon(&mut host, "/../..", true).unwrap(), "/");
    }

    #[test]
    fn a_terminating_slash_or_dot_is_kept() {
        let mut host = FakeHost::with("/rootfs");
        host.dir("/rootfs");
        host.dir("/rootfs/a");
        assert_eq!(canon(&mut host, "/a/", true).unwrap(), "/a/");
        assert_eq!(canon(&mut host, "/a/.", true).unwrap(), "/a/.");
        assert_eq!(canon(&mut host, "/a", true).unwrap(), "/a");
    }

    #[test]
    fn an_absolute_link_is_followed() {
        let mut host = FakeHost::with("/rootfs");
        host.dir("/rootfs");
        host.dir("/rootfs/usr");
        host.dir("/rootfs/usr/lib");
        host.link("/rootfs/lib", "/usr/lib");
        assert_eq!(canon(&mut host, "/lib", true).unwrap(), "/usr/lib");
        // The link is detranslated before being canonicalized again.
        assert_eq!(host.detranslated.borrow().as_slice(), ["/usr/lib"]);
    }

    #[test]
    fn a_relative_link_is_relative_to_its_directory() {
        let mut host = FakeHost::with("/rootfs");
        host.dir("/rootfs");
        host.dir("/rootfs/a");
        host.dir("/rootfs/a/b");
        host.link("/rootfs/a/link", "b");
        assert_eq!(canon(&mut host, "/a/link", true).unwrap(), "/a/b");
    }

    #[test]
    fn a_final_link_is_kept_for_lstat() {
        let mut host = FakeHost::with("/rootfs");
        host.dir("/rootfs");
        host.dir("/rootfs/usr");
        host.link("/rootfs/lib", "/usr");
        assert_eq!(canon(&mut host, "/lib", false).unwrap(), "/lib");
        assert_eq!(canon(&mut host, "/lib", true).unwrap(), "/usr");
    }

    #[test]
    fn a_loop_is_eloop() {
        let mut host = FakeHost::with("/rootfs");
        host.dir("/rootfs");
        host.link("/rootfs/a", "/b");
        host.link("/rootfs/b", "/a");
        assert_eq!(canon(&mut host, "/a", true), Err(-40));
    }

    #[test]
    fn a_missing_intermediate_is_enoent() {
        let mut host = FakeHost::with("/rootfs");
        host.dir("/rootfs");
        assert_eq!(canon(&mut host, "/missing/x", true), Err(-2));
        // The final component may be missing.
        assert_eq!(canon(&mut host, "/missing", true).unwrap(), "/missing");
    }

    #[test]
    fn a_file_in_the_middle_is_enotdir() {
        let mut host = FakeHost::with("/rootfs");
        host.dir("/rootfs");
        host.file("/rootfs/file");
        assert_eq!(canon(&mut host, "/file/x", true), Err(-20));
    }

    #[test]
    fn a_binding_changes_what_is_checked() {
        let mut host = FakeHost::with("/rootfs");
        host.dir("/rootfs");
        host.dir("/host-tmp");
        host.file("/host-tmp/data");
        host.bind("/tmp", "/host-tmp");
        assert_eq!(canon(&mut host, "/tmp/data", true).unwrap(), "/tmp/data");
        assert_eq!(
            canon(&mut host, "/tmp/missing", true).unwrap(),
            "/tmp/missing"
        );
    }

    #[test]
    fn a_relative_path_is_relative_to_guest_path() {
        let mut host = FakeHost::with("/rootfs");
        host.dir("/rootfs");
        host.dir("/rootfs/a");
        host.dir("/rootfs/a/b");
        let mut guest_path = "/a".to_string();
        canonicalize(&mut host, "b", true, &mut guest_path, 0).unwrap();
        assert_eq!(guest_path, "/a/b");
    }

    #[test]
    fn a_proc_link_is_canonicalized_by_the_emulation() {
        let mut host = FakeHost::with("/rootfs");
        host.dir("/rootfs");
        host.dir("/rootfs/proc");
        host.link("/rootfs/proc/self", "1234");
        host.dir("/rootfs/1234");
        // The content is relative to the directory of the link.
        host.proc.insert(
            "/proc".to_string(),
            (CANONICALIZE, Some("1234".to_string())),
        );
        assert_eq!(canon(&mut host, "/proc/self", true).unwrap(), "/proc/1234");
    }

    #[test]
    fn a_final_proc_link_may_be_kept_as_is() {
        let mut host = FakeHost::with("/rootfs");
        host.dir("/rootfs");
        host.dir("/rootfs/proc");
        host.link("/rootfs/proc/self", "1234");
        host.proc.insert(
            "/proc".to_string(),
            (DONT_CANONICALIZE, Some("/proc/1234".to_string())),
        );
        assert_eq!(canon(&mut host, "/proc/self", true).unwrap(), "/proc/1234");
    }

    #[test]
    fn in_root_scopes_absolute_links() {
        let mut host = FakeHost::with("/rootfs");
        host.dir("/rootfs");
        host.dir("/rootfs/root");
        host.dir("/rootfs/root/etc");
        host.link("/rootfs/root/link", "/etc");
        let mut guest_path = String::new();
        canonicalize_in_root(&mut host, "/root", "/link", true, &mut guest_path).unwrap();
        assert_eq!(guest_path, "/root/etc");
        // ".." from the root is the root ("/" kept as the C's FINAL_SLASH).
        let mut guest_path = String::new();
        canonicalize_in_root(&mut host, "/root", "/..", true, &mut guest_path).unwrap();
        assert_eq!(guest_path, "/root/");
    }
}

#[cfg(test)]
mod translate_tests {
    use super::*;
    use std::collections::BTreeMap;

    /// A host with a small in-memory file system and a guest root at
    /// "/root".
    #[derive(Default)]
    struct FakeHost {
        /// host path -> entries (a mode bit, S_IFDIR for directories)
        entries: BTreeMap<String, u32>,
        /// symlinks: host path -> target
        links: BTreeMap<String, String>,
        git_paths: Vec<String>,
        /// What the path hooks were told, in order.
        events: Vec<Event>,
        /// What the guest_path hook answers (the C's status).
        guest_answer: i32,
    }

    /// One path event, as the hooks receive it.
    #[derive(Clone, PartialEq, Eq, Debug)]
    enum Event {
        GuestPath(String, String),
        TranslatedPath(String),
    }

    impl FakeHost {
        fn dir(&mut self, path: &str) {
            self.entries.insert(path.to_string(), S_IFDIR);
        }
        fn file(&mut self, path: &str) {
            self.entries.insert(path.to_string(), 0o100000);
        }
        fn link(&mut self, path: &str, target: &str) {
            self.entries.insert(path.to_string(), S_IFLNK);
            self.links.insert(path.to_string(), target.to_string());
        }
        fn root() -> Self {
            let mut host = Self::default();
            host.dir("/");
            host.dir("/root");
            host.dir("/root/bin");
            host.file("/root/bin/sh");

            host.dir("/root/tmp");
            host.link("/root/bin/sh-link", "sh");
            host.dir("/etc");
            host.dir("/etc/host");
            host.dir("/etc/guest");
            host
        }
    }

    impl Host for FakeHost {
        fn substitute_binding(&mut self, guest_path: &mut String) -> Result<(), i32> {
            // The guest root is bound to /root, and /etc/host shadows
            // /etc/guest.
            if let Some(rest) = guest_path.strip_prefix("/etc/guest") {
                *guest_path = format!("/etc/host{rest}");
                return Ok(());
            }
            if guest_path == "/" || guest_path.starts_with('/') {
                *guest_path = format!("/root{guest_path}");
                if guest_path.as_str() == "/root/" {
                    *guest_path = "/root".to_string();
                }
                return Ok(());
            }
            Err(-2)
        }

        fn lstat(&mut self, host_path: &str) -> Result<u32, i32> {
            self.git_paths.push(host_path.to_string());
            self.entries.get(host_path).copied().ok_or(-2)
        }

        fn readlink(&mut self, host_path: &str) -> Option<String> {
            self.links.get(host_path).cloned()
        }

        fn readlink_proc(
            &mut self,
            _scratch_path: &str,
            _proc_base: &str,
            _component: &str,
            _comparison: path_rs::port::Comparison,
        ) -> (i32, Option<String>) {
            (DONT_CANONICALIZE, None)
        }

        fn detranslate_path(&mut self, path: &mut String, _referrer: &str) -> Result<(), i32> {
            // Like the C: no transformation required is not an error.
            if let Some(rest) = path.strip_prefix("/root") {
                *path = if rest.is_empty() {
                    "/".to_string()
                } else {
                    rest.to_string()
                };
            }
            Ok(())
        }

        fn guest_path(&mut self, result: &mut String, user_path: &str) -> i32 {
            self.events
                .push(Event::GuestPath(result.clone(), user_path.to_string()));
            self.guest_answer
        }

        fn translated_path(&mut self, result: &mut String) -> i32 {
            self.events.push(Event::TranslatedPath(result.clone()));
            0
        }
    }

    #[test]
    fn an_absolute_path_is_canonicalized_from_the_guest_root() {
        let mut host = FakeHost::root();
        let translated = translate_path_guest(
            &mut host,
            "/nowhere",
            AT_FDCWD,
            "/bin/../bin/sh",
            true,
            true,
        )
        .unwrap();
        assert_eq!(translated.guest_path, "/bin/sh");
        assert_eq!(translated.host_path, "/root/bin/sh");
    }

    #[test]
    fn a_relative_path_is_joined_to_the_cwd() {
        let mut host = FakeHost::root();
        let translated =
            translate_path_guest(&mut host, "/tmp/", AT_FDCWD, "b", true, true).unwrap();
        assert_eq!(translated.guest_path, "/tmp/b");
    }

    #[test]
    fn the_final_binding_turns_the_guest_path_into_a_host_path() {
        let mut host = FakeHost::root();
        let translated =
            translate_path_guest(&mut host, "/", AT_FDCWD, "/tmp", true, true).unwrap();
        assert_eq!(translated.guest_path, "/tmp");
        assert_eq!(translated.host_path, "/root/tmp");
    }

    #[test]
    fn a_symlink_is_dereferenced_unless_it_is_final() {
        let mut host = FakeHost::root();
        let translated =
            translate_path_guest(&mut host, "/", AT_FDCWD, "/bin/sh-link", true, true).unwrap();
        // sh-link -> sh.
        assert_eq!(translated.guest_path, "/bin/sh");
        assert_eq!(translated.host_path, "/root/bin/sh");
    }

    #[test]
    fn a_relative_path_needs_a_known_descriptor() {
        let mut host = FakeHost::root();
        assert_eq!(
            translate_path_guest(&mut host, "/", 7, "file", true, true),
            Err(-20)
        );
    }

    #[test]
    fn a_too_long_cwd_is_anametoolong() {
        let mut host = FakeHost::root();
        let cwd = "/".repeat(PATH_MAX);
        assert_eq!(
            translate_path_guest(&mut host, &cwd, AT_FDCWD, "file", true, true),
            Err(-36)
        );
    }

    #[test]
    fn a_guest_path_is_canonicalized_and_chopped() {
        let mut host = FakeHost::root();

        // An absolute path: the finality is chopped. Guest paths here are
        // guest-namespace paths: the host maps "/" to "/root".
        assert_eq!(
            guest_canonicalize(&mut host, "/tmp", "/bin/sh"),
            Ok("/bin/sh".to_string())
        );
        assert_eq!(
            guest_canonicalize(&mut host, "/tmp", "/bin/./"),
            Ok("/bin".to_string())
        );
        // A relative one is taken from the working directory.
        assert_eq!(
            guest_canonicalize(&mut host, "/bin", "sh-link"),
            Ok("/bin/sh".to_string())
        );
        // "/" stays "/", a missing path is an -errno.
        assert_eq!(
            guest_canonicalize(&mut host, "/bin", "/"),
            Ok("/".to_string())
        );
        assert_eq!(guest_canonicalize(&mut host, "/bin", "/no/such"), Err(-2));
    }

    #[test]
    fn a_missing_path_is_an_enoent() {
        let mut host = FakeHost::root();
        assert_eq!(
            translate_path_guest(&mut host, "/", AT_FDCWD, "/no/such", true, true),
            Err(-2)
        );
    }

    #[test]
    fn without_guest_path_only_the_host_path_is_returned() {
        let mut host = FakeHost::root();
        let translated =
            translate_path_guest(&mut host, "/", AT_FDCWD, "/bin/sh", false, false).unwrap();
        assert_eq!(translated.guest_path, "");
        assert_eq!(translated.host_path, "/root/bin/sh");
    }

    #[test]
    fn the_guest_path_event_carries_the_base_and_the_user_path() {
        let mut host = FakeHost::root();
        let translated =
            translate_path_guest(&mut host, "/tmp", AT_FDCWD, "a", true, true).unwrap();
        assert_eq!(translated.guest_path, "/tmp/a");
        assert_eq!(
            host.events.first(),
            Some(&Event::GuestPath("/tmp".to_string(), "a".to_string()))
        );
    }

    #[test]
    fn a_positive_guest_path_answer_skips_the_translation() {
        let mut host = FakeHost::root();
        host.guest_answer = 1;
        let translated =
            translate_path_guest(&mut host, "/", AT_FDCWD, "/bin/sh", true, true).unwrap();
        // The base is returned as is, nothing was canonicalized.
        assert_eq!(translated.host_path, "/");
        assert!(host.git_paths.is_empty());
        // A negative answer is the translation's error.
        host.guest_answer = -13;
        assert_eq!(
            translate_path_guest(&mut host, "/", AT_FDCWD, "/bin/sh", true, true),
            Err(-13)
        );
    }

    #[test]
    fn the_translated_path_event_carries_the_result() {
        let mut host = FakeHost::root();
        let translated =
            translate_path_guest(&mut host, "/", AT_FDCWD, "/bin/sh", true, true).unwrap();
        assert_eq!(translated.host_path, "/root/bin/sh");
        assert_eq!(
            host.events.last(),
            Some(&Event::TranslatedPath("/root/bin/sh".to_string()))
        );
    }

    #[test]
    fn the_translated_path_event_can_rewrite_the_result() {
        struct Rewriting(FakeHost);
        impl Host for Rewriting {
            fn substitute_binding(&mut self, guest_path: &mut String) -> Result<(), i32> {
                self.0.substitute_binding(guest_path)
            }
            fn lstat(&mut self, host_path: &str) -> Result<u32, i32> {
                self.0.lstat(host_path)
            }
            fn readlink(&mut self, host_path: &str) -> Option<String> {
                self.0.readlink(host_path)
            }
            fn readlink_proc(
                &mut self,
                scratch_path: &str,
                proc_base: &str,
                component: &str,
                comparison: path_rs::port::Comparison,
            ) -> (i32, Option<String>) {
                self.0
                    .readlink_proc(scratch_path, proc_base, component, comparison)
            }
            fn detranslate_path(&mut self, path: &mut String, referrer: &str) -> Result<(), i32> {
                self.0.detranslate_path(path, referrer)
            }
            fn translated_path(&mut self, result: &mut String) -> i32 {
                *result = format!("{result}.rewritten");
                0
            }
        }
        let mut host = Rewriting(FakeHost::root());
        let translated =
            translate_path_guest(&mut host, "/", AT_FDCWD, "/bin/sh", true, true).unwrap();
        assert_eq!(translated.host_path, "/root/bin/sh.rewritten");
        // The guest path is the canonicalized one, not rewritten.
        assert_eq!(translated.guest_path, "/bin/sh");
    }
}
