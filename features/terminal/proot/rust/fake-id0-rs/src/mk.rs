//! Port of `extension/fake_id0/mk.c`: mkdir(2)/mknod(2) create a matching meta
//! file.

use crate::helper_functions::{
    check_dir_perms, get_fd_path, get_meta_path, path_exists, read_sysarg_path, write_meta_file,
};
use crate::{Config, Host, Reg, RegVersion, Tracee};

/// `handle_mk_enter_end(tracee, fd_sysarg, path_sysarg, mode_sysarg, config)`:
/// create the meta file of the directory or node to create. See mkdir(2) and
/// mknod(2) for the returned permission errors.
pub fn handle_mk_enter_end(
    tracee: &mut dyn Tracee,
    host: &mut dyn Host,
    fd_sysarg: Reg,
    path_sysarg: Reg,
    mode_sysarg: Reg,
    config: &Config,
) -> i32 {
    let (status, orig_path) = read_sysarg_path(tracee, path_sysarg, RegVersion::Current);
    if status < 0 {
        return status;
    }
    if status == 1 {
        return 0;
    }

    // If the path exists, get out. The syscall itself will return EEXIST.
    if path_exists(host, &orig_path) == 0 {
        return 0;
    }

    let meta_path = match get_meta_path(&orig_path) {
        Ok(meta_path) => meta_path,
        Err(status) => return status,
    };

    let (status, rel_path) = get_fd_path(tracee, fd_sysarg, RegVersion::Current);
    if status < 0 {
        return status;
    }

    let status = check_dir_perms(tracee, host, b'w', &orig_path, &rel_path, config);
    if status < 0 {
        return status;
    }

    let mode = tracee.peek_reg(RegVersion::Original, mode_sysarg) as u32;
    tracee.poke_reg(mode_sysarg, (mode | 0o700) as u64);
    write_meta_file(
        host,
        &meta_path,
        mode,
        config.euid,
        config.egid,
        true,
        config,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::errno;
    use crate::test_support::{FakeHost, FakeTracee};
    use crate::{SYSARG_2, SYSARG_3};

    fn config() -> Config {
        Config {
            euid: 1000,
            egid: 1000,
            umask: 0o022,
            ..Config::default()
        }
    }

    fn tracee(path: &[u8], mode: u32) -> FakeTracee {
        FakeTracee::new()
            .with_current(SYSARG_2, 0x1000)
            .with_original(SYSARG_3, mode as u64)
            .with_memory(0x1000, [path, b"\0"].concat())
    }

    #[test]
    fn a_new_directory_gets_a_meta_file() {
        let mut tracee = tracee(b"/guest/dir", 0o755);
        let mut host = FakeHost::new().with_dir(b"/guest", &[]);
        assert_eq!(
            handle_mk_enter_end(
                &mut tracee,
                &mut host,
                crate::IGNORE_SYSARG,
                SYSARG_2,
                SYSARG_3,
                &config()
            ),
            0
        );
        // The umask applied, as the real mkdir would.
        assert_eq!(
            host.files[b"/guest/.proot-meta-file.dir".as_slice()],
            b"755\n1000\n1000\n"
        );
        // The kernel gets at least 0700 for the owner.
        assert_eq!(tracee.current[&SYSARG_3.0], 0o755);
    }

    #[test]
    fn an_existing_path_gets_no_meta_file() {
        let mut tracee = tracee(b"/guest/dir", 0o755);
        let mut host = FakeHost::new().with_dir(b"/guest/dir", &[]);
        assert_eq!(
            handle_mk_enter_end(
                &mut tracee,
                &mut host,
                crate::IGNORE_SYSARG,
                SYSARG_2,
                SYSARG_3,
                &config()
            ),
            0
        );
        assert!(host.files.is_empty());
    }

    #[test]
    fn a_path_outside_the_guestfs_is_ignored() {
        let mut tracee = FakeTracee {
            in_guestfs: false,
            ..tracee(b"/host/dir", 0o755)
        };
        let mut host = FakeHost::new();
        assert_eq!(
            handle_mk_enter_end(
                &mut tracee,
                &mut host,
                crate::IGNORE_SYSARG,
                SYSARG_2,
                SYSARG_3,
                &config()
            ),
            0
        );
        assert!(host.files.is_empty());
    }

    #[test]
    fn a_parent_without_write_permission_is_denied() {
        let mut tracee = tracee(b"/guest/dir", 0o755);
        let mut host = FakeHost::new()
            .with_dir(b"/guest", &[])
            .with_file(b"/.proot-meta-file.guest", b"555\n1000\n1000\n");
        assert_eq!(
            handle_mk_enter_end(
                &mut tracee,
                &mut host,
                crate::IGNORE_SYSARG,
                SYSARG_2,
                SYSARG_3,
                &config()
            ),
            -errno::EACCES
        );
    }
}
