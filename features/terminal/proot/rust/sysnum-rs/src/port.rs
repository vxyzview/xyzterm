//! The Rust port of `syscall/sysnum.c`: safe Rust; `lib.rs` exports each function under its C name.
//!
//! Replace each `unimplemented!` with the port of the C function. C has no error channel:
//! return what the C code returns, and never panic (a panic aborts at the C boundary).

#![forbid(unsafe_code)]

use crate::sysnum;
use crate::tables;

/// Port of `word_t detranslate_sysnum(Abi abi, Sysnum sysnum)` (`syscall/sysnum.c:104`).
pub fn detranslate_sysnum(abi: std::ffi::c_int, sysnum: std::ffi::c_int) -> std::ffi::c_ulong {
    // SYSCALL_AVOIDER from arch.h: -1 on AArch64 ("Syscall -2 appears to cause
    // some odd side effects, use -1"), 222 (tuxcall) on ARM EABI, -2 elsewhere.
    #[cfg(target_arch = "aarch64")]
    const SYSCALL_AVOIDER: std::ffi::c_ulong = std::ffi::c_ulong::MAX;
    #[cfg(target_arch = "arm")]
    const SYSCALL_AVOIDER: std::ffi::c_ulong = 222;
    #[cfg(not(any(target_arch = "aarch64", target_arch = "arm")))]
    const SYSCALL_AVOIDER: std::ffi::c_ulong = -2i64 as std::ffi::c_ulong;
    const ABI_DEFAULT: std::ffi::c_int = 0;
    const ABI_2: std::ffi::c_int = 1;
    // PR_void is 0, the first entry of the Sysnum enum.
    const PR_VOID: std::ffi::c_int = 0;

    // Very special case.
    if sysnum == PR_VOID {
        return SYSCALL_AVOIDER;
    }

    // The tables are sparse in C: an architecture number they do not list
    // reads as PR_void (0), so a lookup for PR_void must not find one of
    // those holes. (sysnums-arm.h has [ 222 ] = PR_void.)

    // ABI_DEFAULT (0) and ABI_2 (1) name the tables of arch.h, see
    // `tables`. get_sysnums() asserts on any other abi; with NDEBUG it
    // leaves the table unset, so treat it as no table and answer
    // SYSCALL_AVOIDER.
    let found = match abi {
        ABI_DEFAULT => find_in(tables::default_abi(), sysnum),
        ABI_2 => find_in(tables::abi2(), sysnum),
        _ => None,
    };

    match found {
        Some(arch_number) => std::ffi::c_ulong::from(arch_number),
        None => SYSCALL_AVOIDER,
    }
}

fn find_in(table: &[(u16, u16)], sysnum: std::ffi::c_int) -> Option<u16> {
    table
        .iter()
        .find_map(|&(arch, e)| (std::ffi::c_int::from(e) == sysnum).then_some(arch))
}

/// Port of `stringify_sysnum()` (`syscall/sysnum.c:146`): the human readable
/// name of `sysnum`: `"void"` for PR_void, the bare name otherwise (the C
/// returns `""` past the last one, which the enum cannot represent).
pub fn stringify_sysnum(sysnum: sysnum::Sysnum) -> &'static str {
    if sysnum == sysnum::Sysnum::void {
        return "void";
    }
    sysnum.name()
}

/// Whether the architecture of `abi` has a number for `sysnum`: the C's
/// `detranslate_sysnum` finds it in the table.
pub fn has_arch_sysnum(abi: std::ffi::c_int, sysnum: sysnum::Sysnum) -> bool {
    detranslate_sysnum(abi, sysnum as std::ffi::c_int) != std::ffi::c_ulong::MAX
}

/// Port of `translate_sysnum()` (`syscall/sysnum.c:82`): the neutral
/// `Sysnum` of the architecture number `sysnum` for `abi`, or `PR_void`.
///
/// The C table is dense, indexed by architecture number, and zero (PR_void)
/// where a number has no entry; here only the entries are kept, so a missing
/// number is PR_void. The C checks `index > length` (so the last index reads
/// past the table); here it is a missing number.
pub fn translate_sysnum(abi: std::ffi::c_int, sysnum: std::ffi::c_ulong) -> sysnum::Sysnum {
    const ABI_DEFAULT: std::ffi::c_int = 0;
    const ABI_2: std::ffi::c_int = 1;

    // get_sysnums() asserts on any other abi; with NDEBUG it leaves the table
    // unset, so treat it as no table.
    let table: &[(u16, u16)] = match abi {
        ABI_DEFAULT => tables::default_abi(),
        ABI_2 => tables::abi2(),
        _ => return sysnum::Sysnum::void,
    };
    let Ok(arch) = u16::try_from(sysnum) else {
        return sysnum::Sysnum::void;
    };
    match table.iter().find(|&&(number, _)| number == arch) {
        Some(&(_, neutral)) => {
            sysnum::Sysnum::from_number(i32::from(neutral)).unwrap_or(sysnum::Sysnum::void)
        }
        None => sysnum::Sysnum::void,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The PR_<name> index of a sysnums.list entry (see `tables`).
    fn pr(name: &str) -> std::ffi::c_int {
        // The neutral syscall list the port is generated from; it lived in
        // the C tree until that was removed.
        let list =
            std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/sysnums.list")).unwrap();
        let names: Vec<&str> = list
            .lines()
            .filter_map(|line| line.strip_prefix("SYSNUM("))
            .map(|rest| rest.trim_end_matches(')'))
            .collect();
        assert_eq!(names[0], "ARM_BASE");
        // PR_void is 0, then each SYSNUM(...) line follows in order.
        1 + names.iter().position(|&n| n == name).unwrap() as std::ffi::c_int
    }

    #[test]
    fn translate_is_detranslate_back() {
        // Every neutral syscall of a table is the number detranslate gives
        // it, except where an earlier arch number shares it (the C tables
        // have such duplicates, and detranslate returns the first).
        for (abi, table) in [(0, tables::default_abi()), (1, tables::abi2())] {
            if table.is_empty() {
                continue;
            }
            for &(arch, neutral) in table {
                // PR_void is answered by SYSCALL_AVOIDER, see below.
                if neutral == 0 {
                    continue;
                }
                let sysnum = sysnum::Sysnum::from_number(std::ffi::c_int::from(neutral)).unwrap();
                let back = detranslate_sysnum(abi, std::ffi::c_int::from(neutral));
                let first = find_in(table, std::ffi::c_int::from(neutral)).unwrap();
                assert_eq!(back, u64::from(first), "abi {abi}");
                assert_eq!(translate_sysnum(abi, u64::from(arch)), sysnum, "abi {abi}");
            }
        }
        assert_eq!(translate_sysnum(0, 9999), sysnum::Sysnum::void);
    }

    #[test]
    fn the_sysnum_enum_matches_the_list() {
        // The neutral syscall list the port is generated from; it lived in
        // the C tree until that was removed.
        let list =
            std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/sysnums.list")).unwrap();
        let names: Vec<&str> = list
            .lines()
            .filter_map(|line| line.strip_prefix("SYSNUM("))
            .map(|rest| rest.trim_end_matches(')'))
            .collect();
        assert_eq!(sysnum::ALL.len(), names.len() + 1);
        for (number, name) in names.iter().enumerate() {
            let sysnum = sysnum::ALL[number + 1];
            assert_eq!(sysnum.c_name(), format!("PR_{name}"), "{name}");
            assert_eq!(sysnum as usize, number + 1);
        }
        assert_eq!(sysnum::Sysnum::void.c_name(), "PR_void");
    }

    #[test]
    fn stringify_names_the_sysnum() {
        assert_eq!(stringify_sysnum(sysnum::Sysnum::void), "void");
        let open_the_file = sysnum::Sysnum::from_number(pr("openat")).unwrap();
        assert_eq!(stringify_sysnum(open_the_file), "openat");
        assert_eq!(stringify_sysnum(sysnum::Sysnum::r#break), "break");
    }

    /// The architecture number of `name` in `table`, if it has one.
    fn arch_number(table: &[(u16, u16)], name: &str) -> Option<u16> {
        let neutral = u16::try_from(pr(name)).unwrap();
        table
            .iter()
            .find(|&&(_, entry)| entry == neutral)
            .map(|&(arch, _)| arch)
    }

    #[test]
    fn detranslate_finds_the_default_abi_number() {
        let table = tables::default_abi();
        if table.is_empty() {
            return;
        }
        let openat = arch_number(table, "openat").unwrap();
        assert_eq!(detranslate_sysnum(0, pr("openat")), u64::from(openat));
        let read = arch_number(table, "read").unwrap();
        assert_eq!(detranslate_sysnum(0, pr("read")), u64::from(read));
        let execve = arch_number(table, "execve").unwrap();
        assert_eq!(detranslate_sysnum(0, pr("execve")), u64::from(execve));
    }

    #[test]
    fn the_arm64_reference_numbers() {
        // The arm64 table is the one the oracle cases were recorded with,
        // whatever the host: its numbers are the kernel's.
        assert_eq!(arch_number(&tables::SYSNUMS_ARM64, "openat"), Some(56));
        assert_eq!(arch_number(&tables::SYSNUMS_ARM64, "read"), Some(63));
        assert_eq!(arch_number(&tables::SYSNUMS_ARM64, "execve"), Some(221));
        assert_eq!(arch_number(&tables::SYSNUMS_ARM, "openat"), Some(322));
        assert_eq!(arch_number(&tables::SYSNUMS_ARM, "read"), Some(3));
        assert_eq!(arch_number(&tables::SYSNUMS_ARM, "execve"), Some(11));
        assert_eq!(arch_number(&tables::SYSNUMS_X86_64, "openat"), Some(257));
        assert_eq!(arch_number(&tables::SYSNUMS_I386, "openat"), Some(295));
    }

    #[test]
    fn detranslate_answers_the_avoiders() {
        assert_eq!(detranslate_sysnum(0, 0), std::ffi::c_ulong::MAX);
        assert_eq!(detranslate_sysnum(1, 0), std::ffi::c_ulong::MAX);
        // Not in the tables of this host (getpmsg is an i386 one).
        if arch_number(tables::default_abi(), "getpmsg").is_none()
            && arch_number(tables::abi2(), "getpmsg").is_none()
        {
            assert_eq!(detranslate_sysnum(0, pr("getpmsg")), std::ffi::c_ulong::MAX);
        }
    }

    #[test]
    fn an_unknown_abi_has_no_table() {
        assert_eq!(detranslate_sysnum(7, pr("openat")), std::ffi::c_ulong::MAX);
    }
}
