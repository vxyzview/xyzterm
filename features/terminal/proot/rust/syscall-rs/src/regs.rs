//! The register side of `translate_syscall()` (`syscall/syscall.c`), on top
//! of reg-rs' port of `tracee/reg.c`: `fetch_regs()` when the stop did not
//! fetch them yet, the save/restore of the CURRENT bank around each stage,
//! and `push_specific_regs()` at the end.
//!
//! [`TraceeRegs`] is the [`SyscallRegs`] of `syscall-rs` for a real tracee:
//! it wraps reg-rs' [`reg_rs::Tracee`] and its [`reg_rs::RegisterIo`].

use crate::{translate_syscall, Reg, SyscallHost, SyscallRegs, TraceeState};
use reg_rs::{Reg as BankReg, RegVersion, RegisterIo, Tracee, Word};

/// Maps a syscall-rs register to the reg-rs one: the same names.
fn bank_reg(reg: Reg) -> BankReg {
    match reg {
        Reg::Num => BankReg::Num,
        Reg::Arg1 => BankReg::Arg1,
        Reg::Arg2 => BankReg::Arg2,
        Reg::Arg3 => BankReg::Arg3,
        Reg::Arg4 => BankReg::Arg4,
        Reg::Arg5 => BankReg::Arg5,
        Reg::Arg6 => BankReg::Arg6,
        Reg::Result => BankReg::Result,
        Reg::StackPointer => BankReg::StackPointer,
        Reg::InstructionPointer => BankReg::InstrPointer,
    }
}

/// The [`SyscallRegs`] of a real tracee: reg-rs' register banks.
///
/// The bank holds the kernel's own syscall numbers; the ABI translates them
/// to and from PRoot's `PR_*` ones, as the C's `get_sysnum()`/`set_sysnum()`
/// do (`syscall/sysnum.c`).
pub struct TraceeRegs<'a> {
    /// The tracee's banks and flags.
    pub tracee: &'a mut Tracee,
    /// The `ptrace(2)` side, used by `push_specific_regs()`.
    pub io: &'a mut dyn RegisterIo,
}

impl SyscallRegs for TraceeRegs<'_> {
    fn peek(&self, original: bool, reg: Reg) -> Word {
        let version = if original {
            RegVersion::Original
        } else {
            RegVersion::Current
        };
        self.tracee.peek_reg(version, bank_reg(reg))
    }

    fn poke(&mut self, reg: Reg, value: Word) {
        self.tracee.poke_reg(bank_reg(reg), value);
    }

    fn peek_modified(&self, reg: Reg) -> Word {
        self.tracee.peek_reg(RegVersion::Modified, bank_reg(reg))
    }

    fn save_current(&mut self, original: bool) {
        // The C's MODIFIED bank, at index 2.
        let version = if original {
            RegVersion::Original
        } else {
            RegVersion::Modified
        };
        self.tracee.save_current_regs(version);
    }

    fn mark_changed(&mut self) {
        self.tracee.regs_were_changed = true;
    }

    fn set_sysnum(&mut self, sysnum: i32) {
        let value = sysnum_rs::port::detranslate_sysnum(self.abi() as i32, sysnum) as i64 as Word;
        self.tracee.poke_reg(BankReg::Num, value);
    }

    fn original_sysnum(&self) -> i32 {
        translate_bank_sysnum(
            self.abi() as i32,
            self.tracee.peek_reg(RegVersion::Original, BankReg::Num),
        )
    }

    fn current_sysnum(&self) -> i32 {
        translate_bank_sysnum(
            self.abi() as i32,
            self.tracee.peek_reg(RegVersion::Current, BankReg::Num),
        )
    }

    fn push_specific(&mut self, override_sysnum: bool) -> Result<(), i32> {
        self.io.push_specific_regs(self.tracee, override_sysnum)
    }

    fn set_restore_flags(&mut self, original: bool, after_seccomp: bool) {
        self.tracee.restore_original_regs = original;
        self.tracee.restore_original_regs_after_seccomp_event = after_seccomp;
    }

    fn is_32on64_mode(&self) -> bool {
        self.tracee.is_32on64_mode()
    }

    fn abi(&self) -> abi_rs::Abi {
        self.tracee.abi()
    }

    fn systrap_size(&self) -> Option<u64> {
        Some(self.tracee.bank(RegVersion::Current).get_systrap_size())
    }

    fn update_is_aarch32(&mut self) {
        self.tracee.update_is_aarch32();
    }
}

/// `get_sysnum(tracee, version)` for one bank: the kernel's number translated
/// to PRoot's (`sysnum-rs`' `translate_sysnum`).
#[cfg_attr(
    target_pointer_width = "64",
    expect(
        trivial_numeric_casts,
        reason = "c_ulong is u32 on 32-bit targets, u64 here"
    )
)]
pub fn translate_bank_sysnum(abi: i32, raw: Word) -> i32 {
    sysnum_rs::port::translate_sysnum(abi, raw as std::ffi::c_ulong) as i32
}

/// `fetch_regs(tracee)`: load the CURRENT bank from the process, unless the
/// stop already fetched them (`tracee->regs_fetched_at_stop`, which the
/// event loop clears after [`translate_syscall_regs`]). Returns Err(-errno)
/// like the C.
pub fn fetch_regs_if_needed(
    tracee: &mut Tracee,
    io: &mut dyn RegisterIo,
    regs_fetched_at_stop: &mut bool,
) -> Result<(), i32> {
    if !*regs_fetched_at_stop {
        io.fetch_regs(tracee)?;
    }
    *regs_fetched_at_stop = false;
    Ok(())
}

/// [`syscall_rs::translate_syscall`] for a real tracee: the register bank is
/// reg-rs' [`Tracee`], and `fetch_regs()` goes through `io`.
pub fn translate_syscall_regs<H: SyscallHost>(
    tracee: &mut Tracee,
    io: &mut dyn RegisterIo,
    regs_fetched_at_stop: &mut bool,
    state: &mut dyn TraceeState,
    host: &mut H,
) {
    if !state.has_exe() {
        return;
    }
    if fetch_regs_if_needed(tracee, io, regs_fetched_at_stop).is_err() {
        return;
    }
    let mut regs = TraceeRegs { tracee, io };
    translate_syscall(&mut regs, state, host);
}

#[cfg(test)]
mod tests {
    use super::*;
    use reg_rs::{Arch, RegBank};

    #[derive(Default)]
    struct FakeIo {
        fetched: usize,
        pushed: Vec<bool>,
    }

    impl RegisterIo for FakeIo {
        fn fetch_regs(&mut self, _tracee: &mut Tracee) -> Result<(), i32> {
            self.fetched += 1;
            Ok(())
        }
        fn push_specific_regs(
            &mut self,
            _tracee: &mut Tracee,
            including_sysnum: bool,
        ) -> Result<(), i32> {
            self.pushed.push(including_sysnum);
            Ok(())
        }
    }

    #[test]
    fn the_registers_are_the_banks_of_the_tracee() {
        let mut tracee = Tracee::new(Arch::X86_64);
        tracee.regs[RegVersion::Current.index()] = RegBank::new(Arch::X86_64);
        tracee.poke_reg(BankReg::Arg1, 0x1234);
        let mut io = FakeIo::default();
        let mut regs = TraceeRegs {
            tracee: &mut tracee,
            io: &mut io,
        };
        assert_eq!(regs.peek(false, Reg::Arg1), 0x1234);
        // ORIGINAL is a different bank.
        assert_eq!(regs.peek(true, Reg::Arg1), 0);

        regs.poke(Reg::Arg2, 0x5678);
        regs.save_current(true);
        assert_eq!(regs.peek(true, Reg::Arg2), 0x5678);

        // PR_void is the avoider in the bank, the architecture's number.
        regs.set_sysnum(sysnum_rs::sysnum::Sysnum::void as i32);
        let avoider = (sysnum_rs::port::SYSCALL_AVOIDER as i64) as Word;
        assert_eq!(regs.peek(false, Reg::Num), avoider);
        // MODIFIED is saved from CURRENT by save_current(false).
        regs.save_current(false);
        assert_eq!(
            regs.tracee.peek_reg(RegVersion::Modified, BankReg::Num),
            avoider
        );

        regs.push_specific(true).unwrap();
    }

    #[test]
    fn the_original_sysnum_is_the_original_bank() {
        let mut tracee = Tracee::new(Arch::X86_64);
        let pr = sysnum_rs::sysnum::Sysnum::getpid as i32;
        let raw = Word::from(sysnum_rs::port::detranslate_sysnum(0, pr));
        tracee.poke_reg(BankReg::Num, raw);
        tracee.save_current_regs(RegVersion::Original);
        tracee.poke_reg(BankReg::Num, (-1i64) as Word);
        let mut io = FakeIo::default();
        let regs = TraceeRegs {
            tracee: &mut tracee,
            io: &mut io,
        };
        // The bank holds the kernel's number, the accessor PRoot's.
        assert_eq!(regs.original_sysnum(), pr);
        assert_eq!(regs.peek(false, Reg::Num), (-1i64) as Word);
    }

    #[test]
    fn the_sysnum_written_is_the_kernel_one() {
        let mut tracee = Tracee::new(Arch::X86_64);
        let mut io = FakeIo::default();
        let mut regs = TraceeRegs {
            tracee: &mut tracee,
            io: &mut io,
        };
        let pr = sysnum_rs::sysnum::Sysnum::getpid as i32;
        regs.set_sysnum(pr);
        // Read back through the bank: the same PRoot number.
        assert_eq!(regs.current_sysnum(), pr);
        assert_ne!(
            regs.tracee.peek_reg(RegVersion::Current, BankReg::Num),
            pr as Word
        );
    }

    #[test]
    fn the_fetch_happens_once_per_stop() {
        let mut tracee = Tracee::new(Arch::X86_64);
        let mut io = FakeIo::default();
        let mut fetched_at_stop = false;
        fetch_regs_if_needed(&mut tracee, &mut io, &mut fetched_at_stop).unwrap();
        assert_eq!(io.fetched, 1);
        // The event loop marked them fetched: no second fetch, and the
        // flag is cleared.
        fetched_at_stop = true;
        fetch_regs_if_needed(&mut tracee, &mut io, &mut fetched_at_stop).unwrap();
        assert_eq!(io.fetched, 1);
        assert!(!fetched_at_stop);
    }

    #[test]
    fn an_aarch32_tracee_translates_sysnums_with_abi2() {
        let mut tracee = Tracee::new(Arch::Arm64);
        // The kernel reported the short AArch32 register layout.
        tracee.bank_mut(RegVersion::Current).is_32on64_mode = true;
        tracee.bank_mut(RegVersion::Original).is_32on64_mode = true;
        tracee.is_aarch32 = true;
        let mut io = FakeIo::default();
        let mut regs = TraceeRegs {
            tracee: &mut tracee,
            io: &mut io,
        };

        assert_eq!(regs.abi(), abi_rs::Abi::Abi2);
        assert!(regs.is_32on64_mode());
        assert_eq!(regs.sizeof_word(), std::mem::size_of::<usize>() / 2);

        // set_sysnum() writes the ARM EABI number of the neutral syscall...
        let read = sysnum_rs::sysnum::Sysnum::read as i32;
        regs.set_sysnum(read);
        let raw = regs.peek(false, Reg::Num);
        assert_eq!(
            raw,
            u64::from(sysnum_rs::port::detranslate_sysnum(1, read) as u32)
        );
        assert_ne!(
            raw,
            u64::from(sysnum_rs::port::detranslate_sysnum(0, read) as u32)
        );
        // ...and reads it back as the same neutral number.
        assert_eq!(regs.current_sysnum(), read);
    }

    #[test]
    fn the_x32_abi_is_read_from_the_original_bank() {
        let mut tracee = Tracee::new(Arch::X86_64);
        // cs == 0x33 and ds == 0x2B in the ORIGINAL bank: the x32 ABI, even
        // though the CURRENT bank is native.
        tracee.bank_mut(RegVersion::Original).regs[17] = 0x33;
        tracee.bank_mut(RegVersion::Original).regs[23] = 0x2B;
        let mut io = FakeIo::default();
        let regs = TraceeRegs {
            tracee: &mut tracee,
            io: &mut io,
        };
        assert_eq!(regs.abi(), abi_rs::Abi::Abi3);
        // The CURRENT bank alone is not 32-on-64.
        assert!(!regs.is_32on64_mode());
    }
}
