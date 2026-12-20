//! Port of `extension/fake_id0/unlink.c`: unlink(2)/unlinkat(2)/rmdir(2)
//! permission checks, and the cleanup of the meta files.

use crate::chmod::stat_mode::{S_IFDIR, S_IFMT};
use crate::helper_functions::{
    META_TAG, check_dir_perms, get_fd_path, get_meta_path, path_exists, read_sysarg_path,
};
use crate::{Config, Host, PATH_MAX, Reg, RegVersion, Tracee, errno};

/// `remove_orphaned_meta_files(path)`: delete the meta files in the directory
/// at `path` if nothing else is there and none of their files exists, so that
/// the directory can be removed. Such orphaned meta files are invisible to
/// the guest when hidden_files is on, and they would make rmdir(2) fail with
/// ENOTEMPTY.
///
/// The C checks every entry first, then deletes them (two `readdir()` passes):
/// nothing is deleted unless every entry is an orphaned meta file.
pub fn remove_orphaned_meta_files(host: &mut dyn Host, path: &[u8]) {
    let entries = match host.read_dir(path) {
        Ok(entries) => entries,
        Err(_) => return,
    };

    let tag_length = META_TAG.len();
    let mut meta_files: Vec<Vec<u8>> = Vec::new();

    // Check every entry first.
    for name in &entries {
        if name == b"." || name == b".." {
            continue;
        }

        if !name.starts_with(META_TAG) {
            return;
        }

        // A meta file for an empty name belongs to nothing.
        if name.len() > tag_length {
            let mut entry_path = path.to_vec();
            entry_path.push(b'/');
            entry_path.extend_from_slice(&name[tag_length..]);
            if entry_path.len() >= PATH_MAX {
                return;
            }
            match host.lstat(&entry_path) {
                Ok(_) => return,
                // Only a file that doesn't exist makes its meta file
                // orphaned.
                Err(status) if status == -errno::ENOENT => {}
                Err(_) => return,
            }
        }

        meta_files.push(name.clone());
    }

    // Then delete them.
    for name in meta_files {
        let mut entry_path = path.to_vec();
        entry_path.push(b'/');
        entry_path.extend_from_slice(&name);
        if entry_path.len() >= PATH_MAX {
            return;
        }
        host.unlink(&entry_path);
    }
}

/// `handle_unlink_enter_end(tracee, fd_sysarg, path_sysarg, config)`: check
/// the permissions in the meta file matching the file to unlink, if it
/// exists, and unlink the meta file if the call would be successful. See
/// unlink(2) and rmdir(2) for the returned errors.
pub fn handle_unlink_enter_end(
    tracee: &mut dyn Tracee,
    host: &mut dyn Host,
    fd_sysarg: Reg,
    path_sysarg: Reg,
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

    let (status, rel_path) = get_fd_path(tracee, fd_sysarg, RegVersion::Current);
    if status < 0 {
        return status;
    }

    let status = check_dir_perms(tracee, host, b'w', &orig_path, &rel_path, config);
    if status < 0 {
        return status;
    }

    if host
        .lstat(&orig_path)
        .is_ok_and(|stat| (stat.mode & S_IFMT) == S_IFDIR)
    {
        remove_orphaned_meta_files(host, &orig_path);
    }

    // If the meta file relating to the file being unlinked exists, unlink
    // that as well.
    if path_exists(host, &meta_path) == 0 {
        host.unlink(&meta_path);
    }

    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SYSARG_1;
    use crate::test_support::{FakeHost, FakeTracee};

    fn config() -> Config {
        Config {
            euid: 1000,
            egid: 1000,
            ..Config::default()
        }
    }

    fn tracee(path: &[u8]) -> FakeTracee {
        FakeTracee::new()
            .with_current(SYSARG_1, 0x1000)
            .with_memory(0x1000, [path, b"\0"].concat())
    }

    #[test]
    fn the_meta_file_of_an_unlinked_file_is_unlinked() {
        let mut tracee = tracee(b"/guest/file");
        let mut host = FakeHost::new()
            .with_file(b"/guest/file", b"")
            .with_file(b"/guest/.proot-meta-file.file", b"644\n1000\n1000\n");
        assert_eq!(
            handle_unlink_enter_end(
                &mut tracee,
                &mut host,
                crate::IGNORE_SYSARG,
                SYSARG_1,
                &config()
            ),
            0
        );
        assert!(
            host.unlinked
                .contains(&b"/guest/.proot-meta-file.file".to_vec())
        );
    }

    #[test]
    fn a_file_without_a_meta_file_is_left_alone() {
        let mut tracee = tracee(b"/guest/file");
        let mut host = FakeHost::new().with_file(b"/guest/file", b"");
        assert_eq!(
            handle_unlink_enter_end(
                &mut tracee,
                &mut host,
                crate::IGNORE_SYSARG,
                SYSARG_1,
                &config()
            ),
            0
        );
        assert!(host.unlinked.is_empty());
    }

    #[test]
    fn a_directory_with_only_orphaned_meta_files_has_them_removed() {
        let mut host = FakeHost::new().with_dir(
            b"/guest/dir",
            &[b".", b"..", b".proot-meta-file.a", b".proot-meta-file.b"],
        );
        remove_orphaned_meta_files(&mut host, b"/guest/dir");
        assert_eq!(
            host.unlinked,
            vec![
                b"/guest/dir/.proot-meta-file.a".to_vec(),
                b"/guest/dir/.proot-meta-file.b".to_vec(),
            ]
        );
    }

    #[test]
    fn a_directory_with_another_entry_keeps_its_meta_files() {
        let mut host =
            FakeHost::new().with_dir(b"/guest/dir", &[b".proot-meta-file.a", b"other-file"]);
        remove_orphaned_meta_files(&mut host, b"/guest/dir");
        assert!(host.unlinked.is_empty());
    }

    #[test]
    fn a_meta_file_whose_file_exists_is_kept() {
        let mut host = FakeHost::new()
            .with_dir(b"/guest/dir", &[b".proot-meta-file.a"])
            .with_file(b"/guest/dir/a", b"");
        remove_orphaned_meta_files(&mut host, b"/guest/dir");
        assert!(host.unlinked.is_empty());
    }

    #[test]
    fn a_meta_file_whose_lstat_fails_otherwise_is_kept() {
        let mut host = FakeHost::new().with_dir(b"/guest/dir", &[b".proot-meta-file.a"]);
        host.lstat_errors
            .insert(b"/guest/dir/a".to_vec(), -errno::EACCES);
        remove_orphaned_meta_files(&mut host, b"/guest/dir");
        assert!(host.unlinked.is_empty());
    }

    #[test]
    fn an_unreadable_directory_does_nothing() {
        let mut host = FakeHost::new();
        remove_orphaned_meta_files(&mut host, b"/missing");
        assert!(host.unlinked.is_empty());
    }

    #[test]
    fn a_directory_unlink_removes_its_orphaned_meta_files() {
        let mut tracee = tracee(b"/guest/dir");
        let mut host = FakeHost::new()
            .with_dir(b"/guest/dir", &[b".proot-meta-file.a"])
            .with_file(b"/guest/.proot-meta-file.dir", b"755\n1000\n1000\n");
        assert_eq!(
            handle_unlink_enter_end(
                &mut tracee,
                &mut host,
                crate::IGNORE_SYSARG,
                SYSARG_1,
                &config()
            ),
            0
        );
        assert!(
            host.unlinked
                .contains(&b"/guest/dir/.proot-meta-file.a".to_vec())
        );
    }

    #[test]
    fn an_unlink_without_write_permission_is_denied() {
        let mut tracee = tracee(b"/guest/file");
        let mut host = FakeHost::new()
            .with_file(b"/guest/file", b"")
            .with_file(b"/.proot-meta-file.guest", b"555\n1000\n1000\n");
        assert_eq!(
            handle_unlink_enter_end(
                &mut tracee,
                &mut host,
                crate::IGNORE_SYSARG,
                SYSARG_1,
                &config()
            ),
            -errno::EACCES
        );
    }

    #[test]
    fn an_unlink_outside_the_guestfs_is_ignored() {
        let mut tracee = FakeTracee {
            in_guestfs: false,
            ..tracee(b"/host/file")
        };
        let mut host = FakeHost::new();
        assert_eq!(
            handle_unlink_enter_end(
                &mut tracee,
                &mut host,
                crate::IGNORE_SYSARG,
                SYSARG_1,
                &config()
            ),
            0
        );
    }
}
