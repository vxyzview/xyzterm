//! PRoot's freestanding load-script interpreter.
//!
//! PRoot pokes a load script onto the tracee's stack and jumps to the
//! loader with the first argument register pointing at it. The loader
//! performs the raw open/mmap/mprotect sequence PRoot cannot do from the
//! outside and then either `br`anches into the program with the guest stack
//! restored, or re-execs itself through an invalid `execve` so the tracee
//! can be traced from its first instruction.

#![cfg_attr(not(test), no_std)]

use core::mem::size_of;

pub type Word = usize;
type Byte = u8;

// ---------------------------------------------------------------------------
// Load script (loader/script.h)
// ---------------------------------------------------------------------------

pub const LOAD_ACTION_OPEN_NEXT: Word = 0;
pub const LOAD_ACTION_OPEN: Word = 1;
pub const LOAD_ACTION_MMAP_FILE: Word = 2;
pub const LOAD_ACTION_MMAP_ANON: Word = 3;
pub const LOAD_ACTION_MAKE_STACK_EXEC: Word = 4;
pub const LOAD_ACTION_START_TRACED: Word = 5;
pub const LOAD_ACTION_START: Word = 6;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Open {
    pub string_address: Word,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Mmap {
    pub addr: Word,
    pub length: Word,
    pub prot: Word,
    pub offset: Word,
    pub clear_length: Word,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct MakeStackExec {
    pub start: Word,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Start {
    pub stack_pointer: Word,
    pub entry_point: Word,
    pub at_phdr: Word,
    pub at_phent: Word,
    pub at_phnum: Word,
    pub at_entry: Word,
    pub at_execfn: Word,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub union Payload {
    pub open: Open,
    pub mmap: Mmap,
    pub make_stack_exec: MakeStackExec,
    pub start: Start,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct LoadStatement {
    pub action: Word,
    pub payload: Payload,
}

/// `LOAD_STATEMENT_SIZE(statement, type)`: the action word plus the payload.
pub const fn statement_size(payload: Word) -> Word {
    size_of::<Word>() + payload * size_of::<Word>()
}

pub const SIZE_OPEN: Word = statement_size(1);
pub const SIZE_MMAP: Word = statement_size(5);
pub const SIZE_MAKE_STACK_EXEC: Word = statement_size(1);
pub const SIZE_START: Word = statement_size(7);

pub const AT_NULL: Word = 0;
pub const AT_PHDR: Word = 3;
pub const AT_PHENT: Word = 4;
pub const AT_PHNUM: Word = 5;
pub const AT_BASE: Word = 7;
pub const AT_ENTRY: Word = 9;
pub const AT_EXECFN: Word = 31;

pub const AT_FDCWD: Word = -100isize as Word;
pub const O_RDONLY: Word = 0;
pub const MAP_PRIVATE: Word = 0x02;
pub const MAP_FIXED: Word = 0x10;
pub const MAP_ANONYMOUS: Word = 0x20;
pub const PROT_READ: Word = 1;
pub const PROT_WRITE: Word = 2;
pub const PROT_EXEC: Word = 4;
pub const PROT_GROWSDOWN: Word = 0x0100_0000;
pub const PR_SET_NAME: Word = 15;

/// `EXIT` status used by FATAL(); the C loader exits with code 182 so the
/// failure is recognizable in the tracee's wait status.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub const FATAL_STATUS: Word = 182;

// ---------------------------------------------------------------------------
// Helpers (loader/loader.c)
// ---------------------------------------------------------------------------

/// Clear the memory from `start` (inclusive) to `end` (exclusive).
///
/// # Safety
/// `[start, end)` must be writable and `start <= end`.
pub unsafe fn clear(start: Word, end: Word) {
    let mut start_misaligned = start as *mut Byte;
    let start_aligned = if start % size_of::<Word>() != 0 {
        start + size_of::<Word>() - start % size_of::<Word>()
    } else {
        start
    };
    let end_aligned = end - end % size_of::<Word>();
    let mut end_misaligned = end_aligned as *mut Byte;

    while (start_misaligned as Word) < start_aligned {
        *start_misaligned = 0;
        start_misaligned = start_misaligned.add(1);
    }

    let mut aligned = start_aligned as *mut Word;
    while (aligned as Word) < end_aligned {
        *aligned = 0;
        aligned = aligned.add(1);
    }

    while (end_misaligned as Word) < end {
        *end_misaligned = 0;
        end_misaligned = end_misaligned.add(1);
    }
}

/// Address of the last path component of a NUL-terminated string.
///
/// # Safety
/// `string` must point at a NUL-terminated string.
pub unsafe fn basename(string: Word) -> Word {
    let start = string as *mut Byte;
    let mut cursor = start;

    while *cursor != 0 {
        cursor = cursor.add(1);
    }
    while *cursor != b'/' && cursor > start {
        cursor = cursor.sub(1);
    }
    if cursor != start {
        cursor = cursor.add(1);
    }
    cursor as Word
}

/// What the interpreter needs from the environment, so the same logic can
/// be exercised on a host instead of only inside a ptraced tracee.
pub trait Syscalls {
    /// # Safety
    /// Mirrors the raw syscall contract.
    unsafe fn close(&mut self, fd: Word) -> isize;
    unsafe fn open(&mut self, path: Word) -> Word;
    unsafe fn mmap(&mut self, addr: Word, len: Word, prot: Word, flags: Word, fd: Word, off: Word) -> isize;
    unsafe fn mprotect(&mut self, addr: Word, len: Word, prot: Word) -> isize;
    unsafe fn prctl(&mut self, option: Word, arg2: Word, arg3: Word) -> isize;
    /// Re-exec through the invalid `execve(1, ...)` so the tracee is traced
    /// from the first instruction. Never returns on success.
    unsafe fn execve_traced(&mut self, sp: Word, entry: Word) -> isize;
    /// Restore the guest stack and branch to the entry point.
    unsafe fn branch(&mut self, sp: Word, entry: Word) -> !;
    fn fatal(&mut self) -> !;
}

pub const MMAP_OFFSET_SHIFT: u32 = if cfg!(any(target_arch = "arm", target_arch = "x86")) {
    12
} else {
    0
};

/// # Safety
/// `cursor` must point at the first load statement; the script and the
/// strings it references must stay mapped for the whole run.
pub unsafe fn interpret<S: Syscalls>(sys: &mut S, cursor: *mut LoadStatement) -> ! {
    let mut traced = false;
    let mut reset_at_base = true;
    let mut at_base: Word = 0;
    let mut fd: Word = -1isize as Word;
    let mut cursor = cursor;

    loop {
        let stmt = *cursor;

        match stmt.action {
            LOAD_ACTION_OPEN_NEXT => {
                let status = sys.close(fd);
                if (status as i32) < 0 {
                    sys.fatal();
                }
                fd = sys.open(stmt.payload.open.string_address);
                if (fd as i32) < 0 {
                    sys.fatal();
                }
                reset_at_base = true;
                cursor = (cursor as *mut u8).add(SIZE_OPEN).cast();
            }

            LOAD_ACTION_OPEN => {
                fd = sys.open(stmt.payload.open.string_address);
                if (fd as i32) < 0 {
                    sys.fatal();
                }
                reset_at_base = true;
                cursor = (cursor as *mut u8).add(SIZE_OPEN).cast();
            }

            LOAD_ACTION_MMAP_FILE => {
                let mmap = stmt.payload.mmap;
                let status = sys.mmap(
                    mmap.addr,
                    mmap.length,
                    mmap.prot,
                    MAP_PRIVATE | MAP_FIXED,
                    fd,
                    mmap.offset >> MMAP_OFFSET_SHIFT,
                );
                if status != mmap.addr as isize {
                    sys.fatal();
                }
                if mmap.clear_length != 0 {
                    clear(
                        mmap.addr + mmap.length - mmap.clear_length,
                        mmap.addr + mmap.length,
                    );
                }
                if reset_at_base {
                    at_base = mmap.addr;
                    reset_at_base = false;
                }
                cursor = (cursor as *mut u8).add(SIZE_MMAP).cast();
            }

            LOAD_ACTION_MMAP_ANON => {
                let mmap = stmt.payload.mmap;
                let status = sys.mmap(
                    mmap.addr,
                    mmap.length,
                    mmap.prot,
                    MAP_PRIVATE | MAP_FIXED | MAP_ANONYMOUS,
                    -1isize as Word,
                    0,
                );
                if status != mmap.addr as isize {
                    sys.fatal();
                }
                cursor = (cursor as *mut u8).add(SIZE_MMAP).cast();
            }

            LOAD_ACTION_MAKE_STACK_EXEC => {
                sys.mprotect(
                    stmt.payload.make_stack_exec.start,
                    1,
                    PROT_READ | PROT_WRITE | PROT_EXEC | PROT_GROWSDOWN,
                );
                cursor = (cursor as *mut u8).add(SIZE_MAKE_STACK_EXEC).cast();
            }

            LOAD_ACTION_START_TRACED | LOAD_ACTION_START => {
                traced |= stmt.action == LOAD_ACTION_START_TRACED;
                let start = stmt.payload.start;

                let cursor2 = start.stack_pointer as *mut Word;
                let argc = *cursor2;
                let at_execfn = *cursor2.add(1);
                let mut cursor2 = cursor2;

                let status = sys.close(fd);
                if (status as i32) < 0 {
                    sys.fatal();
                }

                // Stack layout right after execve:
                //   +------+--------+--------+--------+
                //   | argc | argv[] | envp[] | auxv[] |
                //   +------+--------+--------+--------+

                // Skip argv[].
                cursor2 = cursor2.add(argc + 1);

                // Skip envp[].
                loop {
                    cursor2 = cursor2.add(1);
                    if *cursor2 == 0 {
                        break;
                    }
                }
                cursor2 = cursor2.add(1);

                // Adjust auxv[].
                loop {
                    match *cursor2 {
                        AT_PHDR => *cursor2.add(1) = start.at_phdr,
                        AT_PHENT => *cursor2.add(1) = start.at_phent,
                        AT_PHNUM => *cursor2.add(1) = start.at_phnum,
                        AT_ENTRY => *cursor2.add(1) = start.at_entry,
                        AT_BASE => *cursor2.add(1) = at_base,
                        AT_EXECFN => *cursor2.add(1) = at_execfn,
                        _ => {}
                    }
                    cursor2 = cursor2.add(2);
                    if *cursor2 == AT_NULL {
                        break;
                    }
                }

                // Only 2 arguments are actually necessary.
                let name = basename(start.at_execfn);
                sys.prctl(PR_SET_NAME, name, 0);

                if traced {
                    sys.execve_traced(start.stack_pointer, start.entry_point);
                } else {
                    sys.branch(start.stack_pointer, start.entry_point);
                }
                sys.fatal();
            }

            _ => sys.fatal(),
        }
    }
}

// ---------------------------------------------------------------------------
// Real implementation: raw Linux syscalls, no libc (loader/assembly-*.h)
// ---------------------------------------------------------------------------

#[cfg(target_os = "android")]
pub mod raw {
    use super::*;

    #[cfg(target_arch = "aarch64")]
    mod arch {
        pub const OPENAT: usize = 56;
        pub const CLOSE: usize = 57;
        pub const MMAP: usize = 222;
        pub const EXECVE: usize = 221;
        pub const EXIT: usize = 93;
        pub const PRCTL: usize = 167;
        pub const MPROTECT: usize = 226;
    }

    #[cfg(target_arch = "arm")]
    mod arch {
        pub const OPEN: usize = 5;
        pub const CLOSE: usize = 6;
        pub const MMAP: usize = 192;
        pub const EXECVE: usize = 11;
        pub const EXIT: usize = 1;
        pub const PRCTL: usize = 172;
        pub const MPROTECT: usize = 125;
    }

    #[cfg(target_arch = "x86")]
    mod arch {
        pub const OPEN: usize = 5;
        pub const CLOSE: usize = 6;
        pub const MMAP: usize = 192;
        pub const EXECVE: usize = 11;
        pub const EXIT: usize = 1;
        pub const PRCTL: usize = 172;
        pub const MPROTECT: usize = 125;
    }

    #[cfg(target_arch = "x86_64")]
    mod arch {
        pub const OPEN: usize = 2;
        pub const CLOSE: usize = 3;
        pub const MMAP: usize = 9;
        pub const EXECVE: usize = 59;
        pub const EXIT: usize = 60;
        pub const PRCTL: usize = 157;
        pub const MPROTECT: usize = 10;
    }

    #[cfg(target_arch = "x86_64")]
    #[inline(always)]
    unsafe fn syscall1(number: usize, a1: usize) -> isize {
        let ret: isize;
        core::arch::asm!("syscall", inlateout("rax") number => ret, in("rdi") a1,
            lateout("rcx") _, lateout("r11") _, options(nostack));
        ret
    }

    #[cfg(target_arch = "x86_64")]
    #[inline(always)]
    unsafe fn syscall3(number: usize, a1: usize, a2: usize, a3: usize) -> isize {
        let ret: isize;
        core::arch::asm!("syscall", inlateout("rax") number => ret, in("rdi") a1,
            in("rsi") a2, in("rdx") a3, lateout("rcx") _, lateout("r11") _,
            options(nostack));
        ret
    }

    #[cfg(target_arch = "x86_64")]
    #[inline(always)]
    unsafe fn syscall6(number: usize, a1: usize, a2: usize, a3: usize, a4: usize,
        a5: usize, a6: usize) -> isize {
        let ret: isize;
        core::arch::asm!("syscall", inlateout("rax") number => ret, in("rdi") a1,
            in("rsi") a2, in("rdx") a3, in("r10") a4, in("r8") a5, in("r9") a6,
            lateout("rcx") _, lateout("r11") _, options(nostack));
        ret
    }

    #[cfg(target_arch = "aarch64")]
    #[inline(always)]
    unsafe fn syscall1(number: usize, a1: usize) -> isize {
        let ret: isize;
        core::arch::asm!("svc 0", in("x8") number, inlateout("x0") a1 => ret,
                         options(nostack));
        ret
    }

    #[cfg(target_arch = "aarch64")]
    #[inline(always)]
    unsafe fn syscall3(number: usize, a1: usize, a2: usize, a3: usize) -> isize {
        let ret: isize;
        core::arch::asm!("svc 0", in("x8") number, inlateout("x0") a1 => ret,
                         in("x1") a2, in("x2") a3, options(nostack));
        ret
    }

    #[cfg(target_arch = "aarch64")]
    #[inline(always)]
    unsafe fn syscall4(number: usize, a1: usize, a2: usize, a3: usize, a4: usize) -> isize {
        let ret: isize;
        core::arch::asm!("svc 0", in("x8") number, inlateout("x0") a1 => ret,
                         in("x1") a2, in("x2") a3, in("x3") a4, options(nostack));
        ret
    }

    #[cfg(target_arch = "aarch64")]
    #[inline(always)]
    unsafe fn syscall6(
        number: usize,
        a1: usize,
        a2: usize,
        a3: usize,
        a4: usize,
        a5: usize,
        a6: usize,
    ) -> isize {
        let ret: isize;
        core::arch::asm!("svc 0", in("x8") number, inlateout("x0") a1 => ret,
                         in("x1") a2, in("x2") a3, in("x3") a4, in("x4") a5,
                         in("x5") a6, options(nostack));
        ret
    }

    // ARM and x86 need their syscall numbers in callee-saved registers
    // (r7 / a scratch register), so these live in global asm mirroring the
    // C loader's assembly.S. The helpers take cdecl arguments and move them
    // into the kernel's register layout.

    #[cfg(target_arch = "arm")]
    core::arch::global_asm!(
        ".syntax unified",
        ".text",
        ".thumb",
        ".global loader_syscall1",
        ".type loader_syscall1,%function",
        ".thumb_func",
        "loader_syscall1:",
        "push {{r7}}",
        "mov r7, r0",
        "mov r0, r1",
        "svc 0",
        "pop {{r7}}",
        "bx lr",

        ".global loader_syscall3",
        ".type loader_syscall3,%function",
        ".thumb_func",
        "loader_syscall3:",
        "push {{r7}}",
        "mov r7, r0",
        "mov r0, r1",
        "mov r1, r2",
        "mov r2, r3",
        "svc 0",
        "pop {{r7}}",
        "bx lr",

        ".global loader_syscall6",
        ".type loader_syscall6,%function",
        ".thumb_func",
        "loader_syscall6:",
        "push {{r4, r7}}",
        "mov r7, r0",
        "mov r0, r1",
        "mov r1, r2",
        "mov r2, r3",
        "ldr r3, [sp, #8]",
        "ldr r4, [sp, #12]",
        "ldr r5, [sp, #16]",
        "svc 0",
        "pop {{r4, r7}}",
        "bx lr",
    );

    #[cfg(target_arch = "arm")]
    extern "C" {
        fn loader_syscall1(number: usize, a1: usize) -> isize;
        fn loader_syscall3(number: usize, a1: usize, a2: usize, a3: usize) -> isize;
        fn loader_syscall6(
            number: usize,
            a1: usize,
            a2: usize,
            a3: usize,
            a4: usize,
            a5: usize,
            a6: usize,
        ) -> isize;
    }

    #[cfg(target_arch = "arm")]
    #[inline(always)]
    unsafe fn syscall1(number: usize, a1: usize) -> isize {
        loader_syscall1(number, a1)
    }

    #[cfg(target_arch = "arm")]
    #[inline(always)]
    unsafe fn syscall3(number: usize, a1: usize, a2: usize, a3: usize) -> isize {
        loader_syscall3(number, a1, a2, a3)
    }

    #[cfg(target_arch = "arm")]
    #[inline(always)]
    unsafe fn syscall6(
        number: usize,
        a1: usize,
        a2: usize,
        a3: usize,
        a4: usize,
        a5: usize,
        a6: usize,
    ) -> isize {
        loader_syscall6(number, a1, a2, a3, a4, a5, a6)
    }

    // i386 has no spare register for the number, and ebp is the frame
    // pointer, so the cdecl arguments are moved into the kernel's layout
    // here, as in the C `syscall_N` routines.
    #[cfg(target_arch = "x86")]
    core::arch::global_asm!(
        ".text",
        ".global loader_syscall1",
        ".type loader_syscall1,%function",
        "loader_syscall1:",
        "push ebx",
        "mov eax, [esp + 8]",
        "mov ebx, [esp + 12]",
        "int 0x80",
        "pop ebx",
        "ret",

        ".global loader_syscall3",
        ".type loader_syscall3,%function",
        "loader_syscall3:",
        "push ebx",
        "mov eax, [esp + 8]",
        "mov ebx, [esp + 12]",
        "mov ecx, [esp + 16]",
        "mov edx, [esp + 20]",
        "int 0x80",
        "pop ebx",
        "ret",

        ".global loader_syscall6",
        ".type loader_syscall6,%function",
        "loader_syscall6:",
        "push ebp",
        "push edi",
        "push esi",
        "push ebx",
        "mov eax, [esp + 20]",
        "mov ebx, [esp + 24]",
        "mov ecx, [esp + 28]",
        "mov edx, [esp + 32]",
        "mov esi, [esp + 36]",
        "mov edi, [esp + 40]",
        "mov ebp, [esp + 44]",
        "int 0x80",
        "pop ebx",
        "pop esi",
        "pop edi",
        "pop ebp",
        "ret",
    );

    #[cfg(target_arch = "x86")]
    extern "C" {
        fn loader_syscall1(number: usize, a1: usize) -> isize;
        fn loader_syscall3(number: usize, a1: usize, a2: usize, a3: usize) -> isize;
        fn loader_syscall6(
            number: usize,
            a1: usize,
            a2: usize,
            a3: usize,
            a4: usize,
            a5: usize,
            a6: usize,
        ) -> isize;
    }

    #[cfg(target_arch = "x86")]
    #[inline(always)]
    unsafe fn syscall1(number: usize, a1: usize) -> isize {
        loader_syscall1(number, a1)
    }

    #[cfg(target_arch = "x86")]
    #[inline(always)]
    unsafe fn syscall3(number: usize, a1: usize, a2: usize, a3: usize) -> isize {
        loader_syscall3(number, a1, a2, a3)
    }

    #[cfg(target_arch = "x86")]
    #[inline(always)]
    unsafe fn syscall6(
        number: usize,
        a1: usize,
        a2: usize,
        a3: usize,
        a4: usize,
        a5: usize,
        a6: usize,
    ) -> isize {
        loader_syscall6(number, a1, a2, a3, a4, a5, a6)
    }

    // Branch into the program: restore the guest stack pointer, clear
    // rtld_fini and the status flags, then jump. This cannot be expressed
    // with `asm!` (it would have to re-materialize a Rust frame), so it is
    // a naked branch routine, as in the C loader.
    core::arch::global_asm!(
        ".global loader_branch",
        ".type loader_branch,%function",
        ".p2align 2",
        "loader_branch:",
    );

    #[cfg(target_arch = "aarch64")]
    core::arch::global_asm!(
        "// a0 = stack pointer, a1 = destination",
        "mov sp, x0",
        "mov x0, #0",
        "br x1",
    );

    #[cfg(target_arch = "arm")]
    core::arch::global_asm!(
        "// r0 = stack pointer, r1 = destination",
        ".arm",
        "mov sp, r0",
        "mov r0, #0",
        "bx r1",
    );

    #[cfg(target_arch = "x86_64")]
    core::arch::global_asm!(
        "// rdi = stack pointer, rsi = destination",
        "mov rsp, rdi",
        "push 0",
        "popfq",
        "xor edx, edx",
        "jmp rsi",
    );

    #[cfg(target_arch = "x86")]
    core::arch::global_asm!(
        "// eax = stack pointer, edx = destination (regparm(3) caller saved)",
        "mov esp, eax",
        "push 0",
        "popfd",
        "xor edx, edx",
        "jmp edx",
    );

    extern "C" {
        fn loader_branch(stack_pointer: Word, destination: Word) -> !;
    }

    pub struct RawSyscalls;

    impl Syscalls for RawSyscalls {
        unsafe fn close(&mut self, fd: Word) -> isize {
            syscall1(arch::CLOSE, fd)
        }

        unsafe fn open(&mut self, path: Word) -> Word {
            #[cfg(not(target_arch = "aarch64"))]
            {
                syscall3(arch::OPEN, path, O_RDONLY, 0) as Word
            }
            #[cfg(target_arch = "aarch64")]
            {
                syscall4(arch::OPENAT, AT_FDCWD, path, O_RDONLY, 0) as Word
            }
        }

        unsafe fn mmap(
            &mut self,
            addr: Word,
            len: Word,
            prot: Word,
            flags: Word,
            fd: Word,
            off: Word,
        ) -> isize {
            syscall6(arch::MMAP, addr, len, prot, flags, fd, off)
        }

        unsafe fn mprotect(&mut self, addr: Word, len: Word, prot: Word) -> isize {
            syscall3(arch::MPROTECT, addr, len, prot)
        }

        unsafe fn prctl(&mut self, option: Word, arg2: Word, arg3: Word) -> isize {
            syscall3(arch::PRCTL, option, arg2, arg3)
        }

        unsafe fn execve_traced(&mut self, sp: Word, entry: Word) -> isize {
            syscall6(arch::EXECVE, 1, sp, entry, 2, 3, 4)
        }

        unsafe fn branch(&mut self, sp: Word, entry: Word) -> ! {
            loader_branch(sp, entry)
        }

        fn fatal(&mut self) -> ! {
            unsafe { syscall1(arch::EXIT, FATAL_STATUS) };
            loop {
                core::hint::spin_loop();
            }
        }
    }

    /// Loader entry point: PRoot jumps here with the script in the first
    /// argument register, exactly like the C `_start(void *cursor)`.
    ///
    /// # Safety
    /// Only valid as a process entry point prepared by PRoot.
    pub unsafe fn run(cursor: *mut LoadStatement) -> ! {
        let mut sys = RawSyscalls;
        interpret(&mut sys, cursor)
    }
}

#[cfg(all(not(test), target_os = "android"))]
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    raw::RawSyscalls.fatal();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default, Debug)]
    struct Mock {
        opened: Vec<Word>,
        closed: Vec<Word>,
        maps: Vec<(Word, Word, Word, Word, Word, Word)>,
        protected: Vec<(Word, Word, Word)>,
        branched: Option<(Word, Word)>,
        names: Vec<Word>,
        fatal: bool,
    }

    impl Syscalls for Mock {
        unsafe fn close(&mut self, fd: Word) -> isize {
            self.closed.push(fd);
            0
        }
        unsafe fn open(&mut self, path: Word) -> Word {
            self.opened.push(path);
            7
        }
        unsafe fn mmap(
            &mut self,
            addr: Word,
            len: Word,
            prot: Word,
            flags: Word,
            fd: Word,
            off: Word,
        ) -> isize {
            self.maps.push((addr, len, prot, flags, fd, off));
            addr as isize
        }
        unsafe fn mprotect(&mut self, addr: Word, len: Word, prot: Word) -> isize {
            self.protected.push((addr, len, prot));
            0
        }
        unsafe fn prctl(&mut self, _option: Word, arg2: Word, _arg3: Word) -> isize {
            self.names.push(arg2);
            0
        }
        unsafe fn execve_traced(&mut self, sp: Word, entry: Word) -> isize {
            self.branched = Some((sp, entry));
            0
        }
        unsafe fn branch(&mut self, sp: Word, entry: Word) -> ! {
            self.branched = Some((sp, entry));
            std::panic::resume_unwind(Box::new(()));
        }
        fn fatal(&mut self) -> ! {
            self.fatal = true;
            std::panic::resume_unwind(Box::new(()));
        }
    }

    /// Run `script` through the interpreter with a fresh mock.
    unsafe fn run_script(script: &mut [Word]) -> Result<Mock, Mock> {
        let mut mock = Mock::default();
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            interpret(&mut mock, script.as_mut_ptr().cast())
        }));
        match result {
            Ok(never) => match never {},
            Err(_) => Err(mock),
        }
    }

    #[test]
    fn statement_sizes_match_the_c_abi() {
        let word = size_of::<Word>();
        assert_eq!(SIZE_OPEN, 2 * word);
        assert_eq!(SIZE_MMAP, 6 * word);
        assert_eq!(SIZE_MAKE_STACK_EXEC, 2 * word);
        assert_eq!(SIZE_START, 8 * word);
        // action word + the largest union member (start = 7 words)
        assert_eq!(size_of::<LoadStatement>(), 8 * word);
    }

    #[test]
    fn clear_handles_misaligned_ranges() {
        let bytes = [0xAAu8; 32];
        let start = bytes.as_ptr() as Word + 3;
        let end = start + 10;
        unsafe { clear(start, end) };
        assert_eq!(&bytes[..3], &[0xAA; 3]);
        assert_eq!(&bytes[3..13], &[0; 10]);
        assert_eq!(&bytes[13..], &[0xAA; 19]);
    }

    #[test]
    fn basename_returns_last_component() {
        let path = b"/usr/bin/sh\0";
        let addr = unsafe { basename(path.as_ptr() as Word) };
        let offset = addr - path.as_ptr() as Word;
        assert_eq!(&path[offset..], b"sh\0");
    }

    #[test]
    fn basename_of_bare_name_returns_start() {
        let path = b"sh\0";
        let addr = unsafe { basename(path.as_ptr() as Word) };
        assert_eq!(addr, path.as_ptr() as Word);
    }

    #[test]
    fn mmap_statement_is_followed_by_start_and_branches() {
        // open, mmap file, start
        let mut script = vec![0usize; 2 + 6 + 8];
        script[0] = LOAD_ACTION_OPEN;
        script[1] = 0x1000;
        script[2] = LOAD_ACTION_MMAP_FILE;
        script[3] = 0x2000; // addr
        script[4] = 0x1000; // length
        script[5] = 5; // prot
        script[6] = 0; // offset
        script[7] = 0; // clear_length
        script[8] = LOAD_ACTION_START;
        let argv0 = b"/bin/sh\0";
        let argv0_addr = argv0.as_ptr() as Word;
        let mut stack: Vec<usize> = vec![1, argv0_addr, 0 /*argv end*/, 0 /*envp end*/];
        stack.extend_from_slice(&[AT_BASE, 0, AT_EXECFN, 0xdead, AT_NULL, 0]);
        let stack_ptr = stack.as_ptr() as Word;
        script[9] = stack_ptr; // stack_pointer
        script[10] = 0x3000; // entry_point
        script[11] = 0x1; // at_phdr
        script[12] = 0x2; // at_phent
        script[13] = 0x3; // at_phnum
        script[14] = 0x4; // at_entry
        script[15] = argv0_addr; // at_execfn (raw_path string)

        let mock = unsafe { run_script(&mut script) }.unwrap_err();
        assert!(!mock.fatal);
        assert_eq!(mock.opened, vec![0x1000]);
        assert_eq!(mock.maps.len(), 1);
        assert_eq!(mock.maps[0].0, 0x2000);
        assert_eq!(mock.maps[0].3, MAP_PRIVATE | MAP_FIXED);
        assert_eq!(mock.branched, Some((stack_ptr, 0x3000)));
        // auxv starts after argc, argv[], envp[]: index 4.
        // AT_BASE is patched from the first file mapping, AT_EXECFN from
        // the initial stack.
        assert_eq!(stack[4], AT_BASE);
        assert_eq!(stack[5], 0x2000);
        assert_eq!(stack[6], AT_EXECFN);
        // AT_EXECFN is the argv[0] address from the initial stack, not the
        // kernel-provided loader path.
        assert_eq!(stack[7], argv0_addr);
        // PR_SET_NAME got the basename of argv[0].
        assert_eq!(mock.names, vec![argv0_addr + 5]);
        assert_eq!(mock.closed, vec![7]);
    }

    #[test]
    fn unknown_action_is_fatal() {
        let mut script = vec![99usize, 0];
        let mock = unsafe { run_script(&mut script) }.unwrap_err();
        assert!(mock.fatal);
    }

    #[test]
    fn mmap_mismatch_is_fatal() {
        struct BadMap(Mock);
        impl Syscalls for BadMap {
            unsafe fn close(&mut self, fd: Word) -> isize {
                self.0.close(fd)
            }
            unsafe fn open(&mut self, path: Word) -> Word {
                self.0.open(path)
            }
            unsafe fn mmap(
                &mut self,
                _addr: Word,
                _len: Word,
                _prot: Word,
                _flags: Word,
                _fd: Word,
                _off: Word,
            ) -> isize {
                -1
            }
            unsafe fn mprotect(&mut self, addr: Word, len: Word, prot: Word) -> isize {
                self.0.mprotect(addr, len, prot)
            }
            unsafe fn prctl(&mut self, a: Word, b: Word, c: Word) -> isize {
                self.0.prctl(a, b, c)
            }
            unsafe fn execve_traced(&mut self, sp: Word, entry: Word) -> isize {
                self.0.execve_traced(sp, entry)
            }
            unsafe fn branch(&mut self, sp: Word, entry: Word) -> ! {
                self.0.branch(sp, entry)
            }
            fn fatal(&mut self) -> ! {
                self.0.fatal()
            }
        }

        let mut script = vec![0usize; 2 + 6];
        script[0] = LOAD_ACTION_MMAP_ANON;
        script[2] = LOAD_ACTION_MMAP_FILE;
        script[3] = 0x2000;
        script[4] = 0x1000;
        let mut buf = script.clone();
        let inner = Mock::default();
        let mut sys = BadMap(inner);
        let err = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe {
            interpret(&mut sys, buf.as_mut_ptr().cast())
        }))
        .unwrap_err();
        assert!(sys.0.fatal);
        drop(err);
    }
}
