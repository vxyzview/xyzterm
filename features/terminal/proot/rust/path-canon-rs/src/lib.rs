//! Helpers of proot's path canonicalization (`path/canon.c`): moving over a
//! path one component at a time, backwards and forwards.
//!
//! The C works on mutable NUL-terminated buffers; here the path is a Rust
//! string that stays absolute, and the C string operations (trailing slash
//! skipping, the "don't pop over /" rule) are reproduced as they are.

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
    // The C turns a final "." into FINAL_DOT in canonicalize_in(); doing it
    // here keeps that rule with the component reader.
    let finality = if finality.is_final() && component == "." {
        Finality::FinalDot
    } else {
        finality
    };
    Ok((component, finality))
}

/// What `canonicalize_in()` asks of the tracee: resolve bindings and say what
/// a path component is on the host side. The C functions are
/// `substitute_binding()` and `substitute_binding_stat()`; a caller that owns
/// the tracee implements them, or resolves nothing for a plain path.
pub trait Host {
    /// Map a guest path to its host path (bindings applied), in place.
    fn substitute_binding(&mut self, guest_path: &mut String) -> Result<(), i32>;

    /// What the host path is once bindings are applied: `Ok(None)` when it
    /// does not exist, `Ok(Some(mode))` with its lstat mode otherwise, or
    /// `Err(status)` when a non-final component is neither a directory nor a
    /// symlink (`-ENOENT`/`-ENOTDIR`) or the lookup failed.
    fn component(&mut self, guest_path: &str, finality: Finality) -> Result<Option<u32>, i32>;

    /// The content of the symbolic link at this host path, `None` when it can
    /// not be read as one.
    fn readlink(&mut self, host_path: &str) -> Option<String>;

    /// Emulate `/proc` links: `(action, path)` as `readlink_proc()` answers.
    fn readlink_proc(
        &mut self,
        base: &str,
        component: &str,
        comparison: u8,
    ) -> (u8, Option<String>);
}

/// `S_IFLNK` and `S_IFDIR` from the C headers, without libc.
const S_IFMT: u32 = 0o170000;
const S_IFDIR: u32 = 0o040000;
const S_IFLNK: u32 = 0o120000;

/// The actions of `readlink_proc()`.
pub const DEFAULT: u8 = 0;
pub const CANONICALIZE: u8 = 1;
pub const DONT_CANONICALIZE: u8 = 2;

/// The C `MAXSYMLINKS`.
const MAXSYMLINKS: u32 = 32;

/// The C `join_paths(2, result, path, component)`: one separator between
/// the two, none doubled.
fn join_paths(path: &str, component: &str) -> Result<String, i32> {
    const PATH_MAX: usize = 4096;
    let mut result = String::with_capacity(path.len() + component.len() + 1);
    result.push_str(path);
    if !result.is_empty() && !result.ends_with('/') && !component.starts_with('/') {
        result.push('/');
        result.push_str(component);
    } else if !result.is_empty() && result.ends_with('/') && component.starts_with('/') {
        result.push_str(&component[1..]);
    } else {
        result.push_str(component);
    }
    // The C counts the NUL too: new_length + 1 >= PATH_MAX fails.
    if result.len() + 1 >= PATH_MAX {
        return Err(-36); // -ENAMETOOLONG
    }
    Ok(result)
}

/// Port of `canonicalize_in()`: canonicalize `user_path` into `guest_path`,
/// like `man 3 realpath`, scoped to `root` when it is given (openat2's
/// RESOLVE_IN_ROOT), resolving "." and ".." and following symbolic links
/// through `host`. `deref_final` is false for syscalls like lstat.
pub fn canonicalize_in<H: Host>(
    host: &mut H,
    root: Option<&str>,
    user_path: &str,
    deref_final: bool,
    guest_path: &mut String,
    recursion_level: u32,
    // Only meaningful once the extension notifications are part of the seam:
    // it says whether the final component is the final one of the translation.
    _resolves_final: bool,
) -> Result<(), i32> {
    const PATH_MAX: usize = 4096;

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
            continue;
        }

        if component == ".." {
            // As "/..", ".." from the root is the root.
            let at_root = root.is_some_and(|root| root == guest_path.as_str());
            if !at_root {
                pop_component(guest_path);
            }
            if finality.is_final() {
                finality = Finality::FinalSlash;
            }
            continue;
        }

        let scratch_path = join_paths(guest_path, component)?;

        // Resolve bindings and check that a non-final component exists and
        // is a directory or a symlink.
        let mode = host.component(&scratch_path, finality)?;
        let mode = mode.unwrap_or(0);
        let is_link = mode & S_IFMT == S_IFLNK;

        // Nothing special to do if it's not a link, or if we explicitly ask
        // to not dereference the final one (lstat(2)).
        if !is_link || (finality == Finality::FinalNormal && !deref_final) {
            *guest_path = scratch_path;
            continue;
        }

        // It's a link: dereference and canonicalize so we don't go outside
        // the root.
        let mut host_path = scratch_path.clone();
        host.substitute_binding(&mut host_path)?;

        // Some links in /proc are generated by the kernel: emulate them.
        let proc_comparison = compare_proc(guest_path);
        if matches!(
            proc_comparison,
            ProcComparison::Equal | ProcComparison::Prefix
        ) {
            let (action, path) = host.readlink_proc(guest_path, component, proc_comparison as u8);
            if root.is_some()
                && proc_comparison == ProcComparison::Prefix
                && (action == CANONICALIZE || action == DONT_CANONICALIZE)
            {
                return Err(-18); // -EXDEV
            }
            match action {
                CANONICALIZE => {
                    let referee = path.ok_or(-5)?;
                    let referee = if root.is_some() {
                        referee.rsplit('/').next().unwrap_or(&referee).to_string()
                    } else {
                        referee
                    };
                    symlinks_followed += 1;
                    canonicalize_in(
                        host,
                        root,
                        &referee,
                        true,
                        guest_path,
                        recursion_level + symlinks_followed,
                        _resolves_final && finality.is_final(),
                    )?;
                    // A non-final canonicalized symlink must be a directory.
                    host.component(guest_path, finality)?;
                    continue;
                }
                DONT_CANONICALIZE => {
                    if finality == Finality::FinalNormal {
                        *guest_path = path.ok_or(-5)?;
                        return Ok(());
                    }
                }
                // -errno: the C returns the status as it is.
                _ => {
                    if action > DONT_CANONICALIZE {
                        return Err(-i32::from(action));
                    }
                }
            }
        }

        let Some(referee) = host.readlink(&host_path) else {
            return Err(-2); // -ENOENT
        };
        if referee.len() >= PATH_MAX {
            return Err(-36); // -ENAMETOOLONG
        }

        // The referee may be relative: it is then relative to guest_path.
        symlinks_followed += 1;
        canonicalize_in(
            host,
            root,
            &referee,
            true,
            guest_path,
            recursion_level + symlinks_followed,
            _resolves_final && finality.is_final(),
        )?;
        host.component(guest_path, finality)?;
    }

    // At the first level, keep the initial semantic of user_path: a
    // terminating '/' or '.'.
    if recursion_level == 0 {
        match finality {
            Finality::FinalNormal => {}
            Finality::FinalSlash => *guest_path = join_paths(guest_path, "")?,
            Finality::FinalDot => *guest_path = join_paths(guest_path, ".")?,
            _ => unreachable!("the loop ends on a final component"),
        }
    }

    Ok(())
}

/// `compare_paths("/proc", path)`, as the three-way answer the loop needs.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ProcComparison {
    Equal = 0,
    Prefix = 1,
    Other = 3,
}

fn compare_proc(path: &str) -> ProcComparison {
    let path = path.as_bytes();
    let proc = b"/proc";
    if path == proc {
        ProcComparison::Equal
    } else if path.starts_with(proc) && path.get(proc.len()) == Some(&b'/') {
        ProcComparison::Prefix
    } else {
        ProcComparison::Other
    }
}

/// A `Host` with no bindings and the real filesystem: every guest path is
/// its own host path. This is proot running with its rootfs at "/", which is
/// how the loop is checked against the real C.
pub struct RealFilesystemHost;

impl Host for RealFilesystemHost {
    fn substitute_binding(&mut self, _guest_path: &mut String) -> Result<(), i32> {
        Ok(())
    }

    fn component(&mut self, guest_path: &str, finality: Finality) -> Result<Option<u32>, i32> {
        use std::os::unix::ffi::OsStrExt;
        use std::os::unix::fs::MetadataExt;
        match std::fs::symlink_metadata(std::ffi::OsStr::from_bytes(guest_path.as_bytes())) {
            Ok(metadata) => {
                let mode = metadata.mode();
                if !finality.is_final() && mode & S_IFMT != S_IFDIR && mode & S_IFMT != S_IFLNK {
                    return Err(-20); // -ENOTDIR
                }
                Ok(Some(mode))
            }
            Err(_) => {
                if !finality.is_final() {
                    return Err(-2); // -ENOENT
                }
                Ok(None)
            }
        }
    }

    fn readlink(&mut self, host_path: &str) -> Option<String> {
        std::fs::read_link(host_path)
            .ok()
            .map(|path| path.to_string_lossy().into_owned())
    }

    fn readlink_proc(
        &mut self,
        _base: &str,
        _component: &str,
        _comparison: u8,
    ) -> (u8, Option<String>) {
        // No /proc emulation here: the real kernel links are read instead.
        (DEFAULT, None)
    }
}
