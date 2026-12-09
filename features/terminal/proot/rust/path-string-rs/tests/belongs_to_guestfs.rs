//! `belongs_to_guestfs` on the same path pairs as strip-cases.jsonl, where the
//! C answer is the comparison's: equal or prefix means "belongs".

use path_string_rs::belongs_to_guestfs;

#[test]
fn the_root_and_what_is_below_it_belong() {
    assert!(belongs_to_guestfs(b"/foo", b"/foo"));
    assert!(belongs_to_guestfs(b"/foo", b"/foo/bar"));
    assert!(belongs_to_guestfs(b"/", b"/etc/passwd"));
    assert!(belongs_to_guestfs(b"/foo/", b"/foo/bar"));
    assert!(belongs_to_guestfs(b"/foo", b"/foo/"));

    assert!(!belongs_to_guestfs(b"/foo", b"/foobar"));
    assert!(!belongs_to_guestfs(b"/foo", b"/other"));
    assert!(!belongs_to_guestfs(b"/foo", b"/"));
}
