//! Port of `proot/src/main/cpp/extension/hidden_files/hidden_files.c`:
//! hide every directory entry whose name starts with `.proot` from
//! getdents(2)/getdents64(2).

#![forbid(unsafe_code)]

use chain_rs::{has_chained_syscalls, register_chained_syscall, Tracee as ChainState};
use sysnum_rs::sysnum::Sysnum;

/// The prefix of the hidden names (HIDDEN_PREFIX, ".proot").
pub const HIDDEN_PREFIX: &[u8] = b".proot";

/// `hasprefix(prefix, str)`: whether `string` starts with `prefix`.
pub fn hasprefix(prefix: &[u8], string: &[u8]) -> bool {
    string.starts_with(prefix)
}

/// The offsets of a directory record: where `d_reclen` and `d_name` lie.
pub struct RecordLayout {
    /// The offset of the `d_reclen` field (an unsigned short).
    pub reclen_offset: usize,
    /// The offset of the `d_name` field.
    pub name_offset: usize,
}

impl RecordLayout {
    /// The layout of `struct linux_dirent64`.
    pub const DIRENT64: RecordLayout = RecordLayout {
        reclen_offset: 16,
        name_offset: 19,
    };

    /// The layout of `struct linux_dirent`: `2 * sizeof_word` for
    /// `d_ino`/`d_off` (the tracee's word size), then `d_reclen` and `d_name`.
    pub fn dirent(word_size: usize) -> Self {
        let reclen_offset = 2 * word_size;
        RecordLayout {
            reclen_offset,
            name_offset: reclen_offset + 2,
        }
    }
}

/// What [`handle_getdents`] needs from the C's `Tracee`.
pub trait GetdentsTracee {
    /// `get_sysnum(tracee, ORIGINAL)`: the syscall number, `original`
    /// selecting the ORIGINAL register bank.
    fn get_sysnum(&mut self, original: bool) -> i32;
    /// `peek_reg(tracee, version, arg)`: a register, 0 being SYSARG_RESULT.
    fn peek_reg(&mut self, original: bool, arg: u32) -> u64;
    /// `poke_reg(tracee, arg, value)` on the CURRENT bank.
    fn poke_reg(&mut self, arg: u32, value: u64);
    /// `read_data(tracee, dst, src, size)`.
    fn read_data(&mut self, src: u64, size: usize) -> Result<Vec<u8>, i32>;
    /// `write_data(tracee, dst, data)`.
    fn write_data(&mut self, dst: u64, data: &[u8]) -> Result<(), i32>;
    /// `readlink_proc_pid_fd(pid, fd, path)`: the host path a descriptor
    /// was opened through, or -errno.
    fn readlink_proc_pid_fd(&mut self, fd: i32) -> Result<Vec<u8>, i32>;
    /// `belongs_to_guestfs(tracee, host_path)`: whether the path is in the
    /// guest rootfs, not in a binding.
    fn belongs_to_guestfs(&mut self, host_path: &[u8]) -> bool;
    /// `sizeof_word(tracee)`: the tracee's word size.
    fn sizeof_word(&mut self) -> usize;
    /// `tracee->chain`, for has_chained_syscalls() and register_chained_syscall().
    fn chain_state(&mut self) -> &mut ChainState;
}

/// SYSARG_RESULT: the register holding the syscall's return value.
pub const SYSARG_RESULT: u32 = 0;
/// SYSARG_1: the first argument (the fd for getdents).
pub const SYSARG_1: u32 = 1;
/// SYSARG_2: the second argument (the buffer address).
pub const SYSARG_2: u32 = 2;
/// SYSARG_3: the third argument (the buffer size).
pub const SYSARG_3: u32 = 3;

/// The C's PR_getdents64 and PR_getdents values (the sysnums.list order,
/// which is what `get_sysnum()` returns: not the architecture numbers).
pub const PR_GETDENTS64: i32 = sysnum_rs::sysnum::Sysnum::getdents64 as i32;
/// `PR_getdents`.
pub const PR_GETDENTS: i32 = sysnum_rs::sysnum::Sysnum::getdents as i32;

/// `handle_getdents(tracee)`: on a successful getdents, copy the records
/// without the hidden names back into the buffer; when every record was
/// hidden, ask for the syscall to be made again.
///
/// Returns 0 or -errno, the C's status.
pub fn handle_getdents<T: GetdentsTracee>(tracee: &mut T) -> i32 {
    let sysnum = tracee.get_sysnum(true);
    if sysnum != PR_GETDENTS64 && sysnum != PR_GETDENTS {
        return 0;
    }

    // The number of bytes read, or -errno: nothing to hide then. (It used
    // to be read as unsigned, so an error was taken for a huge size.)
    let result = tracee.peek_reg(false, SYSARG_RESULT) as u32 as i32;
    if result <= 0 {
        return 0;
    }
    let result = result as usize;

    // Another extension (link2symlink hides files too) already asked for
    // getdents to be made again: asking once more would lose the next ones.
    if has_chained_syscalls(tracee.chain_state()) {
        return 0;
    }

    let orig_start = tracee.peek_reg(false, SYSARG_2);
    let count = tracee.peek_reg(false, SYSARG_3);

    let layout = if sysnum == PR_GETDENTS64 {
        RecordLayout::DIRENT64
    } else {
        RecordLayout::dirent(tracee.sizeof_word())
    };

    let fd = tracee.peek_reg(true, SYSARG_1) as i32;
    let Ok(path) = tracee.readlink_proc_pid_fd(fd) else {
        return 0;
    };
    if !tracee.belongs_to_guestfs(&path) {
        return 0;
    }

    let Ok(orig) = tracee.read_data(orig_start, result) else {
        return -5; // -EIO, as the C's status propagation
    };
    let mut copy = vec![0u8; result];

    let mut offset = 0usize;
    let mut nleft = 0usize;
    while offset < result {
        // Leave a listing that can't be parsed as it is, rather than loop
        // forever on a null d_reclen or read past the buffer.
        if offset + layout.name_offset >= result {
            return 0;
        }
        let reclen = u16::from_le_bytes([
            orig[offset + layout.reclen_offset],
            orig[offset + layout.reclen_offset + 1],
        ]) as usize;
        if reclen <= layout.name_offset || reclen > result - offset {
            return 0;
        }
        let name_start = offset + layout.name_offset;
        let name = &orig[name_start..offset + reclen];
        if !name.contains(&0) {
            return 0;
        }

        if !hasprefix(HIDDEN_PREFIX, name) {
            copy[nleft..nleft + reclen].copy_from_slice(&orig[offset..offset + reclen]);
            nleft += reclen;
        }
        offset += reclen;
    }

    if nleft == 0 {
        // Everything was hidden: call getdents again.
        let sysnum = if sysnum == PR_GETDENTS64 {
            Sysnum::getdents64
        } else {
            Sysnum::getdents
        };
        let fd = tracee.peek_reg(true, SYSARG_1);
        let _ = register_chained_syscall(
            tracee.chain_state(),
            sysnum,
            [fd, orig_start, count, 0, 0, 0],
        );
    } else {
        if tracee.write_data(orig_start, &copy[..nleft]).is_err() {
            return -5;
        }
        tracee.poke_reg(SYSARG_RESULT, nleft as u64);
    }

    0
}

/// A filtered syscall: the syscall and whether it also stops at its exit.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct FilteredSysnum {
    /// The syscall.
    pub value: i32,
    /// `FILTER_SYSEXIT`.
    pub filter_sysexit: bool,
}

/// The filtered syscalls of the extension: getdents and getdents64, at
/// SYSCALL_EXIT.
pub fn filtered_sysnums() -> Vec<FilteredSysnum> {
    vec![
        FilteredSysnum {
            value: PR_GETDENTS,
            filter_sysexit: true,
        },
        FilteredSysnum {
            value: PR_GETDENTS64,
            filter_sysexit: true,
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use chain_rs::Tracee as ChainTraceeState;
    use std::collections::BTreeMap;

    struct Fake {
        state: ChainTraceeState,
        sysnum: i32,
        original: BTreeMap<u32, u64>,
        current: BTreeMap<u32, u64>,
        data: BTreeMap<u64, Vec<u8>>,
        written: BTreeMap<u64, Vec<u8>>,
        host_path: Vec<u8>,
        in_guestfs: bool,
        word_size: usize,
    }

    impl Fake {
        fn new(sysnum: Sysnum, listing: &[u8]) -> Self {
            let mut original = BTreeMap::new();
            original.insert(SYSARG_1, 3);
            original.insert(SYSARG_2, 0x1000);
            original.insert(SYSARG_3, 1024);
            let mut current = BTreeMap::new();
            current.insert(SYSARG_RESULT, listing.len() as u64);
            current.insert(SYSARG_2, 0x1000);
            current.insert(SYSARG_3, 1024);
            let mut data = BTreeMap::new();
            data.insert(0x1000, listing.to_vec());
            Fake {
                state: ChainTraceeState::new(0),
                sysnum: sysnum as i32,
                original,
                current,
                data,
                written: BTreeMap::new(),
                host_path: b"/guest/tmp".to_vec(),
                in_guestfs: true,
                word_size: 8,
            }
        }
    }

    impl GetdentsTracee for Fake {
        fn get_sysnum(&mut self, _original: bool) -> i32 {
            self.sysnum
        }
        fn peek_reg(&mut self, _original: bool, arg: u32) -> u64 {
            if arg == SYSARG_RESULT {
                self.current.get(&arg).copied().unwrap_or(0)
            } else {
                self.current
                    .get(&arg)
                    .or_else(|| self.original.get(&arg))
                    .copied()
                    .unwrap_or(0)
            }
        }
        fn poke_reg(&mut self, arg: u32, value: u64) {
            self.current.insert(arg, value);
        }
        fn read_data(&mut self, src: u64, size: usize) -> Result<Vec<u8>, i32> {
            let data = self.data.get(&src).ok_or(-14)?;
            Ok(data[..size].to_vec())
        }
        fn write_data(&mut self, dst: u64, data: &[u8]) -> Result<(), i32> {
            self.written.insert(dst, data.to_vec());
            Ok(())
        }
        fn readlink_proc_pid_fd(&mut self, _fd: i32) -> Result<Vec<u8>, i32> {
            Ok(self.host_path.clone())
        }
        fn belongs_to_guestfs(&mut self, host_path: &[u8]) -> bool {
            self.in_guestfs && host_path.starts_with(b"/guest")
        }
        fn sizeof_word(&mut self) -> usize {
            self.word_size
        }
        fn chain_state(&mut self) -> &mut ChainState {
            &mut self.state
        }
    }

    /// A getdents64 record: ino, off (8 bytes each), reclen (2), type (1),
    /// name (NUL-terminated), padded to a multiple of 8.
    fn record64(name: &str) -> Vec<u8> {
        let name = format!("{name}\0");
        let reclen = (19 + name.len()).div_ceil(8) * 8;
        let mut record = vec![0u8; reclen];
        record[16..18].copy_from_slice(&(reclen as u16).to_le_bytes());
        record[18] = 8; // DT_REG
        record[19..19 + name.len()].copy_from_slice(name.as_bytes());
        record
    }

    #[test]
    fn a_prefix_matches_only_from_the_start() {
        assert!(hasprefix(b".proot", b".proot-foo"));
        assert!(hasprefix(b".proot", b".proot"));
        assert!(!hasprefix(b".proot", b"foo.proot"));
        assert!(!hasprefix(b".proot", b".proo"));
        assert!(!hasprefix(b".proot", b""));
    }

    #[test]
    fn hidden_records_are_removed_from_the_listing() {
        let mut listing = record64("a");
        listing.extend(record64(".proot-hidden"));
        listing.extend(record64("b"));
        let visible = record64("a").len() + record64("b").len();
        let mut fake = Fake::new(Sysnum::getdents64, &listing);
        assert_eq!(handle_getdents(&mut fake), 0);
        let written = &fake.written[&0x1000];
        assert_eq!(written.len(), visible);
        assert_eq!(fake.current[&SYSARG_RESULT], visible as u64);
        // The hidden record is gone, the others kept.
        let text = String::from_utf8_lossy(written);
        assert!(text.contains("a\0"));
        assert!(text.contains("b\0"));
        assert!(!text.contains(".proot-hidden"));
    }

    #[test]
    fn a_fully_hidden_listing_is_read_again() {
        let mut listing = record64(".proot-a");
        listing.extend(record64(".proot-b"));
        let mut fake = Fake::new(Sysnum::getdents64, &listing);
        assert_eq!(handle_getdents(&mut fake), 0);
        // Nothing was written; getdents64 is chained.
        assert!(fake.written.is_empty());
        let chained = fake.state.chain.syscalls.as_ref().unwrap();
        assert_eq!(chained[0].sysnum, Sysnum::getdents64);
        assert_eq!(chained[0].sysargs[0], 3);
        assert_eq!(chained[0].sysargs[1], 0x1000);
    }

    #[test]
    fn an_error_result_hides_nothing() {
        let listing = record64(".proot-a");
        let mut fake = Fake::new(Sysnum::getdents64, &listing);
        fake.current.insert(SYSARG_RESULT, (-2i64) as u64);
        assert_eq!(handle_getdents(&mut fake), 0);
        assert!(fake.written.is_empty());
    }

    #[test]
    fn a_bound_path_is_not_hidden() {
        let listing = record64(".proot-a");
        let mut fake = Fake::new(Sysnum::getdents64, &listing);
        fake.host_path = b"/tmp/somewhere".to_vec();
        assert_eq!(handle_getdents(&mut fake), 0);
        assert!(fake.written.is_empty());
    }

    #[test]
    fn an_unparsable_listing_is_left_alone() {
        // A record with a null reclen.
        let mut listing = vec![0u8; 32];
        listing[16..18].copy_from_slice(&0u16.to_le_bytes());
        let mut fake = Fake::new(Sysnum::getdents64, &listing);
        assert_eq!(handle_getdents(&mut fake), 0);
        assert!(fake.written.is_empty());
    }

    #[test]
    fn the_32_bit_dirent_layout_is_a_word_based_one() {
        // struct linux_dirent on a 32-bit tracee: ino (4), off (4), reclen (2), name.
        let layout = RecordLayout::dirent(4);
        assert_eq!(layout.reclen_offset, 8);
        assert_eq!(layout.name_offset, 10);

        // A getdents (not 64) listing with the 32-bit layout.
        let name = b"keep\0";
        let reclen = 10 + name.len();
        let mut listing = vec![0u8; reclen];
        listing[8..10].copy_from_slice(&(reclen as u16).to_le_bytes());
        listing[10..].copy_from_slice(name);
        let mut fake = Fake::new(Sysnum::getdents, &listing);
        fake.word_size = 4;
        assert_eq!(handle_getdents(&mut fake), 0);
        assert_eq!(fake.written[&0x1000], listing);
    }

    #[test]
    fn another_chained_syscall_blocks_the_work() {
        let listing = record64(".proot-a");
        let mut fake = Fake::new(Sysnum::getdents64, &listing);
        register_chained_syscall(&mut fake.state, Sysnum::getdents64, [0; 6]).unwrap();
        assert_eq!(handle_getdents(&mut fake), 0);
        // Still exactly one chained syscall, the one added by the test.
        assert_eq!(fake.state.chain.syscalls.as_ref().unwrap().len(), 1);
    }

    #[test]
    fn the_filtered_sysnums_are_the_two_getdents() {
        let sysnums = filtered_sysnums();
        assert_eq!(sysnums.len(), 2);
        assert!(sysnums.iter().all(|sysnum| sysnum.filter_sysexit));
        let values: Vec<i32> = sysnums.iter().map(|sysnum| sysnum.value).collect();
        assert!(values.contains(&PR_GETDENTS));
        assert!(values.contains(&PR_GETDENTS64));
    }
}
