//! Port of `extension/fake_id0/chown.c`: the chown(2) family, through the meta
//! file when USERLAND is defined (the app build), by swapping the emulated
//! ids for the host ones otherwise.

use crate::helper_functions::{
    check_dir_perms, get_fd_path, get_host_gid, get_host_uid, get_meta_path, path_exists,
    read_meta_file, read_sysarg_path, write_meta_file,
};
use crate::{as_int, errno, Config, Host, Reg, RegVersion, Tracee, IGNORE_SYSARG};

/// `handle_chown_enter_end(tracee, path_sysarg, owner_sysarg, group_sysarg,
/// fd_sysarg, dirfd_sysarg, config)` (`#ifdef USERLAND`): change the meta file
/// to reflect the arguments sent to chown/lchown/fchown/fchownat if it
/// exists. See chown(2) for the returned permission errors.
#[allow(clippy::too_many_arguments)]
pub fn handle_chown_enter_end(
    tracee: &mut dyn Tracee,
    host: &mut dyn Host,
    path_sysarg: Reg,
    owner_sysarg: Reg,
    group_sysarg: Reg,
    fd_sysarg: Reg,
    dirfd_sysarg: Reg,
    config: &Config,
) -> i32 {
    let (status, path) = if path_sysarg == IGNORE_SYSARG {
        get_fd_path(tracee, fd_sysarg, RegVersion::Current)
    } else {
        read_sysarg_path(tracee, path_sysarg, RegVersion::Current)
    };
    if status < 0 {
        return status;
    } else if status == 1 {
        // If the path exists outside the guestfs, drop the syscall.
        tracee.set_sysnum(crate::pr::getuid);
        return 0;
    }

    let meta_path = match get_meta_path(&path) {
        Ok(meta_path) => meta_path,
        Err(status) => return status,
    };

    if path_exists(host, &meta_path) != 0 {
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

    let (mode, read_owner, read_group) = read_meta_file(host, &meta_path, config);

    let mut owner = tracee.peek_reg(RegVersion::Original, owner_sysarg) as u32;
    // When chown is called without an owner, eg. chown :1000 'file', the
    // owner argument is implicitly -1: keep the meta file's.
    if as_int(owner as u64) == -1 {
        owner = read_owner;
    }

    let mut group = tracee.peek_reg(RegVersion::Original, group_sysarg) as u32;
    // Likewise for the group: chown 1000 'file' passes -1.
    if as_int(group as u64) == -1 {
        group = read_group;
    }

    if config.euid == 0 {
        write_meta_file(host, &meta_path, mode, owner, group, false, config);
    }
    // TODO Handle chown properly: owner can only change the group of a file
    // to another group they belong to.
    else if config.euid == read_owner {
        write_meta_file(host, &meta_path, mode, read_owner, group, false, config);
        tracee.poke_reg(owner_sysarg, read_owner as u64);
    } else {
        return -errno::EPERM;
    }

    tracee.set_sysnum(crate::pr::getuid);

    0
}

/// `handle_chown_enter_end(tracee, config, uid_sysarg, gid_sysarg)`
/// (`#ifndef USERLAND`): swap the actual and emulated ids to get a chance of
/// success from the kernel.
pub fn handle_chown_enter_end_without_userland(
    tracee: &mut dyn Tracee,
    host: &dyn Host,
    config: &Config,
    uid_sysarg: Reg,
    gid_sysarg: Reg,
) -> i32 {
    let uid = tracee.peek_reg(RegVersion::Original, uid_sysarg);
    let gid = tracee.peek_reg(RegVersion::Original, gid_sysarg);

    if uid == config.ruid as u64 {
        tracee.poke_reg(uid_sysarg, get_host_uid(host) as u64);
    }
    if gid == config.rgid as u64 {
        tracee.poke_reg(gid_sysarg, get_host_gid(host) as u64);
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
            ruid: 1000,
            euid: 1000,
            rgid: 1000,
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
    fn chown_without_a_meta_file_does_nothing() {
        let mut tracee = tracee_with_path(b"/guest/file");
        let mut host = FakeHost::new();
        assert_eq!(
            handle_chown_enter_end(
                &mut tracee,
                &mut host,
                SYSARG_1,
                SYSARG_2,
                SYSARG_3,
                IGNORE_SYSARG,
                IGNORE_SYSARG,
                &config()
            ),
            0
        );
    }

    #[test]
    fn chown_outside_the_guestfs_is_dropped() {
        let mut tracee = FakeTracee {
            in_guestfs: false,
            ..tracee_with_path(b"/host/file")
        };
        let mut host = FakeHost::new();
        assert_eq!(
            handle_chown_enter_end(
                &mut tracee,
                &mut host,
                SYSARG_1,
                SYSARG_2,
                SYSARG_3,
                IGNORE_SYSARG,
                IGNORE_SYSARG,
                &config()
            ),
            0
        );
        assert_eq!(tracee.sysnum_current, crate::pr::getuid);
    }

    #[test]
    fn a_non_owner_cannot_chown() {
        let mut tracee = tracee_with_path(b"/guest/file");
        let mut host =
            FakeHost::new().with_file(b"/guest/.proot-meta-file.file", b"644\n2000\n2000\n");
        assert_eq!(
            handle_chown_enter_end(
                &mut tracee,
                &mut host,
                SYSARG_1,
                SYSARG_2,
                SYSARG_3,
                IGNORE_SYSARG,
                IGNORE_SYSARG,
                &config()
            ),
            -errno::EPERM
        );
    }

    #[test]
    fn the_owner_may_change_the_group() {
        let mut tracee = tracee_with_path(b"/guest/file")
            .with_original(SYSARG_2, u32::MAX as u64)
            .with_original(SYSARG_3, 2000);
        let mut host =
            FakeHost::new().with_file(b"/guest/.proot-meta-file.file", b"644\n1000\n1000\n");
        assert_eq!(
            handle_chown_enter_end(
                &mut tracee,
                &mut host,
                SYSARG_1,
                SYSARG_2,
                SYSARG_3,
                IGNORE_SYSARG,
                IGNORE_SYSARG,
                &config()
            ),
            0
        );
        assert_eq!(
            host.files[b"/guest/.proot-meta-file.file".as_slice()],
            b"644\n1000\n2000\n"
        );
        // The owner stays the meta file's.
        assert_eq!(tracee.current[&SYSARG_2.0], 1000);
        assert_eq!(tracee.sysnum_current, crate::pr::getuid);
    }

    #[test]
    fn root_may_change_the_owner() {
        let mut tracee = tracee_with_path(b"/guest/file")
            .with_original(SYSARG_2, 3000)
            .with_original(SYSARG_3, u32::MAX as u64);
        let mut host =
            FakeHost::new().with_file(b"/guest/.proot-meta-file.file", b"644\n1000\n1000\n");
        let config = Config {
            euid: 0,
            ..Config::default()
        };
        assert_eq!(
            handle_chown_enter_end(
                &mut tracee,
                &mut host,
                SYSARG_1,
                SYSARG_2,
                SYSARG_3,
                IGNORE_SYSARG,
                IGNORE_SYSARG,
                &config
            ),
            0
        );
        assert_eq!(
            host.files[b"/guest/.proot-meta-file.file".as_slice()],
            b"644\n3000\n1000\n"
        );
    }

    #[test]
    fn the_fd_is_the_path_when_none_is_given() {
        let mut tracee = FakeTracee::new().with_current(SYSARG_2, 8);
        tracee.fd_paths.insert(8, b"/guest/file".to_vec());
        let mut host =
            FakeHost::new().with_file(b"/guest/.proot-meta-file.file", b"644\n1000\n1000\n");
        assert_eq!(
            handle_chown_enter_end(
                &mut tracee,
                &mut host,
                IGNORE_SYSARG,
                SYSARG_2,
                SYSARG_3,
                SYSARG_2,
                IGNORE_SYSARG,
                &config()
            ),
            0
        );
    }

    #[test]
    fn the_host_id_replaces_the_emulated_one() {
        let mut tracee = FakeTracee::new()
            .with_original(SYSARG_2, 1000)
            .with_original(SYSARG_3, 1000);
        let mut host = FakeHost::new();
        host.uid = 2000;
        host.gid = 2001;
        assert_eq!(
            handle_chown_enter_end_without_userland(
                &mut tracee,
                &host,
                &config(),
                SYSARG_2,
                SYSARG_3
            ),
            0
        );
        assert_eq!(tracee.current[&SYSARG_2.0], 2000);
        assert_eq!(tracee.current[&SYSARG_3.0], 2001);
    }

    #[test]
    fn another_id_is_left_alone() {
        let mut tracee = FakeTracee::new()
            .with_original(SYSARG_2, 3000)
            .with_original(SYSARG_3, 3000);
        let host = FakeHost::new();
        assert_eq!(
            handle_chown_enter_end_without_userland(
                &mut tracee,
                &host,
                &config(),
                SYSARG_2,
                SYSARG_3
            ),
            0
        );
        // Nothing was poked: the CURRENT bank still reads the ORIGINAL one.
        assert_eq!(tracee.peek_reg(RegVersion::Current, SYSARG_2), 3000);
        assert_eq!(tracee.peek_reg(RegVersion::Current, SYSARG_3), 3000);
    }
}
