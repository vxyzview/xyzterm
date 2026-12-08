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
