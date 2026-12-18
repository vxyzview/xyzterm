//! The Rust port of `syscall/chain.c`: the FIFO of "unrequested" syscalls PRoot
//! chains after the tracee's current one, in safe Rust.
//!
//! The C functions take a `Tracee *` and reach its chain, its register banks
//! and its syscall number. Here [`Tracee`] models exactly that state, as plain
//! data: the register banks of the C's `RegVersion` enum, the syscall-number
//! translation of `syscall/sysnum.c` (through `sysnum-rs`), and the fields of
//! `tracee->chain` that `chain.c` touches.
//!
//! The C list is a `STAILQ` whose head is allocated lazily and freed when the
//! chain empties; [`Chain::syscalls`] is an `Option<VecDeque>` with the same
//! lifecycle (`None` when the C pointer is `NULL`).

#![forbid(unsafe_code)]

use std::collections::VecDeque;

use sysnum_rs::sysnum::Sysnum;

/// The C `word_t`: one machine word of a register.
pub type Word = u64;

/// The C `Reg` (`tracee/reg.h`): one general-purpose register of the tracee.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
pub enum Reg {
    SysArgNum = 0,
    SysArg1,
    SysArg2,
    SysArg3,
    SysArg4,
    SysArg5,
    SysArg6,
    SysArgResult,
    StackPointer,
    InstrPointer,
    RtldFini,
    StateFlags,
    UserArg1,
}

impl Reg {
    /// Every register, in the C enum's order.
    pub const ALL: [Reg; 13] = [
        Reg::SysArgNum,
        Reg::SysArg1,
        Reg::SysArg2,
        Reg::SysArg3,
        Reg::SysArg4,
        Reg::SysArg5,
        Reg::SysArg6,
        Reg::SysArgResult,
        Reg::StackPointer,
        Reg::InstrPointer,
        Reg::RtldFini,
        Reg::StateFlags,
        Reg::UserArg1,
    ];

    /// `SYSARG_<n>` for `1 <= n <= 6`, as the C's `SYSARG_1 + (n - 1)`.
    pub fn sysarg(number: usize) -> Reg {
        assert!((1..=6).contains(&number));
        Reg::ALL[number]
    }
}

/// `SYSTRAP_NUM` (`arch.h`): the register holding the syscall number. On
/// ARM64 and ARM EABI it is `SYSARG_NUM`; on x86 and x86_64 the C redefines it
/// to `SYSARG_RESULT` (`arch.h`, the `ARCH_X86_64` and `ARCH_X86` sections).
#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
pub const SYSTRAP_NUM: Reg = Reg::SysArgResult;
/// See the x86 variant: ARM keeps the default `SYSARG_NUM`.
#[cfg(not(any(target_arch = "x86", target_arch = "x86_64")))]
pub const SYSTRAP_NUM: Reg = Reg::SysArgNum;

/// The C `RegVersion` (`tracee/tracee.h`): one register bank of the tracee.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
pub enum RegVersion {
    Current = 0,
    Original = 1,
    Modified = 2,
    OriginalSeccompRewrite = 3,
}

/// One register bank, `struct user_regs_struct _regs[NB_REG_VERSION]` reduced
/// to the registers `Reg` names.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Registers {
    values: [Word; Reg::ALL.len()],
}

impl Registers {
    /// `peek_reg(tracee, version, reg)` on one bank.
    pub fn get(&self, reg: Reg) -> Word {
        self.values[reg as usize]
    }

    /// The write side of `poke_reg(tracee, reg, value)` on one bank.
    pub fn set(&mut self, reg: Reg, value: Word) {
        self.values[reg as usize] = value;
    }
}

/// `PTRACE_SYSCALL` from `<sys/ptrace.h>`: stop at the next syscall boundary.
pub const PTRACE_SYSCALL: i32 = 24;
/// `PTRACE_CONT` from `<sys/ptrace.h>`: run until the next signal.
pub const PTRACE_CONT: i32 = 7;

/// The C `SysnumWorkaroundState` (`tracee/tracee.h`, inside `chain`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SysnumWorkaroundState {
    /// `SYSNUM_WORKAROUND_INACTIVE`.
    #[default]
    Inactive,
    /// `SYSNUM_WORKAROUND_PROCESS_FAULTY_CALL`.
    ProcessFaultyCall,
    /// `SYSNUM_WORKAROUND_PROCESS_REPLACED_CALL`.
    ProcessReplacedCall,
}

/// The C `struct chained_syscall`: one syscall to run after the current one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChainedSyscall {
    /// The neutral syscall number (`PR_*`), translated when it runs.
    pub sysnum: Sysnum,
    /// `sysargs[0..6]`, the six arguments (`SYSARG_1..6`).
    pub sysargs: [Word; 6],
}

/// `tracee->chain` (`tracee/tracee.h`), the fields `chain.c` touches.
#[derive(Clone, Debug, Default)]
pub struct Chain {
    /// `struct chained_syscalls *syscalls`: `None` when the C pointer is
    /// `NULL`, otherwise the FIFO.
    pub syscalls: Option<VecDeque<ChainedSyscall>>,
    /// Whether the result of the initial syscall is replaced at the end.
    pub force_final_result: bool,
    /// The result forced at the end of the chain.
    pub final_result: Word,
    /// The syscall-number workaround state.
    pub sysnum_workaround_state: SysnumWorkaroundState,
    /// `suppressed_signal`: carried from the C struct, not touched here.
    pub suppressed_signal: i32,
}

/// The state of the C `Tracee` that `chain.c` reads and writes: its register
/// banks, its chain, and how it is restarted.
#[derive(Clone, Debug)]
pub struct Tracee {
    /// The ABI index, as `get_abi()` returns it (0: default, 1: ABI_2, ...).
    pub abi: i32,
    /// `_regs[NB_REG_VERSION]`.
    pub regs: [Registers; 4],
    /// `chain`.
    pub chain: Chain,
    /// `restore_original_regs`: whether the event loop puts the original
    /// registers back when the syscall is done.
    pub restore_original_regs: bool,
    /// `restart_how`: one of the `PTRACE_*` requests, 0 when unset.
    pub restart_how: i32,
    /// `get_systrap_size(tracee)`: the size of the syscall trap instruction
    /// (4 on ARM64, 2 in ARM thumb mode).
    pub systrap_size: Word,
}

impl Tracee {
    /// A tracee whose registers and chain are zeroed, as talloc's
    /// `talloc_zero` leaves them.
    pub fn new(abi: i32) -> Tracee {
        Tracee {
            abi,
            regs: [Registers::default(); 4],
            chain: Chain::default(),
            restore_original_regs: false,
            restart_how: 0,
            systrap_size: 4,
        }
    }

    /// `peek_reg(tracee, version, reg)` (`tracee/reg.c`).
    pub fn peek_reg(&self, version: RegVersion, reg: Reg) -> Word {
        self.regs[version as usize].get(reg)
    }

    /// `poke_reg(tracee, reg, value)` (`tracee/reg.c`): writes the CURRENT
    /// bank, whatever version the value was read from.
    pub fn poke_reg(&mut self, reg: Reg, value: Word) {
        self.regs[RegVersion::Current as usize].set(reg, value);
    }

    /// `save_current_regs(tracee, version)` (`tracee/reg.c`): copies the
    /// CURRENT bank into `version`.
    pub fn save_current_regs(&mut self, version: RegVersion) {
        self.regs[version as usize] = self.regs[RegVersion::Current as usize];
    }

    /// `get_sysnum(tracee, version)` (`syscall/sysnum.c`): the neutral
    /// syscall number of one register bank.
    #[cfg_attr(
        target_pointer_width = "64",
        expect(
            trivial_numeric_casts,
            reason = "c_ulong is u32 on 32-bit targets, u64 here"
        )
    )]
    pub fn get_sysnum(&self, version: RegVersion) -> Sysnum {
        let sysnum = sysnum_rs::port::translate_sysnum(
            self.abi,
            self.peek_reg(version, Reg::SysArgNum) as std::ffi::c_ulong,
        );
        Sysnum::from_number(sysnum as i32).unwrap_or(Sysnum::void)
    }
}

/// `register_chained_syscall_internal()` (`syscall/chain.c`): append
/// `syscall` to the chain, at the front or at the tail. The C allocates two
/// talloc objects and returns -ENOMEM on failure; a Rust collection aborts
/// instead, so this only ever returns `Ok(())`, but keeps the C's error
/// channel.
fn register_chained_syscall_internal(
    tracee: &mut Tracee,
    syscall: ChainedSyscall,
    at_front: bool,
) -> Result<(), i32> {
    let syscalls = tracee.chain.syscalls.get_or_insert_with(VecDeque::new);
    if at_front {
        syscalls.push_front(syscall);
    } else {
        syscalls.push_back(syscall);
    }
    Ok(())
}

/// Port of `int register_chained_syscall(Tracee *, Sysnum, word_t x6)`:
/// append a syscall to the end of the chain.
pub fn register_chained_syscall(
    tracee: &mut Tracee,
    sysnum: Sysnum,
    sysargs: [Word; 6],
) -> Result<(), i32> {
    register_chained_syscall_internal(tracee, ChainedSyscall { sysnum, sysargs }, false)
}

/// Port of `bool has_chained_syscalls(const Tracee *)`: whether syscalls are
/// still to come, that is, whether the current result is going to be
/// replaced.
pub fn has_chained_syscalls(tracee: &Tracee) -> bool {
    tracee
        .chain
        .syscalls
        .as_ref()
        .is_some_and(|syscalls| !syscalls.is_empty())
}

/// Port of `void chain_next_syscall(Tracee *)`: pop the first chained syscall
/// into the tracee's registers, or, when the chain is empty, free it and
/// force the final result if one was requested.
pub fn chain_next_syscall(tracee: &mut Tracee) {
    // The C asserts tracee->chain.syscalls != NULL.
    assert!(tracee.chain.syscalls.is_some());

    if tracee
        .chain
        .syscalls
        .as_ref()
        .is_some_and(VecDeque::is_empty)
    {
        tracee.chain.syscalls = None;

        if tracee.chain.force_final_result {
            tracee.poke_reg(Reg::SysArgResult, tracee.chain.final_result);
        }

        tracee.chain.force_final_result = false;
        tracee.chain.final_result = 0;
        return;
    }

    // Original register values will be restored right after the last
    // chained syscall.
    tracee.restore_original_regs = false;

    // The list of chained syscalls is a FIFO.
    let syscall = tracee
        .chain
        .syscalls
        .as_mut()
        .and_then(VecDeque::pop_front)
        .expect("the chain was checked not to be empty");

    for (index, &arg) in syscall.sysargs.iter().enumerate() {
        tracee.poke_reg(Reg::sysarg(index + 1), arg);
    }

    let sysnum = sysnum_rs::port::detranslate_sysnum(tracee.abi, syscall.sysnum as i32);
    #[cfg_attr(
        target_pointer_width = "64",
        expect(
            trivial_numeric_casts,
            reason = "c_ulong is u32 on 32-bit targets, u64 here"
        )
    )]
    let sysnum = sysnum as u64;
    tracee.poke_reg(SYSTRAP_NUM, sysnum);

    // Move the instruction pointer back to the original trap.
    let instr_pointer = tracee.peek_reg(RegVersion::Current, Reg::InstrPointer);
    tracee.poke_reg(
        Reg::InstrPointer,
        instr_pointer.wrapping_sub(tracee.systrap_size),
    );

    // Break after exit from syscall, there may be another one in chain.
    tracee.restart_how = PTRACE_SYSCALL;
}

/// Port of `void force_chain_final_result(Tracee *, word_t)`: force the last
/// result of the current chain to be `forced_result`.
pub fn force_chain_final_result(tracee: &mut Tracee, forced_result: Word) {
    tracee.chain.force_final_result = true;
    tracee.chain.final_result = forced_result;
}

/// Port of `int restart_original_syscall(Tracee *)`: chain the syscall the
/// tracee originally made, so its result is made again (and overwritten).
pub fn restart_original_syscall(tracee: &mut Tracee) -> Result<(), i32> {
    let sysnum = tracee.get_sysnum(RegVersion::Original);
    let mut sysargs = [0; 6];
    for (index, arg) in sysargs.iter_mut().enumerate() {
        *arg = tracee.peek_reg(RegVersion::Original, Reg::sysarg(index + 1));
    }
    register_chained_syscall(tracee, sysnum, sysargs)
}

/// Port of `int restart_current_syscall_as_chained(Tracee *)`: put the
/// current syscall back at the front of the chain, as the fallback when its
/// number could not be pushed.
pub fn restart_current_syscall_as_chained(tracee: &mut Tracee) -> Result<(), i32> {
    assert_eq!(
        tracee.chain.sysnum_workaround_state,
        SysnumWorkaroundState::Inactive
    );
    tracee.chain.sysnum_workaround_state = SysnumWorkaroundState::ProcessFaultyCall;

    let sysnum = tracee.get_sysnum(RegVersion::Current);
    let mut sysargs = [0; 6];
    for (index, arg) in sysargs.iter_mut().enumerate() {
        *arg = tracee.peek_reg(RegVersion::Current, Reg::sysarg(index + 1));
    }
    register_chained_syscall_internal(tracee, ChainedSyscall { sysnum, sysargs }, true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tracee() -> Tracee {
        Tracee::new(0)
    }

    /// The architecture syscall number of `sysnum` for the test tracee: the
    /// tables follow the host, so tests compare through this.
    fn arch(sysnum: Sysnum) -> Word {
        sysnum_rs::port::detranslate_sysnum(0, sysnum as i32)
    }

    /// Poke the CURRENT bank as the kernel sees it: the register holds the
    /// architecture syscall number, which `get_sysnum()` translates.
    fn set_current(tracee: &mut Tracee, arch_sysnum: Word, args: [Word; 6]) {
        tracee.poke_reg(Reg::SysArgNum, arch_sysnum);
        for (index, arg) in args.iter().enumerate() {
            tracee.poke_reg(Reg::sysarg(index + 1), *arg);
        }
    }

    #[test]
    fn chained_syscalls_are_a_fifo() {
        let mut tracee = tracee();
        assert!(!has_chained_syscalls(&tracee));
        assert!(tracee.chain.syscalls.is_none());

        register_chained_syscall(&mut tracee, Sysnum::read, [1, 2, 3, 4, 5, 6]).unwrap();
        register_chained_syscall(&mut tracee, Sysnum::write, [7, 8, 9, 10, 11, 12]).unwrap();
        register_chained_syscall(&mut tracee, Sysnum::close, [13, 14, 15, 16, 17, 18]).unwrap();
        assert!(has_chained_syscalls(&tracee));

        chain_next_syscall(&mut tracee);
        assert_eq!(
            tracee.peek_reg(RegVersion::Current, Reg::SysArgNum),
            arch(Sysnum::read)
        );
        assert_eq!(tracee.peek_reg(RegVersion::Current, Reg::SysArg1), 1);
        assert_eq!(tracee.peek_reg(RegVersion::Current, Reg::SysArg6), 6);

        chain_next_syscall(&mut tracee);
        assert_eq!(
            tracee.peek_reg(RegVersion::Current, Reg::SysArgNum),
            arch(Sysnum::write)
        );
        assert_eq!(tracee.peek_reg(RegVersion::Current, Reg::SysArg1), 7);
        assert_eq!(tracee.peek_reg(RegVersion::Current, Reg::SysArg6), 12);

        chain_next_syscall(&mut tracee);
        assert_eq!(
            tracee.peek_reg(RegVersion::Current, Reg::SysArgNum),
            arch(Sysnum::close)
        );
        assert_eq!(tracee.peek_reg(RegVersion::Current, Reg::SysArg1), 13);
        assert!(!has_chained_syscalls(&tracee));

        // The list still exists until the next call notices it is empty.
        assert!(tracee.chain.syscalls.is_some());
        chain_next_syscall(&mut tracee);
        assert!(tracee.chain.syscalls.is_none());
    }

    #[test]
    fn at_front_goes_before_the_tail() {
        let mut tracee = tracee();
        register_chained_syscall(&mut tracee, Sysnum::write, [1; 6]).unwrap();
        register_chained_syscall(&mut tracee, Sysnum::close, [2; 6]).unwrap();

        set_current(&mut tracee, arch(Sysnum::read), [9, 8, 7, 6, 5, 4]);
        restart_current_syscall_as_chained(&mut tracee).unwrap();

        chain_next_syscall(&mut tracee);
        assert_eq!(
            tracee.peek_reg(RegVersion::Current, Reg::SysArgNum),
            arch(Sysnum::read)
        );
        assert_eq!(tracee.peek_reg(RegVersion::Current, Reg::SysArg1), 9);
        chain_next_syscall(&mut tracee);
        assert_eq!(
            tracee.peek_reg(RegVersion::Current, Reg::SysArgNum),
            arch(Sysnum::write)
        );
        chain_next_syscall(&mut tracee);
        assert_eq!(
            tracee.peek_reg(RegVersion::Current, Reg::SysArgNum),
            arch(Sysnum::close)
        );
    }

    #[test]
    fn restart_current_marks_the_workaround() {
        let mut tracee = tracee();
        assert_eq!(
            tracee.chain.sysnum_workaround_state,
            SysnumWorkaroundState::Inactive
        );
        restart_current_syscall_as_chained(&mut tracee).unwrap();
        assert_eq!(
            tracee.chain.sysnum_workaround_state,
            SysnumWorkaroundState::ProcessFaultyCall
        );
    }

    #[test]
    fn the_final_result_is_forced_once() {
        let mut tracee = tracee();
        register_chained_syscall(&mut tracee, Sysnum::read, [0; 6]).unwrap();
        force_chain_final_result(&mut tracee, 0x42);
        assert!(tracee.chain.force_final_result);

        // The last chained syscall still runs.
        chain_next_syscall(&mut tracee);
        assert_eq!(tracee.peek_reg(RegVersion::Current, Reg::SysArgResult), 0);

        // Only the empty-chain call forces the result, then resets it.
        chain_next_syscall(&mut tracee);
        assert_eq!(
            tracee.peek_reg(RegVersion::Current, Reg::SysArgResult),
            0x42
        );
        assert!(!tracee.chain.force_final_result);
        assert_eq!(tracee.chain.final_result, 0);
    }

    #[test]
    fn without_a_forced_result_the_result_is_kept() {
        let mut tracee = tracee();
        tracee.poke_reg(Reg::SysArgResult, 0x1234);
        register_chained_syscall(&mut tracee, Sysnum::read, [0; 6]).unwrap();
        chain_next_syscall(&mut tracee);
        chain_next_syscall(&mut tracee);
        assert_eq!(
            tracee.peek_reg(RegVersion::Current, Reg::SysArgResult),
            0x1234
        );
    }

    #[test]
    fn restart_original_replays_the_original_registers() {
        let mut tracee = tracee();
        // ORIGINAL is saved at the enter stage, CURRENT may have changed.
        set_current(&mut tracee, 64, [31, 32, 33, 34, 35, 36]); // arm64 write
        tracee.save_current_regs(RegVersion::Original);
        set_current(&mut tracee, 63, [1, 2, 3, 4, 5, 6]); // arm64 read

        restart_original_syscall(&mut tracee).unwrap();
        chain_next_syscall(&mut tracee);
        assert_eq!(tracee.peek_reg(RegVersion::Current, Reg::SysArgNum), 64); // write
        assert_eq!(tracee.peek_reg(RegVersion::Current, Reg::SysArg1), 31);
        assert_eq!(tracee.peek_reg(RegVersion::Current, Reg::SysArg6), 36);
    }

    #[test]
    fn chain_next_rewinds_the_instruction_pointer() {
        let mut tracee = tracee();
        tracee.poke_reg(Reg::InstrPointer, 0x1000);
        tracee.systrap_size = 4;
        tracee.restore_original_regs = true;
        tracee.restart_how = PTRACE_CONT;

        register_chained_syscall(&mut tracee, Sysnum::read, [0; 6]).unwrap();
        chain_next_syscall(&mut tracee);

        assert_eq!(
            tracee.peek_reg(RegVersion::Current, Reg::InstrPointer),
            0x0ffc
        );
        assert!(!tracee.restore_original_regs);
        assert_eq!(tracee.restart_how, PTRACE_SYSCALL);
    }

    #[test]
    fn chain_next_wraps_the_instruction_pointer() {
        let mut tracee = tracee();
        tracee.poke_reg(Reg::InstrPointer, 2);
        tracee.systrap_size = 4;
        register_chained_syscall(&mut tracee, Sysnum::read, [0; 6]).unwrap();
        chain_next_syscall(&mut tracee);
        assert_eq!(
            tracee.peek_reg(RegVersion::Current, Reg::InstrPointer),
            Word::MAX - 1
        );
    }

    #[test]
    fn poke_reg_writes_the_current_bank() {
        let mut tracee = tracee();
        tracee.regs[RegVersion::Original as usize].set(Reg::SysArg1, 7);
        tracee.poke_reg(Reg::SysArg1, 9);
        assert_eq!(tracee.peek_reg(RegVersion::Current, Reg::SysArg1), 9);
        assert_eq!(tracee.peek_reg(RegVersion::Original, Reg::SysArg1), 7);
    }

    #[test]
    #[should_panic]
    fn chain_next_requires_an_allocated_chain() {
        // The C asserts tracee->chain.syscalls != NULL.
        chain_next_syscall(&mut tracee());
    }
}
