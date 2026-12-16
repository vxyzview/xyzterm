//! Port of `extension/fake_id0/exec.c`: execve(2)'s permission check through
//! the meta file, and the setuid/setgid bits it carries.

use crate::chmod::stat_mode::{S_ISGID, S_ISUID};
use crate::helper_functions::{
    check_dir_perms, get_meta_path, get_permissions, path_exists, read_meta_file, read_sysarg_path,
};
use crate::{errno, Config, Host, Reg, RegVersion, Tracee};

/// `handle_exec_enter_end(tracee, filename_sysarg, config)`: check the
/// permissions in a meta file if it exists, and return errors matching those
/// in execve(2).
pub fn handle_exec_enter_end(
    tracee: &mut dyn Tracee,
    host: &mut dyn Host,
    filename_sysarg: Reg,
    config: &mut Config,
) -> i32 {
    let (status, path) = read_sysarg_path(tracee, filename_sysarg, RegVersion::Original);
    if status < 0 {
        return status;
    }
    if status == 1 {
        return 0;
    }

    let meta_path = match get_meta_path(&path) {
        Ok(meta_path) => meta_path,
        Err(status) => return status,
    };

    // If the metafile doesn't exist, get out, but don't error.
    if path_exists(host, &meta_path) != 0 {
        return 0;
    }

    // Check perms relative to / since there is no dirfd argument to execve.
    let status = check_dir_perms(tracee, host, b'r', &meta_path, b"/", config);
    if status < 0 {
        return status;
    }

    // Check whether the file has execute permission.
    let perms = get_permissions(host, &meta_path, config, false);
    if perms & 1 != 1 {
        return -errno::EACCES;
    }

    // If the setuid or setgid bits are on, change config accordingly.
    let (mode, _, _) = read_meta_file(host, &meta_path, config);
    if mode & S_ISUID != 0 {
        config.ruid = 0;
        config.euid = 0;
        config.suid = 0;
    }

    if mode & S_ISGID != 0 {
        config.rgid = 0;
        config.egid = 0;
        config.sgid = 0;
    }

    // TODO Add logic to determine the interpreter being used, and check
    // permissions for it.

    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{FakeHost, FakeTracee};
    use crate::{SYSARG_1, SYSARG_2};

    fn config() -> Config {
        Config {
            ruid: 1000,
            euid: 1000,
            egid: 1000,
            ..Config::default()
        }
    }

    fn tracee_with_path(path: &[u8]) -> FakeTracee {
        FakeTracee::new()
            .with_original(SYSARG_1, 0x1000)
            .with_memory(0x1000, [path, b"\0"].concat())
    }

    #[test]
    fn exec_without_a_meta_file_is_allowed() {
        let mut tracee = tracee_with_path(b"/guest/bin/prog");
        let mut host = FakeHost::new();
        let mut config = config();
        assert_eq!(
            handle_exec_enter_end(&mut tracee, &mut host, SYSARG_1, &mut config),
            0
        );
    }

    #[test]
    fn exec_without_execute_permission_is_denied() {
        let mut tracee = tracee_with_path(b"/guest/bin/prog");
        let mut host =
            FakeHost::new().with_file(b"/guest/bin/.proot-meta-file.prog", b"644\n1000\n1000\n");
        let mut config = config();
        assert_eq!(
            handle_exec_enter_end(&mut tracee, &mut host, SYSARG_1, &mut config),
            -errno::EACCES
        );
    }

    #[test]
    fn exec_with_execute_permission_is_allowed() {
        let mut tracee = tracee_with_path(b"/guest/bin/prog");
        let mut host =
            FakeHost::new().with_file(b"/guest/bin/.proot-meta-file.prog", b"755\n1000\n1000\n");
        let mut config = config();
        assert_eq!(
            handle_exec_enter_end(&mut tracee, &mut host, SYSARG_1, &mut config),
            0
        );
    }

    #[test]
    fn a_setuid_binary_makes_the_process_root() {
        let mut tracee = tracee_with_path(b"/guest/bin/prog");
        let mut host =
            FakeHost::new().with_file(b"/guest/bin/.proot-meta-file.prog", b"4755\n1000\n1000\n");
        let mut config = config();
        assert_eq!(
            handle_exec_enter_end(&mut tracee, &mut host, SYSARG_1, &mut config),
            0
        );
        assert_eq!((config.ruid, config.euid, config.suid), (0, 0, 0));
    }

    #[test]
    fn a_setgid_binary_makes_the_process_the_root_group() {
        let mut tracee = tracee_with_path(b"/guest/bin/prog");
        let mut host =
            FakeHost::new().with_file(b"/guest/bin/.proot-meta-file.prog", b"2755\n1000\n1000\n");
        let mut config = config();
        assert_eq!(
            handle_exec_enter_end(&mut tracee, &mut host, SYSARG_1, &mut config),
            0
        );
        assert_eq!((config.rgid, config.egid, config.sgid), (0, 0, 0));
    }

    #[test]
    fn a_path_outside_the_guestfs_is_ignored() {
        let mut tracee = FakeTracee {
            in_guestfs: false,
            ..tracee_with_path(b"/host/bin/prog")
        };
        let mut host = FakeHost::new();
        let mut config = config();
        assert_eq!(
            handle_exec_enter_end(&mut tracee, &mut host, SYSARG_1, &mut config),
            0
        );
    }

    #[test]
    fn a_directory_permission_error_is_reported() {
        let mut tracee = tracee_with_path(b"/guest/bin/prog");
        // The meta file of the parent directory denies search.
        let mut host = FakeHost::new()
            .with_file(b"/guest/.proot-meta-file.bin", b"644\n1000\n1000\n")
            .with_file(b"/guest/bin/.proot-meta-file.prog", b"755\n1000\n1000\n");
        let mut config = config();
        assert_eq!(
            handle_exec_enter_end(&mut tracee, &mut host, SYSARG_1, &mut config),
            -errno::EACCES
        );
    }

    #[test]
    fn an_unreadable_path_is_an_error() {
        let mut tracee = FakeTracee::new().with_original(SYSARG_2, 0x9000);
        let mut host = FakeHost::new();
        let mut config = config();
        assert_eq!(
            handle_exec_enter_end(&mut tracee, &mut host, SYSARG_2, &mut config),
            -errno::EFAULT
        );
    }
}
