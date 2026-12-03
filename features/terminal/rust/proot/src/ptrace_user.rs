//! i386 user-area offsets used by the 32-bit-on-64-bit ptrace requests.

#![allow(dead_code)]

use std::os::raw::c_int;

pub const USER32_NB_REGS: usize = 17;
pub const USER32_REGS_OFFSET: usize = 0;
pub const USER32_REGS_SIZE: usize = USER32_NB_REGS * 4;
pub const USER32_FPVALID_OFFSET: usize = USER32_REGS_OFFSET + USER32_REGS_SIZE;

#[cfg(target_arch = "x86_64")]
const USER32_REGS_INDEX: [usize; USER32_NB_REGS] = [
    5, 11, 12, 13, 14, 4, 10, 23, 24, 25, 26, 15, 16, 17, 18, 19, 20,
];

#[cfg(not(target_arch = "x86_64"))]
const USER32_REGS_INDEX: [usize; USER32_NB_REGS] = [0; USER32_NB_REGS];

fn convert_user_regs_index(index: usize) -> usize {
    USER32_REGS_INDEX[index]
}

/// Convert an i386 user-area byte offset to the 64-bit request layout.
/// Returns `usize::MAX` for the parts PRoot cannot translate.
pub fn convert_user_offset(offset: usize) -> usize {
    if offset < USER32_REGS_OFFSET + USER32_REGS_SIZE {
        if offset % 4 != 0 {
            return usize::MAX;
        }
        return convert_user_regs_index(offset / 4) * 8;
    }
    let _ = c_int::default();
    usize::MAX
}
