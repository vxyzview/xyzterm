//! Port of `extension/fake_id0/link.c`: link(2)/linkat(2) permission checks.

use crate::helper_functions::{check_dir_perms, get_fd_path, read_sysarg_path};
use crate::{Config, Host, Reg, RegVersion, Tracee};

/// `handle_link_enter_end(tracee, olddirfd_sysarg, oldpath_sysarg,
/// newdirfd_sysarg, newpath_sysarg, config)`: -EACCES if search permission is
/// not given for the entire relative oldpath and the entire relative newpath
/// except where write permission is needed (on the final directory
/// component).
pub fn handle_link_enter_end(
    tracee: &mut dyn Tracee,
    host: &mut dyn Host,
    olddirfd_sysarg: Reg,
    oldpath_sysarg: Reg,
    newdirfd_sysarg: Reg,
    newpath_sysarg: Reg,
    config: &Config,
) -> i32 {
    let (status, oldpath) = read_sysarg_path(tracee, oldpath_sysarg, RegVersion::Original);
    if status < 0 {
        return status;
    }
    if status == 1 {
        return 0;
    }

    let (status, newpath) = read_sysarg_path(tracee, newpath_sysarg, RegVersion::Original);
    if status < 0 {
        return status;
    }
    if status == 1 {
        return 0;
    }

    let (status, rel_oldpath) = get_fd_path(tracee, olddirfd_sysarg, RegVersion::Original);
    if status < 0 {
        return status;
    }

    let (status, rel_newpath) = get_fd_path(tracee, newdirfd_sysarg, RegVersion::Original);
    if status < 0 {
        return status;
    }

    let status = check_dir_perms(tracee, host, b'r', &oldpath, &rel_oldpath, config);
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
            .with_original(SYSARG_1, 0x1000)
            .with_original(SYSARG_2, 0x2000)
            .with_memory(0x1000, [old, b"\0"].concat())
            .with_memory(0x2000, [new, b"\0"].concat())
    }

    fn host() -> FakeHost {
        FakeHost::new()
            .with_file(b"/guest/.proot-meta-file.old", b"755\n1000\n1000\n")
            .with_file(b"/guest/.proot-meta-file.new", b"755\n1000\n1000\n")
    }

    #[test]
    fn a_link_with_searchable_directories_is_allowed() {
        let mut tracee = tracee(b"/guest/old", b"/guest/new");
        let mut host = host();
        assert_eq!(
            handle_link_enter_end(
                &mut tracee,
                &mut host,
                crate::IGNORE_SYSARG,
                SYSARG_1,
                crate::IGNORE_SYSARG,
                SYSARG_2,
                &config()
            ),
            0
        );
    }

    #[test]
    fn a_link_without_search_permission_on_the_old_path_is_denied() {
        let mut tracee = tracee(b"/guest/old", b"/guest/new");
        // The meta file of a directory is checked through its parent.
        let mut host = FakeHost::new().with_file(b"/.proot-meta-file.guest", b"644\n1000\n1000\n");
        assert_eq!(
            handle_link_enter_end(
                &mut tracee,
                &mut host,
                crate::IGNORE_SYSARG,
                SYSARG_1,
                crate::IGNORE_SYSARG,
                SYSARG_2,
                &config()
            ),
            -errno::EACCES
        );
    }

    #[test]
    fn a_link_without_write_permission_on_the_new_path_is_denied() {
        let mut tracee = tracee(b"/guest/old", b"/guest/new");
        let mut host = FakeHost::new().with_file(b"/.proot-meta-file.guest", b"555\n1000\n1000\n");
        assert_eq!(
            handle_link_enter_end(
                &mut tracee,
                &mut host,
                crate::IGNORE_SYSARG,
                SYSARG_1,
                crate::IGNORE_SYSARG,
                SYSARG_2,
                &config()
            ),
            -errno::EACCES
        );
    }

    #[test]
    fn a_link_outside_the_guestfs_is_ignored() {
        let mut tracee = FakeTracee {
            in_guestfs: false,
            ..tracee(b"/host/old", b"/host/new")
        };
        let mut host = FakeHost::new();
        assert_eq!(
            handle_link_enter_end(
                &mut tracee,
                &mut host,
                crate::IGNORE_SYSARG,
                SYSARG_1,
                crate::IGNORE_SYSARG,
                SYSARG_2,
                &config()
            ),
            0
        );
    }
}
