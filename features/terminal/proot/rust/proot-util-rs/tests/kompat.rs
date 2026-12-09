//! `needs_kompat` replayed against the answers of the real C (see
//! rust/HANDOFF.md): {"actual", "virtual", "expected"} -> bool.

use proot_util_rs::needs_kompat;

#[test]
fn the_c_answers_are_kept() {
    let cases: [(i32, i32, i32, bool); 7] = [
        (0, 0, 0, false),
        (4, 5, 4, false),
        (4, 5, 5, true),
        (4, 5, 6, false),
        (5, 5, 5, false),
        (6, 5, 4, false),
        (0, 10, 1, true),
    ];
    for (actual, virtual_release, expected, answer) in cases {
        assert_eq!(
            needs_kompat(actual, virtual_release, expected),
            answer,
            "actual={actual} virtual={virtual_release} expected={expected}"
        );
    }
}
