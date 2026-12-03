//! Port of `tracee/statx.c`: emulate statx(2) with [l]stat(2) when the
//! kernel does not support it.

#![allow(dead_code, non_snake_case)]

use std::os::raw::c_int;

use crate::compat::{Word, AT_EMPTY_PATH, AT_FDCWD, AT_SYMLINK_NOFOLLOW, PATH_MAX};
use crate::extension::{notify_extensions, Event};
use crate::mem::{read_data, read_string, write_data};
use crate::path::{readlink_proc_pid_fd, translate_path};
use crate::reg::{peek_reg, RegVersion, SYSARG_1, SYSARG_2, SYSARG_3, SYSARG_4, SYSARG_5,
    SYSARG_RESULT};
use crate::syscall::syscall::read_path;
use crate::tracee::Tracee;

/// `struct statx_syscall_state` of `tracee/statx.h`.
#[repr(C)]
pub struct StatxSyscallState {
    pub statx_buf: libc::statx,
    pub updated_stats: bool,
    pub host_path: [u8; PATH_MAX],
}

/// `handle_statx_syscall()`.
pub fn handle_statx_syscall(tracee: &mut Tracee, from_sigsys: bool) -> c_int {
    let reg_version = if from_sigsys {
        RegVersion::Current
    } else {
        RegVersion::Original
    };

    let mut state: StatxSyscallState = unsafe { std::mem::zeroed() };

    if !from_sigsys {
        let result = peek_reg(tracee, RegVersion::Current, SYSARG_RESULT) as c_int;
        if result < 0 && result != -libc::ENOSYS && result != -libc::EPERM {
            return result;
        }
    }

    let kernel_succeeded =
        !from_sigsys && peek_reg(tracee, RegVersion::Current, SYSARG_RESULT) == 0;

    let flags = peek_reg(tracee, reg_version, SYSARG_3);
    let do_lstat = (flags & AT_SYMLINK_NOFOLLOW as Word) != 0;
    let mask = peek_reg(tracee, reg_version, SYSARG_4);
    let mask32 = mask as u32;
    let mut guest_path = [0u8; PATH_MAX];
    let status = read_string(
        tracee,
        guest_path.as_mut_ptr(),
        peek_reg(tracee, reg_version, SYSARG_2),
        PATH_MAX as Word,
    );
    if status < 0 {
        return status;
    }

    let dirfd = peek_reg(tracee, reg_version, SYSARG_1) as c_int;
    let mut do_fstat = false;

    let status = if status == 0 {
        return -libc::EFAULT;
    } else if status == 1 {
        if (flags & AT_EMPTY_PATH as Word) == 0 {
            return -libc::ENOENT;
        }
        if dirfd == AT_FDCWD {
            if kernel_succeeded {
                let mut buf = state.host_path.to_vec();
                let s = read_path(tracee, &mut buf, peek_reg(tracee, RegVersion::Modified, SYSARG_2));
                if s >= 0 {
                    state.host_path[..buf.len().min(PATH_MAX)].copy_from_slice(&buf[..buf.len().min(PATH_MAX)]);
                }
                s
            } else {
                match translate_path(tracee, AT_FDCWD, b".", !do_lstat) {
                    Ok(path) => {
                        state.host_path[..path.len().min(PATH_MAX)].copy_from_slice(&path[..path.len().min(PATH_MAX)]);
                        0
                    }
                    Err(e) => -e,
                }
            }
        } else {
            let mut link: Vec<u8> = Vec::new();
            let s = readlink_proc_pid_fd(tracee.pid, dirfd, &mut link);
            if s >= 0 {
                let len = link.len().min(PATH_MAX);
                state.host_path[..len].copy_from_slice(&link[..len]);
            }
            do_fstat = true;
            s
        }
    } else {
        if status >= PATH_MAX as c_int {
            return -libc::ENAMETOOLONG;
        }
        let guest = cstr(&guest_path).to_vec();
        if kernel_succeeded {
            let mut buf = state.host_path.to_vec();
            let s = read_path(tracee, &mut buf, peek_reg(tracee, RegVersion::Modified, SYSARG_2));
            if s >= 0 {
                state.host_path[..buf.len().min(PATH_MAX)].copy_from_slice(&buf[..buf.len().min(PATH_MAX)]);
            }
            s
        } else {
            match translate_path(tracee, dirfd, &guest, !do_lstat) {
                Ok(path) => {
                    state.host_path[..path.len().min(PATH_MAX)].copy_from_slice(&path[..path.len().min(PATH_MAX)]);
                    0
                }
                Err(e) => -e,
            }
        }
    };
    if status < 0 {
        return status;
    }

    let mut stat_buf: libc::stat = unsafe { std::mem::zeroed() };
    if !kernel_succeeded {
        let host = cstr(&state.host_path).to_vec();
        let rc = if do_fstat {
            let mut link = [0u8; 32];
            let text = format!("/proc/{}/fd/{}\0", tracee.pid, dirfd);
            let n = text.len().min(link.len());
            link[..n].copy_from_slice(&text.as_bytes()[..n]);
            unsafe { libc::stat(link.as_ptr() as *const libc::c_char, &mut stat_buf) }
        } else if do_lstat {
            unsafe { libc::lstat(host.as_ptr() as *const libc::c_char, &mut stat_buf) }
        } else {
            unsafe { libc::stat(host.as_ptr() as *const libc::c_char, &mut stat_buf) }
        };
        if rc < 0 {
            let e = crate::mem::errno();
            return if e != 0 { -e } else { -libc::EPERM };
        }

        state.statx_buf.stx_mask = mask32 & (
            libc::STATX_TYPE | libc::STATX_MODE | libc::STATX_NLINK | libc::STATX_UID
            | libc::STATX_GID | libc::STATX_ATIME | libc::STATX_MTIME | libc::STATX_CTIME
            | libc::STATX_INO | libc::STATX_SIZE | libc::STATX_BLOCKS | libc::STATX_BTIME
        );
        state.statx_buf.stx_blksize = stat_buf.st_blksize as u32;
        if mask32 & (libc::STATX_TYPE | libc::STATX_MODE) != 0 {
            state.statx_buf.stx_mode = stat_buf.st_mode as u16;
        }
        if mask32 & libc::STATX_NLINK != 0 {
            state.statx_buf.stx_nlink = stat_buf.st_nlink as u32;
        }
        if mask32 & libc::STATX_UID != 0 {
            state.statx_buf.stx_uid = stat_buf.st_uid;
        }
        if mask32 & libc::STATX_GID != 0 {
            state.statx_buf.stx_gid = stat_buf.st_gid;
        }
        if mask32 & libc::STATX_ATIME != 0 {
            state.statx_buf.stx_atime.tv_sec = stat_buf.st_atime as i64;
            state.statx_buf.stx_atime.tv_nsec = stat_buf.st_atime_nsec as u32;
        }
        if mask32 & libc::STATX_MTIME != 0 {
            state.statx_buf.stx_mtime.tv_sec = stat_buf.st_mtime as i64;
            state.statx_buf.stx_mtime.tv_nsec = stat_buf.st_mtime_nsec as u32;
        }
        if mask32 & libc::STATX_CTIME != 0 {
            state.statx_buf.stx_ctime.tv_sec = stat_buf.st_ctime as i64;
            state.statx_buf.stx_ctime.tv_nsec = stat_buf.st_ctime_nsec as u32;
        }
        if mask32 & libc::STATX_INO != 0 {
            state.statx_buf.stx_ino = stat_buf.st_ino;
        }
        if mask32 & libc::STATX_SIZE != 0 {
            state.statx_buf.stx_size = stat_buf.st_size as u64;
        }
        if mask32 & libc::STATX_BLOCKS != 0 {
            state.statx_buf.stx_blocks = stat_buf.st_blocks as u64;
        }
        if mask32 & libc::STATX_BTIME != 0 {
            state.statx_buf.stx_btime.tv_sec = stat_buf.st_ctime as i64;
            state.statx_buf.stx_btime.tv_nsec = stat_buf.st_ctime_nsec as u32;
        }
        state.statx_buf.stx_rdev_major = { libc::major(stat_buf.st_rdev as libc::dev_t) } as u32;
        state.statx_buf.stx_rdev_minor = { libc::minor(stat_buf.st_rdev as libc::dev_t) } as u32;
        state.updated_stats = true;
    } else {
        let status = read_data(
            tracee,
            &mut state.statx_buf as *mut libc::statx as *mut u8,
            peek_reg(tracee, RegVersion::Original, SYSARG_5),
            std::mem::size_of::<libc::statx>() as Word,
        );
        if status < 0 {
            return status;
        }
    }

    let status = notify_extensions(tracee, Event::StatxSyscall(&mut state));
    if status < 0 {
        return status;
    }

    if state.updated_stats {
        let status = write_data(
            tracee,
            peek_reg(tracee, RegVersion::Current, SYSARG_5),
            &state.statx_buf as *const libc::statx as *const u8,
            std::mem::size_of::<libc::statx>() as Word,
        );
        if status < 0 {
            return status;
        }
    }
    0
}

fn cstr(bytes: &[u8]) -> &[u8] {
    let len = bytes.iter().position(|&c| c == 0).unwrap_or(bytes.len());
    &bytes[..len]
}
