//! Non-UTF-8 byte paths must survive joining: the C works on bytes and never
//! drops a component, so a `\xe9` in a directory name cannot turn an absolute
//! base into a relative path.

use path_string_rs::join_paths_bytes;

#[test]
fn keeps_a_non_utf8_base() {
    let joined = join_paths_bytes(&[Some(&b"/caf\xe9"[..]), Some(&b"x"[..])]).unwrap();
    assert_eq!(joined, b"/caf\xe9/x");
}

#[test]
fn keeps_a_non_utf8_second_component() {
    let joined = join_paths_bytes(&[Some(&b"/a"[..]), Some(&b"caf\xe9"[..])]).unwrap();
    assert_eq!(joined, b"/a/caf\xe9");
}
