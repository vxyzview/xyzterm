//! Port of `path/path.c`: the path helpers that work on plain strings, plus
//! the `Comparison` they share.
//!
//! `compare_paths()` is the crate's C ABI export (see `lib.rs`); the rest of
//! this module is its Rust shape.

/// One `Comparison` from `path/path.h`, in its C order (the values the C ABI
/// returns).
#[repr(i32)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Comparison {
    PathsAreEqual = 0,
    Path1IsPrefix = 1,
    Path2IsPrefix = 2,
    PathsAreNotComparable = 3,
}

/// The size of the C `PATH_MAX` buffers.
pub const PATH_MAX: usize = 4096;

/// Port of `Comparison compare_paths(const char *path1, const char *path2)`
/// (`path/path.c:903`), as `compare_paths2()` does it with both lengths.
///
/// The C asserts both paths are non-NULL and non-empty, then aborts on an
/// empty one; `None` or empty here is `PathsAreNotComparable`.
pub fn compare_paths(path1: Option<&[u8]>, path2: Option<&[u8]>) -> Comparison {
    let (Some(path1), Some(path2)) = (path1, path2) else {
        return Comparison::PathsAreNotComparable;
    };
    compare_paths2(path1, path2)
}

/// Port of `compare_paths2(const char *path1, size_t length1, const char
/// *path2, size_t length2)` (`path/path.c:850`): compare two paths
/// canonicalized in the same namespace, a trailing '/' being ignored.
pub fn compare_paths2(path1: &[u8], path2: &[u8]) -> Comparison {
    if path1.is_empty() || path2.is_empty() {
        return Comparison::PathsAreNotComparable;
    }

    // Remove potential trailing '/' for the comparison.
    let path1 = match path1.split_last() {
        Some((&b'/', rest)) => rest,
        _ => path1,
    };
    let path2 = match path2.split_last() {
        Some((&b'/', rest)) => rest,
        _ => path2,
    };

    let length_min = path1.len().min(path2.len());
    // In C this reads the NUL terminator when length_min is a whole length;
    // a slice has none, so an out-of-range index is '\0'.
    let sentinel = if path1.len() < path2.len() {
        path2.get(length_min).copied().unwrap_or(0)
    } else {
        path1.get(length_min).copied().unwrap_or(0)
    };

    // Optimize obvious cases, then check the common prefix.
    if (sentinel != b'/' && sentinel != 0) || path1[..length_min] != path2[..length_min] {
        return Comparison::PathsAreNotComparable;
    }

    match path1.len().cmp(&path2.len()) {
        std::cmp::Ordering::Equal => Comparison::PathsAreEqual,
        std::cmp::Ordering::Less => Comparison::Path1IsPrefix,
        std::cmp::Ordering::Greater => Comparison::Path2IsPrefix,
    }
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

/// Port of `getcwd2()` in the nominal case (no tracee): the current working
/// directory, or `-errno`.
pub fn getcwd2() -> Result<Vec<u8>, i32> {
    use std::os::unix::ffi::OsStringExt;

    let cwd = std::env::current_dir().map_err(|error| -error.raw_os_error().unwrap_or(5))?;
    let cwd = cwd.into_os_string().into_vec();
    if cwd.len() >= PATH_MAX {
        return Err(-36); // -ENAMETOOLONG
    }
    Ok(cwd)
}

/// Port of `guest_realpath()` (the nominal case, no tracee): the
/// canonicalized form of `path`, like `realpath2()` but without the
/// translation: the guest path can't be told from the host one when that
/// latter is bound elsewhere too, and a relative symlink doesn't lead to the
/// same place from both.
///
/// The guest canonicalization itself needs the tracee's bindings: `canon`
/// does it from the guest point of view (see `path-canon-rs`); here it is
/// the same `realpath2()` on the joined path, which is what the C does when
/// `tracee == NULL`.
pub fn guest_realpath(path: &[u8], deref_final: bool) -> Result<Vec<u8>, i32> {
    let joined = if path.first() == Some(&b'/') {
        path.to_vec()
    } else {
        let cwd = getcwd2()?;
        join_paths_bytes(&cwd, path)?
    };
    realpath2(&joined, deref_final)
}

/// `join_paths(2, result, base, path)` over byte strings.
pub fn join_paths_bytes(base: &[u8], path: &[u8]) -> Result<Vec<u8>, i32> {
    let mut result = Vec::with_capacity(base.len() + path.len() + 1);
    result.extend_from_slice(base);
    if result.last() != Some(&b'/') && path.first() != Some(&b'/') {
        result.push(b'/');
    }
    // Two separators already.
    let skip = usize::from(result.last() == Some(&b'/') && path.first() == Some(&b'/'));
    result.extend_from_slice(&path[skip..]);
    if result.len() + 1 >= PATH_MAX {
        return Err(-36); // -ENAMETOOLONG
    }
    Ok(result)
}

/// Port of `realpath2()` in the nominal case (no tracee): the canonicalized
/// `path`, keeping the final component when `deref_final` is false, or
/// `-errno`.
pub fn realpath2(path: &[u8], deref_final: bool) -> Result<Vec<u8>, i32> {
    use std::os::unix::ffi::{OsStrExt, OsStringExt};

    let path = std::ffi::OsStr::from_bytes(path);
    let name = path
        .as_bytes()
        .iter()
        .rposition(|&c| c == b'/')
        .map_or(path.as_bytes(), |slash| &path.as_bytes()[slash + 1..]);

    // realpath(3) dereferences the final component in any case: a symbolic
    // link to a multi-call program would be run under that program's name.
    if deref_final || name.is_empty() || name == b"." || name == b".." {
        let resolved =
            std::fs::canonicalize(path).map_err(|error| -error.raw_os_error().unwrap_or(5))?;
        return Ok(resolved.into_os_string().into_vec());
    }

    let parent = &path.as_bytes()[..path.as_bytes().len() - name.len()];
    let parent = if parent.is_empty() {
        b".".as_slice()
    } else {
        parent
    };
    let parent = std::fs::canonicalize(std::ffi::OsStr::from_bytes(parent))
        .map_err(|error| -error.raw_os_error().unwrap_or(5))?;
    let parent = parent.into_os_string().into_vec();
    let parent = String::from_utf8_lossy(&parent).into_owned();
    let name = String::from_utf8_lossy(name).into_owned();
    Ok(join_paths(&[Some(parent.as_str()), Some(name.as_str())])?.into_bytes())
}

/// Port of `which()` in the nominal case (no tracee): the guest path of the
/// shell `command`, searched in the `:`-separated `paths` (or `$PATH` when
/// `paths` is `None`), or the C error code when it is not found.
///
/// The C fills `guest_path` before checking anything (it is not cleared on
/// failure), so the error also carries the path it left there.
pub fn which(paths: Option<&str>, command: &str) -> Result<String, (i32, String)> {
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::PermissionsExt;

    let is_explicit = command.contains('/');
    let mut guest_path = String::new();

    let mut found = false;
    if let Ok(host_path) = realpath2(command.as_bytes(), true)
        && let Ok(statr) = std::fs::metadata(std::ffi::OsStr::from_bytes(&host_path))
    {
        if is_explicit && !statr.is_file() {
            return Err((-13, guest_path)); // -EACCES
        }
        if is_explicit && (statr.permissions().mode() & 0o100) == 0 {
            return Err((-13, guest_path)); // -EACCES
        }
        // Don't dereference the final component to preserve argv0 in case
        // it is a symlink to script.
        if let Ok(path) = guest_realpath(command.as_bytes(), false) {
            guest_path = String::from_utf8_lossy(&path).into_owned();
            found = true;
        }
    }

    if is_explicit {
        return if found {
            Ok(guest_path)
        } else {
            Err((-1, guest_path))
        };
    }

    which_search(paths, command, &mut guest_path)
}

/// The `$PATH` look-up part of `which()`: `paths` when given, otherwise
/// `$PATH` (relatively to the tracee's file-system name-space in the C; the
/// process environment here).
pub fn which_search(
    paths: Option<&str>,
    command: &str,
    guest_path: &mut str,
) -> Result<String, (i32, String)> {
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::PermissionsExt;

    let from_env;
    let paths = match paths {
        Some(paths) => paths,
        None => {
            from_env = std::env::var("PATH").unwrap_or_default();
            from_env.as_str()
        }
    };
    if paths.is_empty() {
        return Err((-1, guest_path.to_string()));
    }

    for dir in paths.split(':') {
        let dir = if dir.is_empty() { "." } else { dir };
        if dir.len() >= PATH_MAX || dir.len() + command.len() + 2 >= PATH_MAX {
            continue;
        }
        let Ok(path) = join_paths(&[Some(dir), Some(command)]) else {
            continue;
        };
        if let Ok(host_path) = realpath2(path.as_bytes(), true)
            && let Ok(statr) = std::fs::metadata(std::ffi::OsStr::from_bytes(&host_path))
            && statr.is_file()
            && (statr.permissions().mode() & 0o100) != 0
            && let Ok(guest) = guest_realpath(path.as_bytes(), false)
        {
            return Ok(String::from_utf8_lossy(&guest).into_owned());
        }
    }

    Err((-1, guest_path.to_string()))
}

#[cfg(test)]
mod guest_realpath_tests {
    use super::*;

    #[test]
    fn an_absolute_path_is_canonicalized() {
        let dir = std::env::temp_dir();
        let path = format!(
            "{}/../{}",
            dir.display(),
            dir.file_name().unwrap().to_string_lossy()
        );
        let expected = std::fs::canonicalize(&dir).unwrap();
        assert_eq!(
            guest_realpath(path.as_bytes(), true).unwrap(),
            expected.as_os_str().as_encoded_bytes().to_vec()
        );
    }

    #[test]
    fn a_relative_path_is_joined_to_the_cwd() {
        let cwd = std::env::current_dir().unwrap();
        let got = guest_realpath(b".", true).unwrap();
        assert_eq!(got, cwd.as_os_str().as_encoded_bytes().to_vec());
    }

    #[test]
    fn a_missing_path_is_an_error() {
        assert!(guest_realpath(b"/definitely/not/here", true).is_err());
    }

    #[test]
    fn paths_are_joined_like_the_c() {
        assert_eq!(join_paths_bytes(b"/a", b"b").unwrap(), b"/a/b");
        assert_eq!(join_paths_bytes(b"/a/", b"b").unwrap(), b"/a/b");
        assert_eq!(join_paths_bytes(b"/a", b"/b").unwrap(), b"/a/b");
        assert_eq!(join_paths_bytes(b"/a/", b"/b").unwrap(), b"/a/b");
    }

    #[test]
    fn the_path_lookup_finds_a_command() {
        let mut guest_path = String::new();
        let found = which_search(Some("/bin:/usr/bin"), "sh", &mut guest_path).unwrap();
        assert!(found.ends_with("/sh"));
    }

    #[test]
    fn the_path_lookup_reports_a_missing_command() {
        let mut guest_path = String::new();
        assert_eq!(
            which_search(Some("/bin"), "no-such-program-xyz", &mut guest_path),
            Err((-1, String::new()))
        );
    }
}
