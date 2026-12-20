//! Port of `extension/fake_id0/rename.c`: check the write permissions of both
//! parent directories at the entry stage, move the meta files at the exit
//! stage.

use crate::helper_functions::{
    check_dir_perms, get_fd_path, get_meta_path, path_exists, read_meta_file, read_sysarg_path,
    write_meta_file,
};
use crate::{Config, Host, IGNORE_SYSARG, Reg, RegVersion, Tracee};

/// `RENAME_EXCHANGE` (`linux/fs.h`).
pub const RENAME_EXCHANGE: u32 = 1 << 1;
/// `RENAME_WHITEOUT`.
pub const RENAME_WHITEOUT: u32 = 1 << 2;

/// `exchange_meta_files(meta_path, new_meta_path, config)`: swap the meta
/// files of the two paths a renameat2(RENAME_EXCHANGE) exchanged. When only
/// one of them has a meta file, it moves to the other.
pub fn exchange_meta_files(
    host: &mut dyn Host,
    meta_path: &[u8],
    new_meta_path: &[u8],
    config: &Config,
) {
    let old_exists = path_exists(host, meta_path) == 0;
    let new_exists = path_exists(host, new_meta_path) == 0;

    let old = if old_exists {
        Some(read_meta_file(host, meta_path, config))
    } else {
        None
    };
    let new = if new_exists {
        Some(read_meta_file(host, new_meta_path, config))
    } else {
        None
    };

    if let Some((mode, uid, gid)) = old {
        write_meta_file(host, new_meta_path, mode, uid, gid, false, config);
    } else if new_exists {
        host.unlink(new_meta_path);
    }

    if let Some((mode, uid, gid)) = new {
        write_meta_file(host, meta_path, mode, uid, gid, false, config);
    } else if old_exists {
        host.unlink(meta_path);
    }
}

/// `handle_rename_enter_end(tracee, oldfd_sysarg, oldpath_sysarg,
/// newfd_sysarg, newpath_sysarg, config)`: check the write permission on both
/// parent directories in their meta files. See rename(2) for the returned
/// errors.
pub fn handle_rename_enter_end(
    tracee: &mut dyn Tracee,
    host: &mut dyn Host,
    oldfd_sysarg: Reg,
    oldpath_sysarg: Reg,
    newfd_sysarg: Reg,
    newpath_sysarg: Reg,
    config: &Config,
) -> i32 {
    let (status, oldpath) = read_sysarg_path(tracee, oldpath_sysarg, RegVersion::Current);
    if status < 0 {
        return status;
    }
    if status == 1 {
        return 0;
    }

    let (status, newpath) = read_sysarg_path(tracee, newpath_sysarg, RegVersion::Current);
    if status < 0 {
        return status;
    }
    if status == 1 {
        return 0;
    }

    let (status, rel_oldpath) = get_fd_path(tracee, oldfd_sysarg, RegVersion::Current);
    if status < 0 {
        return status;
    }

    let (status, rel_newpath) = get_fd_path(tracee, newfd_sysarg, RegVersion::Current);
    if status < 0 {
        return status;
    }

    let status = check_dir_perms(tracee, host, b'w', &oldpath, &rel_oldpath, config);
    if status < 0 {
        return status;
    }

    let status = check_dir_perms(tracee, host, b'w', &newpath, &rel_newpath, config);
    if status < 0 {
        return status;
    }

    0
}

/// `handle_rename_exit_end(tracee, oldpath_sysarg, newpath_sysarg,
/// flags_sysarg, config)`: move the meta file along with the file, or swap
/// the two meta files after a RENAME_EXCHANGE. A call the kernel refused
/// leaves them where they are. Always returns 0.
pub fn handle_rename_exit_end(
    tracee: &mut dyn Tracee,
    host: &mut dyn Host,
    oldpath_sysarg: Reg,
    newpath_sysarg: Reg,
    flags_sysarg: Reg,
    config: &Config,
) -> i32 {
    if crate::as_int(tracee.peek_reg(RegVersion::Current, crate::SYSARG_RESULT)) != 0 {
        return 0;
    }

    let flags = if flags_sysarg != IGNORE_SYSARG {
        tracee.peek_reg(RegVersion::Original, flags_sysarg) as u32
    } else {
        0
    };

    // The paths the kernel was given, as translated at the entry stage.
    let (status, oldpath) = read_sysarg_path(tracee, oldpath_sysarg, RegVersion::Modified);
    if status != 0 {
        return 0;
    }
    let (status, newpath) = read_sysarg_path(tracee, newpath_sysarg, RegVersion::Modified);
    if status != 0 {
        return 0;
    }
    let Ok(meta_path) = get_meta_path(&oldpath) else {
        return 0;
    };
    let Ok(new_meta_path) = get_meta_path(&newpath) else {
        return 0;
    };

    if (flags & RENAME_EXCHANGE) != 0 {
        exchange_meta_files(host, &meta_path, &new_meta_path, config);
        return 0;
    }

    // rename(2) does nothing when both names are links to the same file: the
    // old name still exists, and the meta file stays with it. After a
    // RENAME_WHITEOUT the old name exists too, as a whiteout.
    if (flags & RENAME_WHITEOUT) == 0 && host.lstat(&oldpath).is_ok() {
        return 0;
    }

    // Move the meta file along with the file.
    if path_exists(host, &meta_path) != 0 {
        return 0;
    }

    let (mode, uid, gid) = read_meta_file(host, &meta_path, config);
    host.unlink(&meta_path);
    write_meta_file(host, &new_meta_path, mode, uid, gid, false, config);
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

    fn tracee(old: &[u8], new: &[u8]) -> FakeTracee {
        FakeTracee::new()
            .with_current(SYSARG_1, 0x1000)
            .with_current(SYSARG_2, 0x2000)
            .with_memory(0x1000, [old, b"\0"].concat())
            .with_memory(0x2000, [new, b"\0"].concat())
    }

    #[test]
    fn exchanging_two_meta_files_swaps_them() {
        let mut host = FakeHost::new()
            .with_file(b"/old-meta", b"644\n1\n2\n")
            .with_file(b"/new-meta", b"600\n3\n4\n");
        exchange_meta_files(&mut host, b"/old-meta", b"/new-meta", &config());
        assert_eq!(host.files[b"/old-meta".as_slice()], b"600\n3\n4\n");
        assert_eq!(host.files[b"/new-meta".as_slice()], b"644\n1\n2\n");
    }

    #[test]
    fn exchanging_moves_the_only_meta_file_to_the_other() {
        let mut host = FakeHost::new().with_file(b"/old-meta", b"644\n1\n2\n");
        exchange_meta_files(&mut host, b"/old-meta", b"/new-meta", &config());
        assert!(!host.files.contains_key(b"/old-meta".as_slice()));
        assert_eq!(host.files[b"/new-meta".as_slice()], b"644\n1\n2\n");
    }

    #[test]
    fn exchanging_moves_a_new_meta_file_to_the_old_side() {
        let mut host = FakeHost::new().with_file(b"/new-meta", b"600\n3\n4\n");
        exchange_meta_files(&mut host, b"/old-meta", b"/new-meta", &config());
        assert_eq!(host.files[b"/old-meta".as_slice()], b"600\n3\n4\n");
        assert!(!host.files.contains_key(b"/new-meta".as_slice()));
    }

    #[test]
    fn exchanging_nothing_does_nothing() {
        let mut host = FakeHost::new();
        exchange_meta_files(&mut host, b"/old-meta", b"/new-meta", &config());
        assert!(host.files.is_empty());
        assert!(host.unlinked.is_empty());
    }

    #[test]
    fn a_rename_checks_both_parents() {
        let mut tracee = tracee(b"/guest/old", b"/guest/new");
        let mut host = FakeHost::new()
            .with_file(b"/guest/.proot-meta-file.old", b"755\n1000\n1000\n")
            .with_file(b"/guest/.proot-meta-file.new", b"755\n1000\n1000\n");
        assert_eq!(
            handle_rename_enter_end(
                &mut tracee,
                &mut host,
                IGNORE_SYSARG,
                SYSARG_1,
                IGNORE_SYSARG,
                SYSARG_2,
                &config()
            ),
            0
        );
    }

    #[test]
    fn a_rename_without_write_permission_on_the_new_parent_is_denied() {
        let mut tracee = tracee(b"/guest/old", b"/guest/new");
        let mut host = FakeHost::new().with_file(b"/.proot-meta-file.guest", b"555\n1000\n1000\n");
        assert_eq!(
            handle_rename_enter_end(
                &mut tracee,
                &mut host,
                IGNORE_SYSARG,
                SYSARG_1,
                IGNORE_SYSARG,
                SYSARG_2,
                &config()
            ),
            -crate::errno::EACCES
        );
    }

    #[test]
    fn a_successful_rename_moves_the_meta_file() {
        // MODIFIED paths are the ones the kernel got.
        let mut tracee = FakeTracee::new()
            .with_current(SYSARG_1, 0x1000)
            .with_current(SYSARG_2, 0x2000)
            .with_memory(0x1000, b"/guest/old\0".to_vec())
            .with_memory(0x2000, b"/guest/new\0".to_vec());
        tracee.set_result(0);
        let mut host = FakeHost::new()
            .with_file(b"/guest/.proot-meta-file.old", b"644\n1\n2\n")
            .with_file(b"/guest/.proot-meta-file.new", b"600\n3\n4\n");
        assert_eq!(
            handle_rename_exit_end(
                &mut tracee,
                &mut host,
                SYSARG_1,
                SYSARG_2,
                IGNORE_SYSARG,
                &config()
            ),
            0
        );
        assert!(
            !host
                .files
                .contains_key(b"/guest/.proot-meta-file.old".as_slice())
        );
        assert_eq!(
            host.files[b"/guest/.proot-meta-file.new".as_slice()],
            b"644\n1\n2\n"
        );
    }

    #[test]
    fn a_failed_rename_leaves_the_meta_file() {
        let mut tracee = FakeTracee::new()
            .with_current(SYSARG_1, 0x1000)
            .with_current(SYSARG_2, 0x2000)
            .with_memory(0x1000, b"/guest/old\0".to_vec())
            .with_memory(0x2000, b"/guest/new\0".to_vec());
        tracee.set_result(-crate::errno::EACCES);
        let mut host = FakeHost::new().with_file(b"/guest/.proot-meta-file.old", b"644\n1\n2\n");
        assert_eq!(
            handle_rename_exit_end(
                &mut tracee,
                &mut host,
                SYSARG_1,
                SYSARG_2,
                IGNORE_SYSARG,
                &config()
            ),
            0
        );
        assert!(
            host.files
                .contains_key(b"/guest/.proot-meta-file.old".as_slice())
        );
    }

    #[test]
    fn a_rename_exchange_swaps_the_meta_files() {
        let mut tracee = FakeTracee::new()
            .with_current(SYSARG_1, 0x1000)
            .with_current(SYSARG_2, 0x2000)
            .with_memory(0x1000, b"/guest/old\0".to_vec())
            .with_memory(0x2000, b"/guest/new\0".to_vec());
        tracee.set_result(0);
        tracee.original.insert(SYSARG_3.0, RENAME_EXCHANGE as u64);
        let mut host = FakeHost::new()
            .with_file(b"/guest/.proot-meta-file.old", b"644\n1\n2\n")
            .with_file(b"/guest/.proot-meta-file.new", b"600\n3\n4\n");
        assert_eq!(
            handle_rename_exit_end(
                &mut tracee,
                &mut host,
                SYSARG_1,
                SYSARG_2,
                SYSARG_3,
                &config()
            ),
            0
        );
        assert_eq!(
            host.files[b"/guest/.proot-meta-file.old".as_slice()],
            b"600\n3\n4\n"
        );
    }

    #[test]
    fn a_rename_of_the_same_file_moves_nothing() {
        let mut tracee = FakeTracee::new()
            .with_current(SYSARG_1, 0x1000)
            .with_current(SYSARG_2, 0x2000)
            .with_memory(0x1000, b"/guest/old\0".to_vec())
            .with_memory(0x2000, b"/guest/new\0".to_vec());
        tracee.set_result(0);
        // The old name still exists: a link of the same file.
        let mut host = FakeHost::new()
            .with_file(b"/guest/old", b"")
            .with_file(b"/guest/.proot-meta-file.old", b"644\n1\n2\n");
        assert_eq!(
            handle_rename_exit_end(
                &mut tracee,
                &mut host,
                SYSARG_1,
                SYSARG_2,
                IGNORE_SYSARG,
                &config()
            ),
            0
        );
        assert!(
            host.files
                .contains_key(b"/guest/.proot-meta-file.old".as_slice())
        );
    }

    #[test]
    fn a_whiteout_rename_moves_the_meta_file_even_if_old_exists() {
        let mut tracee = FakeTracee::new()
            .with_current(SYSARG_1, 0x1000)
            .with_current(SYSARG_2, 0x2000)
            .with_memory(0x1000, b"/guest/old\0".to_vec())
            .with_memory(0x2000, b"/guest/new\0".to_vec());
        tracee.set_result(0);
        tracee.original.insert(SYSARG_3.0, RENAME_WHITEOUT as u64);
        let mut host = FakeHost::new()
            .with_file(b"/guest/old", b"")
            .with_file(b"/guest/.proot-meta-file.old", b"644\n1\n2\n");
        assert_eq!(
            handle_rename_exit_end(
                &mut tracee,
                &mut host,
                SYSARG_1,
                SYSARG_2,
                SYSARG_3,
                &config()
            ),
            0
        );
        assert!(
            !host
                .files
                .contains_key(b"/guest/.proot-meta-file.old".as_slice())
        );
        assert_eq!(
            host.files[b"/guest/.proot-meta-file.new".as_slice()],
            b"644\n1\n2\n"
        );
    }

    #[test]
    fn a_rename_without_a_meta_file_moves_nothing() {
        let mut tracee = FakeTracee::new()
            .with_current(SYSARG_1, 0x1000)
            .with_current(SYSARG_2, 0x2000)
            .with_memory(0x1000, b"/guest/old\0".to_vec())
            .with_memory(0x2000, b"/guest/new\0".to_vec());
        tracee.set_result(0);
        let mut host = FakeHost::new();
        assert_eq!(
            handle_rename_exit_end(
                &mut tracee,
                &mut host,
                SYSARG_1,
                SYSARG_2,
                IGNORE_SYSARG,
                &config()
            ),
            0
        );
        assert!(host.files.is_empty());
    }
}
