//! Small pure helpers from proot's extensions, each checked against the real
//! C (see rust/HANDOFF.md for the oracle harness).

/// Port of `parse_kernel_release()` (`extension/kompat/kompat.c`): the numeric
/// value of a kernel release like "5.10.0-android", as `KERNEL_VERSION` packs
/// it -- `(major << 16) + (minor << 8) + patch`.
///
/// It parses like the C: `strtoul` (leading white space, an optional sign,
/// saturation at ULONG_MAX), three dot-separated fields, each optional after
/// the first, then the packing truncates to int, wrapping like C.
pub fn parse_kernel_release(release: &str) -> i32 {
    let mut cursor = release.as_bytes();
    let mut fields = [0u64; 3];
    for field in fields.iter_mut() {
        *field = strtoul(&mut cursor);
        if cursor.first() != Some(&b'.') {
            break;
        }
        cursor = &cursor[1..];
    }
    let [major, minor, revision] = fields;

    // KERNEL_VERSION(a, b, c) = ((a) << 16) + ((b) << 8) + (c), as ints: the
    // unsigned parts wrap, the additions are signed C additions.
    let major = (major as u32) << 16;
    let minor = (minor as u32) << 8;
    let revision = revision as u32;
    let packed = major.wrapping_add(minor).wrapping_add(revision);
    packed as i32
}

/// C's `strtoul` base 10: skip white space, an optional sign, digits; no
/// digits reads 0 and consumes nothing. Out of range saturates at ULONG_MAX
/// (and the sign still applies), and the cursor stops after the digits.
fn strtoul(cursor: &mut &[u8]) -> u64 {
    let mut text = *cursor;
    let start = text;
    while matches!(
        text.first(),
        Some(b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r')
    ) {
        text = &text[1..];
    }
    let negative = match text.first() {
        Some(b'-') => {
            text = &text[1..];
            true
        }
        Some(b'+') => {
            text = &text[1..];
            false
        }
        _ => false,
    };
    let digits = text.iter().take_while(|c| c.is_ascii_digit()).count();
    if digits == 0 {
        // Nothing read: the cursor stays where it was.
        *cursor = start;
        return 0;
    }
    let mut value: u64 = 0;
    for &digit in &text[..digits] {
        value = value
            .saturating_mul(10)
            .saturating_add(u64::from(digit - b'0'));
    }
    if negative {
        value = value.wrapping_neg();
    }
    *cursor = &text[digits..];
    value
}

/// Port of `hasprefix()` (`extension/hidden_files/hidden_files.c`): whether
/// `string` starts with `prefix`. Both are read up to their NUL, so an empty
/// prefix matches anything, while a longer prefix than the string does not.
pub fn hasprefix(prefix: &str, string: &str) -> bool {
    let prefix = prefix.as_bytes();
    let string = string.as_bytes();
    let mut at = 0;
    while at < prefix.len() && at < string.len() && prefix[at] == string[at] {
        at += 1;
    }
    at == prefix.len()
}

/// Port of `needs_kompat()` (`extension/kompat/kompat.c`): whether the
/// expected kernel release is newer than the actual one and not newer than
/// the virtual one the tracee is told about.
pub fn needs_kompat(actual_release: i32, virtual_release: i32, expected_release: i32) -> bool {
    expected_release > actual_release && expected_release <= virtual_release
}

/// `MSG_EXCEPT` from `<sys/msg.h>`.
pub const MSG_EXCEPT: i32 = 0o20000;

/// Port of `sysvipc_msg_match()` (`extension/sysvipc/sysvipc_msg.c`): whether a
/// message of `sender_type` is taken by a receiver filtering on
/// `receiver_filter` -- 0 takes any, a positive one takes its own type, a
/// negative one every type up to its absolute value -- and `MSG_EXCEPT`
/// inverts the answer.
pub fn sysvipc_msg_match(sender_type: i32, receiver_filter: i32, receiver_flag: i32) -> bool {
    let mut matched = receiver_filter == 0
        || sender_type == receiver_filter
        || (receiver_filter < 0 && sender_type <= receiver_filter.wrapping_neg());

    if receiver_flag & MSG_EXCEPT != 0 {
        matched = !matched;
    }

    matched
}

/// `RLIMIT_STACK` from `<sys/resource.h>` on Linux.
pub const RLIMIT_STACK: u64 = 3;

/// `RLIM_INFINITY` from `<sys/resource.h>`: no limit, all bits set.
pub const RLIM_INFINITY: u64 = u64::MAX;

/// The C `struct rlimit64`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rlimit64 {
    /// The soft limit, `rlim_cur`.
    pub rlim_cur: u64,
    /// The hard limit, `rlim_max`.
    pub rlim_max: u64,
}

/// The tracee side of `translate_setrlimit_exit()` (`syscall/rlimit.c`): the
/// stack limit the tracee asked for, or `None` when this call does not
/// concern the stack limit.
///
/// `resource` and `address` are the ORIGINAL registers `SYSARG_2` and
/// `SYSARG_3` for prlimit64(2), `SYSARG_1` and `SYSARG_2` for setrlimit(2);
/// `given` is the value read at `address` (a word for setrlimit, a 64-bit
/// value for prlimit). A 32-bit `RLIM_INFINITY` read by a 32-on-64 tracee is
/// widened to the 64-bit one, as the C does.
pub fn tracee_stack_limit(
    is_prlimit: bool,
    resource: u64,
    address: u64,
    given: u64,
    is_32on64: bool,
) -> Option<u64> {
    // Not the resource we're looking for?
    if resource != RLIMIT_STACK {
        return None;
    }

    if is_prlimit {
        // Not the prlimit usage we're looking for?
        if address == 0 {
            return None;
        }
        Some(given)
    } else if is_32on64 && given == u64::from(u32::MAX) {
        // Convert this special value from 32-bit to 64-bit, if needed.
        Some(RLIM_INFINITY)
    } else {
        Some(given)
    }
}

/// The PRoot side of `translate_setrlimit_exit()` (`syscall/rlimit.c`):
/// PRoot's stack limit once it follows the tracee's, or `None` when it needs
/// no change -- the tracee's limit is not above PRoot's current soft limit.
/// The hard limit is kept as is.
///
/// A caller that could not read PRoot's current limit (`prlimit64` failed)
/// has nothing to compare and keeps it unchanged too.
pub fn stack_limit_increase(tracee_stack_limit: u64, proot_stack: Rlimit64) -> Option<Rlimit64> {
    // No need to increase current PRoot's stack limit?
    if proot_stack.rlim_cur >= tracee_stack_limit {
        return None;
    }

    Some(Rlimit64 {
        rlim_cur: tracee_stack_limit,
        rlim_max: proot_stack.rlim_max,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kernel_releases_pack_like_the_c() {
        assert_eq!(parse_kernel_release("5.10.0-android"), (5 << 16) + (10 << 8));
        assert_eq!(parse_kernel_release("4.19.113"), (4 << 16) + (19 << 8) + 113);
        assert_eq!(parse_kernel_release("6.1"), (6 << 16) + (1 << 8));
        assert_eq!(parse_kernel_release(""), 0);
        assert_eq!(parse_kernel_release(" 7.2x"), (7 << 16) + (2 << 8));
        // The fields are unsigned: 256 is 0x100, so the minor's 0x100
        // spills into the major's field.
        assert_eq!(parse_kernel_release("1.256.1"), (2 << 16) + 1);
        // And the packing is an int addition: ULONG_MAX saturates and wraps.
        assert_eq!(
            parse_kernel_release("18446744073709551616.1"),
            ((u64::MAX as u32) << 16).wrapping_add(1 << 8) as i32
        );
    }

    #[test]
    fn prefixes_match_byte_by_byte() {
        assert!(hasprefix("", "anything"));
        assert!(hasprefix("/usr", "/usr/local"));
        // A prefix, even without a separator, still matches.
        assert!(hasprefix("/usr", "/usrlocal"));
        assert!(!hasprefix("/us", "/"));
        assert!(hasprefix("abc", "abc"));
    }

    #[test]
    fn kompat_needs_an_expected_release_in_between() {
        let actual = parse_kernel_release("4.14.0");
        let virtual_release = parse_kernel_release("5.10.0");
        assert!(needs_kompat(
            actual,
            virtual_release,
            parse_kernel_release("5.4.0")
        ));
        // Already supported by the actual kernel.
        assert!(!needs_kompat(
            actual,
            virtual_release,
            parse_kernel_release("4.9.0")
        ));
        // Above what the tracee is told.
        assert!(!needs_kompat(
            actual,
            virtual_release,
            parse_kernel_release("6.0.0")
        ));
    }

    #[test]
    fn message_types_match_the_receiver_filter() {
        // A zero filter takes any type.
        assert!(sysvipc_msg_match(7, 0, 0));
        // A positive filter takes exactly its type.
        assert!(sysvipc_msg_match(7, 7, 0));
        assert!(!sysvipc_msg_match(7, 8, 0));
        // A negative filter takes every type up to its absolute value.
        assert!(sysvipc_msg_match(3, -3, 0));
        assert!(!sysvipc_msg_match(4, -3, 0));
        // MSG_EXCEPT inverts the answer.
        assert!(!sysvipc_msg_match(7, 0, MSG_EXCEPT));
        assert!(sysvipc_msg_match(7, 8, MSG_EXCEPT));
    }

    #[test]
    fn setrlimit_stack_limits() {
        // Only RLIMIT_STACK is translated.
        assert_eq!(tracee_stack_limit(true, 1, 0x1000, 8 << 20, false), None);
        // prlimit with a NULL address has nothing to read.
        assert_eq!(tracee_stack_limit(true, RLIMIT_STACK, 0, 0, false), None);
        assert_eq!(
            tracee_stack_limit(true, RLIMIT_STACK, 0x1000, 8 << 20, false),
            Some(8 << 20)
        );
        // setrlimit: a 32-on-64 tracee's -1 is widened to RLIM_INFINITY.
        assert_eq!(
            tracee_stack_limit(false, RLIMIT_STACK, 0x1000, u64::from(u32::MAX), true),
            Some(RLIM_INFINITY)
        );
        assert_eq!(
            tracee_stack_limit(false, RLIMIT_STACK, 0x1000, u64::from(u32::MAX), false),
            Some(u64::from(u32::MAX))
        );

        // PRoot's soft limit only grows, and the hard limit is kept.
        let proot_stack = Rlimit64 {
            rlim_cur: 8 << 20,
            rlim_max: RLIM_INFINITY,
        };
        assert_eq!(stack_limit_increase(8 << 20, proot_stack), None);
        assert_eq!(stack_limit_increase(1 << 20, proot_stack), None);
        assert_eq!(
            stack_limit_increase(16 << 20, proot_stack),
            Some(Rlimit64 {
                rlim_cur: 16 << 20,
                rlim_max: RLIM_INFINITY
            })
        );
    }
}
