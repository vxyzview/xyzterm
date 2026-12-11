//! Port of `tracee/abi.h`: the ABI of a tracee (the syscall numbering and the
//! register conventions it uses), and whether it is a 32-bit process on a
//! 64-bit kernel.
//!
//! Ported for the host-independent parts: [`Abi`], [`is_32on64_mode`] and
//! [`sizeof_word`] over a [`RegBank`].  The architecture-specific `get_abi()`
//! reads `struct user` fields (x86 `cs`/`ds`, aarch64 `pstate`) that only the
//! `ptrace` layer has: [`AbiContext`] lets a caller provide them.

/// `Abi` (`tracee/abi.h`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Abi {
    /// The native ABI.
    Default = 0,
    /// x86_32 on x86_64, ARM EABI on AArch64.
    Abi2,
    /// x32 on x86_64.
    Abi3,
}

/// `NB_MAX_ABIS`.
pub const NB_MAX_ABIS: usize = 3;

/// `PSR_MODE32_BIT` (`tracee/abi.h`): the nRW bit of an AArch32 PSTATE.
pub const PSR_MODE32_BIT: u64 = 0x0000_0010;

/// What [`is_32on64_mode`] reads from a register bank: the C reads the
/// CURRENT bank of `struct user` (x86 `cs`/`ds`, aarch64 `pstate`).
#[derive(Clone, Copy, Debug, Default)]
pub struct RegBank {
    /// `_regs[version].cs` (x86_64).
    pub cs: u64,
    /// `_regs[version].ds` (x86_64).
    pub ds: u64,
    /// `_regs[version].pstate` (aarch64).
    pub pstate: u64,
}

/// The architecture, as the C's `arch.h` selects it at compile time.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Arch {
    X86_64,
    Arm64,
    Other,
}

/// Port of `is_32on64_mode()`: whether the tracee is a 32-bit process
/// running on a 64-bit kernel.
///
/// `bank` is `_regs[CURRENT]`: unlike the ABI, the 32/64-bit mode change is
/// effective immediately.
pub fn is_32on64_mode(arch: Arch, bank: RegBank) -> bool {
    match arch {
        Arch::X86_64 => match bank.cs {
            0x23 => true,
            0x33 => bank.ds == 0x2B, // x32
            _ => false,
        },
        // The kernel reports AArch32 registers in the ARM EABI layout,
        // which ends before the pstate slot: fetch_regs() marks this slot.
        // The PSTATE of an AArch64 process never has its nRW bit set.
        Arch::Arm64 => (bank.pstate & PSR_MODE32_BIT) != 0,
        Arch::Other => false,
    }
}

/// Port of `sizeof_word()`: the word size according to the ABI currently
/// used by the tracee.
pub fn sizeof_word(arch: Arch, bank: RegBank) -> usize {
    if is_32on64_mode(arch, bank) {
        WORD_SIZE / 2
    } else {
        WORD_SIZE
    }
}

/// `sizeof(word_t)`: the host word.
pub const WORD_SIZE: usize = std::mem::size_of::<usize>();

/// What [`get_abi`] reads: the ORIGINAL register bank (x86) and the
/// tracee's AArch32 flag (aarch64).
#[derive(Clone, Copy, Debug, Default)]
pub struct AbiContext {
    /// `_regs[ORIGINAL]`.
    pub original: RegBank,
    /// `tracee->is_aarch32`.
    pub is_aarch32: bool,
}

/// Port of `get_abi()`: the ABI currently used by the tracee.
///
/// The ABI can be changed by a syscall (`execve` typically), but the change
/// is only effective once the syscall has *fully* returned: hence the
/// ORIGINAL bank on x86.
pub fn get_abi(arch: Arch, context: AbiContext) -> Abi {
    match arch {
        Arch::X86_64 => match context.original.cs {
            0x23 => Abi::Abi2,
            0x33 => {
                if context.original.ds == 0x2B {
                    Abi::Abi3
                } else {
                    Abi::Default
                }
            }
            _ => Abi::Default,
        },
        Arch::Arm64 => {
            if context.is_aarch32 {
                Abi::Abi2
            } else {
                Abi::Default
            }
        }
        Arch::Other => Abi::Default,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bank(cs: u64, ds: u64) -> RegBank {
        RegBank { cs, ds, pstate: 0 }
    }

    #[test]
    fn x86_64_modes() {
        // 32-bit process.
        assert!(is_32on64_mode(Arch::X86_64, bank(0x23, 0)));
        // x32.
        assert!(is_32on64_mode(Arch::X86_64, bank(0x33, 0x2B)));
        // 64-bit process.
        assert!(!is_32on64_mode(Arch::X86_64, bank(0x33, 0)));
        assert!(!is_32on64_mode(Arch::X86_64, bank(0, 0)));
        assert_eq!(sizeof_word(Arch::X86_64, bank(0x23, 0)), WORD_SIZE / 2);
        assert_eq!(sizeof_word(Arch::X86_64, bank(0x33, 0)), WORD_SIZE);
    }

    #[test]
    fn aarch64_modes() {
        let aarch32 = RegBank {
            pstate: PSR_MODE32_BIT,
            ..RegBank::default()
        };
        assert!(is_32on64_mode(Arch::Arm64, aarch32));
        assert!(!is_32on64_mode(Arch::Arm64, RegBank::default()));
    }

    #[test]
    fn abis() {
        let context = AbiContext {
            original: bank(0x23, 0),
            is_aarch32: false,
        };
        assert_eq!(get_abi(Arch::X86_64, context), Abi::Abi2);
        let context = AbiContext {
            original: bank(0x33, 0x2B),
            is_aarch32: false,
        };
        assert_eq!(get_abi(Arch::X86_64, context), Abi::Abi3);
        let context = AbiContext {
            original: bank(0x33, 0),
            is_aarch32: false,
        };
        assert_eq!(get_abi(Arch::X86_64, context), Abi::Default);
        let context = AbiContext {
            is_aarch32: true,
            ..AbiContext::default()
        };
        assert_eq!(get_abi(Arch::Arm64, context), Abi::Abi2);
    }
}
