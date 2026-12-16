//! The bridge between the tracee's register banks (the syscall stage's view)
//! and heap-rs's own register model.
//!
//! heap-rs models the four banks of the C `Tracee`; the stage exposes them
//! through [`SyscallRegs`]: CURRENT and ORIGINAL by name, MODIFIED through
//! `peek_modified`. The ORIGINAL_SECCOMP_REWRITE bank is not exposed, so it
//! gets the MODIFIED values.

use heap_rs::{HeapState, Reg as HeapReg};
use syscall_rs::{Reg, SyscallRegs};

/// The syscall register of a heap register, `None` for the x86-only ones.
fn bank_reg(reg: HeapReg) -> Option<Reg> {
    match reg {
        HeapReg::SysArgNum => Some(Reg::Num),
        HeapReg::SysArg1 => Some(Reg::Arg1),
        HeapReg::SysArg2 => Some(Reg::Arg2),
        HeapReg::SysArg3 => Some(Reg::Arg3),
        HeapReg::SysArg4 => Some(Reg::Arg4),
        HeapReg::SysArg5 => Some(Reg::Arg5),
        HeapReg::SysArg6 => Some(Reg::Arg6),
        HeapReg::SysArgResult => Some(Reg::Result),
        HeapReg::StackPointer => Some(Reg::StackPointer),
        HeapReg::InstrPointer => Some(Reg::InstructionPointer),
        HeapReg::RtldFini | HeapReg::StateFlags | HeapReg::UserArg1 => None,
    }
}

/// The neutral syscall number of a heap choice.
fn neutral(sysnum: heap_rs::Sysnum) -> Option<i32> {
    use sysnum_rs::sysnum::Sysnum;
    Some(match sysnum {
        heap_rs::Sysnum::Void => Sysnum::void as i32,
        heap_rs::Sysnum::Mmap => Sysnum::mmap as i32,
        heap_rs::Sysnum::Mmap2 => Sysnum::mmap2 as i32,
        heap_rs::Sysnum::Mremap => Sysnum::mremap as i32,
        heap_rs::Sysnum::Brk => Sysnum::brk as i32,
        heap_rs::Sysnum::Other => return None,
    })
}

/// Copies the tracee's banks into the heap state, syncs its disabled flag,
/// and returns the syscall number it started with.
pub fn pull(regs: &mut dyn SyscallRegs, heap: &mut HeapState, disabled: bool) -> heap_rs::Sysnum {
    for heap_reg in HeapReg::ALL {
        let Some(reg) = bank_reg(heap_reg) else {
            continue;
        };
        heap.tracee.regs[0].set(heap_reg, regs.peek(false, reg));
        heap.tracee.regs[1].set(heap_reg, regs.peek(true, reg));
        let modified = regs.peek_modified(reg);
        heap.tracee.regs[2].set(heap_reg, modified);
        heap.tracee.regs[3].set(heap_reg, modified);
    }
    heap.tracee.heap.disabled |= disabled;
    heap.tracee.modified_sysnum
}

/// Writes back the CURRENT bank, and the syscall number when the heap chose
/// another one. Returns the heap's disabled flag.
pub fn push(
    regs: &mut dyn SyscallRegs,
    heap: &mut HeapState,
    previous_sysnum: heap_rs::Sysnum,
) -> bool {
    for heap_reg in HeapReg::ALL {
        let Some(reg) = bank_reg(heap_reg) else {
            continue;
        };
        let value = heap.tracee.regs[0].get(heap_reg);
        if value != regs.peek(false, reg) {
            regs.poke(reg, value);
        }
    }
    let modified = heap.tracee.modified_sysnum;
    if modified != previous_sysnum
        && let Some(sysnum) = neutral(modified)
    {
        regs.set_sysnum(sysnum);
    }
    heap.tracee.heap.disabled
}
