//! Port of `loader/loader.c`: the freestanding program PRoot injects into a
//! tracee to map the guest executable and its interpreter, fix the auxv, then
//! jump to the guest entry point (or re-`execve` itself when traced).
//!
//! It runs with no libc and no std: raw Linux syscalls through inline
//! assembly, entry at `_start(cursor)` with the load script address in the
//! first user-argument register (proot pokes USERARG_1 and the stack pointer
//! before entering it). The script reader and the memory helpers are in
//! `loader_rs` (tested on the host); this file is the entry, the syscalls and
//! the interpreter loop, which cannot run on the host.

#![no_std]
#![no_main]

use core::panic::PanicInfo;

use loader_rs::{Statement, WORD, Word, basename, byte_at, clear, word_at, write_word};

/// `AT_*` entries the loader adjusts on the stack.
const AT_NULL: Word = 0;
const AT_PHDR: Word = 3;
const AT_PHENT: Word = 4;
const AT_PHNUM: Word = 5;
const AT_BASE: Word = 7;
const AT_ENTRY: Word = 9;
const AT_EXECFN: Word = 31;

/// `MAP_PRIVATE | MAP_FIXED` (the anonymous mapping adds `MAP_ANONYMOUS`).
const MAP_PRIVATE: Word = 0x2;
const MAP_FIXED: Word = 0x10;
const MAP_ANONYMOUS: Word = 0x20;

/// `O_RDONLY`.
const O_RDONLY: Word = 0;
/// `AT_FDCWD`, for the architectures that open with `openat`.
#[cfg(target_arch = "aarch64")]
const AT_FDCWD: Word = (-100i64) as Word;
/// `PR_SET_NAME`.
const PR_SET_NAME: Word = 15;
/// `PROT_READ | PROT_WRITE | PROT_EXEC | PROT_GROWSDOWN`.
const STACK_EXEC_PROT: Word = 0x1 | 0x2 | 0x4 | 0x0100_0000;

/// `MMAP_OFFSET_SHIFT`: 12 on the 32-bit loaders (the page is implicit in
/// `mmap2`), 0 on the 64-bit ones.
#[cfg(target_pointer_width = "64")]
const MMAP_OFFSET_SHIFT: Word = 0;
#[cfg(target_pointer_width = "32")]
const MMAP_OFFSET_SHIFT: Word = 12;

/// The raw syscall numbers of the kernel this loader is built for.
#[cfg(target_arch = "aarch64")]
mod nr {
    pub const OPENAT: usize = 56;
    pub const CLOSE: usize = 57;
    pub const WRITE: usize = 64;
    pub const MMAP: usize = 222;
    pub const MPROTECT: usize = 226;
    pub const EXECVE: usize = 221;
    pub const EXIT: usize = 93;
    pub const PRCTL: usize = 167;
}

#[cfg(target_arch = "x86_64")]
mod nr {
    pub const OPEN: usize = 2;
    pub const CLOSE: usize = 3;
    pub const WRITE: usize = 1;
    pub const MMAP: usize = 9;
    pub const MPROTECT: usize = 10;
    pub const EXECVE: usize = 59;
    pub const EXIT: usize = 60;
    pub const PRCTL: usize = 157;
}

#[cfg(target_arch = "arm")]
mod nr {
    pub const OPEN: usize = 5;
    pub const CLOSE: usize = 6;
    pub const WRITE: usize = 4;
    pub const MMAP: usize = 192;
    pub const MPROTECT: usize = 125;
    pub const EXECVE: usize = 11;
    pub const EXIT: usize = 1;
    pub const PRCTL: usize = 172;
}

/// The C's `SYSCALL(number, nb_args, args...)` with six arguments (the most
/// any call in loader.c passes; unused ones are 0).
#[cfg(target_arch = "aarch64")]
fn syscall(number: usize, args: [Word; 6]) -> Word {
    let mut result: Word;
    // SAFETY: raw Linux syscalls under the aarch64 kernel ABI (x8 = number,
    // x0..x5 = arguments); memory may change, which the default options keep.
    unsafe {
        core::arch::asm!(
            "svc #0",
            inout("x8") number => _,
            inout("x0") args[0] => result,
            in("x1") args[1],
            in("x2") args[2],
            in("x3") args[3],
            in("x4") args[4],
            in("x5") args[5],
            options(nostack),
        );
    }
    result
}

/// The x86_64 kernel ABI: rax = number, rdi, rsi, rdx, r10, r8, r9 = arguments.
#[cfg(target_arch = "x86_64")]
fn syscall(number: usize, args: [Word; 6]) -> Word {
    let mut result: Word;
    // SAFETY: raw Linux syscalls under the x86_64 kernel ABI; rcx and r11
    // are clobbered by the instruction and declared as such.
    unsafe {
        core::arch::asm!(
            "syscall",
            inout("rax") number => result,
            in("rdi") args[0],
            in("rsi") args[1],
            in("rdx") args[2],
            in("r10") args[3],
            in("r8") args[4],
            in("r9") args[5],
            lateout("rcx") _,
            lateout("r11") _,
            options(nostack),
        );
    }
    result
}

/// The ARM EABI syscall, as assembly.S does it: r7 = number, r0..r5 =
/// arguments, r0 = result. The arguments are read from a slice so the Rust
/// side needs no r7 constraint (LLVM reserves it).
#[cfg(target_arch = "arm")]
fn syscall(number: usize, args: [Word; 6]) -> Word {
    unsafe extern "C" {
        fn loader_syscall(number: usize, args: *const Word) -> Word;
    }
    // SAFETY: raw Linux syscalls under the ARM EABI; the wrapper saves and
    // restores every register it borrows.
    unsafe { loader_syscall(number, args.as_ptr()) }
}

#[cfg(target_arch = "arm")]
core::arch::global_asm!(
    ".syntax unified",
    ".text",
    ".arm",
    ".global loader_syscall",
    ".type loader_syscall, %function",
    "loader_syscall:",
    // r0 = number, r1 = args pointer.
    "push {{r4, r5, r7, lr}}",
    "mov r7, r0",
    "mov r12, r1",
    "ldm r12, {{r0-r5}}",
    "svc #0",
    "pop {{r4, r5, r7, lr}}",
    "bx lr",
);

/// Writes a short loader failure to inherited stderr without libc.
fn write_stderr(bytes: &[u8]) {
    syscall(nr::WRITE, [2, bytes.as_ptr() as Word, bytes.len(), 0, 0, 0]);
}

fn write_stderr_c_string(address: Word) {
    let mut length = 0;
    while unsafe { byte_at(address + length) } != 0 {
        length += 1;
    }
    syscall(nr::WRITE, [2, address, length, 0, 0, 0]);
}

fn write_stderr_decimal(mut value: Word) {
    let mut digits = [0u8; 20];
    let mut start = digits.len();
    loop {
        start -= 1;
        digits[start] = b'0' + (value % 10) as u8;
        value /= 10;
        if value == 0 {
            break;
        }
    }
    write_stderr(&digits[start..]);
}

/// The C loader exits silently, leaving Android load failures indistinguishable
/// from a guest command returning 1. Report the failing operation and errno.
fn fatal(operation: &[u8], path: Option<Word>, result: Option<Word>) -> ! {
    write_stderr(b"proot loader: ");
    write_stderr(operation);
    if let Some(path) = path {
        write_stderr(b" ");
        write_stderr_c_string(path);
    }
    if let Some(result) = result {
        let signed = result as isize;
        if signed < 0 {
            write_stderr(b" (errno ");
            write_stderr_decimal(signed.wrapping_neg() as Word);
        } else {
            write_stderr(b" (result ");
            write_stderr_decimal(result);
        }
        write_stderr(b")");
    }
    write_stderr(b"\n");
    syscall(nr::EXIT, [1, 182, 0, 0, 0, 0]);
    // exit never returns; the loop keeps the type `!`.
    loop {
        core::hint::spin_loop();
    }
}

/// The C's `BRANCH(stack_pointer, destination)`: restore the stack pointer,
/// clear the state flags and `rtld_fini`, then jump. Naked: it changes sp and
/// never returns.
#[cfg(target_arch = "aarch64")]
#[unsafe(naked)]
unsafe extern "C" fn branch(stack_pointer: Word, destination: Word) -> ! {
    core::arch::naked_asm!("mov sp, x0", "mov x0, #0", "br x1");
}

#[cfg(target_arch = "x86_64")]
#[unsafe(naked)]
unsafe extern "C" fn branch(stack_pointer: Word, destination: Word) -> ! {
    // Rust's x86 assembly is Intel syntax.
    core::arch::naked_asm!("mov rsp, rdi", "push 0", "popfq", "mov rdx, 0", "jmp rsi",);
}

#[cfg(target_arch = "arm")]
#[unsafe(naked)]
unsafe extern "C" fn branch(stack_pointer: Word, destination: Word) -> ! {
    core::arch::naked_asm!(
        ".syntax unified",
        ".arm",
        "mov sp, r0",
        "mov r0, #0",
        "bx r1"
    );
}

/// The C's `_start(cursor)`: interpret the load script.
///
/// # Safety
/// Entered by the kernel with `cursor` in the first user-argument register,
/// pointing at a load script on a valid stack; it never returns to Rust.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn _start(cursor: Word) -> ! {
    let mut cursor = cursor;
    let mut traced = false;
    let mut reset_at_base = true;
    let mut at_base: Word = 0;
    let mut fd: Word = !0;
    let mut file_path = 0;

    loop {
        // SAFETY: the script is mapped memory the tracee's stack carries.
        let Some((statement, size)) = (unsafe { Statement::read(cursor) }) else {
            fatal(b"invalid load script", None, None);
        };
        match statement {
            Statement::OpenNext(open) => {
                let status = syscall(nr::CLOSE, [fd, 0, 0, 0, 0, 0]);
                if (status as isize) < 0 {
                    fatal(b"close failed", None, Some(status));
                }
                file_path = open.string_address;
                fd = open_file(file_path);
                reset_at_base = true;
            }
            Statement::Open(open) => {
                file_path = open.string_address;
                fd = open_file(file_path);
                reset_at_base = true;
            }
            Statement::MmapFile(mmap) => {
                let status = syscall(
                    nr::MMAP,
                    [
                        mmap.addr,
                        mmap.length,
                        mmap.prot,
                        MAP_PRIVATE | MAP_FIXED,
                        fd,
                        mmap.offset >> MMAP_OFFSET_SHIFT,
                    ],
                );
                if status != mmap.addr {
                    fatal(b"file mmap failed for", Some(file_path), Some(status));
                }
                if mmap.clear_length != 0 {
                    // SAFETY: the mapping [addr, addr + length) is ours.
                    unsafe {
                        clear(
                            mmap.addr + mmap.length - mmap.clear_length,
                            mmap.addr + mmap.length,
                        )
                    };
                }
                if reset_at_base {
                    at_base = mmap.addr;
                    reset_at_base = false;
                }
            }
            Statement::MmapAnon(mmap) => {
                let status = syscall(
                    nr::MMAP,
                    [
                        mmap.addr,
                        mmap.length,
                        mmap.prot,
                        MAP_PRIVATE | MAP_FIXED | MAP_ANONYMOUS,
                        Word::MAX,
                        0,
                    ],
                );
                if status != mmap.addr {
                    fatal(b"anonymous mmap failed", None, Some(status));
                }
            }
            Statement::MakeStackExec(make_stack_exec) => {
                syscall(
                    nr::MPROTECT,
                    [make_stack_exec.start, 1, STACK_EXEC_PROT, 0, 0, 0],
                );
            }
            Statement::StartTraced(start) | Statement::Start(start) => {
                traced |= matches!(statement, Statement::StartTraced(_));

                let status = syscall(nr::CLOSE, [fd, 0, 0, 0, 0, 0]);
                if (status as isize) < 0 {
                    fatal(b"close failed", None, Some(status));
                }

                // Right after execve the stack holds argc, argv[], envp[],
                // auxv[]: skip argv[] and envp[], then adjust auxv[].
                let mut stack = start.stack_pointer;
                // SAFETY: the kernel built this startup stack.
                let argc = unsafe { word_at(stack) };
                // SAFETY: the second stack word is the executable name pointer.
                let at_execfn = unsafe { word_at(stack + WORD) };
                stack += (argc + 1) * WORD;
                // Skip the argv[] terminator: envp[] follows it.
                stack += WORD;
                loop {
                    // SAFETY: walking envp[] of the startup stack.
                    let word = unsafe { word_at(stack) };
                    stack += WORD;
                    if word == 0 {
                        break;
                    }
                }
                loop {
                    // SAFETY: walking auxv[] of the startup stack; each entry
                    // is a (key, value) pair and the value slot is writable.
                    let key = unsafe { word_at(stack) };
                    let value = match key {
                        AT_PHDR => start.at_phdr,
                        AT_PHENT => start.at_phent,
                        AT_PHNUM => start.at_phnum,
                        AT_ENTRY => start.at_entry,
                        AT_BASE => at_base,
                        AT_EXECFN => at_execfn,
                        AT_NULL => 0,
                        _ => {
                            stack += 2 * WORD;
                            continue;
                        }
                    };
                    // SAFETY: the value slot follows the key.
                    unsafe { write_word(stack + WORD, value) };
                    stack += 2 * WORD;
                    if key == AT_NULL {
                        break;
                    }
                }

                // SAFETY: AT_EXECFN points at the executable's name string.
                let name = unsafe { basename(at_execfn) };
                syscall(nr::PRCTL, [PR_SET_NAME, name, 0, 0, 0, 0]);

                if traced {
                    syscall(
                        nr::EXECVE,
                        [1, start.stack_pointer, start.entry_point, 2, 3, 4],
                    );
                } else {
                    // SAFETY: the script set up the guest's stack; branch
                    // restores it and never returns.
                    unsafe { branch(start.stack_pointer, start.entry_point) };
                }
                fatal(b"unable to enter guest program", None, None);
            }
        }
        cursor += size;
    }
}

/// `LOAD_ACTION_OPEN*`: open a path read-only, the C's `open`/`openat`.
fn open_file(string_address: Word) -> Word {
    #[cfg(target_arch = "aarch64")]
    let opened = syscall(nr::OPENAT, [AT_FDCWD, string_address, O_RDONLY, 0, 0, 0]);
    #[cfg(not(target_arch = "aarch64"))]
    let opened = syscall(nr::OPEN, [string_address, O_RDONLY, 0, 0, 0, 0]);
    if (opened as isize) < 0 {
        fatal(b"open failed for", Some(string_address), Some(opened));
    }
    opened
}

/// The path's bytes, for the C's `%s`-style uses (none in the loop): kept so
/// the strings area can be inspected without unsafe code at each call.
#[allow(dead_code)]
fn path_bytes(string_address: Word) -> &'static [u8] {
    let mut length = 0;
    // SAFETY: the script's strings are NUL-terminated and mapped.
    while unsafe { byte_at(string_address + length) } != 0 {
        length += 1;
    }
    // SAFETY: the string is mapped for its length.
    unsafe { core::slice::from_raw_parts(string_address as *const u8, length) }
}

// The test harness brings std, which has its own panic handler.
#[cfg(not(test))]
#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    fatal(b"loader panicked", None, None)
}
