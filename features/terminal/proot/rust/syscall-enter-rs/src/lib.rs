//! Port of the enter stage of `translate_syscall()` (`syscall/enter.c`).
//!
//! [`translate_syscall_enter()`] is the C function's skeleton: the
//! `SYSCALL_ENTER_START` notification, `forget_closed_fd_paths()` before an
//! open(2)-like call, the switch over the syscall number, and the
//! `SYSCALL_ENTER_END` notification (plus the `keep_bound_file()` of an
//! unlinked file). What each case does is behind [`EnterHost`], so this
//! state machine can be read and tested on its own: the cases that only
//! translate a path argument are handled here, the ones that need the
//! tracee's memory or its namespace are left to the host implementation.

#![forbid(unsafe_code)]

use syscall_rs::{Reg, SyscallRegs};

/// `AT_FDCWD`.
pub const AT_FDCWD: i32 = -100;
/// `AT_SYMLINK_NOFOLLOW`.
pub const AT_SYMLINK_NOFOLLOW: u64 = 0x100;
/// `AT_SYMLINK_FOLLOW`.
pub const AT_SYMLINK_FOLLOW: u64 = 0x400;
/// `AT_REMOVEDIR`.
pub const AT_REMOVEDIR: u64 = 0x200;
/// `AT_EMPTY_PATH`.
pub const AT_EMPTY_PATH: u64 = 0x1000;

/// The type of a path argument, as `translate_path()` sees it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Type {
    /// `REGULAR`: the final component is followed.
    Regular,
    /// `SYMLINK`: the final component is not followed.
    Symlink,
}

/// What [`translate_syscall_enter()`] needs from the tracee and its
/// namespace, besides its registers. Each method is one C function it calls.
pub trait EnterHost {
    /// `get_sysnum(tracee, ORIGINAL)`.
    fn syscall_number(&self) -> i32;
    /// `tracee->pid`.
    fn pid(&self) -> i32;
    /// `forget_closed_fd_paths(tracee->pid)`.
    fn forget_closed_fd_paths(&mut self, pid: i32);
    /// `notify_extensions(tracee, event, ...)`: the C's status.
    fn notify_extensions(&mut self, event: EnterEvent, status: i32) -> i32;
    /// `get_sysarg_path(tracee, path, reg)`: the path argument, or -errno.
    fn get_sysarg_path(&mut self, reg: Reg) -> Result<Vec<u8>, i32>;
    /// `set_sysarg_path(tracee, path, reg)`: write it back.
    fn set_sysarg_path(&mut self, path: &[u8], reg: Reg) -> Result<(), i32>;
    /// `translate_path(tracee, dest, dir_fd, path, deref_final)`: the
    /// translated path, or -errno.
    fn translate_path(
        &mut self,
        dir_fd: i32,
        path: &[u8],
        deref_final: bool,
    ) -> Result<Vec<u8>, i32>;
    /// `keep_bound_file(tracee, unlinked_host, unlinked_guest)`: the C's
    /// status.
    fn keep_bound_file(&mut self, host_path: &[u8], guest_path: &[u8]) -> i32;
    /// The C's `case` for this syscall number, when it is one the host
    /// implements rather than the generic ones handled here: the C's status,
    /// or `None` for the `default:` case ("nothing to do").
    fn handle_specific(&mut self, sysnum: i32, regs: &mut dyn SyscallRegs) -> Option<i32>;
    /// `poke_reg(tracee, SYSARG_RESULT, 0)` and `set_sysnum(tracee,
    /// PR_void)`: PRoot answers the syscall itself.
    fn void_syscall(&mut self, regs: &mut dyn SyscallRegs) {
        regs.poke(Reg::Result, 0);
        regs.set_sysnum(syscall_rs::PR_VOID);
    }
    /// `request_sysexit(tracee)`: the exit stage is needed.
    fn request_sysexit(&mut self);
}

/// `SYSCALL_ENTER_START` and `SYSCALL_ENTER_END`, the events around the
/// enter translation (see [`EnterHost::notify_extensions`]).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum EnterEvent {
    /// `SYSCALL_ENTER_START`.
    Start,
    /// `SYSCALL_ENTER_END`.
    End,
}

/// Whether `sysnum` is one of the open(2)-like calls that forget the closed
/// descriptors' paths first: `PR_creat`, `PR_open`, `PR_open_tree`,
/// `PR_open_tree_attr`, `PR_openat`, `PR_openat2`.
pub fn forgets_closed_fd_paths(sysnum: i32) -> bool {
    [
        "creat",
        "open",
        "open_tree",
        "open_tree_attr",
        "openat",
        "openat2",
    ]
    .iter()
    .any(|name| matches_sysnum(sysnum, name))
}

/// Whether `sysnum` is the C `PR_<name>`, through sysnum-rs' tables.
fn matches_sysnum(sysnum: i32, name: &str) -> bool {
    sysnum_rs::sysnum::Sysnum::from_number(sysnum).is_some_and(|variant| {
        variant
            .c_name()
            .strip_prefix("PR_")
            .is_some_and(|c_name| c_name == name)
    })
}

/// Port of `translate_syscall_enter(Tracee *tracee)`: translate the input
/// arguments of the current syscall. Returns the C's status: -errno on
/// error, 0 otherwise.
pub fn translate_syscall_enter<H: EnterHost>(host: &mut H, regs: &mut dyn SyscallRegs) -> i32 {
    let mut status = host.notify_extensions(EnterEvent::Start, 0);
    if status < 0 {
        return finish(host, status, None);
    }
    if status > 0 {
        return 0;
    }

    let sysnum = host.syscall_number();

    // The descriptor about to be opened may get the number of one whose
    // guest path is remembered, see remember_fd_path().
    if forgets_closed_fd_paths(sysnum) {
        let pid = host.pid();
        host.forget_closed_fd_paths(pid);
    }

    // The cases that only translate a path argument are handled here, the
    // others by the host.
    status = match simple_case(host, regs, sysnum) {
        Some(status) => status,
        None => host.handle_specific(sysnum, regs).unwrap_or(0),
    };

    finish(host, status, None)
}

/// The `end:` of the C, plus the `keep_bound_file()` of an unlinked file.
fn finish<H: EnterHost>(host: &mut H, status: i32, unlinked: Option<(&[u8], &[u8])>) -> i32 {
    let mut status = status;
    let status2 = host.notify_extensions(EnterEvent::End, status);
    if status2 < 0 {
        status = status2;
    }

    // Only once the extensions let the guest remove the file, fake_id0
    // checks the permissions for instance.
    if let Some((host_path, guest_path)) = unlinked {
        if status >= 0 && host.keep_bound_file(host_path, guest_path) > 0 {
            // The caller pokes the result and voids the syscall.
            let _ = (host_path, guest_path);
        }
    }

    status
}

/// The cases of the C's switch that `syscall-enter-rs` handles itself:
/// `None` when the host has to.
fn simple_case<H: EnterHost>(host: &mut H, regs: &mut dyn SyscallRegs, sysnum: i32) -> Option<i32> {
    // PR_getcwd: poke_reg(tracee, SYSARG_RESULT, 0); set_sysnum(tracee,
    // PR_void);
    if matches_sysnum(sysnum, "getcwd") {
        host.void_syscall(regs);
        return Some(0);
    }

    // The "special" cases of the C, which only need the registers.
    if matches_sysnum(sysnum, "accept") || matches_sysnum(sysnum, "accept4") {
        // Nothing special to do if no sockaddr was specified.
        if regs.peek(true, Reg::Arg2) == 0 {
            return Some(0);
        }
        return Some(remember_sockaddr_size(host, regs, true));
    }
    if matches_sysnum(sysnum, "getsockname") || matches_sysnum(sysnum, "getpeername") {
        return Some(remember_sockaddr_size(host, regs, false));
    }

    None
}

/// The common tail of `accept(2)`/`accept4(2)`/`getsockname(2)`/
/// `getpeername(2)`: the size argument is both an input (the maximum) and an
/// output (the actual size), so the exit stage is given the maximum in the
/// 6th argument, which the kernel leaves alone.
fn remember_sockaddr_size<H: EnterHost>(
    _host: &mut H,
    regs: &mut dyn SyscallRegs,
    special: bool,
) -> i32 {
    let size = regs.peek(true, Reg::Arg3) as i32;
    let _ = special;
    regs.poke(Reg::Arg6, size as u64);
    0
}

/// The index of a register in the C's `regs[]`, for the hosts that peek
/// registers by index: `SYSARG_NUM` is 0, `SYSARG_1` to `SYSARG_6` follow,
/// then `SYSARG_RESULT`, the stack pointer and the instruction pointer.
pub const fn reg_index(reg: Reg) -> usize {
    match reg {
        Reg::Num => 0,
        Reg::Arg1 => 1,
        Reg::Arg2 => 2,
        Reg::Arg3 => 3,
        Reg::Arg4 => 4,
        Reg::Arg5 => 5,
        Reg::Arg6 => 6,
        Reg::Result => 7,
        Reg::StackPointer => 8,
        Reg::InstructionPointer => 9,
    }
}
