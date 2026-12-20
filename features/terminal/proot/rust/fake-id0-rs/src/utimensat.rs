//! Port of `extension/fake_id0/utimensat.c`: utimensat(2) permission checks
//! against the meta file.

use crate::helper_functions::{
    AT_FDCWD, get_fd_path, get_meta_path, get_permissions, read_meta_file, read_sysarg_path,
};
use crate::{Config, Host, Reg, RegVersion, Tracee, as_int, errno};

/// `UTIME_NOW` (`sys/stat.h`).
pub const UTIME_NOW: i64 = (1 << 30) - 1;
/// `UTIME_OMIT`.
pub const UTIME_OMIT: i64 = (1 << 30) - 2;

/// `sizeof(struct timespec)` on the 64-bit host: two `timespec` make the
/// `times[2]` argument.
pub const SIZEOF_TIMESPEC: usize = 16;

/// `struct timespec`: seconds and nanoseconds.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Timespec {
    pub tv_sec: i64,
    pub tv_nsec: i64,
}

impl Timespec {
    /// The two timespecs of `times[2]` from their bytes, or `None` when too
    /// short.
    pub fn from_times(bytes: &[u8]) -> Option<[Timespec; 2]> {
        if bytes.len() < 2 * SIZEOF_TIMESPEC {
            return None;
        }
        let one = |at: usize| Timespec {
            tv_sec: i64::from_ne_bytes(bytes[at..at + 8].try_into().unwrap()),
            tv_nsec: i64::from_ne_bytes(bytes[at + 8..at + 16].try_into().unwrap()),
        };
        Some([one(0), one(SIZEOF_TIMESPEC)])
    }
}

/// `handle_utimensat_enter_end(tracee, dirfd_sysarg, path_sysarg,
/// times_sysarg, config)`: check the permissions of the meta file if it
/// exists, and return an error if the call would not pass according to
/// utimensat(2).
pub fn handle_utimensat_enter_end(
    tracee: &mut dyn Tracee,
    host: &mut dyn Host,
    dirfd_sysarg: Reg,
    path_sysarg: Reg,
    times_sysarg: Reg,
    config: &Config,
) -> i32 {
    // Only care about calls that attempt to change something.
    let times_address = tracee.peek_reg(RegVersion::Original, times_sysarg);
    if times_address != 0 {
        // The C ignores read_data()'s status: an unreadable times is
        // treated as zeros here, which asks for no change.
        let bytes = tracee
            .read_data(times_address, 2 * SIZEOF_TIMESPEC)
            .unwrap_or_else(|_| vec![0; 2 * SIZEOF_TIMESPEC]);
        if let Some([atime, mtime]) = Timespec::from_times(&bytes)
            && atime.tv_nsec != UTIME_NOW
            && mtime.tv_nsec != UTIME_NOW
        {
            return 0;
        }
    }

    let fd = as_int(tracee.peek_reg(RegVersion::Original, dirfd_sysarg));
    let path = if fd == AT_FDCWD {
        let (status, path) = read_sysarg_path(tracee, path_sysarg, RegVersion::Current);
        if status < 0 {
            return status;
        }
        if status == 1 {
            return 0;
        }
        path
    } else {
        let (status, path) = get_fd_path(tracee, dirfd_sysarg, RegVersion::Current);
        if status < 0 {
            return status;
        }
        path
    };

    let meta_path = match get_meta_path(&path) {
        Ok(meta_path) => meta_path,
        Err(status) => return status,
    };

    // Current user must be owner of file or root.
    let (_, owner, _) = read_meta_file(host, &meta_path, config);
    if config.euid != owner && config.euid != 0 {
        return -errno::EACCES;
    }

    // If write permissions are on the file, continue.
    let perms = get_permissions(host, &meta_path, config, false);
    if (perms & 2) != 2 {
        return -errno::EACCES;
    }

    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{FakeHost, FakeTracee};
    use crate::{SYSARG_1, SYSARG_2, SYSARG_3};

    fn config() -> Config {
        Config {
            euid: 1000,
            egid: 1000,
            ..Config::default()
        }
    }

    fn times(atime_nsec: i64, mtime_nsec: i64) -> Vec<u8> {
        let mut bytes = Vec::new();
        for nsec in [atime_nsec, mtime_nsec] {
            bytes.extend_from_slice(&0i64.to_ne_bytes());
            bytes.extend_from_slice(&nsec.to_ne_bytes());
        }
        bytes
    }

    fn tracee(path: &[u8], times_bytes: Option<Vec<u8>>) -> FakeTracee {
        let mut tracee = FakeTracee::new()
            .with_original(SYSARG_1, AT_FDCWD as i64 as u64)
            .with_current(SYSARG_1, AT_FDCWD as i64 as u64)
            .with_current(SYSARG_2, 0x1000)
            .with_memory(0x1000, [path, b"\0"].concat());
        if let Some(bytes) = times_bytes {
            tracee.original.insert(SYSARG_3.0, 0x2000);
            tracee.memory.insert(0x2000, bytes);
        }
        tracee
    }

    fn call(tracee: &mut FakeTracee, host: &mut FakeHost) -> i32 {
        handle_utimensat_enter_end(tracee, host, SYSARG_1, SYSARG_2, SYSARG_3, &config())
    }

    #[test]
    fn no_times_argument_still_checks() {
        let mut tracee = tracee(b"/guest/file", None);
        let mut host =
            FakeHost::new().with_file(b"/guest/.proot-meta-file.file", b"644\n1000\n1000\n");
        assert_eq!(call(&mut tracee, &mut host), 0);
    }

    #[test]
    fn explicit_times_ask_for_nothing() {
        let mut tracee = tracee(b"/guest/file", Some(times(0, 0)));
        // Even an unreadable path returns 0 before the checks.
        let mut host = FakeHost::new();
        assert_eq!(call(&mut tracee, &mut host), 0);
    }

    #[test]
    fn utime_now_goes_on_to_the_checks() {
        let mut tracee = tracee(b"/guest/file", Some(times(UTIME_NOW, 0)));
        let mut host =
            FakeHost::new().with_file(b"/guest/.proot-meta-file.file", b"644\n1000\n1000\n");
        assert_eq!(call(&mut tracee, &mut host), 0);
    }

    #[test]
    fn utime_omit_asks_for_nothing() {
        let mut tracee = tracee(b"/guest/file", Some(times(UTIME_OMIT, 0)));
        let mut host = FakeHost::new();
        assert_eq!(call(&mut tracee, &mut host), 0);
    }

    #[test]
    fn a_non_owner_is_denied() {
        let mut tracee = tracee(b"/guest/file", None);
        let mut host =
            FakeHost::new().with_file(b"/guest/.proot-meta-file.file", b"644\n2000\n2000\n");
        assert_eq!(call(&mut tracee, &mut host), -errno::EACCES);
    }

    #[test]
    fn root_is_allowed() {
        let mut tracee = tracee(b"/guest/file", None);
        let mut host =
            FakeHost::new().with_file(b"/guest/.proot-meta-file.file", b"644\n2000\n2000\n");
        let mut tracee_config = config();
        tracee_config.euid = 0;
        assert_eq!(
            handle_utimensat_enter_end(
                &mut tracee,
                &mut host,
                SYSARG_1,
                SYSARG_2,
                SYSARG_3,
                &tracee_config
            ),
            0
        );
    }

    #[test]
    fn a_file_without_write_permission_is_denied() {
        let mut tracee = tracee(b"/guest/file", None);
        let mut host =
            FakeHost::new().with_file(b"/guest/.proot-meta-file.file", b"444\n1000\n1000\n");
        assert_eq!(call(&mut tracee, &mut host), -errno::EACCES);
    }

    #[test]
    fn a_path_outside_the_guestfs_is_ignored() {
        let mut tracee = FakeTracee {
            in_guestfs: false,
            ..tracee(b"/host/file", None)
        };
        let mut host = FakeHost::new();
        assert_eq!(call(&mut tracee, &mut host), 0);
    }

    #[test]
    fn a_fd_is_the_path() {
        let mut tracee = tracee(b"/guest/file", None).with_current(SYSARG_1, 6);
        tracee.fd_paths.insert(6, b"/guest/file".to_vec());
        let mut host =
            FakeHost::new().with_file(b"/guest/.proot-meta-file.file", b"644\n1000\n1000\n");
        assert_eq!(call(&mut tracee, &mut host), 0);
    }

    #[test]
    fn the_timespecs_are_read_in_order() {
        let times = Timespec::from_times(&times(UTIME_NOW, UTIME_OMIT)).unwrap();
        assert_eq!(times[0].tv_nsec, UTIME_NOW);
        assert_eq!(times[1].tv_nsec, UTIME_OMIT);
        assert!(Timespec::from_times(&[0; 31]).is_none());
    }
}
