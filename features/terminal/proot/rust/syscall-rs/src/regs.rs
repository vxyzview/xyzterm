//! The register side of `translate_syscall()` (`syscall/syscall.c`), on top
//! of reg-rs' port of `tracee/reg.c`: `fetch_regs()` when the stop did not
//! fetch them yet, the save/restore of the CURRENT bank around each stage,
//! and `push_specific_regs()` at the end.
//!
//! [`TraceeRegs`] is the [`SyscallRegs`] of `syscall-rs` for a real tracee:
//! it wraps reg-rs' [`reg_rs::Tracee`] and its [`reg_rs::RegisterIo`].

use crate::{translate_syscall, Reg, SyscallHost, SyscallRegs};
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

    fn save_current(&mut self, original: bool) {
        // The C's MODIFIED bank, at index 2.
        let version = if original {
            RegVersion::Original
        } else {
            RegVersion::Modified
        };
        self.tracee.save_current_regs(version);
    }

    fn set_sysnum(&mut self, sysnum: i32) {
        let value = sysnum as i64 as Word;
        self.tracee.poke_reg(BankReg::Num, value);
    }

    fn original_sysnum(&self) -> i32 {
        self.tracee.peek_reg(RegVersion::Original, BankReg::Num) as i64 as i32
    }

    fn current_sysnum(&self) -> i32 {
        self.tracee.peek_reg(RegVersion::Current, BankReg::Num) as i64 as i32
    }

    fn push_specific(&mut self, override_sysnum: bool) -> Result<(), i32> {
        self.io.push_specific_regs(self.tracee, override_sysnum)
    }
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
    host: &mut H,
) {
    if !host.has_exe() {
        return;
    }
    if fetch_regs_if_needed(tracee, io, regs_fetched_at_stop).is_err() {
        return;
    }
    let mut regs = TraceeRegs { tracee, io };
    translate_syscall(&mut regs, host);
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

        regs.set_sysnum(-1);
        assert_eq!(regs.peek(false, Reg::Num), (-1i64) as Word);
        // MODIFIED is saved from CURRENT by save_current(false).
        regs.save_current(false);
        assert_eq!(
            regs.tracee.peek_reg(RegVersion::Modified, BankReg::Num),
            (-1i64) as Word
        );

        regs.push_specific(true).unwrap();
    }

    #[test]
    fn the_original_sysnum_is_the_original_bank() {
        let mut tracee = Tracee::new(Arch::X86_64);
        tracee.poke_reg(BankReg::Num, 45);
        tracee.save_current_regs(RegVersion::Original);
        tracee.poke_reg(BankReg::Num, (-1i64) as Word);
        let mut io = FakeIo::default();
        let regs = TraceeRegs {
            tracee: &mut tracee,
            io: &mut io,
        };
        assert_eq!(regs.original_sysnum(), 45);
        assert_eq!(regs.peek(false, Reg::Num), (-1i64) as Word);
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
}
