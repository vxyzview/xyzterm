//! The branches of `translate_setrlimit_exit()` (`syscall/rlimit.c`), replayed
//! through the two pure helpers: which calls concern the stack limit, and how
//! PRoot follows it.

use proot_util_rs::{
    stack_limit_increase, tracee_stack_limit, Rlimit64, RLIMIT_STACK, RLIM_INFINITY,
};

fn rlimit(cur: u64, max: u64) -> Rlimit64 {
    Rlimit64 {
        rlim_cur: cur,
        rlim_max: max,
    }
}

#[test]
fn another_resource_is_ignored() {
    // RLIMIT_NOFILE (7) is not RLIMIT_STACK: neither argument is even read.
    assert_eq!(tracee_stack_limit(false, 7, 0x1000, 4096, false), None);
    assert_eq!(tracee_stack_limit(true, 7, 0x1000, 4096, false), None);
}

#[test]
fn a_prlimit_without_a_limit_pointer_is_ignored() {
    // prlimit64(pid, resource, NULL, old_limit): address == 0.
    assert_eq!(tracee_stack_limit(true, RLIMIT_STACK, 0, 0, false), None);
}

#[test]
fn prlimit_reads_a_64_bit_limit() {
    // The C reads a uint64 for prlimit: no 32-on-64 widening happens.
    assert_eq!(
        tracee_stack_limit(true, RLIMIT_STACK, 0x1000, 0x1_0000_0000, true),
        Some(0x1_0000_0000)
    );
    assert_eq!(
        tracee_stack_limit(true, RLIMIT_STACK, 0x1000, 0xffff_ffff, true),
        Some(0xffff_ffff)
    );
}

#[test]
fn setrlimit_keeps_the_word_as_is() {
    assert_eq!(
        tracee_stack_limit(false, RLIMIT_STACK, 0x1000, 8 * 1024 * 1024, false),
        Some(8 * 1024 * 1024)
    );
}

#[test]
fn a_32_on_64_tracee_widens_32_bit_infinity() {
    // (uint32_t) -1 in a 32-bit tracee means RLIM_INFINITY.
    assert_eq!(
        tracee_stack_limit(false, RLIMIT_STACK, 0x1000, u64::from(u32::MAX), true),
        Some(RLIM_INFINITY)
    );
}

#[test]
fn the_widening_needs_32_on_64_mode() {
    // Same word, but a native 64-bit tracee: 0xffffffff is a real limit.
    assert_eq!(
        tracee_stack_limit(false, RLIMIT_STACK, 0x1000, u64::from(u32::MAX), false),
        Some(u64::from(u32::MAX))
    );
    // And 32-on-64 with another value is left alone.
    assert_eq!(
        tracee_stack_limit(false, RLIMIT_STACK, 0x1000, 4096, true),
        Some(4096)
    );
}

#[test]
fn no_increase_when_the_soft_limit_is_already_enough() {
    assert_eq!(stack_limit_increase(4096, rlimit(4096, 8192)), None);
    assert_eq!(stack_limit_increase(4096, rlimit(8192, 8192)), None);
}

#[test]
fn the_soft_limit_is_raised_and_the_hard_limit_kept() {
    assert_eq!(
        stack_limit_increase(8192, rlimit(4096, 16 * 1024)),
        Some(rlimit(8192, 16 * 1024))
    );
    // Even when the tracee's limit is above PRoot's hard limit: the C sets
    // rlim_cur only, and leaves the kernel to refuse.
    assert_eq!(
        stack_limit_increase(32 * 1024, rlimit(4096, 8192)),
        Some(rlimit(32 * 1024, 8192))
    );
}

#[test]
fn an_unlimited_tracee_raises_to_infinity() {
    assert_eq!(
        stack_limit_increase(RLIM_INFINITY, rlimit(1024 * 1024, RLIM_INFINITY)),
        Some(rlimit(RLIM_INFINITY, RLIM_INFINITY))
    );
}

#[test]
fn a_zero_soft_limit_is_raised() {
    assert_eq!(
        stack_limit_increase(4096, rlimit(0, RLIM_INFINITY)),
        Some(rlimit(4096, RLIM_INFINITY))
    );
}

#[test]
fn the_two_halves_compose() {
    let given = 16 * 1024 * 1024;
    let limit = tracee_stack_limit(false, RLIMIT_STACK, 0x1000, given, false).unwrap();
    assert_eq!(
        stack_limit_increase(limit, rlimit(8 * 1024 * 1024, RLIM_INFINITY)),
        Some(rlimit(given, RLIM_INFINITY))
    );

    // A call about another resource changes nothing.
    assert_eq!(tracee_stack_limit(true, 7, 0x1000, given, false), None);
}
