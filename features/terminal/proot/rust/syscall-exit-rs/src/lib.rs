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
    /// `poke_reg(tracee, reg, value)`.
    fn poke(&mut self, reg: ExitReg, value: u64);
}

/// The registers `translate_syscall_exit()` uses.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ExitReg {
    /// `SYSARG_1` .. `SYSARG_4`, `SYSARG_RESULT`.
    Arg1,
    Arg2,
    Arg3,
    Arg4,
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

    let address = tracee.regs().peek(false, ExitReg::Arg1);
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
/// descriptor, see link2symlink-rs's `readlink_proc_fd()`.
pub type ReadlinkProcFdCallback<'a> = &'a mut dyn FnMut(&mut ProcFd) -> Result<(), i32>;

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
    T: ExitTracee,
    R: FnMut(u64) -> Result<Vec<u8>, i32>,
    D: FnMut(&mut Vec<u8>) -> Result<i32, i32>,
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
    let mut old_path = match read_path(tracee.regs().peek(false, old_reg)) {
        Ok(path) => path,
        Err(status) => return ExitAction::UpdateResult(status),
    };
    let status = match detranslate_path(&mut old_path) {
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
    let mut new_path = match read_path(tracee.regs().peek(false, new_reg)) {
        Ok(path) => path,
        Err(status) => return ExitAction::UpdateResult(status),
    };
    let status = match detranslate_path(&mut new_path) {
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

    // Update the virtual current working directory.
    let cwd =
        match path_string_rs::substitute_path_prefix(&cwd, old_length, &new_path[..new_length]) {
            Ok(cwd) => cwd,
            Err(status) => return ExitAction::UpdateResult(status),
        };
    tracee.set_cwd(&cwd);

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
    T: ExitTracee,
    F: FnMut(&[u8], &mut Vec<u8>) -> Option<usize>,
    P: FnMut(i32, i32) -> Result<Vec<u8>, i32>,
    D: FnMut(&mut Vec<u8>, Option<&[u8]>) -> Result<i32, i32>,
    N: FnMut(&mut ProcFd) -> Result<(), i32>,
{
    // Error reported by the kernel.
    if result < 0 {
        return ExitAction::Done;
    }
    let old_size = result as usize;

    let (output, max_size, input) = if is_readlink {
        (
            tracee.regs().peek(true, ExitReg::Arg2),
            tracee.regs().peek(true, ExitReg::Arg3) as usize,
            tracee.regs().peek(false, ExitReg::Arg1),
        )
    } else {
        (
            tracee.regs().peek(true, ExitReg::Arg3),
            tracee.regs().peek(true, ExitReg::Arg4) as usize,
            tracee.regs().peek(false, ExitReg::Arg2),
        )
    };
    let max_size = max_size.min(PATH_MAX);

    if max_size == 0 {
        return ExitAction::UpdateResult(-errno::EINVAL);
    }

    // The kernel does NOT put the NULL terminating byte for readlink(2).
    let mut referee = vec![0u8; old_size];
    if tracee.read_data(output, &mut referee).is_err() {
        return ExitAction::Done;
    }
    referee.push(0);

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
        proc_fd.host_path = match readlink_proc_pid_fd(tracee.pid(), dirfd) {
            Ok(path) => path,
            Err(status) => return ExitAction::UpdateResult(status),
        };
        referer = proc_fd.host_path.clone();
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
                referee.push(0);
            }
        }
    }

    // Let extensions report another path for this descriptor.
    if proc_fd.fd >= 0 {
        match notify_readlink_proc_fd(&mut proc_fd) {
            Ok(()) => {}
            Err(status) => return ExitAction::UpdateResult(status),
        }
        referee = proc_fd.host_path.clone_or(&referee);
    }

    let status = match detranslate_path(&mut referee, Some(&referer)) {
        Ok(status) => status,
        Err(status) => return ExitAction::UpdateResult(status),
    };

    // The original path doesn't require any transformation, ie. it is a
    // symmetric binding.
    let status = if status == 0 {
        // ... unless its content was substituted just above, in which case
        // the tracee has to be told about it.
        if !proc_fd.substituted {
            return ExitAction::Done;
        }
        (referee
            .iter()
            .position(|&byte| byte == 0)
            .unwrap_or(referee.len())
            + 1) as i32
    } else {
        status
    };

    // Overwrite the path. The output buffer may be initialized with zeros,
    // but it was updated with the kernel result, then with the
    // detranslated one, which may be shorter: add a NULL byte when possible.
    let new_size;
    if (status as usize) < max_size {
        new_size = status - 1;
        if tracee
            .write_data(output, &referee[..status as usize])
            .is_err()
        {
            return ExitAction::Done;
        }
    } else {
        new_size = max_size as i32;
        if tracee.write_data(output, &referee[..max_size]).is_err() {
            return ExitAction::Done;
        }
    }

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
        original: [u64; 5],
        current: [u64; 5],
    }

    fn index(reg: ExitReg) -> usize {
        match reg {
            ExitReg::Arg1 => 0,
            ExitReg::Arg2 => 1,
            ExitReg::Arg3 => 2,
            ExitReg::Arg4 => 3,
            ExitReg::Result => 4,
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
        tracee.regs.current[index(ExitReg::Arg1)] = old_at;
        tracee.regs.current[index(ExitReg::Arg2)] = new_at;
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
                |address| read_path(&memory, address),
                detranslate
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
                |address| read_path(&memory, address),
                detranslate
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
                |address| read_path(&memory, address),
                detranslate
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
        tracee.regs.current[index(ExitReg::Arg1)] = 0x200 + target.len() as u64;

        let action = readlink_exit(
            &mut tracee,
            true,
            target.len() as i64,
            |_, _| None,
            |_, _| Err(-9),
            |path, referer| {
                assert_eq!(referer, Some(b"/data/link".as_slice()));
                *path = b"/data/file\0".to_vec();
                // The C status: the length of the path, NUL included.
                Ok(11)
            },
            |_| Ok(()),
        );
        assert_eq!(action, ExitAction::UpdateResult(10));
        assert_eq!(tracee.written, [(0x200, b"/data/file\0".to_vec())]);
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
        tracee.regs.current[index(ExitReg::Arg1)] = 0x100 + 7;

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
            |path, _| {
                assert_eq!(path.as_slice(), b"/host/data/some-long-name\0");
                Ok(0)
            },
            |_| Ok(()),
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
                |_, _| Ok(0),
                |_| Ok(()),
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
                |_, _| Ok(0),
                |_| Ok(()),
            ),
            ExitAction::UpdateResult(-22)
        );
    }
}
