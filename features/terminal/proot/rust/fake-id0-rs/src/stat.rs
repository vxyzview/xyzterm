//! Port of `extension/fake_id0/stat.c`: report the owner and mode of a file
//! from its meta file, and the host ids as the emulated ones.

use crate::chmod::stat_mode::S_IFMT;
use crate::helper_functions::{
    get_fd_path, get_meta_path, path_exists, read_meta_file, read_sysarg_path, AT_FDCWD,
};
use crate::{
    as_int, peek_uint32, poke_uint32, pr, Config, Host, Reg, RegVersion, Tracee, PATH_MAX,
    SYSARG_RESULT,
};
use crate::{SYSARG_1, SYSARG_2, SYSARG_3, SYSARG_4};

/// `AT_EMPTY_PATH` (`fcntl.h`).
pub const AT_EMPTY_PATH: u64 = 0x1000;

/// The `STATX_*` bits of `stx_mask` this file names (`linux/stat.h`).
pub mod statx_mask {
    pub const MODE: u32 = 0x0000_0002;
    pub const UID: u32 = 0x0000_0008;
    pub const GID: u32 = 0x0000_0010;
}

/// `struct statx`, as far as the extension rewrites it.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Statx {
    pub stx_mask: u32,
    pub stx_uid: u32,
    pub stx_gid: u32,
    pub stx_mode: u16,
}

/// `struct statx_syscall_state` (`tracee/statx.h`): the statx buffer being
/// built, the host path it was asked for, and whether it was updated.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct StatxState {
    pub host_path: Vec<u8>,
    pub statx_buf: Statx,
    pub updated_stats: bool,
}

/// `override_stat_owner(tracee, config, address)`: report the files the
/// current user owns as owned by the user `config` pretends to be, in the
/// 'stat' structure at `address`. Errors are not fatal here.
pub fn override_stat_owner(
    tracee: &mut dyn Tracee,
    host: &dyn Host,
    config: &Config,
    address: u64,
) {
    let layout = tracee.stat_layout();
    let uid_offset = layout.uid;
    let gid_offset = layout.gid;
    let mut ids = [0u32; 2];

    // Get the uid and gid values, with a single access when they are
    // adjacent, as in the structures of all the supported ABIs.
    if gid_offset == uid_offset + 4 {
        match tracee.read_data(address.wrapping_add(uid_offset as u64), 8) {
            Ok(data) => {
                ids[0] = u32::from_ne_bytes(data[0..4].try_into().unwrap());
                ids[1] = u32::from_ne_bytes(data[4..8].try_into().unwrap());
            }
            Err(_) => ids = [0, 0], // Not fatal.
        }
    } else {
        ids[0] = peek_uint32(tracee, address.wrapping_add(uid_offset as u64)).unwrap_or(0);
        ids[1] = peek_uint32(tracee, address.wrapping_add(gid_offset as u64)).unwrap_or(0);
    }

    // Override only if the file is owned by the current user.
    let override_uid = ids[0] == host.getuid();
    let override_gid = ids[1] == host.getgid();

    if override_uid && override_gid && gid_offset == uid_offset + 4 {
        ids[0] = config.suid;
        ids[1] = config.sgid;
        let _ = tracee.write_data(address.wrapping_add(uid_offset as u64), &{
            let mut bytes = Vec::with_capacity(8);
            bytes.extend_from_slice(&ids[0].to_ne_bytes());
            bytes.extend_from_slice(&ids[1].to_ne_bytes());
            bytes
        });
        return;
    }

    if override_uid {
        poke_uint32(tracee, address.wrapping_add(uid_offset as u64), config.suid);
    }

    if override_gid {
        poke_uint32(tracee, address.wrapping_add(gid_offset as u64), config.sgid);
    }
}

/// `handle_stat_enter_end(tracee, fd_sysarg)` (`#ifdef USERLAND`): fstat(2)
/// is turned into readlinkat(AT_FDCWD, "/proc/<pid>/fd/<fd>", path, PATH_MAX)
/// so that the path of the file the descriptor is open on is known at the
/// exit stage.
pub fn handle_stat_enter_end(tracee: &mut dyn Tracee, fd_sysarg: Reg) -> i32 {
    tracee.set_sysnum(pr::readlinkat);

    let fd = as_int(tracee.peek_reg(RegVersion::Current, fd_sysarg));
    let mut link_path = format!("/proc/{}/fd/{}", tracee.pid(), fd).into_bytes();
    let link_address = tracee.alloc_mem(64);
    let path_address = tracee.alloc_mem(PATH_MAX);
    // write_data(tracee, link_address, link_path, sizeof(link_path)): the
    // whole buffer, NUL padded, as snprintf() leaves it.
    link_path.resize(64, 0);
    let _ = tracee.write_data(link_address, &link_path);
    tracee.poke_reg(SYSARG_1, AT_FDCWD as i64 as u64);
    tracee.poke_reg(SYSARG_2, link_address);
    tracee.poke_reg(SYSARG_3, path_address);
    tracee.poke_reg(SYSARG_4, PATH_MAX as u64);
    0
}

/// `handle_stat_exit_end(tracee, config, sysnum)` (`#ifdef USERLAND`): once
/// the stat succeeded, report the meta file's mode, uid and gid if it exists,
/// the emulated owner otherwise.
pub fn handle_stat_exit_end(
    tracee: &mut dyn Tracee,
    host: &mut dyn Host,
    config: &Config,
    sysnum: i32,
) -> i32 {
    // Override only if it succeeded.
    if tracee.peek_reg(RegVersion::Current, SYSARG_RESULT) != 0 {
        return 0;
    }

    // Get the pathname of the file to be 'stat'.
    let (status, mut path) = if sysnum == pr::fstat || sysnum == pr::fstat64 {
        read_sysarg_path(tracee, SYSARG_2, RegVersion::Current)
    } else if sysnum == pr::fstatat64 || sysnum == pr::newfstatat {
        read_sysarg_path(tracee, SYSARG_2, RegVersion::Modified)
    } else {
        read_sysarg_path(tracee, SYSARG_1, RegVersion::Modified)
    };

    // fstatat(fd, "", buf, AT_EMPTY_PATH) stats the descriptor itself: use
    // the path of the file it is open on if that is in the guestfs. Other
    // descriptors (pipes, sockets, ...) keep the empty path, which gets the
    // uid/gid mapping below.
    if (sysnum == pr::fstatat64 || sysnum == pr::newfstatat)
        && status == 0
        && path.is_empty()
        && (tracee.peek_reg(RegVersion::Modified, SYSARG_4) & AT_EMPTY_PATH) != 0
    {
        let (fd_status, fd_path) = get_fd_path(tracee, SYSARG_1, RegVersion::Modified);
        if fd_status == 0 {
            path = fd_path;
        }
    }

    if status < 0 {
        return status;
    }
    if status == 1 {
        return 0;
    }

    // Get the address of the 'stat' structure.
    let sysarg = if sysnum == pr::fstatat64 || sysnum == pr::newfstatat {
        SYSARG_3
    } else {
        SYSARG_2
    };
    let address = tracee.peek_reg(RegVersion::Original, sysarg);

    // If the meta file exists, read the data from it and replace the
    // relevant data in the stat structure.
    if let Ok(meta_path) = get_meta_path(&path) {
        if path_exists(host, &meta_path) == 0 {
            let (mode, uid, gid) = read_meta_file(host, &meta_path, config);
            let layout = tracee.stat_layout();

            // Get the file type and sticky/set-id bits of the original file
            // and add them to the mode found in the meta file. The C's
            // read_data() failure leaves it with garbage; here it is
            // skipped.
            if let Ok(mut stat_bytes) = tracee.read_data(address, layout.sizeof_stat) {
                let mode_offset = layout.mode as usize;
                let uid_offset = layout.uid as usize;
                let gid_offset = layout.gid as usize;
                if mode_offset + 4 > stat_bytes.len()
                    || uid_offset + 4 > stat_bytes.len()
                    || gid_offset + 4 > stat_bytes.len()
                {
                    return 0;
                }
                let original = u32::from_ne_bytes(
                    stat_bytes[mode_offset..mode_offset + 4].try_into().unwrap(),
                );
                let new_mode = mode | ((original & S_IFMT) | (original & 0o7000));
                stat_bytes[mode_offset..mode_offset + 4].copy_from_slice(&new_mode.to_ne_bytes());
                stat_bytes[uid_offset..uid_offset + 4].copy_from_slice(&uid.to_ne_bytes());
                stat_bytes[gid_offset..gid_offset + 4].copy_from_slice(&gid.to_ne_bytes());
                let _ = tracee.write_data(address, &stat_bytes);
            }
            return 0;
        }
    }

    override_stat_owner(tracee, host, config, address);

    0
}

/// `handle_stat_exit_end(tracee, config, stat_sysarg)` (`#ifndef USERLAND`):
/// override the owner of a successful stat.
pub fn handle_stat_exit_end_without_userland(
    tracee: &mut dyn Tracee,
    host: &dyn Host,
    config: &Config,
    stat_sysarg: Reg,
) -> i32 {
    // Override only if it succeeded.
    if tracee.peek_reg(RegVersion::Current, SYSARG_RESULT) != 0 {
        return 0;
    }

    let address = tracee.peek_reg(RegVersion::Original, stat_sysarg);
    override_stat_owner(tracee, host, config, address);

    0
}

/// `fake_id0_handle_statx_syscall(tracee, config, statx_state_raw)`: report
/// the meta file's mode, uid and gid in the statx buffer when it has one,
/// the emulated owner of the host's files otherwise.
pub fn fake_id0_handle_statx_syscall(
    tracee: &mut dyn Tracee,
    host: &mut dyn Host,
    config: &Config,
    state: &mut StatxState,
    userland: bool,
) -> i32 {
    // Report what the meta file says, as stat(2) does (#ifdef USERLAND).
    if userland && tracee.belongs_to_guestfs(&state.host_path) {
        if let Ok(meta_path) = get_meta_path(&state.host_path) {
            if path_exists(host, &meta_path) == 0 {
                let (mode, uid, gid) = read_meta_file(host, &meta_path, config);
                if state.statx_buf.stx_mask & statx_mask::MODE != 0 {
                    state.statx_buf.stx_mode =
                        (mode as u16) | (state.statx_buf.stx_mode & (S_IFMT as u16 | 0o7000));
                }
                if state.statx_buf.stx_mask & statx_mask::UID != 0 {
                    state.statx_buf.stx_uid = uid;
                }
                if state.statx_buf.stx_mask & statx_mask::GID != 0 {
                    state.statx_buf.stx_gid = gid;
                }
                state.updated_stats = true;
                return 0;
            }
        }
    }

    if state.statx_buf.stx_mask & statx_mask::UID != 0 && state.statx_buf.stx_uid == host.getuid() {
        state.statx_buf.stx_uid = config.suid;
        state.updated_stats = true;
    }
    if state.statx_buf.stx_mask & statx_mask::GID != 0 && state.statx_buf.stx_gid == host.getgid() {
        state.statx_buf.stx_gid = config.sgid;
        state.updated_stats = true;
    }

    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{FakeHost, FakeTracee};
    use crate::StatLayout;

    /// The stat buffer of the tests: mode at 16, uid at 24, gid at 28.
    fn layout() -> StatLayout {
        StatLayout {
            sizeof_stat: 64,
            mode: 16,
            uid: 24,
            gid: 28,
        }
    }

    fn config() -> Config {
        Config {
            ruid: 1000,
            euid: 1000,
            egid: 1000,
            suid: 5,
            sgid: 6,
            ..Config::default()
        }
    }

    /// A stat buffer whose ids are `uid`/`gid` and mode `mode`.
    fn stat_buffer(uid: u32, gid: u32, mode: u32) -> Vec<u8> {
        let mut buffer = vec![0u8; 64];
        buffer[16..20].copy_from_slice(&mode.to_ne_bytes());
        buffer[24..28].copy_from_slice(&uid.to_ne_bytes());
        buffer[28..32].copy_from_slice(&gid.to_ne_bytes());
        buffer
    }

    #[test]
    fn a_file_owned_by_the_host_user_gets_the_emulated_owner() {
        let mut tracee = FakeTracee::new().with_memory(0x1000, stat_buffer(1000, 1000, 0o644));
        tracee.stat_layout = layout();
        let host = FakeHost::new();
        override_stat_owner(&mut tracee, &host, &config(), 0x1000);
        let written = &tracee.written.last().unwrap().1;
        assert_eq!(u32::from_ne_bytes(written[0..4].try_into().unwrap()), 5);
        assert_eq!(u32::from_ne_bytes(written[4..8].try_into().unwrap()), 6);
    }

    #[test]
    fn only_the_matching_id_is_overridden() {
        let mut tracee = FakeTracee::new().with_memory(0x1000, stat_buffer(1000, 2000, 0o644));
        tracee.stat_layout = layout();
        let host = FakeHost::new();
        override_stat_owner(&mut tracee, &host, &config(), 0x1000);
        // The gid isn't adjacent here? It is; but it doesn't match, so the
        // write is the single uid one.
        let (address, data) = tracee.written.last().unwrap();
        assert_eq!(*address, 0x1000 + 24);
        assert_eq!(u32::from_ne_bytes(data[..4].try_into().unwrap()), 5);
    }

    #[test]
    fn a_file_owned_by_another_user_is_left_alone() {
        let mut tracee = FakeTracee::new().with_memory(0x1000, stat_buffer(2000, 2000, 0o644));
        tracee.stat_layout = layout();
        let host = FakeHost::new();
        override_stat_owner(&mut tracee, &host, &config(), 0x1000);
        assert!(tracee.written.is_empty());
    }

    #[test]
    fn an_unreadable_id_is_0_and_not_overridden() {
        let mut tracee = FakeTracee::new();
        tracee.stat_layout = layout();
        let host = FakeHost::new();
        override_stat_owner(&mut tracee, &host, &config(), 0x1000);
        assert!(tracee.written.is_empty());
    }

    #[test]
    fn non_adjacent_ids_are_read_separately() {
        let mut buffer = stat_buffer(1000, 0, 0o644);
        buffer[40..44].copy_from_slice(&1000u32.to_ne_bytes());
        let mut tracee = FakeTracee::new().with_memory(0x1000, buffer);
        tracee.stat_layout = StatLayout {
            sizeof_stat: 64,
            mode: 16,
            uid: 24,
            gid: 40,
        };
        let host = FakeHost::new();
        override_stat_owner(&mut tracee, &host, &config(), 0x1000);
        assert_eq!(tracee.written.len(), 2);
        assert_eq!(tracee.written[0].0, 0x1000 + 24);
        assert_eq!(tracee.written[1].0, 0x1000 + 40);
    }

    #[test]
    fn fstat_is_turned_into_a_readlinkat() {
        let mut tracee = FakeTracee::new()
            .with_current(SYSARG_1, 7)
            .with_original(SYSARG_1, 7);
        tracee.pid = 1234;
        assert_eq!(handle_stat_enter_end(&mut tracee, SYSARG_1), 0);
        assert_eq!(tracee.get_sysnum(RegVersion::Current), pr::readlinkat);
        assert_eq!(tracee.current[&SYSARG_1.0], AT_FDCWD as i64 as u64);
        assert_eq!(tracee.current[&SYSARG_4.0], PATH_MAX as u64);
        // The link path was written, NUL padded to 64 bytes.
        let (address, link) = &tracee.written[0];
        assert_eq!(*address, 0x10000);
        assert_eq!(&link[..15], b"/proc/1234/fd/7");
        assert_eq!(link.len(), 64);
        assert!(link[15..].iter().all(|&byte| byte == 0));
    }

    #[test]
    fn a_stat_with_a_meta_file_reports_it() {
        let mut tracee = FakeTracee::new()
            .with_current(SYSARG_1, 0x2000)
            .with_original(SYSARG_2, 0x3000)
            .with_memory(0x2000, b"/guest/file\0".to_vec())
            .with_memory(0x3000, stat_buffer(1000, 1000, 0o100_644));
        tracee.stat_layout = layout();
        tracee.set_result(0);
        let mut host = FakeHost::new().with_file(b"/guest/.proot-meta-file.file", b"4755\n7\n8\n");
        assert_eq!(
            handle_stat_exit_end(&mut tracee, &mut host, &config(), pr::stat),
            0
        );
        let written = &tracee.written.last().unwrap().1;
        let mode = u32::from_ne_bytes(written[16..20].try_into().unwrap());
        // The meta mode, with the file type and set-id bits of the original.
        assert_eq!(mode, 0o4755 | 0o100_000);
        assert_eq!(u32::from_ne_bytes(written[24..28].try_into().unwrap()), 7);
        assert_eq!(u32::from_ne_bytes(written[28..32].try_into().unwrap()), 8);
    }

    #[test]
    fn a_stat_without_a_meta_file_overrides_the_owner() {
        let mut tracee = FakeTracee::new()
            .with_current(SYSARG_1, 0x2000)
            .with_original(SYSARG_2, 0x3000)
            .with_memory(0x2000, b"/guest/file\0".to_vec())
            .with_memory(0x3000, stat_buffer(1000, 1000, 0o644));
        tracee.stat_layout = layout();
        tracee.set_result(0);
        let mut host = FakeHost::new();
        assert_eq!(
            handle_stat_exit_end(&mut tracee, &mut host, &config(), pr::stat),
            0
        );
        assert_eq!(tracee.written.last().unwrap().0, 0x3000 + 24);
    }

    #[test]
    fn a_failed_stat_reports_nothing() {
        let mut tracee = FakeTracee::new();
        tracee.set_result(-crate::errno::ENOENT);
        let mut host = FakeHost::new();
        assert_eq!(
            handle_stat_exit_end(&mut tracee, &mut host, &config(), pr::stat),
            0
        );
        assert!(tracee.written.is_empty());
    }

    #[test]
    fn a_stat_outside_the_guestfs_is_ignored() {
        let mut tracee = FakeTracee {
            in_guestfs: false,
            ..FakeTracee::new()
                .with_current(SYSARG_1, 0x2000)
                .with_memory(0x2000, b"/host/file\0".to_vec())
        };
        tracee.set_result(0);
        let mut host = FakeHost::new();
        assert_eq!(
            handle_stat_exit_end(&mut tracee, &mut host, &config(), pr::stat),
            0
        );
        assert!(tracee.written.is_empty());
    }

    #[test]
    fn an_empty_path_with_at_empty_path_stats_the_descriptor() {
        let mut tracee = FakeTracee::new()
            .with_current(SYSARG_2, 0x2000)
            .with_current(SYSARG_1, 9)
            .with_modified(SYSARG_4, AT_EMPTY_PATH)
            .with_original(SYSARG_3, 0x3000)
            .with_memory(0x2000, b"\0".to_vec())
            .with_memory(0x3000, stat_buffer(1000, 1000, 0o644));
        tracee.stat_layout = layout();
        tracee.fd_paths.insert(9, b"/guest/file".to_vec());
        tracee.set_result(0);
        let mut host = FakeHost::new().with_file(b"/guest/.proot-meta-file.file", b"640\n7\n8\n");
        assert_eq!(
            handle_stat_exit_end(&mut tracee, &mut host, &config(), pr::newfstatat),
            0
        );
        // The meta file of the descriptor's target was found.
        assert_eq!(
            u32::from_ne_bytes(tracee.written.last().unwrap().1[24..28].try_into().unwrap()),
            7
        );
    }

    #[test]
    fn the_native_stat_override_reads_the_stat_sysarg() {
        let mut tracee = FakeTracee::new()
            .with_original(SYSARG_3, 0x3000)
            .with_memory(0x3000, stat_buffer(1000, 1000, 0o644));
        tracee.stat_layout = layout();
        tracee.set_result(0);
        let host = FakeHost::new();
        assert_eq!(
            handle_stat_exit_end_without_userland(&mut tracee, &host, &config(), SYSARG_3),
            0
        );
        assert_eq!(tracee.written.last().unwrap().0, 0x3000 + 24);
    }

    #[test]
    fn statx_reports_the_meta_file_within_the_masks() {
        let mut tracee = FakeTracee::new();
        let mut host = FakeHost::new().with_file(b"/guest/.proot-meta-file.file", b"640\n7\n8\n");
        let mut state = StatxState {
            host_path: b"/guest/file".to_vec(),
            statx_buf: Statx {
                stx_mask: statx_mask::MODE | statx_mask::UID,
                stx_uid: 1000,
                stx_gid: 1000,
                stx_mode: 0o100_600,
            },
            updated_stats: false,
        };
        assert_eq!(
            fake_id0_handle_statx_syscall(&mut tracee, &mut host, &config(), &mut state, true),
            0
        );
        assert!(state.updated_stats);
        assert_eq!(state.statx_buf.stx_uid, 7);
        // The mask didn't include GID: it stays.
        assert_eq!(state.statx_buf.stx_gid, 1000);
        // The file type of the original is kept.
        assert_eq!(state.statx_buf.stx_mode, 0o640 | 0o100_000);
    }

    #[test]
    fn statx_without_a_meta_file_maps_the_host_owner() {
        let mut tracee = FakeTracee::new();
        let mut host = FakeHost::new();
        let mut state = StatxState {
            host_path: b"/guest/file".to_vec(),
            statx_buf: Statx {
                stx_mask: statx_mask::UID | statx_mask::GID,
                stx_uid: 1000,
                stx_gid: 1000,
                stx_mode: 0,
            },
            updated_stats: false,
        };
        assert_eq!(
            fake_id0_handle_statx_syscall(&mut tracee, &mut host, &config(), &mut state, false),
            0
        );
        assert_eq!((state.statx_buf.stx_uid, state.statx_buf.stx_gid), (5, 6));
        assert!(state.updated_stats);
    }

    #[test]
    fn statx_of_another_owner_is_left_alone() {
        let mut tracee = FakeTracee::new();
        let mut host = FakeHost::new();
        let mut state = StatxState {
            host_path: b"/guest/file".to_vec(),
            statx_buf: Statx {
                stx_mask: statx_mask::UID,
                stx_uid: 2000,
                stx_gid: 1000,
                stx_mode: 0,
            },
            updated_stats: false,
        };
        assert_eq!(
            fake_id0_handle_statx_syscall(&mut tracee, &mut host, &config(), &mut state, false),
            0
        );
        assert_eq!(state.statx_buf.stx_uid, 2000);
        assert!(!state.updated_stats);
    }

    #[test]
    fn statx_outside_the_guestfs_maps_the_host_owner() {
        let mut tracee = FakeTracee {
            in_guestfs: false,
            ..FakeTracee::new()
        };
        let mut host = FakeHost::new().with_file(b"/host/.proot-meta-file.file", b"640\n7\n8\n");
        let mut state = StatxState {
            host_path: b"/host/file".to_vec(),
            statx_buf: Statx {
                stx_mask: statx_mask::UID,
                stx_uid: 1000,
                stx_gid: 1000,
                stx_mode: 0,
            },
            updated_stats: false,
        };
        assert_eq!(
            fake_id0_handle_statx_syscall(&mut tracee, &mut host, &config(), &mut state, false),
            0
        );
        assert_eq!(state.statx_buf.stx_uid, 5);
    }

    #[test]
    fn a_stat_of_a_file_without_a_readable_buffer_is_not_written() {
        let mut tracee = FakeTracee::new()
            .with_current(SYSARG_1, 0x2000)
            .with_original(SYSARG_1, 0x9000)
            .with_memory(0x2000, b"/guest/file\0".to_vec());
        tracee.stat_layout = layout();
        tracee.set_result(0);
        let mut host = FakeHost::new().with_file(b"/guest/.proot-meta-file.file", b"640\n7\n8\n");
        assert_eq!(
            handle_stat_exit_end(&mut tracee, &mut host, &config(), pr::stat),
            0
        );
        // Nothing was written for the meta data, but the owner override
        // isn't reached either: the C returns after its (garbage) write.
        assert!(tracee.written.is_empty());
    }
}
