//! Helpers of proot's path canonicalization (`path/canon.c`): moving over a
//! path one component at a time, backwards and forwards.
//!
//! The C works on mutable NUL-terminated buffers; here the path is a Rust
//! string that stays absolute, and the C string operations (trailing slash
//! skipping, the "don't pop over /" rule) are reproduced as they are.

/// How a component ends the path, as `Finality` in `path/path.h`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Finality {
    /// The last component, and a directory was expected (a trailing slash).
    FinalSlash,
    /// The last component.
    FinalNormal,
    /// More components follow.
    NotFinal,
}

/// Port of `pop_component()`: remove the last component of an absolute
/// path, keeping the leading "/". Trailing slashes are skipped first, and
/// "/" itself stays "/".
pub fn pop_component(path: &mut String) {
    debug_assert!(path.starts_with('/'), "the C asserts path[0] == '/'");
    let bytes = path.as_bytes();
    let mut offset = bytes.len().wrapping_sub(1);

    // Don't pop over "/", it doesn't mean anything.
    if offset == 0 {
        return;
    }

    // Skip trailing path separators.
    while offset > 1 && bytes[offset] == b'/' {
        offset -= 1;
    }

    // Search for the previous path separator.
    while offset > 1 && bytes[offset] != b'/' {
        offset -= 1;
    }

    // Cut the end of the string before the last component. The offset is a
    // '/' or 1, both ASCII: always a char boundary.
    path.truncate(offset);
}

/// Port of `next_component()`: read the next component of `cursor`, updating
/// it past the component and its trailing separators. A component of
/// `NAME_MAX` bytes or more is `Err(-ENAMETOOLONG)`, like the C.
pub fn next_component<'a>(cursor: &mut &'a str) -> Result<(&'a str, Finality), i32> {
    const NAME_MAX: usize = 255;
    let bytes = cursor.as_bytes();
    let mut at = 0;

    // Skip leading path separators.
    while at < bytes.len() && bytes[at] == b'/' {
        at += 1;
    }

    // Find the next component.
    let start = at;
    while at < bytes.len() && bytes[at] != b'/' {
        at += 1;
    }
    let length = at - start;
    if length >= NAME_MAX {
        return Err(-36); // -ENAMETOOLONG
    }
    let component = &cursor[start..at];

    // A [link to a] directory is expected when a separator follows.
    let want_dir = at < bytes.len() && bytes[at] == b'/';

    // Skip trailing path separators.
    while at < bytes.len() && bytes[at] == b'/' {
        at += 1;
    }
    *cursor = &cursor[at..];

    let finality = if at == bytes.len() {
        if want_dir {
            Finality::FinalSlash
        } else {
            Finality::FinalNormal
        }
    } else {
        Finality::NotFinal
    };
    Ok((component, finality))
}
