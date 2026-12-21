//! Port of `tracee/reg.c`: the register bank of a tracee.
//!
//! The C keeps two banks of raw `struct user_regs_struct` (CURRENT and
//! ORIGINAL, plus ORIGINAL_SECCOMP_REWRITE) and reads/writes individual
//! registers through an `offsetof()` table per architecture.  Here a bank is
//! an explicit [`RegBank`] per architecture and the "offset table" is the
//! match in [`RegBank::slot_mut`] / [`RegBank::slot`], so the same accessor
//! works for a native tracee and for a 32-bit tracee running on a 64-bit
//! kernel (the C's `is_32on64_mode()` path, which uses a second offset table
//! on x86_64 and arm64).
//!
//! `fetch_regs`/`push_specific_regs` are the only parts that talk to the
//! kernel (`ptrace(2)`); they are behind [`RegisterIo`] so the logic (the
//! restore-from-ORIGINAL dance, the sysnum handling, the 32-on-64 masking) is
//! testable without a tracee.

#![forbid(unsafe_code)]

use core::fmt;

/// `word_t`.
pub type Word = u64;

/// `SYSTRAP_SIZE` per architecture.
pub const SYSTRAP_SIZE_X86_64: u64 = 2;
/// `SYSTRAP_SIZE` on 32-bit x86: `int $0x80` is 2 bytes, `sysenter` 7.
pub const SYSTRAP_SIZE_X86: u64 = 2;
/// `SYSTRAP_SIZE` on ARM EABI (thumb instructions are 2 bytes).
pub const SYSTRAP_SIZE_ARM: u64 = 4;
/// `SYSTRAP_SIZE` on AArch64.
pub const SYSTRAP_SIZE_ARM64: u64 = 4;

/// `PSR_MODE32_BIT`: the AArch64 pstate bit saying the process is AArch32.
pub const PSR_MODE32_BIT: u64 = 0x10;

/// `NT_PRSTATUS` (the `ptrace(2)` regset of the general purpose registers).
pub const NT_PRSTATUS: u64 = 1;
/// `NT_ARM_SYSTEM_CALL`: the arm64 regset holding the syscall number.
pub const NT_ARM_SYSTEM_CALL: u64 = 0x404;

/// `Reg`, the `SYSARG_*` names of `tracee/reg.h`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Reg {
    /// `SYSARG_NUM`.
    Num,
    /// `SYSARG_1`.
    Arg1,
    /// `SYSARG_2`.
    Arg2,
    /// `SYSARG_3`.
    Arg3,
    /// `SYSARG_4`.
    Arg4,
    /// `SYSARG_5`.
    Arg5,
    /// `SYSARG_6`.
    Arg6,
    /// `SYSARG_RESULT`.
    Result,
    /// `STACK_POINTER`.
    StackPointer,
    /// `INSTR_POINTER`.
    InstrPointer,
    /// `RTLD_FINI`.
    RtldFini,
    /// `STATE_FLAGS`.
    StateFlags,
    /// `USERARG_1`.
    UserArg1,
}

/// The registers of a bank, by the `Reg` names: `None` when the
/// architecture has no such register (`RTLD_FINI`/`STATE_FLAGS` are x86
/// only).
pub const REGS: &[Reg] = &[
    Reg::Num,
    Reg::Arg1,
    Reg::Arg2,
    Reg::Arg3,
    Reg::Arg4,
    Reg::Arg5,
    Reg::Arg6,
    Reg::Result,
    Reg::StackPointer,
    Reg::InstrPointer,
    Reg::RtldFini,
    Reg::StateFlags,
    Reg::UserArg1,
];

/// `RegVersion`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RegVersion {
    /// `CURRENT`.
    Current,
    /// `ORIGINAL`.
    Original,
    /// `MODIFIED`.
    Modified,
    /// `ORIGINAL_SECCOMP_REWRITE`.
    OriginalSeccompRewrite,
}

/// `NB_REG_VERSION`.
pub const NB_REG_VERSION: usize = 4;

impl RegVersion {
    /// The array index of this version, as the C enum.
    pub fn index(self) -> usize {
        match self {
            RegVersion::Current => 0,
            RegVersion::Original => 1,
            RegVersion::Modified => 2,
            RegVersion::OriginalSeccompRewrite => 3,
        }
    }
}

/// The architectures the C's `reg_offset` tables exist for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Arch {
    X86_64,
    X86,
    ArmEabi,
    Arm64,
    Sh4,
}

/// One register bank, per architecture.
///
/// x86_64 keeps the 64-bit layout and the 32-bit layout in the same struct
/// (the C's `reg_offset`/`reg_offset_x86` chosen by `cs == 0x23`), and arm64
/// the AArch64 bank and the AArch32 one (`reg_offset`/`reg_offset_armeabi`
/// chosen by `is_aarch32_regs()`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct RegBank {
    /// The architecture of the bank.
    pub arch: Arch,
    /// Whether the bank is a 32-bit process on a 64-bit kernel, i.e. the C's
    /// `is_32on64_mode()` (x86_64 `cs == 0x23`, AArch64 process in AArch32
    /// state, ...).
    pub is_32on64_mode: bool,
    /// `struct user_regs_struct`: on x86_64 the 27 64-bit words of the
    /// kernel struct, on arm64 its 34 words; on the 32-bit architectures
    /// the 18/21 words of their struct.
    pub regs: [Word; REG_BANK_WORDS],
}

/// The size of the biggest `struct user_regs_struct`: arm64 has
/// `regs[31]`, `sp`, `pc`, `pstate` (34 words), x86_64 has 27.
pub const REG_BANK_WORDS: usize = 34;

impl Default for RegBank {
    fn default() -> Self {
        RegBank::new(Arch::X86_64)
    }
}

impl RegBank {
    /// A zeroed bank of `arch`.
    pub fn new(arch: Arch) -> Self {
        RegBank {
            arch,
            is_32on64_mode: false,
            regs: [0; REG_BANK_WORDS],
        }
    }

    /// The size of the C's `word_t` for this architecture's build: 8 on the
    /// 64-bit hosts (x86_64, arm64), 4 on the 32-bit ones.
    fn host_word_size(&self) -> usize {
        match self.arch {
            Arch::X86_64 | Arch::Arm64 => 8,
            Arch::X86 | Arch::ArmEabi | Arch::Sh4 => 4,
        }
    }

    /// One byte of the raw register image.
    fn byte(&self, index: usize) -> u8 {
        self.regs[index / 8].to_ne_bytes()[index % 8]
    }

    /// Set one byte of the raw register image.
    fn set_byte(&mut self, index: usize, value: u8) {
        let mut bytes = self.regs[index / 8].to_ne_bytes();
        bytes[index % 8] = value;
        self.regs[index / 8] = u64::from_ne_bytes(bytes);
    }

    /// The C's `*(word_t *) (image + offset)`: `size` bytes read as an
    /// integer of that size.
    fn raw_word(&self, offset: usize, size: usize) -> Word {
        let mut bytes = [0u8; 8];
        for (i, byte) in bytes.iter_mut().take(size).enumerate() {
            *byte = self.byte(offset + i);
        }
        if size == 4 {
            u32::from_ne_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as Word
        } else {
            u64::from_ne_bytes(bytes)
        }
    }

    /// Write `size` bytes at `offset`, as the C's `*(word_t *) ... = value`
    /// (or `*(uint32_t *) ... = value` in 32-on-64 mode).
    fn set_raw_word(&mut self, offset: usize, value: Word, size: usize) {
        let mut bytes = value.to_ne_bytes();
        if size == 4 {
            bytes[..4].copy_from_slice(&(value as u32).to_ne_bytes());
        }
        for (i, byte) in bytes.iter().take(size).enumerate() {
            self.set_byte(offset + i, *byte);
        }
    }

    /// The byte offset of `reg` in the raw `struct user_regs_struct` image,
    /// or None when the architecture has no such register (the C's offset
    /// table entry is 0, i.e. a register the arch does not have shares
    /// nothing: `RTLD_FINI`/`STATE_FLAGS` are only meaningful on x86).
    ///
    /// As in the C, these are byte offsets: the AArch32 layout packs 32-bit
    /// registers, so an odd one starts in the middle of a host word.
    pub fn slot(&self, reg: Reg) -> Option<usize> {
        match self.arch {
            Arch::X86_64 => {
                // struct user_regs_struct { r15, r14, r13, r12, rbp, rbx,
                // r11, r10, r9, r8, rax, rcx, rdx, rsi, rdi, orig_rax,
                // rip, cs, eflags, rsp, ss, fs_base, gs_base, ds, es, fs, gs }
                //
                // The x86 (32-bit) layout inside the same struct, used when
                // cs == 0x23 (not for x32, which keeps the native one):
                // ebx=rbx, ecx=rcx, edx=rdx, esi=rsi, edi=rdi, ebp=rbp,
                // eax=rax, orig_eax=orig_rax, esp=rsp, eip=rip.
                let w = |index: usize| index * 8;
                // struct user_regs_struct: cs is word 17.
                let i386 = self.regs[17] == 0x23;
                match reg {
                    Reg::Num => Some(w(15)),
                    Reg::Arg1 => Some(w(if i386 { 5 } else { 14 })),
                    Reg::Arg2 => Some(w(if i386 { 11 } else { 13 })),
                    Reg::Arg3 => Some(w(12)),
                    Reg::Arg4 => Some(w(if i386 { 13 } else { 7 })),
                    // x86_64: arg5 is r8 (word 9), arg6 is r9 (word 8).
                    Reg::Arg5 => Some(w(if i386 { 14 } else { 9 })),
                    Reg::Arg6 => Some(w(if i386 { 4 } else { 8 })),
                    Reg::Result => Some(w(10)),
                    Reg::StackPointer => Some(w(19)),
                    Reg::InstrPointer => Some(w(16)),
                    Reg::RtldFini => Some(w(12)),
                    Reg::StateFlags => Some(w(18)),
                    Reg::UserArg1 => Some(w(if i386 { 10 } else { 14 })),
                }
            }
            Arch::X86 => {
                // struct user_regs_struct { ebx, ecx, edx, esi, edi, ebp,
                // eax, xds, xes, xfs, xgs, orig_eax, eip, xcs, eflags, esp, xss }
                let w = |index: usize| index * 4;
                match reg {
                    Reg::Num => Some(w(11)),
                    Reg::Arg1 => Some(w(0)),
                    Reg::Arg2 => Some(w(1)),
                    Reg::Arg3 => Some(w(2)),
                    Reg::Arg4 => Some(w(3)),
                    Reg::Arg5 => Some(w(4)),
                    Reg::Arg6 => Some(w(5)),
                    Reg::Result => Some(w(6)),
                    Reg::StackPointer => Some(w(15)),
                    Reg::InstrPointer => Some(w(12)),
                    Reg::RtldFini => Some(w(2)),
                    Reg::StateFlags => Some(w(14)),
                    Reg::UserArg1 => Some(w(6)),
                }
            }
            Arch::ArmEabi => {
                // struct user_regs { uregs[18] }: uregs[7] is the syscall
                // number, uregs[0..6] the arguments, uregs[13] the stack
                // pointer, uregs[15] the instruction pointer.
                let w = |index: usize| index * 4;
                match reg {
                    Reg::Num => Some(w(7)),
                    Reg::Arg1 => Some(w(0)),
                    Reg::Arg2 => Some(w(1)),
                    Reg::Arg3 => Some(w(2)),
                    Reg::Arg4 => Some(w(3)),
                    Reg::Arg5 => Some(w(4)),
                    Reg::Arg6 => Some(w(5)),
                    Reg::Result => Some(w(0)),
                    Reg::StackPointer => Some(w(13)),
                    Reg::InstrPointer => Some(w(15)),
                    Reg::RtldFini => None,
                    Reg::StateFlags => None,
                    Reg::UserArg1 => Some(w(0)),
                }
            }
            Arch::Arm64 => {
                if self.is_32on64_mode {
                    // The AArch32 bank (reg_offset_armeabi): the ARM EABI
                    // layout of 32-bit words, packed in the same struct.
                    let w = |index: usize| index * 4;
                    match reg {
                        Reg::Num => Some(w(7)),
                        Reg::Arg1 => Some(w(0)),
                        Reg::Arg2 => Some(w(1)),
                        Reg::Arg3 => Some(w(2)),
                        Reg::Arg4 => Some(w(3)),
                        Reg::Arg5 => Some(w(4)),
                        Reg::Arg6 => Some(w(5)),
                        Reg::Result => Some(w(0)),
                        Reg::StackPointer => Some(w(13)),
                        Reg::InstrPointer => Some(w(15)),
                        Reg::RtldFini => None,
                        Reg::StateFlags => None,
                        Reg::UserArg1 => Some(w(0)),
                    }
                } else {
                    // struct user_regs_struct { regs[31], sp, pc, pstate }.
                    let w = |index: usize| index * 8;
                    match reg {
                        Reg::Num => Some(w(8)),
                        Reg::Arg1 => Some(w(0)),
                        Reg::Arg2 => Some(w(1)),
                        Reg::Arg3 => Some(w(2)),
                        Reg::Arg4 => Some(w(3)),
                        Reg::Arg5 => Some(w(4)),
                        Reg::Arg6 => Some(w(5)),
                        Reg::Result => Some(w(0)),
                        Reg::StackPointer => Some(w(31)),
                        Reg::InstrPointer => Some(w(32)),
                        Reg::RtldFini => None,
                        Reg::StateFlags => None,
                        Reg::UserArg1 => Some(w(0)),
                    }
                }
            }
            Arch::Sh4 => {
                // struct user_regs_struct { regs[16], pc, pr, sr, gbr, ... }
                let w = |index: usize| index * 4;
                match reg {
                    Reg::Num => Some(w(3)),
                    Reg::Arg1 => Some(w(4)),
                    Reg::Arg2 => Some(w(5)),
                    Reg::Arg3 => Some(w(6)),
                    Reg::Arg4 => Some(w(7)),
                    Reg::Arg5 => Some(w(0)),
                    Reg::Arg6 => Some(w(1)),
                    Reg::Result => Some(w(0)),
                    Reg::StackPointer => Some(w(15)),
                    Reg::InstrPointer => Some(w(16)),
                    Reg::RtldFini => None,
                    Reg::StateFlags => None,
                    Reg::UserArg1 => None,
                }
            }
        }
    }

    /// The *cached* value of `reg`, as the C's `peek_reg()`: only the 32 least
    /// significant bits when running a 32-bit process on a 64-bit kernel.
    ///
    /// The C masks an arm64 bank by its own layout (`is_aarch32_regs`); the
    /// x86_64 mask is the CURRENT bank's, which [`Tracee::peek_reg`] applies.
    pub fn peek_reg(&self, reg: Reg) -> Word {
        let offset = self
            .slot(reg)
            .expect("the C's REG() for an undefined register reads offset 0");
        let result = self.raw_word(offset, self.host_word_size());
        if self.is_32on64_mode {
            result & 0xffff_ffff
        } else {
            result
        }
    }

    /// Set the *cached* value of `reg`, as the C's `poke_reg()`: a no-op when
    /// the value is unchanged, and a 32-bit write in 32-on-64 mode (arm64;
    /// x86_64 writes the whole word).  Returns whether the bank changed (the
    /// C's `_regs_were_changed`).
    pub fn poke_reg(&mut self, reg: Reg, value: Word) -> bool {
        if self.peek_reg(reg) == value {
            return false;
        }
        let offset = self
            .slot(reg)
            .expect("the C's REG() for an undefined register writes offset 0");
        let size = if self.arch == Arch::Arm64 && self.is_32on64_mode {
            4
        } else {
            self.host_word_size()
        };
        self.set_raw_word(offset, value, size);
        true
    }

    /// `sizeof_word(tracee)` for this bank: half the host word for a 32-bit
    /// process on a 64-bit kernel, the host word otherwise.
    pub fn sizeof_word(&self) -> usize {
        if self.is_32on64_mode {
            self.host_word_size() / 2
        } else {
            self.host_word_size()
        }
    }

    /// `get_systrap_size()`: the size of the trapped instruction, 2 on ARM
    /// thumb and AArch32, the architecture's `SYSTRAP_SIZE` otherwise.
    pub fn get_systrap_size(&self) -> u64 {
        match self.arch {
            Arch::ArmEabi => {
                // ARM_cpsr & PSR_T_BIT: the state flags word is uregs[16]
                // (cpsr) on ARM EABI, bit 5 is the Thumb bit.
                let cpsr = self.raw_word(16 * 4, self.host_word_size());
                if cpsr & (1 << 5) != 0 {
                    2
                } else {
                    SYSTRAP_SIZE_ARM
                }
            }
            Arch::Arm64 => {
                // is_32on64_mode() && ((unsigned char *) &regs)[0x40] & 0x20:
                // 0x40 is the byte of cpsr (32-bit word 16) in the AArch32
                // layout, bit 5 is the Thumb bit.
                if self.is_32on64_mode && (self.raw_word(0x40, 4) & 0x20) != 0 {
                    2
                } else {
                    SYSTRAP_SIZE_ARM64
                }
            }
            Arch::X86_64 => SYSTRAP_SIZE_X86_64,
            Arch::X86 => SYSTRAP_SIZE_X86,
            Arch::Sh4 => 2,
        }
    }
}

/// `Tracee`: the register banks plus the flags `push_specific_regs()` looks
/// at.
#[derive(Clone, Debug)]
pub struct Tracee {
    /// `_regs[NB_REG_VERSION]`.
    pub regs: [RegBank; NB_REG_VERSION],
    /// `tracee->is_aarch32`: the ABI of the new program, which the register
    /// banks cannot tell during an execve(2) (set at its exit, inherited by a
    /// fork).  `get_abi()` reads it on arm64.
    pub is_aarch32: bool,
    /// `_regs_were_changed`.
    pub regs_were_changed: bool,
    /// `restore_original_regs`.
    pub restore_original_regs: bool,
    /// `restore_original_regs_after_seccomp_event`.
    pub restore_original_regs_after_seccomp_event: bool,
    /// `restore_regs_at_first_stop`.
    pub restore_regs_at_first_stop: bool,
    /// `vpid`, for the messages.
    pub vpid: u64,
    /// `verbose`.
    pub verbose: i32,
}

impl Tracee {
    /// A tracee with three zeroed banks of `arch`.
    pub fn new(arch: Arch) -> Self {
        Tracee {
            regs: [RegBank::new(arch); NB_REG_VERSION],
            is_aarch32: false,
            regs_were_changed: false,
            restore_original_regs: false,
            restore_original_regs_after_seccomp_event: false,
            restore_regs_at_first_stop: false,
            vpid: 0,
            verbose: 0,
        }
    }

    /// The bank of `version`.
    pub fn bank(&self, version: RegVersion) -> &RegBank {
        &self.regs[version.index()]
    }

    /// The bank of `version`, mutably.
    pub fn bank_mut(&mut self, version: RegVersion) -> &mut RegBank {
        &mut self.regs[version.index()]
    }

    /// `is_32on64_mode(tracee)`: whether the CURRENT bank holds a 32-bit
    /// process on a 64-bit kernel.
    pub fn is_32on64_mode(&self) -> bool {
        self.bank(RegVersion::Current).is_32on64_mode
    }

    /// `sizeof_word(tracee)`: 4 for a 32-bit process on a 64-bit kernel, the
    /// host word otherwise.
    pub fn sizeof_word(&self) -> usize {
        self.bank(RegVersion::Current).sizeof_word()
    }

    /// `get_abi(tracee)`: the ABI of the syscall being translated.  The ABI
    /// changes with a syscall (execve typically) but only once it has *fully*
    /// returned: the ORIGINAL bank, or `is_aarch32` on arm64, which the
    /// execve exit updates.
    pub fn abi(&self) -> abi_rs::Abi {
        let bank = self.bank(RegVersion::Original);
        let arch = match bank.arch {
            Arch::X86_64 => abi_rs::Arch::X86_64,
            Arch::Arm64 => abi_rs::Arch::Arm64,
            _ => abi_rs::Arch::Other,
        };
        abi_rs::get_abi(
            arch,
            abi_rs::AbiContext {
                // struct user_regs_struct: cs, ds on x86_64.
                original: abi_rs::RegBank {
                    cs: bank.regs[17],
                    ds: bank.regs[23],
                    pstate: bank.regs[33],
                },
                is_aarch32: self.is_aarch32,
            },
        )
    }

    /// `tracee->is_aarch32 = is_aarch32_regs(tracee, CURRENT)` at the execve
    /// exit (the C does it under `ARCH_ARM64` only).
    pub fn update_is_aarch32(&mut self) {
        if self.bank(RegVersion::Current).arch == Arch::Arm64 {
            self.is_aarch32 = self.is_32on64_mode();
        }
    }

    /// `peek_reg(tracee, version, reg)`.
    pub fn peek_reg(&self, version: RegVersion, reg: Reg) -> Word {
        assert!(version.index() < NB_REG_VERSION);
        let bank = self.bank(version);
        let offset = bank.slot(reg).expect("the C's REG() reads offset 0");
        let result = bank.raw_word(offset, bank.host_word_size());
        // Use only the 32 least significant bits when running a 32-bit
        // process on a 64-bit kernel.  The banks of a tracee may differ while
        // execve(2) changes its mode: on arm64 each bank tells its own
        // layout (is_aarch32_regs(tracee, version)), elsewhere the CURRENT
        // one decides for all of them (is_32on64_mode(tracee)).
        let mask = match bank.arch {
            Arch::Arm64 => bank.is_32on64_mode,
            _ => self.bank(RegVersion::Current).is_32on64_mode,
        };
        if mask { result & 0xFFFF_FFFF } else { result }
    }

    /// `poke_reg(tracee, reg, value)`: writes the CURRENT bank.
    pub fn poke_reg(&mut self, reg: Reg, value: Word) {
        if self.bank_mut(RegVersion::Current).poke_reg(reg, value) {
            self.regs_were_changed = true;
        }
    }

    /// `save_current_regs(tracee, version)`.
    pub fn save_current_regs(&mut self, version: RegVersion) {
        if version == RegVersion::Original {
            self.regs_were_changed = false;
        }
        let current = self.regs[RegVersion::Current.index()];
        self.regs[version.index()] = current;
    }

    /// `copy_current_to_original_regs()` (`memcpy(&_regs[ORIGINAL],
    /// &_regs[CURRENT])` without the `_regs_were_changed` reset).
    pub fn copy_current_to_original_regs(&mut self) {
        let current = self.regs[RegVersion::Current.index()];
        self.regs[RegVersion::Original.index()] = current;
    }

    /// `memcpy(&_regs[CURRENT], &_regs[ORIGINAL], ...)`.
    pub fn copy_original_to_current_regs(&mut self) {
        let original = self.regs[RegVersion::Original.index()];
        self.regs[RegVersion::Current.index()] = original;
    }

    /// The registers to restore from at the end of a syscall, as
    /// `push_specific_regs()` decides: ORIGINAL, or
    /// ORIGINAL_SECCOMP_REWRITE after a seccomp rewrite (and it clears the
    /// flag).
    pub fn take_restore_from(&mut self) -> Option<RegVersion> {
        if !self.restore_original_regs {
            return None;
        }
        if self.restore_original_regs_after_seccomp_event {
            self.restore_original_regs_after_seccomp_event = false;
            Some(RegVersion::OriginalSeccompRewrite)
        } else {
            Some(RegVersion::Original)
        }
    }

    /// The register restore half of `push_specific_regs()`: when
    /// `restore_original_regs` is set, copy SYSARG_NUM..SYSARG_6 and the stack
    /// pointer back from the saved bank into CURRENT.
    ///
    /// The C skips the sysarg registers that alias the result register except
    /// on x86, where it restores them all (see the `RESTORE` macro).
    pub fn restore_regs(&mut self) {
        let Some(restore_from) = self.take_restore_from() else {
            return;
        };
        let arch = self.regs[RegVersion::Current.index()].arch;
        let saved = self.regs[restore_from.index()];
        let current = &mut self.regs[RegVersion::Current.index()];
        let on_x86 = matches!(arch, Arch::X86 | Arch::X86_64);
        let result_slot = current.slot(Reg::Result);
        let restore = |current: &mut RegBank, reg: Reg| {
            if (on_x86 || current.slot(reg) != result_slot)
                && let Some(offset) = current.slot(reg)
            {
                // The C: REG(CURRENT, reg) = REG(restore_from, reg).
                let value = saved.raw_word(
                    saved.slot(reg).expect("the C's REG() reads offset 0"),
                    saved.host_word_size(),
                );
                current.set_raw_word(offset, value, current.host_word_size());
            }
        };
        restore(current, Reg::Num);
        restore(current, Reg::Arg1);
        restore(current, Reg::Arg2);
        restore(current, Reg::Arg3);
        restore(current, Reg::Arg4);
        restore(current, Reg::Arg5);
        restore(current, Reg::Arg6);
        restore(current, Reg::StackPointer);
    }

    /// Whether `push_specific_regs()` would push anything.
    pub fn needs_push(&self) -> bool {
        self.regs_were_changed
            || (self.restore_original_regs && self.restore_original_regs_after_seccomp_event)
    }

    /// The syscall number to write through the architecture's dedicated
    /// mechanism, when the kernel does not take it from the pushed register
    /// file: arm64's `NT_ARM_SYSTEM_CALL` regset and ARM EABI's
    /// `PTRACE_SET_SYSCALL`. Returns `Some(current)` when `including_sysnum`
    /// and CURRENT differs from ORIGINAL (the C's condition), on those two
    /// architectures only.
    pub fn sysnum_regset(&self, including_sysnum: bool) -> Option<Word> {
        let current = self.bank(RegVersion::Current);
        if !matches!(current.arch, Arch::Arm64 | Arch::ArmEabi) {
            return None;
        }
        let current_sysnum = current.peek_reg(Reg::Num);
        if including_sysnum && current_sysnum != self.peek_reg(RegVersion::Original, Reg::Num) {
            Some(current_sysnum)
        } else {
            None
        }
    }

    /// `restore_child_regs_after_seccomp(child)`: give a child stopped for the
    /// first time the registers its parent had before PRoot rewrote the
    /// syscall that created it.  `fetch` loads the child's current bank.
    ///
    /// Returns whether the registers were restored (the C's `push_specific_regs(child,
    /// false) < 0` success), and logs like the C's `VERBOSE(child, 1, ...)`
    /// when `io` fails.
    pub fn restore_child_regs_after_seccomp(&mut self, io: &mut dyn RegisterIo) -> bool {
        if !self.restore_regs_at_first_stop {
            return true;
        }
        self.restore_regs_at_first_stop = false;

        if io.fetch_regs(self).is_err() {
            self.verbose_note("can't restore the registers of a new child");
            return false;
        }

        let result_slot = self.bank(RegVersion::Current).slot(Reg::Result);
        for reg in [
            Reg::Num,
            Reg::Arg1,
            Reg::Arg2,
            Reg::Arg3,
            Reg::Arg4,
            Reg::Arg5,
            Reg::Arg6,
        ] {
            // On ARM, SYSARG_1 is also the result register.
            if self.bank(RegVersion::Current).slot(reg) != result_slot {
                let value = self.peek_reg(RegVersion::OriginalSeccompRewrite, reg);
                self.poke_reg(reg, value);
            }
        }

        if io.push_specific_regs(self, false).is_err() {
            self.verbose_note("can't restore the registers of a new child");
            return false;
        }
        true
    }

    /// The C's `VERBOSE(tracee, 1, ...)`: only when `verbose >= 1`.
    fn verbose_note(&self, message: &str) {
        if self.verbose >= 1 {
            let _ = self.print_current_regs(&format!("vpid {}: {message}", self.vpid), 1);
        }
    }

    /// `print_current_regs(tracee, verbose_level, message)`: formats like the
    /// C's `note()` call.  Returns None when `verbose < verbose_level`.
    pub fn print_current_regs(&self, message: &str, verbose_level: i32) -> Option<String> {
        if self.verbose < verbose_level {
            return None;
        }
        let current = self.bank(RegVersion::Current);
        Some(format!(
            "vpid {}: {}: {}(0x{:x}, 0x{:x}, 0x{:x}, 0x{:x}, 0x{:x}, 0x{:x}) = 0x{:x} [0x{:x}, {}]",
            self.vpid,
            message,
            format_sysnum(current.peek_reg(Reg::Num)),
            current.peek_reg(Reg::Arg1),
            current.peek_reg(Reg::Arg2),
            current.peek_reg(Reg::Arg3),
            current.peek_reg(Reg::Arg4),
            current.peek_reg(Reg::Arg5),
            current.peek_reg(Reg::Arg6),
            current.peek_reg(Reg::Result),
            current.peek_reg(Reg::StackPointer),
            0,
        ))
    }
}

/// `stringify_sysnum()` without the sysnum table: the C prints the PR_*
/// name, this crate does not own the table, so the raw number is enough to
/// identify the syscall (the caller has `sysnum-rs`).
fn format_sysnum(sysnum: Word) -> String {
    format!("syscall#{sysnum}")
}

/// A fmt of the bank as the C would print it: `SYSARG_NUM(...) = result`.
impl fmt::Display for RegBank {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{:?}(0x{:x}, 0x{:x}, 0x{:x}, 0x{:x}, 0x{:x}, 0x{:x}) = 0x{:x}",
            self.arch,
            self.peek_reg(Reg::Arg1),
            self.peek_reg(Reg::Arg2),
            self.peek_reg(Reg::Arg3),
            self.peek_reg(Reg::Arg4),
            self.peek_reg(Reg::Arg5),
            self.peek_reg(Reg::Arg6),
            self.peek_reg(Reg::Result),
        )
    }
}

/// The `ptrace(2)` side of `tracee/reg.c`: `fetch_regs()` and
/// `push_specific_regs()`, implemented by the real process (a `ptrace`
/// wrapper) or by a test double.
pub trait RegisterIo {
    /// `fetch_regs(tracee)`: load CURRENT from the process.  An error is the
    /// C's -errno.
    fn fetch_regs(&mut self, tracee: &mut Tracee) -> Result<(), i32>;

    /// `push_specific_regs(tracee, including_sysnum)`.  An error is the C's
    /// -errno.
    fn push_specific_regs(
        &mut self,
        tracee: &mut Tracee,
        including_sysnum: bool,
    ) -> Result<(), i32>;
}

/// `push_regs(tracee)`.
pub fn push_regs(io: &mut dyn RegisterIo, tracee: &mut Tracee) -> Result<(), i32> {
    io.push_specific_regs(tracee, true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct FakeIo {
        fetched: usize,
        pushed: Vec<bool>,
        fail_fetch: bool,
        fail_push: bool,
    }

    impl RegisterIo for FakeIo {
        fn fetch_regs(&mut self, _tracee: &mut Tracee) -> Result<(), i32> {
            if self.fail_fetch {
                return Err(-1);
            }
            self.fetched += 1;
            Ok(())
        }
        fn push_specific_regs(
            &mut self,
            _tracee: &mut Tracee,
            including_sysnum: bool,
        ) -> Result<(), i32> {
            if self.fail_push {
                return Err(-1);
            }
            self.pushed.push(including_sysnum);
            Ok(())
        }
    }

    #[test]
    fn peek_poke_roundtrip() {
        let mut tracee = Tracee::new(Arch::X86_64);
        assert!(!tracee.bank(RegVersion::Current).peek_reg(Reg::Arg1).eq(&1));
        tracee.poke_reg(Reg::Arg1, 1);
        assert!(tracee.regs_were_changed);
        assert_eq!(tracee.peek_reg(RegVersion::Current, Reg::Arg1), 1);
        // A second identical poke does not mark the bank changed.
        tracee.regs_were_changed = false;
        tracee.poke_reg(Reg::Arg1, 1);
        assert!(!tracee.regs_were_changed);
    }

    #[test]
    fn x86_arguments_alias_as_the_c() {
        let mut bank = RegBank::new(Arch::X86);
        bank.poke_reg(Reg::Arg1, 0x11);
        // On x86 SYSARG_RESULT is eax and SYSARG_1 is ebx: different slots.
        assert_eq!(bank.peek_reg(Reg::Arg1), 0x11);
        assert_eq!(bank.peek_reg(Reg::Result), 0);
        bank.poke_reg(Reg::Result, 0x22);
        assert_eq!(bank.peek_reg(Reg::Result), 0x22);
        // SYSARG_NUM is orig_eax (11), not eax.
        assert_eq!(bank.slot(Reg::Num), Some(11 * 4));
        assert_eq!(bank.slot(Reg::Result), Some(6 * 4));
        bank.poke_reg(Reg::Num, 7);
        assert_eq!(bank.peek_reg(Reg::Num), 7);
        // USERARG_1 is eax.
        assert_eq!(bank.slot(Reg::UserArg1), bank.slot(Reg::Result));
    }

    #[test]
    fn arm64_aarch32_bank_uses_the_32bit_layout() {
        let mut bank = RegBank::new(Arch::Arm64);
        bank.is_32on64_mode = true;
        // The 32-bit bank is a sequence of 32-bit words: uregs[0] is at
        // byte 0.
        bank.poke_reg(Reg::Arg1, 0x1234_5678);
        assert_eq!(bank.regs[0] & 0xffff_ffff, 0x1234_5678);
        // In 32-bit mode only the low half is visible.
        assert_eq!(bank.peek_reg(Reg::Arg1), 0x1234_5678);
        // The offsets are byte offsets of the packed ARM EABI layout:
        // uregs[13] (sp) at byte 52, uregs[15] (pc) at 60, uregs[7] (the
        // syscall number) at 28.
        assert_eq!(bank.slot(Reg::StackPointer), Some(13 * 4));
        assert_eq!(bank.slot(Reg::InstrPointer), Some(15 * 4));
        assert_eq!(bank.slot(Reg::Num), Some(7 * 4));
        // An odd register lives in the upper half of a host word: writing
        // the syscall number keeps the neighbouring register.
        bank.poke_reg(Reg::Arg6, 0xaaaa_aaaa);
        bank.poke_reg(Reg::Num, 0x11);
        assert_eq!(bank.peek_reg(Reg::Num), 0x11);
        assert_eq!(bank.peek_reg(Reg::Arg6), 0xaaaa_aaaa);
    }

    #[test]
    fn masks_the_result_in_32on64_mode() {
        let mut bank = RegBank::new(Arch::X86_64);
        bank.is_32on64_mode = true;
        // An i386 tracee: cs == 0x23.
        bank.regs[17] = 0x23;
        // In 32-bit mode SYSARG_1 is rbx (the C's reg_offset_x86), at byte
        // 40 (word 5).
        assert_eq!(bank.slot(Reg::Arg1), Some(5 * 8));
        bank.regs[5] = 0xffff_ffff_0000_0001;
        assert_eq!(bank.peek_reg(Reg::Arg1), 1);
        // x86_64 writes the whole host word (only arm64 writes 32 bits in
        // 32-on-64 mode), and the x86 mask is applied on read.
        bank.poke_reg(Reg::Arg1, 0x2);
        assert_eq!(bank.regs[5], 0x2);
    }

    #[test]
    fn save_current_regs_resets_the_flag_for_original() {
        let mut tracee = Tracee::new(Arch::X86_64);
        tracee.poke_reg(Reg::Arg1, 3);
        assert!(tracee.regs_were_changed);
        tracee.save_current_regs(RegVersion::Original);
        assert!(!tracee.regs_were_changed);
        assert_eq!(tracee.peek_reg(RegVersion::Original, Reg::Arg1), 3);
        // Saving into ORIGINAL_SECCOMP_REWRITE keeps the flag.
        tracee.regs_were_changed = true;
        tracee.save_current_regs(RegVersion::OriginalSeccompRewrite);
        assert!(tracee.regs_were_changed);
    }

    #[test]
    fn push_restores_from_original_after_a_seccomp_rewrite() {
        let mut tracee = Tracee::new(Arch::X86_64);
        tracee.poke_reg(Reg::Arg2, 0x22);
        tracee.save_current_regs(RegVersion::OriginalSeccompRewrite);
        // The rewrite changed SYSARG_2 in CURRENT.
        tracee.poke_reg(Reg::Arg2, 0x99);
        tracee.restore_original_regs = true;
        tracee.restore_original_regs_after_seccomp_event = true;

        tracee.restore_regs();

        assert_eq!(tracee.peek_reg(RegVersion::Current, Reg::Arg2), 0x22);
        assert!(!tracee.restore_original_regs_after_seccomp_event);
    }

    #[test]
    fn push_restores_all_x86_regs_but_skips_the_result_alias_on_arm() {
        // arm64: SYSARG_1 and SYSARG_RESULT are both regs[0].
        let mut tracee = Tracee::new(Arch::Arm64);
        tracee.bank_mut(RegVersion::Current).regs[0] = 0xaa;
        tracee.bank_mut(RegVersion::Original).regs[0] = 0xbb;
        tracee.restore_original_regs = true;
        tracee.restore_regs();
        // SYSARG_1 is skipped (aliases the result), so CURRENT keeps 0xaa.
        assert_eq!(tracee.bank(RegVersion::Current).regs[0], 0xaa);

        // x86: SYSARG_1 (ebx) does not alias the result (eax), and all are
        // restored.
        let mut tracee = Tracee::new(Arch::X86);
        tracee.bank_mut(RegVersion::Current).regs[0] = 0xaa;
        tracee.bank_mut(RegVersion::Original).regs[0] = 0xbb;
        tracee.restore_original_regs = true;
        tracee.restore_regs();
        assert_eq!(tracee.bank(RegVersion::Current).regs[0], 0xbb);
    }

    #[test]
    fn restore_child_regs() {
        let mut tracee = Tracee::new(Arch::X86_64);
        tracee.restore_regs_at_first_stop = true;
        tracee.bank_mut(RegVersion::OriginalSeccompRewrite).regs[14] = 0x55;
        tracee.bank_mut(RegVersion::Current).regs[14] = 0x00;
        let mut io = FakeIo::default();
        assert!(tracee.restore_child_regs_after_seccomp(&mut io));
        assert_eq!(tracee.bank(RegVersion::Current).regs[14], 0x55);
        assert_eq!(io.fetched, 1);
        assert_eq!(io.pushed, vec![false]);
        assert!(!tracee.restore_regs_at_first_stop);
    }

    #[test]
    fn restore_child_regs_reports_io_errors() {
        let mut tracee = Tracee::new(Arch::X86_64);
        tracee.restore_regs_at_first_stop = true;
        tracee.verbose = 1;
        let mut io = FakeIo {
            fail_fetch: true,
            ..FakeIo::default()
        };
        assert!(!tracee.restore_child_regs_after_seccomp(&mut io));

        let mut tracee = Tracee::new(Arch::X86_64);
        tracee.restore_regs_at_first_stop = true;
        let mut io = FakeIo {
            fail_push: true,
            ..FakeIo::default()
        };
        assert!(!tracee.restore_child_regs_after_seccomp(&mut io));
    }

    #[test]
    fn systrap_size_per_arch() {
        assert_eq!(RegBank::new(Arch::X86_64).get_systrap_size(), 2);
        assert_eq!(RegBank::new(Arch::X86).get_systrap_size(), 2);
        assert_eq!(RegBank::new(Arch::ArmEabi).get_systrap_size(), 4);
        assert_eq!(RegBank::new(Arch::Arm64).get_systrap_size(), 4);

        // ARM thumb mode: cpsr bit 5 (uregs[16], byte 64).
        let mut bank = RegBank::new(Arch::ArmEabi);
        bank.regs[8] = 1 << 5;
        assert_eq!(bank.get_systrap_size(), 2);

        // AArch32 on arm64 with the thumb bit (cpsr, byte 0x40).
        let mut bank = RegBank::new(Arch::Arm64);
        bank.is_32on64_mode = true;
        bank.regs[8] = 0x20;
        assert_eq!(bank.get_systrap_size(), 2);
    }

    #[test]
    fn print_current_regs_honours_verbose_level() {
        let mut tracee = Tracee::new(Arch::X86_64);
        assert!(tracee.print_current_regs("x", 1).is_none());
        tracee.verbose = 1;
        let line = tracee.print_current_regs("x", 1).unwrap();
        assert!(line.starts_with("vpid 0: x: "));
        assert!(line.contains("= 0x0 [0x0, 0]"));
    }

    #[test]
    fn push_regs_is_specific_with_sysnum() {
        let mut tracee = Tracee::new(Arch::X86_64);
        let mut io = FakeIo::default();
        push_regs(&mut io, &mut tracee).unwrap();
        assert_eq!(io.pushed, vec![true]);
    }

    #[test]
    fn the_sysnum_regset_is_arm_only_and_only_when_overridden() {
        // x86_64: the syscall number is part of the main register file.
        let mut tracee = Tracee::new(Arch::X86_64);
        tracee.poke_reg(Reg::Num, 7);
        assert_eq!(tracee.sysnum_regset(true), None);

        // arm64: written separately when it differs from ORIGINAL.
        let mut tracee = Tracee::new(Arch::Arm64);
        tracee.save_current_regs(RegVersion::Original);
        tracee.poke_reg(Reg::Num, 7);
        assert_eq!(tracee.sysnum_regset(true), Some(7));
        // With `including_sysnum` false it is left to the main file.
        assert_eq!(tracee.sysnum_regset(false), None);
        // Same as ORIGINAL: nothing to write.
        tracee.save_current_regs(RegVersion::Original);
        assert_eq!(tracee.sysnum_regset(true), None);

        // ARM EABI: PTRACE_SET_SYSCALL, same condition.
        let mut tracee = Tracee::new(Arch::ArmEabi);
        tracee.save_current_regs(RegVersion::Original);
        tracee.poke_reg(Reg::Num, 7);
        assert_eq!(tracee.sysnum_regset(true), Some(7));
        assert_eq!(tracee.sysnum_regset(false), None);
    }

    #[test]
    fn the_abi_is_the_original_bank_on_x86_64() {
        let mut tracee = Tracee::new(Arch::X86_64);
        assert_eq!(tracee.abi(), abi_rs::Abi::Default);
        // A 32-bit process: the kernel reports cs == 0x23.
        tracee.bank_mut(RegVersion::Original).regs[17] = 0x23;
        assert_eq!(tracee.abi(), abi_rs::Abi::Abi2);
        // x32: cs == 0x33 and ds == 0x2B.
        tracee.bank_mut(RegVersion::Original).regs[17] = 0x33;
        tracee.bank_mut(RegVersion::Original).regs[23] = 0x2B;
        assert_eq!(tracee.abi(), abi_rs::Abi::Abi3);
        // cs == 0x33 with the 64-bit ds is the native ABI.
        tracee.bank_mut(RegVersion::Original).regs[23] = 0;
        assert_eq!(tracee.abi(), abi_rs::Abi::Default);

        // The CURRENT bank tells the immediate 32-on-64 mode, not the ABI.
        tracee.bank_mut(RegVersion::Current).is_32on64_mode = true;
        assert!(tracee.is_32on64_mode());
        assert_eq!(tracee.sizeof_word(), abi_rs::WORD_SIZE / 2);
    }

    #[test]
    fn the_aarch32_abi_is_committed_at_the_execve_exit() {
        let mut tracee = Tracee::new(Arch::Arm64);
        tracee.bank_mut(RegVersion::Current).is_32on64_mode = true;
        // The CURRENT bank is 32-bit right away...
        assert!(tracee.is_32on64_mode());
        assert_eq!(tracee.sizeof_word(), 4);
        // ...but the ABI only changes once execve has fully returned.
        assert_eq!(tracee.abi(), abi_rs::Abi::Default);
        tracee.update_is_aarch32();
        assert_eq!(tracee.abi(), abi_rs::Abi::Abi2);

        // Only arm64 keeps the field, as the C's ARCH_ARM64 guard.
        let mut x86 = Tracee::new(Arch::X86_64);
        x86.bank_mut(RegVersion::Current).is_32on64_mode = true;
        x86.update_is_aarch32();
        assert!(!x86.is_aarch32);
    }
}
