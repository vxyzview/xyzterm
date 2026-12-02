//! Translation between the architecture syscall numbers and PRoot's neutral
//! syscall identifiers.

#![allow(dead_code)]

use crate::abi::{get_abi, Abi};
use crate::compat::*;
use crate::reg::{peek_reg, poke_reg, Reg, RegVersion};
pub use crate::sysnum_tables::PR_void;
use crate::sysnum_tables::{Sysnum, NAMES, SYSNUMS_ARM, SYSNUMS_ARM64};
use crate::tracee::Tracee;

struct Sysnums {
    table: &'static [Sysnum],
    offset: Word,
}

fn get_sysnums(abi: Abi) -> Sysnums {
    #[cfg(target_arch = "aarch64")]
    {
        return match abi {
            Abi::Default => Sysnums {
                table: &SYSNUMS_ARM64,
                offset: 0,
            },
            Abi::Abi2 => Sysnums {
                table: &SYSNUMS_ARM,
                offset: 0,
            },
            Abi::Abi3 => Sysnums {
                table: &SYSNUMS_ARM64,
                offset: 0,
            },
        };
    }
    #[cfg(not(target_arch = "aarch64"))]
    {
        let _ = abi;
        Sysnums {
            table: &SYSNUMS_ARM,
            offset: 0,
        }
    }
}

/// The neutral value of `sysnum` for `abi`.
pub fn translate_sysnum(abi: Abi, sysnum: Word) -> Sysnum {
    let sysnums = get_sysnums(abi);
    if sysnum < sysnums.offset {
        return PR_void;
    }
    let index = sysnum - sysnums.offset;
    if index >= sysnums.table.len() as Word {
        return PR_void;
    }
    sysnums.table[index as usize]
}

/// The architecture value of `sysnum` for `abi`.
pub fn detranslate_sysnum(abi: Abi, sysnum: Sysnum) -> Word {
    if sysnum == PR_void {
        return SYSCALL_AVOIDER;
    }
    let sysnums = get_sysnums(abi);
    for (i, entry) in sysnums.table.iter().enumerate() {
        if *entry == sysnum {
            return i as Word + sysnums.offset;
        }
    }
    SYSCALL_AVOIDER
}

/// The neutral value of the tracee's current syscall number.
pub fn get_sysnum(tracee: &Tracee, version: RegVersion) -> Sysnum {
    translate_sysnum(get_abi(tracee), peek_reg(tracee, version, Reg::SysargNum))
}

/// Overwrite the tracee's current syscall number with a neutral value.
pub fn set_sysnum(tracee: &mut Tracee, sysnum: Sysnum) {
    let value = detranslate_sysnum(get_abi(tracee), sysnum);
    poke_reg(tracee, Reg::SysargNum, value);
}

/// Human readable name of a neutral syscall number.
pub fn stringify_sysnum(sysnum: Sysnum) -> &'static str {
    if sysnum == PR_void {
        return "void";
    }
    let index = sysnum as usize;
    if index >= NAMES.len() + 1 {
        return "";
    }
    NAMES[index - 1]
}

#[cfg(test)]
mod tests {
    use super::*;
    #[allow(unused_imports)]
    use crate::sysnum_tables::*;
    use crate::talloc;
    use crate::tracee::Tracee;

    #[test]
    fn arm64_numbers_round_trip_through_the_table() {
        #[cfg(target_arch = "aarch64")]
        {
            // read(63) and write(64) on arm64.
            assert_eq!(translate_sysnum(Abi::Default, 63), PR_read);
            assert_eq!(translate_sysnum(Abi::Default, 64), PR_write);
            assert_eq!(detranslate_sysnum(Abi::Default, PR_read), 63);
            assert_eq!(detranslate_sysnum(Abi::Default, PR_write), 64);
            // execve(221), openat(56).
            assert_eq!(detranslate_sysnum(Abi::Default, PR_execve), 221);
            assert_eq!(detranslate_sysnum(Abi::Default, PR_openat), 56);
            // ARM EABI table for the 32-bit ABI.
            assert_eq!(translate_sysnum(Abi::Abi2, 5), PR_open);
            assert_eq!(detranslate_sysnum(Abi::Abi2, PR_open), 5);
        }
    }

    #[test]
    fn unknown_numbers_are_void_and_void_is_the_avoider() {
        assert_eq!(translate_sysnum(Abi::Abi2, 4000), PR_void);
        assert_eq!(detranslate_sysnum(Abi::Abi2, PR_void), SYSCALL_AVOIDER);
        assert_eq!(stringify_sysnum(PR_void), "void");
        assert_eq!(stringify_sysnum(PR_read), "read");
    }

    #[test]
    fn set_sysnum_writes_the_architecture_number() {
        #[cfg(target_arch = "aarch64")]
        {
            let t = Tracee::allocate(std::ptr::null_mut());
            unsafe {
                set_sysnum(&mut *t, PR_openat);
                assert_eq!(peek_reg(&*t, RegVersion::Current, Reg::SysargNum), 56);
                assert_eq!(get_sysnum(&*t, RegVersion::Current), PR_openat);
            }
            talloc::talloc_free(t.cast());
        }
    }
}
