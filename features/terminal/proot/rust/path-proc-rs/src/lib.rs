//! Part of proot's `/proc` path emulation (`path/proc.c`): the branches that
//! need nothing from the `Tracee` beyond its pid.
//!
//! Ported: the `/proc/self` -> `/proc/<pid>` substitution and the
//! `/proc/<pid>/fd/<n>` pass-through. Not ported: the `/proc/<pid>/{exe,cwd,root}`
//! substitutions, which look the pid up in proot's global tracee list and read
//! each tracee's state; they stay in C until that state is owned here.

/// One `Comparison` from `path/path.h`, in its C order.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Comparison {
    PathsAreEqual,
    Path1IsPrefix,
    Path2IsPrefix,
    PathsAreNotComparable,
}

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
    if base.len() >= AFTER_PROC_SLASH + 4
        && base.as_bytes()[AFTER_PROC_SLASH..].starts_with(b"self")
        && matches!(base.as_bytes().get(AFTER_PROC_SLASH + 4), Some(b'/') | None)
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

    // "/proc/<PID>/": exe, cwd and root need the tracee's state: not here.
    let proc_path = format!("/proc/{parsed_pid}");
    match compare_paths(proc_path.as_bytes(), base.as_bytes()) {
        Comparison::PathsAreEqual => return Ok((Action::Default, None)),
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
    match path_rs::port::compare_paths(Some(path1), Some(path2)) {
        0 => Comparison::PathsAreEqual,
        1 => Comparison::Path1IsPrefix,
        2 => Comparison::Path2IsPrefix,
        _ => Comparison::PathsAreNotComparable,
    }
}

/// Port of `readlink_proc2()`: emulate `readlink(referer)` for a canonical
/// subpath of `/proc`: the base is the referer without its last component.
///
/// Returns the length of the emulated target (without the NUL the C counts
/// out) when `readlink_proc` canonicalized it, 0 when the caller should read
/// the link itself, or -errno.
pub fn readlink_proc2(pid: u32, referer: &[u8]) -> Result<Option<Vec<u8>>, i32> {
    const PATH_MAX: usize = 4096;

    if referer.len() >= PATH_MAX {
        return Err(36); // -ENAMETOOLONG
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

    match readlink_proc(pid, base, component, Comparison::Path1IsPrefix) {
        Ok((Action::Canonicalize, Some(target))) => Ok(Some(target)),
        Ok(_) => Ok(None),
        Err(code) => Err(code),
    }
}
