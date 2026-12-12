//! Port of `path/proc.c`: the emulation of the "/proc" links PRoot has to
//! make itself, because the kernel answers them in PRoot's own process
//! context instead of the tracee's.
//!
//! Ported: `readlink_proc()` and `readlink_proc2()`.
//!
//! The C takes a `Tracee *` and looks into its fields (`exe`, `fs->cwd`,
//! `get_root()`) or the tracee registry; here that is the [`ProcTracees`]
//! trait, so the emulation stays independent of how tracees are stored.

#![forbid(unsafe_code)]

use path_rs::port::{Comparison, PATH_MAX, compare_paths};

/// One `Action` from `path/proc.h`.
pub const DEFAULT: i32 = 0;
/// The link was emulated and its content is the guest path to canonicalize.
pub const CANONICALIZE: i32 = 1;
/// The link was emulated and must not be dereferenced (nor canonicalized)
/// when it is the very final component.
pub const DONT_CANONICALIZE: i32 = 2;

/// What `readlink_proc()` reads from the tracees.
pub trait ProcTracees {
    /// The PID of the tracee the link is resolved for (`tracee->pid`).
    fn pid(&self) -> i32;
    /// The executable of a known tracee (`known_tracee->exe`), if any.
    fn exe(&self, pid: i32) -> Option<String>;
    /// The current working directory of a known tracee
    /// (`known_tracee->fs->cwd`), if any.
    fn cwd(&self, pid: i32) -> Option<String>;
    /// The root of a known tracee (`get_root(known_tracee)`), if any.
    fn root(&self, pid: i32) -> Option<String>;
}

/// The size of the C `proc_path` buffer: 64 > sizeof("/proc//fd/") +
/// 2 * sizeof(#ULONG_MAX).
const PROC_PATH_SIZE: usize = 64;

/// Port of `readlink_proc()`: emulate the result of
/// readlink("`base`/`component`") with respect to the tracees, where `base`
/// belongs to "/proc" (according to `comparison`). Returns `-errno` on
/// error, an [`Action`](self) otherwise.
///
/// `result` is the link content: the C returns it in a `PATH_MAX` buffer,
/// here it is the returned string.
pub fn readlink_proc<T: ProcTracees + ?Sized>(
    tracees: &T,
    base: &str,
    component: &str,
    comparison: Comparison,
) -> (i32, Option<String>) {
    // Remember: comparison = compare_paths("/proc", base).
    match comparison {
        Comparison::PathsAreEqual => {
            // Substitute "/proc/self" with "/proc/<PID>".
            if component != "self" {
                return (DEFAULT, None);
            }
            let result = format!("/proc/{}", tracees.pid());
            if result.len() >= PATH_MAX {
                return (-1, None); // -EPERM
            }
            return (CANONICALIZE, Some(result));
        }
        Comparison::Path1IsPrefix => {}
        _ => return (DEFAULT, None),
    }

    // When a binding maps /proc/self/fd to a guest path (e.g.
    // -b /proc/self/fd:/dev/fd), canonicalize() resolves the bound path's
    // components and ends up calling readlink_proc with base="/proc/self/fd".
    // atoi("self/fd") == 0 would cause an early DEFAULT return and fall
    // through to a real readlink(2) on /proc/self/fd/N in proot's own
    // namespace, failing with ENOENT. Normalize /proc/self/... to
    // /proc/<tracee_pid>/... so the fd-path handling below is reached and
    // DONT_CANONICALIZE is returned instead.
    let normalized_base;
    let mut base = base;
    let after_proc = &base["/proc/".len().min(base.len())..];
    if after_proc.starts_with("self")
        && matches!(
            after_proc.get("self".len().."self".len() + 1),
            Some("/") | Some("") | None
        )
    {
        normalized_base = format!(
            "/proc/{}{}",
            tracees.pid(),
            &base["/proc/self".len().min(base.len())..]
        );
        if normalized_base.len() >= PATH_MAX {
            return (-1, None); // -EPERM
        }
        base = &normalized_base;
    }

    // The C's atoi() stops at the first non-digit and gives 0 for no
    // digits at all.
    let pid = match atoi(&base["/proc/".len().min(base.len())..]) {
        0 => return (DEFAULT, None),
        pid => pid,
    };

    // Handle links in "/proc/<PID>/".
    let proc_path = format!("/proc/{pid}");
    if proc_path.len() >= PROC_PATH_SIZE {
        return (-1, None); // -EPERM
    }

    match compare_paths(Some(proc_path.as_bytes()), Some(base.as_bytes())) {
        Comparison::PathsAreEqual => {
            if tracees.root(pid).is_none()
                && tracees.exe(pid).is_none()
                && tracees.cwd(pid).is_none()
            {
                // The tracee is not known.
                return (DEFAULT, None);
            }

            // Substitute the link "/proc/<PID>/???" with the content of
            // the tracee's field.
            let substitute = match component {
                "exe" => tracees.exe(pid),
                "cwd" => tracees.cwd(pid),
                "root" => tracees.root(pid),
                _ => None,
            };
            if let Some(string) = substitute {
                if string.len() >= PATH_MAX {
                    return (-1, None); // -EPERM
                }
                return (CANONICALIZE, Some(string));
            }
            return (DEFAULT, None);
        }
        Comparison::Path1IsPrefix => {}
        _ => return (DEFAULT, None),
    }

    // Handle links in "/proc/<PID>/fd/".
    let proc_path = format!("/proc/{pid}/fd");
    if proc_path.len() >= PROC_PATH_SIZE {
        return (-1, None); // -EPERM
    }

    if compare_paths(Some(proc_path.as_bytes()), Some(base.as_bytes())) == Comparison::PathsAreEqual
    {
        // Sanity check: a number is expected (strtol() consumes at least
        // one digit).
        if !strtol_is_number(component) {
            return (-1, None); // -EPERM
        }

        // Don't dereference "/proc/<PID>/fd/???" now: they can point to
        // anonymous pipe, socket, ... otherwise they point to a path
        // already canonicalized by the kernel.
        //
        // Note they are still correctly detranslated in syscall/exit.c if a
        // monitored process uses readlink() against any of them.
        let result = format!("{base}/{component}");
        if result.len() >= PATH_MAX {
            return (-1, None); // -EPERM
        }
        return (DONT_CANONICALIZE, Some(result));
    }

    (DEFAULT, None)
}

/// Port of `readlink_proc2()`: emulate the result of readlink("`referrer`")
/// with respect to the tracees, where `referrer` is a strict subpath of
/// "/proc". Returns `-errno` on error, `Ok(Some(content))` when the link was
/// emulated, `Ok(None)` otherwise.
pub fn readlink_proc2<T: ProcTracees + ?Sized>(
    tracees: &T,
    referrer: &str,
) -> Result<Option<String>, i32> {
    // Sanity check.
    if referrer.len() >= PATH_MAX {
        return Err(-36); // -ENAMETOOLONG
    }
    debug_assert_eq!(
        compare_paths(Some(b"/proc"), Some(referrer.as_bytes())),
        Comparison::Path1IsPrefix,
        "the C asserts referrer is a subpath of /proc"
    );

    // It's safe to split at the last '/' here since referrer was previously
    // canonicalized.
    let Some((base, component)) = referrer.rsplit_once('/') else {
        return Ok(None);
    };
    // These cases are not possible: referrer is supposed to be a
    // canonicalized subpath of "/proc".
    debug_assert!(!base.is_empty() && !component.is_empty());
    if component.is_empty() {
        return Ok(None);
    }

    let (action, result) = readlink_proc(tracees, base, component, Comparison::Path1IsPrefix);
    if action == CANONICALIZE {
        Ok(result)
    } else {
        Ok(None)
    }
}

/// The C `atoi()`: skip the leading white spaces, an optional sign, then the
/// digits, giving 0 when there is none.
fn atoi(string: &str) -> i32 {
    let trimmed = string.trim_start();
    let bytes = trimmed.as_bytes();
    let mut index = 0;
    let mut sign = 1i64;
    if let Some(&first) = bytes.first() {
        if first == b'-' {
            sign = -1;
            index = 1;
        } else if first == b'+' {
            index = 1;
        }
    }
    let mut value = 0i64;
    while let Some(&digit) = bytes.get(index) {
        if !digit.is_ascii_digit() {
            break;
        }
        value = value
            .saturating_mul(10)
            .saturating_add(i64::from(digit - b'0'));
        index += 1;
    }
    (sign * value).clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
}

/// Whether the C `strtol(component, &end_ptr, 10)` consumes at least one
/// digit without overflowing (`errno != 0` or `end_ptr == component` fails).
fn strtol_is_number(component: &str) -> bool {
    let trimmed = component.trim_start();
    let bytes = trimmed.as_bytes();
    let mut index = 0;
    if matches!(bytes.first(), Some(b'-') | Some(b'+')) {
        index = 1;
    }
    let digits_start = index;
    while bytes.get(index).is_some_and(u8::is_ascii_digit) {
        index += 1;
    }
    if index == digits_start {
        return false;
    }
    // errno == ERANGE on overflow.
    let number = &trimmed[..index];
    let overflows = if number.starts_with('-') {
        number["-".len()..].parse::<i64>().map(|n| -n).is_err()
    } else {
        number.trim_start_matches('+').parse::<i64>().is_err()
    };
    !overflows
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    /// What a known tracee has: (exe, cwd, root).
    type Known = (Option<String>, Option<String>, Option<String>);

    #[derive(Default)]
    struct FakeTracees {
        pid: i32,
        known: BTreeMap<i32, Known>,
    }

    impl FakeTracees {
        fn with(pid: i32) -> FakeTracees {
            FakeTracees {
                pid,
                ..FakeTracees::default()
            }
        }

        fn know(&mut self, pid: i32, exe: &str, cwd: &str, root: &str) {
            self.known.insert(
                pid,
                (
                    Some(exe.to_string()),
                    Some(cwd.to_string()),
                    Some(root.to_string()),
                ),
            );
        }
    }

    impl ProcTracees for FakeTracees {
        fn pid(&self) -> i32 {
            self.pid
        }
        fn exe(&self, pid: i32) -> Option<String> {
            self.known.get(&pid).and_then(|(exe, _, _)| exe.clone())
        }
        fn cwd(&self, pid: i32) -> Option<String> {
            self.known.get(&pid).and_then(|(_, cwd, _)| cwd.clone())
        }
        fn root(&self, pid: i32) -> Option<String> {
            self.known.get(&pid).and_then(|(_, _, root)| root.clone())
        }
    }

    #[test]
    fn self_is_the_tracee_pid() {
        let tracees = FakeTracees::with(42);
        assert_eq!(
            readlink_proc(&tracees, "/proc", "self", Comparison::PathsAreEqual),
            (CANONICALIZE, Some("/proc/42".to_string()))
        );
        assert_eq!(
            readlink_proc(&tracees, "/proc", "mounts", Comparison::PathsAreEqual),
            (DEFAULT, None)
        );
    }

    #[test]
    fn a_known_tracee_links_are_substituted() {
        let mut tracees = FakeTracees::with(42);
        tracees.know(42, "/usr/bin/bash", "/home/user", "/rootfs");
        assert_eq!(
            readlink_proc(&tracees, "/proc/42", "exe", Comparison::Path1IsPrefix),
            (CANONICALIZE, Some("/usr/bin/bash".to_string()))
        );
        assert_eq!(
            readlink_proc(&tracees, "/proc/42", "cwd", Comparison::Path1IsPrefix),
            (CANONICALIZE, Some("/home/user".to_string()))
        );
        assert_eq!(
            readlink_proc(&tracees, "/proc/42", "root", Comparison::Path1IsPrefix),
            (CANONICALIZE, Some("/rootfs".to_string()))
        );
        assert_eq!(
            readlink_proc(&tracees, "/proc/42", "cmdline", Comparison::Path1IsPrefix),
            (DEFAULT, None)
        );
    }

    #[test]
    fn an_unknown_tracee_is_default() {
        let tracees = FakeTracees::with(42);
        assert_eq!(
            readlink_proc(&tracees, "/proc/7", "exe", Comparison::Path1IsPrefix),
            (DEFAULT, None)
        );
    }

    #[test]
    fn a_fd_link_is_not_canonicalized() {
        let mut tracees = FakeTracees::with(42);
        tracees.know(42, "/bin/sh", "/", "/");
        assert_eq!(
            readlink_proc(&tracees, "/proc/42/fd", "3", Comparison::Path1IsPrefix),
            (DONT_CANONICALIZE, Some("/proc/42/fd/3".to_string()))
        );
        // A non-numeric descriptor is an error.
        assert_eq!(
            readlink_proc(&tracees, "/proc/42/fd", "pipe", Comparison::Path1IsPrefix),
            (-1, None)
        );
    }

    #[test]
    fn self_fd_is_normalized_to_the_pid() {
        let tracees = FakeTracees::with(42);
        assert_eq!(
            readlink_proc(&tracees, "/proc/self/fd", "3", Comparison::Path1IsPrefix),
            (DONT_CANONICALIZE, Some("/proc/42/fd/3".to_string()))
        );
    }

    #[test]
    fn referrer_is_split_into_base_and_component() {
        let mut tracees = FakeTracees::with(42);
        tracees.know(42, "/usr/bin/bash", "/", "/");
        // "/proc/self" itself is not emulated here: readlink_proc() gets
        // base "/proc", not "/proc/self", and atoi("") is 0 (as in the C).
        assert_eq!(readlink_proc2(&tracees, "/proc/self"), Ok(None));
        assert_eq!(
            readlink_proc2(&tracees, "/proc/42/exe"),
            Ok(Some("/usr/bin/bash".to_string()))
        );
        assert_eq!(readlink_proc2(&tracees, "/proc/42/maps"), Ok(None));
    }

    #[test]
    fn atoi_matches_the_c() {
        assert_eq!(atoi("42/fd"), 42);
        assert_eq!(atoi("self/fd"), 0);
        assert_eq!(atoi(""), 0);
        assert_eq!(atoi("  -7x"), -7);
    }
}
