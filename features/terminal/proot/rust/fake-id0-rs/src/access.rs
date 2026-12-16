//! Port of `extension/fake_id0/access.c`: the access(2)/faccessat(2)
//! permission checks against the meta file.

use crate::helper_functions::{
    check_dir_perms, get_fd_path, get_meta_path, get_permissions, read_sysarg_path,
};
use crate::{as_int, errno, Config, Host, Reg, RegVersion, Tracee};

/// `F_OK` (`unistd.h`).
pub const F_OK: i32 = 0;
/// `R_OK`.
pub const R_OK: i32 = 4;
/// `W_OK`.
pub const W_OK: i32 = 2;
/// `X_OK`.
pub const X_OK: i32 = 1;

/// `handle_access_enter_end(tracee, path_sysarg, mode_sysarg, dirfd_sysarg,
/// config)`: check the permissions according to the meta file, if it exists.
/// See access(2) for the returned errors.
#[allow(clippy::bad_bit_mask)] // The C's dead `mode & F_OK` check is kept.
pub fn handle_access_enter_end(
    tracee: &mut dyn Tracee,
    host: &mut dyn Host,
    path_sysarg: Reg,
    mode_sysarg: Reg,
    dirfd_sysarg: Reg,
    config: &Config,
) -> i32 {
    let (status, path) = read_sysarg_path(tracee, path_sysarg, RegVersion::Current);
    if status < 0 {
        return status;
    }
    if status == 1 {
        return 0;
    }

    let (status, rel_path) = get_fd_path(tracee, dirfd_sysarg, RegVersion::Current);
    if status < 0 {
        return status;
    }

    let status = check_dir_perms(tracee, host, b'r', &path, &rel_path, config);
    if status < 0 {
        return status;
    }

    // Only care about calls checking permissions.
    let mode = as_int(tracee.peek_reg(RegVersion::Original, mode_sysarg));
    if mode & F_OK != 0 {
        return 0;
    }

    let meta_path = match get_meta_path(&path) {
        Ok(meta_path) => meta_path,
        Err(status) => return status,
    };

    let mut mask = 0;
    if mode & R_OK == R_OK {
        mask += 4;
    }
    if mode & W_OK == W_OK {
        mask += 2;
    }
    if mode & X_OK == X_OK {
        mask += 1;
    }

    let perms = get_permissions(host, &meta_path, config, true);
    if perms & mask != mask {
        return -errno::EACCES;
    }

    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{FakeHost, FakeTracee};
    use crate::{SYSARG_1, SYSARG_2};

    /// A tracee whose SYSARG_1 is the path string at 0x1000 and SYSARG_2 the
    /// access mode.
    fn tracee(path: &[u8], mode: i32) -> FakeTracee {
        FakeTracee::new()
            .with_current(SYSARG_1, 0x1000)
            .with_original(SYSARG_2, mode as i64 as u64)
            .with_memory(0x1000, [path, b"\0"].concat())
    }

    fn config() -> Config {
        Config {
            ruid: 1000,
            euid: 1000,
            egid: 1000,
            ..Config::default()
        }
    }

    #[test]
    fn a_readable_file_allows_r_ok() {
        let mut tracee = tracee(b"/guest/file", R_OK);
        let mut host =
            FakeHost::new().with_file(b"/guest/.proot-meta-file.file", b"644\n1000\n1000\n");
        assert_eq!(
            handle_access_enter_end(
                &mut tracee,
                &mut host,
                SYSARG_1,
                SYSARG_2,
                crate::IGNORE_SYSARG,
                &config()
            ),
            0
        );
    }

    #[test]
    fn an_unreadable_file_denies_r_ok() {
        let mut tracee = tracee(b"/guest/file", R_OK);
        let mut host =
            FakeHost::new().with_file(b"/guest/.proot-meta-file.file", b"000\n1000\n1000\n");
        assert_eq!(
            handle_access_enter_end(
                &mut tracee,
                &mut host,
                SYSARG_1,
                SYSARG_2,
                crate::IGNORE_SYSARG,
                &config()
            ),
            -errno::EACCES
        );
    }

    #[test]
    fn a_writable_file_allows_w_ok() {
        let mut tracee = tracee(b"/guest/file", W_OK);
        let mut host =
            FakeHost::new().with_file(b"/guest/.proot-meta-file.file", b"200\n1000\n1000\n");
        assert_eq!(
            handle_access_enter_end(
                &mut tracee,
                &mut host,
                SYSARG_1,
                SYSARG_2,
                crate::IGNORE_SYSARG,
                &config()
            ),
            0
        );
    }

    #[test]
    fn a_non_executable_file_denies_x_ok() {
        let mut tracee = tracee(b"/guest/file", X_OK);
        let mut host =
            FakeHost::new().with_file(b"/guest/.proot-meta-file.file", b"600\n1000\n1000\n");
        assert_eq!(
            handle_access_enter_end(
                &mut tracee,
                &mut host,
                SYSARG_1,
                SYSARG_2,
                crate::IGNORE_SYSARG,
                &config()
            ),
            -errno::EACCES
        );
    }

    #[test]
    fn f_ok_asks_nothing() {
        let mut tracee = tracee(b"/guest/file", F_OK);
        let mut host = FakeHost::new();
        assert_eq!(
            handle_access_enter_end(
                &mut tracee,
                &mut host,
                SYSARG_1,
                SYSARG_2,
                crate::IGNORE_SYSARG,
                &config()
            ),
            0
        );
    }

    #[test]
    fn every_asked_permission_must_be_there() {
        let mut tracee = tracee(b"/guest/file", R_OK | W_OK | X_OK);
        let mut host =
            FakeHost::new().with_file(b"/guest/.proot-meta-file.file", b"640\n1000\n1000\n");
        assert_eq!(
            handle_access_enter_end(
                &mut tracee,
                &mut host,
                SYSARG_1,
                SYSARG_2,
                crate::IGNORE_SYSARG,
                &config()
            ),
            -errno::EACCES
        );
    }

    #[test]
    fn a_path_outside_the_guestfs_is_ignored() {
        let mut tracee = FakeTracee {
            in_guestfs: false,
            ..tracee(b"/host/file", R_OK)
        };
        let mut host = FakeHost::new();
        assert_eq!(
            handle_access_enter_end(
                &mut tracee,
                &mut host,
                SYSARG_1,
                SYSARG_2,
                crate::IGNORE_SYSARG,
                &config()
            ),
            0
        );
    }

    #[test]
    fn a_directory_permission_error_is_reported() {
        let mut tracee = tracee(b"/guest/dir/file", R_OK);
        let mut host =
            FakeHost::new().with_file(b"/guest/.proot-meta-file.dir", b"644\n1000\n1000\n");
        assert_eq!(
            handle_access_enter_end(
                &mut tracee,
                &mut host,
                SYSARG_1,
                SYSARG_2,
                crate::IGNORE_SYSARG,
                &config()
            ),
            -errno::EACCES
        );
    }
}
