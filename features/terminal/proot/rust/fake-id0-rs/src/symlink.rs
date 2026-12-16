//! Port of `extension/fake_id0/symlink.c`: symlink(2)/symlinkat(2) permission
//! checks.

use crate::helper_functions::{check_dir_perms, get_fd_path, read_sysarg_path};
use crate::{Config, Host, Reg, RegVersion, Tracee};

/// `handle_symlink_enter_end(tracee, oldpath_sysarg, newdirfd_sysarg,
/// newpath_sysarg, config)`: -EACCES if search permission is not found for
/// the directories except the final in newpath. Write permission is required
/// for that directory. Unlike with link(2), symlink does not require
/// permissions on the original path.
pub fn handle_symlink_enter_end(
    tracee: &mut dyn Tracee,
    host: &mut dyn Host,
    oldpath_sysarg: Reg,
    newdirfd_sysarg: Reg,
    newpath_sysarg: Reg,
    config: &Config,
) -> i32 {
    // The old path is read, but its "not in guestfs" status isn't checked: a
    // symlink target needs no permission. An error still is returned.
    let (status, _) = read_sysarg_path(tracee, oldpath_sysarg, RegVersion::Current);
    if status < 0 {
        return status;
    }

    let (status, newpath) = read_sysarg_path(tracee, newpath_sysarg, RegVersion::Current);
    if status < 0 {
        return status;
    }
    if status == 1 {
        return 0;
    }

    let (status, rel_newpath) = get_fd_path(tracee, newdirfd_sysarg, RegVersion::Current);
    if status < 0 {
        return status;
    }

    let status = check_dir_perms(tracee, host, b'w', &newpath, &rel_newpath, config);
    if status < 0 {
        return status;
    }

    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::errno;
    use crate::test_support::{FakeHost, FakeTracee};
    use crate::{SYSARG_1, SYSARG_2};

    fn config() -> Config {
        Config {
            euid: 1000,
            egid: 1000,
            ..Config::default()
        }
    }

    fn tracee(old: &[u8], new: &[u8]) -> FakeTracee {
        FakeTracee::new()
            .with_current(SYSARG_1, 0x1000)
            .with_current(SYSARG_2, 0x2000)
            .with_memory(0x1000, [old, b"\0"].concat())
            .with_memory(0x2000, [new, b"\0"].concat())
    }

    #[test]
    fn a_symlink_with_a_writable_parent_is_allowed() {
        let mut tracee = tracee(b"/guest/target", b"/guest/link");
        let mut host =
            FakeHost::new().with_file(b"/guest/.proot-meta-file.link", b"755\n1000\n1000\n");
        assert_eq!(
            handle_symlink_enter_end(
                &mut tracee,
                &mut host,
                SYSARG_1,
                crate::IGNORE_SYSARG,
                SYSARG_2,
                &config()
            ),
            0
        );
    }

    #[test]
    fn a_symlink_without_write_permission_is_denied() {
        let mut tracee = tracee(b"/guest/target", b"/guest/link");
        let mut host = FakeHost::new().with_file(b"/.proot-meta-file.guest", b"555\n1000\n1000\n");
        assert_eq!(
            handle_symlink_enter_end(
                &mut tracee,
                &mut host,
                SYSARG_1,
                crate::IGNORE_SYSARG,
                SYSARG_2,
                &config()
            ),
            -errno::EACCES
        );
    }

    #[test]
    fn an_unreadable_target_path_is_an_error() {
        // The old path is read, so an error is returned even though its
        // permissions are not checked.
        let mut tracee = FakeTracee::new()
            .with_current(SYSARG_1, 0x9000)
            .with_current(SYSARG_2, 0x2000)
            .with_memory(0x2000, b"/guest/link\0".to_vec());
        let mut host =
            FakeHost::new().with_file(b"/guest/.proot-meta-file.link", b"755\n1000\n1000\n");
        assert_eq!(
            handle_symlink_enter_end(
                &mut tracee,
                &mut host,
                SYSARG_1,
                crate::IGNORE_SYSARG,
                SYSARG_2,
                &config()
            ),
            -crate::errno::EFAULT
        );
    }

    #[test]
    fn a_target_path_outside_the_guestfs_is_not_checked() {
        // read_sysarg_path() answers 1 for it, which the C ignores here.
        let mut tracee = FakeTracee {
            guestfs_prefix: b"/guest".to_vec(),
            ..tracee(b"/host/target", b"/guest/link")
        };
        let mut host =
            FakeHost::new().with_file(b"/guest/.proot-meta-file.link", b"755\n1000\n1000\n");
        assert_eq!(
            handle_symlink_enter_end(
                &mut tracee,
                &mut host,
                SYSARG_1,
                crate::IGNORE_SYSARG,
                SYSARG_2,
                &config()
            ),
            0
        );
    }

    #[test]
    fn a_new_path_outside_the_guestfs_is_ignored() {
        let mut tracee = FakeTracee {
            in_guestfs: false,
            ..tracee(b"/guest/target", b"/host/link")
        };
        let mut host = FakeHost::new();
        assert_eq!(
            handle_symlink_enter_end(
                &mut tracee,
                &mut host,
                SYSARG_1,
                crate::IGNORE_SYSARG,
                SYSARG_2,
                &config()
            ),
            0
        );
    }
}
