//! Emulation of the dynamic links under `/proc`, as in `path/proc.c`.

#![allow(dead_code)]

use std::os::raw::c_int;

use crate::compat::PATH_MAX;
use crate::path::binding::get_root;
use crate::path::{
    bytes, compare_paths, tracee_fs, Comparison, Tracee,
};

/// What to do after a call to `readlink_proc()` (`Action` in `path/proc.h`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Action {
    /// Nothing special to do, treat it as a regular link.
    Default,
    /// The symlink was dereferenced, now canonicalize it.
    Canonicalize,
    /// The symlink should not be dereferenced nor canonicalized.
    DontCanonicalize,
}

const EPERM: i32 = libc::EPERM;
const ENAMETOOLONG: i32 = libc::ENAMETOOLONG;

fn show(path: &[u8]) -> String {
    String::from_utf8_lossy(path).into_owned()
}

/// `readlink_proc()`: emulate `readlink("<base>/<component>")`.
pub fn readlink_proc(
    tracee: &Tracee,
    result: &mut Vec<u8>,
    base: &[u8],
    component: &[u8],
    comparison: Comparison,
) -> Action {
    if comparison == Comparison::PathsAreEqual {
        // Substitute "/proc/self" with "/proc/<PID>".
        if component != b"self" {
            return Action::Default;
        }
        *result = format!("/proc/{}", tracee.pid).into_bytes();
        return Action::Canonicalize;
    }
    if comparison != Comparison::Path1IsPrefix {
        return Action::Default;
    }

    // Normalize "/proc/self/..." to "/proc/<tracee_pid>/..." so the fd-path
    // handling below is reached (a binding may map /proc/self/fd).
    let mut normalized_base: Vec<u8> = Vec::new();
    let mut base = base;
    if base.starts_with(b"/proc/self") {
        let tail = &base[b"/proc/self".len()..];
        if tail.is_empty() || tail.first() == Some(&b'/') {
            normalized_base = format!("/proc/{}", tracee.pid).into_bytes();
            normalized_base.extend_from_slice(tail);
            let length = normalized_base.len();
            if length >= PATH_MAX as usize {
                return Action::Canonicalize; // unreachable in practice
            }
            base = &normalized_base;
        }
    }

    // pid = atoi(base + strlen("/proc/")).
    let pid_text = String::from_utf8_lossy(&base[b"/proc/".len().min(base.len())..]).into_owned();
    let pid: i32 = pid_text
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect::<String>()
        .parse()
        .unwrap_or(0);
    if pid == 0 {
        return Action::Default;
    }

    // Handle links in "/proc/<PID>/".
    let proc_path = format!("/proc/{pid}").into_bytes();
    if compare_paths(&proc_path, base) == Comparison::PathsAreEqual {
        let known_tracee = unsafe { crate::tracee::get_tracee(tracee, pid, false) };
        if known_tracee.is_null() {
            return Action::Default;
        }
        let known: &Tracee = unsafe { &*known_tracee };

        let substitute = |value: &[u8]| -> Option<Vec<u8>> {
            if value.len() >= PATH_MAX as usize {
                None
            } else {
                Some(value.to_vec())
            }
        };

        if component == b"exe" {
            return match substitute(&known.exe) {
                Some(mut path) => {
                    *result = std::mem::take(&mut path);
                    Action::Canonicalize
                }
                None => Action::Default,
            };
        }
        if component == b"cwd" {
            return match substitute(&tracee_fs(known).cwd) {
                Some(path) => {
                    *result = path;
                    Action::Canonicalize
                }
                None => Action::Default,
            };
        }
        if component == b"root" {
            return match substitute(&get_root(known)) {
                Some(path) => {
                    *result = path;
                    Action::Canonicalize
                }
                None => Action::Default,
            };
        }
        return Action::Default;
    }

    if compare_paths(&proc_path, base) != Comparison::Path1IsPrefix {
        return Action::Default;
    }

    // Handle links in "/proc/<PID>/fd/".
    let fd_path = format!("/proc/{pid}/fd").into_bytes();
    if compare_paths(&fd_path, base) == Comparison::PathsAreEqual {
        // Sanity check: a number is expected.
        let text = String::from_utf8_lossy(component);
        let digits: String = text.chars().take_while(|c| c.is_ascii_digit()).collect();
        if digits.is_empty() {
            return Action::Canonicalize;
        }

        // Don't dereference "/proc/<PID>/fd/???" now: they can point to an
        // anonymous pipe, socket, ...; otherwise they point to a path already
        // canonicalized by the kernel.
        let mut joined = base.to_vec();
        joined.push(b'/');
        joined.extend_from_slice(component);
        if joined.len() >= PATH_MAX as usize {
            return Action::Canonicalize;
        }
        *result = joined;
        return Action::DontCanonicalize;
    }

    let _ = bytes;
    let _ = show;
    let _: c_int = 0;
    Action::Default
}

/// `readlink_proc2()`: emulate `readlink("<referer>")` for a canonicalized
/// subpath of `/proc`.
///
/// Returns -errno, or the length of `result` when the link was emulated, 0
/// otherwise.
pub fn readlink_proc2(tracee: &Tracee, result: &mut Vec<u8>, referer: &[u8]) -> c_int {
    if referer.len() >= PATH_MAX as usize {
        return -ENAMETOOLONG;
    }
    debug_assert!(compare_paths(b"/proc", referer) == Comparison::Path1IsPrefix);

    let Some(slash) = referer.iter().rposition(|&byte| byte == b'/') else {
        return 0;
    };
    if slash == 0 {
        return 0;
    }
    let base = &referer[..slash];
    let component = &referer[slash + 1..];
    if component.is_empty() {
        return 0;
    }

    let action = readlink_proc(tracee, result, base, component, Comparison::Path1IsPrefix);
    match action {
        Action::Canonicalize => result.len() as c_int,
        _ => 0,
    }
}
