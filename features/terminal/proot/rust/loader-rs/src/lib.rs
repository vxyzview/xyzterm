//! Port of the host-testable parts of `loader/loader.c`: the load-script
//! statements and the two memory helpers (`clear`, `basename`).
//!
//! The script is a sequence of word-sized statements in the tracee's word
//! size, each an action followed by the payload `loader/script.h` gives it
//! (the C `LoadStatement` is `PACKED`, so there is no padding). The C reads
//! it through a `LoadStatement *` cursor; here [`Statement::read`] decodes one
//! statement at an address and says how many bytes it took, so the caller
//! keeps a byte cursor, as the C does with its `void *cursor`.
//!
//! The program that uses this is freestanding (no std, no libc); this part
//! takes raw addresses and is tested on the host against ordinary buffers.

#![no_std]

/// One machine word of the tracee (the C `word_t`).
pub type Word = usize;
/// One byte of the tracee (the C `byte_t`).
pub type Byte = u8;

/// `LOAD_ACTION_OPEN_NEXT`: close the previous file, then open another one.
pub const LOAD_ACTION_OPEN_NEXT: Word = 0;
/// `LOAD_ACTION_OPEN`: open a file.
pub const LOAD_ACTION_OPEN: Word = 1;
/// `LOAD_ACTION_MMAP_FILE`: map a part of the open file.
pub const LOAD_ACTION_MMAP_FILE: Word = 2;
/// `LOAD_ACTION_MMAP_ANON`: map anonymous memory.
pub const LOAD_ACTION_MMAP_ANON: Word = 3;
/// `LOAD_ACTION_MAKE_STACK_EXEC`: make the stack executable.
pub const LOAD_ACTION_MAKE_STACK_EXEC: Word = 4;
/// `LOAD_ACTION_START_TRACED`: start the program, under a ptracer.
pub const LOAD_ACTION_START_TRACED: Word = 5;
/// `LOAD_ACTION_START`: start the program.
pub const LOAD_ACTION_START: Word = 6;

/// The payload of an `OPEN*` statement.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Open {
    /// `open.string_address`: the NUL-terminated path.
    pub string_address: Word,
}

/// The payload of a `MMAP_*` statement.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mmap {
    /// `mmap.addr`: the requested address (`MAP_FIXED`).
    pub addr: Word,
    /// `mmap.length`.
    pub length: Word,
    /// `mmap.prot`.
    pub prot: Word,
    /// `mmap.offset`.
    pub offset: Word,
    /// `mmap.clear_length`: trailing bytes zeroed after a file mapping.
    pub clear_length: Word,
}

/// The payload of a `MAKE_STACK_EXEC` statement.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MakeStackExec {
    /// `make_stack_exec.start`: the page-aligned start of the stack.
    pub start: Word,
}

/// The payload of a `START*` statement.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Start {
    /// `start.stack_pointer`: the final stack pointer.
    pub stack_pointer: Word,
    /// `start.entry_point`: where to branch.
    pub entry_point: Word,
    /// `start.at_phdr`: the value put in `AT_PHDR`.
    pub at_phdr: Word,
    /// `start.at_phent`: the value put in `AT_PHENT`.
    pub at_phent: Word,
    /// `start.at_phnum`: the value put in `AT_PHNUM`.
    pub at_phnum: Word,
    /// `start.at_entry`: the value put in `AT_ENTRY`.
    pub at_entry: Word,
    /// `start.at_execfn`: the address of the executable name string.
    pub at_execfn: Word,
}

/// One statement of the load script.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Statement {
    /// `LOAD_ACTION_OPEN_NEXT`.
    OpenNext(Open),
    /// `LOAD_ACTION_OPEN`.
    Open(Open),
    /// `LOAD_ACTION_MMAP_FILE`.
    MmapFile(Mmap),
    /// `LOAD_ACTION_MMAP_ANON`.
    MmapAnon(Mmap),
    /// `LOAD_ACTION_MAKE_STACK_EXEC`.
    MakeStackExec(MakeStackExec),
    /// `LOAD_ACTION_START_TRACED`.
    StartTraced(Start),
    /// `LOAD_ACTION_START`.
    Start(Start),
}

impl Statement {
    /// The words of the payload of `action`, or `None` for an unknown one
    /// (the C `default: FATAL()`).
    fn payload_words(action: Word) -> Option<usize> {
        match action {
            LOAD_ACTION_OPEN_NEXT | LOAD_ACTION_OPEN => Some(1),
            LOAD_ACTION_MMAP_FILE | LOAD_ACTION_MMAP_ANON => Some(5),
            LOAD_ACTION_MAKE_STACK_EXEC => Some(1),
            LOAD_ACTION_START_TRACED | LOAD_ACTION_START => Some(7),
            _ => None,
        }
    }

    /// Reads the statement at `cursor` and returns it with its size in bytes
    /// (`LOAD_STATEMENT_SIZE`), or `None` for an unknown action.
    ///
    /// # Safety
    /// `cursor` must point into mapped memory holding a load script.
    pub unsafe fn read(cursor: Word) -> Option<(Statement, usize)> {
        // SAFETY: the caller guarantees the script is mapped.
        let action = unsafe { word_at(cursor) };
        let payload = Self::payload_words(action)?;
        let mut field = 0;
        let mut next = || {
            field += 1;
            // SAFETY: a known action's payload is part of the statement.
            unsafe { word_at(cursor + field * WORD) }
        };
        let statement = match action {
            LOAD_ACTION_OPEN_NEXT => Statement::OpenNext(Open {
                string_address: next(),
            }),
            LOAD_ACTION_OPEN => Statement::Open(Open {
                string_address: next(),
            }),
            LOAD_ACTION_MMAP_FILE => Statement::MmapFile(read_mmap(&mut next)),
            LOAD_ACTION_MMAP_ANON => Statement::MmapAnon(read_mmap(&mut next)),
            LOAD_ACTION_MAKE_STACK_EXEC => {
                Statement::MakeStackExec(MakeStackExec { start: next() })
            }
            LOAD_ACTION_START_TRACED => Statement::StartTraced(read_start(&mut next)),
            _ => Statement::Start(read_start(&mut next)),
        };
        Some((statement, (1 + payload) * WORD))
    }
}

/// The size of a word of the tracee.
pub const WORD: usize = core::mem::size_of::<Word>();

/// Reads one word of the script.
///
/// # Safety
/// `address` must point into mapped memory.
pub unsafe fn word_at(address: Word) -> Word {
    // SAFETY: the caller guarantees the address is mapped.
    unsafe { (address as *const Word).read() }
}

/// Reads one byte of the script's strings.
///
/// # Safety
/// `address` must point into mapped memory.
pub unsafe fn byte_at(address: Word) -> Byte {
    // SAFETY: the caller guarantees the address is mapped.
    unsafe { (address as *const Byte).read() }
}

/// Writes one word.
///
/// # Safety
/// `address` must point into memory the loader owns.
pub unsafe fn write_word(address: Word, value: Word) {
    // SAFETY: the caller guarantees the address is writable.
    unsafe { (address as *mut Word).write(value) }
}

/// The C's `clear(start, end)`: zero the bytes of `[start, end)`, aligned or
/// not (the C clears the misaligned head, the aligned middle and the
/// misaligned tail separately; byte by byte is the same result).
///
/// # Safety
/// `[start, end)` must be writable memory.
pub unsafe fn clear(start: Word, end: Word) {
    let mut cursor = start;
    while cursor < end {
        // SAFETY: the caller guarantees the range is writable.
        unsafe { (cursor as *mut Byte).write(0) };
        cursor += 1;
    }
}

/// The C's `basename(string_)`: the address of the last path component of
/// the NUL-terminated string.
///
/// # Safety
/// `string_` must point to a NUL-terminated string in mapped memory.
pub unsafe fn basename(string_: Word) -> Word {
    let mut end = string_;
    // SAFETY: the caller guarantees a NUL-terminated string.
    while unsafe { byte_at(end) } != 0 {
        end += 1;
    }
    let mut cursor = end;
    // SAFETY: walking back over the same string.
    while unsafe { byte_at(cursor) } != b'/' && cursor > string_ {
        cursor -= 1;
    }
    if cursor != string_ {
        cursor + 1
    } else {
        cursor
    }
}

/// The payload of a `MMAP_*` statement.
fn read_mmap(next: &mut impl FnMut() -> Word) -> Mmap {
    Mmap {
        addr: next(),
        length: next(),
        prot: next(),
        offset: next(),
        clear_length: next(),
    }
}

/// The payload of a `START*` statement.
fn read_start(next: &mut impl FnMut() -> Word) -> Start {
    Start {
        stack_pointer: next(),
        entry_point: next(),
        at_phdr: next(),
        at_phent: next(),
        at_phnum: next(),
        at_entry: next(),
        at_execfn: next(),
    }
}

// The test harness links std, which the freestanding build does not have.
#[cfg(test)]
extern crate std;

/// The errno a failed syscall returned (negative status), or 0.
pub fn errno(status: Word) -> Word {
    if (status as isize) < 0 {
        0usize.wrapping_sub(status)
    } else {
        0
    }
}

/// Append `bytes` at `buf[len..]`, truncating at the buffer's end; returns the new length.
pub fn append(buf: &mut [u8], mut len: usize, bytes: &[u8]) -> usize {
    for &byte in bytes {
        if len < buf.len() {
            buf[len] = byte;
            len += 1;
        }
    }
    len
}

/// Append `value` in decimal at `buf[len..]`, truncating at the buffer's end;
/// returns the new length.
pub fn push_decimal(buf: &mut [u8], mut len: usize, mut value: u32) -> usize {
    let mut digits = [0u8; 10];
    let mut count = 0;
    loop {
        digits[count] = b'0' + (value % 10) as u8;
        value /= 10;
        count += 1;
        if value == 0 {
            break;
        }
    }
    while count > 0 {
        count -= 1;
        if len < buf.len() {
            buf[len] = digits[count];
            len += 1;
        }
    }
    len
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::vec::Vec;

    /// A script in a host buffer: words written in order.
    fn script(words: &[Word]) -> Vec<Word> {
        words.to_vec()
    }

    #[test]
    fn a_statement_reads_its_payload_and_size() {
        let words = script(&[
            LOAD_ACTION_OPEN,
            0x1234,
            LOAD_ACTION_MMAP_FILE,
            0x1000,
            0x2000,
            7,
            0x3000,
            8,
            LOAD_ACTION_START,
            1,
            2,
            3,
            4,
            5,
            6,
            7,
        ]);
        let cursor = words.as_ptr() as Word;
        // SAFETY: the buffer holds a script.
        let (open, size) = unsafe { Statement::read(cursor) }.unwrap();
        assert_eq!(
            open,
            Statement::Open(Open {
                string_address: 0x1234
            })
        );
        assert_eq!(size, 2 * WORD);
        // SAFETY: same buffer, after the first statement.
        let (mmap, size) = unsafe { Statement::read(cursor + 2 * WORD) }.unwrap();
        assert_eq!(
            mmap,
            Statement::MmapFile(Mmap {
                addr: 0x1000,
                length: 0x2000,
                prot: 7,
                offset: 0x3000,
                clear_length: 8,
            })
        );
        assert_eq!(size, 6 * WORD);
        // SAFETY: same buffer, after the mmap.
        let (start, size) = unsafe { Statement::read(cursor + 8 * WORD) }.unwrap();
        assert_eq!(
            start,
            Statement::Start(Start {
                stack_pointer: 1,
                entry_point: 2,
                at_phdr: 3,
                at_phent: 4,
                at_phnum: 5,
                at_entry: 6,
                at_execfn: 7,
            })
        );
        assert_eq!(size, 8 * WORD);
    }

    #[test]
    fn an_unknown_action_is_none() {
        let words = script(&[9]);
        // SAFETY: the buffer holds one word.
        assert_eq!(unsafe { Statement::read(words.as_ptr() as Word) }, None);
    }

    #[test]
    fn clear_zeroes_the_whole_range() {
        let mut buffer = [0xffu8; 19];
        let start = buffer.as_mut_ptr() as Word + 3;
        // SAFETY: [3, 17) is inside the buffer.
        unsafe { clear(start, start + 14) };
        assert_eq!(&buffer[..3], &[0xff, 0xff, 0xff]);
        assert!(buffer[3..17].iter().all(|b| *b == 0));
        assert_eq!(&buffer[17..], &[0xff, 0xff]);
    }

    #[test]
    fn basename_finds_the_last_component() {
        let path = b"/usr/lib/libc.so\0";
        // SAFETY: a NUL-terminated string in a buffer.
        let name = unsafe { basename(path.as_ptr() as Word) };
        let offset = name - path.as_ptr() as Word;
        assert_eq!(&path[offset..], b"libc.so\0");
    }

    #[test]
    fn basename_of_a_bare_name_is_the_string() {
        let name = b"prog\0";
        // SAFETY: a NUL-terminated string in a buffer.
        assert_eq!(
            unsafe { basename(name.as_ptr() as Word) },
            name.as_ptr() as Word
        );
    }

    #[test]
    fn write_word_writes() {
        let mut slot: Word = 0;
        // SAFETY: the slot is writable.
        unsafe { write_word(&mut slot as *mut Word as Word, 0xabc) };
        assert_eq!(slot, 0xabc);
    }

    #[test]
    fn append_truncates_at_the_end_of_the_buffer() {
        let mut buffer = [0u8; 4];
        let len = append(&mut buffer, 0, b"ab");
        assert_eq!(len, 2);
        let len = append(&mut buffer, len, b"cdef");
        assert_eq!(len, 4);
        assert_eq!(&buffer, b"abcd");
    }

    #[test]
    fn push_decimal_writes_the_number() {
        let mut buffer = [0u8; 12];
        let len = push_decimal(&mut buffer, 0, 4_294_967_295);
        assert_eq!(&buffer[..len], b"4294967295");
        let len = push_decimal(&mut buffer, 0, 0);
        assert_eq!(&buffer[..len], b"0");
    }

    #[test]
    fn errno_of_a_failed_syscall() {
        // Syscalls report -errno in the result word.
        assert_eq!(errno(0usize.wrapping_sub(13)), 13);
        assert_eq!(errno(0), 0);
        assert_eq!(errno(42), 0);
    }
}
