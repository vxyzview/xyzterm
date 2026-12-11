//! Path string helpers from proot's `path/path.c`, reproduced byte for byte
//! (`detranslate_path()` is here too, over a [`DetranslateHost`]):
//! (including their corners: `/bin` with the old prefix `/` becomes `bin`).

/// The size of the C `PATH_MAX` buffers.
pub const PATH_MAX: usize = 4096;

/// Port of `chop_finality()`: drop a final "/" or "/.", so the path can be
/// used as a binding key. An empty path and "/" keep their meaning.
pub fn chop_finality(path: &str) -> String {
    let bytes = path.as_bytes();
    let length = bytes.len();

    if length >= 2 && bytes[length - 2] == b'/' && bytes[length - 1] == b'.' {
        bytes[..if length > 2 { length - 2 } else { 1 }].to_vec()
    } else if length > 1 && bytes[length - 1] == b'/' {
        bytes[..length - 1].to_vec()
    } else {
        bytes.to_vec()
    }
    .into_iter()
    .map(char::from)
    .collect()
}

/// Port of `join_paths()` for two or three paths (the C is variadic): the
/// concatenation of the paths, with one separator in between when needed, or
/// `Err(-ENAMETOOLONG)` when it does not fit a `PATH_MAX` buffer. `None`
/// parts are skipped, as the C does.
pub fn join_paths(paths: &[Option<&str>]) -> Result<String, i32> {
    let mut result = String::new();
    let mut status = 0;

    for path in paths.iter().flatten() {
        let path_length = path.len();
        let length = result.len();

        // A new path separator is needed.
        if length > 0 && !result.ends_with('/') && !path.starts_with('/') {
            if length + path_length + 1 + 1 >= PATH_MAX {
                status = -36; // -ENAMETOOLONG
                break;
            }
            result.push('/');
            result.push_str(path);
        }
        // There are already two path separators.
        else if length > 0 && result.ends_with('/') && path.starts_with('/') {
            if length + path_length - 1 + 1 >= PATH_MAX {
                status = -36; // -ENAMETOOLONG
                break;
            }
            result.push_str(&path[1..]);
        }
        // There's already one path separator, or result is empty.
        else {
            if length + path_length + 1 >= PATH_MAX {
                status = -36; // -ENAMETOOLONG
                break;
            }
            result.push_str(path);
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
            if let Some((pid, fd)) = parse_proc_fd(referrer) {
                if host.recall_fd_path(pid, fd, path) {
                    return Ok(path.len() as isize + 1);
                }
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
