//! Port of proot's `/proc` path emulation (`path/proc.c`): the target of
//! `readlink()` on a `/proc` subpath is emulated from the tracee's state.
//!
//! The C looks the pid up in proot's global tracee list (`get_tracee()`);
//! here the caller passes what that lookup would answer as a
//! [`KnownTracee`], and the rest is the same branch by branch:
//! `/proc/self` -> `/proc/<pid>`, `/proc/self/...` normalized to
//! `/proc/<pid>/...`, `/proc/<pid>/{exe,cwd,root}` substituted, and
//! `/proc/<pid>/fd/<n>` passed through without dereferencing.

/// One `Comparison` from `path/path.h`, in its C order: the shared port of
/// `path-rs`.
pub use path_rs::port::Comparison;

/// What `readlink_proc()` answers: `DEFAULT` lets the caller read the link
/// itself, `Canonicalize` means `result` holds the emulated target, and
/// `DontCanonicalize` means `result` is already canonical.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Action {
    Default,
    Canonicalize,
    DontCanonicalize,
}

const PATH_MAX: usize = 4096;

/// What the C reads from a tracee found in the global list for
/// `/proc/<pid>/`: its exe, its working directory and its root.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct KnownTracee {
    pub exe: Vec<u8>,
    pub cwd: Vec<u8>,
    pub root: Vec<u8>,
}

/// Port of the pid-only part of `readlink_proc()`: emulate the target of
/// `readlink("<base>/<component>")` for the process `pid`.
///
/// `comparison` is `compare_paths("/proc", base)`; `base` is a guest path and
/// `component` a single name. On `Canonicalize` or `DontCanonicalize` the
/// emulated target is returned, NUL byte included like the C string; on
/// `Default` nothing is.
pub fn readlink_proc(
    pid: u32,
    base: &[u8],
    component: &[u8],
    comparison: Comparison,
    known_tracee: Option<&KnownTracee>,
) -> Result<(Action, Option<Vec<u8>>), i32> {
    const PROC: &[u8] = b"/proc";
    let pid = pid as i32;

    // The C code works on NUL-terminated strings.
    let base_text = match std::str::from_utf8(base) {
        Ok(text) => text.to_owned(),
        Err(_) => return Ok((Action::Default, None)),
    };
    let component_text = match std::str::from_utf8(component) {
        Ok(text) => text,
        Err(_) => return Ok((Action::Default, None)),
    };

    match comparison {
        Comparison::PathsAreEqual => {
            // Substitute "/proc/self" with "/proc/<PID>".
            if component_text != "self" {
                return Ok((Action::Default, None));
            }
            let result = format!("/proc/{pid}");
            if result.len() >= PATH_MAX {
                return Err(-1); // -EPERM
            }
            return Ok((Action::Canonicalize, Some(with_nul(result))));
        }
        Comparison::Path1IsPrefix => {}
        _ => return Ok((Action::Default, None)),
    }

    // Normalize /proc/self/... to /proc/<pid>/... so the fd handling below
    // is reached (a binding can map /proc/self/fd to a guest path).
    // The C compares base + strlen("/proc/"), that is, past "/proc/".
    const AFTER_PROC_SLASH: usize = PROC.len() + 1;
    let mut base = base_text;
    // strncmp(base + strlen("/proc/"), "self", 4) == 0: only those 4 bytes are
    // compared, so "/proc/selfish" is normalized too, as in the C.
    let base_bytes = base.as_bytes();
    if base_bytes.len() > AFTER_PROC_SLASH
        && base_bytes[AFTER_PROC_SLASH..].len() >= 4
        && &base_bytes[AFTER_PROC_SLASH..AFTER_PROC_SLASH + 4] == b"self"
    {
        base = format!("/proc/{pid}{}", &base[AFTER_PROC_SLASH + 4..]);
    }

    let parsed_pid: i32 = match base.strip_prefix("/proc/") {
        Some(rest) => rest
            .split(|c: char| !c.is_ascii_digit())
            .next()
            .unwrap_or("")
            .parse()
            .unwrap_or(0),
        None => 0,
    };
    if parsed_pid == 0 {
        return Ok((Action::Default, None));
    }

    // "/proc/<PID>/": substitute exe, cwd and root with the tracee's.
    let proc_path = format!("/proc/{parsed_pid}");
    match compare_paths(proc_path.as_bytes(), base.as_bytes()) {
        Comparison::PathsAreEqual => {
            let Some(known_tracee) = known_tracee else {
                return Ok((Action::Default, None));
            };
            let substituted = match component_text {
                "exe" => Some(&known_tracee.exe),
                "cwd" => Some(&known_tracee.cwd),
                "root" => Some(&known_tracee.root),
                _ => None,
            };
            let Some(substituted) = substituted else {
                return Ok((Action::Default, None));
            };
            if substituted.len() >= PATH_MAX {
                return Err(-1); // -EPERM
            }
            let mut result = substituted.clone();
            result.push(0);
            return Ok((Action::Canonicalize, Some(result)));
        }
        Comparison::Path1IsPrefix => {}
        _ => return Ok((Action::Default, None)),
    }

    // "/proc/<PID>/fd/": don't dereference now, they can be pipes or
    // sockets; the result is already canonical.
    let proc_path = format!("/proc/{parsed_pid}/fd");
    match compare_paths(proc_path.as_bytes(), base.as_bytes()) {
        Comparison::PathsAreEqual => {
            // A number is expected: strtol() with errno checked, so a prefix
            // like "12abc" passes and an empty or overflowing one does not.
            if !strtol_reads_a_number(component_text) {
                return Err(-1); // -EPERM
            }
            let result = format!("{base}/{component_text}");
            if result.len() >= PATH_MAX {
                return Err(-1); // -EPERM
            }
            Ok((Action::DontCanonicalize, Some(with_nul(result))))
        }
        _ => Ok((Action::Default, None)),
    }
}

/// Whether C's `strtol(text, &end, 10)` sets no errno and consumes something:
/// leading whitespace and a sign are skipped, digits are read until the first
/// non-digit, and an out-of-range value is ERANGE.
fn strtol_reads_a_number(text: &str) -> bool {
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() && matches!(bytes[i], b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r') {
        i += 1;
    }
    let negative = bytes.get(i) == Some(&b'-');
    if negative || bytes.get(i) == Some(&b'+') {
        i += 1;
    }
    let start = i;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    if i == start {
        return false; // end_ptr == the start: nothing read
    }
    let digits = &text[start..i];
    match digits.parse::<u64>() {
        Ok(value) if negative => value <= i64::MAX as u64 + 1,
        Ok(value) => value <= i64::MAX as u64,
        Err(_) => false, // ERANGE
    }
}

fn with_nul(mut text: String) -> Vec<u8> {
    text.push('\0');
    text.into_bytes()
}

/// Port of `compare_paths()`, re-exported from `path-rs` where it was ported and
/// checked against the C original.
pub fn compare_paths(path1: &[u8], path2: &[u8]) -> Comparison {
    path_rs::port::compare_paths(Some(path1), Some(path2))
}

/// Port of `readlink_proc2()`: emulate `readlink(referer)` for a canonical
/// subpath of `/proc`: the base is the referer without its last component.
///
/// Returns the emulated target when `readlink_proc` canonicalized it (the NUL
/// included, as the C's `result` holds it), None when the caller should read
/// the link itself, or -errno (a negative errno, as the C returns it).
pub fn readlink_proc2(
    pid: u32,
    referer: &[u8],
    known_tracee: Option<&KnownTracee>,
) -> Result<Option<Vec<u8>>, i32> {
    if referer.len() >= PATH_MAX {
        return Err(-36); // ENAMETOOLONG
    }

    debug_assert_eq!(compare_paths(b"/proc", referer), Comparison::Path1IsPrefix);

    // The referer was canonicalized: the last slash splits base/component.
    let Some(slash) = referer.iter().rposition(|&c| c == b'/') else {
        return Ok(None);
    };
    debug_assert!(
        slash > 0,
        "a canonical subpath of /proc has a non-empty base"
    );
    let base = &referer[..slash];
    let component = &referer[slash + 1..];
    if component.is_empty() {
        return Ok(None);
    }

    match readlink_proc(
        pid,
        base,
        component,
        Comparison::Path1IsPrefix,
        known_tracee,
    ) {
        Ok((Action::Canonicalize, Some(target))) => Ok(Some(target)),
        Ok(_) => Ok(None),
        Err(code) => Err(code),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn known() -> KnownTracee {
        KnownTracee {
            exe: b"/usr/bin/sh".to_vec(),
            cwd: b"/home/user".to_vec(),
            root: b"/".to_vec(),
        }
    }

    #[test]
    fn proc_self_is_the_tracee_pid() {
        let (action, target) =
            readlink_proc(42, b"/proc", b"self", Comparison::PathsAreEqual, None).unwrap();
        assert_eq!(action, Action::Canonicalize);
        assert_eq!(target.unwrap(), b"/proc/42\0");
    }

    #[test]
    fn proc_pid_exe_cwd_root_are_substituted() {
        let known = known();
        for (component, expected) in [
            (&b"exe"[..], &b"/usr/bin/sh\0"[..]),
            (&b"cwd"[..], &b"/home/user\0"[..]),
            (&b"root"[..], &b"/\0"[..]),
        ] {
            let (action, target) = readlink_proc(
                42,
                b"/proc/42",
                component,
                Comparison::Path1IsPrefix,
                Some(&known),
            )
            .unwrap();
            assert_eq!(action, Action::Canonicalize, "{component:?}");
            assert_eq!(target.unwrap(), expected, "{component:?}");
        }
    }

    #[test]
    fn an_unknown_tracee_is_not_substituted() {
        let (action, target) =
            readlink_proc(42, b"/proc/42", b"exe", Comparison::Path1IsPrefix, None).unwrap();
        assert_eq!(action, Action::Default);
        assert_eq!(target, None);
    }

    #[test]
    fn another_component_of_the_pid_is_not_substituted() {
        let known = known();
        let (action, target) = readlink_proc(
            42,
            b"/proc/42",
            b"status",
            Comparison::Path1IsPrefix,
            Some(&known),
        )
        .unwrap();
        assert_eq!(action, Action::Default);
        assert_eq!(target, None);
    }

    #[test]
    fn proc_self_fd_is_normalized_then_passed_through() {
        // -b /proc/self/fd:/dev/fd makes canonicalize call this with
        // base="/proc/self/fd".
        let (action, target) =
            readlink_proc(42, b"/proc/self/fd", b"3", Comparison::Path1IsPrefix, None).unwrap();
        assert_eq!(action, Action::DontCanonicalize);
        assert_eq!(target.unwrap(), b"/proc/42/fd/3\0");
    }

    #[test]
    fn a_non_numeric_fd_is_an_error() {
        assert_eq!(
            readlink_proc(42, b"/proc/42/fd", b"abc", Comparison::Path1IsPrefix, None),
            Err(-1)
        );
        // strtol() reads the prefix: "12abc" is fine.
        assert!(
            readlink_proc(
                42,
                b"/proc/42/fd",
                b"12abc",
                Comparison::Path1IsPrefix,
                None
            )
            .is_ok()
        );
    }

    #[test]
    fn any_four_self_bytes_are_normalized() {
        // "/proc/selfish/fd/3" is normalized to "/proc/<pid>ish/fd/3" like
        // the C's strncmp() does, and then parsed for its pid.
        let (action, _) = readlink_proc(
            42,
            b"/proc/selfish/fd/3",
            b"7",
            Comparison::Path1IsPrefix,
            None,
        )
        .unwrap();
        assert_eq!(action, Action::Default);
    }

    #[test]
    fn readlink_proc2_splits_the_referer() {
        let target = readlink_proc2(42, b"/proc/42/exe", Some(&known())).unwrap();
        assert_eq!(target.unwrap(), b"/usr/bin/sh\0");
        assert_eq!(readlink_proc2(42, b"/proc/42/fd/3", None).unwrap(), None);
        // A trailing slash: no component.
        assert_eq!(readlink_proc2(42, b"/proc/42/", None).unwrap(), None);
        // Too long.
        let long = vec![b'a'; 4096];
        assert_eq!(readlink_proc2(42, &long, None), Err(-36));
    }
}
