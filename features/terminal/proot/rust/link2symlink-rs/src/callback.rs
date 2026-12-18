//! The callback of proot's link2symlink extension (the end of
//! `link2symlink.c`): the per-tracee configuration, the process-wide state the
//! C keeps in statics, and the handlers of the syscall and path events.
//!
//! The C callback works on `Tracee *` and `Extension *`; here the tracee is a
//! [`SyscallTracee`] the caller implements, and the configuration and state
//! are passed beside it.

use std::ffi::c_int;
use std::os::unix::ffi::OsStrExt;

use reg_rs::{Reg, RegVersion};
use sysnum_rs::sysnum::Sysnum;

use crate::{
    get_faked_hard_link_type, get_link_count, handle_rmdir_exit as link2symlink_rmdir_exit,
    is_final_file, is_l2s_file, prepare_rename, read_chain_link, read_intermediate,
    readlink_proc_pid_fd as readlink_proc_pid_fd_host, remember_dereferenced_link,
    remember_removed_link, rewrite_getdents, FdCache, FinalHostPath, GetdentsHost,
    KeepInternalFile, L2sDirectory, LinkatFromProcFd, LostIntermediates, RemoveHost, RemovedLink,
    Rename, PREFIX,
};

/// The configuration of this extension, attached to each tracee (the C's
/// `Link2SymlinkConfig`): it only describes the syscall being processed, hence
/// it is never shared with children.
#[derive(Clone, Default, PartialEq, Eq, Debug)]
pub struct Config {
    /// Host path of the last faked hard link the path being translated went
    /// through.
    pub dereferenced_link: Vec<u8>,
    /// Host path of the faked hard link the syscall was redirected away from,
    /// when it is about to return a descriptor on it.
    pub pending_link: Vec<u8>,
    /// Host path of the faked hard link the syscall is about to remove, and
    /// the intermediate it points to.
    pub removed_link: RemovedLink,
    /// `get_sysnum(tracee, ORIGINAL)` of the syscall being processed, kept
    /// here because the path hooks run without the tracee (the C reads the
    /// live registers).
    pub current_sysnum: i32,
}

/// The process-wide state of the extension (the C statics of
/// `link2symlink.c`).
#[derive(Default)]
pub struct State {
    /// The descriptors opened through faked hard links.
    pub fd_cache: FdCache,
    /// The intermediates already looked for in vain.
    pub lost: LostIntermediates,
    /// What the last HOST_PATH events said about the final host path.
    pub final_host_path: FinalHostPath,
    /// `PROOT_L2S_DIR` as `get_l2s_directory()` caches it: `None` until read,
    /// then the value without trailing slashes (empty when unset or too long).
    l2s_value: Option<Vec<u8>>,
    /// The opened descriptor (`open_l2s_directory()`), once it succeeded.
    l2s_directory: Option<L2sDirectory>,
}

impl State {
    /// `get_l2s_directory()`: the configured directory's name, empty when
    /// there is none.
    fn l2s_value(&mut self) -> &[u8] {
        if self.l2s_value.is_none() {
            use std::os::unix::ffi::OsStrExt;
            let mut value = std::env::var_os("PROOT_L2S_DIR")
                .map(|value| value.as_bytes().to_vec())
                .unwrap_or_default();
            if value.len() >= 4096 {
                value.clear();
            }
            while value.len() > 1 && value.last() == Some(&b'/') {
                value.pop();
            }
            self.l2s_value = Some(value);
        }
        self.l2s_value.as_deref().unwrap_or_default()
    }

    /// `get_l2s_directory() != false`.
    pub fn l2s_configured(&mut self) -> bool {
        !self.l2s_value().is_empty()
    }

    /// The name part of `l2s_entry(path, ...)`: whether `path` lies directly
    /// in the configured l2s directory.
    fn path_is_in_l2s(&mut self, path: &[u8]) -> bool {
        let value = self.l2s_value();
        !value.is_empty() && path.starts_with(value) && path.get(value.len()) == Some(&b'/')
    }

    /// `open_l2s_directory()`: open it on first use (O_NOFOLLOW: a symbolic
    /// link under that name is a refusal). Failures are not cached, as the C
    /// retries them.
    pub fn open_l2s_dir(&mut self) -> Result<(), i32> {
        if self.l2s_directory.is_some() {
            return Ok(());
        }
        let value = self.l2s_value().to_vec();
        match L2sDirectory::open_path(&value)? {
            Some(directory) => {
                self.l2s_directory = Some(directory);
                Ok(())
            }
            None => Err(-2), // -ENOENT, as open_l2s_directory()
        }
    }

    /// Opens the l2s directory when `path` lies directly in it, the C's
    /// `l2s_entry()` check: `Ok(true)` when the caller should name the entry
    /// relative to the descriptor.
    fn prepare_l2s_entry(&mut self, path: &[u8]) -> Result<bool, i32> {
        if !self.path_is_in_l2s(path) {
            return Ok(false);
        }
        self.open_l2s_dir()?;
        Ok(true)
    }
}

/// The tracee fields and memory the extension's syscall handlers reach (the
/// C's `Tracee *` and `Extension *`, whose `config` the caller passes).
pub trait SyscallTracee {
    /// `peek_reg(tracee, version, reg)`.
    fn peek_reg(&mut self, version: RegVersion, reg: Reg) -> u64;
    /// `poke_reg(tracee, reg, value)`.
    fn poke_reg(&mut self, reg: Reg, value: u64);
    /// `get_sysnum(tracee, version)`.
    fn get_sysnum(&mut self, version: RegVersion) -> i32;
    /// `set_sysnum(tracee, PR_void)`.
    fn set_sysnum_void(&mut self);
    /// `read_string(tracee, buffer, address, max)`: the bytes up to the NUL
    /// terminator, the NUL included; `max` bytes when there is none.
    fn read_string(&mut self, address: u64, max: usize) -> Result<Vec<u8>, i32>;
    /// `read_path(tracee, buffer, address)`: the path without its NUL, or
    /// -ENAMETOOLONG.
    fn read_path(&mut self, address: u64) -> Result<Vec<u8>, i32>;
    /// `read_data(tracee, buffer, address, size)`.
    fn read_data(&mut self, address: u64, size: usize) -> Result<Vec<u8>, i32>;
    /// `write_data(tracee, address, data, size)`.
    fn write_data(&mut self, address: u64, data: &[u8]) -> Result<(), i32>;
    /// `tracee->pid`.
    fn pid(&self) -> i32;
    /// `is_32on64_mode(tracee)`.
    fn is_32on64_mode(&self) -> bool;
    /// `VERBOSE(tracee, level, ...)`.
    fn verbose(&mut self, level: i32, message: &str);
    /// `has_chained_syscalls(tracee)`.
    fn has_chained_syscalls(&mut self) -> bool;
    /// `register_chained_syscall(tracee, sysnum, args...)`.
    fn register_chained_syscall(&mut self, sysnum: i32, args: [u64; 6]) -> i32;
    /// `tracee->sysexit_pending = true; tracee->restart_how = PTRACE_SYSCALL`.
    fn restart_to_sysexit(&mut self);
    /// `notify_extensions(tracee, LINK2SYMLINK_RENAME, from, to)`.
    fn notify_rename(&mut self, from: &[u8], to: &[u8]) -> i32;
    /// `notify_extensions(tracee, LINK2SYMLINK_UNLINK, path, 0)`.
    fn notify_unlink(&mut self, path: &[u8]) -> i32;
}

/// `PATH_MAX`.
const PATH_MAX: usize = 4096;

/// `AT_REMOVEDIR`.
const AT_REMOVEDIR: u64 = 0x200;

/// `S_IFMT`, `S_IFLNK` (`<sys/stat.h>`).
const S_IFMT: u32 = 0o170000;
const S_IFLNK: u32 = 0o120000;

/// `SIZEOF_RELEVANT_STRUCT_STAT`: `sizeof(struct stat)` cut to the fields at
/// the same addresses for a 32-bit and a 64-bit tracee.
const SIZEOF_RELEVANT_STRUCT_STAT: usize = 72;

/// `-ENOTEMPTY`, `-EEXIST`, `-EBUSY`.
const ENOTEMPTY: i32 = -39;
const EEXIST: i32 = -17;
const EBUSY: i32 = -16;

/// The syscalls this extension filters (`filtered_sysnums[]` in the C): both
/// their enter and exit stages are notified.
pub fn is_filtered_sysnum(sysnum: i32) -> bool {
    matches!(
        Sysnum::from_number(sysnum),
        Some(
            Sysnum::link
                | Sysnum::linkat
                | Sysnum::unlink
                | Sysnum::unlinkat
                | Sysnum::fstat
                | Sysnum::fstat64
                | Sysnum::fstatat64
                | Sysnum::lstat
                | Sysnum::lstat64
                | Sysnum::newfstatat
                | Sysnum::stat
                | Sysnum::stat64
                | Sysnum::rename
                | Sysnum::renameat
                | Sysnum::renameat2
                | Sysnum::getdents
                | Sysnum::getdents64
                | Sysnum::rmdir
        )
    )
}

/// The C's `read_string()` on a `PATH_MAX` buffer, the NUL included: the
/// string without it, or -ENAMETOOLONG when it filled the buffer.
fn read_c_string<T: SyscallTracee>(tracee: &mut T, address: u64) -> Result<Vec<u8>, i32> {
    let buffer = tracee.read_string(address, PATH_MAX)?;
    if buffer.len() >= PATH_MAX {
        return Err(-36); // -ENAMETOOLONG
    }
    Ok(buffer[..buffer.len().saturating_sub(1)].to_vec())
}

/// The C's `read_path(tracee, buffer, peek_reg(tracee, version, reg))`.
fn read_path_at<T: SyscallTracee>(
    tracee: &mut T,
    version: RegVersion,
    reg: Reg,
) -> Result<Vec<u8>, i32> {
    let address = tracee.peek_reg(version, reg);
    tracee.read_path(address)
}

/// `read_c_string()` of the register `reg` of `version`.
fn read_c_string_at<T: SyscallTracee>(
    tracee: &mut T,
    version: RegVersion,
    reg: Reg,
) -> Result<Vec<u8>, i32> {
    let address = tracee.peek_reg(version, reg);
    read_c_string(tracee, address)
}

/// `lstat(path, &stat)`: the host's struct stat, or `None` on error.
fn host_lstat(path: &[u8]) -> Option<libc::stat> {
    let c_path = std::ffi::CString::new(path).ok()?;
    // SAFETY: c_path is a valid NUL-terminated string and stat points to a
    // writable struct stat.
    let mut stat: libc::stat = unsafe { std::mem::zeroed() };
    // SAFETY: as above.
    if unsafe { libc::lstat(c_path.as_ptr(), &mut stat) } < 0 {
        return None;
    }
    Some(stat)
}

/// The bytes of a `struct stat`, as the C writes it to the tracee.
fn stat_bytes(stat: &libc::stat) -> Vec<u8> {
    // SAFETY: struct stat is plain data, fully initialized, and its bytes are
    // valid to read for its size.
    unsafe {
        std::slice::from_raw_parts(
            stat as *const libc::stat as *const u8,
            std::mem::size_of::<libc::stat>(),
        )
        .to_vec()
    }
}

/// `S_ISLNK(mode)`.
fn is_symlink(mode: u32) -> bool {
    mode & S_IFMT == S_IFLNK
}

/// The name after the last '/' of a path.
fn last_name(path: &[u8]) -> &[u8] {
    let start = path
        .iter()
        .rposition(|&c| c == b'/')
        .map_or(0, |slash| slash + 1);
    &path[start..]
}

/// `get_config(extension, false)` cleared fields at SYSCALL_ENTER_START:
/// forget the dereference and the removed link that were not consumed.
pub fn syscall_enter_start(config: &mut Config) {
    config.pending_link.clear();
    config.removed_link = RemovedLink::default();
}

/// `notify_extensions(tracee, SYSCALL_ENTER_END, status, 0)`: the enter stage
/// is done, `status` its result (the C does nothing when it failed).
pub fn syscall_enter_end<T: SyscallTracee>(
    tracee: &mut T,
    config: &mut Config,
    state: &mut State,
    status: i32,
) -> i32 {
    if status < 0 {
        return 0;
    }

    match Sysnum::from_number(tracee.get_sysnum(RegVersion::Original)) {
        Some(Sysnum::rename) => {
            let status = prepare_rename_syscall(tracee, config, state, Reg::Arg1, Reg::Arg2, 0);
            if status < 0 {
                return status;
            }
        }
        Some(Sysnum::renameat | Sysnum::renameat2) => {
            let flags = if tracee.get_sysnum(RegVersion::Original) == Sysnum::renameat2 as i32 {
                tracee.peek_reg(RegVersion::Current, Reg::Arg5) as u32
            } else {
                0
            };
            let status = prepare_rename_syscall(tracee, config, state, Reg::Arg2, Reg::Arg4, flags);
            if status < 0 {
                return status;
            }
        }
        Some(Sysnum::unlink) => {
            let status = keep_internal(tracee, state, Reg::Arg1);
            if status != 0 {
                return if status < 0 { status } else { 0 };
            }
            let status = remember_removed(tracee, config, state, Reg::Arg1);
            if status < 0 {
                return status;
            }
        }
        Some(Sysnum::unlinkat) => {
            // Directories can't be hard links: the rmdir part is handled at
            // the exit stage.
            if tracee.peek_reg(RegVersion::Current, Reg::Arg3) & AT_REMOVEDIR != 0 {
                return 0;
            }
            let status = keep_internal(tracee, state, Reg::Arg2);
            if status != 0 {
                return if status < 0 { status } else { 0 };
            }
            let status = remember_removed(tracee, config, state, Reg::Arg2);
            if status < 0 {
                return status;
            }
        }
        Some(Sysnum::link) => {
            let status = move_and_symlink(tracee, state, Reg::Arg1, Reg::Arg2);
            if status < 0 {
                return status;
            }
        }
        Some(Sysnum::linkat) => {
            if tracee.peek_reg(RegVersion::Current, Reg::Arg5) & libc::AT_SYMLINK_FOLLOW as u64 != 0
            {
                // The C reads the source path into a 128-byte buffer.
                let proc_path =
                    read_c_string_at(tracee, RegVersion::Current, Reg::Arg2).unwrap_or_default();
                // The C's buffer is 128 bytes: the size it reads includes the NUL.
                if !proc_path.is_empty() && proc_path.len() + 1 < 128 {
                    let target_path = read_c_string_at(tracee, RegVersion::Current, Reg::Arg4)
                        .unwrap_or_default();
                    match crate::handle_linkat_from_proc_fd(&proc_path, &target_path) {
                        LinkatFromProcFd::Handled => {
                            tracee.set_sysnum_void();
                            tracee.poke_reg(Reg::Result, 0);
                            return 0;
                        }
                        LinkatFromProcFd::Failed(status) => return status,
                        LinkatFromProcFd::NotHandled => {}
                    }
                }
            }
            let status = move_and_symlink(tracee, state, Reg::Arg2, Reg::Arg4);
            if status < 0 {
                return status;
            }
        }
        _ => {}
    }

    // remember_opened_link() asks for the exit stop when it remembered a
    // link; the path hook cannot reach the tracee, so the pending link it
    // set is checked here instead.
    if !config.pending_link.is_empty() {
        tracee.restart_to_sysexit();
    }
    0
}

/// The C's `prepare_rename(extension, old_sysarg, new_sysarg, flags)` with its
/// side effects on the configuration and the registers.
fn prepare_rename_syscall<T: SyscallTracee>(
    tracee: &mut T,
    config: &mut Config,
    state: &mut State,
    old_sysarg: Reg,
    new_sysarg: Reg,
    flags: u32,
) -> i32 {
    let old_path = match read_path_at(tracee, RegVersion::Current, old_sysarg) {
        Ok(path) => path,
        Err(status) => return status,
    };
    let new_path = match read_path_at(tracee, RegVersion::Current, new_sysarg) {
        Ok(path) => path,
        Err(status) => return status,
    };

    // The C remembers the new name's link inside prepare_rename(), after
    // the RENAME_NOREPLACE/RENAME_EXCHANGE cases, which never remove it.
    if flags & (crate::RENAME_NOREPLACE | crate::RENAME_EXCHANGE) == 0 {
        let status = remember_removed(tracee, config, state, new_sysarg);
        if status < 0 {
            return status;
        }
    }
    let removed = config.removed_link.clone();
    match prepare_rename(
        &old_path,
        &new_path,
        flags,
        Some(&removed.removed_link),
        &mut state.lost,
    ) {
        // The C keeps config->removed_link: the kernel is about to remove
        // it, and the exit stage decrements it.
        Rename::Continue => {}
        Rename::RenameOntoItself => {
            let value = tracee.peek_reg(RegVersion::Current, old_sysarg);
            tracee.poke_reg(new_sysarg, value);
            config.removed_link = RemovedLink::default();
        }
        Rename::Busy => {
            config.removed_link = RemovedLink::default();
            return EBUSY;
        }
    }
    0
}

/// The C's `keep_internal_file(tracee, sysarg)`: 1 when the syscall was
/// answered, -errno on error, 0 otherwise.
fn keep_internal<T: SyscallTracee>(tracee: &mut T, state: &mut State, sysarg: Reg) -> i32 {
    let path = match read_path_at(tracee, RegVersion::Current, sysarg) {
        Ok(path) => path,
        Err(status) => return status,
    };
    match crate::keep_internal_file(&path, &mut state.lost) {
        KeepInternalFile::Answered => {
            tracee.poke_reg(Reg::Result, 0);
            tracee.set_sysnum_void();
            1
        }
        KeepInternalFile::NotInternal => 0,
        KeepInternalFile::Error(status) => status,
    }
}

/// The C's `remember_removed_link(extension, sysarg)`.
fn remember_removed<T: SyscallTracee>(
    tracee: &mut T,
    config: &mut Config,
    state: &mut State,
    sysarg: Reg,
) -> i32 {
    let link = match read_c_string_at(tracee, RegVersion::Current, sysarg) {
        Ok(link) => link,
        Err(status) => return status,
    };
    match remember_removed_link(&link, &mut state.lost) {
        Ok(Some(removed)) => {
            config.removed_link = removed;
            0
        }
        Ok(None) => 0,
        Err(status) => status,
    }
}

/// The C's `move_and_symlink_path(tracee, sysarg, link_target_sysarg)` with
/// the notifications and the voiding of the syscall.
fn move_and_symlink<T: SyscallTracee>(
    tracee: &mut T,
    state: &mut State,
    sysarg: Reg,
    link_target_sysarg: Reg,
) -> i32 {
    let original = match read_c_string_at(tracee, RegVersion::Current, sysarg) {
        Ok(path) => path,
        Err(status) => return status,
    };
    let link_target = match read_path_at(tracee, RegVersion::Current, link_target_sysarg) {
        Ok(path) => path,
        Err(status) => return status,
    };

    // The intermediate of a first link is created in the l2s directory: open
    // it first, as the C's l2s_* operations do (a configured directory that
    // can't be opened is the error they return).
    if state.l2s_configured() {
        if let Err(status) = state.open_l2s_dir() {
            return status;
        }
    }
    let l2s = state.l2s_directory.as_ref();
    let moved = match crate::move_and_symlink_path(&original, &link_target, l2s, &mut state.lost) {
        Ok(moved) => moved,
        Err(status) => return status,
    };

    for (from, to) in &moved.renames {
        let status = tracee.notify_rename(from, to);
        if status < 0 {
            return status;
        }
    }

    // The C voids the syscall once the extension made the link itself; an
    // ordinary symbolic link is copied without voiding it (its kernel
    // link(2) then fails on the name just created, as in the C).
    if moved.intermediate.is_empty() {
        return 0;
    }
    tracee.poke_reg(Reg::Result, 0);
    tracee.set_sysnum_void();
    0
}

/// `notify_extensions(tracee, SYSCALL_EXIT_END, 0, 0)`.
pub fn syscall_exit_end<T: SyscallTracee>(
    tracee: &mut T,
    config: &mut Config,
    state: &mut State,
) -> i32 {
    match Sysnum::from_number(tracee.get_sysnum(RegVersion::Original)) {
        Some(
            sysnum @ (Sysnum::fstatat64
            | Sysnum::newfstatat
            | Sysnum::stat64
            | Sysnum::lstat64
            | Sysnum::fstat64
            | Sysnum::stat
            | Sysnum::lstat
            | Sysnum::fstat),
        ) => handle_stat_exit(tracee, state, sysnum),
        Some(Sysnum::rename | Sysnum::renameat | Sysnum::renameat2 | Sysnum::unlink) => {
            forget_removed(tracee, config, state);
            0
        }
        Some(Sysnum::unlinkat) => {
            forget_removed(tracee, config, state);
            if tracee.peek_reg(RegVersion::Original, Reg::Arg3) & AT_REMOVEDIR != 0 {
                handle_rmdir_exit(tracee, state, Reg::Arg2);
            }
            0
        }
        Some(Sysnum::rmdir) => {
            handle_rmdir_exit(tracee, state, Reg::Arg1);
            0
        }
        Some(Sysnum::creat | Sysnum::open | Sysnum::openat | Sysnum::openat2) => {
            // Nothing to do unless this open was redirected to an l2s file at
            // the enter stage.
            if config.pending_link.is_empty() {
                return 0;
            }
            let result = tracee.peek_reg(RegVersion::Current, Reg::Result);
            if (result as i32) >= 0 {
                state
                    .fd_cache
                    .remember(tracee.pid(), result as i32, &config.pending_link);
            }
            config.pending_link.clear();
            0
        }
        Some(Sysnum::getdents | Sysnum::getdents64) => handle_getdents_exit(tracee, state),
        _ => 0,
    }
}

/// The stat-family case of the C's `handle_sysexit_end()`: report the link
/// count of the file a faked hard link stands for in the stat buffer the
/// kernel filled.
fn handle_stat_exit<T: SyscallTracee>(tracee: &mut T, state: &mut State, sysnum: Sysnum) -> i32 {
    let result = tracee.peek_reg(RegVersion::Current, Reg::Result);
    // Override only if the kernel's stat succeeded.
    if result != 0 {
        return 0;
    }

    let original: Vec<u8> = match sysnum {
        Sysnum::fstat64 | Sysnum::fstat => {
            let fd = tracee.peek_reg(RegVersion::Modified, Reg::Arg1) as i32;
            let mut path = Vec::new();
            match readlink_proc_pid_fd_host(tracee.pid(), fd, &mut path) {
                Ok(()) => crate::strip_deleted_suffix(&path).to_vec(),
                Err(status) => {
                    tracee.verbose(
                        3,
                        &format!("link2symlink: readlink_proc_pid_fd failed, status={status}"),
                    );
                    return 0;
                }
            }
        }
        _ => {
            let sysarg_path = match sysnum {
                Sysnum::fstatat64 | Sysnum::newfstatat => Reg::Arg2,
                _ => Reg::Arg1,
            };
            match read_c_string_at(tracee, RegVersion::Modified, sysarg_path) {
                Ok(path) => path,
                Err(status) => return status,
            }
        }
    };

    let name = last_name(&original);
    let statl = host_lstat(&original);

    if name.starts_with(PREFIX) {
        match statl {
            Some(stat) if is_symlink(stat.st_mode) => {
                return finish_from_intermediate(tracee, state, &original, sysnum);
            }
            _ => {
                // Not every file named like this is one of this extension:
                // only a final file has an intermediate that points to it.
                let Some(stat) = statl else {
                    return 0;
                };
                if !is_final_file(&original, &mut state.lost) {
                    return 0;
                }
                return finish_stat(tracee, &original, stat, sysnum);
            }
        }
    }

    // From here on, only a symbolic link may be a faked hard link.
    if !statl.is_some_and(|stat| is_symlink(stat.st_mode)) {
        return 0;
    }
    let intermediate = match read_chain_link(&original, &mut state.lost) {
        Ok(intermediate) => intermediate,
        Err(_) => return 0,
    };
    if !last_name(&intermediate).starts_with(PREFIX) {
        return 0;
    }
    finish_from_intermediate(tracee, state, &intermediate, sysnum)
}

/// The `intermediate_proc` part: the final file the intermediate points to,
/// stat()ed, then reported.
fn finish_from_intermediate<T: SyscallTracee>(
    tracee: &mut T,
    state: &mut State,
    intermediate: &[u8],
    sysnum: Sysnum,
) -> i32 {
    let final_path = match read_intermediate(intermediate, &mut state.lost) {
        Ok(final_path) => final_path,
        Err(_) => return 0,
    };
    match host_lstat(&final_path) {
        Some(final_stat) => finish_stat(tracee, &final_path, final_stat, sysnum),
        None => 0,
    }
}

/// The `final_proc_stat` part: the link count of `final_path` into the stat
/// buffer of the tracee.
fn finish_stat<T: SyscallTracee>(
    tracee: &mut T,
    final_path: &[u8],
    mut final_stat: libc::stat,
    sysnum: Sysnum,
) -> i32 {
    let link_count = get_link_count(final_path);
    if link_count < 0 {
        return 0;
    }
    final_stat.st_nlink = link_count as _;

    let sysarg_stat = match sysnum {
        Sysnum::fstatat64 | Sysnum::newfstatat => Reg::Arg3,
        _ => Reg::Arg2,
    };
    let address = tracee.peek_reg(RegVersion::Original, sysarg_stat);
    let bytes = stat_bytes(&final_stat);
    let size = if tracee.is_32on64_mode() {
        SIZEOF_RELEVANT_STRUCT_STAT
    } else {
        std::mem::size_of::<libc::stat>()
    };
    match tracee.write_data(address, &bytes[..size.min(bytes.len())]) {
        Ok(()) => 0,
        Err(status) => status,
    }
}

/// The C's `forget_removed_link(extension)`: decrement the count of the faked
/// hard link the syscall removed, once it returned.
fn forget_removed<T: SyscallTracee>(tracee: &mut T, config: &mut Config, state: &mut State) {
    if config.removed_link.removed_link.is_empty() {
        return;
    }
    let result = tracee.peek_reg(RegVersion::Current, Reg::Result) as i64;
    let removed = config.removed_link.clone();

    let in_l2s = state.path_is_in_l2s(&removed.removed_intermediate);
    if in_l2s {
        if let Err(status) = state.open_l2s_dir() {
            config.removed_link = RemovedLink::default();
            tracee.verbose(
                1,
                &format!(
                    "link2symlink: can't decrement the link count of \"{}\", status={status}",
                    String::from_utf8_lossy(&removed.removed_link)
                ),
            );
            return;
        }
    }
    let l2s = if in_l2s {
        state.l2s_directory.as_ref()
    } else {
        None
    };
    let status = crate::forget_removed_link(l2s, Some(&removed), result, &mut state.lost);
    if let Some(status) = status {
        tracee.verbose(
            1,
            &format!(
                "link2symlink: can't decrement the link count of \"{}\", status={status}",
                String::from_utf8_lossy(&removed.removed_link)
            ),
        );
    }
    config.removed_link = RemovedLink::default();
}

/// The C's `handle_rmdir_exit(tracee, sysarg)`.
fn handle_rmdir_exit<T: SyscallTracee>(tracee: &mut T, state: &mut State, sysarg: Reg) {
    let result = tracee.peek_reg(RegVersion::Current, Reg::Result) as i32;
    // POSIX allows EEXIST too.
    if result != ENOTEMPTY && result != EEXIST {
        return;
    }
    // The first argument is overwritten by the result on some architectures,
    // hence MODIFIED.
    let path = match read_path_at(tracee, RegVersion::Modified, sysarg) {
        Ok(path) => path,
        Err(_) => return,
    };

    struct Host<'a, 'b, T: SyscallTracee> {
        tracee: &'a mut T,
        state: &'b mut State,
    }

    impl<T: SyscallTracee> RemoveHost for Host<'_, '_, T> {
        fn is_l2s_directory(&mut self, path: &[u8]) -> bool {
            use std::os::unix::fs::MetadataExt;
            let value = self.state.l2s_value().to_vec();
            if value.is_empty() {
                return false;
            }
            let (Ok(statd), Ok(statl)) = (
                std::fs::metadata(std::ffi::OsStr::from_bytes(path)),
                std::fs::metadata(std::ffi::OsStr::from_bytes(&value)),
            ) else {
                return false;
            };
            statd.dev() == statl.dev() && statd.ino() == statl.ino()
        }

        fn is_internal_file(&mut self, path: &[u8], dtype: u8) -> bool {
            crate::is_internal_file(path, dtype, &mut self.state.lost)
        }

        fn unlink_entry(&mut self, path: &[u8]) -> c_int {
            match std::fs::remove_file(std::ffi::OsStr::from_bytes(path)) {
                Ok(()) => {
                    // The C notifies the extensions of every l2s file it
                    // removed, so their own chains are forgotten too.
                    if is_l2s_file(path) {
                        let _ = self.tracee.notify_unlink(path);
                    }
                    0
                }
                Err(error) => -(error.raw_os_error().unwrap_or(5)),
            }
        }

        fn rmdir(&mut self, path: &[u8]) -> c_int {
            match std::fs::remove_dir(std::ffi::OsStr::from_bytes(path)) {
                Ok(()) => 0,
                Err(error) => -(error.raw_os_error().unwrap_or(5)),
            }
        }
    }

    let decision = {
        let mut host = Host { tracee, state };
        link2symlink_rmdir_exit(&mut host, result, &path)
    };
    if let Some(status) = decision.result {
        tracee.poke_reg(Reg::Result, status as u64);
    }
}

/// The C's `handle_getdents_exit(tracee)`: rewrite the listing, reissue it
/// when every entry was left out, and write the kept records back.
fn handle_getdents_exit<T: SyscallTracee>(tracee: &mut T, state: &mut State) -> i32 {
    let status = tracee.peek_reg(RegVersion::Current, Reg::Result) as i32;
    if status <= 0 {
        return 0;
    }
    let length = status as usize;

    // Another extension -- hidden_files -- already asked for this syscall to
    // be made again: these entries are going to be replaced.
    if tracee.has_chained_syscalls() {
        return 0;
    }

    let fd = tracee.peek_reg(RegVersion::Original, Reg::Arg1) as i32;
    let address = tracee.peek_reg(RegVersion::Original, Reg::Arg2);
    let dirent64 = tracee.get_sysnum(RegVersion::Original) == Sysnum::getdents64 as i32;

    let buffer = match tracee.read_data(address, length) {
        Ok(buffer) => buffer,
        Err(_) => return 0,
    };

    // sizeof_word(tracee): half the host word for a 32-bit tracee.
    let word = std::mem::size_of::<usize>();
    let word_size = if tracee.is_32on64_mode() {
        word / 2
    } else {
        word
    };
    let rewrite = {
        struct Host<'a, 'b, T: SyscallTracee> {
            tracee: &'a mut T,
            state: &'b mut State,
        }
        impl<T: SyscallTracee> GetdentsHost for Host<'_, '_, T> {
            fn directory_of_fd(&mut self, fd: i32) -> Result<Vec<u8>, i32> {
                let mut path = Vec::new();
                readlink_proc_pid_fd_host(self.tracee.pid(), fd, &mut path)?;
                Ok(path)
            }
            fn is_internal_file(&mut self, path: &[u8], dtype: u8) -> bool {
                crate::is_internal_file(path, dtype, &mut self.state.lost)
            }
            fn faked_hard_link_type(&mut self, path: &[u8]) -> Result<u8, i32> {
                let in_l2s = self.state.prepare_l2s_entry(path)?;
                // Split borrow: the directory is opened by now.
                let l2s = if in_l2s {
                    self.state.l2s_directory.as_ref()
                } else {
                    None
                };
                let lost = &mut self.state.lost;
                get_faked_hard_link_type(path, l2s, lost)
            }
        }
        let mut host = Host { tracee, state };
        rewrite_getdents(&mut host, &buffer, fd, dirent64, word_size)
    };

    if rewrite.first_modified == length {
        return 0;
    }

    if rewrite.kept == 0 {
        // A result of 0 would mean the end of the directory: make it again.
        let args = [
            tracee.peek_reg(RegVersion::Original, Reg::Arg1),
            tracee.peek_reg(RegVersion::Original, Reg::Arg2),
            tracee.peek_reg(RegVersion::Original, Reg::Arg3),
            0,
            0,
            0,
        ];
        let sysnum = tracee.get_sysnum(RegVersion::Original);
        let status = tracee.register_chained_syscall(sysnum, args);
        if status < 0 {
            tracee.verbose(
                1,
                &format!("link2symlink: can't list the directory further, status={status}"),
            );
        }
        return 0;
    }

    // Only from the first byte that changed.
    if rewrite.kept > rewrite.first_modified
        && tracee
            .write_data(
                address + rewrite.first_modified as u64,
                &rewrite.buffer[rewrite.first_modified..rewrite.kept],
            )
            .is_err()
    {
        return 0;
    }

    if rewrite.kept != length {
        tracee.poke_reg(Reg::Result, rewrite.kept as u64);
    }
    0
}

/// `notify_extensions(tracee, SYSCALL_CHAINED_EXIT, 0, 0)`.
pub fn syscall_chained_exit<T: SyscallTracee>(
    tracee: &mut T,
    config: &mut Config,
    state: &mut State,
) -> i32 {
    let sysnum = tracee.get_sysnum(RegVersion::Original);
    let chained_sysnum = tracee.get_sysnum(RegVersion::Current);

    // hidden_files reissues getdents(2), with the same arguments, when it hid
    // every entry it returned.
    if (sysnum == Sysnum::getdents as i32 || sysnum == Sysnum::getdents64 as i32)
        && chained_sysnum == sysnum
    {
        return handle_getdents_exit(tracee, state);
    }

    // fake_id0 emulates fstat(2) with a readlinkat(2) and a chained fstatat(2)
    // of its target.
    if (sysnum == Sysnum::fstat as i32 || sysnum == Sysnum::fstat64 as i32)
        && (chained_sysnum == Sysnum::fstatat64 as i32
            || chained_sysnum == Sysnum::newfstatat as i32)
    {
        return syscall_exit_end(tracee, config, state);
    }
    0
}

/// `notify_extensions(tracee, GUEST_PATH, result, user_path)`: a new path is
/// about to be canonicalized.
pub fn guest_path(config: &mut Config, state: &mut State) {
    config.dereferenced_link.clear();
    state.final_host_path.translating = true;
    state.final_host_path.known = false;
}

/// `notify_extensions(tracee, HOST_PATH, host_path, &access)`.
pub fn host_path(
    state: &mut State,
    host_path: &[u8],
    is_final: bool,
    lstat_is_symlink: Option<bool>,
) {
    state
        .final_host_path
        .remember(host_path, is_final, lstat_is_symlink);
}

/// `notify_extensions(tracee, SYMLINK_DEREFERENCED, host_path, content)`: the
/// content is repaired in place, as the C's `repair_chain_link()` does.
pub fn symlink_dereferenced(
    config: &mut Config,
    state: &mut State,
    link: &[u8],
    content: &mut Vec<u8>,
) {
    let in_l2s = state.prepare_l2s_entry(content).unwrap_or_default();
    let l2s = if in_l2s {
        state.l2s_directory.as_ref()
    } else {
        None
    };
    let repaired = crate::repair_chain_link(link, content, l2s, &mut state.lost);
    *content = repaired;
    if let Some(dereferenced) = remember_dereferenced_link(link, content) {
        config.dereferenced_link = dereferenced;
    }
}

/// `notify_extensions(tracee, STATX_SYSCALL, &state, 0)`: `link2symlink_handle_statx()`,
/// the link count of a faked hard link in the statx buffer.
pub fn statx(state: &mut State, statx_state: &mut statx_rs::StatxState) {
    let in_l2s = state
        .prepare_l2s_entry(&statx_state.host_path)
        .unwrap_or_default();
    let l2s = if in_l2s {
        state.l2s_directory.as_ref()
    } else {
        None
    };
    let host_path = statx_state.host_path.clone();
    let _ = l2s;
    crate::handle_statx(statx_state, &host_path, &mut state.lost);
}

/// What [`translated_path`] asks the caller to do.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct TranslatedPath {
    /// The path the syscall uses (the C's result, rewritten in place).
    pub path: Vec<u8>,
    /// The faked hard link an open(2)-like syscall opened, to be remembered
    /// for the exit stage (`config->pending_link`).
    pub pending_link: Option<Vec<u8>>,
    /// Whether the exit stage has to be intercepted
    /// (`tracee->sysexit_pending = true`).
    pub sysexit_pending: bool,
}

/// `notify_extensions(tracee, TRANSLATED_PATH, result, 0)`: the translation
/// succeeded, `path` is its result, which the C rewrites in place.
///
/// `sysnum` is the syscall being processed, `skip_due_to_f2fs_bug` the answer
/// of `should_skip_file_access_due_to_f2fs_bug()` for the path.
pub fn translated_path(
    config: &mut Config,
    state: &mut State,
    path: &[u8],
    sysnum: Sysnum,
    skip_due_to_f2fs_bug: bool,
) -> TranslatedPath {
    let mut answer = TranslatedPath {
        path: path.to_vec(),
        ..TranslatedPath::default()
    };

    let translated = {
        let final_host_path = &mut state.final_host_path;
        let lost = &mut state.lost;
        crate::translated_path(final_host_path, path, sysnum, skip_due_to_f2fs_bug, lost)
    };
    answer.path = translated.path;
    if let Some(link) = translated.dereferenced_link {
        config.dereferenced_link = link;
    }

    if translated.opened {
        let dereferenced = config.dereferenced_link.clone();
        let dereferenced = (!dereferenced.is_empty()).then_some(dereferenced.as_slice());
        let pending = {
            let lost = &mut state.lost;
            crate::remember_opened_link(&answer.path, dereferenced, lost)
        };
        if let Some(pending) = pending {
            answer.pending_link = Some(pending.pending_link);
            answer.sysexit_pending = pending.sysexit_pending;
        }
    }
    answer
}

#[cfg(test)]
mod callback_tests {
    use super::*;
    use crate::is_l2s_file;

    /// A tracee with a memory, the three register banks and the fields the
    /// handlers touch.
    #[derive(Default)]
    struct FakeTracee {
        memory: Vec<u8>,
        original: [u64; 13],
        current: [u64; 13],
        modified: [u64; 13],
        voided: bool,
        chained: bool,
        restart: bool,
        renames: Vec<(Vec<u8>, Vec<u8>)>,
        unlinks: Vec<Vec<u8>>,
        written: Vec<(u64, Vec<u8>)>,
        chained_registered: Vec<(i32, [u64; 6])>,
    }

    impl FakeTracee {
        /// Writes `bytes` plus a NUL at a fresh address, and returns it.
        fn alloc(&mut self, bytes: &[u8]) -> u64 {
            let address = self.memory.len() as u64;
            self.memory.extend_from_slice(bytes);
            self.memory.push(0);
            address
        }

        fn alloc_data(&mut self, bytes: &[u8]) -> u64 {
            let address = self.memory.len() as u64;
            self.memory.extend_from_slice(bytes);
            address
        }
    }

    impl SyscallTracee for FakeTracee {
        fn peek_reg(&mut self, version: RegVersion, reg: Reg) -> u64 {
            let index = reg as usize;
            match version {
                RegVersion::Original => self.original[index],
                RegVersion::Current => self.current[index],
                RegVersion::Modified => self.modified[index],
                RegVersion::OriginalSeccompRewrite => self.original[index],
            }
        }

        fn poke_reg(&mut self, reg: Reg, value: u64) {
            self.current[reg as usize] = value;
        }

        fn get_sysnum(&mut self, version: RegVersion) -> i32 {
            self.peek_reg(version, Reg::Num) as i32
        }

        fn set_sysnum_void(&mut self) {
            self.voided = true;
        }

        fn read_string(&mut self, address: u64, max: usize) -> Result<Vec<u8>, i32> {
            let start = address as usize;
            if start >= self.memory.len() {
                return Err(-14); // -EFAULT
            }
            let rest = &self.memory[start..];
            let length = rest
                .iter()
                .position(|&c| c == 0)
                .map_or(max.min(rest.len()), |position| position + 1);
            Ok(rest[..length].to_vec())
        }

        fn read_path(&mut self, address: u64) -> Result<Vec<u8>, i32> {
            let string = self.read_string(address, 4096)?;
            if string.len() >= 4096 {
                return Err(-36);
            }
            Ok(string[..string.len().saturating_sub(1)].to_vec())
        }

        fn read_data(&mut self, address: u64, size: usize) -> Result<Vec<u8>, i32> {
            let start = address as usize;
            match self.memory.get(start..start + size) {
                Some(data) => Ok(data.to_vec()),
                None => Err(-14),
            }
        }

        fn write_data(&mut self, address: u64, data: &[u8]) -> Result<(), i32> {
            let start = address as usize;
            match self.memory.get_mut(start..start + data.len()) {
                Some(target) => {
                    target.copy_from_slice(data);
                    self.written.push((address, data.to_vec()));
                    Ok(())
                }
                None => Err(-14),
            }
        }

        fn pid(&self) -> i32 {
            std::process::id() as i32
        }

        fn is_32on64_mode(&self) -> bool {
            false
        }

        fn verbose(&mut self, _level: i32, _message: &str) {}

        fn has_chained_syscalls(&mut self) -> bool {
            self.chained
        }

        fn register_chained_syscall(&mut self, sysnum: i32, args: [u64; 6]) -> i32 {
            self.chained_registered.push((sysnum, args));
            0
        }

        fn restart_to_sysexit(&mut self) {
            self.restart = true;
        }

        fn notify_rename(&mut self, from: &[u8], to: &[u8]) -> i32 {
            self.renames.push((from.to_vec(), to.to_vec()));
            0
        }

        fn notify_unlink(&mut self, path: &[u8]) -> i32 {
            self.unlinks.push(path.to_vec());
            0
        }
    }

    /// A fresh directory under the system temporary one, removed on drop.
    struct TempTree(std::path::PathBuf);

    impl TempTree {
        fn new() -> TempTree {
            static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            let unique = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let path =
                std::env::temp_dir().join(format!("l2s-callback-{}-{unique}", std::process::id()));
            std::fs::create_dir_all(&path).unwrap();
            TempTree(path)
        }

        fn bytes(&self, name: &str) -> Vec<u8> {
            use std::os::unix::ffi::OsStrExt;
            let mut path = self.0.as_os_str().as_bytes().to_vec();
            path.push(b'/');
            path.extend_from_slice(name.as_bytes());
            path
        }
    }

    impl Drop for TempTree {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// The enter-end of a link(2) whose arguments are the two paths.
    fn link_enter_end(tree: &TempTree, source: &str, target: &str) -> FakeTracee {
        let mut tracee = FakeTracee::default();
        let source = tracee.alloc(&tree.bytes(source));
        let target = tracee.alloc(&tree.bytes(target));
        tracee.original[Reg::Num as usize] = Sysnum::link as u64;
        tracee.current[Reg::Num as usize] = Sysnum::link as u64;
        tracee.current[Reg::Arg1 as usize] = source;
        tracee.current[Reg::Arg2 as usize] = target;
        tracee
    }

    #[test]
    fn the_link_syscall_is_turned_into_a_symlink_chain() {
        let tree = TempTree::new();
        std::fs::write(tree.0.join("a"), b"data").unwrap();
        let mut tracee = link_enter_end(&tree, "a", "b");
        let mut config = Config::default();
        let mut state = State::default();

        assert_eq!(
            syscall_enter_end(&mut tracee, &mut config, &mut state, 0),
            0
        );

        // The syscall was answered by the extension.
        assert!(tracee.voided);
        assert_eq!(tracee.current[Reg::Result as usize], 0);

        // The rename of the original to the final file was reported, and
        // the chain resolves to the content (read through it, as lstat of a
        // faked hard link is reported as its file's, by this extension or a
        // nested one).
        let a = tree.bytes("a");
        let b = tree.bytes("b");
        assert_eq!(tracee.renames.len(), 1);
        assert_eq!(tracee.renames[0].0, a);
        let final_path = &tracee.renames[0].1;
        assert!(is_l2s_file(final_path));
        assert_eq!(get_link_count(final_path), 2);
        assert_eq!(
            std::fs::read(std::ffi::OsStr::from_bytes(final_path)).unwrap(),
            b"data"
        );
        assert_eq!(
            std::fs::read(std::ffi::OsStr::from_bytes(&b)).unwrap(),
            b"data"
        );
        assert_eq!(
            std::fs::read(std::ffi::OsStr::from_bytes(&a)).unwrap(),
            b"data"
        );
    }

    #[test]
    fn the_final_stat_carries_the_count_of_its_name() {
        let tree = TempTree::new();
        // A final file name: <PREFIX><name><NNNN>.<count>.
        let final_path = tree.bytes(".l2s.file0001.0007");
        std::fs::write(std::ffi::OsStr::from_bytes(&final_path), b"data").unwrap();

        let mut tracee = FakeTracee::default();
        let stat_buffer = tracee.alloc_data(&vec![0u8; std::mem::size_of::<libc::stat>()]);
        tracee.original[Reg::Arg2 as usize] = stat_buffer;
        let final_stat = host_lstat(&final_path).unwrap();
        assert_eq!(
            finish_stat(&mut tracee, &final_path, final_stat, Sysnum::lstat),
            0
        );

        let written = &tracee.memory[stat_buffer as usize..];
        let nlink_offset = std::mem::offset_of!(libc::stat, st_nlink);
        let nlink = u64::from_ne_bytes(
            written[nlink_offset..nlink_offset + std::mem::size_of::<u64>()]
                .try_into()
                .unwrap(),
        );
        assert_eq!(nlink, 7);
        // The rest of the stat is the file's, unchanged.
        let mode_offset = std::mem::offset_of!(libc::stat, st_mode);
        let mode = u32::from_ne_bytes(written[mode_offset..mode_offset + 4].try_into().unwrap());
        assert_eq!(mode, final_stat.st_mode);
    }

    #[test]
    fn the_path_events_follow_one_translation() {
        let tree = TempTree::new();
        let file = tree.bytes("file");
        std::fs::write(std::ffi::OsStr::from_bytes(&file), b"data").unwrap();

        // GUEST_PATH starts a translation and forgets the last dereference.
        let mut config = Config {
            dereferenced_link: b"/stale".to_vec(),
            ..Config::default()
        };
        let mut state = State::default();
        guest_path(&mut config, &mut state);
        assert!(config.dereferenced_link.is_empty());
        assert!(state.final_host_path.translating);
        assert!(!state.final_host_path.known);

        // HOST_PATH remembers the final component's lstat result.
        host_path(&mut state, &file, true, Some(true));
        assert!(state.final_host_path.known);
        assert!(state.final_host_path.is_symlink);

        // A non-final component is not remembered.
        host_path(&mut state, b"/other", false, Some(false));
        assert_eq!(state.final_host_path.path, file);

        // A plain path is not a faked hard link: TRANSLATED_PATH keeps it
        // and ends the translation.
        let translated = translated_path(&mut config, &mut state, &file, Sysnum::open, false);
        assert_eq!(translated.path, file);
        assert!(!state.final_host_path.translating);
    }
}
