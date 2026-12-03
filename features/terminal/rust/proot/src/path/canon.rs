//! Path canonicalization inside the guest namespace, as in `path/canon.c`.

#![allow(dead_code)]

use std::ffi::CString;
use std::os::raw::{c_char, c_int};

use crate::compat::{NAME_MAX, PATH_MAX, S_IFDIR, S_IFLNK, S_IFMT, PATH_SEPARATOR};
use crate::note::{self, SYSTEM};
use crate::path::binding::{get_root, substitute_binding};
use crate::path::f2fs::should_skip_file_access_due_to_f2fs_bug;
use crate::path::glue::build_glue;
use crate::path::proc::{readlink_proc, Action};
use crate::path::{compare_paths, detranslate_path, join_paths, Finality, Side, Comparison};

/// `MAXSYMLINKS`.
pub const MAXSYMLINKS: u32 = 32;

const ENOENT: i32 = libc::ENOENT;
const ENOTDIR: i32 = libc::ENOTDIR;
const ELOOP: i32 = libc::ELOOP;
const ENAMETOOLONG: i32 = libc::ENAMETOOLONG;
const EINVAL: i32 = libc::EINVAL;
const EACCES: i32 = libc::EACCES;
const EXDEV: i32 = libc::EXDEV;

/// `HostPathAccess` from `extension/extension.h`.
pub struct HostPathAccess {
    pub lstat: Option<libc::stat>,
    pub is_final: bool,
}

fn errno() -> i32 {
    unsafe { *crate::compat::errno_location() }
}

/// `pop_component()`: drop the last component of `path`.
pub fn pop_component(path: &mut Vec<u8>) {
    if path.len() <= 1 {
        return;
    }
    let mut offset = path.len() - 1;
    // Skip trailing separators.
    while offset > 1 && path[offset] == PATH_SEPARATOR {
        offset -= 1;
    }
    // Search for the previous separator.
    while offset > 1 && path[offset] != PATH_SEPARATOR {
        offset -= 1;
    }
    path.truncate(offset);
}

/// `next_component()`: extract the component at `*cursor` and advance it.
pub fn next_component<'a>(path: &'a [u8], cursor: &mut usize) -> Result<(Finality, &'a [u8]), i32> {
    // Skip leading path separators.
    while *cursor < path.len() && path[*cursor] == PATH_SEPARATOR {
        *cursor += 1;
    }

    // Find the next component.
    let start = *cursor;
    while *cursor < path.len() && path[*cursor] != PATH_SEPARATOR {
        *cursor += 1;
    }
    let component = &path[start..*cursor];
    if component.len() >= NAME_MAX as usize {
        return Err(-ENAMETOOLONG);
    }

    // Check if a [link to a] directory is expected.
    let want_dir = *cursor < path.len();

    // Skip trailing path separators.
    while *cursor < path.len() && path[*cursor] == PATH_SEPARATOR {
        *cursor += 1;
    }

    let finality = if *cursor >= path.len() {
        if want_dir {
            Finality::FinalSlash
        } else {
            Finality::FinalNormal
        }
    } else {
        Finality::NotFinal
    };

    Ok((finality, component))
}

/// `substitute_binding_stat()`: resolve bindings for `guest_path`, then check
/// that a non-final component is a directory or a symlink.
///
/// Returns -errno, 0, or 1 for a symlink.
fn substitute_binding_stat(
    tracee: &mut crate::tracee::Tracee,
    finality: Finality,
    resolves_final: bool,
    guest_path: &[u8],
    host_path: &mut Vec<u8>,
) -> c_int {
    *host_path = guest_path.to_vec();
    let status = substitute_binding(tracee, Side::Guest, host_path);
    if status < 0 {
        return status;
    }

    let mut statl: libc::stat = unsafe { std::mem::zeroed() };
    let mut access = HostPathAccess {
        lstat: None,
        is_final: finality.is_final() && resolves_final,
    };

    let status = if should_skip_file_access_due_to_f2fs_bug(tracee, host_path) {
        -ENOENT
    } else {
        let c_host = CString::new(host_path.clone()).unwrap_or_default();
        let status = unsafe { libc::lstat(c_host.as_ptr(), &mut statl) };
        if status == 0 {
            access.lstat = Some(statl);
        }

        // "/linkerconfig" is present and accessible on Android, but cannot be
        // stat'ed; use a hardcoded stat when access is denied.
        // https://github.com/termux/proot/issues/254
        if status < 0 && errno() == EACCES && host_path.as_slice() == b"/linkerconfig" {
            statl.st_mode = S_IFDIR as _;
            0
        } else {
            status
        }
    };

    // Don't notify extensions during the initialization of a binding: they are
    // notified after lstat(2) so they can reuse its result.
    if tracee.glue_type == 0 {
        let status2 = crate::extension::notify_extensions(
            tracee,
            crate::extension::Event::HostPath {
                path: host_path as *mut Vec<u8>,
                access: &mut access,
            },
        );
        if status2 < 0 {
            return status2;
        }
    }

    // Build the glue between the hostfs and the guestfs during the
    // initialization of a binding.
    if status < 0 && tracee.glue_type != 0 {
        let mode = build_glue(tracee, guest_path, host_path, finality);
        if mode == 0 {
            return -1;
        }
        statl.st_mode = mode as _;
    }

    // Return an error if a non-final component is not a directory nor a
    // symlink.
    if !finality.is_final()
        && (statl.st_mode as u32) & S_IFMT != S_IFDIR
        && (statl.st_mode as u32) & S_IFMT != S_IFLNK
    {
        return if status < 0 { -ENOENT } else { -ENOTDIR };
    }

    if (statl.st_mode as u32) & S_IFMT == S_IFLNK {
        1
    } else {
        0
    }
}

/// `canonicalize()`: canonicalize `user_path` regarding the guest rootfs.
///
/// `user_path` is absolute or relative to `guest_path`; the final component is
/// dereferenced only when `deref_final` is true.
pub fn canonicalize(
    tracee: &mut crate::tracee::Tracee,
    user_path: &[u8],
    deref_final: bool,
    guest_path: &mut Vec<u8>,
    recursion_level: u32,
) -> c_int {
    canonicalize_in(
        tracee,
        None,
        user_path,
        deref_final,
        guest_path,
        recursion_level,
        recursion_level == 0,
    )
}

/// `canonicalize_in_root()`: canonicalize `user_path` as if `root` were the
/// root directory (`RESOLVE_IN_ROOT` semantics).
pub fn canonicalize_in_root(
    tracee: &mut crate::tracee::Tracee,
    root: &[u8],
    user_path: &[u8],
    deref_final: bool,
    guest_path: &mut Vec<u8>,
) -> c_int {
    if root.len() >= PATH_MAX as usize {
        return -ENAMETOOLONG;
    }
    *guest_path = root.to_vec();
    canonicalize_in(
        tracee,
        Some(root),
        user_path,
        deref_final,
        guest_path,
        0,
        true,
    )
}

/// `canonicalize_in()`: the shared implementation.
pub fn canonicalize_in(
    tracee: &mut crate::tracee::Tracee,
    root: Option<&[u8]>,
    user_path: &[u8],
    deref_final: bool,
    guest_path: &mut Vec<u8>,
    recursion_level: u32,
    resolves_final: bool,
) -> c_int {
    // Avoid infinite loops on circular links.
    if recursion_level > MAXSYMLINKS {
        return -ELOOP;
    }

    if guest_path.len() >= PATH_MAX as usize {
        return -ENAMETOOLONG;
    }

    if user_path.first() != Some(&PATH_SEPARATOR) {
        // Ensure guest_path contains an absolute base for the relative
        // user_path.
        if guest_path.first() != Some(&PATH_SEPARATOR) {
            return -EINVAL;
        }
    } else {
        *guest_path = match root {
            Some(root) => root.to_vec(),
            None => b"/".to_vec(),
        };
    }

    let mut symlinks_followed: u32 = 0;
    let mut cursor: usize = 0;
    let mut finality = Finality::NotFinal;

    while !finality.is_final() {
        let (new_finality, component) = match next_component(user_path, &mut cursor) {
            Ok(value) => value,
            Err(error) => return error,
        };
        finality = new_finality;

        if component == b"." {
            if finality.is_final() {
                finality = Finality::FinalDot;
            }
            continue;
        }

        if component == b".." {
            // As "/..", ".." from the root is the root.
            if root.is_none() || compare_paths(root.unwrap(), guest_path) != Comparison::PathsAreEqual {
                pop_component(guest_path);
            }
            if finality.is_final() {
                finality = Finality::FinalSlash;
            }
            continue;
        }

        let scratch_path = match join_paths(&[guest_path, component]) {
            Ok(path) => path,
            Err(error) => return error,
        };
        let mut host_path = Vec::new();

        // Resolve bindings and check that a non-final component exists and is
        // either a directory or a symlink.
        let status = substitute_binding_stat(tracee, finality, resolves_final, &scratch_path, &mut host_path);
        if status < 0 {
            return status;
        }

        // Nothing special to do if it is not a link or if the caller asked not
        // to dereference the final component.
        if status <= 0 || (finality == Finality::FinalNormal && !deref_final) {
            match join_paths(&[guest_path, component]) {
                Ok(path) => *guest_path = path,
                Err(error) => return error,
            }
            continue;
        }

        // It is a link: dereference it and canonicalize the result to ensure it
        // does not go outside the new root.
        let mut scratch_path = scratch_path;
        {
            let mut proc_base = guest_path.clone();
            let mut comparison = compare_paths(b"/proc", guest_path);

            // If guest_path is not under /proc directly, check whether it
            // aliases /proc via a binding (e.g. /oldroot/proc when /oldroot is
            // bound to /). Otherwise links like /oldroot/proc/self would be
            // resolved by the real kernel readlink and return PRoot's own pid.
            if comparison != Comparison::PathsAreEqual && comparison != Comparison::Path1IsPrefix {
                let mut alias_base = guest_path.clone();
                let _ = substitute_binding(tracee, Side::Guest, &mut alias_base);
                if alias_base != *guest_path {
                    let alias_comparison = compare_paths(b"/proc", &alias_base);
                    if alias_comparison == Comparison::PathsAreEqual
                        || alias_comparison == Comparison::Path1IsPrefix
                    {
                        comparison = alias_comparison;
                        proc_base = alias_base;
                    }
                }
            }

            if comparison == Comparison::PathsAreEqual || comparison == Comparison::Path1IsPrefix {
                // Some links in "/proc" are generated dynamically by the
                // kernel; PRoot has to emulate some of them.
                let action = readlink_proc(tracee, &mut scratch_path, &proc_base, component, comparison);

                // The links of a process, like "/proc/<PID>/fd/<FD>", are
                // "magic": the kernel does not follow them in a scoped
                // resolution.
                if root.is_some()
                    && comparison == Comparison::Path1IsPrefix
                    && (action == Action::Canonicalize || action == Action::DontCanonicalize)
                {
                    return -EXDEV;
                }
                if root.is_some() && action == Action::Canonicalize {
                    if let Some(pid) = scratch_path.iter().rposition(|&byte| byte == PATH_SEPARATOR) {
                        scratch_path.drain(..=pid);
                    }
                }

                match action {
                    Action::Canonicalize => {
                        // The symlink is already dereferenced, now
                        // canonicalize it.
                    }
                    Action::DontCanonicalize => {
                        // Very final only: this symlink should not be
                        // dereferenced nor canonicalized.
                        if finality == Finality::FinalNormal {
                            *guest_path = scratch_path;
                            return 0;
                        }
                    }
                    Action::Default => {}
                }
            }
        }

        let c_host = CString::new(host_path.clone()).unwrap_or_default();
        let mut buffer = vec![0u8; PATH_MAX as usize];
        let length = unsafe {
            libc::readlink(
                c_host.as_ptr(),
                buffer.as_mut_ptr() as *mut c_char,
                buffer.len(),
            )
        };
        if length < 0 {
            return -errno();
        }
        if length as usize == PATH_MAX as usize {
            return -ENAMETOOLONG;
        }
        buffer.truncate(length as usize);

        // Don't notify extensions during the initialization of a binding.
        if tracee.glue_type == 0 {
            let status = crate::extension::notify_extensions(
                tracee,
                crate::extension::Event::SymlinkDereferenced {
                    host_path: &host_path as *const Vec<u8>,
                    guest_path: &buffer as *const Vec<u8> as *mut Vec<u8>,
                },
            );
            if status < 0 {
                return status;
            }
        }

        // Remove the leading "root" part if needed, it is useful for
        // "/proc/self/cwd/" for instance.
        let status = detranslate_path(tracee, &mut buffer, Some(&host_path));
        if status < 0 {
            return status;
        }

        // Canon: canonicalize recursively the referee in case it is/contains a
        // link; moreover, if it is not an absolute link then it is relative to
        // guest_path.
        symlinks_followed += 1;
        let status = canonicalize_in(
            tracee,
            root,
            &buffer,
            true,
            guest_path,
            recursion_level + symlinks_followed,
            resolves_final && finality.is_final(),
        );
        if status < 0 {
            return status;
        }

        // Check that a non-final canonicalized/dereferenced symlink exists and
        // is a directory.
        let status = substitute_binding_stat(tracee, finality, resolves_final, guest_path, &mut host_path);
        if status < 0 {
            return status;
        }

        // Here guest_path should not be a symlink anymore, unless it is a named
        // file descriptor.
        debug_assert!(
            status != 1 || {
                let text = String::from_utf8_lossy(guest_path);
                text.starts_with("/proc/") && text.contains("/fd/")
            }
        );
    }

    // At the exit of the first recursion level, guest_path is fully
    // canonicalized but a terminating "/" or "." may be required to keep the
    // initial semantic of user_path.
    if recursion_level == 0 {
        match finality {
            Finality::FinalNormal => {}
            Finality::FinalSlash => {
                guest_path.push(PATH_SEPARATOR);
            }
            Finality::FinalDot => {
                guest_path.push(PATH_SEPARATOR);
                guest_path.push(b'.');
            }
            Finality::NotFinal => unreachable!("the loop exits only on a final component"),
        }
    }

    0
}

/// Compatibility helpers used while the rest of the port is being written: the
/// old `guest_realpath()` entry point.
pub fn canonicalize_full(
    tracee: &mut crate::tracee::Tracee,
    user_path: &mut Vec<u8>,
    deref_final: bool,
    guest_path: &mut Vec<u8>,
) -> c_int {
    canonicalize_in(tracee, None, user_path, deref_final, guest_path, 0, true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn next_component_reports_finality() {
        let mut cursor = 0;
        let (finality, component) = next_component(b"/a/b", &mut cursor).unwrap();
        assert_eq!(finality, Finality::NotFinal);
        assert_eq!(component, b"a");

        let (finality, component) = next_component(b"/a/b", &mut cursor).unwrap();
        assert_eq!(finality, Finality::FinalNormal);
        assert_eq!(component, b"b");

        let mut cursor = 0;
        let (finality, component) = next_component(b"/a/", &mut cursor).unwrap();
        assert_eq!(finality, Finality::FinalSlash);
        assert_eq!(component, b"a");
    }

    #[test]
    fn pop_component_stops_at_root() {
        let mut path = b"/a/b".to_vec();
        pop_component(&mut path);
        assert_eq!(path, b"/a");
        pop_component(&mut path);
        assert_eq!(path, b"/");
        pop_component(&mut path);
        assert_eq!(path, b"/");
    }
}
