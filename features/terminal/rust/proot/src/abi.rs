//! ABI selection: is this tracee a 32-bit process on a 64-bit kernel, and
//! which syscall table applies to it?

#![allow(dead_code)]

use crate::compat::*;
use crate::tracee::{RegVersion, Tracee};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Abi {
    Default = 0,
    /// x86_32 on x86_64, ARM EABI on AArch64.
    Abi2,
    /// x32 on x86_64.
    Abi3,
}

/// The registers of the `version` bank hold an AArch32 process, reported by
/// the kernel in the shorter ARM EABI layout.
#[cfg(target_arch = "aarch64")]
pub fn is_aarch32_regs(tracee: &Tracee, version: RegVersion) -> bool {
    (tracee._regs[version as usize].pstate & PSR_MODE32_BIT) != 0
}

#[cfg(target_arch = "arm")]
pub fn is_aarch32_regs(_tracee: &Tracee, _version: RegVersion) -> bool {
    true
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
pub fn is_aarch32_regs(_tracee: &Tracee, _version: RegVersion) -> bool {
    false
}

/// Return true if `tracee` is a 32-bit process running on a 64-bit kernel.
pub fn is_32on64_mode(tracee: &Tracee) -> bool {
    is_aarch32_regs(tracee, RegVersion::Current)
}

/// The ABI currently used by `tracee`. A change (by execve typically) only
/// takes effect once the syscall has fully returned, hence `ORIGINAL`.
pub fn get_abi(tracee: &Tracee) -> Abi {
    #[cfg(target_arch = "aarch64")]
    {
        if tracee.is_aarch32 {
            return Abi::Abi2;
        }
        return Abi::Default;
    }
    #[cfg(not(target_arch = "aarch64"))]
    {
        let _ = tracee;
        Abi::Default
    }
}

pub fn sizeof_word(tracee: &Tracee) -> usize {
    if is_32on64_mode(tracee) {
        std::mem::size_of::<Word>() / 2
    } else {
        std::mem::size_of::<Word>()
    }
}

#[cfg(target_arch = "aarch64")]
const OFFSETOF_STAT_UID_32: i64 = 24;
#[cfg(target_arch = "aarch64")]
const OFFSETOF_STAT_GID_32: i64 = 28;
#[cfg(not(target_arch = "aarch64"))]
const OFFSETOF_STAT_UID_32: i64 = 0;
#[cfg(not(target_arch = "aarch64"))]
const OFFSETOF_STAT_GID_32: i64 = 0;

#[cfg(target_arch = "aarch64")]
pub fn offsetof_stat_uid(tracee: &Tracee) -> i64 {
    if is_32on64_mode(tracee) {
        OFFSETOF_STAT_UID_32
    } else {
        #[cfg(target_os = "android")]
        {
            24
        }
        #[cfg(not(target_os = "android"))]
        {
            // `struct stat` on linux/arm64: st_uid follows st_rdev.
            { std::mem::offset_of!(libc::stat64, st_uid) as i64 }
        }
    }
}

#[cfg(target_arch = "aarch64")]
pub fn offsetof_stat_gid(tracee: &Tracee) -> i64 {
    if is_32on64_mode(tracee) {
        OFFSETOF_STAT_GID_32
    } else {
        #[cfg(target_os = "android")]
        {
            28
        }
        #[cfg(not(target_os = "android"))]
        {
            { std::mem::offset_of!(libc::stat64, st_gid) as i64 }
        }
    }
}

#[cfg(not(target_arch = "aarch64"))]
pub fn offsetof_stat_uid(_tracee: &Tracee) -> i64 {
    0
}

#[cfg(not(target_arch = "aarch64"))]
pub fn offsetof_stat_gid(_tracee: &Tracee) -> i64 {
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::talloc;
    use crate::tracee::Tracee;

    fn dummy() -> *mut Tracee {
        Tracee::allocate(std::ptr::null_mut())
    }

    #[test]
    fn aarch64_bank_is_64bit_unless_marked() {
        #[cfg(target_arch = "aarch64")]
        {
            let t = dummy();
            unsafe {
                (*t)._regs[RegVersion::Current as usize].pstate = 0;
                assert!(!is_32on64_mode(&*t));
                assert_eq!(sizeof_word(&*t), 8);

                (*t)._regs[RegVersion::Current as usize].pstate = PSR_MODE32_BIT;
                assert!(is_32on64_mode(&*t));
                assert_eq!(sizeof_word(&*t), 4);
            }
            assert_eq!(talloc::talloc_free(t.cast()), 0);
        }
    }

    #[test]
    fn abi_follows_the_flag_not_the_registers() {
        #[cfg(target_arch = "aarch64")]
        {
            let t = dummy();
            unsafe {
                (*t).is_aarch32 = true;
                assert!(matches!(get_abi(&*t), Abi::Abi2));
                (*t).is_aarch32 = false;
                assert!(matches!(get_abi(&*t), Abi::Default));
            }
            talloc::talloc_free(t.cast());
        }
    }
}
