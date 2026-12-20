//! Port of `tracee/statx.c`: handling of the `statx(2)` syscall, which
//! pre-dates some kernels and may be filtered through `seccomp`, so PRoot can
//! see it through a `SIGSYS` instead of a regular syscall stop.
//!
//! The logic is ported: the guest path is translated, then either the
//! kernel's answer is kept (only the path translation was missing) or
//! `[l]stat()` is called and its `struct stat` translated into `struct
//! statx`.  The C's `Tracee`/`mem`/`path` calls are behind
//! [`StatxContext`], and the host `stat` family behind [`Metadata`].

/// `PATH_MAX`.
pub const PATH_MAX: usize = 4096;

/// `AT_FDCWD`.
pub const AT_FDCWD: i32 = -100;
/// `AT_SYMLINK_NOFOLLOW`.
pub const AT_SYMLINK_NOFOLLOW: u64 = 0x100;
/// `AT_EMPTY_PATH`.
pub const AT_EMPTY_PATH: u64 = 0x1000;

/// `AT_FDCWD` as a `dirfd` argument (`long` in the C).
pub const AT_FDCWD_ARG: u64 = AT_FDCWD as i64 as u64;

/// `errno` values used by statx.c.
pub mod errno {
    pub const ENOENT: i32 = 2;
    pub const EFAULT: i32 = 14;
    pub const EPERM: i32 = 1;
    pub const ENAMETOOLONG: i32 = 36;
    pub const ENOSYS: i32 = 38;
}

/// The `STATX_*` bits of `stx_mask` (Linux `stat.h`).
pub mod statx_mask {
    pub const TYPE: u32 = 0x0000_0001;
    pub const MODE: u32 = 0x0000_0002;
    pub const NLINK: u32 = 0x0000_0004;
    pub const UID: u32 = 0x0000_0008;
    pub const GID: u32 = 0x0000_0010;
    pub const ATIME: u32 = 0x0000_0020;
    pub const MTIME: u32 = 0x0000_0040;
    pub const CTIME: u32 = 0x0000_0080;
    pub const INO: u32 = 0x0000_0100;
    pub const SIZE: u32 = 0x0000_0200;
    pub const BLOCKS: u32 = 0x0000_0400;
    pub const BTIME: u32 = 0x0000_0800;
}

/// `struct statx_timestamp`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StatxTimestamp {
    pub tv_sec: i64,
    pub tv_nsec: u32,
}

/// `struct statx` (`linux/stat.h`), as far as statx.c fills it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Statx {
    pub stx_mask: u32,
    pub stx_blksize: u32,
    pub stx_attributes: u64,
    pub stx_nlink: u32,
    pub stx_uid: u32,
    pub stx_gid: u32,
    pub stx_mode: u16,
    pub stx_ino: u64,
    pub stx_size: u64,
    pub stx_blocks: u64,
    pub stx_attributes_mask: u64,
    pub stx_atime: StatxTimestamp,
    pub stx_btime: StatxTimestamp,
    pub stx_ctime: StatxTimestamp,
    pub stx_mtime: StatxTimestamp,
    pub stx_rdev_major: u32,
    pub stx_rdev_minor: u32,
    pub stx_dev_major: u32,
    pub stx_dev_minor: u32,
    pub stx_mnt_id: u64,
    pub stx_dio_mem_align: u32,
    pub stx_dio_offset_align: u32,
}

/// `struct stat` (`sys/stat.h`), the fields statx.c reads.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stat {
    pub st_dev: u64,
    pub st_ino: u64,
    pub st_mode: u32,
    pub st_nlink: u64,
    pub st_uid: u32,
    pub st_gid: u32,
    pub st_rdev: u64,
    pub st_size: i64,
    pub st_blksize: i64,
    pub st_blocks: i64,
    pub st_atime_sec: i64,
    pub st_atime_nsec: i64,
    pub st_mtime_sec: i64,
    pub st_mtime_nsec: i64,
    pub st_ctime_sec: i64,
    pub st_ctime_nsec: i64,
}

/// `struct statx_syscall_state` of the C: the statx buffer being built and
/// whether it was updated.
#[derive(Clone, Debug, Default)]
pub struct StatxState {
    /// The host path statx() was asked for, once the call translated it:
    /// the extensions read their meta files from it.
    pub host_path: Vec<u8>,
    pub statx_buf: Statx,
    pub updated_stats: bool,
}

/// The registers statx.c reads.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RegArg {
    /// `SYSARG_1`: the dirfd.
    Sysarg1,
    /// `SYSARG_2`: the guest path.
    Sysarg2,
    /// `SYSARG_3`: the flags.
    Sysarg3,
    /// `SYSARG_4`: the requested mask.
    Sysarg4,
    /// `SYSARG_5`: the `struct statx` buffer.
    Sysarg5,
    /// `SYSARG_RESULT`: the kernel's answer.
    Result,
}

/// What [`handle_statx_syscall`] needs from the C's `Tracee`.
pub trait StatxContext {
    /// `peek_reg(tracee, version, arg)`: `original` selects the ORIGINAL
    /// register bank, otherwise CURRENT.
    fn peek_reg(&self, original: bool, arg: RegArg) -> u64;
    /// `read_string(tracee, dst, src, max)`: copies at most `max` bytes of
    /// the guest string at `src`; returns its length including the
    /// terminating NUL (as the C), or -errno.
    fn read_string(&mut self, src: u64, max: usize) -> Result<Vec<u8>, i32>;
    /// `read_path(tracee, dst, src)`: the translated path the kernel wrote.
    fn read_path(&mut self, src: u64) -> Result<Vec<u8>, i32>;
    /// `translate_path(tracee, dst, dirfd, guest_path, deref_final)`.
    fn translate_path(
        &mut self,
        dirfd: i32,
        guest_path: &[u8],
        deref_final: bool,
    ) -> Result<Vec<u8>, i32>;
    /// `readlink_proc_pid_fd(pid, fd, path)`.
    fn readlink_proc_pid_fd(&mut self, fd: i32) -> Result<Vec<u8>, i32>;
    /// The tracee's pid, for the `/proc/<pid>/...` paths the C builds.
    fn tracee_pid(&self) -> i32;
    /// `read_data(tracee, &state.statx_buf, src, sizeof(struct statx))`.
    fn read_data(&mut self, src: u64, size: usize) -> Result<Vec<u8>, i32>;
    /// `write_data(tracee, dst, &state.statx_buf, sizeof(state.statx_buf))`.
    fn write_data(&mut self, dst: u64, data: &[u8]) -> Result<(), i32>;
    /// `notify_extensions(tracee, STATX_SYSCALL, &state, 0)`: extensions
    /// may modify `state.statx_buf` and `state.updated_stats`.
    fn notify_extensions(&mut self, state: &mut StatxState) -> Result<(), i32>;
}

/// The host `stat` family.
pub trait Metadata {
    /// `stat(path, &buf)`.
    fn stat(&mut self, path: &[u8]) -> Result<Stat, i32>;
    /// `lstat(path, &buf)`.
    fn lstat(&mut self, path: &[u8]) -> Result<Stat, i32>;
}

/// Port of `int fake_id0_handle_statx_syscall(Tracee *tracee, Config *config,
/// uintptr_t statx_state_raw)` (`extension/fake_id0/stat.c`), the part that
/// does not touch the tracee's memory: what a meta file (or the host owner)
/// makes of the statx buffer.
///
/// `meta` is `Some((mode, uid, gid))` when `belongs_to_guestfs()` and the
/// meta file exists (its content, see `read_meta_file()`), `None`
/// otherwise; `host_uid`/`host_gid` are `get_host_uid()`/`get_host_gid()`;
/// `suid`/`sgid` are `config->suid`/`config->sgid`.
///
/// Returns whether the buffer was updated.
pub fn fake_id0_handle_statx(
    statx_buf: &mut Statx,
    meta: Option<(u32, u32, u32)>,
    host_uid: u32,
    host_gid: u32,
    suid: u32,
    sgid: u32,
) -> bool {
    use statx_mask as m;

    const S_IFMT: u16 = 0o170000;
    const SET_ID_AND_STICKY: u16 = 0o7000;

    let mut updated_stats = false;

    // Report what the meta file says, as stat(2) does.
    if let Some((mode, uid, gid)) = meta {
        if statx_buf.stx_mask & m::MODE != 0 {
            statx_buf.stx_mode = mode as u16 | (statx_buf.stx_mode & (S_IFMT | SET_ID_AND_STICKY));
        }
        if statx_buf.stx_mask & m::UID != 0 {
            statx_buf.stx_uid = uid;
        }
        if statx_buf.stx_mask & m::GID != 0 {
            statx_buf.stx_gid = gid;
        }
        return true;
    }

    if statx_buf.stx_mask & m::UID != 0 && statx_buf.stx_uid == host_uid {
        statx_buf.stx_uid = suid;
        updated_stats = true;
    }
    if statx_buf.stx_mask & m::GID != 0 && statx_buf.stx_gid == host_gid {
        statx_buf.stx_gid = sgid;
        updated_stats = true;
    }
    updated_stats
}

/// `major(dev)`.
pub fn major(dev: u64) -> u32 {
    (((dev >> 8) & 0xfff) | ((dev >> 32) & !0xfff)) as u32
}

/// `minor(dev)`.
pub fn minor(dev: u64) -> u32 {
    ((dev & 0xff) | ((dev >> 12) & !0xff)) as u32
}

/// Port of `handle_statx_syscall()`: handle a statx(2) syscall from
/// `tracee`, either at its normal stop (`from_sigsys` false) or because
/// seccomp reported a SIGSYS for it.
///
/// Returns -errno on error (the kernel's, when it stands), otherwise 0.
pub fn handle_statx_syscall(
    context: &mut dyn StatxContext,
    metadata: &mut dyn Metadata,
    from_sigsys: bool,
) -> i32 {
    use statx_mask as m;

    // The registers are read from the ORIGINAL bank, unless seccomp
    // reported the syscall: there the CURRENT bank holds them.
    let reg_version = !from_sigsys;

    // The kernel's answer stands, unless statx() itself is missing:
    // -ENOSYS if the kernel doesn't support it, -EPERM if seccomp
    // reported it.
    if !from_sigsys {
        let result = context.peek_reg(false, RegArg::Result) as i32;
        if result < 0 && result != -errno::ENOSYS && result != -errno::EPERM {
            return result;
        }
    }

    // When the kernel performed this statx() successfully, there is no
    // need to do it ourselves: only the path translation is missing.
    let kernel_succeeded = !from_sigsys && context.peek_reg(false, RegArg::Result) == 0;

    // Read arguments and translate path.
    let flags = context.peek_reg(reg_version, RegArg::Sysarg3);
    let do_lstat = (flags & AT_SYMLINK_NOFOLLOW) != 0;
    let mask = context.peek_reg(reg_version, RegArg::Sysarg4) as u32;

    let guest_path =
        match context.read_string(context.peek_reg(reg_version, RegArg::Sysarg2), PATH_MAX) {
            Ok(path) => path,
            Err(error) => return error,
        };
    let dirfd = context.peek_reg(reg_version, RegArg::Sysarg1) as i32;

    // PATH_MAX is the C's limit: the buffer holds at most PATH_MAX bytes
    // including the NUL.
    let length = guest_path.len();

    let mut state = StatxState::default();
    let mut do_fstat = false;

    if length == 0 {
        // read_string() always writes at least the NUL.
        return -errno::EFAULT;
    }

    // The C passes the NUL-terminated buffer; translate_path() reads it as a
    // C string.
    let path = match guest_path.iter().position(|&b| b == 0) {
        Some(position) => &guest_path[..position],
        None => &guest_path[..],
    };
    let empty_path = length == 1 && guest_path[0] == 0;
    let host_path: Vec<u8>;
    if empty_path {
        if flags & AT_EMPTY_PATH == 0 {
            return -errno::ENOENT;
        }

        // The empty path names the cwd, which is emulated: the kernel's
        // answer can't be trusted.
        if dirfd == AT_FDCWD {
            host_path = if kernel_succeeded {
                match context.read_path(context.peek_reg(false, RegArg::Sysarg2)) {
                    Ok(path) => path,
                    Err(error) => return error,
                }
            } else {
                match context.translate_path(AT_FDCWD, b".", !do_lstat) {
                    Ok(path) => path,
                    Err(error) => return error,
                }
            };
        } else {
            host_path = match context.readlink_proc_pid_fd(dirfd) {
                Ok(path) => path,
                Err(error) => return error,
            };
            do_fstat = true;
        }
    } else {
        if length >= PATH_MAX {
            return -errno::ENAMETOOLONG;
        }
        host_path = if kernel_succeeded {
            match context.read_path(context.peek_reg(false, RegArg::Sysarg2)) {
                Ok(path) => path,
                Err(error) => return error,
            }
        } else {
            match context.translate_path(dirfd, path, !do_lstat) {
                Ok(path) => path,
                Err(error) => return error,
            }
        };
    }

    if !kernel_succeeded {
        // Call [l]stat() on the translated path.
        let stat_buf = if do_fstat {
            let link = format!("/proc/{}/fd/{}", context.tracee_pid(), dirfd);
            metadata.stat(link.as_bytes())
        } else if do_lstat {
            metadata.lstat(&host_path)
        } else {
            metadata.stat(&host_path)
        };
        let stat_buf = match stat_buf {
            Ok(stat) => stat,
            Err(error) => {
                // -errno, with a guard for a stat() that failed without
                // setting errno.
                return if error < 0 { error } else { -errno::EPERM };
            }
        };

        // Translate results from stat to statx.
        state.statx_buf.stx_mask = mask
            & (m::TYPE
                | m::MODE
                | m::NLINK
                | m::UID
                | m::GID
                | m::ATIME
                | m::MTIME
                | m::CTIME
                | m::INO
                | m::SIZE
                | m::BLOCKS
                | m::BTIME);
        state.statx_buf.stx_blksize = stat_buf.st_blksize as u32;
        if mask & (m::TYPE | m::MODE) != 0 {
            state.statx_buf.stx_mode = stat_buf.st_mode as u16;
        }
        if mask & m::NLINK != 0 {
            state.statx_buf.stx_nlink = stat_buf.st_nlink as u32;
        }
        if mask & m::UID != 0 {
            state.statx_buf.stx_uid = stat_buf.st_uid;
        }
        if mask & m::GID != 0 {
            state.statx_buf.stx_gid = stat_buf.st_gid;
        }
        if mask & m::ATIME != 0 {
            state.statx_buf.stx_atime.tv_sec = stat_buf.st_atime_sec;
            state.statx_buf.stx_atime.tv_nsec = stat_buf.st_atime_nsec as u32;
        }
        if mask & m::MTIME != 0 {
            state.statx_buf.stx_mtime.tv_sec = stat_buf.st_mtime_sec;
            state.statx_buf.stx_mtime.tv_nsec = stat_buf.st_mtime_nsec as u32;
        }
        if mask & m::CTIME != 0 {
            state.statx_buf.stx_ctime.tv_sec = stat_buf.st_ctime_sec;
            state.statx_buf.stx_ctime.tv_nsec = stat_buf.st_ctime_nsec as u32;
        }
        if mask & m::INO != 0 {
            state.statx_buf.stx_ino = stat_buf.st_ino;
        }
        if mask & m::SIZE != 0 {
            state.statx_buf.stx_size = stat_buf.st_size as u64;
        }
        if mask & m::BLOCKS != 0 {
            state.statx_buf.stx_blocks = stat_buf.st_blocks as u64;
        }
        if mask & m::BTIME != 0 {
            // stat() doesn't expose this, take ctime.
            state.statx_buf.stx_btime.tv_sec = stat_buf.st_ctime_sec;
            state.statx_buf.stx_btime.tv_nsec = stat_buf.st_ctime_nsec as u32;
        }
        state.statx_buf.stx_rdev_major = major(stat_buf.st_rdev);
        state.statx_buf.stx_rdev_minor = minor(stat_buf.st_rdev);
        state.updated_stats = true;
    } else {
        let data = match context.read_data(context.peek_reg(true, RegArg::Sysarg5), sizeof_statx())
        {
            Ok(data) => data,
            Err(error) => return error,
        };
        if data.len() < sizeof_statx() {
            return -errno::EFAULT;
        }
        state.statx_buf = decode_statx(&data);
    }

    // The C keeps a C string: stop at the NUL (read_path returns it).
    state.host_path = host_path
        .iter()
        .copied()
        .take_while(|&byte| byte != 0)
        .collect();

    // Notify extensions.
    if let Err(error) = context.notify_extensions(&mut state) {
        return error;
    }

    // Return results to tracee.
    if state.updated_stats {
        let data = encode_statx(&state.statx_buf);
        if let Err(error) = context.write_data(context.peek_reg(false, RegArg::Sysarg5), &data) {
            return error;
        }
    }

    0
}

/// `struct statx` layout (`linux/stat.h`): 256 bytes on a 64-bit host.
#[repr(C)]
#[derive(Clone, Copy)]
struct RawStatx {
    stx_mask: u32,
    stx_blksize: u32,
    stx_attributes: u64,
    stx_nlink: u32,
    stx_uid: u32,
    stx_gid: u32,
    stx_mode: u16,
    __spare0: u16,
    stx_ino: u64,
    stx_size: u64,
    stx_blocks: u64,
    stx_attributes_mask: u64,
    stx_atime: RawTimestamp,
    stx_btime: RawTimestamp,
    stx_ctime: RawTimestamp,
    stx_mtime: RawTimestamp,
    stx_rdev_major: u32,
    stx_rdev_minor: u32,
    stx_dev_major: u32,
    stx_dev_minor: u32,
    stx_mnt_id: u64,
    stx_dio_mem_align: u32,
    stx_dio_offset_align: u32,
    __spare3: [u64; 12],
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct RawTimestamp {
    tv_sec: i64,
    tv_nsec: u32,
    __reserved: u32,
}

/// `sizeof(struct statx)`.
pub fn sizeof_statx() -> usize {
    std::mem::size_of::<RawStatx>()
}

/// Decode a `struct statx` from guest memory (`data.len() >= sizeof_statx()`).
pub fn decode_statx(data: &[u8]) -> Statx {
    // The unsafe copy below needs the full struct: a short slice would read
    // past its end, and this is a safe function.
    let Some(data) = data.get(..std::mem::size_of::<RawStatx>()) else {
        return Statx::default();
    };
    let mut raw = std::mem::MaybeUninit::<RawStatx>::zeroed();
    // SAFETY: RawStatx is plain old data, and the caller checked the length.
    unsafe {
        std::ptr::copy_nonoverlapping(
            data.as_ptr(),
            raw.as_mut_ptr() as *mut u8,
            std::mem::size_of::<RawStatx>(),
        );
        let raw = raw.assume_init();
        Statx {
            stx_mask: raw.stx_mask,
            stx_blksize: raw.stx_blksize,
            stx_attributes: raw.stx_attributes,
            stx_nlink: raw.stx_nlink,
            stx_uid: raw.stx_uid,
            stx_gid: raw.stx_gid,
            stx_mode: raw.stx_mode,
            stx_ino: raw.stx_ino,
            stx_size: raw.stx_size,
            stx_blocks: raw.stx_blocks,
            stx_attributes_mask: raw.stx_attributes_mask,
            stx_atime: StatxTimestamp {
                tv_sec: raw.stx_atime.tv_sec,
                tv_nsec: raw.stx_atime.tv_nsec,
            },
            stx_btime: StatxTimestamp {
                tv_sec: raw.stx_btime.tv_sec,
                tv_nsec: raw.stx_btime.tv_nsec,
            },
            stx_ctime: StatxTimestamp {
                tv_sec: raw.stx_ctime.tv_sec,
                tv_nsec: raw.stx_ctime.tv_nsec,
            },
            stx_mtime: StatxTimestamp {
                tv_sec: raw.stx_mtime.tv_sec,
                tv_nsec: raw.stx_mtime.tv_nsec,
            },
            stx_rdev_major: raw.stx_rdev_major,
            stx_rdev_minor: raw.stx_rdev_minor,
            stx_dev_major: raw.stx_dev_major,
            stx_dev_minor: raw.stx_dev_minor,
            stx_mnt_id: raw.stx_mnt_id,
            stx_dio_mem_align: raw.stx_dio_mem_align,
            stx_dio_offset_align: raw.stx_dio_offset_align,
        }
    }
}

/// Encode a `struct statx` for guest memory.
pub fn encode_statx(statx: &Statx) -> Vec<u8> {
    let raw = RawStatx {
        stx_mask: statx.stx_mask,
        stx_blksize: statx.stx_blksize,
        stx_attributes: statx.stx_attributes,
        stx_nlink: statx.stx_nlink,
        stx_uid: statx.stx_uid,
        stx_gid: statx.stx_gid,
        stx_mode: statx.stx_mode,
        __spare0: 0,
        stx_ino: statx.stx_ino,
        stx_size: statx.stx_size,
        stx_blocks: statx.stx_blocks,
        stx_attributes_mask: statx.stx_attributes_mask,
        stx_atime: RawTimestamp {
            tv_sec: statx.stx_atime.tv_sec,
            tv_nsec: statx.stx_atime.tv_nsec,
            __reserved: 0,
        },
        stx_btime: RawTimestamp {
            tv_sec: statx.stx_btime.tv_sec,
            tv_nsec: statx.stx_btime.tv_nsec,
            __reserved: 0,
        },
        stx_ctime: RawTimestamp {
            tv_sec: statx.stx_ctime.tv_sec,
            tv_nsec: statx.stx_ctime.tv_nsec,
            __reserved: 0,
        },
        stx_mtime: RawTimestamp {
            tv_sec: statx.stx_mtime.tv_sec,
            tv_nsec: statx.stx_mtime.tv_nsec,
            __reserved: 0,
        },
        stx_rdev_major: statx.stx_rdev_major,
        stx_rdev_minor: statx.stx_rdev_minor,
        stx_dev_major: statx.stx_dev_major,
        stx_dev_minor: statx.stx_dev_minor,
        stx_mnt_id: statx.stx_mnt_id,
        stx_dio_mem_align: statx.stx_dio_mem_align,
        stx_dio_offset_align: statx.stx_dio_offset_align,
        __spare3: [0; 12],
    };
    let mut bytes = vec![0u8; std::mem::size_of::<RawStatx>()];
    // SAFETY: RawStatx is plain old data.
    unsafe {
        std::ptr::copy_nonoverlapping(
            &raw as *const RawStatx as *const u8,
            bytes.as_mut_ptr(),
            std::mem::size_of::<RawStatx>(),
        );
    }
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A `Tracee` whose registers are a map and whose memory operations are
    /// recorded.
    #[derive(Default)]
    struct FakeContext {
        regs: Vec<((bool, RegArg), u64)>,
        guest_path: Vec<u8>,
        host_path: Vec<u8>,
        translated: Option<Vec<u8>>,
        fd_path: Option<Vec<u8>>,
        pid: i32,
        data: Vec<u8>,
        written: Option<Vec<u8>>,
        notified: bool,
        translated_with: Option<(i32, Vec<u8>, bool)>,
    }

    impl FakeContext {
        fn set(&mut self, original: bool, arg: RegArg, value: u64) {
            self.regs.push(((original, arg), value));
        }
    }

    impl StatxContext for FakeContext {
        fn peek_reg(&self, original: bool, arg: RegArg) -> u64 {
            self.regs
                .iter()
                .rev()
                .find(|((o, a), _)| *o == original && *a == arg)
                .map(|(_, value)| *value)
                .unwrap_or(0)
        }

        fn read_string(&mut self, _src: u64, _max: usize) -> Result<Vec<u8>, i32> {
            Ok(self.guest_path.clone())
        }

        fn read_path(&mut self, _src: u64) -> Result<Vec<u8>, i32> {
            Ok(self.host_path.clone())
        }

        fn translate_path(
            &mut self,
            dirfd: i32,
            guest_path: &[u8],
            deref_final: bool,
        ) -> Result<Vec<u8>, i32> {
            self.translated_with = Some((dirfd, guest_path.to_vec(), deref_final));
            Ok(self.translated.clone().unwrap_or_default())
        }

        fn readlink_proc_pid_fd(&mut self, _fd: i32) -> Result<Vec<u8>, i32> {
            self.fd_path.clone().ok_or(-errno::ENOENT)
        }

        fn tracee_pid(&self) -> i32 {
            self.pid
        }

        fn read_data(&mut self, _src: u64, _size: usize) -> Result<Vec<u8>, i32> {
            Ok(self.data.clone())
        }

        fn write_data(&mut self, _dst: u64, data: &[u8]) -> Result<(), i32> {
            self.written = Some(data.to_vec());
            Ok(())
        }

        fn notify_extensions(&mut self, _state: &mut StatxState) -> Result<(), i32> {
            self.notified = true;
            Ok(())
        }
    }

    struct FakeMetadata {
        stat: Result<Stat, i32>,
        queried: Option<Vec<u8>>,
    }

    impl Metadata for FakeMetadata {
        fn stat(&mut self, path: &[u8]) -> Result<Stat, i32> {
            self.queried = Some(path.to_vec());
            self.stat
        }

        fn lstat(&mut self, path: &[u8]) -> Result<Stat, i32> {
            self.queried = Some(path.to_vec());
            self.stat
        }
    }

    fn context(path: &[u8]) -> FakeContext {
        let mut context = FakeContext {
            guest_path: path.to_vec(),
            translated: Some(b"/host/path".to_vec()),
            ..FakeContext::default()
        };
        context.set(true, RegArg::Sysarg1, AT_FDCWD_ARG);
        context.set(false, RegArg::Sysarg1, AT_FDCWD_ARG);
        context
    }

    fn ok_metadata() -> FakeMetadata {
        FakeMetadata {
            stat: Ok(Stat::default()),
            queried: None,
        }
    }

    const BUF: u64 = 0x1000;

    #[test]
    fn fstat_emulation_reads_the_tracee_fd_table() {
        // An empty path on a real dirfd, kernel call failed: the C stats
        // /proc/<tracee pid>/fd/<dirfd>, never proot's own descriptor table.
        let mut context = context(b"\0");
        context.set(true, RegArg::Sysarg1, 7);
        context.set(true, RegArg::Sysarg3, AT_EMPTY_PATH);
        context.set(false, RegArg::Result, (-errno::ENOSYS as i64) as u64);
        context.fd_path = Some(b"/host/file".to_vec());
        context.pid = 4242;
        let mut metadata = ok_metadata();
        assert_eq!(handle_statx_syscall(&mut context, &mut metadata, false), 0);
        assert_eq!(metadata.queried.as_deref(), Some(&b"/proc/4242/fd/7"[..]));
    }

    #[test]
    fn kernel_error_stands() {
        let mut context = context(b"/etc/passwd\0");
        context.set(false, RegArg::Result, (-errno::ENOENT as i64) as u64);
        let mut metadata = ok_metadata();
        assert_eq!(
            handle_statx_syscall(&mut context, &mut metadata, false),
            -errno::ENOENT
        );
        assert!(metadata.queried.is_none());
    }

    #[test]
    fn enosys_and_eperm_fall_through() {
        for error in [-errno::ENOSYS, -errno::EPERM] {
            let mut context = context(b"/etc/passwd\0");
            context.set(false, RegArg::Result, (error as i64) as u64);
            let mut metadata = ok_metadata();
            assert_eq!(handle_statx_syscall(&mut context, &mut metadata, false), 0);
            assert_eq!(metadata.queried.as_deref(), Some(&b"/host/path"[..]));
        }
    }

    #[test]
    fn kernel_success_only_translates() {
        let mut context = context(b"/etc/passwd\0");
        context.host_path = b"/real/etc/passwd".to_vec();
        context.set(false, RegArg::Result, 0);
        context.set(true, RegArg::Sysarg5, BUF);
        context.data = vec![0u8; sizeof_statx()];
        let mut metadata = ok_metadata();
        assert_eq!(handle_statx_syscall(&mut context, &mut metadata, false), 0);
        // The kernel's answer was read, not [l]stat()'ed again.
        assert!(metadata.queried.is_none());
        assert!(context.notified);
        assert!(context.written.is_none());
    }

    #[test]
    fn fallback_stats_the_translated_path() {
        let mut context = context(b"/etc/passwd\0");
        context.set(false, RegArg::Result, (-errno::EPERM as i64) as u64);
        context.set(
            true,
            RegArg::Sysarg4,
            statx_mask::MODE as u64
                | statx_mask::UID as u64
                | statx_mask::INO as u64
                | statx_mask::SIZE as u64,
        );
        let mut metadata = FakeMetadata {
            stat: Ok(Stat {
                st_mode: 0o100644,
                st_uid: 1000,
                st_gid: 1000,
                st_ino: 42,
                st_size: 123,
                st_blksize: 4096,
                st_blocks: 8,
                st_nlink: 1,
                ..Stat::default()
            }),
            queried: None,
        };
        assert_eq!(handle_statx_syscall(&mut context, &mut metadata, false), 0);
        assert_eq!(metadata.queried.as_deref(), Some(&b"/host/path"[..]));
        assert_eq!(
            context.translated_with,
            Some((AT_FDCWD, b"/etc/passwd".to_vec(), true))
        );
        let statx = decode_statx(&context.written.unwrap());
        assert_eq!(statx.stx_mode, 0o100644);
        assert_eq!(statx.stx_uid, 1000);
        assert_eq!(statx.stx_ino, 42);
        assert_eq!(statx.stx_size, 123);
        assert_eq!(
            statx.stx_mask,
            statx_mask::MODE | statx_mask::UID | statx_mask::INO | statx_mask::SIZE
        );
    }

    #[test]
    fn lstat_when_no_follow() {
        let mut context = context(b"/link\0");
        context.set(false, RegArg::Result, (-errno::EPERM as i64) as u64);
        context.set(true, RegArg::Sysarg3, AT_SYMLINK_NOFOLLOW);
        let mut metadata = ok_metadata();
        assert_eq!(handle_statx_syscall(&mut context, &mut metadata, false), 0);
        assert_eq!(
            context.translated_with,
            Some((AT_FDCWD, b"/link".to_vec(), false))
        );
    }

    #[test]
    fn failed_stat_is_an_error() {
        let mut context = context(b"/missing\0");
        context.set(false, RegArg::Result, (-errno::EPERM as i64) as u64);
        let mut metadata = FakeMetadata {
            stat: Err(-errno::ENOENT),
            queried: None,
        };
        assert_eq!(
            handle_statx_syscall(&mut context, &mut metadata, false),
            -errno::ENOENT
        );
        assert!(context.written.is_none());
    }

    #[test]
    fn empty_path_without_at_empty_path_is_enoent() {
        let mut context = context(b"\0");
        let mut metadata = ok_metadata();
        assert_eq!(
            handle_statx_syscall(&mut context, &mut metadata, true),
            -errno::ENOENT
        );
    }

    #[test]
    fn empty_path_with_at_empty_path_translates_dot() {
        let mut context = context(b"\0");
        context.set(false, RegArg::Sysarg3, AT_EMPTY_PATH);
        let mut metadata = ok_metadata();
        assert_eq!(handle_statx_syscall(&mut context, &mut metadata, true), 0);
        assert_eq!(
            context.translated_with,
            Some((AT_FDCWD, b".".to_vec(), true))
        );
    }

    #[test]
    fn empty_path_on_a_fd_fstats_the_fd() {
        let mut context = context(b"\0");
        context.set(false, RegArg::Sysarg1, (-5i64) as u64);
        context.set(false, RegArg::Sysarg3, AT_EMPTY_PATH);
        context.fd_path = Some(b"/host/dir".to_vec());
        let mut metadata = ok_metadata();
        assert_eq!(handle_statx_syscall(&mut context, &mut metadata, true), 0);
        // The C stats "/proc/<pid>/fd/<fd>".
        let queried = metadata.queried.unwrap();
        assert!(queried.starts_with(b"/proc/"));
        assert!(queried.ends_with(b"/fd/-5"));
    }

    #[test]
    fn too_long_path_is_enametoolong() {
        let mut context = context(&vec![b'a'; PATH_MAX]);
        let mut metadata = ok_metadata();
        assert_eq!(
            handle_statx_syscall(&mut context, &mut metadata, true),
            -errno::ENAMETOOLONG
        );
    }

    #[test]
    fn device_numbers() {
        assert_eq!(major(0x103), 1);
        assert_eq!(minor(0x103), 3);
        // A block device 8:1.
        assert_eq!(major(8 << 8 | 1), 8);
        assert_eq!(minor(8 << 8 | 1), 1);
    }

    #[test]
    fn the_meta_file_of_a_statx_is_reported() {
        use statx_mask as m;

        // A meta file with mode 0o644, owner 1, group 2: the mode keeps the
        // file type and the set-id bits of the real file, the ids are the
        // meta file's.
        let mut statx = Statx {
            stx_mask: m::MODE | m::UID | m::GID,
            stx_mode: 0o100755,
            stx_uid: 1000,
            stx_gid: 1000,
            ..Statx::default()
        };
        assert!(fake_id0_handle_statx(
            &mut statx,
            Some((0o644, 1, 2)),
            1000,
            1000,
            5000,
            500
        ));
        assert_eq!(statx.stx_mode, 0o100644);
        assert_eq!(statx.stx_uid, 1);
        assert_eq!(statx.stx_gid, 2);

        // The set-id and sticky bits of the real file stay too.
        let mut statx = Statx {
            stx_mask: m::MODE,
            stx_mode: 0o104755,
            ..Statx::default()
        };
        assert!(fake_id0_handle_statx(
            &mut statx,
            Some((0o644, 1, 2)),
            0,
            0,
            0,
            0
        ));
        assert_eq!(statx.stx_mode, 0o104644);

        // Without a meta file, only the host owner's ids are overridden,
        // and only those the mask asks for.
        let mut statx = Statx {
            stx_mask: m::UID,
            stx_uid: 1000,
            stx_gid: 1000,
            ..Statx::default()
        };
        assert!(fake_id0_handle_statx(
            &mut statx, None, 1000, 1000, 5000, 500
        ));
        assert_eq!(statx.stx_uid, 5000);
        assert_eq!(statx.stx_gid, 1000);
        assert!(!fake_id0_handle_statx(&mut statx, None, 7, 7, 5000, 500));
    }

    #[test]
    fn statx_round_trip() {
        let statx = Statx {
            stx_mask: 0x7ff,
            stx_mode: 0o100755,
            stx_uid: 7,
            stx_size: 1234,
            stx_atime: StatxTimestamp {
                tv_sec: 5,
                tv_nsec: 6,
            },
            ..Statx::default()
        };
        let bytes = encode_statx(&statx);
        assert_eq!(bytes.len(), 256);
        assert_eq!(decode_statx(&bytes), statx);
    }
}
