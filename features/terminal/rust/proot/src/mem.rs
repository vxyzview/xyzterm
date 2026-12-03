//! Access to the tracee's memory space.

#![allow(dead_code)]

use std::os::raw::{c_int, c_void};

use crate::abi::{is_32on64_mode, sizeof_word};
use crate::compat::*;
use crate::note::{self, ERROR, INTERNAL, SYSTEM, WARNING};
use crate::reg::{peek_reg, poke_reg, print_current_regs, push_specific_regs, RegVersion, Reg};
use crate::tracee::Tracee;

/// Read the current `errno`.
pub fn errno() -> i32 {
    unsafe { *crate::compat::errno_location() }
}

/// Set `errno`.
pub fn set_errno(value: i32) {
    unsafe { *crate::compat::errno_location() = value };
}

/// `WIFSTOPPED`/`WSTOPSIG` without libc's c_int wrapping noise.
fn wifstopped(status: c_int) -> bool {
    (status & 0xff) == 0x7f
}

fn wstopsig(status: c_int) -> c_int {
    (status & 0xff00) >> 8
}

fn wifsignaled(status: c_int) -> bool {
    let low = status & 0x7f;
    low != 0 && low != 0x7f
}

// ---------------------------------------------------------------------------
// PTRACE_POKEDATA workaround
// ---------------------------------------------------------------------------

#[cfg(target_arch = "aarch64")]
extern "C" {
    fn launcher_pokedata_workaround();
    static offset_to_pokedata_workaround: libc::ssize_t;
}

#[cfg(not(target_arch = "aarch64"))]
unsafe extern "C" fn launcher_pokedata_workaround() {}
#[cfg(not(target_arch = "aarch64"))]
static offset_to_pokedata_workaround: libc::ssize_t = 0;

#[cfg(target_arch = "aarch64")]
core::arch::global_asm!(
    ".globl launcher_pokedata_workaround",
    "launcher_pokedata_workaround:",
    "str x1, [x2]",
    ".word 0xf7f0a000",
);

static mut POKEDATA_WORKAROUND_NEEDED: bool = false;
static mut POKEDATA_WORKAROUND_CHECKED: bool = false;

fn ptrace_pokedata_or_via_stub(tracee: &mut Tracee, addr: Word, word: Word) -> c_int {
    unsafe {
        let needed = &mut *std::ptr::addr_of_mut!(POKEDATA_WORKAROUND_NEEDED);
        let checked = &mut *std::ptr::addr_of_mut!(POKEDATA_WORKAROUND_CHECKED);

        let mut status: c_int = if !*needed {
            crate::compat::ptrace(
                crate::compat::PTRACE_POKEDATA as libc::c_uint,
                tracee.pid,
                addr as *mut c_void,
                word as *mut c_void,
            ) as c_int
        } else {
            -1
        };

        if !*checked {
            // The verdict is final and process-wide: only a failure on a
            // readable address may flip it, so a first poke into unmapped
            // memory leaves the question open.
            if status == 0 {
                *checked = true;
            } else {
                set_errno(0);
                crate::compat::ptrace(
                    crate::compat::PTRACE_PEEKDATA as libc::c_uint,
                    tracee.pid,
                    addr as *mut c_void,
                    std::ptr::null_mut::<c_void>(),
                );
                if errno() == 0 {
                    *needed = true;
                    *checked = true;
                    if tracee.verbose >= 1 {
                        note::verbose(&*tracee, 1, "Detected broken PTRACE_POKEDATA - enabling workaround");
                    }
                }
            }
        }

        if *needed && !cfg!(target_arch = "aarch64") {
            note::note(Some(&*tracee), ERROR, INTERNAL, "POKEDATA workaround is only supported on AArch64");
            set_errno(libc::EIO);
            return -1;
        }

        if *needed && is_32on64_mode(tracee) {
            note::note(Some(&*tracee), ERROR, INTERNAL, "POKEDATA workaround is not supported on AArch32");
            set_errno(libc::EIO);
            return -1;
        }

        if *needed {
            let orig_regs = tracee._regs[RegVersion::Current as usize];
            let restore_original_regs = tracee.restore_original_regs;

            let mut orig_sigset: libc::sigset_t = std::mem::zeroed();
            let mut modified_sigset: libc::sigset_t = std::mem::zeroed();
            crate::compat::ptrace(
                crate::compat::PTRACE_GETSIGMASK as libc::c_uint,
                tracee.pid,
                std::mem::size_of::<libc::sigset_t>() as *mut c_void,
                &mut orig_sigset as *mut libc::sigset_t as *mut c_void,
            );
            libc::sigfillset(&mut modified_sigset);
            libc::sigdelset(&mut modified_sigset, libc::SIGILL);
            libc::sigdelset(&mut modified_sigset, libc::SIGTRAP);
            libc::sigdelset(&mut modified_sigset, libc::SIGBUS);
            libc::sigdelset(&mut modified_sigset, libc::SIGSEGV);
            libc::sigdelset(&mut modified_sigset, libc::SIGSYS);
            let sigmask_result = crate::compat::ptrace(
                crate::compat::PTRACE_SETSIGMASK as libc::c_uint,
                tracee.pid,
                std::mem::size_of::<libc::sigset_t>() as *mut c_void,
                &modified_sigset as *const libc::sigset_t as *mut c_void,
            );

            let stub = tracee.pokedata_workaround_stub_addr;
            poke_reg(tracee, Reg::InstrPointer, stub);
            poke_reg(tracee, Reg::Sysarg2, word);
            poke_reg(tracee, Reg::Sysarg3, addr);
            crate::sysnum::set_sysnum(tracee, crate::sysnum::PR_void);
            tracee._regs_were_changed = true;
            tracee.restore_original_regs = false;
            push_specific_regs(tracee, true);
            print_current_regs(tracee, 5, "pokedata workaround");

            let mut wstatus: c_int = 0;
            let mut redeliver_sigstop = false;
            loop {
                crate::compat::ptrace(
                    crate::compat::PTRACE_CONT as libc::c_uint,
                    tracee.pid,
                    std::ptr::null_mut::<c_void>(),
                    std::ptr::null_mut::<c_void>(),
                );
                libc::waitpid(tracee.pid, &mut wstatus, 0);
                if wifstopped(wstatus) && wstopsig(wstatus) == libc::SIGSTOP {
                    redeliver_sigstop = true;
                }
                if !(wifstopped(wstatus)
                    && (wstopsig(wstatus) == libc::SIGSYS || wstopsig(wstatus) == libc::SIGSTOP))
                {
                    break;
                }
            }

            if redeliver_sigstop {
                libc::kill(tracee.pid, libc::SIGSTOP);
            }

            if tracee.verbose >= 3 {
                note::note(
                    Some(&*tracee),
                    note::INFO,
                    INTERNAL,
                    &format!(
                        "pokedata wstatus={:x} stub={:x} addr={:x} word={:x} sigmask_result={}",
                        wstatus, stub, addr, word, sigmask_result
                    ),
                );
            }
            let success = wifstopped(wstatus) && wstopsig(wstatus) == libc::SIGILL;

            crate::compat::ptrace(
                crate::compat::PTRACE_SETSIGMASK as libc::c_uint,
                tracee.pid,
                std::mem::size_of::<libc::sigset_t>() as *mut c_void,
                &orig_sigset as *const libc::sigset_t as *mut c_void,
            );
            tracee._regs[RegVersion::Current as usize] = orig_regs;
            tracee._regs_were_changed = true;
            tracee.pokedata_workaround_cancelled_syscall = true;
            tracee.restore_original_regs = restore_original_regs;

            if success {
                status = 0;
            } else {
                note::note(
                    Some(&*tracee),
                    ERROR,
                    INTERNAL,
                    &format!("POKEDATA workaround stub got signal {}", wstopsig(wstatus)),
                );
                status = -1;
                set_errno(libc::EFAULT);
            }
        }
        status
    }
}

pub fn mem_prepare_after_execve(tracee: &mut Tracee) {
    let ip = peek_reg(tracee, RegVersion::Current, Reg::InstrPointer);
    #[allow(unused_unsafe)]
    let offset = unsafe { offset_to_pokedata_workaround } as Word;
    tracee.pokedata_workaround_stub_addr = ip.wrapping_add(offset);
}

pub fn mem_prepare_before_first_execve(tracee: &mut Tracee) {
    tracee.pokedata_workaround_stub_addr = launcher_pokedata_workaround as *const () as usize as Word;
}

// ---------------------------------------------------------------------------
// Bulk copies
// ---------------------------------------------------------------------------

/// Copy `size` bytes from `src` (tracer) to `dest_tracee`. Returns 0 or
/// -EFAULT.
pub fn write_data(tracee: &mut Tracee, dest_tracee: Word, src: *const u8, size: Word) -> c_int {
    let dest = untag_pointer(dest_tracee);
    let size = size as usize;
    let word_size = std::mem::size_of::<Word>();

    let status = unsafe {
        libc::process_vm_writev(
            tracee.pid,
            &libc::iovec {
                iov_base: src as *mut c_void,
                iov_len: size,
            },
            1,
            &libc::iovec {
                iov_base: dest as *mut c_void,
                iov_len: size,
            },
            1,
            0,
        )
    };
    if status as usize == size {
        return 0;
    }

    let nb_trailing_bytes = size % word_size;
    let nb_full_words = (size - nb_trailing_bytes) / word_size;

    set_errno(0);
    for i in 0..nb_full_words {
        let word = load_word(unsafe { src.add(i * word_size) });
        if ptrace_pokedata_or_via_stub(tracee, dest + (i * word_size) as Word, word) < 0 {
            note::note(Some(&*tracee), WARNING, SYSTEM, "ptrace(POKEDATA)");
            return -libc::EFAULT;
        }
    }
    if nb_trailing_bytes == 0 {
        return 0;
    }

    set_errno(0);
    let mut word = unsafe {
        crate::compat::ptrace(
            crate::compat::PTRACE_PEEKDATA as libc::c_uint,
            tracee.pid,
            (dest + (nb_full_words * word_size) as Word) as *mut c_void,
            std::ptr::null_mut::<c_void>(),
        )
    } as Word;
    if errno() != 0 {
        note::note(Some(&*tracee), WARNING, SYSTEM, "ptrace(PEEKDATA)");
        return -libc::EFAULT;
    }

    let dest_bytes = &mut word as *mut Word as *mut u8;
    for j in 0..nb_trailing_bytes {
        unsafe { *dest_bytes.add(j) = *src.add(nb_full_words * word_size + j) };
    }

    if ptrace_pokedata_or_via_stub(tracee, dest + (nb_full_words * word_size) as Word, word) < 0 {
        note::note(Some(&*tracee), WARNING, SYSTEM, "ptrace(POKEDATA)");
        return -libc::EFAULT;
    }
    0
}

/// Scatter-gather variant of `write_data`.
pub fn writev_data(tracee: &mut Tracee, dest_tracee: Word, src: &[libc::iovec]) -> c_int {
    let dest = untag_pointer(dest_tracee);
    let size: usize = src.iter().map(|iov| iov.iov_len).sum();

    let status = unsafe {
        libc::process_vm_writev(
            tracee.pid,
            src.as_ptr(),
            src.len() as Word,
            &libc::iovec {
                iov_base: dest as *mut c_void,
                iov_len: size,
            },
            1,
            0,
        )
    };
    if status as usize == size {
        return 0;
    }

    let mut offset: Word = 0;
    for iov in src {
        let status = write_data(
            tracee,
            dest + offset as Word,
            iov.iov_base as *const u8,
            iov.iov_len as Word,
        );
        if status < 0 {
            return status;
        }
        offset += iov.iov_len as Word;
    }
    0
}

/// Copy `size` bytes from `src_tracee` into `dest` (tracer). Returns 0 or
/// -EFAULT.
pub fn read_data(tracee: &Tracee, dest: *mut u8, src_tracee: Word, size: Word) -> c_int {
    let src = untag_pointer(src_tracee);
    let size = size as usize;
    let word_size = std::mem::size_of::<Word>();

    let status = unsafe {
        libc::process_vm_readv(
            tracee.pid,
            &libc::iovec {
                iov_base: dest as *mut c_void,
                iov_len: size,
            },
            1,
            &libc::iovec {
                iov_base: src as *mut c_void,
                iov_len: size,
            },
            1,
            0,
        )
    };
    if status as usize == size {
        return 0;
    }

    let nb_trailing_bytes = size % word_size;
    let nb_full_words = (size - nb_trailing_bytes) / word_size;

    set_errno(0);
    for i in 0..nb_full_words {
        let word = unsafe {
            crate::compat::ptrace(
                crate::compat::PTRACE_PEEKDATA as libc::c_uint,
                tracee.pid,
                (src + (i * word_size) as Word) as *mut c_void,
                std::ptr::null_mut::<c_void>(),
            )
        } as Word;
        if errno() != 0 {
            note::note(Some(&*tracee), WARNING, SYSTEM, "ptrace(PEEKDATA)");
            return -libc::EFAULT;
        }
        store_word(unsafe { dest.add(i * word_size) }, word);
    }
    if nb_trailing_bytes == 0 {
        return 0;
    }

    set_errno(0);
    let word = unsafe {
        crate::compat::ptrace(
            crate::compat::PTRACE_PEEKDATA as libc::c_uint,
            tracee.pid,
            (src + (nb_full_words * word_size) as Word) as *mut c_void,
            std::ptr::null_mut::<c_void>(),
        )
    } as Word;
    if errno() != 0 {
        note::note(Some(&*tracee), WARNING, SYSTEM, "ptrace(PEEKDATA)");
        return -libc::EFAULT;
    }
    let src_bytes = &word as *const Word as *const u8;
    for j in 0..nb_trailing_bytes {
        unsafe { *dest.add(nb_full_words * word_size + j) = *src_bytes.add(j) };
    }
    0
}

/// Read a NUL-terminated string of at most `max_size` bytes.
pub fn read_string(tracee: &Tracee, dest: *mut u8, src_tracee: Word, max_size: Word) -> c_int {
    let src = untag_pointer(src_tracee);
    let max_size = max_size as usize;
    let word_size = std::mem::size_of::<Word>();

    // A chunk must not cross a page boundary: process_vm_readv only
    // guarantees a partial transfer at iovec granularity.
    let page_size = unsafe { libc::sysconf(libc::_SC_PAGESIZE) } as usize;
    let chunk_size = if page_size > 0 && page_size < 1024 {
        page_size
    } else {
        1024
    };
    let chunk_mask: Word = !(chunk_size as Word - 1);

    let mut offset: usize = 0;
    let mut fell_back = false;
    while offset < max_size {
        let src_offset = src.wrapping_add(offset as Word);
        let current_chunk = src_offset & chunk_mask;
        let next_chunk = current_chunk.wrapping_add(chunk_size as Word);
        let mut size = (next_chunk - src_offset) as usize;
        size = size.min(max_size - offset);

        let status = unsafe {
            libc::process_vm_readv(
                tracee.pid,
                &libc::iovec {
                    iov_base: dest.add(offset) as *mut c_void,
                    iov_len: size,
                },
                1,
                &libc::iovec {
                    iov_base: src_offset as *mut c_void,
                    iov_len: size,
                },
                1,
                0,
            )
        };
        if status as usize != size {
            fell_back = true;
            break;
        }
        let len = unsafe { libc::strnlen(dest.add(offset) as *const libc::c_char, size) };
        if len < size {
            return (offset + len + 1) as c_int;
        }
        offset += size;
    }
    if !fell_back && offset == max_size {
        return max_size as c_int;
    }

    let nb_trailing_bytes = max_size % word_size;
    let nb_full_words = (max_size - nb_trailing_bytes) / word_size;
    set_errno(0);
    for i in 0..nb_full_words {
        let word = unsafe {
            crate::compat::ptrace(
                crate::compat::PTRACE_PEEKDATA as libc::c_uint,
                tracee.pid,
                (src + (i * word_size) as Word) as *mut c_void,
                std::ptr::null_mut::<c_void>(),
            )
        } as Word;
        if errno() != 0 {
            return -libc::EFAULT;
        }
        store_word(unsafe { dest.add(i * word_size) }, word);
        let src_word = &word as *const Word as *const u8;
        for j in 0..word_size {
            if unsafe { *src_word.add(j) } == 0 {
                return (i * word_size + j + 1) as c_int;
            }
        }
    }

    let word = unsafe {
        crate::compat::ptrace(
            crate::compat::PTRACE_PEEKDATA as libc::c_uint,
            tracee.pid,
            (src + (nb_full_words * word_size) as Word) as *mut c_void,
            std::ptr::null_mut::<c_void>(),
        )
    } as Word;
    if errno() != 0 {
        return -libc::EFAULT;
    }
    let src_word = &word as *const Word as *const u8;
    let mut j = 0;
    while j < nb_trailing_bytes {
        let byte = unsafe { *src_word.add(j) };
        unsafe { *dest.add(nb_full_words * word_size + j) = byte };
        if byte == 0 {
            break;
        }
        j += 1;
    }
    (nb_full_words * word_size + j + 1) as c_int
}

#[inline]
fn load_word(address: *const u8) -> Word {
    let mut word: Word = 0;
    unsafe {
        std::ptr::copy_nonoverlapping(address, &mut word as *mut Word as *mut u8, std::mem::size_of::<Word>())
    };
    word
}

#[inline]
fn store_word(address: *mut u8, word: Word) {
    unsafe {
        std::ptr::copy_nonoverlapping(&word as *const Word as *const u8, address, std::mem::size_of::<Word>())
    };
}

/// Peek one word. The caller must check `errno`.
/// `poke_int32()`: write a 32-bit word at `address`.
pub fn poke_int32(tracee: &mut Tracee, address: Word, value: i32) -> c_int {
    let bytes = value.to_ne_bytes();
    write_data(tracee, address, bytes.as_ptr(), bytes.len() as Word)
}

pub fn peek_word(tracee: &Tracee, address: Word) -> Word {
    let address = untag_pointer(address);
    let mut result: Word = 0;

    set_errno(0);
    let size = sizeof_word(tracee);
    let status = unsafe {
        libc::process_vm_readv(
            tracee.pid,
            &libc::iovec {
                iov_base: &mut result as *mut Word as *mut c_void,
                iov_len: size,
            },
            1,
            &libc::iovec {
                iov_base: address as *mut c_void,
                iov_len: size,
            },
            1,
            0,
        )
    };
    if status > 0 {
        return result;
    }

    set_errno(0);
    result = unsafe {
        crate::compat::ptrace(
            crate::compat::PTRACE_PEEKDATA as libc::c_uint,
            tracee.pid,
            address as *mut c_void,
            std::ptr::null_mut::<c_void>(),
        )
    } as Word;
    if errno() == libc::EIO {
        set_errno(libc::EFAULT);
    }
    if is_32on64_mode(tracee) {
        result &= 0xFFFF_FFFF;
    }
    result
}

/// Poke one word. The caller must check `errno`.
pub fn poke_word(tracee: &Tracee, address: Word, value: Word) {
    let address = untag_pointer(address);
    let size = sizeof_word(tracee);

    set_errno(0);
    let status = unsafe {
        libc::process_vm_writev(
            tracee.pid,
            &libc::iovec {
                iov_base: &value as *const Word as *mut c_void,
                iov_len: size,
            },
            1,
            &libc::iovec {
                iov_base: address as *mut c_void,
                iov_len: size,
            },
            1,
            0,
        )
    };
    if status > 0 {
        return;
    }

    let mut value = value;
    if is_32on64_mode(tracee) {
        set_errno(0);
        let tmp = unsafe {
            crate::compat::ptrace(
                crate::compat::PTRACE_PEEKDATA as libc::c_uint,
                tracee.pid,
                address as *mut c_void,
                std::ptr::null_mut::<c_void>(),
            )
        } as Word;
        if errno() != 0 {
            return;
        }
        if std::mem::size_of::<Word>() == 8 {
            value |= ((tmp as u64) & 0xFFFF_FFFF_0000_0000u64) as Word;
        }
    }

    set_errno(0);
    unsafe {
        crate::compat::ptrace(
            crate::compat::PTRACE_POKEDATA as libc::c_uint,
            tracee.pid,
            address as *mut c_void,
            value as *mut c_void,
        );
    }
    if errno() == libc::EIO {
        set_errno(libc::EFAULT);
    }
}

/// Allocate `size` bytes on the tracee's stack. Returns 0 on error.
pub fn alloc_mem(tracee: &mut Tracee, size: isize) -> Word {
    debug_assert!(tracee.status == 0);

    let mut stack_pointer = peek_reg(tracee, RegVersion::Current, Reg::StackPointer);
    let original = peek_reg(tracee, RegVersion::Original, Reg::StackPointer);

    let mut size = size;
    if stack_pointer == original {
        size += RED_ZONE_SIZE as isize;
    }

    let word_size = std::mem::size_of::<Word>();
    if (size > 0 && (stack_pointer as isize) <= size)
        || (size < 0 && stack_pointer >= (Word::MAX as Word).wrapping_add(size as Word))
    {
        note::note(
            Some(&*tracee),
            WARNING,
            INTERNAL,
            "integer under/overflow detected in alloc_mem",
        );
        return 0;
    }
    let _ = word_size;

    stack_pointer = stack_pointer.wrapping_sub(size as Word);
    poke_reg(tracee, Reg::StackPointer, stack_pointer);
    stack_pointer
}

/// Clear `size` bytes at `address`.
pub fn clear_mem(tracee: &mut Tracee, address: Word, size: usize) -> c_int {
    let mut buffer = vec![0u8; size.min(0x10000)];
    let _ = &buffer;
    let mut offset = 0;
    while offset < size {
        let chunk = (size - offset).min(buffer.len());
        let status = write_data(tracee, address + offset as Word, buffer.as_mut_ptr(), chunk as Word);
        if status < 0 {
            return status;
        }
        offset += chunk;
    }
    0
}

/// `read_data` for a `Sized` value.
pub fn read_value<T>(tracee: &Tracee, address: Word) -> Result<T, c_int> {
    let mut value = std::mem::MaybeUninit::<T>::uninit();
    let status = read_data(
        tracee,
        value.as_mut_ptr() as *mut u8,
        address,
        std::mem::size_of::<T>() as Word,
    );
    if status < 0 {
        return Err(status);
    }
    Ok(unsafe { value.assume_init() })
}

/// `write_data` for a `Sized` value.
pub fn write_value<T>(tracee: &mut Tracee, address: Word, value: &T) -> c_int {
    write_data(
        tracee,
        address,
        value as *const T as *const u8,
        std::mem::size_of::<T>() as Word,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn word_copy_round_trip_is_exact() {
        let mut word: Word = 0;
        let bytes = [0x11u8, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88];
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), &mut word as *mut Word as *mut u8, 8) };
        let mut back = [0u8; 8];
        unsafe { std::ptr::copy_nonoverlapping(&word as *const Word as *const u8, back.as_mut_ptr(), 8) };
        assert_eq!(bytes, back);
    }

    #[test]
    fn wait_status_decoding_matches_libc() {
        assert!(!wifstopped(0));
        assert!(!wifsignaled(0));
        // SIGTRAP stop: 0x7f | (5 << 8)
        assert!(wifstopped(0x7f | (5 << 8)));
        assert!(!wifstopped(0x7f | (5 << 8) | 0x80));
    }
}
