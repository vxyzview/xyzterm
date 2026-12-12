//! Port of `proot/src/main/cpp/extension/fix_symlink_size/fix_symlink_size.c`:
//! correct the size lstat(2) reports for a symbolic link, which the
//! link2symlink extension can get wrong for the links it makes.

#![forbid(unsafe_code)]

use statx_rs::{Metadata, Stat};
use sysnum_rs::sysnum::Sysnum;

/// The prefix of the links this extension fixes (PREFIX).
pub const PREFIX: &str = ".proot.l2s.";
/// The suffix of a deleted file's name, (deleted).
pub const DELETED_SUFFIX: &str = " (deleted)";

/// `PATH_MAX`.
pub const PATH_MAX: usize = 4096;

/// The C's `-ENAMETOOLONG`.
pub const ENAMETOOLONG: i32 = -36;

/// The register banks the C reads: CURRENT, ORIGINAL and MODIFIED.
/// Here the register accessor takes the bank by name.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Bank {
    /// The registers as they are now.
    Current,
    /// The registers as the tracee made the syscall.
    Original,
    /// The registers after the syscall translation.
    Modified,
}

/// The C's SYSARG_1 and SYSARG_2.
pub const SYSARG_1: u32 = 1;
/// The second argument (the stat buffer for lstat).
pub const SYSARG_2: u32 = 2;
/// SYSARG_RESULT.
pub const SYSARG_RESULT: u32 = 0;

/// What [`handle_sysexit_end`] needs from the C's `Tracee`.
pub trait SymlinkSizeTracee {
    /// `get_sysnum(tracee, ORIGINAL)`.
    fn get_sysnum(&mut self, original: bool) -> i32;
    /// `peek_reg(tracee, version, arg)`.
    fn peek_reg(&mut self, bank: Bank, arg: u32) -> u64;
    /// `read_string(tracee, dst, src, max)`: the guest string at `src`,
    /// including its NUL, or -errno.
    fn read_string(&mut self, src: u64, max: usize) -> Result<Vec<u8>, i32>;
    /// `read_data(tracee, dst, src, size)`.
    fn read_data(&mut self, src: u64, size: usize) -> Result<Vec<u8>, i32>;
    /// `write_data(tracee, dst, data)`.
    fn write_data(&mut self, dst: u64, data: &[u8]) -> Result<(), i32>;
    /// `lstat(path, buf)` on the host, with the C `struct stat` layout the
    /// tracee sees.
    fn lstat(&mut self, path: &[u8]) -> Result<Stat, i32>;
    /// `readlink(path, buf, PATH_MAX)`: the link's content, or -errno.
    fn readlink(&mut self, path: &[u8]) -> Result<Vec<u8>, i32>;
}

/// The C's `S_IFMT` and `S_IFLNK`: whether a mode is a symbolic link.
pub fn is_symlink(mode: u32) -> bool {
    mode & 0o170000 == 0o120000
}

/// `handle_sysexit_end(tracee)`: on a successful lstat/lstat64 of a
/// symbolic link, overwrite the stat buffer's size with the link's
/// content length. Returns -errno or 0.
pub fn handle_sysexit_end<T: SymlinkSizeTracee>(tracee: &mut T) -> i32 {
    let sysnum = tracee.get_sysnum(true);
    if sysnum != Sysnum::lstat64 as i32 && sysnum != Sysnum::lstat as i32 {
        return 0;
    }

    // Override only if it succeeded.
    let result = tracee.peek_reg(Bank::Current, SYSARG_RESULT);
    if result != 0 {
        return 0;
    }

    // For lstat, link2symlink already drilled down to the final file and
    // past a fake hard link: a path that points to a symlink is a normal one.
    let path_addr = tracee.peek_reg(Bank::Modified, SYSARG_1);
    let original = match tracee.read_string(path_addr, PATH_MAX) {
        Ok(string) => string,
        Err(status) => return status,
    };
    if original.len() >= PATH_MAX {
        return ENAMETOOLONG;
    }

    let statl = match tracee.lstat(&original) {
        Ok(stat) => stat,
        Err(status) => return status,
    };

    // Not a link: get out.
    if !is_symlink(statl.st_mode) {
        return 0;
    }

    let intermediate = match tracee.readlink(&original) {
        Ok(content) => content,
        Err(status) => return status,
    };
    let size = intermediate.len() as i64;

    // Overwrite the stat struct with the correct size. The C reads the
    // tracee's buffer over its own `statl`, then writes it back: here the
    // buffer is read, its st_size field patched, and the bytes written.
    let stat_addr = tracee.peek_reg(Bank::Original, SYSARG_2);
    let mut statl = match tracee.read_data(stat_addr, stat_size()) {
        Ok(bytes) => bytes,
        Err(status) => return status,
    };
    statl[STAT_SIZE_OFFSET..STAT_SIZE_OFFSET + 8].copy_from_slice(&size.to_ne_bytes());
    if let Err(status) = tracee.write_data(stat_addr, &statl) {
        return status;
    }

    0
}

/// The offset of `st_size` in the 64-bit `struct stat` (144 bytes): after
/// st_dev (8), st_ino (8), st_nlink (8), st_mode (4), st_uid (4),
/// st_gid (4), a 4-byte pad, st_rdev (8), a 8-byte pad.
pub const STAT_SIZE_OFFSET: usize = 48;

/// `sizeof(struct stat)` of the tracee's ABI: the struct `Stat` describes
/// (the 64-bit one), 144 bytes.
pub fn stat_size() -> usize {
    144
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    struct Fake {
        sysnum: i32,
        registers: BTreeMap<(Bank, u32), u64>,
        strings: BTreeMap<u64, Vec<u8>>,
        memory: BTreeMap<u64, Vec<u8>>,
        writes: Vec<(u64, Vec<u8>)>,
        links: BTreeMap<Vec<u8>, Vec<u8>>,
        stats: BTreeMap<Vec<u8>, Stat>,
    }

    impl SymlinkSizeTracee for Fake {
        fn get_sysnum(&mut self, _original: bool) -> i32 {
            self.sysnum
        }
        fn peek_reg(&mut self, bank: Bank, arg: u32) -> u64 {
            self.registers.get(&(bank, arg)).copied().unwrap_or(0)
        }
        fn read_string(&mut self, src: u64, max: usize) -> Result<Vec<u8>, i32> {
            let string = self.strings.get(&src).cloned().unwrap_or_default();
            Ok(string[..string.len().min(max)].to_vec())
        }
        fn read_data(&mut self, src: u64, size: usize) -> Result<Vec<u8>, i32> {
            let data = self.memory.get(&src).cloned().unwrap_or_default();
            let mut out = data;
            out.resize(size, 0);
            Ok(out)
        }
        fn write_data(&mut self, dst: u64, data: &[u8]) -> Result<(), i32> {
            self.writes.push((dst, data.to_vec()));
            Ok(())
        }
        fn lstat(&mut self, path: &[u8]) -> Result<Stat, i32> {
            self.stats.get(path).cloned().ok_or(-2)
        }
        fn readlink(&mut self, path: &[u8]) -> Result<Vec<u8>, i32> {
            self.links.get(path).cloned().ok_or(-22)
        }
    }

    fn symlink_stat() -> Stat {
        Stat {
            st_mode: 0o120777,
            st_size: 0,
            ..Stat::default()
        }
    }

    fn regular_stat() -> Stat {
        Stat {
            st_mode: 0o100644,
            st_size: 10,
            ..Stat::default()
        }
    }

    /// The 144 bytes of a stat, with the fields the tests use.
    fn stat_bytes(stat: Stat) -> Vec<u8> {
        let mut bytes = vec![0u8; 144];
        bytes[24..28].copy_from_slice(&stat.st_mode.to_ne_bytes());
        bytes[STAT_SIZE_OFFSET..STAT_SIZE_OFFSET + 8].copy_from_slice(&stat.st_size.to_ne_bytes());
        bytes
    }

    fn fake() -> Fake {
        let mut registers = BTreeMap::new();
        registers.insert((Bank::Current, SYSARG_RESULT), 0);
        registers.insert((Bank::Modified, SYSARG_1), 0x1000);
        registers.insert((Bank::Original, SYSARG_2), 0x2000);
        let mut memory = BTreeMap::new();
        memory.insert(0x2000, stat_bytes(symlink_stat()));
        Fake {
            sysnum: Sysnum::lstat as i32,
            registers,
            strings: BTreeMap::new(),
            memory,
            writes: Vec::new(),
            links: BTreeMap::new(),
            stats: BTreeMap::new(),
        }
    }

    #[test]
    fn the_link_size_is_written_back() {
        let mut fake = fake();
        fake.strings.insert(0x1000, b"/tmp/link\0".to_vec());
        fake.stats.insert(b"/tmp/link\0".to_vec(), symlink_stat());
        fake.links
            .insert(b"/tmp/link\0".to_vec(), b"target/path".to_vec());
        assert_eq!(handle_sysexit_end(&mut fake), 0);
        assert_eq!(fake.writes.len(), 1);
        let (dst, written) = &fake.writes[0];
        assert_eq!(*dst, 0x2000);
        let size = i64::from_ne_bytes(
            written[STAT_SIZE_OFFSET..STAT_SIZE_OFFSET + 8]
                .try_into()
                .unwrap(),
        );
        assert_eq!(size, b"target/path".len() as i64);
    }

    #[test]
    fn a_regular_file_is_left_alone() {
        let mut fake = fake();
        fake.strings.insert(0x1000, b"/tmp/file\0".to_vec());
        fake.stats.insert(b"/tmp/file\0".to_vec(), regular_stat());
        assert_eq!(handle_sysexit_end(&mut fake), 0);
        assert!(fake.writes.is_empty());
    }

    #[test]
    fn a_failed_lstat_is_left_alone() {
        let mut fake = fake();
        fake.registers
            .insert((Bank::Current, SYSARG_RESULT), (-2i64) as u64);
        fake.strings.insert(0x1000, b"/tmp/link\0".to_vec());
        fake.stats.insert(b"/tmp/link\0".to_vec(), symlink_stat());
        assert_eq!(handle_sysexit_end(&mut fake), 0);
        assert!(fake.writes.is_empty());
    }

    #[test]
    fn another_syscall_is_ignored() {
        let mut fake = fake();
        fake.sysnum = Sysnum::stat as i32;
        fake.strings.insert(0x1000, b"/tmp/link\0".to_vec());
        fake.stats.insert(b"/tmp/link\0".to_vec(), symlink_stat());
        assert_eq!(handle_sysexit_end(&mut fake), 0);
        assert!(fake.writes.is_empty());
    }

    #[test]
    fn a_too_long_path_is_an_error() {
        let mut fake = fake();
        fake.strings.insert(0x1000, vec![b'a'; PATH_MAX]);
        assert_eq!(handle_sysexit_end(&mut fake), ENAMETOOLONG);
        assert!(fake.writes.is_empty());
    }

    #[test]
    fn a_missing_host_path_propagates_the_error() {
        let mut fake = fake();
        fake.strings.insert(0x1000, b"/tmp/gone\0".to_vec());
        // No lstat entry: -ENOENT.
        assert_eq!(handle_sysexit_end(&mut fake), -2);
    }

    #[test]
    fn the_mode_test_is_the_c_one() {
        assert!(is_symlink(0o120777));
        assert!(!is_symlink(0o100644));
        assert!(!is_symlink(0o040755));
        assert!(!is_symlink(0));
    }

    #[test]
    fn the_prefix_constants_match_the_c() {
        assert_eq!(PREFIX, ".proot.l2s.");
        assert_eq!(DELETED_SUFFIX, " (deleted)");
    }
}
