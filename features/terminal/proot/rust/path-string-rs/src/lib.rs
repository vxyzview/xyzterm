//! Path string helpers from proot's `path/path.c`, reproduced byte for byte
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
enum Comparison {
    PathsAreEqual,
    Path1IsPrefix,
    Other,
}

/// Port of `compare_paths()` (`path/path.c`): both paths canonical, the
/// trailing slash ignored, compared up to the shorter one.
fn compare_paths(path1: &[u8], path2: &[u8]) -> Comparison {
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
