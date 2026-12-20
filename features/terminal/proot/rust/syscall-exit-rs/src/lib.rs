//! The pieces of `translate_syscall_exit()` (`syscall/exit.c`) that are not
//! specific to another component: the getcwd(2), statfs(2), ioctl(2) and
//! readlink(2) exit stages, each written as its own function like the C's
//! cases, with the tracee abstracted.
//!
//! The rest of the C case list is ported elsewhere and dispatched by the
//! caller: brk to heap-rs, execve to execve-exit-rs, statx to statx-rs, wait
//! to ptrace-wait-rs, setrlimit to rlimit-rs, socket calls to socket-rs,
//! netlink to netlink-rs, chroot to seccomp-rewrite-rs.

#![forbid(unsafe_code)]

/// `PATH_MAX`.
pub const PATH_MAX: usize = 4096;

/// `TMPFS_MAGIC`, written at the start of the statfs structure.
pub const TMPFS_MAGIC_BYTES: [u8; 4] = [0x94, 0x19, 0x02, 0x01];

/// `_IOW(0x94, 9, int)`, the FICLONE ioctl request.
pub const FICLONE: u64 = _iow(0x94, 9, 4);

/// `_IOW(type, nr, size)` of `asm-generic/ioctl.h`.
pub const fn _iow(type_: u64, nr: u64, size: u64) -> u64 {
    (_ioc_none(type_, nr, size) & !(_IOC_READ | _IOC_WRITE)) | _IOC_WRITE
}
const _IOC_NRBITS: u64 = 8;
const _IOC_TYPEBITS: u64 = 8;
const _IOC_SIZEBITS: u64 = 14;
const _IOC_NRSHIFT: u64 = 0;
const _IOC_TYPESHIFT: u64 = _IOC_NRSHIFT + _IOC_NRBITS;
const _IOC_SIZESHIFT: u64 = _IOC_TYPESHIFT + _IOC_TYPEBITS;
const _IOC_DIRSHIFT: u64 = _IOC_SIZESHIFT + _IOC_SIZEBITS;
const _IOC_NONE: u64 = 0;
const _IOC_WRITE: u64 = 1;
const _IOC_READ: u64 = 2;

const fn _ioc(dir: u64, type_: u64, nr: u64, size: u64) -> u64 {
    (dir << _IOC_DIRSHIFT)
        | (type_ << _IOC_TYPESHIFT)
        | (nr << _IOC_NRSHIFT)
        | (size << _IOC_SIZESHIFT)
}

const fn _ioc_none(type_: u64, nr: u64, size: u64) -> u64 {
    _ioc(_IOC_NONE, type_, nr, size)
}

/// `-EINVAL`, `-ERANGE`, `-EACCES`, `-EOPNOTSUPP`.
pub mod errno {
    pub const EINVAL: i32 = 22;
    pub const ERANGE: i32 = 34;
    pub const EACCES: i32 = 13;
    pub const EOPNOTSUPP: i32 = 95;
}

/// The registers the exit stage reads and writes.
pub trait ExitRegs {
    /// `peek_reg(tracee, version, reg)`, `original` selecting the ORIGINAL
    /// bank.
    fn peek(&self, original: bool, reg: ExitReg) -> u64;
    /// `peek_reg(tracee, MODIFIED, reg)`: the bank the enter stage left (on
    /// ARM the result aliases SYSARG_1 in CURRENT).
    fn peek_modified(&self, reg: ExitReg) -> u64;
    /// `poke_reg(tracee, reg, value)`.
    fn poke(&mut self, reg: ExitReg, value: u64);
}

/// The registers `translate_syscall_exit()` uses.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ExitReg {
    /// `SYSARG_1` .. `SYSARG_4`, `SYSARG_6` and `SYSARG_RESULT`.
    Arg1,
    Arg2,
    Arg3,
    Arg4,
    Arg6,
    Result,
}

/// Everything the exit stage does to the tracee besides the registers.
pub trait ExitTracee {
    fn regs(&mut self) -> &mut dyn ExitRegs;

    /// `tracee->pid`.
    fn pid(&self) -> i32;
    /// `tracee->fs->cwd`, the guest current working directory.
    fn cwd(&self) -> &[u8];
    /// Replace `tracee->fs->cwd` (the rename(2) exit stage follows it).
    fn set_cwd(&mut self, cwd: &[u8]);
    /// `tracee->fs->covered_cwd`, when the working directory is covered by
    /// a mount point.
    fn covered_cwd(&self) -> Option<&[u8]>;

    /// `translate_path(tracee, path, AT_FDCWD, user_path, deref_final)`:
    /// the host path, or -errno.
    fn translate_path(&mut self, user_path: &[u8], deref_final: bool) -> Result<Vec<u8>, i32>;
    /// `lstat(path)`: the mode, or -errno.
    fn lstat(&mut self, path: &[u8]) -> Result<u32, i32>;
    /// `read_data(tracee, buffer, address, size)`: the C's status.
    fn read_data(&mut self, address: u64, buffer: &mut [u8]) -> Result<(), i32>;
    /// `write_data(tracee, address, buffer, size)`.
    fn write_data(&mut self, address: u64, buffer: &[u8]) -> Result<(), i32>;
    /// `read_path(tracee, path, address))`: the path of at most `PATH_MAX`
    /// bytes at `address`, NUL terminated, or -errno.
    fn read_path(&mut self, address: u64) -> Result<Vec<u8>, i32>;

    /// `VERBOSE(tracee, level, message)`.
    fn verbose(&mut self, level: i32, message: &str);
    /// `shadow_new_pipe(pid, read_fd)`, see pipe-shadow-rs.
    fn shadow_new_pipe(&mut self, read_fd: i32);
    /// `notify_extensions(tracee, READLINK_PROC_FD, &proc_fd, 0)`: an
    /// extension may report another path for the descriptor the tracee read.
    fn notify_readlink_proc_fd(&mut self, _proc_fd: &mut ProcFd) -> Result<(), i32> {
        // The C's notify_extensions() with no extension to handle the event: 0.
        Ok(())
    }
}

/// Whether a mode is a directory (`S_ISDIR`).
pub fn is_dir(mode: u32) -> bool {
    mode & 0o170000 == 0o040000
}

/// What the C's exit stage does next.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ExitAction {
    /// `goto end`: the syscall result is left alone.
    Done,
    /// `break`: the syscall result register is updated with this status.
    UpdateResult(i32),
}

/// Port of the `PR_getcwd` case of `translate_syscall_exit()`.
pub fn getcwd_exit<T: ExitTracee>(tracee: &mut T) -> ExitAction {
    let size = tracee.regs().peek(true, ExitReg::Arg2) as usize;
    if size == 0 {
        return ExitAction::UpdateResult(-errno::EINVAL);
    }

    // Ensure cwd still exists. A mount may have covered it, the kernel keeps
    // reporting its path then, as long as the directory itself exists.
    let exists = match tracee.translate_path(b".", false) {
        Ok(_) => true,
        Err(_) => match tracee.covered_cwd().map(|cwd| cwd.to_vec()) {
            Some(covered) => matches!(tracee.lstat(&covered), Ok(mode) if is_dir(mode)),
            None => false,
        },
    };
    if !exists {
        // The C's status: -errno of translate_path().
        let status = match tracee.translate_path(b".", false) {
            Ok(_) => 0,
            Err(status) => status,
        };
        return ExitAction::UpdateResult(status);
    }

    let cwd = tracee.cwd().to_vec();
    let new_size = cwd.len() + 1;
    if size < new_size {
        return ExitAction::UpdateResult(-errno::ERANGE);
    }

    let output = tracee.regs().peek(true, ExitReg::Arg1);
    let mut buffer = cwd;
    buffer.push(0);
    match tracee.write_data(output, &buffer) {
        Ok(()) => ExitAction::UpdateResult(new_size as i32),
        Err(status) => ExitAction::UpdateResult(status),
    }
}

/// The syscalls of the `PR_fchdir`/`PR_chdir`/`PR_unshare`/`PR_setns`/
/// `PR_mount`/`PR_umount`/`PR_umount2`/`PR_pivot_root` group of
/// `translate_syscall_exit()`: fully emulated ones, whose result is always 0.
pub fn is_fully_emulated_syscall(c_name: &str) -> bool {
    matches!(
        c_name,
        "fchdir" | "chdir" | "unshare" | "setns" | "mount" | "umount" | "umount2" | "pivot_root"
    )
}

/// Port of that group of cases: the tracee always sees a 0 return value,
/// even on kernels where the `SYSCALL_AVOIDER` trick leaks `-ENOSYS`.
pub fn fully_emulated_exit(c_name: &str) -> ExitAction {
    if is_fully_emulated_syscall(c_name) {
        ExitAction::UpdateResult(0)
    } else {
        ExitAction::Done
    }
}

/// Port of the `PR_statfs`/`PR_statfs64` case of `translate_syscall_exit()`:
/// possibly fake that /dev/shm is living on tmpfs. `is_statfs64` selects the
/// 64-bit variant, whose structure address is the third argument.
pub fn statfs_exit<T: ExitTracee>(tracee: &mut T, result: i32, is_statfs64: bool) -> ExitAction {
    // Only perform changes to the result of a successful syscall.
    if result != 0 {
        return ExitAction::Done;
    }

    let devshm_path = match tracee.translate_path(b"/dev/shm", true) {
        Ok(path) => path,
        Err(_) => {
            tracee.verbose(5, "/dev/shm is not mounted, not changing statfs() result");
            return ExitAction::Done;
        }
    };

    let address = tracee.regs().peek_modified(ExitReg::Arg1);
    let statfs_path = match tracee.read_path(address) {
        Ok(path) => path,
        Err(_) => {
            tracee.verbose(5, "statfs() exit couldn't read statfs_path");
            return ExitAction::Done;
        }
    };

    if !path_is_prefix(&devshm_path, &statfs_path) {
        tracee.verbose(5, "statfs() not for /dev/shm, not changing result");
        return ExitAction::Done;
    }

    tracee.verbose(5, "Updating statfs() result to fake tmpfs /dev/shm");
    let stat_addr = tracee.regs().peek(
        true,
        if is_statfs64 {
            ExitReg::Arg3
        } else {
            ExitReg::Arg2
        },
    );
    match tracee.write_data(stat_addr, &TMPFS_MAGIC_BYTES) {
        Ok(()) => ExitAction::Done,
        Err(_) => {
            tracee.verbose(5, "Updating statfs() result failed");
            ExitAction::Done
        }
    }
}

/// `compare_paths(path1, path2)` is `PATHS_ARE_EQUAL` or `PATH1_IS_PREFIX`,
/// that is path1 is path2 or one of its ancestors.
pub fn path_is_prefix(path1: &[u8], path2: &[u8]) -> bool {
    if path1 == path2 {
        return true;
    }
    path2.starts_with(path1)
        && (path2.get(path1.len()) == Some(&b'/') || path1.last() == Some(&b'/'))
}

/// Port of the `PR_pipe`/`PR_pipe2` case of `translate_syscall_exit()`:
/// note the read end of a new anonymous pipe, see `pipe_shadow.c`.
pub fn pipe_exit<T: ExitTracee>(tracee: &mut T, result: i32) -> ExitAction {
    if result != 0 {
        return ExitAction::Done;
    }

    let address = tracee.regs().peek(true, ExitReg::Arg1);
    let mut fds = [0u8; 8];
    if tracee.read_data(address, &mut fds).is_err() {
        return ExitAction::Done;
    }
    let read_fd = i32::from_ne_bytes([fds[0], fds[1], fds[2], fds[3]]);
    tracee.shadow_new_pipe(read_fd);
    ExitAction::Done
}

/// Port of the `PR_ioctl` case of `translate_syscall_exit()`: FICLONE on a
/// filesystem that doesn't support it answers -EACCES, report -EOPNOTSUPP.
pub fn ioctl_exit<T: ExitTracee>(tracee: &mut T, result: i32) -> ExitAction {
    let request = tracee.regs().peek(true, ExitReg::Arg2);
    let _ = request;
    if tracee.regs().peek(true, ExitReg::Arg2) == FICLONE && result == -errno::EACCES {
        tracee
            .regs()
            .poke(ExitReg::Result, (-errno::EOPNOTSUPP) as i64 as u64);
    }
    ExitAction::Done
}

/// What `readlink_exit()` needs for the `/proc/<PID>/fd/<FD>` bookkeeping.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct ProcFd {
    /// `proc_fd.pid`, 0 when no descriptor was noted.
    pub pid: i32,
    /// `proc_fd.fd`, -1 when no descriptor was noted.
    pub fd: i32,
    /// The host path of the descriptor.
    pub host_path: Vec<u8>,
    /// `proc_fd.substituted`, set when an extension reported another path.
    pub substituted: bool,
}

/// What the extension notification `READLINK_PROC_FD` may do to the noted
/// descriptor, see link2symlink-rs's `readlink_proc_fd()`. The tracee is lent
/// too: its extension state lives on it.
pub type ReadlinkProcFdCallback<'a, T> = &'a mut dyn FnMut(&mut T, &mut ProcFd) -> Result<(), i32>;

/// Port of the `PR_rename`/`PR_renameat` case of `translate_syscall_exit()`:
/// when the renamed path is the current working directory, follow it to its
/// new name, so the guest cwd stays the directory it is.
///
/// `is_rename` tells rename(2) from renameat(2), `result` is the kernel's
/// answer. `read_path(address)` is the C's `read_path()`, `detranslate_path`
/// turns the host path back into the guest one (no referer), returning the C
/// status (length including the NUL, or 0), and `compare_paths` is
/// path-string-rs's.
pub fn rename_exit<T, R, D>(
    tracee: &mut T,
    is_rename: bool,
    result: i32,
    mut read_path: R,
    mut detranslate_path: D,
) -> ExitAction
where
    T: ExitTracee + ?Sized,
    R: FnMut(&mut T, u64) -> Result<Vec<u8>, i32>,
    D: FnMut(&mut T, &mut Vec<u8>) -> Result<i32, i32>,
{
    use path_string_rs::Comparison;

    // Error reported by the kernel.
    if result < 0 {
        return ExitAction::Done;
    }

    let (old_reg, new_reg) = if is_rename {
        (ExitReg::Arg1, ExitReg::Arg2)
    } else {
        (ExitReg::Arg2, ExitReg::Arg4)
    };

    // Get the old path, then convert it to the same "point-of-view" as the
    // guest cwd.
    // MODIFIED: on ARM the result aliases SYSARG_1, so CURRENT no longer holds
    // the path the enter stage translated.
    let old_address = tracee.regs().peek_modified(old_reg);
    let mut old_path = match read_path(tracee, old_address) {
        Ok(path) => path,
        Err(status) => return ExitAction::UpdateResult(status),
    };
    let status = match detranslate_path(tracee, &mut old_path) {
        Ok(status) if status < 0 => return ExitAction::UpdateResult(status),
        Ok(status) => status,
        Err(status) => return ExitAction::UpdateResult(status),
    };
    let old_length = if status > 0 {
        status as usize - 1
    } else {
        old_path.len()
    };

    // Nothing special to do if the moved path is not the current working
    // directory.
    let cwd = tracee.cwd().to_vec();
    let comparison = path_string_rs::compare_paths(&old_path, &cwd);
    if comparison != Comparison::Path1IsPrefix && comparison != Comparison::PathsAreEqual {
        return ExitAction::UpdateResult(0);
    }

    // Get the new path, then convert it to the same "point-of-view" as the
    // guest cwd.
    let new_address = tracee.regs().peek_modified(new_reg);
    let mut new_path = match read_path(tracee, new_address) {
        Ok(path) => path,
        Err(status) => return ExitAction::UpdateResult(status),
    };
    let status = match detranslate_path(tracee, &mut new_path) {
        Ok(status) if status < 0 => return ExitAction::UpdateResult(status),
        Ok(status) => status,
        Err(status) => return ExitAction::UpdateResult(status),
    };
    let new_length = if status > 0 {
        status as usize - 1
    } else {
        new_path.len()
    };

    // Sanity check.
    if cwd.len() >= PATH_MAX {
        return ExitAction::UpdateResult(0);
    }

    // Update the virtual current working directory. The C ignores
    // substitute_path_prefix()'s error (-ENAMETOOLONG): the cwd then simply
    // stays unchanged.
    if let Ok(cwd) =
        path_string_rs::substitute_path_prefix(&cwd, old_length, &new_path[..new_length])
    {
        tracee.set_cwd(&cwd);
    }

    ExitAction::UpdateResult(0)
}

/// Port of the `PR_readlink`/`PR_readlinkat` case of `translate_syscall_exit()`.
///
/// `is_readlink` tells readlink(2) from readlinkat(2), `result` is the
/// kernel's answer (the size of the link content). `readlink` is the host
/// `readlink(2)` used to re-read a possibly truncated link, `readlink_proc_pid_fd`
/// is the one above, `detranslate_path` translates the host path back to the
/// guest's (with the referer, when it is known), and `notify_readlink_proc_fd`
/// is the extension notification for a noted descriptor.
#[allow(clippy::too_many_arguments)]
pub fn readlink_exit<T, F, P, D, N>(
    tracee: &mut T,
    is_readlink: bool,
    result: i64,
    mut readlink: F,
    mut readlink_proc_pid_fd: P,
    mut detranslate_path: D,
    mut notify_readlink_proc_fd: N,
) -> ExitAction
where
    T: ExitTracee + ?Sized,
    F: FnMut(&[u8], &mut Vec<u8>) -> Option<usize>,
    P: FnMut(i32, i32) -> Result<Vec<u8>, i32>,
    D: FnMut(&mut T, &mut Vec<u8>, Option<&[u8]>) -> Result<i32, i32>,
    N: FnMut(&mut T, &mut ProcFd) -> Result<(), i32>,
{
    // Error reported by the kernel. As in the C, the test is on the int
    // cast: a 32-bit bank zero-extends a negative result.
    if (result as i32) < 0 {
        return ExitAction::Done;
    }
    let old_size = result as usize;

    let (output, max_size, input) = if is_readlink {
        (
            tracee.regs().peek(true, ExitReg::Arg2),
            tracee.regs().peek(true, ExitReg::Arg3) as usize,
            tracee.regs().peek_modified(ExitReg::Arg1),
        )
    } else {
        (
            tracee.regs().peek(true, ExitReg::Arg3),
            tracee.regs().peek(true, ExitReg::Arg4) as usize,
            tracee.regs().peek_modified(ExitReg::Arg2),
        )
    };
    let max_size = max_size.min(PATH_MAX);

    if max_size == 0 {
        return ExitAction::UpdateResult(-errno::EINVAL);
    }

    // The kernel does NOT put the NULL terminating byte for readlink(2).
    // It is NOT added here either: every translation step treats the buffer
    // as a C string, whose length excludes the terminator. It is restored
    // only when the result is written back below.
    let mut referee = vec![0u8; old_size];
    if let Err(status) = tracee.read_data(output, &mut referee) {
        return ExitAction::UpdateResult(status);
    }

    let mut referer = match tracee.read_path(input) {
        Ok(path) => path,
        Err(status) => return ExitAction::UpdateResult(status),
    };
    // The C's path length includes the terminating byte.
    if referer.len() + 1 >= PATH_MAX {
        return ExitAction::UpdateResult(-36); // -ENAMETOOLONG
    }

    let mut proc_fd = ProcFd {
        pid: 0,
        fd: -1,
        host_path: Vec::new(),
        substituted: false,
    };

    if referer.is_empty() {
        // The empty path was passed (""), meaning the path is pointed to by
        // the descriptor passed as first argument.
        let dirfd = tracee.regs().peek(true, ExitReg::Arg1) as i32;
        if is_readlink || dirfd < 0 {
            return ExitAction::UpdateResult(-9); // -EBADF
        }
        proc_fd.pid = tracee.pid();
        proc_fd.fd = dirfd;
        // The C reads the descriptor's path into the referer buffer; the
        // referee keeps the kernel's readlink result.
        referer = match readlink_proc_pid_fd(tracee.pid(), dirfd) {
            Ok(path) => path,
            Err(status) => return ExitAction::UpdateResult(status),
        };
    } else {
        // Note the descriptor when the tracee read the content of
        // "/proc/<PID>/fd/<FD>".
        if let Some((pid, fd)) = parse_proc_pid_fd(&referer) {
            proc_fd.pid = pid;
            proc_fd.fd = fd;
        }
    }

    // A link truncated to the output buffer is re-read with a full buffer,
    // see the C comment: callers that only enlarge their buffer when
    // readlink(2) returns exactly the buffer size never notice.
    if old_size == max_size {
        let mut full_path = Vec::new();
        if let Some(full) = readlink(&referer, &mut full_path) {
            if full > 0 {
                referee = full_path;
            }
        }
    }

    // The C's host_path aliases the referee buffer: the extension sees what
    // it holds now.
    proc_fd.host_path = referee.clone();

    // Let extensions report another path for this descriptor.
    if proc_fd.fd >= 0 {
        match notify_readlink_proc_fd(tracee, &mut proc_fd) {
            Ok(()) => {}
            Err(status) => return ExitAction::UpdateResult(status),
        }
        referee = proc_fd.host_path.clone_or(&referee);
    }

    let mut status = match detranslate_path(tracee, &mut referee, Some(&referer)) {
        // The C breaks out with the negative status; treating it as 0 would
        // resize the buffer to a huge length below.
        Ok(status) if status < 0 => return ExitAction::UpdateResult(status),
        Ok(status) => status,
        Err(status) => return ExitAction::UpdateResult(status),
    };

    // The original path doesn't require any transformation, ie. it is a
    // symmetric binding.
    if status == 0 {
        // ... unless its content was substituted just above, in which case
        // the tracee has to be told about it.
        if !proc_fd.substituted {
            return ExitAction::Done;
        }
        status = (referee
            .iter()
            .position(|&byte| byte == 0)
            .unwrap_or(referee.len())
            + 1) as i32;
    }

    // `status` counts the terminating NUL, as the C buffer always holds one:
    // make sure the slice written below can include it.
    if referee.len() < status as usize {
        referee.resize(status as usize, 0);
    }

    // Overwrite the path. The output buffer may be initialized with zeros,
    // but it was updated with the kernel result, then with the
    // detranslated one, which may be shorter: add a NULL byte when possible.
    let new_size = if (status as usize) < max_size {
        if let Err(status) = tracee.write_data(output, &referee[..status as usize]) {
            return ExitAction::UpdateResult(status);
        }
        status - 1
    } else {
        if let Err(status) = tracee.write_data(output, &referee[..max_size]) {
            return ExitAction::UpdateResult(status);
        }
        max_size as i32
    };

    ExitAction::UpdateResult(new_size)
}

/// The `sscanf(referer, "/proc/%d/fd/%d%c", ...) == 2 && fd_number >= 0`
/// check of the readlink(2) exit stage.
pub fn parse_proc_pid_fd(referer: &[u8]) -> Option<(i32, i32)> {
    let referer = std::str::from_utf8(referer).ok()?;
    let rest = referer.strip_prefix("/proc/")?;
    let (pid, rest) = rest.split_once('/')?;
    let rest = rest.strip_prefix("fd/")?;
    let pid: i32 = pid.parse().ok()?;
    let fd: i32 = rest.parse().ok()?;
    if fd >= 0 {
        Some((pid, fd))
    } else {
        None
    }
}

/// The host side of [`translate_syscall_exit`]: the tracee's registers and
/// memory, the extension notifications, and the per-case ports
/// (`translate_brk_exit`, `translate_execve_exit`, `handle_statx_syscall`,
/// ...) that live in their own crates.
pub trait ExitHost: ExitTracee {
    /// `get_sysnum(tracee, ORIGINAL)`.
    fn original_sysnum(&self) -> i32;
    /// `peek_reg(tracee, CURRENT, SYSARG_RESULT)`.
    fn syscall_result(&self) -> i64;
    /// `poke_reg(tracee, SYSARG_RESULT, value)`.
    fn poke_result(&mut self, value: i64);
    /// `notify_extensions(tracee, event, ...)`: the C's status.
    fn notify_exit_extensions(&mut self, event: ExitEvent) -> i32;
    /// `is_voided_syscall(tracee, MODIFIED)`.
    fn is_voided_syscall_modified(&self) -> bool;
    /// `peek_reg(tracee, MODIFIED, reg)`, the bank the enter stage left.
    fn peek_modified(&self, reg: ExitReg) -> u64;
    /// `sizeof_word(tracee)`.
    fn word_size(&self) -> usize;
    /// `peek_word(tracee, address)`: the word, or -errno.
    fn peek_word(&mut self, address: u64) -> Result<u64, i32>;
    /// `poke_word(tracee, address, value)`: 0 or -errno.
    fn poke_word(&mut self, address: u64, value: u64) -> Result<(), i32>;
    /// `detranslate_path(tracee, path, referer)`: the C's status.
    fn detranslate_path(&mut self, path: &mut Vec<u8>, referer: Option<&[u8]>) -> Result<i32, i32>;

    /// The `PR_brk` case.
    fn brk_exit(&mut self);
    /// The `PR_execve`/`PR_execveat` case.
    fn execve_exit(&mut self);
    /// The `PR_statx` case.
    fn statx_exit(&mut self) -> i32;
    /// The `PR_ptrace` case.
    fn ptrace_exit(&mut self) -> i32;
    /// The `PR_wait4`/`PR_waitpid` case, after `waits_in` was checked.
    fn wait_exit(&mut self) -> i32;
    /// `tracee->as_ptracer.waits_in`, the `PTRACE_WAITS_IN_PROOT` value.
    fn waits_in_proot(&self) -> bool;
    /// The `PR_setrlimit`/`PR_prlimit64` case.
    fn setrlimit_exit(&mut self, is_prlimit64: bool) -> i32;
    /// The `PR_utime` case: `-ENOSYS` restarts the call.
    fn restart_enosys_syscall(&mut self);
    /// The `PR_prctl` case.
    fn prctl_exit(&mut self);
    /// The `PR_socket`, `PR_bind`, `PR_connect`, `PR_recvfrom`, `PR_recvmsg`,
    /// `PR_recvmmsg`, `PR_socketcall` and `PR_sendmmsg` cases.
    fn socket_exit(&mut self, sysnum: i32) -> i32;
    /// `translate_socketcall_exit(tracee, sock_addr, size_addr, max_size)`:
    /// the C's status (the address the tracee gave is translated back).
    fn translate_socketcall_exit(&mut self, sock_addr: u64, size_addr: u64, max_size: u64) -> i32;
    /// The `PR_open`, `PR_openat` and `PR_openat2` case (the auxv tracking).
    fn open_exit(&mut self, sysnum: i32);
    /// The `PR_read` case (the auxv patch).
    fn read_exit(&mut self);
    /// The `PR_chroot` case.
    fn chroot_exit(&mut self) -> i32;
    /// The `PR_uname` case of x86_64, when the ABI is ABI_2: whether it
    /// applies.
    fn is_abi2(&self) -> bool;
    /// `tracee->status`, the status remembered by the enter stage.
    fn status(&self) -> i32;
}

/// The extension events around the exit translation.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ExitEvent {
    /// `SYSCALL_EXIT_START`.
    Start,
    /// `SYSCALL_EXIT_END`.
    End,
}

/// Port of `translate_syscall_exit(Tracee *tracee)`: translate the output
/// arguments of the current syscall, after [`translate_syscall`] decided the
/// enter stage was done.
///
/// The C `switch` is split: the cases ported here (getcwd, statfs, pipe,
/// ioctl, readlink, rename, the fully emulated ones) are answered directly,
/// the others go through [`ExitHost`].
pub fn translate_syscall_exit<H: ExitHost>(tracee: &mut H) {
    let status = tracee.notify_exit_extensions(ExitEvent::Start);
    if status < 0 {
        tracee.poke_result(status as i64);
        return finish_exit(tracee);
    }
    if status > 0 {
        return;
    }

    // Set the tracee's errno if an error occurred previously during the
    // translation.
    if tracee.status() < 0 {
        tracee.poke_result(tracee.status() as i64);
        return finish_exit(tracee);
    }

    // If proot changed the syscall to PR_void during enter, keep the syscall
    // result set during entry: the kernel may have overwritten it, the enter
    // stage left it in MODIFIED.
    if tracee.is_voided_syscall_modified() {
        let result = tracee.peek_modified(ExitReg::Result) as i64;
        tracee.poke_result(result);
    }

    let sysnum = tracee.original_sysnum();
    let action = match sysnum_rs::sysnum::Sysnum::from_number(sysnum) {
        Some(sysnum) => match sysnum.name() {
            "getcwd" => getcwd_exit(tracee),
            "statfs" | "statfs64" => statfs_exit(
                tracee,
                tracee.syscall_result() as i32,
                sysnum.name() == "statfs64",
            ),
            "pipe" | "pipe2" => pipe_exit(tracee, tracee.syscall_result() as i32),
            "ioctl" => ioctl_exit(tracee, tracee.syscall_result() as i32),
            "readlink" | "readlinkat" => {
                let is_readlink = sysnum.name() == "readlink";
                let result = tracee.syscall_result();
                // The closures need the tracee mutably: it is taken out of
                // the driver for the duration of the call.
                readlink_exit(
                    tracee,
                    is_readlink,
                    result,
                    host_readlink,
                    host_readlink_proc_pid_fd,
                    detranslate_path_closure_of::<H>,
                    |tracee, proc_fd| tracee.notify_readlink_proc_fd(proc_fd),
                )
            }
            "rename" | "renameat" => {
                let is_rename = sysnum.name() == "rename";
                let result = tracee.syscall_result() as i32;
                rename_exit(
                    tracee,
                    is_rename,
                    result,
                    read_path_closure_of::<H>,
                    detranslate_path_without_referer_closure_of::<H>,
                )
            }
            name if is_fully_emulated_syscall(name) => fully_emulated_exit(name),
            "brk" => {
                tracee.brk_exit();
                ExitAction::Done
            }
            "execve" | "execveat" => {
                tracee.execve_exit();
                ExitAction::Done
            }
            "statx" => ExitAction::UpdateResult(tracee.statx_exit()),
            "ptrace" => ExitAction::UpdateResult(tracee.ptrace_exit()),
            "wait4" | "waitpid" => {
                if !tracee.waits_in_proot() {
                    ExitAction::Done
                } else {
                    ExitAction::UpdateResult(tracee.wait_exit())
                }
            }
            "setrlimit" | "prlimit64" => {
                // The C casts the result to int: a 32-on-64 guest's bank
                // zero-extends -EPERM into a positive i64.
                if (tracee.syscall_result() as i32) < 0 {
                    ExitAction::Done
                } else {
                    let status = tracee.setrlimit_exit(sysnum.name() == "prlimit64");
                    if status < 0 {
                        ExitAction::UpdateResult(status)
                    } else {
                        // Don't overwrite the syscall result.
                        ExitAction::Done
                    }
                }
            }
            "utime" => {
                if tracee.syscall_result() as i32 == -38 {
                    // -ENOSYS
                    tracee.restart_enosys_syscall();
                }
                ExitAction::Done
            }
            "prctl" => {
                tracee.prctl_exit();
                ExitAction::Done
            }
            name @ ("accept" | "accept4" | "getsockname" | "getpeername") => {
                // Nothing special to do if no sockaddr was specified.
                if (name == "accept" || name == "accept4")
                    && tracee.regs().peek(true, ExitReg::Arg2) == 0
                {
                    ExitAction::Done
                } else if (tracee.syscall_result() as i32) < 0 {
                    // Error reported by the kernel (int cast, as the C).
                    ExitAction::Done
                } else {
                    let sock_addr = tracee.regs().peek(true, ExitReg::Arg2);
                    // The enter stage kept the max size in SYSARG_6, and on
                    // ARM the kernel's result aliases SYSARG_1..3 in CURRENT.
                    let size_addr = tracee.regs().peek_modified(ExitReg::Arg3);
                    let max_size = tracee.regs().peek_modified(ExitReg::Arg6);
                    let status = tracee.translate_socketcall_exit(sock_addr, size_addr, max_size);
                    if status < 0 {
                        ExitAction::UpdateResult(status)
                    } else {
                        // Don't overwrite the syscall result.
                        ExitAction::Done
                    }
                }
            }
            "socket" | "bind" | "connect" | "recvfrom" | "recvmsg" | "recvmmsg"
            | "recvmmsg_time64" | "socketcall" | "sendmmsg" => {
                ExitAction::UpdateResult(tracee.socket_exit(sysnum as i32))
            }
            "open" | "openat" | "openat2" => {
                tracee.open_exit(sysnum as i32);
                ExitAction::Done
            }
            "read" => {
                tracee.read_exit();
                ExitAction::Done
            }
            "chroot" => ExitAction::UpdateResult(tracee.chroot_exit()),
            "uname" if cfg!(target_arch = "x86_64") && tracee.is_abi2() => {
                // x86_64 only: the kernel reports "x86_64" where a 32-bit
                // program expects "i686".
                uname_exit(tracee, tracee.syscall_result() as i32)
            }
            _ => ExitAction::Done,
        },
        None => ExitAction::Done,
    };

    if let ExitAction::UpdateResult(status) = action {
        tracee.poke_result(status as i64);
    }

    finish_exit(tracee);
}

/// `detranslate_path(tracee, path, referer)` as the readlink port takes it.
fn detranslate_path_closure_of<H: ExitHost>(
    tracee: &mut H,
    path: &mut Vec<u8>,
    referer: Option<&[u8]>,
) -> Result<i32, i32> {
    tracee.detranslate_path(path, referer)
}

/// `read_path(tracee, path, address)` as the rename port takes it.
fn read_path_closure_of<H: ExitHost>(tracee: &mut H, address: u64) -> Result<Vec<u8>, i32> {
    tracee.read_path(address)
}

/// `detranslate_path(tracee, path, NULL)` as the rename port takes it.
fn detranslate_path_without_referer_closure_of<H: ExitHost>(
    tracee: &mut H,
    path: &mut Vec<u8>,
) -> Result<i32, i32> {
    tracee.detranslate_path(path, None)
}

/// No extension answers `READLINK_PROC_FD` here.
#[cfg(test)]
fn no_proc_fd_extension<T>(_tracee: &mut T, _proc_fd: &mut ProcFd) -> Result<(), i32> {
    // The C's notify_extensions() with no extension to handle the event: 0.
    Ok(())
}

/// The `end:` label of `translate_syscall_exit()`.
fn finish_exit<H: ExitHost>(tracee: &mut H) {
    let status = tracee.notify_exit_extensions(ExitEvent::End);
    if status < 0 {
        tracee.poke_result(status as i64);
    }
}

/// The `PR_uname` case of x86_64: a 32-bit program (ABI_2) is told it runs on
/// an i686 machine.
fn uname_exit<H: ExitHost>(tracee: &mut H, result: i32) -> ExitAction {
    // struct utsname is 6 fields of 65 bytes.
    const UTSNAME_SIZE: usize = 6 * 65;
    const MACHINE_OFFSET: usize = 4 * 65;
    const MACHINE_SIZE: usize = 65;

    // Error reported by the kernel: left as is.
    if result < 0 {
        return ExitAction::Done;
    }

    let address = tracee.regs().peek(true, ExitReg::Arg1);
    let mut buffer = [0u8; UTSNAME_SIZE];
    if let Err(status) = tracee.read_data(address, &mut buffer) {
        return ExitAction::UpdateResult(status);
    }
    buffer[MACHINE_OFFSET..MACHINE_OFFSET + MACHINE_SIZE].fill(0);
    buffer[MACHINE_OFFSET..MACHINE_OFFSET + 4].copy_from_slice(b"i686");
    if let Err(status) = tracee.write_data(address, &buffer) {
        return ExitAction::UpdateResult(status);
    }
    // The C pokes 0 on success.
    ExitAction::UpdateResult(0)
}

/// The host `readlink(2)` as [`readlink_exit`] takes it: fills the buffer
/// with the link content, returning its size.
fn host_readlink(path: &[u8], buffer: &mut Vec<u8>) -> Option<usize> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::path::Path::new(std::ffi::OsStr::from_bytes(path));
    match std::fs::read_link(path) {
        Ok(target) => {
            let target = target.as_os_str().as_bytes();
            buffer.clear();
            buffer.extend_from_slice(target);
            Some(target.len())
        }
        Err(_) => None,
    }
}

/// `readlink_proc_pid_fd(pid, fd, path)`: the link of `/proc/<pid>/fd/<fd>`.
fn host_readlink_proc_pid_fd(pid: i32, fd: i32) -> Result<Vec<u8>, i32> {
    use std::os::unix::ffi::OsStrExt;
    match std::fs::read_link(format!("/proc/{pid}/fd/{fd}")) {
        Ok(target) => {
            let bytes = target.as_os_str().as_bytes();
            if bytes.len() >= PATH_MAX {
                Err(-36) // -ENAMETOOLONG
            } else {
                Ok(bytes.to_vec())
            }
        }
        // path/path.c reports any readlink failure as -EBADF.
        Err(_) => Err(-9),
    }
}

/// Extension of `Vec<u8>` used by [`readlink_exit`].
trait CloneOr {
    fn clone_or(&self, other: &[u8]) -> Vec<u8>;
}

impl CloneOr for Vec<u8> {
    fn clone_or(&self, other: &[u8]) -> Vec<u8> {
        if self.is_empty() {
            other.to_vec()
        } else {
            self.clone()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Tracee {
        regs: FakeRegs,
        cwd: Vec<u8>,
        covered_cwd: Option<Vec<u8>>,
        translated: Result<Vec<u8>, i32>,
        modes: Vec<(Vec<u8>, u32)>,
        memory: Vec<u8>,
        written: Vec<(u64, Vec<u8>)>,
        verbosed: Vec<(i32, String)>,
        pipes: Vec<i32>,
    }

    impl Default for Tracee {
        fn default() -> Self {
            Tracee {
                regs: FakeRegs::default(),
                cwd: Vec::new(),
                covered_cwd: None,
                translated: Err(0),
                modes: Vec::new(),
                memory: Vec::new(),
                written: Vec::new(),
                verbosed: Vec::new(),
                pipes: Vec::new(),
            }
        }
    }

    #[derive(Default)]
    struct FakeRegs {
        original: [u64; 6],
        current: [u64; 6],
        modified: [u64; 6],
    }

    fn index(reg: ExitReg) -> usize {
        match reg {
            ExitReg::Arg1 => 0,
            ExitReg::Arg2 => 1,
            ExitReg::Arg3 => 2,
            ExitReg::Arg4 => 3,
            ExitReg::Arg6 => 4,
            ExitReg::Result => 5,
        }
    }

    impl ExitRegs for FakeRegs {
        fn peek(&self, original: bool, reg: ExitReg) -> u64 {
            if original {
                self.original[index(reg)]
            } else {
                self.current[index(reg)]
            }
        }

        fn peek_modified(&self, reg: ExitReg) -> u64 {
            self.modified[index(reg)]
        }

        fn poke(&mut self, reg: ExitReg, value: u64) {
            self.current[index(reg)] = value;
        }
    }

    impl ExitTracee for Tracee {
        fn regs(&mut self) -> &mut dyn ExitRegs {
            &mut self.regs
        }

        fn pid(&self) -> i32 {
            42
        }

        fn cwd(&self) -> &[u8] {
            &self.cwd
        }

        fn set_cwd(&mut self, cwd: &[u8]) {
            self.cwd = cwd.to_vec();
        }

        fn covered_cwd(&self) -> Option<&[u8]> {
            self.covered_cwd.as_deref()
        }

        fn translate_path(
            &mut self,
            _user_path: &[u8],
            _deref_final: bool,
        ) -> Result<Vec<u8>, i32> {
            self.translated.clone()
        }

        fn lstat(&mut self, path: &[u8]) -> Result<u32, i32> {
            self.modes
                .iter()
                .find(|(p, _)| p.as_slice() == path)
                .map(|&(_, mode)| mode)
                .ok_or(-2)
        }

        fn read_data(&mut self, address: u64, buffer: &mut [u8]) -> Result<(), i32> {
            let start = address as usize;
            let bytes = self.memory.get(start..start + buffer.len()).ok_or(-14)?;
            buffer.copy_from_slice(bytes);
            Ok(())
        }

        fn write_data(&mut self, address: u64, buffer: &[u8]) -> Result<(), i32> {
            self.written.push((address, buffer.to_vec()));
            Ok(())
        }

        fn read_path(&mut self, address: u64) -> Result<Vec<u8>, i32> {
            let start = address as usize;
            let rest = self.memory.get(start..).ok_or(-14)?;
            let end = rest.iter().position(|&b| b == 0).unwrap_or(rest.len());
            Ok(rest[..end].to_vec())
        }

        fn verbose(&mut self, level: i32, message: &str) {
            self.verbosed.push((level, message.to_string()));
        }

        fn shadow_new_pipe(&mut self, read_fd: i32) {
            self.pipes.push(read_fd);
        }
    }

    #[test]
    fn renaming_the_cwd_follows_it() {
        let mut tracee = Tracee {
            cwd: b"/home/user".to_vec(),
            ..Tracee::default()
        };
        // The two paths, one after the other in memory.
        let old_at = 0u64;
        let new_at = b"/root/home/user\0".len() as u64;
        tracee.regs.modified[index(ExitReg::Arg1)] = old_at;
        tracee.regs.modified[index(ExitReg::Arg2)] = new_at;
        tracee.memory = b"/root/home/user\0/root/home/other\0".to_vec();

        // The host paths are detranslated as they are (the root is "/").
        fn read_path(memory: &[u8], address: u64) -> Result<Vec<u8>, i32> {
            let rest = &memory[address as usize..];
            let end = rest.iter().position(|&b| b == 0).unwrap();
            Ok(rest[..end].to_vec())
        }
        fn detranslate(path: &mut Vec<u8>) -> Result<i32, i32> {
            assert!(path.starts_with(b"/root"));
            *path = path[5..].to_vec();
            Ok(path.len() as i32 + 1)
        }

        let memory = tracee.memory.clone();
        assert_eq!(
            rename_exit(
                &mut tracee,
                true,
                0,
                |_tracee, address| read_path(&memory, address),
                |_tracee, path| detranslate(path)
            ),
            ExitAction::UpdateResult(0)
        );
        assert_eq!(tracee.cwd, b"/home/other");

        // Renaming something else leaves the cwd alone.
        tracee.cwd = b"/home/user".to_vec();
        let memory = b"/root/tmp/a\0/root/tmp/b\0".to_vec();
        assert_eq!(
            rename_exit(
                &mut tracee,
                true,
                0,
                |_tracee, address| read_path(&memory, address),
                |_tracee, path| detranslate(path)
            ),
            ExitAction::UpdateResult(0)
        );
        assert_eq!(tracee.cwd, b"/home/user");

        // A failed rename(2) is left alone.
        assert_eq!(
            rename_exit(
                &mut tracee,
                true,
                -2,
                |_tracee, address| read_path(&memory, address),
                |_tracee, path| detranslate(path)
            ),
            ExitAction::Done
        );
    }

    #[test]
    fn getcwd_copies_the_guest_cwd() {
        let mut tracee = Tracee {
            cwd: b"/home/user".to_vec(),
            translated: Ok(b"/root/home/user".to_vec()),
            ..Tracee::default()
        };
        tracee.regs.original[index(ExitReg::Arg1)] = 0x1000;
        tracee.regs.original[index(ExitReg::Arg2)] = 64;

        assert_eq!(getcwd_exit(&mut tracee), ExitAction::UpdateResult(11));
        assert_eq!(tracee.written, [(0x1000, b"/home/user\0".to_vec())]);
    }

    #[test]
    fn getcwd_needs_a_buffer_and_an_existing_cwd() {
        let mut tracee = Tracee {
            cwd: b"/".to_vec(),
            translated: Ok(b"/root".to_vec()),
            ..Tracee::default()
        };
        // No buffer.
        tracee.regs.original[index(ExitReg::Arg2)] = 0;
        assert_eq!(getcwd_exit(&mut tracee), ExitAction::UpdateResult(-22));

        // Too small.
        tracee.regs.original[index(ExitReg::Arg2)] = 1;
        assert_eq!(getcwd_exit(&mut tracee), ExitAction::UpdateResult(-34));

        // The cwd vanished, and is not covered.
        tracee.translated = Err(-2);
        tracee.regs.original[index(ExitReg::Arg2)] = 64;
        assert_eq!(getcwd_exit(&mut tracee), ExitAction::UpdateResult(-2));

        // It is covered by a mount point: it still exists.
        tracee.covered_cwd = Some(b"/root/gone".to_vec());
        tracee.modes.push((b"/root/gone".to_vec(), 0o040755));
        assert_eq!(getcwd_exit(&mut tracee), ExitAction::UpdateResult(2));
    }

    #[test]
    fn statfs_of_devshm_is_faked_as_tmpfs() {
        let mut tracee = Tracee {
            translated: Ok(b"/root/dev/shm".to_vec()),
            // At the enter stage PRoot wrote the host path in the tracee's
            // memory: this is what the exit stage reads back.
            memory: b"/root/dev/shm/sub\0".to_vec(),
            ..Tracee::default()
        };
        tracee.regs.original[index(ExitReg::Arg1)] = 0;
        tracee.regs.original[index(ExitReg::Arg2)] = 0x2000;

        assert_eq!(statfs_exit(&mut tracee, 0, false), ExitAction::Done);
        assert_eq!(tracee.written, [(0x2000, TMPFS_MAGIC_BYTES.to_vec())]);

        // statfs64: the third argument.
        tracee.written.clear();
        tracee.regs.original[index(ExitReg::Arg3)] = 0x3000;
        assert_eq!(statfs_exit(&mut tracee, 0, true), ExitAction::Done);
        assert_eq!(tracee.written, [(0x3000, TMPFS_MAGIC_BYTES.to_vec())]);

        // Not for /dev/shm: untouched.
        tracee.written.clear();
        tracee.memory = b"/tmp\0".to_vec();
        assert_eq!(statfs_exit(&mut tracee, 0, false), ExitAction::Done);
        assert!(tracee.written.is_empty());

        // A failed syscall is left alone.
        tracee.memory = b"/dev/shm\0".to_vec();
        assert_eq!(statfs_exit(&mut tracee, -2, false), ExitAction::Done);
        assert!(tracee.written.is_empty());
    }

    #[test]
    fn a_pipe_is_noted() {
        let mut tracee = Tracee::default();
        let mut fds = [0u8; 8];
        fds[..4].copy_from_slice(&5i32.to_ne_bytes());
        fds[4..].copy_from_slice(&6i32.to_ne_bytes());
        tracee.memory = fds.to_vec();

        assert_eq!(pipe_exit(&mut tracee, 0), ExitAction::Done);
        assert_eq!(tracee.pipes, [5]);

        // A failed pipe(2) has no descriptors.
        assert_eq!(pipe_exit(&mut tracee, -24), ExitAction::Done);
        assert_eq!(tracee.pipes, [5]);
    }

    #[test]
    fn ficlone_eacces_becomes_eopnotsupp() {
        let mut tracee = Tracee::default();
        tracee.regs.original[index(ExitReg::Arg2)] = FICLONE;
        assert_eq!(ioctl_exit(&mut tracee, -13), ExitAction::Done);
        assert_eq!(tracee.regs.current[index(ExitReg::Result)], (-95i64) as u64);

        // Another request or result: untouched.
        tracee.regs.current[index(ExitReg::Result)] = 7;
        tracee.regs.original[index(ExitReg::Arg2)] = 0x1234;
        assert_eq!(ioctl_exit(&mut tracee, -13), ExitAction::Done);
        assert_eq!(tracee.regs.current[index(ExitReg::Result)], 7);
    }

    #[test]
    fn a_fully_emulated_syscall_answers_zero() {
        assert_eq!(fully_emulated_exit("chdir"), ExitAction::UpdateResult(0));
        assert_eq!(fully_emulated_exit("mount"), ExitAction::UpdateResult(0));
        assert_eq!(fully_emulated_exit("open"), ExitAction::Done);
    }

    #[test]
    fn the_fd_of_a_proc_path_is_parsed() {
        assert_eq!(parse_proc_pid_fd(b"/proc/42/fd/3"), Some((42, 3)));
        assert_eq!(parse_proc_pid_fd(b"/proc/self/fd/3"), None);
        // The C's sscanf stops at the trailing character: not a full match.
        assert_eq!(parse_proc_pid_fd(b"/proc/42/fd/3x"), None);
        assert_eq!(parse_proc_pid_fd(b"/proc/42/fd/-1"), None);
        assert_eq!(parse_proc_pid_fd(b"/dev/shm"), None);
    }

    #[test]
    fn a_readlink_into_a_binding_is_detranslated() {
        let mut tracee = Tracee::default();
        let target = b"/host/data/file".to_vec();
        tracee.memory = [target.clone(), b"/data/link\0".to_vec()].concat();

        // The link content, at address 0x200.
        let mut memory = vec![0u8; 0x200];
        memory.extend_from_slice(&target);
        memory.extend_from_slice(b"/data/link\0");
        tracee.memory = memory;

        tracee.regs.original[index(ExitReg::Arg2)] = 0x200;
        tracee.regs.original[index(ExitReg::Arg3)] = 128;
        tracee.regs.modified[index(ExitReg::Arg1)] = 0x200 + target.len() as u64;

        let action = readlink_exit(
            &mut tracee,
            true,
            target.len() as i64,
            |_, _| None,
            |_, _| Err(-9),
            |_tracee, path, referer| {
                assert_eq!(referer, Some(b"/data/link".as_slice()));
                *path = b"/data/file\0".to_vec();
                // The C status: the length of the path, NUL included.
                Ok(11)
            },
            |_, _| Ok(()),
        );
        assert_eq!(action, ExitAction::UpdateResult(10));
        assert_eq!(tracee.written, [(0x200, b"/data/file\0".to_vec())]);
    }

    #[test]
    fn a_short_detranslation_is_padded_to_the_c_length() {
        // The C's referee is a PATH_MAX buffer: a length past the path the
        // port left reads zeros, as the buffer had.
        let mut tracee = Tracee::default();
        let mut memory = vec![0u8; 0x100];
        memory.extend_from_slice(b"/x\0");
        tracee.memory = memory;
        tracee.regs.original[index(ExitReg::Arg2)] = 0x100; // output
        tracee.regs.original[index(ExitReg::Arg3)] = 128; // max size
        tracee.regs.modified[index(ExitReg::Arg1)] = 0x100; // the link path

        let action = readlink_exit(
            &mut tracee,
            true,
            0, // the kernel read nothing
            |_, _| None,
            |_, _| Err(-9),
            |_tracee, path, referer| {
                assert_eq!(path.as_slice(), b"");
                assert_eq!(referer, Some(b"/x".as_slice()));
                // The status counts a NUL the port's path doesn't hold; the
                // write pads it back.
                Ok(2)
            },
            |_, _| Ok(()),
        );

        assert_eq!(action, ExitAction::UpdateResult(1));
        assert_eq!(tracee.written, [(0x100, vec![0, 0])]);
    }

    #[test]
    fn a_detranslated_link_is_written_with_its_nul() {
        // The empty path of readlinkat(2): the descriptor's target is read
        // into referer, and referee keeps the kernel's result.
        let mut tracee = Tracee::default();
        let mut memory = vec![0u8; 0x100];
        memory.extend_from_slice(b"/x"); // what the kernel wrote at 0x100
        tracee.memory = memory;
        tracee.regs.original[index(ExitReg::Arg1)] = 3; // dirfd
        tracee.regs.original[index(ExitReg::Arg3)] = 0x100; // output
        tracee.regs.original[index(ExitReg::Arg4)] = 128; // max size
        tracee.regs.modified[index(ExitReg::Arg2)] = 0x102; // "" (just the NUL)

        let action = readlink_exit(
            &mut tracee,
            false,
            2, // the kernel readlink result
            |_, _| None,
            |_pid, fd| {
                assert_eq!(fd, 3);
                Ok(b"/some/target".to_vec())
            },
            |_tracee, path, referer| {
                // The kernel's result, without the NUL the C buffer holds.
                assert_eq!(path.as_slice(), b"/x");
                assert_eq!(referer, Some(b"/some/target".as_slice()));
                // The C length includes the NUL; the path left does not.
                *path = b"y".to_vec();
                Ok(2)
            },
            |_, _| Ok(()),
        );

        assert_eq!(action, ExitAction::UpdateResult(1));
        assert_eq!(tracee.written, [(0x100, b"y\0".to_vec())]);
    }

    #[test]
    fn a_truncated_link_is_read_again() {
        let mut tracee = Tracee::default();
        let mut memory = vec![0u8; 0x100];
        memory.extend_from_slice(b"/host/x");
        memory.extend_from_slice(b"/data/link\0");
        tracee.memory = memory;
        tracee.regs.original[index(ExitReg::Arg2)] = 0x100;
        tracee.regs.original[index(ExitReg::Arg3)] = 7; // exactly the content size
        tracee.regs.modified[index(ExitReg::Arg1)] = 0x100 + 7;

        let action = readlink_exit(
            &mut tracee,
            true,
            7,
            |referer, out| {
                assert_eq!(referer, b"/data/link");
                out.extend_from_slice(b"/host/data/some-long-name");
                Some(24)
            },
            |_, _| Err(-9),
            |_tracee, path, _| {
                assert_eq!(path.as_slice(), b"/host/data/some-long-name");
                Ok(0)
            },
            |_, _| Ok(()),
        );
        // Detranslated to itself (symmetric binding): nothing to write.
        assert_eq!(action, ExitAction::Done);
        assert!(tracee.written.is_empty());
    }

    #[test]
    fn a_readlink_of_a_negative_descriptor_is_an_ebadf() {
        let mut tracee = Tracee {
            memory: b"\0".to_vec(),
            ..Tracee::default()
        };
        tracee.regs.original[index(ExitReg::Arg1)] = (-1i64) as u64;
        tracee.regs.original[index(ExitReg::Arg3)] = 128;

        assert_eq!(
            readlink_exit(
                &mut tracee,
                true,
                0,
                |_, _| None,
                |_, _| Err(-9),
                |_, _, _| Ok(0),
                |_, _| Ok(()),
            ),
            ExitAction::UpdateResult(-9)
        );

        // An empty output buffer is an -EINVAL.
        tracee.regs.original[index(ExitReg::Arg3)] = 0;
        assert_eq!(
            readlink_exit(
                &mut tracee,
                true,
                0,
                |_, _| None,
                |_, _| Err(-9),
                |_, _, _| Ok(0),
                |_, _| Ok(()),
            ),
            ExitAction::UpdateResult(-22)
        );
    }

    #[test]
    fn a_proc_fd_readlink_without_extension_continues() {
        // The C's notify_extensions() answers 0 with no extension: the
        // readlink is not turned into an -ENOSYS.
        let mut tracee = Tracee::default();
        let mut memory = vec![0u8; 0x400];
        memory[0x200..0x20f].copy_from_slice(b"/host/data/file");
        memory[0x300..0x30f].copy_from_slice(b"/proc/123/fd/3\0");
        tracee.memory = memory;
        tracee.regs.original[index(ExitReg::Arg2)] = 0x200;
        tracee.regs.original[index(ExitReg::Arg3)] = 128;
        tracee.regs.modified[index(ExitReg::Arg1)] = 0x300;

        let action = readlink_exit(
            &mut tracee,
            true,
            15,
            |_, _| None,
            |pid, fd| {
                assert_eq!((pid, fd), (123, 3));
                Ok(b"/host/data/file".to_vec())
            },
            |_tracee, path, referer| {
                assert_eq!(referer, Some(b"/proc/123/fd/3".as_slice()));
                assert_eq!(path.as_slice(), b"/host/data/file");
                Ok(0)
            },
            no_proc_fd_extension,
        );
        assert_eq!(action, ExitAction::Done);
    }

    #[derive(Default)]
    struct Driver {
        inner: Tracee,
        sysnum: i32,
        result: i64,
        status: i32,
        events: Vec<ExitEvent>,
        modified: bool,
        /// The calls `translate_socketcall_exit()` got, and its answer.
        socketcall: Vec<(u64, u64, u64)>,
        socketcall_result: i32,
    }

    impl ExitTracee for Driver {
        fn regs(&mut self) -> &mut dyn ExitRegs {
            &mut self.inner.regs
        }
        fn pid(&self) -> i32 {
            42
        }
        fn cwd(&self) -> &[u8] {
            &self.inner.cwd
        }
        fn set_cwd(&mut self, cwd: &[u8]) {
            self.inner.cwd = cwd.to_vec();
        }
        fn covered_cwd(&self) -> Option<&[u8]> {
            None
        }
        fn translate_path(&mut self, _p: &[u8], _d: bool) -> Result<Vec<u8>, i32> {
            Ok(b"/host".to_vec())
        }
        fn lstat(&mut self, _path: &[u8]) -> Result<u32, i32> {
            Err(-2)
        }
        fn read_data(&mut self, address: u64, buffer: &mut [u8]) -> Result<(), i32> {
            self.inner.read_data(address, buffer)
        }
        fn write_data(&mut self, address: u64, buffer: &[u8]) -> Result<(), i32> {
            self.inner.write_data(address, buffer)
        }
        fn read_path(&mut self, address: u64) -> Result<Vec<u8>, i32> {
            self.inner.read_path(address)
        }
        fn verbose(&mut self, _level: i32, _message: &str) {}
        fn shadow_new_pipe(&mut self, _read_fd: i32) {}
    }

    impl ExitHost for Driver {
        fn original_sysnum(&self) -> i32 {
            self.sysnum
        }
        fn syscall_result(&self) -> i64 {
            self.result
        }
        fn poke_result(&mut self, value: i64) {
            self.result = value;
        }
        fn notify_exit_extensions(&mut self, event: ExitEvent) -> i32 {
            self.events.push(event);
            0
        }
        fn is_voided_syscall_modified(&self) -> bool {
            self.modified
        }
        fn peek_modified(&self, _reg: ExitReg) -> u64 {
            0
        }
        fn word_size(&self) -> usize {
            8
        }
        fn peek_word(&mut self, _address: u64) -> Result<u64, i32> {
            Err(-14)
        }
        fn poke_word(&mut self, _address: u64, _value: u64) -> Result<(), i32> {
            Err(-14)
        }
        fn detranslate_path(
            &mut self,
            _path: &mut Vec<u8>,
            _referer: Option<&[u8]>,
        ) -> Result<i32, i32> {
            Ok(0)
        }
        fn brk_exit(&mut self) {}
        fn execve_exit(&mut self) {}
        fn statx_exit(&mut self) -> i32 {
            0
        }
        fn ptrace_exit(&mut self) -> i32 {
            0
        }
        fn wait_exit(&mut self) -> i32 {
            0
        }
        fn waits_in_proot(&self) -> bool {
            false
        }
        fn setrlimit_exit(&mut self, _is_prlimit64: bool) -> i32 {
            0
        }
        fn restart_enosys_syscall(&mut self) {}
        fn prctl_exit(&mut self) {}
        fn socket_exit(&mut self, _sysnum: i32) -> i32 {
            0
        }
        fn translate_socketcall_exit(
            &mut self,
            sock_addr: u64,
            size_addr: u64,
            max_size: u64,
        ) -> i32 {
            self.socketcall.push((sock_addr, size_addr, max_size));
            self.socketcall_result
        }
        fn open_exit(&mut self, _sysnum: i32) {}
        fn read_exit(&mut self) {}
        fn chroot_exit(&mut self) -> i32 {
            0
        }
        fn is_abi2(&self) -> bool {
            false
        }
        fn status(&self) -> i32 {
            self.status
        }
    }

    fn driver(sysnum: i32, result: i64) -> Driver {
        Driver {
            sysnum,
            result,
            ..Driver::default()
        }
    }

    #[test]
    fn the_accept_exit_translates_the_sockaddr_back() {
        // accept(2) without a sockaddr: nothing.
        let mut tracee = driver(sysnum_rs::sysnum::Sysnum::accept as i32, 5);
        translate_syscall_exit(&mut tracee);
        assert!(tracee.socketcall.is_empty());

        // With one: ORIGINAL Arg2 is the address, MODIFIED Arg3/Arg6 the
        // sizes the enter stage left (the result aliases them in CURRENT).
        tracee.inner.regs.original[index(ExitReg::Arg2)] = 0x1000;
        tracee.inner.regs.modified[index(ExitReg::Arg3)] = 0x2000;
        tracee.inner.regs.modified[index(ExitReg::Arg6)] = 128;
        translate_syscall_exit(&mut tracee);
        assert_eq!(tracee.socketcall, [(0x1000, 0x2000, 128)]);
        // The syscall result is not overwritten.
        assert_eq!(tracee.result, 5);

        // A translation error becomes the result.
        tracee.socketcall_result = -14;
        translate_syscall_exit(&mut tracee);
        assert_eq!(tracee.result, -14);

        // A kernel error is left alone (getsockname(2) has no sockaddr check).
        let mut tracee = driver(sysnum_rs::sysnum::Sysnum::getsockname as i32, -9);
        tracee.inner.regs.original[index(ExitReg::Arg2)] = 0x1000;
        translate_syscall_exit(&mut tracee);
        assert!(tracee.socketcall.is_empty());
        assert_eq!(tracee.result, -9);
    }

    #[test]
    fn the_driver_notifies_the_extensions_around_each_case() {
        let mut tracee = driver(sysnum_rs::sysnum::Sysnum::execve as i32, 0);
        translate_syscall_exit(&mut tracee);
        assert_eq!(tracee.events, [ExitEvent::Start, ExitEvent::End]);
        // The execve case ports the whole syscall: its own host is called.
    }

    #[test]
    fn an_error_remembered_by_the_enter_stage_is_the_result() {
        let mut tracee = driver(sysnum_rs::sysnum::Sysnum::getcwd as i32, 0);
        tracee.status = -2;
        translate_syscall_exit(&mut tracee);
        assert_eq!(tracee.result, -2);
    }

    #[test]
    fn a_fully_emulated_syscall_always_returns_zero() {
        let mut tracee = driver(sysnum_rs::sysnum::Sysnum::mount as i32, 0);
        translate_syscall_exit(&mut tracee);
        assert_eq!(tracee.result, 0);
    }
}
