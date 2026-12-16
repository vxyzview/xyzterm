//! Port of `extension/fake_id0/open.c`: open(2)/openat(2)/creat(2) create the
//! meta files of the files they create, and check the permissions of the
//! existing ones.

use crate::helper_functions::{
    check_dir_perms, get_fd_path, get_meta_path, get_permissions, path_exists, read_sysarg_path,
    write_meta_file,
};
use crate::{errno, Config, Host, Reg, RegVersion, Tracee, IGNORE_SYSARG};

/// `O_ACCMODE` (`fcntl.h`).
pub const O_ACCMODE: u64 = 0o3;
/// `O_RDONLY`.
pub const O_RDONLY: u64 = 0;
/// `O_WRONLY`.
pub const O_WRONLY: u64 = 0o1;
/// `O_RDWR`.
pub const O_RDWR: u64 = 0o2;
/// `O_CREAT`.
pub const O_CREAT: u64 = 0o100;
/// `O_PATH`.
pub const O_PATH: u64 = 0o10000000;

/// `handle_open_enter_end(tracee, fd_sysarg, path_sysarg, flags_sysarg,
/// mode_sysarg, config)`: create the meta file of a new file, or check the
/// permissions of an existing one. See open(2) for the returned permission
/// errors.
pub fn handle_open_enter_end(
    tracee: &mut dyn Tracee,
    host: &mut dyn Host,
    fd_sysarg: Reg,
    path_sysarg: Reg,
    flags_sysarg: Reg,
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

    let meta_path = match get_meta_path(&orig_path) {
        Ok(meta_path) => meta_path,
        Err(status) => return status,
    };

    let flags = if flags_sysarg != IGNORE_SYSARG {
        tracee.peek_reg(RegVersion::Original, flags_sysarg)
    } else {
        O_CREAT
    };

    // If the metafile doesn't exist and we aren't creating a new file, get
    // out.
    if path_exists(host, &meta_path) != 0 && (flags & O_CREAT) != O_CREAT {
        return 0;
    }

    let (status, rel_path) = get_fd_path(tracee, fd_sysarg, RegVersion::Current);
    if status < 0 {
        return status;
    }

    // If the open is a creat (flags is IGNORE) or is meant to create a new
    // file, write a new meta file to match. Note that flags is only
    // compared to O_CREAT because some utilities (like touch) don't use
    // O_TRUNC and O_WRONLY, incorporating other flags instead.
    if (flags & O_CREAT) == O_CREAT {
        // Many open calls include O_CREAT even if the file exists already:
        // its permissions still need to be checked.
        if path_exists(host, &orig_path) == 0 {
            return check_open_permissions(tracee, host, &meta_path, &rel_path, flags, config);
        }

        let status = check_dir_perms(tracee, host, b'w', &meta_path, &rel_path, config);
        if status < 0 {
            return status;
        }

        let mode = tracee.peek_reg(RegVersion::Original, mode_sysarg) as u32;
        tracee.poke_reg(mode_sysarg, (mode | 0o700) as u64);
        return write_meta_file(
            host,
            &meta_path,
            mode,
            config.euid,
            config.egid,
            true,
            config,
        );
    }

    check_open_permissions(tracee, host, &meta_path, &rel_path, flags, config)
}

/// The `check:` label of `handle_open_enter_end()`: check the read permission
/// on the parent directory and the access mode on the file.
fn check_open_permissions(
    tracee: &mut dyn Tracee,
    host: &mut dyn Host,
    meta_path: &[u8],
    rel_path: &[u8],
    flags: u64,
    config: &Config,
) -> i32 {
    let status = check_dir_perms(tracee, host, b'r', meta_path, rel_path, config);
    if status < 0 {
        return status;
    }

    let perms = get_permissions(host, meta_path, config, false);
    let access_mode = flags & O_ACCMODE;

    // 0 = RDONLY, 1 = WRONLY, 2 = RDWR.
    if (access_mode == O_WRONLY && (perms & 2) != 2)
        || (access_mode == O_RDONLY && (perms & 4) != 4)
        || (access_mode == O_RDWR && (perms & 6) != 6)
    {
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
            umask: 0o022,
            ..Config::default()
        }
    }

    fn tracee(path: &[u8], flags: u64, mode: u32) -> FakeTracee {
        FakeTracee::new()
            .with_current(SYSARG_2, 0x1000)
            .with_original(SYSARG_3, flags)
            .with_original(crate::SYSARG_4, mode as u64)
            .with_memory(0x1000, [path, b"\0"].concat())
    }

    #[test]
    fn an_existing_file_without_a_meta_file_is_left_alone() {
        let mut tracee = tracee(b"/guest/file", O_RDONLY, 0);
        let mut host = FakeHost::new().with_file(b"/guest/file", b"");
        assert_eq!(
            handle_open_enter_end(
                &mut tracee,
                &mut host,
                crate::IGNORE_SYSARG,
                SYSARG_2,
                SYSARG_3,
                crate::SYSARG_4,
                &config()
            ),
            0
        );
    }

    #[test]
    fn creating_a_file_writes_its_meta_file() {
        let mut tracee = tracee(b"/guest/file", O_CREAT | O_WRONLY, 0o666);
        let mut host = FakeHost::new().with_dir(b"/guest", &[]);
        assert_eq!(
            handle_open_enter_end(
                &mut tracee,
                &mut host,
                crate::IGNORE_SYSARG,
                SYSARG_2,
                SYSARG_3,
                crate::SYSARG_4,
                &config()
            ),
            0
        );
        // The umask applied: 0o666 & ~0o022 = 0o644.
        assert_eq!(
            host.files[b"/guest/.proot-meta-file.file".as_slice()],
            b"644\n1000\n1000\n"
        );
        assert_eq!(tracee.current[&crate::SYSARG_4.0], 0o766);
    }

    #[test]
    fn creat_has_no_flags_argument_and_creates() {
        // creat(2): handle_open_enter_end(IGNORE, path, IGNORE, mode).
        let mut tracee = tracee(b"/guest/file", 0, 0o600);
        let mut host = FakeHost::new().with_dir(b"/guest", &[]);
        assert_eq!(
            handle_open_enter_end(
                &mut tracee,
                &mut host,
                crate::IGNORE_SYSARG,
                SYSARG_2,
                crate::IGNORE_SYSARG,
                crate::SYSARG_4,
                &config()
            ),
            0
        );
        assert_eq!(
            host.files[b"/guest/.proot-meta-file.file".as_slice()],
            b"600\n1000\n1000\n"
        );
    }

    #[test]
    fn opening_an_existing_file_with_o_creat_checks_permissions() {
        let mut tracee = tracee(b"/guest/file", O_CREAT | O_RDONLY, 0o600);
        let mut host = FakeHost::new()
            .with_file(b"/guest/file", b"")
            .with_file(b"/guest/.proot-meta-file.file", b"200\n1000\n1000\n");
        assert_eq!(
            handle_open_enter_end(
                &mut tracee,
                &mut host,
                crate::IGNORE_SYSARG,
                SYSARG_2,
                SYSARG_3,
                crate::SYSARG_4,
                &config()
            ),
            -errno::EACCES
        );
    }

    #[test]
    fn a_read_only_open_of_a_readable_file_is_allowed() {
        let mut tracee = tracee(b"/guest/file", O_RDONLY, 0);
        let mut host = FakeHost::new()
            .with_file(b"/guest/file", b"")
            .with_file(b"/guest/.proot-meta-file.file", b"400\n1000\n1000\n");
        assert_eq!(
            handle_open_enter_end(
                &mut tracee,
                &mut host,
                crate::IGNORE_SYSARG,
                SYSARG_2,
                SYSARG_3,
                crate::SYSARG_4,
                &config()
            ),
            0
        );
    }

    #[test]
    fn a_write_open_of_a_read_only_file_is_denied() {
        let mut tracee = tracee(b"/guest/file", O_WRONLY, 0);
        let mut host = FakeHost::new()
            .with_file(b"/guest/file", b"")
            .with_file(b"/guest/.proot-meta-file.file", b"400\n1000\n1000\n");
        assert_eq!(
            handle_open_enter_end(
                &mut tracee,
                &mut host,
                crate::IGNORE_SYSARG,
                SYSARG_2,
                SYSARG_3,
                crate::SYSARG_4,
                &config()
            ),
            -errno::EACCES
        );
    }

    #[test]
    fn a_read_write_open_needs_both() {
        let mut tracee = tracee(b"/guest/file", O_RDWR, 0);
        let mut host = FakeHost::new()
            .with_file(b"/guest/file", b"")
            .with_file(b"/guest/.proot-meta-file.file", b"400\n1000\n1000\n");
        assert_eq!(
            handle_open_enter_end(
                &mut tracee,
                &mut host,
                crate::IGNORE_SYSARG,
                SYSARG_2,
                SYSARG_3,
                crate::SYSARG_4,
                &config()
            ),
            -errno::EACCES
        );
    }

    #[test]
    fn a_path_outside_the_guestfs_is_ignored() {
        let mut tracee = FakeTracee {
            in_guestfs: false,
            ..tracee(b"/host/file", O_CREAT | O_WRONLY, 0o666)
        };
        let mut host = FakeHost::new();
        assert_eq!(
            handle_open_enter_end(
                &mut tracee,
                &mut host,
                crate::IGNORE_SYSARG,
                SYSARG_2,
                SYSARG_3,
                crate::SYSARG_4,
                &config()
            ),
            0
        );
        assert!(host.files.is_empty());
    }

    #[test]
    fn the_fd_argument_is_the_parent_directory() {
        let mut tracee =
            tracee(b"/guest/file", O_CREAT | O_WRONLY, 0o600).with_current(SYSARG_1, 3);
        tracee.fd_paths.insert(3, b"/guest".to_vec());
        let mut host = FakeHost::new().with_dir(b"/guest", &[]);
        assert_eq!(
            handle_open_enter_end(
                &mut tracee,
                &mut host,
                SYSARG_1,
                SYSARG_2,
                SYSARG_3,
                crate::SYSARG_4,
                &config()
            ),
            0
        );
        assert_eq!(
            host.files[b"/guest/.proot-meta-file.file".as_slice()],
            b"600\n1000\n1000\n"
        );
    }
}
