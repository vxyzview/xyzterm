//! `sysvipc_msg_match` replayed against the answers of the real C (see
//! rust/HANDOFF.md): {"sender","filter","flag"} -> bool.

use proot_util_rs::sysvipc_msg_match;

#[test]
fn the_c_answers_are_kept() {
    let cases: [(i32, i32, i32, bool); 11] = [
        (1, 1, 0, true),
        (1, 0, 0, true),
        (1, 2, 0, false),
        (2, -1, 0, false),
        (1, -2, 0, true),
        (-3, -2, 0, true),
        (1, 1, 8192, false),
        (1, 2, 8192, true),
        (5, 0, 8192, false),
        (0, 0, 0, true),
        (-1, 1, 0, false),
    ];
    for (sender, filter, flag, answer) in cases {
        assert_eq!(
            sysvipc_msg_match(sender, filter, flag),
            answer,
            "sender={sender} filter={filter} flag={flag}"
        );
    }
}
