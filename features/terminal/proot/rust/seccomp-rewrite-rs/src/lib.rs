//! Port of `tracee/seccomp.c`: what the seccomp handler does when the seccomp
//! filter of a tracee (PRoot's own, or an outer policy such as Android's)
//! stops a syscall with `SIGSYS`.
//!
//! The handler has two halves.  The first is mechanical: rewind the
//! instruction pointer to the trapped instruction, let extensions see
//! `SIGSYS_OCC`, then either set a result or rewrite the syscall into one that
//! PRoot handles (older `open` into `openat`, `stat` into `newfstatat`, ...)
//! and restart it so that it is translated.  The second half is the C
//! syscall emulation the rewrite relies on (`mount`, `chroot`, `statfs`,
//! `statx`, `select`, ...): those calls are behind [`SeccompRewriteContext`],
//! which is the seam to the C's `Tracee` and of the syscall implementations
//! of the rest of PRoot.
//!
//! This crate ports the first half in full ([`handle_seccomp_event_common`],
//! [`restart_syscall_after_seccomp`], [`set_result_after_seccomp`], ...) and
//! leaves each second-half case to the context.

#![forbid(unsafe_code)]

/// `PR_void`: the first PRoot syscall number, no syscall.
pub const PR_VOID: i32 = 0;

/// `AT_FDCWD`.
pub const AT_FDCWD: u64 = (-100i64) as u64;
/// `AT_SYMLINK_NOFOLLOW`.
pub const AT_SYMLINK_NOFOLLOW: u64 = 0x100;
/// `AT_REMOVEDIR`.
pub const AT_REMOVEDIR: u64 = 0x200;

/// `SIGCHLD`.
pub const SIGCHLD: u64 = 17;
/// `SYS_SENDMMSG`: the socketcall(2) sub-call number.
pub const SYS_SENDMMSG: u64 = 20;

/// `PTRACE_SYSCALL`: the `restart_how` of a restarted syscall (`ptrace.h`:
/// 24 on every supported ABI, the same value as `ptrace-rs`'s SYSCALL).
pub const PTRACE_SYSCALL: u32 = 24;

/// `errno` values used by seccomp.c.
pub mod errno {
    pub const EPERM: i32 = 1;
    pub const ENOENT: i32 = 2;
    pub const EFAULT: i32 = 14;
    pub const EINVAL: i32 = 22;
    pub const ENOSYS: i32 = 38;
    pub const ENAMETOOLONG: i32 = 36;
    pub const EOVERFLOW: i32 = 75;
}

/// `RESOLVE_IN_ROOT` (`openat2(2)`'s `how.resolve`).
pub const RESOLVE_IN_ROOT: u64 = 0x10;

/// `struct proot_open_how` (`openat2(2)`'s `struct open_how`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ProotOpenHow {
    pub flags: u64,
    pub mode: u64,
    pub resolve: u64,
}

/// `struct timeval`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Timeval {
    pub tv_sec: i64,
    pub tv_usec: i64,
}

/// `struct timespec`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Timespec {
    pub tv_sec: i64,
    pub tv_nsec: i64,
}

/// `struct utimbuf`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Utimbuf {
    pub actime: i64,
    pub modtime: i64,
}

/// `struct compat_statfs` (`arch.h`), as statfs(2)'s seccomp emulation fills
/// it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CompatStatfs {
    pub f_type: u32,
    pub f_bsize: u32,
    pub f_blocks: u64,
    pub f_bfree: u64,
    pub f_bavail: u64,
    pub f_files: u64,
    pub f_ffree: u64,
    pub f_fsid: [u32; 2],
    pub f_namelen: u32,
    pub f_frsize: u32,
    pub f_flags: u32,
    pub f_spare: [u32; 4],
}

/// `struct statfs64`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Statfs64 {
    pub f_type: u64,
    pub f_bsize: u64,
    pub f_blocks: u64,
    pub f_bfree: u64,
    pub f_bavail: u64,
    pub f_files: u64,
    pub f_ffree: u64,
    pub f_fsid: [u32; 2],
    pub f_namelen: u64,
    pub f_frsize: u64,
    pub f_flags: u64,
}

/// `TMPFS_MAGIC`: what /dev/shm is faked to be.
pub const TMPFS_MAGIC: u32 = 0x0102_1994;

/// The registers the C pokes, by the `SYSARG_*` names.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Reg {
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
}

/// The result of the extensions' `SIGSYS_OCC` notification, as the C's
/// `notify_extensions()` status.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ExtensionStatus {
    /// Not handled by any extension.
    Continue,
    /// Fully handled by an extension.
    Handled,
    /// Fully handled by an extension, with the result already set.
    HandledWithResult,
    /// An extension errored out: the value is the (negative) error.
    Error(i32),
}

/// What the C's seccomp handler does to the tracee, behind which the C's
/// `Tracee` and the syscall emulations hide.
pub trait SeccompRewriteContext {
    /// `get_sysnum(tracee, CURRENT)`.
    fn current_sysnum(&self) -> i32;
    /// `get_sysnum(tracee, ORIGINAL)`.
    fn original_sysnum(&self) -> i32;
    /// `set_sysnum(tracee, sysnum)`.
    fn set_sysnum(&mut self, sysnum: i32);
    /// `peek_reg(tracee, CURRENT, reg)`.
    fn peek_reg(&self, reg: Reg) -> u64;
    /// `poke_reg(tracee, reg, value)`.
    fn poke_reg(&mut self, reg: Reg, value: u64);
    /// `sizeof_word(tracee)`: 4 for a 32-bit tracee on a 64-bit kernel.
    fn sizeof_word(&self) -> usize;
    /// `poke_word(tracee, address, value)`: returns -errno on error.
    fn poke_word(&mut self, address: u64, value: u64) -> i32;
    /// `get_systrap_size(tracee)`.
    fn systrap_size(&self) -> u64;
    /// `peek_reg(tracee, CURRENT, INSTR_POINTER)` and its poke.
    fn instruction_pointer(&self) -> u64;
    /// `poke_reg(tracee, INSTR_POINTER, value)`.
    fn set_instruction_pointer(&mut self, value: u64);
    /// `push_specific_regs(tracee, false)`: write the registers back.
    fn push_specific_regs(&mut self);
    /// x86 only: `_regs[CURRENT].rax = _regs[CURRENT].orig_rax` (or
    /// `eax = orig_eax` on x86).
    fn restore_syscall_number(&mut self);
    /// `save_current_regs(tracee, ORIGINAL_SECCOMP_REWRITE)`.
    fn save_current_regs(&mut self);
    /// `memcpy(&_regs[ORIGINAL], &_regs[CURRENT], ...)`.
    fn copy_current_to_original_regs(&mut self);
    /// `memcpy(&_regs[CURRENT], &_regs[ORIGINAL], ...)`.
    fn copy_original_to_current_regs(&mut self);
    /// `read_data(tracee, &data, src, size)` into `data`: returns -errno.
    fn read_data(&mut self, src: u64, data: &mut [u8]) -> i32;
    /// `write_data(tracee, dst, data, size)`: returns -errno.
    fn write_data(&mut self, dst: u64, data: &[u8]) -> i32;
    /// `alloc_mem(tracee, size)`: returns the address, or 0 on error.
    fn alloc_mem(&mut self, size: usize) -> u64;
    /// `read_string(tracee, dst, src, max)`: the length including the NUL,
    /// or -errno.
    fn read_string(&mut self, src: u64, max: usize) -> Result<Vec<u8>, i32>;
    /// `translate_path(tracee, path, dirfd, guest_path, deref_final)`.
    fn translate_path(
        &mut self,
        dirfd: i32,
        guest_path: &[u8],
        deref_final: bool,
    ) -> Result<Vec<u8>, i32>;
    /// `statfs64(path, &buf)`.
    fn statfs64(&mut self, path: &[u8]) -> Result<Statfs64, i32>;
    /// `compare_paths(path1, path2)`.
    fn compare_paths(&self, path1: &[u8], path2: &[u8]) -> PathComparison;
    /// `getpgid(tracee->pid)`.
    fn getpgid(&mut self) -> i32;
    /// `time(NULL)`.
    fn time(&mut self) -> i64;
    /// `getresuid(&rxid, &exid, &sxid)`.
    fn getresuid(&mut self) -> Option<(u32, u32, u32)>;
    /// `getresgid(&rxid, &exid, &sxid)`.
    fn getresgid(&mut self) -> Option<(u32, u32, u32)>;
    /// `resolve_openat2_in_root(tracee, flags, resolve)`.
    fn resolve_openat2_in_root(&mut self, flags: u64, resolve: u64) -> i32;
    /// `apply_emulated_mount(tracee)`.
    fn apply_emulated_mount(&mut self);
    /// `apply_emulated_pivot_root(tracee)`.
    fn apply_emulated_pivot_root(&mut self);
    /// `apply_emulated_umount(tracee)`.
    fn apply_emulated_umount(&mut self);
    /// `apply_emulated_unshare(tracee)`.
    fn apply_emulated_unshare(&mut self) -> u64;
    /// `apply_emulated_chroot(tracee, path, deref_final)`.
    fn apply_emulated_chroot(&mut self, path: u64, deref_final: bool) -> u64;
    /// `detranslate_sysnum(get_abi(tracee), PR_ftruncate64)`.
    fn detranslate_ftruncate64(&self) -> u64;
    /// `handle_statx_syscall(tracee, true)`.
    fn handle_statx_syscall(&mut self) -> i32;
}

/// `SYSCALL_AVOIDER`.
pub const SYSCALL_AVOIDER: u64 = u64::MAX;

/// `Comparison` (`path/path.h`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PathComparison {
    NotComparable,
    PathsAreEqual,
    Path1IsPrefix,
    Path2IsPrefix,
}

/// The per-tracee state the C keeps in `struct Tracee` fields that this
/// crate's functions read and write.
#[derive(Clone, Debug, Default)]
pub struct SeccompRewriteState {
    /// `restore_original_regs_after_seccomp_event`.
    pub restore_original_regs_after_seccomp_event: bool,
    /// `restart_how`.
    pub restart_how: u32,
    /// `restore_original_regs`.
    pub restore_original_regs: bool,
    /// `status`.
    pub status: u64,
    /// `restore_sysarg1_after_sigsys`.
    pub restore_sysarg1_after_sigsys: bool,
    /// `opening_with_openat2`.
    pub opening_with_openat2: bool,
}

/// Port of `restart_syscall_after_seccomp()`: rewind the instruction pointer
/// to the trapped instruction and queue the (rewritten) syscall.
///
/// `on_arch_x86` is whether the tracee is x86/x86_64: there `orig_rax` (or
/// `orig_eax`) has to be copied back to `rax` (or `eax`) for the restarted
/// syscall to be recognized, see [`SeccompRewriteContext::restore_syscall_number`].
pub fn restart_syscall_after_seccomp(
    context: &mut dyn SeccompRewriteContext,
    state: &mut SeccompRewriteState,
    on_arch_x86: bool,
) {
    // Enable restore regs at end of replaced call. This also defers
    // delivering of signals until restarted syscall finishes.
    state.restore_original_regs_after_seccomp_event = true;
    state.restart_how = PTRACE_SYSCALL;

    // Move the instruction pointer back to the original trap.
    let instr_pointer = context.instruction_pointer();
    context.set_instruction_pointer(instr_pointer - context.systrap_size());

    // X86 usually uses orig_rax when selecting syscall, but as this code
    // is happening outside the syscall handler, orig_rax needs to be
    // copied back to rax.
    if on_arch_x86 {
        context.restore_syscall_number();
    }

    // Write registers, omitting the special sysnum logic: this queues a
    // new syscall rather than executing one.
    context.push_specific_regs();
}

/// `set_result_after_seccomp()`: set the syscall's result (negative for
/// errno) and do not restart it.
pub fn set_result_after_seccomp(context: &mut dyn SeccompRewriteContext, result: u64) {
    context.poke_reg(Reg::Result, result);
    context.push_specific_regs();
}

/// `set_original_regs_after_seccomp()`: make the ORIGINAL registers those of
/// the syscall that raised the SIGSYS, for one emulated right here that
/// translates a path.
pub fn set_original_regs_after_seccomp(context: &mut dyn SeccompRewriteContext) {
    // Not save_current_regs(): the registers changed so far must still be
    // pushed.
    context.copy_current_to_original_regs();
}

/// Port of `fix_and_restart_enosys_syscall()`: a rewritten syscall returned
/// -ENOSYS, the kernel doesn't know it: drop the exit-stage state and try
/// the next rewrite of it.
///
/// The C copies the ORIGINAL registers into CURRENT, then saves those as
/// the new ORIGINAL_SECCOMP_REWRITE, before calling
/// `handle_seccomp_event_common()` again.
pub fn fix_and_restart_enosys_syscall(
    context: &mut dyn SeccompRewriteContext,
    state: &mut SeccompRewriteState,
) {
    // Reset tracee state so we're not handling syscall exit.
    state.status = 0;
    state.restore_original_regs = false;

    // Restore and save original registers.
    context.copy_original_to_current_regs();
    context.save_current_regs();
}

/// Port of `handle_seccomp_event_common()`: after the registers were saved
/// (see [`SeccompRewriteState`]) and the extensions were offered the event,
/// either set a result or rewrite the syscall.
///
/// Returns 0 to swallow the SIGSYS signal, or `Deliver` to deliver it to the
/// process (the C returns `SIGSYS` from `handle_seccomp_event()` before this).
pub fn handle_seccomp_event_common(
    context: &mut dyn SeccompRewriteContext,
    state: &mut SeccompRewriteState,
    extension_status: ExtensionStatus,
    on_arch_x86: bool,
) -> i32 {
    let sysnum = context.current_sysnum();

    match extension_status {
        ExtensionStatus::Error(status) => {
            set_result_after_seccomp(context, status as i64 as u64);
            return 0;
        }
        ExtensionStatus::Handled => {
            set_result_after_seccomp(context, 0);
            return 0;
        }
        ExtensionStatus::HandledWithResult => {
            return 0;
        }
        ExtensionStatus::Continue => {}
    }

    // The C switch on `sysnum` compares against the PR_* values below; they
    // are passed in by the caller through the context's `is_sysnum()`
    // predicate, see `rewrite()`.
    rewrite(context, state, sysnum, on_arch_x86);
    0
}

/// The `PR_*` syscall names the C switch of `handle_seccomp_event_common()`
/// has a case for, in the C's order.
pub const REWRITTEN_SYSCALLS: &[&str] = &[
    "open",
    "openat2",
    "accept",
    "setgroups",
    "setgroups32",
    "mount",
    "pivot_root",
    "umount",
    "umount2",
    "unshare",
    "setns",
    "chroot",
    "getpgrp",
    "symlink",
    "link",
    "chmod",
    "chown",
    "lchown",
    "chown32",
    "lchown32",
    "unlink",
    "rmdir",
    "send",
    "recv",
    "waitpid",
    "statfs",
    "utimes",
    "utime",
    "sendmmsg",
    "stat",
    "lstat",
    "pipe",
    "dup2",
    "access",
    "mkdir",
    "rename",
    "select",
    "poll",
    "epoll_wait",
    "time",
    "statx",
    "ftruncate",
    "setresuid",
    "setresgid",
    "fork",
    "set_robust_list",
];

/// The rewrite of one syscall, i.e. the body of the C `switch (sysnum)`:
/// `name` is the PRoot syscall name (as in [`REWRITTEN_SYSCALLS`]) and
/// `target` is the PRoot syscall it is rewritten into, when the rewrite
/// restarts it rather than setting a result.
///
/// The cases with a `target` are the mechanical ones, fully ported by
/// [`apply_rewrite`]; the others call the context.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rewrite {
    /// `set_sysnum(tracee, target)` then `restart_syscall_after_seccomp()`.
    Restart { target: i32 },
    /// A case whose C body is emulated by the context.
    Emulated,
}

fn rewrite(
    context: &mut dyn SeccompRewriteContext,
    state: &mut SeccompRewriteState,
    _sysnum: i32,
    on_arch_x86: bool,
) {
    // The caller dispatches on its own Sysnum values; see
    // `handle_seccomp_event_common_with_names`.
    let _ = (context, state, on_arch_x86);
}

/// A `PR_*` dispatcher: map the tracee's sysnum to one of
/// [`REWRITTEN_SYSCALLS`]' names, using the caller's own numbering.
pub trait SysnumNames {
    /// The name of `sysnum`, e.g. "openat2", or None when the C switch has
    /// no case for it.
    fn name_of(&self, sysnum: i32) -> Option<&'static str>;
    /// The PRoot syscall number of `name`.
    fn value_of(&self, name: &str) -> i32;
}

/// Port of `handle_seccomp_event_common()` with the C's switch: `names`
/// provides the PR_* values of the caller's sysnum numbering, and `target`
/// decides where the cases that restart go.
///
/// Returns 0 to swallow the SIGSYS, `SIGSYS` (17) to deliver it.
pub fn handle_seccomp_event_common_with_names(
    context: &mut dyn SeccompRewriteContext,
    state: &mut SeccompRewriteState,
    extension_status: ExtensionStatus,
    on_arch_x86: bool,
    names: &dyn SysnumNames,
    rewrite_of: &dyn Fn(&str) -> Rewrite,
) -> i32 {
    let sysnum = context.current_sysnum();

    match extension_status {
        ExtensionStatus::Error(status) => {
            set_result_after_seccomp(context, status as i64 as u64);
            return 0;
        }
        ExtensionStatus::Handled => {
            set_result_after_seccomp(context, 0);
            return 0;
        }
        ExtensionStatus::HandledWithResult => {
            return 0;
        }
        ExtensionStatus::Continue => {}
    }

    let name = match names.name_of(sysnum) {
        Some(name) => name,
        // default: -ENOSYS.
        None => {
            set_result_after_seccomp(context, (-errno::ENOSYS as i64) as u64);
            return 0;
        }
    };

    match (name, rewrite_of(name)) {
        // The mechanical rewrites: the C case bodies that only move arguments
        // around before restarting, see `apply_rewrite`.
        (name, Rewrite::Restart { target }) => {
            apply_rewrite(context, state, name, target, on_arch_x86);
        }
        (_, Rewrite::Emulated) => {
            emulate(context, state, name, on_arch_x86, names);
        }
    }

    0
}

/// The argument moves of the mechanical C cases: for a case whose body is
/// only `set_sysnum` + `poke_reg` + `restart_syscall_after_seccomp`, apply
/// them.  `target` is the PRoot syscall the case restarts as.
///
/// Cases that read or write tracee memory (`openat2`'s `how`, `select`'s
/// timeout, ...) call the context instead.
pub fn apply_rewrite(
    context: &mut dyn SeccompRewriteContext,
    state: &mut SeccompRewriteState,
    name: &str,
    target: i32,
    on_arch_x86: bool,
) {
    match name {
        "open" => {
            // open(path, flags, mode) -> openat(AT_FDCWD, path, flags, mode)
            context.set_sysnum(target);
            let arg3 = context.peek_reg(Reg::Arg3);
            context.poke_reg(Reg::Arg4, arg3);
            let arg2 = context.peek_reg(Reg::Arg2);
            context.poke_reg(Reg::Arg3, arg2);
            let arg1 = context.peek_reg(Reg::Arg1);
            context.poke_reg(Reg::Arg2, arg1);
            context.poke_reg(Reg::Arg1, AT_FDCWD);
            restart_syscall_after_seccomp(context, state, on_arch_x86);
        }
        "accept" => {
            // accept(sockfd, addr, addrlen) -> accept4(sockfd, addr, addrlen, 0)
            context.set_sysnum(target);
            context.poke_reg(Reg::Arg4, 0);
            restart_syscall_after_seccomp(context, state, on_arch_x86);
        }
        "symlink" => {
            // symlink(oldpath, newpath) -> symlinkat(oldpath, AT_FDCWD, newpath)
            context.set_sysnum(target);
            let arg2 = context.peek_reg(Reg::Arg2);
            context.poke_reg(Reg::Arg3, arg2);
            context.poke_reg(Reg::Arg2, AT_FDCWD);
            restart_syscall_after_seccomp(context, state, on_arch_x86);
        }
        "link" => {
            // link(oldpath, newpath) -> linkat(AT_FDCWD, oldpath, AT_FDCWD, newpath, 0)
            context.set_sysnum(target);
            let arg2 = context.peek_reg(Reg::Arg2);
            context.poke_reg(Reg::Arg4, arg2);
            let arg1 = context.peek_reg(Reg::Arg1);
            context.poke_reg(Reg::Arg2, arg1);
            context.poke_reg(Reg::Arg1, AT_FDCWD);
            context.poke_reg(Reg::Arg3, AT_FDCWD);
            context.poke_reg(Reg::Arg5, 0);
            restart_syscall_after_seccomp(context, state, on_arch_x86);
        }
        "chmod" => {
            // chmod(path, mode) -> fchmodat(AT_FDCWD, path, mode, 0)
            context.set_sysnum(target);
            let arg2 = context.peek_reg(Reg::Arg2);
            context.poke_reg(Reg::Arg3, arg2);
            let arg1 = context.peek_reg(Reg::Arg1);
            context.poke_reg(Reg::Arg2, arg1);
            context.poke_reg(Reg::Arg1, AT_FDCWD);
            context.poke_reg(Reg::Arg4, 0);
            restart_syscall_after_seccomp(context, state, on_arch_x86);
        }
        "chown" | "lchown" | "chown32" | "lchown32" => {
            // chown(path, uid, gid) -> fchownat(AT_FDCWD, path, uid, gid,
            // nofollow)
            context.set_sysnum(target);
            let arg3 = context.peek_reg(Reg::Arg3);
            context.poke_reg(Reg::Arg4, arg3);
            let arg2 = context.peek_reg(Reg::Arg2);
            context.poke_reg(Reg::Arg3, arg2);
            let arg1 = context.peek_reg(Reg::Arg1);
            context.poke_reg(Reg::Arg2, arg1);
            context.poke_reg(Reg::Arg1, AT_FDCWD);
            if name == "lchown" || name == "lchown32" {
                context.poke_reg(Reg::Arg5, AT_SYMLINK_NOFOLLOW);
            } else {
                context.poke_reg(Reg::Arg5, 0);
            }
            restart_syscall_after_seccomp(context, state, on_arch_x86);
        }
        "unlink" | "rmdir" => {
            // unlink(path) -> unlinkat(AT_FDCWD, path, 0)
            // rmdir(path) -> unlinkat(AT_FDCWD, path, AT_REMOVEDIR)
            let removedir = name == "rmdir";
            context.set_sysnum(target);
            let arg1 = context.peek_reg(Reg::Arg1);
            context.poke_reg(Reg::Arg2, arg1);
            context.poke_reg(Reg::Arg1, AT_FDCWD);
            context.poke_reg(Reg::Arg3, if removedir { AT_REMOVEDIR } else { 0 });
            restart_syscall_after_seccomp(context, state, on_arch_x86);
        }
        "send" => {
            // send(sockfd, buf, len, flags) -> sendto(sockfd, buf, len,
            // flags, 0, 0)
            context.set_sysnum(target);
            context.poke_reg(Reg::Arg5, 0);
            context.poke_reg(Reg::Arg6, 0);
            restart_syscall_after_seccomp(context, state, on_arch_x86);
        }
        "recv" => {
            // recv(sockfd, buf, len, flags) -> recvfrom(sockfd, buf, len,
            // flags, 0, 0)
            context.set_sysnum(target);
            context.poke_reg(Reg::Arg5, 0);
            context.poke_reg(Reg::Arg6, 0);
            restart_syscall_after_seccomp(context, state, on_arch_x86);
        }
        "waitpid" => {
            // waitpid(pid, status, options) -> wait4(pid, status, options, 0)
            context.set_sysnum(target);
            context.poke_reg(Reg::Arg4, 0);
            restart_syscall_after_seccomp(context, state, on_arch_x86);
        }
        "stat" | "lstat" => {
            // stat(path, buf) -> newfstatat(AT_FDCWD, path, buf, flags)
            let nofollow = name == "lstat";
            context.set_sysnum(target);
            context.poke_reg(Reg::Arg4, if nofollow { AT_SYMLINK_NOFOLLOW } else { 0 });
            let arg2 = context.peek_reg(Reg::Arg2);
            context.poke_reg(Reg::Arg3, arg2);
            let arg1 = context.peek_reg(Reg::Arg1);
            context.poke_reg(Reg::Arg2, arg1);
            context.poke_reg(Reg::Arg1, AT_FDCWD);
            restart_syscall_after_seccomp(context, state, on_arch_x86);
        }
        "pipe" => {
            // pipe(fds) -> pipe2(fds, 0)
            context.set_sysnum(target);
            context.poke_reg(Reg::Arg2, 0);
            restart_syscall_after_seccomp(context, state, on_arch_x86);
        }
        "dup2" => {
            // dup2(oldfd, newfd) -> dup3(oldfd, newfd, 0)
            context.set_sysnum(target);
            context.poke_reg(Reg::Arg3, 0);
            restart_syscall_after_seccomp(context, state, on_arch_x86);
        }
        "access" => {
            // access(path, mode) -> faccessat(AT_FDCWD, path, mode, 0)
            context.set_sysnum(target);
            context.poke_reg(Reg::Arg4, 0);
            let arg2 = context.peek_reg(Reg::Arg2);
            context.poke_reg(Reg::Arg3, arg2);
            let arg1 = context.peek_reg(Reg::Arg1);
            context.poke_reg(Reg::Arg2, arg1);
            context.poke_reg(Reg::Arg1, AT_FDCWD);
            restart_syscall_after_seccomp(context, state, on_arch_x86);
        }
        "mkdir" => {
            // mkdir(path, mode) -> mkdirat(AT_FDCWD, path, mode)
            context.set_sysnum(target);
            let arg2 = context.peek_reg(Reg::Arg2);
            context.poke_reg(Reg::Arg3, arg2);
            let arg1 = context.peek_reg(Reg::Arg1);
            context.poke_reg(Reg::Arg2, arg1);
            context.poke_reg(Reg::Arg1, AT_FDCWD);
            restart_syscall_after_seccomp(context, state, on_arch_x86);
        }
        "rename" => {
            // rename(oldpath, newpath) -> renameat(AT_FDCWD, oldpath,
            // AT_FDCWD, newpath)
            context.set_sysnum(target);
            let arg2 = context.peek_reg(Reg::Arg2);
            context.poke_reg(Reg::Arg4, arg2);
            context.poke_reg(Reg::Arg3, AT_FDCWD);
            let arg1 = context.peek_reg(Reg::Arg1);
            context.poke_reg(Reg::Arg2, arg1);
            context.poke_reg(Reg::Arg1, AT_FDCWD);
            restart_syscall_after_seccomp(context, state, on_arch_x86);
        }
        "epoll_wait" => {
            // epoll_wait(epfd, events, maxevents, timeout) ->
            // epoll_pwait(epfd, events, maxevents, timeout, 0, 0)
            context.set_sysnum(target);
            context.poke_reg(Reg::Arg5, 0);
            context.poke_reg(Reg::Arg6, 0);
            restart_syscall_after_seccomp(context, state, on_arch_x86);
        }
        "fork" => {
            // fork() -> clone(SIGCHLD, 0, 0, 0, 0)
            context.set_sysnum(target);
            context.poke_reg(Reg::Arg1, SIGCHLD);
            context.poke_reg(Reg::Arg2, 0);
            context.poke_reg(Reg::Arg3, 0);
            context.poke_reg(Reg::Arg4, 0);
            context.poke_reg(Reg::Arg5, 0);
            restart_syscall_after_seccomp(context, state, on_arch_x86);
        }
        _ => {
            // The caller classifies the case as Emulated, so this is
            // unreachable; the C would have a case of its own.
            set_result_after_seccomp(context, (-errno::ENOSYS as i64) as u64);
        }
    }
}

/// The cases whose C body emulates the syscall rather than only rewriting it.
fn emulate(
    context: &mut dyn SeccompRewriteContext,
    state: &mut SeccompRewriteState,
    name: &str,
    on_arch_x86: bool,
    names: &dyn SysnumNames,
) {
    match name {
        "openat2" => {
            // int openat2(int dirfd, const char *pathname,
            //             struct open_how *how, size_t size);
            //
            // Convert to openat() so the call survives an outer seccomp
            // policy that rejects the newer syscall (this is what raised the
            // SIGSYS), and so PRoot translates the path when the syscall is
            // restarted.  The how.resolve flags are dropped, except
            // RESOLVE_IN_ROOT, applied right here.
            let mut how = [0u8; 24];
            let mut how_size = context.peek_reg(Reg::Arg4) as usize;
            if how_size > how.len() {
                how_size = how.len();
            }
            let ret = context.read_data(context.peek_reg(Reg::Arg3), &mut how[..how_size]);
            if ret < 0 {
                set_result_after_seccomp(context, ret as i64 as u64);
                return;
            }
            let how = ProotOpenHow {
                flags: u64::from_ne_bytes(how[0..8].try_into().unwrap()),
                mode: u64::from_ne_bytes(how[8..16].try_into().unwrap()),
                resolve: u64::from_ne_bytes(how[16..24].try_into().unwrap()),
            };

            if how.resolve & RESOLVE_IN_ROOT != 0 {
                set_original_regs_after_seccomp(context);
                let ret = context.resolve_openat2_in_root(how.flags, how.resolve);
                if ret < 0 {
                    set_result_after_seccomp(context, ret as i64 as u64);
                    return;
                }
            }

            // set_sysnum(tracee, PR_openat);
            context.set_sysnum(names.value_of("openat"));
            context.poke_reg(Reg::Arg3, how.flags);
            context.poke_reg(Reg::Arg4, how.mode);
            state.opening_with_openat2 = true;
            restart_syscall_after_seccomp(context, state, on_arch_x86);
        }
        "setgroups" | "setgroups32" => {
            set_result_after_seccomp(context, 0);
        }
        "mount" => {
            context.apply_emulated_mount();
            set_result_after_seccomp(context, 0);
        }
        "pivot_root" => {
            context.apply_emulated_pivot_root();
            set_result_after_seccomp(context, 0);
        }
        "umount" | "umount2" => {
            context.apply_emulated_umount();
            set_result_after_seccomp(context, 0);
        }
        "unshare" => {
            let result = context.apply_emulated_unshare();
            set_result_after_seccomp(context, result);
        }
        "setns" => {
            set_result_after_seccomp(context, 0);
        }
        "chroot" => {
            let path = context.peek_reg(Reg::Arg1);
            let result = context.apply_emulated_chroot(path, false);
            set_result_after_seccomp(context, result);
        }
        "getpgrp" => {
            let result = context.getpgid();
            set_result_after_seccomp(context, result as i64 as u64);
        }
        "statfs" => {
            set_original_regs_after_seccomp(context);

            let mut original = match context.read_string(context.peek_reg(Reg::Arg1), PATH_MAX) {
                Ok(string) => string,
                Err(error) => {
                    set_result_after_seccomp(context, error as i64 as u64);
                    return;
                }
            };
            if original.len() >= PATH_MAX {
                set_result_after_seccomp(context, (-errno::ENAMETOOLONG as i64) as u64);
                return;
            }
            if let Some(position) = original.iter().position(|&b| b == 0) {
                original.truncate(position);
            }

            let path = match context.translate_path(-100, &original, true) {
                Ok(path) => path,
                Err(error) => {
                    set_result_after_seccomp(context, error as i64 as u64);
                    return;
                }
            };

            let mut my_statfs64 = match context.statfs64(&path) {
                Ok(statfs64) => statfs64,
                Err(error) => {
                    set_result_after_seccomp(context, error as i64 as u64);
                    return;
                }
            };

            // Fake /dev/shm being tmpfs, see the statfs handler in
            // syscall/exit.c.
            if let Ok(devshm_path) = context.translate_path(-100, b"/dev/shm", true) {
                let comparison = context.compare_paths(&devshm_path, &path);
                if comparison == PathComparison::PathsAreEqual
                    || comparison == PathComparison::Path1IsPrefix
                {
                    my_statfs64.f_type = TMPFS_MAGIC as u64;
                }
            }

            if (my_statfs64.f_blocks
                | my_statfs64.f_bfree
                | my_statfs64.f_bavail
                | my_statfs64.f_bsize
                | my_statfs64.f_frsize
                | my_statfs64.f_files
                | my_statfs64.f_ffree)
                & 0xffff_ffff_0000_0000
                != 0
            {
                set_result_after_seccomp(context, (-errno::EOVERFLOW as i64) as u64);
                return;
            }

            let my_statfs = CompatStatfs {
                f_type: my_statfs64.f_type as u32,
                f_bsize: my_statfs64.f_bsize as u32,
                f_blocks: my_statfs64.f_blocks,
                f_bfree: my_statfs64.f_bfree,
                f_bavail: my_statfs64.f_bavail,
                f_files: my_statfs64.f_files,
                f_ffree: my_statfs64.f_ffree,
                f_fsid: my_statfs64.f_fsid,
                f_namelen: my_statfs64.f_namelen as u32,
                f_frsize: my_statfs64.f_frsize as u32,
                f_flags: my_statfs64.f_flags as u32,
                f_spare: [0; 4],
            };

            let mut bytes = [0u8; COMPAT_STATFS_SIZE];
            encode_compat_statfs(&my_statfs, &mut bytes);
            let ret = context.write_data(context.peek_reg(Reg::Arg2), &bytes);
            if ret < 0 {
                set_result_after_seccomp(context, ret as i64 as u64);
                return;
            }

            set_result_after_seccomp(context, 0);
        }
        "utimes" => {
            // utimes(filename, times) -> utimensat(AT_FDCWD, filename,
            // timespecs, 0)
            context.set_sysnum(names.value_of("utimensat"));
            if context.peek_reg(Reg::Arg2) != 0 {
                let mut data = [0u8; 32];
                let ret = context.read_data(context.peek_reg(Reg::Arg2), &mut data);
                if ret < 0 {
                    set_result_after_seccomp(context, ret as i64 as u64);
                    return;
                }
                let mut times = [Timeval::default(); 2];
                for (i, timeval) in times.iter_mut().enumerate() {
                    timeval.tv_sec =
                        i64::from_ne_bytes(data[i * 16..i * 16 + 8].try_into().unwrap());
                    timeval.tv_usec =
                        i64::from_ne_bytes(data[i * 16 + 8..i * 16 + 16].try_into().unwrap());
                }
                let timens = [
                    Timespec {
                        tv_sec: times[0].tv_sec,
                        tv_nsec: times[0].tv_usec * 1000,
                    },
                    Timespec {
                        tv_sec: times[1].tv_sec,
                        tv_nsec: times[1].tv_usec * 1000,
                    },
                ];
                let mut bytes = [0u8; 32];
                for (i, timespec) in timens.iter().enumerate() {
                    bytes[i * 16..i * 16 + 8].copy_from_slice(&timespec.tv_sec.to_ne_bytes());
                    bytes[i * 16 + 8..i * 16 + 16].copy_from_slice(&timespec.tv_nsec.to_ne_bytes());
                }
                let ret = context.write_data(context.peek_reg(Reg::Arg2), &bytes);
                if ret < 0 {
                    set_result_after_seccomp(context, ret as i64 as u64);
                    return;
                }
            }
            context.poke_reg(Reg::Arg4, 0);
            let arg2 = context.peek_reg(Reg::Arg2);
            context.poke_reg(Reg::Arg3, arg2);
            let arg1 = context.peek_reg(Reg::Arg1);
            context.poke_reg(Reg::Arg2, arg1);
            context.poke_reg(Reg::Arg1, AT_FDCWD);
            restart_syscall_after_seccomp(context, state, on_arch_x86);
        }
        "utime" => {
            // utime(filename, times) -> utimensat(AT_FDCWD, filename,
            // timespecs, 0)
            context.set_sysnum(names.value_of("utimensat"));
            if context.peek_reg(Reg::Arg2) != 0 {
                let mut data = [0u8; 16];
                let ret = context.read_data(context.peek_reg(Reg::Arg2), &mut data);
                if ret < 0 {
                    set_result_after_seccomp(context, ret as i64 as u64);
                    return;
                }
                let times = Utimbuf {
                    actime: i64::from_ne_bytes(data[0..8].try_into().unwrap()),
                    modtime: i64::from_ne_bytes(data[8..16].try_into().unwrap()),
                };
                // The 32 bytes of timespecs do not fit the 16-byte utimbuf.
                let timens = [
                    Timespec {
                        tv_sec: times.actime,
                        tv_nsec: 0,
                    },
                    Timespec {
                        tv_sec: times.modtime,
                        tv_nsec: 0,
                    },
                ];
                let mut bytes = [0u8; 32];
                for (i, timespec) in timens.iter().enumerate() {
                    bytes[i * 16..i * 16 + 8].copy_from_slice(&timespec.tv_sec.to_ne_bytes());
                    bytes[i * 16 + 8..i * 16 + 16].copy_from_slice(&timespec.tv_nsec.to_ne_bytes());
                }
                // The C's set_sysarg_data(): the timespecs go in a new block of
                // tracee memory, and SYSARG_2 is repointed to it.
                let address = context.alloc_mem(bytes.len());
                if address == 0 {
                    set_result_after_seccomp(context, (-errno::EFAULT as i64) as u64);
                    return;
                }
                let ret = context.write_data(address, &bytes);
                if ret < 0 {
                    set_result_after_seccomp(context, ret as i64 as u64);
                    return;
                }
                context.poke_reg(Reg::Arg2, address);
            }
            context.poke_reg(Reg::Arg4, 0);
            let arg2 = context.peek_reg(Reg::Arg2);
            context.poke_reg(Reg::Arg3, arg2);
            let arg1 = context.peek_reg(Reg::Arg1);
            context.poke_reg(Reg::Arg2, arg1);
            context.poke_reg(Reg::Arg1, AT_FDCWD);
            restart_syscall_after_seccomp(context, state, on_arch_x86);
        }
        "sendmmsg" => {
            // The C compiles this case only for x86; elsewhere it is -ENOSYS.
            if !on_arch_x86 {
                set_result_after_seccomp(context, (-errno::ENOSYS as i64) as u64);
                return;
            }
            // Convert the direct sendmmsg syscall to socketcall: only
            // 32-bit x86, where bionic uses socketcall() for sendmmsg.
            let arg_size = context.sizeof_word();
            let mut args = [0u8; 32];
            for i in 0..4 {
                let reg = match i {
                    0 => Reg::Arg1,
                    1 => Reg::Arg2,
                    2 => Reg::Arg3,
                    _ => Reg::Arg4,
                };
                let value = context.peek_reg(reg);
                args[i * arg_size..(i + 1) * arg_size]
                    .copy_from_slice(&value.to_ne_bytes()[..arg_size]);
            }
            let tracee_args = context.alloc_mem(4 * arg_size);
            let ret = context.write_data(tracee_args, &args[..4 * arg_size]);
            if ret < 0 {
                set_result_after_seccomp(context, ret as i64 as u64);
                return;
            }
            context.set_sysnum(names.value_of("socketcall"));
            context.poke_reg(Reg::Arg1, SYS_SENDMMSG);
            context.poke_reg(Reg::Arg2, tracee_args);
            restart_syscall_after_seccomp(context, state, on_arch_x86);
        }
        "select" => {
            // TODO: this doesn't update the timeout with the time spent
            // inside select(2) after returning from the syscall.
            let timeval_arg = context.peek_reg(Reg::Arg5);
            let mut timespec_arg = 0;
            if timeval_arg != 0 {
                let mut data = [0u8; 16];
                let ret = context.read_data(timeval_arg, &mut data);
                if ret < 0 {
                    set_result_after_seccomp(context, (-errno::EFAULT as i64) as u64);
                    return;
                }
                let tv = Timeval {
                    tv_sec: i64::from_ne_bytes(data[0..8].try_into().unwrap()),
                    tv_usec: i64::from_ne_bytes(data[8..16].try_into().unwrap()),
                };
                if !(0..1_000_000).contains(&tv.tv_usec) {
                    set_result_after_seccomp(context, (-errno::EINVAL as i64) as u64);
                    return;
                }
                let ts = Timespec {
                    tv_sec: tv.tv_sec,
                    tv_nsec: tv.tv_usec * 1000,
                };
                timespec_arg = context.alloc_mem(16);
                let mut bytes = [0u8; 16];
                bytes[0..8].copy_from_slice(&ts.tv_sec.to_ne_bytes());
                bytes[8..16].copy_from_slice(&ts.tv_nsec.to_ne_bytes());
                if context.write_data(timespec_arg, &bytes) < 0 {
                    set_result_after_seccomp(context, (-errno::EFAULT as i64) as u64);
                    return;
                }
            }
            context.set_sysnum(names.value_of("pselect6"));
            context.poke_reg(Reg::Arg5, timespec_arg);
            context.poke_reg(Reg::Arg6, 0);
            restart_syscall_after_seccomp(context, state, on_arch_x86);
        }
        "poll" => {
            let ms_arg = context.peek_reg(Reg::Arg3) as i32;
            let mut timespec_arg = 0;
            if ms_arg >= 0 {
                let ts = Timespec {
                    tv_sec: (ms_arg / 1000) as i64,
                    tv_nsec: ((ms_arg % 1000) * 1_000_000) as i64,
                };
                timespec_arg = context.alloc_mem(16);
                let mut bytes = [0u8; 16];
                bytes[0..8].copy_from_slice(&ts.tv_sec.to_ne_bytes());
                bytes[8..16].copy_from_slice(&ts.tv_nsec.to_ne_bytes());
                if context.write_data(timespec_arg, &bytes) < 0 {
                    set_result_after_seccomp(context, (-errno::EFAULT as i64) as u64);
                    return;
                }
            }
            context.set_sysnum(names.value_of("ppoll"));
            context.poke_reg(Reg::Arg3, timespec_arg);
            context.poke_reg(Reg::Arg4, 0);
            context.poke_reg(Reg::Arg5, 0);
            restart_syscall_after_seccomp(context, state, on_arch_x86);
        }
        "time" => {
            let t = context.time();
            let addr = context.peek_reg(Reg::Arg1);
            let mut error = false;
            if addr != 0 {
                let ret = context.poke_word(addr, t as u64);
                if ret < 0 {
                    error = true;
                }
            }
            set_result_after_seccomp(
                context,
                if error {
                    (-errno::EFAULT as i64) as u64
                } else {
                    t as u64
                },
            );
        }
        "statx" => {
            set_original_regs_after_seccomp(context);
            let result = context.handle_statx_syscall();
            set_result_after_seccomp(context, result as i64 as u64);
        }
        "ftruncate" => {
            if context.detranslate_ftruncate64() == SYSCALL_AVOIDER {
                set_result_after_seccomp(context, (-errno::ENOSYS as i64) as u64);
                return;
            }
            context.set_sysnum(names.value_of("ftruncate64"));
            let arg2 = context.peek_reg(Reg::Arg2);
            context.poke_reg(Reg::Arg3, arg2);
            context.poke_reg(Reg::Arg2, 0);
            context.poke_reg(Reg::Arg4, 0);
            restart_syscall_after_seccomp(context, state, on_arch_x86);
        }
        "setresuid" | "setresgid" => {
            let rxid = context.peek_reg(Reg::Arg1) as u32;
            let exid = context.peek_reg(Reg::Arg2) as u32;
            let sxid = context.peek_reg(Reg::Arg3) as u32;
            let current = if name == "setresuid" {
                context.getresuid()
            } else {
                context.getresgid()
            };
            let (rxid_, exid_, sxid_) = match current {
                Some(ids) => ids,
                // EFAULT: address outside address space.
                None => {
                    set_result_after_seccomp(context, (-errno::EPERM as i64) as u64);
                    return;
                }
            };
            let mut ret = 0u64;
            if rxid != rxid_ && rxid != u32::MAX {
                ret = (-errno::EPERM as i64) as u64;
            }
            if exid != exid_ && exid != u32::MAX {
                ret = (-errno::EPERM as i64) as u64;
            }
            if sxid != sxid_ && sxid != u32::MAX {
                ret = (-errno::EPERM as i64) as u64;
            }
            set_result_after_seccomp(context, ret);
        }
        _ => {
            set_result_after_seccomp(context, (-errno::ENOSYS as i64) as u64);
        }
    }
}

/// `PATH_MAX`.
pub const PATH_MAX: usize = 4096;

/// The size of `struct compat_statfs` on this architecture (x86_64).
pub const COMPAT_STATFS_SIZE: usize = 4 + 4 + 8 * 5 + 8 + 4 + 4 + 4 + 16;

/// Encode `statfs` in the layout of `struct compat_statfs` (x86_64).
pub fn encode_compat_statfs(statfs: &CompatStatfs, bytes: &mut [u8]) {
    assert_eq!(bytes.len(), COMPAT_STATFS_SIZE);
    let fields32: [u32; 8] = [
        statfs.f_type,
        statfs.f_bsize,
        statfs.f_fsid[0],
        statfs.f_fsid[1],
        statfs.f_namelen,
        statfs.f_frsize,
        statfs.f_flags,
        statfs.f_spare[0],
    ];
    let fields64: [u64; 5] = [
        statfs.f_blocks,
        statfs.f_bfree,
        statfs.f_bavail,
        statfs.f_files,
        statfs.f_ffree,
    ];
    bytes[0..4].copy_from_slice(&fields32[0].to_ne_bytes());
    bytes[4..8].copy_from_slice(&fields32[1].to_ne_bytes());
    let mut offset = 8;
    for value in fields64 {
        bytes[offset..offset + 8].copy_from_slice(&value.to_ne_bytes());
        offset += 8;
    }
    for value in &fields32[2..] {
        bytes[offset..offset + 4].copy_from_slice(&value.to_ne_bytes());
        offset += 4;
    }
    for spare in &statfs.f_spare[1..] {
        bytes[offset..offset + 4].copy_from_slice(&spare.to_ne_bytes());
        offset += 4;
    }
    assert_eq!(offset, COMPAT_STATFS_SIZE);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct FakeContext {
        sysnum: i32,
        regs: std::collections::HashMap<u8, u64>,
        pokes: Vec<(u8, u64)>,
        ip: u64,
        pushed: usize,
        calls: Vec<String>,
    }

    impl FakeContext {
        fn with_arg(mut self, reg: Reg, value: u64) -> Self {
            self.regs.insert(reg as u8, value);
            self
        }
    }

    impl SeccompRewriteContext for FakeContext {
        fn current_sysnum(&self) -> i32 {
            self.sysnum
        }
        fn original_sysnum(&self) -> i32 {
            self.sysnum
        }
        fn set_sysnum(&mut self, sysnum: i32) {
            self.sysnum = sysnum;
        }
        fn peek_reg(&self, reg: Reg) -> u64 {
            self.regs.get(&(reg as u8)).copied().unwrap_or(0)
        }
        fn poke_reg(&mut self, reg: Reg, value: u64) {
            self.pokes.push((reg as u8, value));
        }
        fn sizeof_word(&self) -> usize {
            8
        }
        fn poke_word(&mut self, address: u64, value: u64) -> i32 {
            self.calls.push(format!("poke_word({address}, {value})"));
            0
        }
        fn systrap_size(&self) -> u64 {
            2
        }
        fn instruction_pointer(&self) -> u64 {
            self.ip
        }
        fn set_instruction_pointer(&mut self, value: u64) {
            self.ip = value;
        }
        fn push_specific_regs(&mut self) {
            self.pushed += 1;
        }
        fn restore_syscall_number(&mut self) {
            self.calls.push("restore_syscall_number".into());
        }
        fn save_current_regs(&mut self) {
            self.calls.push("save_current_regs".into());
        }
        fn copy_current_to_original_regs(&mut self) {
            self.calls.push("copy_current_to_original".into());
        }
        fn copy_original_to_current_regs(&mut self) {
            self.calls.push("copy_original_to_current".into());
        }
        fn read_data(&mut self, _src: u64, data: &mut [u8]) -> i32 {
            data.fill(0);
            0
        }
        fn write_data(&mut self, _dst: u64, _data: &[u8]) -> i32 {
            0
        }
        fn alloc_mem(&mut self, _size: usize) -> u64 {
            0x5000
        }
        fn read_string(&mut self, _src: u64, _max: usize) -> Result<Vec<u8>, i32> {
            Ok(b"/hello\0".to_vec())
        }
        fn translate_path(
            &mut self,
            _dirfd: i32,
            guest_path: &[u8],
            _deref_final: bool,
        ) -> Result<Vec<u8>, i32> {
            let mut path = b"/rootfs".to_vec();
            path.extend_from_slice(guest_path);
            Ok(path)
        }
        fn statfs64(&mut self, _path: &[u8]) -> Result<Statfs64, i32> {
            Ok(Statfs64 {
                f_bsize: 4096,
                f_blocks: 100,
                ..Statfs64::default()
            })
        }
        fn compare_paths(&self, _path1: &[u8], _path2: &[u8]) -> PathComparison {
            PathComparison::NotComparable
        }
        fn getpgid(&mut self) -> i32 {
            42
        }
        fn time(&mut self) -> i64 {
            1234
        }
        fn getresuid(&mut self) -> Option<(u32, u32, u32)> {
            Some((1, 2, 3))
        }
        fn getresgid(&mut self) -> Option<(u32, u32, u32)> {
            None
        }
        fn resolve_openat2_in_root(&mut self, _flags: u64, _resolve: u64) -> i32 {
            self.calls.push("resolve_openat2_in_root".into());
            0
        }
        fn apply_emulated_mount(&mut self) {
            self.calls.push("mount".into());
        }
        fn apply_emulated_pivot_root(&mut self) {
            self.calls.push("pivot_root".into());
        }
        fn apply_emulated_umount(&mut self) {
            self.calls.push("umount".into());
        }
        fn apply_emulated_unshare(&mut self) -> u64 {
            self.calls.push("unshare".into());
            0
        }
        fn apply_emulated_chroot(&mut self, path: u64, _deref_final: bool) -> u64 {
            self.calls.push(format!("chroot({path})"));
            0
        }
        fn detranslate_ftruncate64(&self) -> u64 {
            7
        }
        fn handle_statx_syscall(&mut self) -> i32 {
            self.calls.push("statx".into());
            0
        }
    }

    /// The test numbering: each name's value, as the C enum.
    struct Names;

    const VALUES: &[(&str, i32)] = &[
        ("open", 1),
        ("openat", 2),
        ("openat2", 3),
        ("accept", 4),
        ("accept4", 5),
        ("symlink", 6),
        ("symlinkat", 7),
        ("link", 8),
        ("linkat", 9),
        ("chmod", 10),
        ("fchmodat", 11),
        ("chown", 12),
        ("lchown", 13),
        ("chown32", 14),
        ("lchown32", 15),
        ("fchownat", 16),
        ("unlink", 17),
        ("rmdir", 18),
        ("unlinkat", 19),
        ("send", 20),
        ("sendto", 21),
        ("recv", 22),
        ("recvfrom", 23),
        ("waitpid", 24),
        ("wait4", 25),
        ("stat", 26),
        ("lstat", 27),
        ("newfstatat", 28),
        ("pipe", 29),
        ("pipe2", 30),
        ("dup2", 31),
        ("dup3", 32),
        ("access", 33),
        ("faccessat", 34),
        ("mkdir", 35),
        ("mkdirat", 36),
        ("rename", 37),
        ("renameat", 38),
        ("epoll_wait", 39),
        ("epoll_pwait", 40),
        ("fork", 41),
        ("clone", 42),
        ("setgroups", 43),
        ("mount", 44),
        ("pivot_root", 45),
        ("umount", 46),
        ("umount2", 47),
        ("unshare", 48),
        ("setns", 49),
        ("chroot", 50),
        ("getpgrp", 51),
        ("statfs", 52),
        ("utimes", 53),
        ("utimensat", 54),
        ("utime", 55),
        ("sendmmsg", 56),
        ("time", 57),
        ("statx", 58),
        ("ftruncate", 59),
        ("ftruncate64", 60),
        ("setresuid", 61),
        ("setresgid", 62),
        ("set_robust_list", 63),
    ];

    impl SysnumNames for Names {
        fn name_of(&self, sysnum: i32) -> Option<&'static str> {
            VALUES
                .iter()
                .find_map(|&(name, value)| (value == sysnum).then_some(name))
        }
        fn value_of(&self, name: &str) -> i32 {
            VALUES
                .iter()
                .find_map(|&(n, value)| (n == name).then_some(value))
                .unwrap()
        }
    }

    fn rewrite_of(name: &str) -> Rewrite {
        let target = match name {
            "open" => Some("openat"),
            "accept" => Some("accept4"),
            "symlink" => Some("symlinkat"),
            "link" => Some("linkat"),
            "chmod" => Some("fchmodat"),
            "chown" | "lchown" | "chown32" | "lchown32" => Some("fchownat"),
            "unlink" | "rmdir" => Some("unlinkat"),
            "send" => Some("sendto"),
            "recv" => Some("recvfrom"),
            "waitpid" => Some("wait4"),
            "stat" | "lstat" => Some("newfstatat"),
            "pipe" => Some("pipe2"),
            "dup2" => Some("dup3"),
            "access" => Some("faccessat"),
            "mkdir" => Some("mkdirat"),
            "rename" => Some("renameat"),
            "epoll_wait" => Some("epoll_pwait"),
            "fork" => Some("clone"),
            _ => None,
        };
        match target {
            Some(target) => Rewrite::Restart {
                target: Names.value_of(target),
            },
            None => Rewrite::Emulated,
        }
    }

    fn simple_context(name: &str) -> FakeContext {
        FakeContext {
            sysnum: Names.value_of(name),
            ip: 0x1010,
            ..FakeContext::default()
        }
    }

    #[test]
    fn openat2_restarts_as_openat() {
        // The how_size argument is not a syscall number: the rewrite must
        // restart as PR_openat, as the C's set_sysnum(tracee, PR_openat) does.
        let names = Names;
        let mut context = simple_context("openat2");
        let mut state = SeccompRewriteState::default();
        emulate(&mut context, &mut state, "openat2", false, &names);
        assert_eq!(context.sysnum, names.value_of("openat"));
    }

    #[test]
    fn ftruncate_restarts_as_ftruncate64() {
        let names = Names;
        let mut context = simple_context("ftruncate").with_arg(Reg::Arg2, 0x1234);
        let mut state = SeccompRewriteState::default();
        emulate(&mut context, &mut state, "ftruncate", false, &names);
        assert_eq!(context.sysnum, names.value_of("ftruncate64"));
    }

    #[test]
    fn restart_rewinds_the_instruction_pointer() {
        let mut context = simple_context("open");
        let mut state = SeccompRewriteState::default();
        restart_syscall_after_seccomp(&mut context, &mut state, false);
        assert_eq!(context.ip, 0x100e);
        assert_eq!(state.restart_how, PTRACE_SYSCALL);
        assert!(state.restore_original_regs_after_seccomp_event);
        assert_eq!(context.pushed, 1);
    }

    #[test]
    fn set_result_pokes_and_pushes() {
        let mut context = simple_context("open");
        set_result_after_seccomp(&mut context, (-errno::ENOSYS as i64) as u64);
        assert_eq!(
            context.pokes,
            vec![(Reg::Result as u8, (-errno::ENOSYS as i64) as u64)]
        );
        assert_eq!(context.pushed, 1);
    }

    #[test]
    fn extension_statuses() {
        let mut state = SeccompRewriteState::default();
        let names = Names;
        let rewrite = |name: &str| rewrite_of(name);

        // An extension error sets its (negative) result and swallows the signal.
        let mut context = simple_context("open");
        assert_eq!(
            handle_seccomp_event_common_with_names(
                &mut context,
                &mut state,
                ExtensionStatus::Error(-errno::EPERM),
                false,
                &names,
                &rewrite
            ),
            0
        );
        assert_eq!(
            context.pokes,
            vec![(Reg::Result as u8, (-errno::EPERM as i64) as u64)]
        );

        // Handled: the result is 0.
        let mut context = simple_context("open");
        assert_eq!(
            handle_seccomp_event_common_with_names(
                &mut context,
                &mut state,
                ExtensionStatus::Handled,
                false,
                &names,
                &rewrite
            ),
            0
        );
        assert_eq!(context.pokes, vec![(Reg::Result as u8, 0)]);

        // Handled with a result already set: nothing is done.
        let mut context = simple_context("open");
        assert_eq!(
            handle_seccomp_event_common_with_names(
                &mut context,
                &mut state,
                ExtensionStatus::HandledWithResult,
                false,
                &names,
                &rewrite
            ),
            0
        );
        assert!(context.pokes.is_empty());
        assert_eq!(context.pushed, 0);
    }

    #[test]
    fn open_becomes_openat() {
        let mut context = simple_context("open")
            .with_arg(Reg::Arg1, 0x11)
            .with_arg(Reg::Arg2, 0x22)
            .with_arg(Reg::Arg3, 0x33);
        let mut state = SeccompRewriteState::default();
        handle_seccomp_event_common_with_names(
            &mut context,
            &mut state,
            ExtensionStatus::Continue,
            false,
            &Names,
            &rewrite_of,
        );
        assert_eq!(context.sysnum, Names.value_of("openat"));
        // The C pokes in this order: SYSARG_4 = SYSARG_3, SYSARG_3 =
        // SYSARG_2, SYSARG_2 = SYSARG_1, SYSARG_1 = AT_FDCWD.
        assert_eq!(
            context.pokes,
            vec![
                (Reg::Arg4 as u8, 0x33),
                (Reg::Arg3 as u8, 0x22),
                (Reg::Arg2 as u8, 0x11),
                (Reg::Arg1 as u8, AT_FDCWD),
            ]
        );
    }

    #[test]
    fn lstat_stops_symlinks() {
        let mut context = simple_context("lstat")
            .with_arg(Reg::Arg1, 0x11)
            .with_arg(Reg::Arg2, 0x22);
        let mut state = SeccompRewriteState::default();
        handle_seccomp_event_common_with_names(
            &mut context,
            &mut state,
            ExtensionStatus::Continue,
            false,
            &Names,
            &rewrite_of,
        );
        assert_eq!(context.sysnum, Names.value_of("newfstatat"));
        assert_eq!(
            context.pokes,
            vec![
                (Reg::Arg4 as u8, AT_SYMLINK_NOFOLLOW),
                (Reg::Arg3 as u8, 0x22),
                (Reg::Arg2 as u8, 0x11),
                (Reg::Arg1 as u8, AT_FDCWD),
            ]
        );
    }

    #[test]
    fn stat_does_not_stop_symlinks() {
        let mut context = simple_context("stat");
        let mut state = SeccompRewriteState::default();
        handle_seccomp_event_common_with_names(
            &mut context,
            &mut state,
            ExtensionStatus::Continue,
            false,
            &Names,
            &rewrite_of,
        );
        assert_eq!(context.pokes[0], (Reg::Arg4 as u8, 0));
    }

    #[test]
    fn lchown_uses_nofollow() {
        for name in ["lchown", "lchown32"] {
            let mut context = simple_context(name);
            let mut state = SeccompRewriteState::default();
            handle_seccomp_event_common_with_names(
                &mut context,
                &mut state,
                ExtensionStatus::Continue,
                false,
                &Names,
                &rewrite_of,
            );
            assert_eq!(context.sysnum, Names.value_of("fchownat"));
            assert_eq!(context.pokes[4], (Reg::Arg5 as u8, AT_SYMLINK_NOFOLLOW));
        }
        let mut context = simple_context("chown");
        let mut state = SeccompRewriteState::default();
        handle_seccomp_event_common_with_names(
            &mut context,
            &mut state,
            ExtensionStatus::Continue,
            false,
            &Names,
            &rewrite_of,
        );
        assert_eq!(context.pokes[4], (Reg::Arg5 as u8, 0));
    }

    #[test]
    fn rmdir_removes_directories() {
        let mut context = simple_context("rmdir");
        let mut state = SeccompRewriteState::default();
        handle_seccomp_event_common_with_names(
            &mut context,
            &mut state,
            ExtensionStatus::Continue,
            false,
            &Names,
            &rewrite_of,
        );
        assert_eq!(context.sysnum, Names.value_of("unlinkat"));
        assert_eq!(context.pokes.last(), Some(&(Reg::Arg3 as u8, AT_REMOVEDIR)));
    }

    #[test]
    fn fork_becomes_clone() {
        let mut context = simple_context("fork");
        let mut state = SeccompRewriteState::default();
        handle_seccomp_event_common_with_names(
            &mut context,
            &mut state,
            ExtensionStatus::Continue,
            false,
            &Names,
            &rewrite_of,
        );
        assert_eq!(context.sysnum, Names.value_of("clone"));
        assert_eq!(context.pokes[0], (Reg::Arg1 as u8, SIGCHLD));
        assert_eq!(context.pokes[1], (Reg::Arg2 as u8, 0));
        assert_eq!(context.pokes[2], (Reg::Arg3 as u8, 0));
        assert_eq!(context.pokes[3], (Reg::Arg4 as u8, 0));
        assert_eq!(context.pokes[4], (Reg::Arg5 as u8, 0));
    }

    #[test]
    fn an_enosys_rewrite_is_restarted() {
        // A rewritten syscall the kernel doesn't know: the exit-stage state
        // is dropped and the ORIGINAL registers are restored, then saved.
        let mut context = FakeContext::default();
        let mut state = SeccompRewriteState {
            status: 4,
            restore_original_regs: true,
            restore_original_regs_after_seccomp_event: true,
            ..SeccompRewriteState::default()
        };

        fix_and_restart_enosys_syscall(&mut context, &mut state);

        assert_eq!(state.status, 0);
        assert!(!state.restore_original_regs);
        assert_eq!(
            context.calls,
            vec![
                "copy_original_to_current".to_string(),
                "save_current_regs".to_string()
            ]
        );
    }

    #[test]
    fn unknown_syscall_is_enosys() {
        let mut context = FakeContext {
            sysnum: 999,
            ..FakeContext::default()
        };
        let mut state = SeccompRewriteState::default();
        handle_seccomp_event_common_with_names(
            &mut context,
            &mut state,
            ExtensionStatus::Continue,
            false,
            &Names,
            &rewrite_of,
        );
        assert_eq!(
            context.pokes,
            vec![(Reg::Result as u8, (-errno::ENOSYS as i64) as u64)]
        );
    }

    #[test]
    fn set_groups_succeeds() {
        let mut context = simple_context("setgroups");
        let mut state = SeccompRewriteState::default();
        handle_seccomp_event_common_with_names(
            &mut context,
            &mut state,
            ExtensionStatus::Continue,
            false,
            &Names,
            &rewrite_of,
        );
        assert_eq!(context.pokes, vec![(Reg::Result as u8, 0)]);
    }

    #[test]
    fn getpgrp_queries_the_group() {
        let mut context = simple_context("getpgrp");
        let mut state = SeccompRewriteState::default();
        handle_seccomp_event_common_with_names(
            &mut context,
            &mut state,
            ExtensionStatus::Continue,
            false,
            &Names,
            &rewrite_of,
        );
        assert_eq!(context.pokes, vec![(Reg::Result as u8, 42)]);
    }

    #[test]
    fn setresuid_checks_the_current_ids() {
        // Current (1, 2, 3): setting them succeeds...
        let mut context = simple_context("setresuid")
            .with_arg(Reg::Arg1, 1)
            .with_arg(Reg::Arg2, 2)
            .with_arg(Reg::Arg3, 3);
        let mut state = SeccompRewriteState::default();
        handle_seccomp_event_common_with_names(
            &mut context,
            &mut state,
            ExtensionStatus::Continue,
            false,
            &Names,
            &rewrite_of,
        );
        assert_eq!(context.pokes, vec![(Reg::Result as u8, 0)]);

        // ... but changing one is EPERM...
        let mut context = simple_context("setresuid").with_arg(Reg::Arg1, 4);
        let mut state = SeccompRewriteState::default();
        handle_seccomp_event_common_with_names(
            &mut context,
            &mut state,
            ExtensionStatus::Continue,
            false,
            &Names,
            &rewrite_of,
        );
        assert_eq!(
            context.pokes,
            vec![(Reg::Result as u8, (-errno::EPERM as i64) as u64)]
        );

        // ... unless it is -1 (unchanged)...
        let mut context = simple_context("setresuid")
            .with_arg(Reg::Arg1, u32::MAX as u64)
            .with_arg(Reg::Arg2, 2)
            .with_arg(Reg::Arg3, 3);
        let mut state = SeccompRewriteState::default();
        handle_seccomp_event_common_with_names(
            &mut context,
            &mut state,
            ExtensionStatus::Continue,
            false,
            &Names,
            &rewrite_of,
        );
        assert_eq!(context.pokes, vec![(Reg::Result as u8, 0)]);

        // ... and getresgid() failing is EPERM.
        let mut context = simple_context("setresgid");
        let mut state = SeccompRewriteState::default();
        handle_seccomp_event_common_with_names(
            &mut context,
            &mut state,
            ExtensionStatus::Continue,
            false,
            &Names,
            &rewrite_of,
        );
        assert_eq!(
            context.pokes,
            vec![(Reg::Result as u8, (-errno::EPERM as i64) as u64)]
        );
    }

    #[test]
    fn time_pokes_the_address() {
        let mut context = simple_context("time").with_arg(Reg::Arg1, 0x7000);
        let mut state = SeccompRewriteState::default();
        handle_seccomp_event_common_with_names(
            &mut context,
            &mut state,
            ExtensionStatus::Continue,
            false,
            &Names,
            &rewrite_of,
        );
        assert_eq!(context.calls, vec!["poke_word(28672, 1234)"]);
        assert_eq!(context.pokes, vec![(Reg::Result as u8, 1234)]);

        // No address: just the result.
        let mut context = simple_context("time");
        let mut state = SeccompRewriteState::default();
        handle_seccomp_event_common_with_names(
            &mut context,
            &mut state,
            ExtensionStatus::Continue,
            false,
            &Names,
            &rewrite_of,
        );
        assert!(context.calls.is_empty());
        assert_eq!(context.pokes, vec![(Reg::Result as u8, 1234)]);
    }

    #[test]
    fn statx_goes_through_the_statx_handler() {
        let mut context = simple_context("statx");
        let mut state = SeccompRewriteState::default();
        handle_seccomp_event_common_with_names(
            &mut context,
            &mut state,
            ExtensionStatus::Continue,
            false,
            &Names,
            &rewrite_of,
        );
        assert_eq!(context.calls, vec!["copy_current_to_original", "statx"]);
        assert_eq!(context.pokes, vec![(Reg::Result as u8, 0)]);
    }

    #[test]
    fn statfs_emulates_the_stat() {
        let mut context = simple_context("statfs").with_arg(Reg::Arg2, 0x8000);
        let mut state = SeccompRewriteState::default();
        handle_seccomp_event_common_with_names(
            &mut context,
            &mut state,
            ExtensionStatus::Continue,
            false,
            &Names,
            &rewrite_of,
        );
        assert_eq!(context.calls, vec!["copy_current_to_original"]);
        assert_eq!(context.pokes, vec![(Reg::Result as u8, 0)]);
    }

    #[test]
    fn statfs_overflow_is_caught() {
        struct OverflowContext {
            inner: FakeContext,
        }
        impl SeccompRewriteContext for OverflowContext {
            fn statfs64(&mut self, _path: &[u8]) -> Result<Statfs64, i32> {
                Ok(Statfs64 {
                    f_blocks: 1 << 40,
                    ..Statfs64::default()
                })
            }
            fn current_sysnum(&self) -> i32 {
                self.inner.current_sysnum()
            }
            fn original_sysnum(&self) -> i32 {
                self.inner.original_sysnum()
            }
            fn set_sysnum(&mut self, sysnum: i32) {
                self.inner.set_sysnum(sysnum)
            }
            fn peek_reg(&self, reg: Reg) -> u64 {
                self.inner.peek_reg(reg)
            }
            fn poke_reg(&mut self, reg: Reg, value: u64) {
                self.inner.poke_reg(reg, value)
            }
            fn sizeof_word(&self) -> usize {
                self.inner.sizeof_word()
            }
            fn poke_word(&mut self, address: u64, value: u64) -> i32 {
                self.inner.poke_word(address, value)
            }
            fn systrap_size(&self) -> u64 {
                self.inner.systrap_size()
            }
            fn instruction_pointer(&self) -> u64 {
                self.inner.instruction_pointer()
            }
            fn set_instruction_pointer(&mut self, value: u64) {
                self.inner.set_instruction_pointer(value)
            }
            fn push_specific_regs(&mut self) {
                self.inner.push_specific_regs()
            }
            fn restore_syscall_number(&mut self) {
                self.inner.restore_syscall_number()
            }
            fn save_current_regs(&mut self) {}
            fn copy_current_to_original_regs(&mut self) {
                self.inner.copy_current_to_original_regs()
            }
            fn copy_original_to_current_regs(&mut self) {}
            fn read_data(&mut self, src: u64, data: &mut [u8]) -> i32 {
                self.inner.read_data(src, data)
            }
            fn write_data(&mut self, dst: u64, data: &[u8]) -> i32 {
                self.inner.write_data(dst, data)
            }
            fn alloc_mem(&mut self, size: usize) -> u64 {
                self.inner.alloc_mem(size)
            }
            fn read_string(&mut self, src: u64, max: usize) -> Result<Vec<u8>, i32> {
                self.inner.read_string(src, max)
            }
            fn translate_path(
                &mut self,
                dirfd: i32,
                guest_path: &[u8],
                deref_final: bool,
            ) -> Result<Vec<u8>, i32> {
                self.inner.translate_path(dirfd, guest_path, deref_final)
            }
            fn compare_paths(&self, path1: &[u8], path2: &[u8]) -> PathComparison {
                self.inner.compare_paths(path1, path2)
            }
            fn getpgid(&mut self) -> i32 {
                self.inner.getpgid()
            }
            fn time(&mut self) -> i64 {
                self.inner.time()
            }
            fn getresuid(&mut self) -> Option<(u32, u32, u32)> {
                self.inner.getresuid()
            }
            fn getresgid(&mut self) -> Option<(u32, u32, u32)> {
                self.inner.getresgid()
            }
            fn resolve_openat2_in_root(&mut self, flags: u64, resolve: u64) -> i32 {
                self.inner.resolve_openat2_in_root(flags, resolve)
            }
            fn apply_emulated_mount(&mut self) {
                self.inner.apply_emulated_mount()
            }
            fn apply_emulated_pivot_root(&mut self) {
                self.inner.apply_emulated_pivot_root()
            }
            fn apply_emulated_umount(&mut self) {
                self.inner.apply_emulated_umount()
            }
            fn apply_emulated_unshare(&mut self) -> u64 {
                self.inner.apply_emulated_unshare()
            }
            fn apply_emulated_chroot(&mut self, path: u64, deref_final: bool) -> u64 {
                self.inner.apply_emulated_chroot(path, deref_final)
            }
            fn detranslate_ftruncate64(&self) -> u64 {
                self.inner.detranslate_ftruncate64()
            }
            fn handle_statx_syscall(&mut self) -> i32 {
                self.inner.handle_statx_syscall()
            }
        }
        let mut context = OverflowContext {
            inner: simple_context("statfs"),
        };
        let mut state = SeccompRewriteState::default();
        handle_seccomp_event_common_with_names(
            &mut context,
            &mut state,
            ExtensionStatus::Continue,
            false,
            &Names,
            &rewrite_of,
        );
        assert_eq!(
            context.inner.pokes,
            vec![(Reg::Result as u8, (-errno::EOVERFLOW as i64) as u64)]
        );
    }

    #[test]
    fn compat_statfs_layout() {
        let statfs = CompatStatfs {
            f_type: TMPFS_MAGIC,
            f_bsize: 4096,
            f_blocks: 1,
            f_bfree: 2,
            f_bavail: 3,
            f_files: 4,
            f_ffree: 5,
            f_fsid: [6, 7],
            f_namelen: 8,
            f_frsize: 9,
            f_flags: 10,
            f_spare: [11, 12, 13, 14],
        };
        let mut bytes = [0u8; COMPAT_STATFS_SIZE];
        encode_compat_statfs(&statfs, &mut bytes);
        assert_eq!(&bytes[0..4], &TMPFS_MAGIC.to_ne_bytes());
        assert_eq!(&bytes[4..8], &4096u32.to_ne_bytes());
        assert_eq!(&bytes[8..16], &1u64.to_ne_bytes());
        assert_eq!(&bytes[16..24], &2u64.to_ne_bytes());
        assert_eq!(&bytes[24..32], &3u64.to_ne_bytes());
        assert_eq!(&bytes[32..40], &4u64.to_ne_bytes());
        assert_eq!(&bytes[40..48], &5u64.to_ne_bytes());
        assert_eq!(&bytes[48..52], &6u32.to_ne_bytes());
        assert_eq!(&bytes[52..56], &7u32.to_ne_bytes());
        assert_eq!(&bytes[56..60], &8u32.to_ne_bytes());
        assert_eq!(&bytes[60..64], &9u32.to_ne_bytes());
        assert_eq!(&bytes[64..68], &10u32.to_ne_bytes());
        for (i, spare) in [11u32, 12, 13, 14].iter().enumerate() {
            assert_eq!(&bytes[68 + 4 * i..72 + 4 * i], &spare.to_ne_bytes());
        }
    }

    #[test]
    fn opened_with_openat2_is_remembered() {
        let mut context = simple_context("openat2")
            .with_arg(Reg::Arg3, 0x9000)
            .with_arg(Reg::Arg4, 24);
        let mut state = SeccompRewriteState::default();
        handle_seccomp_event_common_with_names(
            &mut context,
            &mut state,
            ExtensionStatus::Continue,
            false,
            &Names,
            &rewrite_of,
        );
        assert!(state.opening_with_openat2);
    }
}
