//! Port of `syscall/heap.c`: emulate a reliable heap with brk(2).

#![allow(dead_code, non_snake_case)]

use std::os::raw::c_int;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::abi::get_abi;
use crate::compat::Word;
use crate::note;
use crate::reg::{peek_reg, poke_reg, RegVersion, Reg, SYSARG_1, SYSARG_2, SYSARG_3, SYSARG_4,
    SYSARG_5, SYSARG_6, SYSARG_RESULT};
use crate::sysnum::{detranslate_sysnum, get_sysnum, set_sysnum, PR_mmap, PR_mmap2, PR_mremap};
use crate::sysnum::PR_void;
use crate::talloc;
use crate::tracee::Tracee;

static HEAP_OFFSET: AtomicUsize = AtomicUsize::new(0);

/// `translate_brk_enter()`.
pub fn translate_brk_enter(tracee: &mut Tracee) {
    if tracee.heap.is_null() || unsafe { (*tracee.heap).disabled } {
        return;
    }

    #[cfg(target_arch = "x86_64")]
    const MAP_ANONYMOUS: u64 = 0x20;
    #[cfg(not(target_arch = "x86_64"))]
    const MAP_ANONYMOUS: u64 = libc::MAP_ANONYMOUS as u64;
    const PROT_READ: u64 = 1;
    const PROT_WRITE: u64 = 2;

    if HEAP_OFFSET.load(Ordering::Relaxed) == 0 {
        let mut page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) } as usize;
        if page == 0 || (page as isize) <= 0 {
            page = 0x1000;
        }
        HEAP_OFFSET.store(page, Ordering::Relaxed);
    }
    let heap_offset = HEAP_OFFSET.load(Ordering::Relaxed) as Word;

    let new_brk_address = peek_reg(tracee, RegVersion::Current, Reg::Sysarg1);

    // Allocate a new mapping for the emulated heap.
    if unsafe { (*tracee.heap).base } == 0 {
        if new_brk_address != 0 {
            if tracee.verbose > 0 {
                note::note(Some(tracee), note::WARNING, note::INTERNAL,
                    &format!("process {} is doing suspicious brk()", tracee.pid));
            }
            return;
        }

        if tracee.load_info.is_null() {
            return;
        }
        let mappings = unsafe { (*tracee.load_info).mappings };
        let count = talloc::talloc_array_length(mappings as talloc::Ctx);
        if count == 0 {
            return;
        }
        let bss = unsafe { &*mappings.add(count - 1) };
        let new_brk_address = bss.addr + bss.length;

        let sysnum = if detranslate_sysnum(get_abi(tracee), PR_mmap2) != crate::sysnum::detranslate_sysnum(get_abi(tracee), PR_void) {
            PR_mmap2
        } else {
            PR_mmap
        };
        set_sysnum(tracee, sysnum);
        poke_reg(tracee, Reg::Sysarg1, new_brk_address);
        poke_reg(tracee, Reg::Sysarg2, heap_offset);
        poke_reg(tracee, Reg::Sysarg3, PROT_READ | PROT_WRITE);
        poke_reg(tracee, Reg::Sysarg4, libc::MAP_PRIVATE as Word | MAP_ANONYMOUS);
        poke_reg(tracee, Reg::Sysarg5, (-1i64) as Word);
        poke_reg(tracee, Reg::Sysarg6, 0);
        return;
    }

    // The size of the heap can't be negative.
    if new_brk_address < unsafe { (*tracee.heap).base } {
        set_sysnum(tracee, PR_void);
        return;
    }

    let new_heap_size = new_brk_address - unsafe { (*tracee.heap).base };
    let old_heap_size = unsafe { (*tracee.heap).size } as Word;

    set_sysnum(tracee, PR_mremap);
    poke_reg(tracee, Reg::Sysarg1, unsafe { (*tracee.heap).base } - heap_offset);
    poke_reg(tracee, Reg::Sysarg2, old_heap_size + heap_offset);
    poke_reg(tracee, Reg::Sysarg3, new_heap_size + heap_offset);
    poke_reg(tracee, Reg::Sysarg4, 0);
    poke_reg(tracee, Reg::Sysarg5, 0);
}

/// `translate_brk_exit()`.
pub fn translate_brk_exit(tracee: &mut Tracee) {
    if tracee.heap.is_null() || unsafe { (*tracee.heap).disabled } {
        return;
    }

    let heap_offset = HEAP_OFFSET.load(Ordering::Relaxed) as Word;
    assert!(heap_offset > 0);

    let sysnum = get_sysnum(tracee, RegVersion::Modified);
    let result = peek_reg(tracee, RegVersion::Current, Reg::SysargResult);
    let tracee_errno = result as i32;

    if sysnum == PR_void {
        unsafe {
            poke_reg(tracee, Reg::SysargResult,
                (*tracee.heap).base + (*tracee.heap).size as Word);
        }
        return;
    }

    if sysnum == PR_mmap || sysnum == PR_mmap2 {
        if tracee_errno < 0 && tracee_errno > -4096 {
            poke_reg(tracee, Reg::SysargResult, 0);
            return;
        }
        unsafe {
            (*tracee.heap).base = result + heap_offset;
            (*tracee.heap).size = 0;
            poke_reg(tracee, Reg::SysargResult,
                (*tracee.heap).base + (*tracee.heap).size as Word);
        }
        return;
    }

    if sysnum == PR_mremap {
        unsafe {
            if (tracee_errno < 0 && tracee_errno > -4096)
                || (*tracee.heap).base != result + heap_offset
            {
                poke_reg(tracee, Reg::SysargResult,
                    (*tracee.heap).base + (*tracee.heap).size as Word);
                return;
            }
            (*tracee.heap).size =
                (peek_reg(tracee, RegVersion::Modified, Reg::Sysarg3) - heap_offset) as usize;
            poke_reg(tracee, Reg::SysargResult,
                (*tracee.heap).base + (*tracee.heap).size as Word);
        }
        return;
    }

    if sysnum == crate::sysnum::PR_brk {
        // Is it confirmed that this suspicious call to brk(2) is legit?
        if result == peek_reg(tracee, RegVersion::Original, Reg::Sysarg1) {
            unsafe { (*tracee.heap).disabled = true };
        }
    }
}
