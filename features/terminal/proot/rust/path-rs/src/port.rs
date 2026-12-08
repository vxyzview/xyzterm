//! The Rust port of `path/path.c`: safe Rust; `lib.rs` exports each function under its C name.
//!
//! Replace each `unimplemented!` with the port of the C function. C has no error channel:
//! return what the C code returns, and never panic (a panic aborts at the C boundary).

#![forbid(unsafe_code)]

/// Port of `Comparison compare_paths(const char *path1, const char *path2)` (`path/path.c:903`).
///
/// `path1`: the bytes of the C string, without its NUL; `None` for `NULL`.
///
/// `path2`: the bytes of the C string, without its NUL; `None` for `NULL`.
pub fn compare_paths(path1: Option<&[u8]>, path2: Option<&[u8]>) -> std::ffi::c_int {
    // enum Comparison in path/path.h: PATHS_ARE_EQUAL, PATH1_IS_PREFIX,
    // PATH2_IS_PREFIX, PATHS_ARE_NOT_COMPARABLE.
    // compare_paths2() asserts both paths are non-NULL and non-empty: an empty
    // string is a 0-length path. Those asserts abort in C; here we only compare.
    const EQUAL: i32 = 0;
    const PREFIX1: i32 = 1;
    const PREFIX2: i32 = 2;
    const NOT_COMPARABLE: i32 = 3;

    let (Some(mut p1), Some(mut p2)) = (path1, path2) else {
        return NOT_COMPARABLE;
    };
    if p1.is_empty() || p2.is_empty() {
        return NOT_COMPARABLE;
    }

    // Remove potential trailing '/' for the comparison.
    if p1.last() == Some(&b'/') {
        p1 = &p1[..p1.len() - 1];
    }
    if p2.last() == Some(&b'/') {
        p2 = &p2[..p2.len() - 1];
    }

    let length_min = p1.len().min(p2.len());
    // In C this reads the NUL terminator when length_min is a whole length;
    // a slice has none, so an out-of-range index is '\0'.
    let sentinel = if p1.len() < p2.len() {
        p2.get(length_min).copied().unwrap_or(0)
    } else {
        p1.get(length_min).copied().unwrap_or(0)
    };

    // Optimize obvious cases.
    if sentinel != b'/' && sentinel != 0 {
        return NOT_COMPARABLE;
    }

    if p1[..length_min] != p2[..length_min] {
        return NOT_COMPARABLE;
    }

    if p1.len() == p2.len() {
        EQUAL
    } else if p1.len() < p2.len() {
        PREFIX1
    } else {
        PREFIX2
    }
}
