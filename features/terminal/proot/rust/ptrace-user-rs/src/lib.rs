//! Port of `ptrace/user.c`: the x86_64 compat conversions of the 32-bit
//! "user" area PRoot's ptrace emulation reads and writes for a 32-bit
//! ptracer.
//!
//! Only the `ARCH_X86_64` part of the C exists (elsewhere `USER32_NB_REGS`
//! is 0 and the functions are stubs): [`convert_user_offset()`] maps a byte
//! offset of `struct user_regs_struct32` / `struct user` (32-bit) to the
//! 64-bit layout, [`convert_user_regs_struct()`] converts the register
//! files, and [`user_area_layout()`] gives the offsets of the 32-bit area
//! the C computes with macros.  The `debugreg` field is converted too
//! ([`convert_user_debugreg_offset()`]); every other non-registers offset is
//! "not yet supported" and returns `(word_t) -1` after a warning, exactly as
//! the C does.

#![forbid(unsafe_code)]

/// `USER32_NB_REGS`.
pub const USER32_NB_REGS: usize = 17;
/// `USER32_NB_FPREGS`.
pub const USER32_NB_FPREGS: usize = 27;

/// The offsets of the 32-bit `struct user` area, as the `USER32_*_OFFSET`
/// macros of `ptrace/user.c` compute them (all fields 4 bytes except
/// `comm` and `debugreg`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UserArea32 {
    pub regs_offset: usize,
    pub regs_size: usize,
    pub fpvalid_offset: usize,
    pub i387_offset: usize,
    pub i387_size: usize,
    pub tsize_offset: usize,
    pub dsize_offset: usize,
    pub ssize_offset: usize,
    pub start_code_offset: usize,
    pub start_stack_offset: usize,
    pub signal_offset: usize,
    pub reserved_offset: usize,
    pub ar0_offset: usize,
    pub fpstate_offset: usize,
    pub magic_offset: usize,
    pub comm_offset: usize,
    pub comm_size: usize,
    pub debugreg_offset: usize,
    pub debugreg_size: usize,
}

impl Default for UserArea32 {
    fn default() -> UserArea32 {
        UserArea32::new()
    }
}

impl UserArea32 {
    /// The layout of `struct user` (i386).
    pub const fn new() -> UserArea32 {
        let regs_offset = 0;
        let regs_size = USER32_NB_REGS * 4;
        let fpvalid_offset = regs_offset + regs_size;
        let i387_offset = fpvalid_offset + 4;
        let i387_size = USER32_NB_FPREGS * 4;
        let tsize_offset = i387_offset + i387_size;
        let dsize_offset = tsize_offset + 4;
        let ssize_offset = dsize_offset + 4;
        let start_code_offset = ssize_offset + 4;
        let start_stack_offset = start_code_offset + 4;
        let signal_offset = start_stack_offset + 4;
        let reserved_offset = signal_offset + 4;
        let ar0_offset = reserved_offset + 4;
        let fpstate_offset = ar0_offset + 4;
        let magic_offset = fpstate_offset + 4;
        let comm_offset = magic_offset + 4;
        let comm_size = 32;
        let debugreg_offset = comm_offset + comm_size;
        let debugreg_size = 8 * 4;
        UserArea32 {
            regs_offset,
            regs_size,
            fpvalid_offset,
            i387_offset,
            i387_size,
            tsize_offset,
            dsize_offset,
            ssize_offset,
            start_code_offset,
            start_stack_offset,
            signal_offset,
            reserved_offset,
            ar0_offset,
            fpstate_offset,
            magic_offset,
            comm_offset,
            comm_size,
            debugreg_offset,
            debugreg_size,
        }
    }
}

pub fn user_area_layout() -> UserArea32 {
    UserArea32::new()
}

/// `convert_user_regs_index()`: the index in the 64-bit `regs` field that
/// corresponds to @index in the 32-bit one.
pub fn convert_user_regs_index(index: usize) -> usize {
    // 05 ?bx, 11 ?cx, 12 ?dx, 13 ?si, 14 ?di, 04 ?bp, 10 ?ax, 23 ds, 24 es,
    // 25 fs, 26 gs, 15 orig_?ax, 16 ?ip, 17 cs, 18 eflags, 19 ?sp, 20 ss.
    const MAPPING: [usize; USER32_NB_REGS] = [
        5, 11, 12, 13, 14, 4, 10, 23, 24, 25, 26, 15, 16, 17, 18, 19, 20,
    ];
    MAPPING[index]
}

/// `convert_user_debugreg_offset()`: the offset in the 64-bit
/// `u_debugreg` field that corresponds to @offset in the 32-bit one.
///
/// `offsetof(struct user, u_debugreg)` is 848 on x86_64 (`struct user`:
/// regs 27*8, u_fpvalid 8, i387 512, u_tsize..u_ssize 8, start_code 8,
/// start_stack 8, signal 4, reserved 4, u_ar0 8, u_fpstate 8, magic 8,
/// u_comm 32).
pub const U_DEBUGREG_OFFSET: usize = 848;

/// Convert the `u_debugreg` offset of the 32-bit area into the one of the
/// 64-bit area (`convert_user_debugreg_offset()`).
pub fn convert_user_debugreg_offset(offset: usize) -> usize {
    let layout = user_area_layout();
    debug_assert!(offset >= layout.debugreg_offset);
    debug_assert!(offset < layout.debugreg_offset + layout.debugreg_size);
    let index = (offset - layout.debugreg_offset) / 4;
    U_DEBUGREG_OFFSET + index * 8
}

/// `word_t` -1: the invalid offset.
pub const INVALID_OFFSET: u64 = u64::MAX;

/// What [`convert_user_offset()`] found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConvertedOffset {
    /// A valid 64-bit offset.
    Offset(u64),
    /// A valid offset, but the area is not supported yet: the C warns with
    /// this area name.
    Unsupported(&'static str),
}

/// `convert_user_offset()`: the offset in a 64-bit "user" area that
/// corresponds to @offset in a 32-bit one.
pub fn convert_user_offset(offset: u64) -> ConvertedOffset {
    let layout = user_area_layout();

    if offset < (layout.regs_offset + layout.regs_size) as u64 {
        // Sanity check.
        if !offset.is_multiple_of(4) {
            return ConvertedOffset::Offset(INVALID_OFFSET);
        }
        return ConvertedOffset::Offset(convert_user_regs_index(offset as usize / 4) as u64 * 8);
    }

    let area_name = if offset == layout.fpvalid_offset as u64 {
        "fpvalid"
    } else if offset >= layout.i387_offset as u64
        && offset < (layout.i387_offset + layout.i387_size) as u64
    {
        "i387"
    } else if offset == layout.tsize_offset as u64 {
        "tsize"
    } else if offset == layout.dsize_offset as u64 {
        "dsize"
    } else if offset == layout.ssize_offset as u64 {
        "ssize"
    } else if offset == layout.start_code_offset as u64 {
        "start_code"
    } else if offset == layout.start_stack_offset as u64 {
        "start_stack"
    } else if offset == layout.signal_offset as u64 {
        "signal"
    } else if offset == layout.reserved_offset as u64 {
        "reserved"
    } else if offset == layout.ar0_offset as u64 {
        "ar0"
    } else if offset == layout.fpstate_offset as u64 {
        "fpstate"
    } else if offset == layout.magic_offset as u64 {
        "magic"
    } else if offset >= layout.comm_offset as u64
        && offset < (layout.comm_offset + layout.comm_size) as u64
    {
        "comm"
    } else if offset >= layout.debugreg_offset as u64
        && offset < (layout.debugreg_offset + layout.debugreg_size) as u64
    {
        return ConvertedOffset::Offset(convert_user_debugreg_offset(offset as usize) as u64);
    } else {
        "<unknown>"
    };

    ConvertedOffset::Unsupported(area_name)
}

/// `convert_user_regs_struct()`: convert the `regs` field of a 32-bit
/// "user" area into the one of a 64-bit area (or the other way around
/// according to @reverse).
///
/// @user_regs64 is `struct user_regs_struct` (x86_64), @user_regs32 the
/// 32-bit register file.
pub fn convert_user_regs_struct(
    reverse: bool,
    user_regs64: &mut [u64],
    user_regs32: &mut [u32; USER32_NB_REGS],
) {
    for (index32, value32) in user_regs32.iter_mut().enumerate() {
        let index64 = convert_user_regs_index(index32);
        if reverse {
            user_regs64[index64] = u64::from(*value32);
        } else {
            *value32 = user_regs64[index64] as u32;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn regs64() -> Vec<u64> {
        // Values are the 64-bit register index so a conversion is readable.
        (0..27).map(|index| 0x100 + index).collect()
    }

    #[test]
    fn the_32_bit_area_is_the_i386_struct_user() {
        let layout = user_area_layout();
        assert_eq!(layout.regs_size, 68);
        assert_eq!(layout.fpvalid_offset, 68);
        assert_eq!(layout.i387_offset, 72);
        assert_eq!(layout.i387_size, 108);
        assert_eq!(layout.debugreg_offset, 252);
        // comm is 32 bytes, debugreg 8 words.
        assert_eq!(layout.comm_size, 32);
        assert_eq!(layout.debugreg_size, 32);
    }

    #[test]
    fn regs_indices_match_the_c_table() {
        assert_eq!(convert_user_regs_index(0), 5); // ebx -> rbx
        assert_eq!(convert_user_regs_index(6), 10); // eax -> rax
        assert_eq!(convert_user_regs_index(11), 15); // orig_eax -> orig_rax
        assert_eq!(convert_user_regs_index(12), 16); // eip -> rip
        assert_eq!(convert_user_regs_index(15), 19); // esp -> rsp
        assert_eq!(convert_user_regs_index(16), 20); // ss
    }

    #[test]
    fn offset_of_a_register_is_its_64_bit_offset() {
        // The first register (ebx) is at 0, and maps to rbx at index 5.
        assert_eq!(convert_user_offset(0), ConvertedOffset::Offset(5 * 8));
        // eax, the 7th 32-bit register, maps to rax at index 10.
        assert_eq!(convert_user_offset(6 * 4), ConvertedOffset::Offset(10 * 8));
        // A misaligned offset inside the registers is invalid.
        assert_eq!(
            convert_user_offset(2),
            ConvertedOffset::Offset(INVALID_OFFSET)
        );
    }

    #[test]
    fn unsupported_areas_are_named() {
        let layout = user_area_layout();
        assert_eq!(
            convert_user_offset(layout.fpvalid_offset as u64),
            ConvertedOffset::Unsupported("fpvalid")
        );
        assert_eq!(
            convert_user_offset(layout.i387_offset as u64 + 4),
            ConvertedOffset::Unsupported("i387")
        );
        assert_eq!(
            convert_user_offset(layout.comm_offset as u64),
            ConvertedOffset::Unsupported("comm")
        );
        assert_eq!(
            convert_user_offset(1_000_000),
            ConvertedOffset::Unsupported("<unknown>")
        );
    }

    #[test]
    fn the_debugregisters_are_converted() {
        let layout = user_area_layout();
        let offset = layout.debugreg_offset;
        let converted = match convert_user_offset(offset as u64) {
            ConvertedOffset::Offset(offset) => offset,
            other => panic!("expected an offset, got {other:?}"),
        };
        assert_eq!(converted, 848);
        let converted = match convert_user_offset((offset + 8) as u64) {
            ConvertedOffset::Offset(offset) => offset,
            other => panic!("expected an offset, got {other:?}"),
        };
        assert_eq!(converted, 848 + 16);
    }

    #[test]
    fn regs_64_to_32_takes_the_low_halves() {
        let mut regs64 = regs64();
        let mut regs32 = [0u32; USER32_NB_REGS];
        convert_user_regs_struct(false, &mut regs64, &mut regs32);
        assert_eq!(regs32[0], 0x105); // ebx = rbx
        assert_eq!(regs32[6], 0x10a); // eax = rax
        assert_eq!(regs32[12], 0x110); // eip = rip
        assert_eq!(regs32[15], 0x113); // esp = rsp
    }

    #[test]
    fn regs_32_to_64_is_the_round_trip() {
        let mut regs64 = regs64();
        let mut regs32 = [0u32; USER32_NB_REGS];
        convert_user_regs_struct(false, &mut regs64, &mut regs32);

        let mut zeroed = vec![0u64; 27];
        convert_user_regs_struct(true, &mut zeroed, &mut regs32);
        for (index32, value32) in regs32.iter().enumerate() {
            let index64 = convert_user_regs_index(index32);
            assert_eq!(zeroed[index64], u64::from(*value32));
        }
    }
}
