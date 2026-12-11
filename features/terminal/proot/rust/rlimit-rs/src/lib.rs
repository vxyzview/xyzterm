//! Port of `syscall/rlimit.c`: raising PRoot's own stack soft limit to the
//! tracee's one when this latter is greater.
//!
//! Why: a Linux kernel bug (bugzilla.kernel.org #91791) makes the kernel
//! check the *tracer's* stack limit, not the tracee's, when a tracer accesses
//! a tracee's stack beyond its last mapped page.  PRoot is the tracer, so it
//! must have at least the tracee's limit.  Increasing it to the tracee's
//! limit (not to the hard limit) is the compromise the C chose: the hard
//! limit could make the system collapse if PRoot recursed indefinitely, and
//! lowering it back later would be overly complicated.
//!
//! Ported: [`translate_setrlimit_exit`] and [`decide_stack_limit`], the
//! decision, over the [`StackLimit`] trait instead of `prlimit64(2)`.

/// `RLIMIT_STACK`.
pub const RLIMIT_STACK: u32 = 3;

/// `RLIM_INFINITY`.
pub const RLIM_INFINITY: u64 = u64::MAX;

/// A `struct rlimit64`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RLimit {
    pub rlim_cur: u64,
    pub rlim_max: u64,
}

/// What the C gets from the kernel: the tracee's stack limit and PRoot's.
pub trait StackLimit {
    /// Read the `rlim64_t` at `address` in the tracee (`peek_uint64`).
    fn peek_uint64(&mut self, address: u64) -> Result<u64, i32>;

    /// Read a word at `address` in the tracee (`peek_word`).
    fn peek_word(&mut self, address: u64) -> Result<u64, i32>;

    /// Whether the tracee is 32-bit on a 64-bit kernel.
    fn is_32on64_mode(&self) -> bool;

    /// `prlimit64(0, RLIMIT_STACK, new, old)`: with `new_limit` set, sets
    /// PRoot's limit; with it unset, reads it into `old`.  -errno on error.
    fn prlimit64(&mut self, new_limit: Option<RLimit>, old: Option<&mut RLimit>)
        -> Result<(), i32>;

    /// A `VERBOSE(tracee, 1, ...)` notice.
    fn verbose(&self, message: &str);
}

/// The outcome of [`decide_stack_limit`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StackLimitDecision {
    /// Nothing to do (another resource, no address, already large enough).
    Keep,
    /// PRoot's soft limit should become the tracee's.
    Raise(u64),
    /// Reading the tracee's limit failed with -errno.
    TraceeError(i32),
}

/// The decision part of `translate_setrlimit_exit()`, once the resource and
/// the address are known: the tracee's new stack limit, then PRoot's.
pub fn decide_stack_limit(
    limits: &mut dyn StackLimit,
    is_prlimit: bool,
    address: u64,
) -> StackLimitDecision {
    // Retrieve new tracee's stack limit.
    let tracee_stack_limit = if is_prlimit {
        // Not the prlimit usage we're looking for?
        if address == 0 {
            return StackLimitDecision::Keep;
        }
        match limits.peek_uint64(address) {
            Ok(limit) => limit,
            Err(errno) => return StackLimitDecision::TraceeError(errno),
        }
    } else {
        match limits.peek_word(address) {
            Ok(mut limit) => {
                // Convert this special value from 32-bit to 64-bit, if needed.
                if limits.is_32on64_mode() && limit == u32::MAX as u64 {
                    limit = RLIM_INFINITY;
                }
                limit
            }
            Err(errno) => return StackLimitDecision::TraceeError(errno),
        }
    };

    // Get current PRoot's stack limit.
    let mut proot_stack = RLimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    if limits.prlimit64(None, Some(&mut proot_stack)).is_err() {
        limits.verbose("can't get stack limit.");
        return StackLimitDecision::Keep; // Not fatal.
    }

    // No need to increase current PRoot's stack limit?
    if proot_stack.rlim_cur >= tracee_stack_limit {
        return StackLimitDecision::Keep;
    }

    proot_stack.rlim_cur = tracee_stack_limit;

    // Increase current PRoot's stack limit.
    if limits.prlimit64(Some(proot_stack), None).is_err() {
        limits.verbose("can't set stack limit.");
    }
    StackLimitDecision::Raise(tracee_stack_limit)
}

/// Port of `translate_setrlimit_exit()`: set PRoot's stack soft limit to the
/// tracee's one if this latter is greater.
///
/// `resource` and `address` are the C's `peek_reg(tracee, ORIGINAL, sysarg)`
/// and `peek_reg(tracee, ORIGINAL, sysarg + 1)`, already read by the caller.
/// Returns -errno on error, otherwise 0 (the C always returns 0 on failure
/// of PRoot's own limits: it is not fatal).
pub fn translate_setrlimit_exit(
    limits: &mut dyn StackLimit,
    is_prlimit: bool,
    resource: u64,
    address: u64,
) -> i32 {
    // Not the resource we're looking for?
    if resource != RLIMIT_STACK as u64 {
        return 0;
    }

    match decide_stack_limit(limits, is_prlimit, address) {
        StackLimitDecision::Keep => 0,
        StackLimitDecision::Raise(_) => 0,
        StackLimitDecision::TraceeError(errno) => errno,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct FakeLimits {
        word: u64,
        uint64: u64,
        is_32on64: bool,
        proot_stack: Option<RLimit>,
        set_stack: Option<RLimit>,
    }

    impl StackLimit for FakeLimits {
        fn peek_uint64(&mut self, _address: u64) -> Result<u64, i32> {
            Ok(self.uint64)
        }

        fn peek_word(&mut self, _address: u64) -> Result<u64, i32> {
            Ok(self.word)
        }

        fn is_32on64_mode(&self) -> bool {
            self.is_32on64
        }

        fn prlimit64(
            &mut self,
            new_limit: Option<RLimit>,
            old: Option<&mut RLimit>,
        ) -> Result<(), i32> {
            if let Some(new_limit) = new_limit {
                self.set_stack = Some(new_limit);
            }
            if let Some(old) = old {
                *old = self.proot_stack.ok_or(-1)?;
            }
            Ok(())
        }

        fn verbose(&self, _message: &str) {}
    }

    #[test]
    fn another_resource_is_ignored() {
        let mut limits = FakeLimits::default();
        assert_eq!(translate_setrlimit_exit(&mut limits, false, 4, 100), 0);
        assert_eq!(limits.set_stack, None);
    }

    #[test]
    fn raises_proot_limit_to_the_tracee_one() {
        let mut limits = FakeLimits {
            word: 8 * 1024 * 1024,
            proot_stack: Some(RLimit {
                rlim_cur: 1024 * 1024,
                rlim_max: RLIM_INFINITY,
            }),
            ..FakeLimits::default()
        };
        assert_eq!(translate_setrlimit_exit(&mut limits, false, 3, 100), 0);
        assert_eq!(
            limits.set_stack,
            Some(RLimit {
                rlim_cur: 8 * 1024 * 1024,
                rlim_max: RLIM_INFINITY,
            })
        );
    }

    #[test]
    fn keeps_a_larger_proot_limit() {
        let mut limits = FakeLimits {
            word: 1024,
            proot_stack: Some(RLimit {
                rlim_cur: 4096,
                rlim_max: RLIM_INFINITY,
            }),
            ..FakeLimits::default()
        };
        assert_eq!(translate_setrlimit_exit(&mut limits, false, 3, 100), 0);
        assert_eq!(limits.set_stack, None);
    }

    #[test]
    fn prlimit_reads_a_uint64_and_needs_an_address() {
        let mut limits = FakeLimits {
            uint64: 2048,
            proot_stack: Some(RLimit {
                rlim_cur: 1024,
                rlim_max: 2048,
            }),
            ..FakeLimits::default()
        };
        assert_eq!(translate_setrlimit_exit(&mut limits, true, 3, 0), 0);
        assert_eq!(limits.set_stack, None);
        assert_eq!(translate_setrlimit_exit(&mut limits, true, 3, 0x1000), 0);
        assert_eq!(
            limits.set_stack,
            Some(RLimit {
                rlim_cur: 2048,
                rlim_max: 2048,
            })
        );
    }

    #[test]
    fn a_missing_proot_limit_is_not_fatal() {
        let mut limits = FakeLimits {
            word: 4096,
            proot_stack: None,
            ..FakeLimits::default()
        };
        assert_eq!(translate_setrlimit_exit(&mut limits, false, 3, 100), 0);
        assert_eq!(limits.set_stack, None);
    }

    #[test]
    fn a_32on64_infinite_limit_is_widened() {
        let mut limits = FakeLimits {
            word: u32::MAX as u64,
            is_32on64: true,
            proot_stack: Some(RLimit {
                rlim_cur: 1024,
                rlim_max: RLIM_INFINITY,
            }),
            ..FakeLimits::default()
        };
        assert_eq!(translate_setrlimit_exit(&mut limits, false, 3, 100), 0);
        assert_eq!(
            limits.set_stack,
            Some(RLimit {
                rlim_cur: RLIM_INFINITY,
                rlim_max: RLIM_INFINITY,
            })
        );
    }
}
