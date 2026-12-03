//! Constants and helpers shared by the whole port.
//!
//! PRoot is built for a host kernel of the same architecture as the guest it
//! emulates, so the architecture is chosen at compile time, like `arch.h`.

#![allow(dead_code)]

use std::os::raw::{c_int, c_uint, c_ulong};

pub type Word = std::os::raw::c_ulong;
pub type Byte = u8;

/// A syscall number PRoot "voids": it is valid on the host but has no effect.
#[cfg(target_arch = "aarch64")]
pub const SYSCALL_AVOIDER: Word = !0u64 as Word; // -1
#[cfg(target_arch = "arm")]
pub const SYSCALL_AVOIDER: Word = 222; // tuxcall(2)
#[cfg(not(any(target_arch = "aarch64", target_arch = "arm")))]
pub const SYSCALL_AVOIDER: Word = !1u64 as Word; // -2

/// Size of a syscall instruction, in bytes.
#[cfg(target_arch = "aarch64")]
pub const SYSTRAP_SIZE: Word = 4;
#[cfg(target_arch = "arm")]
pub const SYSTRAP_SIZE: Word = 4;
#[cfg(target_arch = "x86_64")]
pub const SYSTRAP_SIZE: Word = 2;
#[cfg(target_arch = "x86")]
pub const SYSTRAP_SIZE: Word = 2;

#[cfg(target_arch = "aarch64")]
pub const LOADER_ADDRESS: usize = 0x5400000000;
#[cfg(target_arch = "arm")]
pub const LOADER_ADDRESS: usize = 0x20000000;
#[cfg(target_arch = "x86_64")]
pub const LOADER_ADDRESS: usize = 0x600000000000;
#[cfg(target_arch = "x86")]
pub const LOADER_ADDRESS: usize = 0xa0000000;

pub const PSR_MODE32_BIT: u64 = 0x00000010;
pub const PSR_T_BIT: u32 = 0x20;

pub const HOST_ROOTFS: &str = "/host-rootfs";

// Linux ABI values PRoot depends on; the C code gets them from headers whose
// availability differs between build hosts, so they are pinned here.
pub const AT_NULL: Word = 0;
pub const AT_PHDR: Word = 3;
pub const AT_PHENT: Word = 4;
pub const AT_PHNUM: Word = 5;
pub const AT_BASE: Word = 7;
pub const AT_ENTRY: Word = 9;
pub const AT_RANDOM: Word = 25;
pub const AT_EXECFN: Word = 31;
pub const AT_SYSINFO: Word = 32;
pub const AT_SYSINFO_EHDR: Word = 33;
pub const AT_FDCWD: i32 = -100;
pub const AT_SYMLINK_FOLLOW: Word = 0x400;
pub const AT_SYMLINK_NOFOLLOW: Word = 0x100;
pub const AT_REMOVEDIR: Word = 0x200;
pub const AT_EMPTY_PATH: Word = 0x1000;

pub const IN_DONT_FOLLOW: Word = 0x0200_0000;


pub const PTRACE_O_TRACESYSGOOD: Word = 0x0000_0001;
pub const PTRACE_O_TRACEFORK: Word = 0x0000_0002;
pub const PTRACE_O_TRACEVFORK: Word = 0x0000_0004;
pub const PTRACE_O_TRACECLONE: Word = 0x0000_0008;
pub const PTRACE_O_TRACEEXEC: Word = 0x0000_0010;
pub const PTRACE_O_TRACEVFORKDONE: Word = 0x0000_0020;
pub const PTRACE_O_TRACEEXIT: Word = 0x0000_0040;
pub const PTRACE_O_TRACESECCOMP: Word = 0x0000_0080;
pub const PTRACE_O_EXITKILL: Word = 0x0010_0000;
pub const PTRACE_O_SUSPEND_SECCOMP: Word = 0x0020_0000;

pub const PTRACE_EVENT_FORK: c_int = 1;
pub const PTRACE_EVENT_VFORK: c_int = 2;
pub const PTRACE_EVENT_CLONE: c_int = 3;
pub const PTRACE_EVENT_EXEC: c_int = 4;
pub const PTRACE_EVENT_VFORK_DONE: c_int = 5;
pub const PTRACE_EVENT_EXIT: c_int = 6;
pub const PTRACE_EVENT_SECCOMP: c_int = 7;
pub const PTRACE_EVENT_SECCOMP2: c_int = 8;
pub const PTRACE_EVENT_STOP: c_int = 128;

pub const NT_PRSTATUS: i32 = 1;
pub const NT_ARM_SYSTEM_CALL: i32 = 0x404;
pub const NT_ARM_VFP: i32 = 0x400;

pub const ADDR_NO_RANDOMIZE: Word = 0x0040_0000;
pub const PR_SET_NAME: i32 = 15;
pub const PR_SET_NO_NEW_PRIVS: i32 = 38;
pub const PR_GET_NO_NEW_PRIVS: i32 = 39;
pub const PR_SET_SECCOMP: i32 = 22;
pub const PR_GET_AUXV: i32 = 0x4155_4156;
pub const SECCOMP_MODE_FILTER: Word = 2;
pub const SECCOMP_RET_KILL_PROCESS: u32 = 0x8000_0000;
pub const SECCOMP_RET_ALLOW: u32 = 0x7fff_0000;
pub const SECCOMP_RET_TRACE: u32 = 0x7ff0_0000;
pub const SECCOMP_RET_TRAP: u32 = 0x0003_0000;

pub const FUTEX_PRIVATE_FLAG: Word = 128;
pub const EFD_SEMAPHORE: Word = 1;
pub const F_DUPFD_CLOEXEC: Word = 1030;

pub const SYS_ACCEPT4: Word = 18;

pub const MAP_PRIVATE: Word = 0x02;
pub const MAP_FIXED: Word = 0x10;
pub const MAP_ANONYMOUS: Word = 0x20;
pub const PROT_READ: Word = 0x1;
pub const PROT_WRITE: Word = 0x2;
pub const PROT_EXEC: Word = 0x4;
pub const PROT_GROWSDOWN: Word = 0x0100_0000;

pub const ARCH_SET_GS: Word = 0x1001;
pub const ARCH_SET_FS: Word = 0x1002;
pub const ARCH_GET_FS: Word = 0x1003;
pub const ARCH_GET_GS: Word = 0x1004;

pub const RESOLVE_NO_MAGICLINKS: u64 = 0x02;
pub const RESOLVE_IN_ROOT: u64 = 0x10;

pub const CLONE_NEWNS: Word = 0x0002_0000;
pub const CLONE_NEWNET: Word = 0x4000_0000;
pub const CLONE_NEWUTS: Word = 0x0400_0000;
pub const CLONE_NEWIPC: Word = 0x0800_0000;
pub const CLONE_NEWPID: Word = 0x2000_0000;
pub const CLONE_NEWCGROUP: Word = 0x0200_0000;
pub const CLONE_NEWUSER: Word = 0x1000_0000;
pub const CLONE_NEWTIME: Word = 0x0000_0080;

/// `CLONE_NEW*` flags PRoot strips from clone(2) so the would-be namespace
/// stays emulated.
pub const CLONE_NEW_ANY: Word =
    CLONE_NEWNS | CLONE_NEWNET | CLONE_NEWUTS | CLONE_NEWIPC | CLONE_NEWPID | CLONE_NEWCGROUP
        | CLONE_NEWUSER | CLONE_NEWTIME;

pub const KERNEL_VERSION: u32 = (4 << 16) | (8 << 8);

pub const RED_ZONE_SIZE: usize = 0;

pub const PATH_MAX: usize = 4096;
pub const NAME_MAX: usize = 255;
/// `struct open_how` of openat2(2).
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct ProotOpenHow {
    pub flags: u64,
    pub mode: u64,
    pub resolve: u64,
}

/// `CLONE_*` bits that make a new task share resources with its parent.
pub const CLONE_FS: Word = 0x0000_0200;
pub const CLONE_FILES: Word = 0x0000_0400;
pub const CLONE_VM: Word = 0x0000_0100;

/// Strip AArch64 pointer tags (`arch.h: untag_pointer`).
#[inline]
#[cfg(target_arch = "aarch64")]
pub fn untag_pointer(addr: Word) -> Word {
    addr & 0x00FF_FFFF_FFFF_FFFF
}

#[inline]
#[cfg(not(target_arch = "aarch64"))]
pub fn untag_pointer(addr: Word) -> Word {
    addr
}

/// `TALLOC_FREE(ctx)`: free and clear the pointer.
pub unsafe fn talloc_free_ctx(ctx: &mut crate::talloc::Ctx) {
    crate::talloc::talloc_free(*ctx);
    *ctx = std::ptr::null_mut();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn syscall_avoider_differs_per_arch() {
        #[cfg(target_arch = "arm")]
        assert_eq!(SYSCALL_AVOIDER, 222);
        #[cfg(target_arch = "aarch64")]
        assert_eq!(SYSCALL_AVOIDER as isize, -1);
    }

    #[test]
    fn open_how_matches_kernel_layout() {
        assert_eq!(std::mem::size_of::<ProotOpenHow>(), 24);
    }
}

#[allow(dead_code)]
pub type Ulong = c_ulong;

/// `PATH_SEPARATOR` of `path/path.h`.
pub const PATH_SEPARATOR: u8 = b'/';

/// File type bits (`compat.h`).
pub const S_IFMT: u32 = 0o170000;
pub const S_IFSOCK: u32 = 0o140000;
pub const S_IFLNK: u32 = 0o120000;
pub const S_IFREG: u32 = 0o100000;
pub const S_IFBLK: u32 = 0o060000;
pub const S_IFDIR: u32 = 0o040000;
pub const S_IFCHR: u32 = 0o020000;
pub const S_IFIFO: u32 = 0o010000;

/// `errno` location: bionic calls it `__errno`.
#[cfg(target_os = "android")]
pub fn errno_location() -> *mut std::os::raw::c_int {
    unsafe { libc::__errno() }
}

#[cfg(not(target_os = "android"))]
pub fn errno_location() -> *mut std::os::raw::c_int {
    unsafe { libc::__errno_location() }
}

/// `PTRACE_GETSIGMASK`/`PTRACE_SETSIGMASK`, absent from the libc crate.
pub const PTRACE_GETSIGMASK: libc::c_uint = 0x420a;
pub const PTRACE_SETSIGMASK: libc::c_uint = 0x420b;

/// `ptrace()`: bionic declares the request as `int`, glibc as `unsigned int`.
#[cfg(target_os = "android")]
pub unsafe fn ptrace(
    request: libc::c_uint,
    pid: libc::pid_t,
    addr: *mut libc::c_void,
    data: *mut libc::c_void,
) -> libc::c_long {
    libc::ptrace(request as libc::c_int, pid, addr, data)
}

#[cfg(not(target_os = "android"))]
pub unsafe fn ptrace(
    request: libc::c_uint,
    pid: libc::pid_t,
    addr: *mut libc::c_void,
    data: *mut libc::c_void,
) -> libc::c_long {
    libc::ptrace(request, pid, addr, data)
}

/// `__WALL`/`__WCLONE`, from the `wait(2)` manual page.
pub const __WALL: c_int = 0x40000000;
pub const __WCLONE: c_int = 0x20000000;
pub const __WALL_PTRACE: c_int = __WALL;

/// `errno` value, as `__errno_location()` reads it.
pub fn errno_location_errno() -> c_int {
    unsafe { *errno_location() }
}

/// `CLONE_*` flags, from `<linux/sched.h>`.
pub const CLONE_PARENT: Word = 0x0000_8000;
pub const CLONE_VFORK: Word = 0x0000_4000;
pub const CLONE_THREAD: Word = 0x0001_0000;
pub const CLONE_PTRACE: Word = 0x0000_2000;
pub const CLONE_SETTLS: Word = 0x0008_0000;
pub const CLONE_PARENT_SETTID: Word = 0x0010_0000;
pub const CLONE_CHILD_CLEARTID: Word = 0x0020_0000;
pub const CLONE_CHILD_SETTID: Word = 0x0100_0000;

/// `PTRACE_*` requests that Android's `libc` does not define.
pub const SYS_SECCOMP: c_int = 1;

/// The `PTRACE_*` requests, as `libc` spells them on Linux.
pub const PTRACE_TRACEME: c_uint = 0;
pub const PTRACE_PEEKTEXT: c_uint = 1;
pub const PTRACE_PEEKDATA: c_uint = 2;
pub const PTRACE_PEEKUSER: c_uint = 3;
pub const PTRACE_POKETEXT: c_uint = 4;
pub const PTRACE_POKEDATA: c_uint = 5;
pub const PTRACE_POKEUSER: c_uint = 6;
pub const PTRACE_CONT: c_uint = 7;
pub const PTRACE_KILL: c_uint = 8;
pub const PTRACE_SINGLESTEP: c_uint = 9;
pub const PTRACE_GETREGS: c_uint = 12;
pub const PTRACE_SETREGS: c_uint = 13;
pub const PTRACE_GETFPREGS: c_uint = 14;
pub const PTRACE_SETFPREGS: c_uint = 15;
pub const PTRACE_ATTACH: c_uint = 16;
pub const PTRACE_DETACH: c_uint = 17;
pub const PTRACE_GETFPXREGS: c_uint = 18;
pub const PTRACE_SETFPXREGS: c_uint = 19;
pub const PTRACE_SET_SYSCALL: c_uint = 23;
pub const PTRACE_SYSCALL: c_uint = 24;
pub const PTRACE_GET_THREAD_AREA: c_uint = 25;
pub const PTRACE_SET_THREAD_AREA: c_uint = 26;
pub const PTRACE_GETVFPREGS: c_uint = 27;
pub const PTRACE_SETVFPREGS: c_uint = 28;
pub const PTRACE_SINGLEBLOCK: c_uint = 33;
pub const PTRACE_SETOPTIONS: c_uint = 16896;
pub const PTRACE_GETEVENTMSG: c_uint = 16897;
pub const PTRACE_GETSIGINFO: c_uint = 16898;
pub const PTRACE_SETSIGINFO: c_uint = 16899;
pub const PTRACE_GETREGSET: c_uint = 16900;
pub const PTRACE_SETREGSET: c_uint = 16901;
pub const PTRACE_SEIZE: c_uint = 16902;
pub const PTRACE_INTERRUPT: c_uint = 16903;
pub const PTRACE_LISTEN: c_uint = 16904;
pub const PTRACE_ARCH_PRCTL: c_uint = 16910;

pub const S_ISUID: u32 = 0o4000;
pub const S_ISGID: u32 = 0o2000;
pub const S_IRWXU: u32 = 0o700;
pub const S_IRUSR: u32 = 0o400;
pub const S_IWUSR: u32 = 0o200;
pub const S_IXUSR: u32 = 0o100;
pub const S_IRWXG: u32 = 0o070;
pub const S_IRWXO: u32 = 0o007;
