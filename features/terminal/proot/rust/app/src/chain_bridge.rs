//! The app's bridge to `chain-rs`: `syscall/chain.c` works on the whole C
//! `Tracee`, while the live loop keeps its registers, its restart flags and
//! its chain apart ([`Runtime`](crate::runtime::Runtime) owns the chain, the
//! syscall stages the registers and the tracee state).
//!
//! The bridge copies the CURRENT register bank and the tracee fields
//! `chain.c` reads into a [`ChainTracee`], runs the ported function, and
//! writes back what it changed (`poke_reg` skips unchanged values, so the
//! unchanged registers do not mark the bank dirty).

use chain_rs::{Chain, Reg as ChainReg, RegVersion, Tracee as ChainTracee};
use reg_rs::Arch;
use syscall_rs::{Reg, SyscallRegs, TraceeState};

/// The registers both sides name, as (`chain-rs`, `syscall-rs`) pairs.
/// `chain_rs::Reg::ALL` also has registers the syscall stages do not model
/// (`RtldFini`, `StateFlags`, `UserArg1`): `chain.c` never touches them.
const REGS: [(ChainReg, Reg); 9] = [
    (ChainReg::SysArgNum, Reg::Num),
    (ChainReg::SysArg1, Reg::Arg1),
    (ChainReg::SysArg2, Reg::Arg2),
    (ChainReg::SysArg3, Reg::Arg3),
    (ChainReg::SysArg4, Reg::Arg4),
    (ChainReg::SysArg5, Reg::Arg5),
    (ChainReg::SysArg6, Reg::Arg6),
    (ChainReg::SysArgResult, Reg::Result),
    (ChainReg::InstrPointer, Reg::InstructionPointer),
];

/// `get_systrap_size(tracee)` for the host architecture.  The Thumb bit of an
/// ARM bank (its cpsr, in `regs[16]`) is not reachable through the stage's
/// register interface, so an AArch32 tracee is assumed to run in ARM state,
/// where the trap is the full AArch32 word.
fn systrap_size(arch: Arch, regs: &dyn SyscallRegs) -> u64 {
    // The bank knows the Thumb bit (get_systrap_size); the arch default only
    // covers register sources without one.
    if let Some(size) = regs.systrap_size() {
        return size;
    }
    match arch {
        Arch::Arm64 if regs.is_32on64_mode() => reg_rs::SYSTRAP_SIZE_ARM,
        Arch::Arm64 => reg_rs::SYSTRAP_SIZE_ARM64,
        _ => reg_rs::SYSTRAP_SIZE_X86_64,
    }
}

/// The chain view of the live tracee, as `chain.c` sees it.
fn bridged(
    chain: &mut Chain,
    arch: Arch,
    tracee: &mut dyn TraceeState,
    regs: &mut dyn SyscallRegs,
) -> ChainTracee {
    let mut bridged = ChainTracee::new(regs.abi() as i32);
    bridged.chain = std::mem::take(chain);
    bridged.restore_original_regs = tracee.restore_original_regs();
    bridged.restart_how = tracee.restart_how();
    bridged.systrap_size = systrap_size(arch, regs);
    for (chain_reg, reg) in REGS {
        bridged.regs[RegVersion::Current as usize].set(chain_reg, regs.peek(false, reg));
    }
    bridged
}

/// Writes the chain view back into the live state.
fn unbridge(
    bridged: ChainTracee,
    chain: &mut Chain,
    tracee: &mut dyn TraceeState,
    regs: &mut dyn SyscallRegs,
) {
    let current = &bridged.regs[RegVersion::Current as usize];
    for (chain_reg, reg) in REGS {
        regs.poke(reg, current.get(chain_reg));
    }
    tracee.set_restore_original_regs(bridged.restore_original_regs);
    tracee.set_restart_how(bridged.restart_how);
    *chain = bridged.chain;
}

/// `chain_next_syscall(tracee)`: pop the next chained syscall into the
/// registers, or finish the chain (see [`chain_rs::chain_next_syscall`]).
pub fn chain_next_syscall(
    chain: &mut Chain,
    arch: Arch,
    tracee: &mut dyn TraceeState,
    regs: &mut dyn SyscallRegs,
) {
    let mut bridged = bridged(chain, arch, tracee, regs);
    chain_rs::chain_next_syscall(&mut bridged);
    unbridge(bridged, chain, tracee, regs);
}

/// `restart_current_syscall_as_chained(tracee)`: the C's status (0, or the
/// error of [`chain_rs::restart_current_syscall_as_chained`]).
pub fn restart_current_syscall_as_chained(
    chain: &mut Chain,
    arch: Arch,
    tracee: &mut dyn TraceeState,
    regs: &mut dyn SyscallRegs,
) -> i32 {
    let mut bridged = bridged(chain, arch, tracee, regs);
    let status = match chain_rs::restart_current_syscall_as_chained(&mut bridged) {
        Ok(()) => 0,
        Err(status) => status,
    };
    unbridge(bridged, chain, tracee, regs);
    status
}

/// `register_chained_syscall(tracee, sysnum, arg1, ...)`: append a syscall to
/// the chain (see [`chain_rs::register_chained_syscall`]).
pub fn register_chained_syscall(chain: &mut Chain, sysnum: i32, sysargs: [u64; 6]) {
    let sysnum =
        sysnum_rs::sysnum::Sysnum::from_number(sysnum).unwrap_or(sysnum_rs::sysnum::Sysnum::void);
    let mut bridged = ChainTracee::new(0);
    bridged.chain = std::mem::take(chain);
    let _ = chain_rs::register_chained_syscall(&mut bridged, sysnum, sysargs);
    *chain = bridged.chain;
}

/// `has_chained_syscalls(tracee)`: whether syscalls are still to come in the
/// chain (see [`chain_rs::has_chained_syscalls`]).
pub fn has_chained_syscalls(chain: &Chain) -> bool {
    let mut bridged = ChainTracee::new(0);
    bridged.chain = chain.clone();
    chain_rs::has_chained_syscalls(&bridged)
}

/// `force_chain_final_result(tracee, result)`: make the chain's last result
/// this one (see [`chain_rs::force_chain_final_result`]).
pub fn force_chain_final_result(chain: &mut Chain, result: u64) {
    let mut bridged = ChainTracee::new(0);
    bridged.chain = std::mem::take(chain);
    chain_rs::force_chain_final_result(&mut bridged, result);
    *chain = bridged.chain;
}

#[cfg(test)]
mod tests {
    use super::*;
    use chain_rs::SysnumWorkaroundState;
    use sysnum_rs::sysnum::Sysnum;

    /// The registers of a mock stage.
    #[derive(Default)]
    struct MockRegs {
        current: [u64; 10],
        poked: Vec<(Reg, u64)>,
        systrap: Option<u64>,
    }

    impl SyscallRegs for MockRegs {
        fn systrap_size(&self) -> Option<u64> {
            self.systrap
        }
        fn peek(&self, _original: bool, reg: Reg) -> u64 {
            self.current[reg as usize]
        }
        fn poke(&mut self, reg: Reg, value: u64) {
            self.current[reg as usize] = value;
            self.poked.push((reg, value));
        }
        fn peek_modified(&self, reg: Reg) -> u64 {
            self.current[reg as usize]
        }
        fn save_current(&mut self, _original: bool) {}
        fn mark_changed(&mut self) {}
        fn set_sysnum(&mut self, sysnum: i32) {
            self.current[Reg::Num as usize] = sysnum as u64;
        }
        fn original_sysnum(&self) -> i32 {
            self.current[Reg::Num as usize] as i32
        }
        fn current_sysnum(&self) -> i32 {
            self.current[Reg::Num as usize] as i32
        }
        fn push_specific(&mut self, _override_sysnum: bool) -> Result<(), i32> {
            Ok(())
        }
        fn set_restore_flags(&mut self, _original: bool, _after_seccomp: bool) {}
        fn is_32on64_mode(&self) -> bool {
            false
        }
        fn abi(&self) -> abi_rs::Abi {
            abi_rs::Abi::Default
        }
        fn update_is_aarch32(&mut self) {}
    }

    /// The tracee state of a mock stage.
    #[derive(Default)]
    struct MockTracee {
        restart_how: i32,
        restore_original_regs: bool,
    }

    impl TraceeState for MockTracee {
        fn has_exe(&self) -> bool {
            true
        }
        fn is_enter_stage(&self) -> bool {
            false
        }
        fn restart_how(&self) -> i32 {
            self.restart_how
        }
        fn set_restart_how(&mut self, how: i32) {
            self.restart_how = how;
        }
        fn status(&self) -> i32 {
            0
        }
        fn set_status(&mut self, _status: i32) {}
        fn set_sysexit_pending(&mut self, _pending: bool) {}
        fn set_restore_original_regs(&mut self, restore: bool) {
            self.restore_original_regs = restore;
        }
        fn restore_original_regs(&self) -> bool {
            self.restore_original_regs
        }
        fn restore_original_regs_after_seccomp_event(&self) -> bool {
            false
        }
        fn set_restore_original_regs_after_seccomp_event(&mut self, _restore: bool) {}
        fn set_voided_syscall_cancelled(&mut self, _cancelled: bool) {}
        fn restore_sysarg1_after_sigsys(&self) -> bool {
            false
        }
        fn set_restore_sysarg1_after_sigsys(&mut self, _restore: bool) {}
    }

    /// The next chained syscall lands in the live registers: its number, its
    /// arguments, and the instruction pointer back at the trap.
    #[test]
    fn the_next_chained_syscall_is_forged_in_the_live_regs() {
        let mut tracee = MockTracee::default();
        let mut regs = MockRegs::default();
        tracee.restore_original_regs = true;
        regs.current[Reg::InstructionPointer as usize] = 0x1000;

        let mut template = ChainTracee::new(0);
        chain_rs::register_chained_syscall(
            &mut template,
            Sysnum::getdents64,
            [7, 0x2000, 64, 0, 0, 0],
        )
        .unwrap();
        let mut chain = template.chain;

        chain_next_syscall(&mut chain, Arch::Arm64, &mut tracee, &mut regs);

        assert_eq!(regs.current[Reg::Arg1 as usize], 7);
        assert_eq!(regs.current[Reg::Arg2 as usize], 0x2000);
        assert_eq!(regs.current[Reg::Arg3 as usize], 64);
        assert_eq!(regs.current[Reg::InstructionPointer as usize], 0x1000 - 4);
        assert!(!tracee.restore_original_regs);
        assert_eq!(tracee.restart_how, chain_rs::PTRACE_SYSCALL);
        assert!(chain.syscalls.as_ref().is_some_and(|s| s.is_empty()));
    }

    /// The last chained syscall forces the final result the chain asked for.
    #[test]
    fn the_end_of_the_chain_forces_the_final_result() {
        let mut tracee = MockTracee::default();
        let mut regs = MockRegs::default();

        let mut template = ChainTracee::new(0);
        template.chain.syscalls = Some(Default::default());
        chain_rs::force_chain_final_result(&mut template, 42);
        let mut chain = template.chain;

        chain_next_syscall(&mut chain, Arch::Arm64, &mut tracee, &mut regs);

        assert_eq!(regs.current[Reg::Result as usize], 42);
        assert!(!chain.force_final_result);
        assert_eq!(chain.final_result, 0);
        assert!(chain.syscalls.is_none());
    }

    /// Restarting the current syscall as chained puts it back at the front of
    /// the chain, from the CURRENT bank, and marks the workaround state.
    #[test]
    fn the_current_syscall_restarts_as_chained() {
        let mut chain = Chain::default();
        let mut tracee = MockTracee::default();
        let mut regs = MockRegs::default();
        // The register holds the host number; the chain works in neutral ones.
        regs.current[Reg::Num as usize] =
            sysnum_rs::port::detranslate_sysnum(0, Sysnum::getdents64 as i32) as u64;
        regs.current[Reg::Arg1 as usize] = 9;

        let status =
            restart_current_syscall_as_chained(&mut chain, Arch::Arm64, &mut tracee, &mut regs);

        assert_eq!(status, 0);
        assert_eq!(
            chain.sysnum_workaround_state,
            SysnumWorkaroundState::ProcessFaultyCall
        );
        let first = chain.syscalls.as_ref().unwrap().front().unwrap();
        assert_eq!(first.sysnum, Sysnum::getdents64);
        assert_eq!(first.sysargs[0], 9);
    }

    /// A Thumb bank traps a 2-byte instruction; the arch default would rewind
    /// 4 bytes and land mid-instruction.
    #[test]
    fn the_bank_decides_the_trap_size() {
        let regs = MockRegs {
            systrap: Some(2),
            ..MockRegs::default()
        };
        assert_eq!(systrap_size(Arch::Arm64, &regs), 2);

        // No bank answer: the architecture's default.
        let regs = MockRegs::default();
        assert_eq!(systrap_size(Arch::Arm64, &regs), reg_rs::SYSTRAP_SIZE_ARM64);
    }
}
