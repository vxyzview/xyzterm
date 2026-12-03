//! Port of `syscall/rlimit.c`: keep PRoot's stack soft limit at least as
//! large as the tracee's one.

#![allow(dead_code, non_snake_case)]

use std::os::raw::c_int;

use crate::abi::is_32on64_mode;
use crate::compat::Word;
use crate::mem::{errno, peek_word, read_data};
use crate::note;
use crate::reg::{peek_reg, RegVersion};
use crate::tracee::Tracee;

/// `translate_setrlimit_exit()`.
pub fn translate_setrlimit_exit(tracee: &Tracee, is_prlimit: bool) -> c_int {
    let sysarg = if is_prlimit {
        crate::reg::SYSARG_2
    } else {
        crate::reg::SYSARG_1
    };

    let resource = peek_reg(tracee, RegVersion::Original, sysarg);
    let address_reg = if is_prlimit {
        crate::reg::SYSARG_3
    } else {
        crate::reg::SYSARG_2
    };
    let address = peek_reg(tracee, RegVersion::Original, address_reg);

    if resource != libc::RLIMIT_STACK as Word {
        return 0;
    }

    let tracee_stack_limit: u64;
    if is_prlimit {
        if address == 0 {
            return 0;
        }
        let mut value: u64 = 0;
        let status = read_data(tracee, &mut value as *mut u64 as *mut u8, address, 8);
        if status < 0 {
            return status;
        }
        if errno() != 0 {
            return -errno();
        }
        tracee_stack_limit = value;
    } else {
        let mut value = peek_word(tracee, address) as u32 as u64;
        if is_32on64_mode(tracee) && value == u32::MAX as u64 {
            value = libc::RLIM_INFINITY as u64;
        }
        if errno() != 0 {
            return -errno();
        }
        tracee_stack_limit = value;
    }

    let mut proot_stack = libc::rlimit64 { rlim_cur: 0, rlim_max: 0 };
    let status = unsafe {
        libc::prlimit64(0, libc::RLIMIT_STACK, std::ptr::null(), &mut proot_stack)
    };
    if status < 0 {
        note::verbose(tracee, 1, "can't get stack limit.");
        return 0;
    }

    if proot_stack.rlim_cur >= tracee_stack_limit {
        return 0;
    }

    proot_stack.rlim_cur = tracee_stack_limit;
    let status = unsafe {
        libc::prlimit64(0, libc::RLIMIT_STACK, &proot_stack, std::ptr::null_mut())
    };
    if status < 0 {
        note::verbose(tracee, 1, "can't set stack limit.");
    }
    0
}
