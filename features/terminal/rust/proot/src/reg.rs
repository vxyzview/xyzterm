//! Access to the tracee's general purpose registers, cached between stops.

#![allow(dead_code)]

use std::os::raw::{c_int, c_void};

use crate::abi::*;
use crate::compat::*;
pub use crate::tracee::RegVersion;
use crate::tracee::{Tracee, UserRegs};

/// Which register a syscall argument maps to.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Reg {
    SysargNum = 0,
    Sysarg1,
    Sysarg2,
    Sysarg3,
    Sysarg4,
    Sysarg5,
    Sysarg6,
    SysargResult,
    StackPointer,
    InstrPointer,
    RtldFini,
    StateFlags,
    Userarg1,
}

pub const SYSARG_1: Reg = Reg::Sysarg1;
pub const SYSARG_2: Reg = Reg::Sysarg2;
pub const SYSARG_3: Reg = Reg::Sysarg3;
pub const SYSARG_4: Reg = Reg::Sysarg4;
pub const SYSARG_5: Reg = Reg::Sysarg5;
pub const SYSARG_6: Reg = Reg::Sysarg6;
pub const SYSARG_NUM: Reg = Reg::SysargNum;
pub const SYSARG_RESULT: Reg = Reg::SysargResult;
pub const STACK_POINTER: Reg = Reg::StackPointer;
pub const INSTR_POINTER: Reg = Reg::InstrPointer;
pub const USERARG_1: Reg = Reg::Userarg1;

// ---------------------------------------------------------------------------
// AArch64: AArch64 layout, or the ARM EABI layout for a 32-bit process
// ---------------------------------------------------------------------------

#[cfg(target_arch = "aarch64")]
mod layout {
    use super::*;
    use std::os::raw::c_uint;

    #[derive(Clone, Copy)]
    pub enum Slot {
        X(usize),
        Sp,
        Pc,
        Word32(usize),
    }

    pub fn slot(reg: Reg, aarch32: bool) -> Slot {
        if aarch32 {
            // The kernel reports an AArch32 process with the shorter ARM
            // EABI layout: 32-bit words in the low halves of the bank.
            return Slot::Word32(match reg {
                Reg::SysargNum => 7,
                Reg::Sysarg1 | Reg::SysargResult | Reg::Userarg1 => 0,
                Reg::Sysarg2 => 1,
                Reg::Sysarg3 => 2,
                Reg::Sysarg4 => 3,
                Reg::Sysarg5 => 4,
                Reg::Sysarg6 => 5,
                Reg::StackPointer => 13,
                Reg::InstrPointer => 15,
                Reg::RtldFini | Reg::StateFlags => 0,
            });
        }
        match reg {
            Reg::SysargNum => Slot::X(8),
            Reg::Sysarg1 | Reg::SysargResult | Reg::Userarg1 => Slot::X(0),
            Reg::Sysarg2 => Slot::X(1),
            Reg::Sysarg3 => Slot::X(2),
            Reg::Sysarg4 => Slot::X(3),
            Reg::Sysarg5 => Slot::X(4),
            Reg::Sysarg6 => Slot::X(5),
            Reg::StackPointer => Slot::Sp,
            Reg::InstrPointer => Slot::Pc,
            // Never used on this architecture, mirrors the C tables.
            Reg::RtldFini | Reg::StateFlags => Slot::X(0),
        }
    }

    pub unsafe fn read(bank: *const UserRegs, reg: Reg, aarch32: bool) -> Word {
        match slot(reg, aarch32) {
            Slot::X(index) => (*bank).regs[index],
            Slot::Sp => (*bank).sp,
            Slot::Pc => (*bank).pc,
            Slot::Word32(index) => (*(bank as *const u32).add(index)) as Word,
        }
    }

    pub unsafe fn write(bank: *mut UserRegs, reg: Reg, aarch32: bool, value: Word) {
        match slot(reg, aarch32) {
            Slot::X(index) => (*bank).regs[index] = value,
            Slot::Sp => (*bank).sp = value,
            Slot::Pc => (*bank).pc = value,
            Slot::Word32(index) => *(bank as *mut u32).add(index) = value as c_uint,
        }
    }

    /// `reg_offset[SYSARG_RESULT] != reg_offset[sysarg]`: on ARM the result
    /// register is SYSARG_1, so it must not be restored from the entry bank.
    pub fn restorable(reg: Reg) -> bool {
        !matches!(
            reg,
            Reg::Sysarg1 | Reg::SysargResult | Reg::Userarg1
        )
    }
}

#[cfg(target_arch = "aarch64")]
unsafe fn read_bank(bank: *const UserRegs, reg: Reg, aarch32: bool) -> Word {
    layout::read(bank, reg, aarch32)
}

#[cfg(target_arch = "aarch64")]
unsafe fn write_bank(bank: *mut UserRegs, reg: Reg, aarch32: bool, value: Word) {
    layout::write(bank, reg, aarch32, value)
}

// ---------------------------------------------------------------------------
// ARM EABI
// ---------------------------------------------------------------------------

#[cfg(target_arch = "arm")]
mod layout {
    use super::*;

    pub fn index(reg: Reg) -> usize {
        match reg {
            Reg::SysargNum => 7,
            Reg::Sysarg1 | Reg::SysargResult | Reg::Userarg1 => 0,
            Reg::Sysarg2 => 1,
            Reg::Sysarg3 => 2,
            Reg::Sysarg4 => 3,
            Reg::Sysarg5 => 4,
            Reg::Sysarg6 => 5,
            Reg::StackPointer => 13,
            Reg::InstrPointer => 15,
            Reg::RtldFini | Reg::StateFlags => 0,
        }
    }

    pub unsafe fn read(bank: *const UserRegs, reg: Reg) -> Word {
        (*bank).uregs[index(reg)] as Word
    }

    pub unsafe fn write(bank: *mut UserRegs, reg: Reg, value: Word) {
        (*bank).uregs[index(reg)] = value as u32;
    }

    pub fn restorable(reg: Reg) -> bool {
        !matches!(reg, Reg::Sysarg1 | Reg::SysargResult | Reg::Userarg1)
    }
}

#[cfg(target_arch = "arm")]
unsafe fn read_bank(bank: *const UserRegs, reg: Reg, _aarch32: bool) -> Word {
    layout::read(bank, reg)
}

#[cfg(target_arch = "arm")]
unsafe fn write_bank(bank: *mut UserRegs, reg: Reg, _aarch32: bool, value: Word) {
    layout::write(bank, reg, value)
}

// ---------------------------------------------------------------------------
// i386 / x86_64 System V layouts (`struct user_regs_struct`)
// ---------------------------------------------------------------------------

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
mod layout {
    use super::*;

    #[cfg(target_arch = "x86_64")]
    pub fn index(reg: Reg) -> usize {
        match reg {
            Reg::SysargNum => 15,
            Reg::Sysarg1 | Reg::Userarg1 => 14,
            Reg::Sysarg2 => 13,
            Reg::Sysarg3 => 12,
            Reg::Sysarg4 => 7,
            Reg::Sysarg5 => 9,
            Reg::Sysarg6 => 8,
            Reg::SysargResult => 10,
            Reg::StackPointer => 19,
            Reg::InstrPointer => 16,
            Reg::RtldFini => 12,
            Reg::StateFlags => 18,
        }
    }

    #[cfg(target_arch = "x86")]
    pub fn index(reg: Reg) -> usize {
        match reg {
            Reg::SysargNum => 11,
            Reg::Sysarg1 | Reg::Userarg1 => 0,
            Reg::Sysarg2 => 1,
            Reg::Sysarg3 => 2,
            Reg::Sysarg4 => 3,
            Reg::Sysarg5 => 4,
            Reg::Sysarg6 => 5,
            Reg::SysargResult => 6,
            Reg::StackPointer => 15,
            Reg::InstrPointer => 12,
            Reg::RtldFini => 2,
            Reg::StateFlags => 14,
        }
    }

    pub unsafe fn read(bank: *const UserRegs, reg: Reg) -> Word {
        (*bank).uregs[index(reg)] as Word
    }

    pub unsafe fn write(bank: *mut UserRegs, reg: Reg, value: Word) {
        (*bank).uregs[index(reg)] = value as u64;
    }

    pub fn restorable(_reg: Reg) -> bool {
        true
    }
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
unsafe fn read_bank(bank: *const UserRegs, reg: Reg, _aarch32: bool) -> Word {
    layout::read(bank, reg)
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
unsafe fn write_bank(bank: *mut UserRegs, reg: Reg, _aarch32: bool, value: Word) {
    layout::write(bank, reg, value)
}

// ---------------------------------------------------------------------------
// Cached register access
// ---------------------------------------------------------------------------

/// Return the cached value of `reg` in the `version` bank.
pub fn peek_reg(tracee: &Tracee, version: RegVersion, reg: Reg) -> Word {
    let bank = &tracee._regs[version as usize] as *const UserRegs;
    let aarch32 = is_aarch32_regs(tracee, version);
    let value = unsafe { read_bank(bank, reg, aarch32) };
    if aarch32 {
        value & 0xFFFF_FFFF
    } else {
        value
    }
}

/// Set the cached value of `reg` in the current bank.
pub fn poke_reg(tracee: &mut Tracee, reg: Reg, value: Word) {
    if peek_reg(tracee, RegVersion::Current, reg) == value {
        return;
    }
    let bank = &mut tracee._regs[RegVersion::Current as usize] as *mut UserRegs;
    let aarch32 = is_aarch32_regs(tracee, RegVersion::Current);
    unsafe { write_bank(bank, reg, aarch32, value) };
    tracee._regs_were_changed = true;
}

/// Save the current bank into `version`.
pub fn save_current_regs(tracee: &mut Tracee, version: RegVersion) {
    if version == RegVersion::Original {
        tracee._regs_were_changed = false;
    }
    tracee._regs[version as usize] = tracee._regs[RegVersion::Current as usize];
}

// ---------------------------------------------------------------------------
// Kernel round-trips
// ---------------------------------------------------------------------------

fn ptrace_setregset(pid: i32, note: i32, buf: *mut c_void, len: usize) -> c_int {
    let mut iov = libc::iovec {
        iov_base: buf,
        iov_len: len,
    };
    let status = unsafe {
        crate::compat::ptrace(
            PTRACE_SETREGSET as libc::c_uint,
            pid,
            note as *mut c_void,
            &mut iov as *mut libc::iovec as *mut c_void,
        )
    };
    status as c_int
}

/// Copy the tracee's registers into the cache. Returns -errno on error.
pub fn fetch_regs(tracee: &mut Tracee) -> c_int {
    #[cfg(target_arch = "aarch64")]
    {
        let size = std::mem::size_of::<UserRegs>();
        let bank = &mut tracee._regs[RegVersion::Current as usize] as *mut UserRegs;
        let mut iov = libc::iovec {
            iov_base: bank as *mut c_void,
            iov_len: size,
        };
        let status = unsafe {
            crate::compat::ptrace(
                PTRACE_GETREGSET as libc::c_uint,
                tracee.pid,
                NT_PRSTATUS as *mut c_void,
                &mut iov as *mut libc::iovec as *mut c_void,
            )
        };
        if (status as c_int) < 0 {
            return status as c_int;
        }
        // The kernel reports an AArch32 process in the shorter ARM EABI
        // layout: mark the bank so it is decoded with 32-bit registers.
        if iov.iov_len < size {
            unsafe { (*bank).pstate = PSR_MODE32_BIT };
        }
        0
    }
    #[cfg(not(target_arch = "aarch64"))]
    {
        let status = unsafe {
            crate::compat::ptrace(
                crate::compat::PTRACE_GETREGS as libc::c_uint,
                tracee.pid,
                0 as *mut c_void,
                &mut tracee._regs[RegVersion::Current as usize] as *mut UserRegs as *mut c_void,
            )
        };
        status as c_int
    }
}

fn ptrace_setregs(tracee: &mut Tracee) -> c_int {
    #[cfg(target_arch = "aarch64")]
    {
        let size = std::mem::size_of::<UserRegs>();
        let bank = &mut tracee._regs[RegVersion::Current as usize] as *mut UserRegs;
        ptrace_setregset(tracee.pid, NT_PRSTATUS, bank as *mut c_void, size)
    }
    #[cfg(not(target_arch = "aarch64"))]
    {
        let status = unsafe {
            crate::compat::ptrace(
                crate::compat::PTRACE_SETREGS as libc::c_uint,
                tracee.pid,
                0 as *mut c_void,
                &mut tracee._regs[RegVersion::Current as usize] as *mut UserRegs as *mut c_void,
            )
        };
        status as c_int
    }
}

/// Copy the cached registers back to the process, if necessary.
pub fn push_specific_regs(tracee: &mut Tracee, including_sysnum: bool) -> c_int {
    if !(tracee._regs_were_changed
        || (tracee.restore_original_regs && tracee.restore_original_regs_after_seccomp_event))
    {
        return 0;
    }

    if tracee.restore_original_regs {
        let mut restore_from = RegVersion::Original;
        if tracee.restore_original_regs_after_seccomp_event {
            restore_from = RegVersion::OriginalSeccompRewrite;
            tracee.restore_original_regs_after_seccomp_event = false;
        }

        // At the very end of a syscall only the result register may be
        // modified by PRoot; everything else gets the entry value back.
        let regs = [
            Reg::SysargNum,
            Reg::Sysarg1,
            Reg::Sysarg2,
            Reg::Sysarg3,
            Reg::Sysarg4,
            Reg::Sysarg5,
            Reg::Sysarg6,
            Reg::StackPointer,
        ];
        for reg in regs {
            if !layout::restorable(reg) {
                continue;
            }
            let value = peek_reg(tracee, restore_from, reg);
            let bank = &mut tracee._regs[RegVersion::Current as usize] as *mut UserRegs;
            let aarch32 = is_aarch32_regs(tracee, RegVersion::Current);
            unsafe { write_bank(bank, reg, aarch32, value) };
        }
    }

    // The syscall number is written through its own regset on Arm, so the
    // kernel actually sees the new number during this stop.
    if including_sysnum {
        let current = peek_reg(tracee, RegVersion::Current, Reg::SysargNum);
        let original = peek_reg(tracee, RegVersion::Original, Reg::SysargNum);
        if current != original {
            #[cfg(target_arch = "aarch64")]
            {
                let mut sysnum = current;
                let status = ptrace_setregset(
                    tracee.pid,
                    NT_ARM_SYSTEM_CALL,
                    &mut sysnum as *mut Word as *mut c_void,
                    std::mem::size_of::<Word>(),
                );
                if status < 0 {
                    return status;
                }
            }
            #[cfg(target_arch = "arm")]
            {
                let status = unsafe {
                    crate::compat::ptrace(
                        PTRACE_SET_SYSCALL as libc::c_uint,
                        tracee.pid,
                        0 as *mut c_void,
                        current as *mut c_void,
                    )
                };
                if (status as c_int) < 0 {
                    return status as c_int;
                }
            }
        }
    }

    ptrace_setregs(tracee)
}

/// `push_regs`.
pub fn push_regs(tracee: &mut Tracee) -> c_int {
    push_specific_regs(tracee, true)
}

/// Give a child its parent's pre-rewrite registers at its first stop, except
/// the result register and the stack pointer.
pub fn restore_child_regs_after_seccomp(child: &mut Tracee) {
    if !child.restore_regs_at_first_stop {
        return;
    }
    child.restore_regs_at_first_stop = false;

    if fetch_regs(child) < 0 {
        return;
    }

    let regs = [
        Reg::SysargNum,
        Reg::Sysarg1,
        Reg::Sysarg2,
        Reg::Sysarg3,
        Reg::Sysarg4,
        Reg::Sysarg5,
        Reg::Sysarg6,
    ];
    for reg in regs {
        if !layout::restorable(reg) {
            continue;
        }
        let value = peek_reg(child, RegVersion::OriginalSeccompRewrite, reg);
        poke_reg(child, reg, value);
    }
    let _ = push_specific_regs(child, false);
}

/// Print the current registers according to `verbose_level`.
pub fn print_current_regs(tracee: &Tracee, verbose_level: i32, message: &str) {
    if tracee.verbose < verbose_level {
        return;
    }
    let args: Vec<String> = [Reg::Sysarg1, Reg::Sysarg2, Reg::Sysarg3, Reg::Sysarg4, Reg::Sysarg5, Reg::Sysarg6]
        .iter()
        .map(|reg| format!("{:#x}", peek_reg(tracee, RegVersion::Current, *reg)))
        .collect();
    let text = format!(
        "vpid {}: {}: {}({}) = {:#x} [{:#x}, {:?}]",
        tracee.vpid,
        message,
        crate::sysnum::stringify_sysnum(crate::sysnum::get_sysnum(tracee, RegVersion::Current)),
        args.join(", "),
        peek_reg(tracee, RegVersion::Current, Reg::SysargResult),
        peek_reg(tracee, RegVersion::Current, Reg::StackPointer),
        crate::abi::get_abi(tracee) as i32,
    );
    crate::note::note(Some(tracee), crate::note::INFO, crate::note::Origin::Internal, &text);
}

/// Size of the syscall instruction for this stop, in bytes.
pub fn get_systrap_size(tracee: &Tracee) -> Word {
    #[cfg(not(any(target_arch = "arm", target_arch = "aarch64")))]
    let _ = tracee;
    #[cfg(target_arch = "arm")]
    {
        // Thumb mode uses a 2-byte syscall instruction.
        if tracee._regs[RegVersion::Current as usize].uregs[16] & PSR_T_BIT != 0 {
            return 2;
        }
    }
    #[cfg(target_arch = "aarch64")]
    {
        // Same for AArch32: CPSR bit 5, at byte 0x40 of the bank.
        unsafe {
            if is_32on64_mode(tracee)
                && (*((&tracee._regs[RegVersion::Current as usize] as *const UserRegs) as *const u8)
                    .add(0x40)
                    & 0x20)
                    != 0
            {
                return 2;
            }
        }
    }
    SYSTRAP_SIZE
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::talloc;

    fn dummy() -> *mut Tracee {
        Tracee::allocate(std::ptr::null_mut())
    }

    #[test]
    fn aarch64_registers_are_where_the_kernel_puts_them() {
        #[cfg(target_arch = "aarch64")]
        unsafe {
            let t = dummy();
            (*t)._regs[RegVersion::Current as usize].regs[8] = 56;
            (*t)._regs[RegVersion::Current as usize].regs[0] = 0x1234;
            (*t)._regs[RegVersion::Current as usize].sp = 0x7000;
            (*t)._regs[RegVersion::Current as usize].pc = 0x8000;

            assert_eq!(peek_reg(&*t, RegVersion::Current, Reg::SysargNum), 56);
            assert_eq!(peek_reg(&*t, RegVersion::Current, Reg::Sysarg1), 0x1234);
            assert_eq!(peek_reg(&*t, RegVersion::Current, Reg::SysargResult), 0x1234);
            assert_eq!(peek_reg(&*t, RegVersion::Current, Reg::StackPointer), 0x7000);
            assert_eq!(peek_reg(&*t, RegVersion::Current, Reg::InstrPointer), 0x8000);
            assert_eq!(get_systrap_size(&*t), 4);
            talloc::talloc_free(t.cast());
        }
    }

    #[test]
    fn aarch32_bank_uses_32bit_words() {
        #[cfg(target_arch = "aarch64")]
        unsafe {
            let t = dummy();
            let bank = &mut (*t)._regs[RegVersion::Current as usize] as *mut UserRegs;
            (*bank).pstate = PSR_MODE32_BIT;
            // Two 32-bit registers packed in the low half of one word.
            *(bank as *mut u32) = 0x1111_1111;
            *(bank as *mut u32).add(1) = 0x2222_2222;
            (*bank).regs[3] = 0x3333_3333;

            assert_eq!(peek_reg(&*t, RegVersion::Current, Reg::Sysarg1), 0x1111_1111);
            assert_eq!(peek_reg(&*t, RegVersion::Current, Reg::Sysarg2), 0x2222_2222);

            poke_reg(&mut *t, Reg::Sysarg3, 0x4444_4444);
            // Sysarg3 is word 2, still inside regs[1].
            assert_eq!(*(bank as *mut u32).add(2), 0x4444_4444);
            // Word 2 lives in the low half of regs[1].
            assert_eq!((*bank).regs[1] & 0xFFFF_FFFF, 0x4444_4444);
            assert_eq!((*bank).regs[0] & 0xFFFF_FFFF, 0x1111_1111);
            talloc::talloc_free(t.cast());
        }
    }

    #[test]
    fn poke_marks_bank_dirty_and_defaults_are_consistent() {
        let t = dummy();
        unsafe {
            assert!(!(*t)._regs_were_changed);
            poke_reg(&mut *t, Reg::Sysarg1, 7);
            assert!((*t)._regs_were_changed);
            // Writing the same value again is a no-op.
            (*t)._regs_were_changed = false;
            poke_reg(&mut *t, Reg::Sysarg1, 7);
            assert!(!(*t)._regs_were_changed);
            save_current_regs(&mut *t, RegVersion::Original);
            assert!(!(*t)._regs_were_changed);
            assert_eq!(peek_reg(&*t, RegVersion::Original, Reg::Sysarg1), 7);
        }
        talloc::talloc_free(t.cast());
    }
}
