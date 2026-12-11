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
