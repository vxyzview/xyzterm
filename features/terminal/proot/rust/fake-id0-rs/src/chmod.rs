//! Port of `extension/fake_id0/chmod.c` (`#ifdef USERLAND`): the chmod(2)
//! family and the setxattr(2) family, whose meta file holds the mode.

use crate::helper_functions::peek_result;
use crate::helper_functions::{
    check_dir_perms, get_fd_path, get_meta_path, path_exists, read_meta_file, read_sysarg_path,
    resolve_proc_fd_path, write_meta_file,
};
use crate::{errno, Config, Host, Reg, RegVersion, Tracee, IGNORE_SYSARG};

/// `ACL_ACCESS_XATTR` (`chmod.c`): the extended attribute a POSIX ACL is set
/// through.
pub const ACL_ACCESS_XATTR: &[u8] = b"system.posix_acl_access";

/// The mode bits of `sys/stat.h` this file names.
pub mod stat_mode {
    pub const S_IRUSR: u32 = 0o400;
    pub const S_IWUSR: u32 = 0o200;
    pub const S_IXUSR: u32 = 0o100;
    pub const S_IXGRP: u32 = 0o010;
    pub const S_IXOTH: u32 = 0o001;
    pub const S_IRWXU: u32 = 0o700;
    pub const S_IRWXG: u32 = 0o070;
    pub const S_IRWXO: u32 = 0o007;
    pub const S_IFMT: u32 = 0o170000;
    pub const S_IFDIR: u32 = 0o040000;
    pub const S_IFREG: u32 = 0o100000;
    pub const S_IFLNK: u32 = 0o120000;
    pub const S_ISUID: u32 = 0o4000;
    pub const S_ISGID: u32 = 0o2000;
}

/// `get_target_path(tracee, path, path_sysarg, fd_sysarg)`: the host path of
/// the file `path_sysarg` names, or of the file `fd_sysarg` is open on when
/// `path_sysarg` is IGNORE_SYSARG. Returns 1 if that file isn't in the
/// guestfs, -errno on error, 0 otherwise, with the path.
fn get_target_path(tracee: &mut dyn Tracee, path_sysarg: Reg, fd_sysarg: Reg) -> (i32, Vec<u8>) {
    if path_sysarg == IGNORE_SYSARG {
        return get_fd_path(tracee, fd_sysarg, RegVersion::Current);
    }

    let (mut status, mut path) = read_sysarg_path(tracee, path_sysarg, RegVersion::Current);
    // chmod("/proc/self/fd/<n>") is how programs change the mode of a file
    // they have open where the kernel lacks fchmodat2(2).
    if status == 1 {
        let resolved = resolve_proc_fd_path(tracee, &mut path);
        if resolved >= 0 {
            status = resolved;
        }
    }
    (status, path)
}

/// `get_real_mode(mode, path)`: the mode to give the real file at `path` when
/// its meta file records `mode`. The kernel still checks the real mode,
/// execute permission in particular, so it follows the recorded one, except
/// that its owner, which every emulated user really is, keeps read and write
/// access (and search access to directories), and that set-id bits stay in
/// the meta file.
pub fn get_real_mode(host: &mut dyn Host, mode: u32, path: &[u8]) -> u32 {
    use stat_mode::*;

    let mut real_mode = (mode & 0o1777) | S_IRUSR | S_IWUSR;
    let is_directory = host
        .lstat(path)
        .map(|stat| (stat.mode & S_IFMT) == S_IFDIR)
        .unwrap_or(false);
    if (mode & (S_IXUSR | S_IXGRP | S_IXOTH)) != 0 || is_directory {
        real_mode |= S_IXUSR;
    }
    real_mode
}

/// `handle_chmod_enter_end(tracee, path_sysarg, mode_sysarg, fd_sysarg,
/// dirfd_sysarg, config)`: if the meta file of the file exists, let the
/// kernel apply the new permissions to the real file and have
/// [`handle_chmod_exit_end`] write them to the meta file. See chmod(2) for
/// the returned permission errors.
pub fn handle_chmod_enter_end(
    tracee: &mut dyn Tracee,
    host: &mut dyn Host,
    path_sysarg: Reg,
    mode_sysarg: Reg,
    fd_sysarg: Reg,
    dirfd_sysarg: Reg,
    config: &mut Config,
) -> i32 {
    config.pending_path = None;

    // path_sysarg is set to IGNORE for fchmod.
    let (status, path) = get_target_path(tracee, path_sysarg, fd_sysarg);
    if status < 0 {
        return status;
    } else if status == 1 {
        // If the file exists outside the guestfs, drop the syscall.
        tracee.set_sysnum(crate::pr::getuid);
        return 0;
    }

    // The C ignores get_meta_path()'s status here.
    let Ok(meta_path) = get_meta_path(&path) else {
        return 0;
    };
    if path_exists(host, &meta_path) < 0 {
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

    let (_, owner, _) = read_meta_file(host, &meta_path, config);
    if config.euid != owner && config.euid != 0 {
        return -errno::EPERM;
    }

    // Like the kernel, use only the permission bits: callers such as cp -p
    // pass a whole st_mode, file type included.
    let call_mode = (tracee.peek_reg(RegVersion::Original, mode_sysarg) & 0o7777) as u32;

    // The kernel may still reject the call: write the meta file only once it
    // has applied the mode.
    config.pending_path = Some(path.clone());
    config.pending_mode = call_mode;

    let real_mode = get_real_mode(host, call_mode, &path);
    tracee.poke_reg(mode_sysarg, real_mode as u64);
    0
}

/// `handle_chmod_exit_end(tracee, config)`: write to the meta file the mode
/// [`handle_chmod_enter_end`] left pending, if the syscall succeeded.
pub fn handle_chmod_exit_end(
    tracee: &mut dyn Tracee,
    host: &mut dyn Host,
    config: &mut Config,
) -> i32 {
    let mut status = 0;
    let Some(pending_path) = config.pending_path.take() else {
        return 0;
    };

    if peek_result(tracee, RegVersion::Current) == 0 {
        if let Ok(meta_path) = get_meta_path(&pending_path) {
            if path_exists(host, &meta_path) == 0 {
                let (_, owner, group) = read_meta_file(host, &meta_path, config);
                status = write_meta_file(
                    host,
                    &meta_path,
                    config.pending_mode,
                    owner,
                    group,
                    false,
                    config,
                );
            }
        }
    }

    status
}

/// `handle_acl_enter_end(tracee, path_sysarg, fd_sysarg, config)`: setting the
/// `system.posix_acl_access` attribute of a file sets its permission bits as
/// well, see acl(5). If the meta file of the file exists, check the caller
/// may change its mode and have [`handle_acl_exit_end`] copy the permission
/// bits the kernel derives from the ACL to the meta file.
pub fn handle_acl_enter_end(
    tracee: &mut dyn Tracee,
    host: &mut dyn Host,
    path_sysarg: Reg,
    fd_sysarg: Reg,
    config: &mut Config,
) -> i32 {
    config.pending_path = None;

    let address = tracee.peek_reg(RegVersion::Current, crate::SYSARG_2);
    let name = match tracee.read_string(address, ACL_ACCESS_XATTR.len() + 1) {
        Ok(name) => name,
        Err(_) => return 0,
    };
    if name.len() != ACL_ACCESS_XATTR.len() + 1
        || name[ACL_ACCESS_XATTR.len()] != 0
        || &name[..ACL_ACCESS_XATTR.len()] != ACL_ACCESS_XATTR
    {
        return 0;
    }

    let (status, path) = get_target_path(tracee, path_sysarg, fd_sysarg);
    let Ok(meta_path) = get_meta_path(&path) else {
        return 0;
    };
    if status != 0 || path_exists(host, &meta_path) < 0 {
        return 0;
    }

    let (_, owner, _) = read_meta_file(host, &meta_path, config);
    if config.euid != owner && config.euid != 0 {
        return -errno::EPERM;
    }

    config.pending_path = Some(path);
    0
}

/// `handle_acl_exit_end(tracee, config)`: copy to the meta file the
/// permission bits the real file got from the ACL [`handle_acl_enter_end`]
/// let through, if the syscall succeeded, then give back to the real owner
/// the access [`get_real_mode`] keeps.
pub fn handle_acl_exit_end(
    tracee: &mut dyn Tracee,
    host: &mut dyn Host,
    config: &mut Config,
) -> i32 {
    let Some(pending_path) = config.pending_path.take() else {
        return 0;
    };

    if peek_result(tracee, RegVersion::Current) != 0 {
        return 0;
    }

    let Ok(meta_path) = get_meta_path(&pending_path) else {
        return 0;
    };
    if path_exists(host, &meta_path) != 0 {
        return 0;
    }
    let Ok(statl) = host.lstat(&pending_path) else {
        return 0;
    };

    let (mode, owner, group) = read_meta_file(host, &meta_path, config);
    let mode = (mode & 0o7000) | (statl.mode & 0o777);
    if write_meta_file(host, &meta_path, mode, owner, group, false, config) == 0 {
        let real_mode = get_real_mode(host, mode, &pending_path);
        if real_mode != (statl.mode & 0o7777) {
            host.chmod(&pending_path, real_mode);
        }
    }

    0
}

/// `AT_SYMLINK_NOFOLLOW` (`fcntl.h`).
pub const AT_SYMLINK_NOFOLLOW: u64 = 0x100;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{FakeHost, FakeTracee};
    use crate::{SYSARG_1, SYSARG_2, SYSARG_3};

    fn config() -> Config {
        Config {
            euid: 1000,
            ruid: 1000,
            egid: 1000,
            ..Config::default()
        }
    }

    fn tracee_with_path(path: &[u8]) -> FakeTracee {
        FakeTracee::new()
            .with_current(SYSARG_1, 0x1000)
            .with_memory(0x1000, [path, b"\0"].concat())
    }

    #[test]
    fn a_target_path_is_read_from_the_path_sysarg() {
        let mut tracee = tracee_with_path(b"/guest/file");
        let (status, path) = get_target_path(&mut tracee, SYSARG_1, IGNORE_SYSARG);
        assert_eq!(status, 0);
        assert_eq!(path, b"/guest/file");
    }

    #[test]
    fn a_target_path_is_read_from_the_fd_when_the_path_is_ignored() {
        let mut tracee = FakeTracee::new().with_current(SYSARG_2, 5);
        tracee.fd_paths.insert(5, b"/guest/file".to_vec());
        let (status, path) = get_target_path(&mut tracee, IGNORE_SYSARG, SYSARG_2);
        assert_eq!(status, 0);
        assert_eq!(path, b"/guest/file");
    }

    #[test]
    fn a_proc_fd_target_path_is_resolved() {
        let mut tracee = FakeTracee {
            in_guestfs: false,
            ..FakeTracee::new()
        }
        .with_current(SYSARG_1, 0x1000)
        .with_memory(0x1000, b"/proc/self/fd/3\0".to_vec());
        tracee.fd_paths.insert(3, b"/host/file".to_vec());
        // The path isn't in the guestfs, but the descriptor target is
        // resolved to it and the check is made again: the fake says the
        // target is in the guestfs only if it starts with the prefix.
        tracee.in_guestfs = false;
        let (status, path) = get_target_path(&mut tracee, SYSARG_1, IGNORE_SYSARG);
        assert_eq!(status, 1);
        assert_eq!(path, b"/host/file");
    }

    #[test]
    fn the_real_mode_keeps_read_and_write_for_the_owner() {
        let mut host = FakeHost::new();
        assert_eq!(get_real_mode(&mut host, 0o400, b"/file"), 0o600);
    }

    #[test]
    fn the_real_mode_keeps_search_for_executables() {
        let mut host = FakeHost::new();
        assert_eq!(get_real_mode(&mut host, 0o011, b"/file"), 0o711);
    }

    #[test]
    fn the_real_mode_gives_search_to_directories() {
        let mut host = FakeHost::new().with_dir(b"/dir", &[]);
        assert_eq!(get_real_mode(&mut host, 0o600, b"/dir"), 0o700);
    }

    #[test]
    fn the_real_mode_drops_set_id_bits() {
        let mut host = FakeHost::new();
        assert_eq!(get_real_mode(&mut host, 0o4755, b"/file"), 0o755);
    }

    #[test]
    fn chmod_of_a_file_outside_the_guestfs_is_dropped() {
        let mut tracee = FakeTracee {
            in_guestfs: false,
            ..tracee_with_path(b"/host/file")
        };
        let mut host = FakeHost::new();
        let mut config = config();
        assert_eq!(
            handle_chmod_enter_end(
                &mut tracee,
                &mut host,
                SYSARG_1,
                SYSARG_2,
                IGNORE_SYSARG,
                IGNORE_SYSARG,
                &mut config
            ),
            0
        );
        assert_eq!(tracee.sysnum_current, crate::pr::getuid);
    }

    #[test]
    fn chmod_without_a_meta_file_does_nothing() {
        let mut tracee = tracee_with_path(b"/guest/file");
        let mut host = FakeHost::new();
        let mut config = config();
        assert_eq!(
            handle_chmod_enter_end(
                &mut tracee,
                &mut host,
                SYSARG_1,
                SYSARG_2,
                IGNORE_SYSARG,
                IGNORE_SYSARG,
                &mut config
            ),
            0
        );
        assert!(config.pending_path.is_none());
    }

    #[test]
    fn chmod_by_a_non_owner_is_denied() {
        let mut tracee = tracee_with_path(b"/guest/file");
        let mut host =
            FakeHost::new().with_file(b"/guest/.proot-meta-file.file", b"644\n2000\n2000\n");
        let mut config = config();
        assert_eq!(
            handle_chmod_enter_end(
                &mut tracee,
                &mut host,
                SYSARG_1,
                SYSARG_2,
                IGNORE_SYSARG,
                IGNORE_SYSARG,
                &mut config
            ),
            -errno::EPERM
        );
    }

    #[test]
    fn chmod_by_the_owner_keeps_the_mode_pending() {
        let mut tracee = tracee_with_path(b"/guest/file").with_original(SYSARG_2, 0o640);
        let mut host = FakeHost::new()
            .with_file(b"/guest/.proot-meta-file.file", b"644\n1000\n1000\n")
            .with_file(b"/guest/file", b"");
        let mut config = config();
        assert_eq!(
            handle_chmod_enter_end(
                &mut tracee,
                &mut host,
                SYSARG_1,
                SYSARG_2,
                IGNORE_SYSARG,
                IGNORE_SYSARG,
                &mut config
            ),
            0
        );
        assert_eq!(
            config.pending_path.as_deref(),
            Some(b"/guest/file".as_slice())
        );
        assert_eq!(config.pending_mode, 0o640);
        // The kernel got the real mode: the recorded one, rw kept for the
        // owner (no exec bit, and the file isn't a directory).
        assert_eq!(tracee.current[&SYSARG_2.0], 0o640);
    }

    #[test]
    fn chmod_by_root_is_allowed() {
        let mut tracee = tracee_with_path(b"/guest/file").with_original(SYSARG_2, 0o600);
        let mut host = FakeHost::new()
            .with_file(b"/guest/.proot-meta-file.file", b"644\n2000\n2000\n")
            .with_file(b"/guest/file", b"");
        let mut config = Config {
            euid: 0,
            ..Config::default()
        };
        assert_eq!(
            handle_chmod_enter_end(
                &mut tracee,
                &mut host,
                SYSARG_1,
                SYSARG_2,
                IGNORE_SYSARG,
                IGNORE_SYSARG,
                &mut config
            ),
            0
        );
        assert!(config.pending_path.is_some());
    }

    #[test]
    fn a_successful_chmod_writes_the_meta_file() {
        let mut tracee = FakeTracee::new();
        tracee.set_result(0);
        let mut host =
            FakeHost::new().with_file(b"/guest/.proot-meta-file.file", b"644\n1000\n1000\n");
        let mut config = Config {
            pending_path: Some(b"/guest/file".to_vec()),
            pending_mode: 0o600,
            ..config()
        };
        assert_eq!(
            handle_chmod_exit_end(&mut tracee, &mut host, &mut config),
            0
        );
        assert_eq!(
            host.files[b"/guest/.proot-meta-file.file".as_slice()],
            b"600\n1000\n1000\n"
        );
        assert!(config.pending_path.is_none());
    }

    #[test]
    fn a_failed_chmod_leaves_the_meta_file_alone() {
        let mut tracee = FakeTracee::new();
        tracee.set_result(-errno::EPERM);
        let mut host =
            FakeHost::new().with_file(b"/guest/.proot-meta-file.file", b"644\n1000\n1000\n");
        let mut config = Config {
            pending_path: Some(b"/guest/file".to_vec()),
            pending_mode: 0o600,
            ..config()
        };
        assert_eq!(
            handle_chmod_exit_end(&mut tracee, &mut host, &mut config),
            0
        );
        assert_eq!(
            host.files[b"/guest/.proot-meta-file.file".as_slice()],
            b"644\n1000\n1000\n"
        );
    }

    #[test]
    fn nothing_pending_is_nothing_to_do() {
        let mut tracee = FakeTracee::new();
        let mut host = FakeHost::new();
        let mut config = config();
        assert_eq!(
            handle_chmod_exit_end(&mut tracee, &mut host, &mut config),
            0
        );
        assert!(host.files.is_empty());
    }

    #[test]
    fn an_acl_of_another_attribute_is_ignored() {
        let mut tracee = FakeTracee::new()
            .with_current(crate::SYSARG_2, 0x1000)
            .with_memory(0x1000, b"user.other\0".to_vec());
        let mut host = FakeHost::new();
        let mut config = config();
        assert_eq!(
            handle_acl_enter_end(
                &mut tracee,
                &mut host,
                IGNORE_SYSARG,
                IGNORE_SYSARG,
                &mut config
            ),
            0
        );
        assert!(config.pending_path.is_none());
    }

    #[test]
    fn a_truncated_acl_name_is_ignored() {
        let mut tracee = FakeTracee::new()
            .with_current(crate::SYSARG_2, 0x1000)
            .with_memory(0x1000, b"system.posix_acl_access".to_vec());
        let mut host = FakeHost::new();
        let mut config = config();
        assert_eq!(
            handle_acl_enter_end(
                &mut tracee,
                &mut host,
                IGNORE_SYSARG,
                IGNORE_SYSARG,
                &mut config
            ),
            0
        );
        assert!(config.pending_path.is_none());
    }

    #[test]
    fn an_acl_by_a_non_owner_is_denied() {
        let mut tracee = FakeTracee::new()
            .with_current(crate::SYSARG_2, 0x1000)
            .with_memory(0x1000, b"system.posix_acl_access\0".to_vec())
            .with_current(SYSARG_1, 6);
        tracee.fd_paths.insert(6, b"/guest/file".to_vec());
        let mut host =
            FakeHost::new().with_file(b"/guest/.proot-meta-file.file", b"644\n2000\n2000\n");
        let mut config = config();
        assert_eq!(
            handle_acl_enter_end(&mut tracee, &mut host, IGNORE_SYSARG, SYSARG_1, &mut config),
            -errno::EPERM
        );
    }

    #[test]
    fn an_acl_by_the_owner_is_kept_pending() {
        let mut tracee = FakeTracee::new()
            .with_current(crate::SYSARG_2, 0x1000)
            .with_memory(0x1000, b"system.posix_acl_access\0".to_vec())
            .with_current(SYSARG_1, 6);
        tracee.fd_paths.insert(6, b"/guest/file".to_vec());
        let mut host =
            FakeHost::new().with_file(b"/guest/.proot-meta-file.file", b"644\n1000\n1000\n");
        let mut config = config();
        assert_eq!(
            handle_acl_enter_end(&mut tracee, &mut host, IGNORE_SYSARG, SYSARG_1, &mut config),
            0
        );
        assert_eq!(
            config.pending_path.as_deref(),
            Some(b"/guest/file".as_slice())
        );
    }

    #[test]
    fn a_successful_acl_copies_the_permission_bits() {
        let mut tracee = FakeTracee::new();
        tracee.set_result(0);
        let mut host = FakeHost::new()
            .with_file(b"/guest/.proot-meta-file.file", b"4644\n1000\n1000\n")
            .with_mode(b"/guest/file", 0o640);
        let mut config = Config {
            pending_path: Some(b"/guest/file".to_vec()),
            ..config()
        };
        assert_eq!(handle_acl_exit_end(&mut tracee, &mut host, &mut config), 0);
        // The set-id bit is kept from the meta file, the permission bits
        // come from the real file.
        assert_eq!(
            host.files[b"/guest/.proot-meta-file.file".as_slice()],
            b"4640\n1000\n1000\n"
        );
        assert!(config.pending_path.is_none());
    }

    #[test]
    fn a_failed_acl_leaves_the_meta_file_alone() {
        let mut tracee = FakeTracee::new();
        tracee.set_result(-errno::EPERM);
        let mut host = FakeHost::new()
            .with_file(b"/guest/.proot-meta-file.file", b"644\n1000\n1000\n")
            .with_mode(b"/guest/file", 0o640);
        let mut config = Config {
            pending_path: Some(b"/guest/file".to_vec()),
            ..config()
        };
        assert_eq!(handle_acl_exit_end(&mut tracee, &mut host, &mut config), 0);
        assert_eq!(
            host.files[b"/guest/.proot-meta-file.file".as_slice()],
            b"644\n1000\n1000\n"
        );
        assert!(config.pending_path.is_none());
    }

    #[test]
    fn a_short_path_for_the_dirfd_is_read() {
        // fchmodat's dirfd argument, SYSARG_3, is IGNORE for fchmod.
        let mut tracee = FakeTracee::new().with_current(SYSARG_3, 4);
        tracee.fd_paths.insert(4, b"/guest".to_vec());
        let (status, path) = get_fd_path(&mut tracee, SYSARG_3, RegVersion::Current);
        assert_eq!(status, 0);
        assert_eq!(path, b"/guest");
    }
}
