//! The Rust port of `tracee/mem.c`: safe Rust; `lib.rs` exports each function
//! under its C name.
//!
//! The C accesses the tracee's memory through `process_vm_readv(2)` /
//! `process_vm_writev(2)` first, then falls back to `ptrace(2)` one word at a
//! time. Both are reached here through [`RemoteMemory`], a trait of the
//! tracee's address space, so the copying logic (the part with all the edge
//! cases) is plain, testable Rust.

#![forbid(unsafe_code)]

/// The tracee's memory, as the C reaches it: whole buffers through
/// `process_vm_readv(2)` / `process_vm_writev(2)`, and single words through
/// `ptrace(2)`.
pub trait RemoteMemory {
    /// `process_vm_readv` of `dest.len()` bytes at `address`: `Ok(())` only
    /// when the whole read succeeded.
    fn read_vm(&self, dest: &mut [u8], address: u64) -> Result<(), ShortRead>;

    /// `process_vm_writev` of `source` at `address`: `Ok(())` only when the
    /// whole write succeeded.
    fn write_vm(&self, source: &[u8], address: u64) -> Result<(), ShortRead>;

    /// `process_vm_writev` of several buffers at once, one iovec each, at
    /// `address`.
    fn write_vectored(&self, sources: &[&[u8]], address: u64) -> Result<(), ShortRead>;

    /// `ptrace(PTRACE_PEEKDATA)`: the host word at `address`, or -errno.
    fn peek_word(&self, address: u64) -> Result<u64, i32>;

    /// `ptrace_pokedata_or_via_stub()`: writes the host word at `address`, or
    /// -errno.
    fn poke_word(&self, address: u64, value: u64) -> Result<(), i32>;

    /// `sizeof_word(tracee)`: 4 for a 32-bit tracee on a 64-bit kernel, 8
    /// otherwise.
    fn sizeof_word(&self) -> usize;

    /// `is_32on64_mode(tracee)`.
    fn is_32on64(&self) -> bool;

    /// `sysconf(_SC_PAGE_SIZE)`.
    fn page_size(&self) -> usize;
}

/// Why a whole-buffer transfer did not complete: the C falls back to the
/// word-by-word path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShortRead;

/// Loads the `index`-th host word of `data`, as the C `load_word()`: through a
/// `memcpy` on architectures that forbid misaligned access
/// (`NO_MISALIGNED_ACCESS`). Bytes past the end of `data` read as zero: the C
/// reads them from the caller's buffer, but only the bytes below `size` are
/// ever used.
pub fn load_word(data: &[u8], index: usize) -> u64 {
    let start = index * 8;
    let end = (start + 8).min(data.len());
    let mut word = [0u8; 8];
    if start < data.len() {
        word[..end - start].copy_from_slice(&data[start..end]);
    }
    u64::from_ne_bytes(word)
}

/// Stores the `index`-th host word of `data`, as the C `store_word()`.
pub fn store_word(data: &mut [u8], index: usize, value: u64) {
    data[index * 8..index * 8 + 8].copy_from_slice(&value.to_ne_bytes());
}

/// `write_data(tracee, dest_tracee, src_tracer, size)`: copies `source` to the
/// tracee's memory at `address`, or -errno.
///
/// The whole buffer is written at once when possible; otherwise word by word,
/// the last partial word read back first so the bytes beyond `size` are kept.
pub fn write_data(memory: &dyn RemoteMemory, address: u64, source: &[u8]) -> Result<(), i32> {
    let address = untag_pointer(address);
    let size = source.len();
    if memory.write_vm(source, address).is_ok() {
        return Ok(());
    }

    // The C's fallback walks host words, whatever the tracee's ABI: only
    // sizeof(word_t) is used here, and peek_word()/poke_word() take care of
    // the tracee's own word size.
    let word_size = std::mem::size_of::<usize>();
    let nb_trailing_bytes = size % word_size;
    let nb_full_words = (size - nb_trailing_bytes) / word_size;

    // Copy one word by one word, except for the last one.
    for i in 0..nb_full_words {
        let word = load_word(source, i);
        poke_word(memory, address + (i * word_size) as u64, word).map_err(|_| -14)?;
        // -EFAULT
    }

    if nb_trailing_bytes == 0 {
        return Ok(());
    }

    // Copy the bytes in the last word carefully since only the relevant ones
    // are overwritten.
    let last_address = address + (nb_full_words * word_size) as u64;
    let word = peek_word(memory, last_address).map_err(|_| -14)?; // -EFAULT
    let last_source_word = &source[nb_full_words * word_size..];
    let mut bytes = word.to_ne_bytes();
    bytes[..nb_trailing_bytes].copy_from_slice(&last_source_word[..nb_trailing_bytes]);
    poke_word(memory, last_address, u64::from_ne_bytes(bytes)).map_err(|_| -14) // -EFAULT
}

/// `writev_data(tracee, dest_tracee, src_tracer, src_tracer_count)`: writes
/// the buffers of `sources` one after the other at `address`, or -errno.
pub fn writev_data(memory: &dyn RemoteMemory, address: u64, sources: &[&[u8]]) -> Result<(), i32> {
    let address = untag_pointer(address);
    let size: usize = sources.iter().map(|source| source.len()).sum();

    // The C passes the iovec array straight to process_vm_writev.
    if memory.write_vectored(sources, address).is_ok() {
        return Ok(());
    }

    // Fallback: write each buffer in turn.
    let mut offset = 0;
    for source in sources {
        write_data(memory, address + offset, source)?;
        offset += source.len() as u64;
    }
    let _ = size;
    Ok(())
}

/// `read_data(tracee, dest_tracer, src_tracee, size)`: copies `dest.len()`
/// bytes of the tracee's memory at `address` into `dest`, or -errno.
pub fn read_data(memory: &dyn RemoteMemory, address: u64, dest: &mut [u8]) -> Result<(), i32> {
    let address = untag_pointer(address);
    let size = dest.len();
    if memory.read_vm(dest, address).is_ok() {
        return Ok(());
    }

    // The C's fallback walks host words, whatever the tracee's ABI (see
    // write_data()).
    let word_size = std::mem::size_of::<usize>();
    let nb_trailing_bytes = size % word_size;
    let nb_full_words = (size - nb_trailing_bytes) / word_size;

    // Copy one word by one word, except for the last one.
    for i in 0..nb_full_words {
        let word = memory
            .peek_word(address + (i * word_size) as u64)
            .map_err(|_| -14)?; // -EFAULT
        store_word(dest, i, word);
    }

    if nb_trailing_bytes == 0 {
        return Ok(());
    }

    let word = memory
        .peek_word(address + (nb_full_words * word_size) as u64)
        .map_err(|_| -14)?; // -EFAULT
    let last_source_word = word.to_ne_bytes();
    let last_dest_word = &mut dest[nb_full_words * word_size..];
    last_dest_word[..nb_trailing_bytes].copy_from_slice(&last_source_word[..nb_trailing_bytes]);
    Ok(())
}

/// `read_string(tracee, dest_tracer, src_tracee, max_size)`: copies at most
/// `dest.len()` bytes of the NUL-terminated string at `address` into `dest`,
/// and returns its length, terminator included, or -errno.
///
/// The C reads the string by chunks that never cross a page boundary, and
/// falls back to words when a chunk cannot be read.
pub fn read_string(memory: &dyn RemoteMemory, address: u64, dest: &mut [u8]) -> Result<usize, i32> {
    let address = untag_pointer(address);
    let max_size = dest.len();

    // A chunk shall not cross a page boundary: the chunk size is the page
    // size when it is smaller than 1024, 1024 otherwise.
    let page_size = memory.page_size();
    let chunk_size = if page_size > 0 && page_size < 1024 {
        page_size
    } else {
        1024
    };
    let chunk_mask = !(chunk_size - 1);

    // Read the string by chunk.
    let mut offset = 0;
    while offset < max_size {
        let current_chunk = (address as usize + offset) & chunk_mask;
        let next_chunk = current_chunk + chunk_size;

        // The number of bytes available up to the next chunk or max_size.
        let size = (next_chunk - (address as usize + offset)).min(max_size - offset);

        if memory
            .read_vm(&mut dest[offset..offset + size], address + offset as u64)
            .is_err()
        {
            break;
        }

        match dest[offset..offset + size]
            .iter()
            .position(|&byte| byte == 0)
        {
            Some(position) => return Ok(offset + position + 1),
            None => offset += size,
        }
    }
    if offset == max_size {
        // The whole buffer was read and holds no terminator: the C asserts
        // here and returns what it read.
        return Ok(max_size);
    }

    // Fallback to words if something went wrong.
    read_string_by_words(memory, address, dest)
}

/// `read_path(tracee, dest_tracer, src_tracee)`: copies to `dest` at most
/// `PATH_MAX` bytes -- including the end-of-string terminator -- from the
/// string at `address`. Returns the length of the string, terminator
/// included, or -errno (and -ENAMETOOLONG when the string doesn't fit).
pub fn read_path(memory: &dyn RemoteMemory, address: u64, dest: &mut [u8]) -> Result<usize, i32> {
    /// `PATH_MAX`.
    const PATH_MAX: usize = 4096;

    let length = dest.len().min(PATH_MAX);
    let dest = &mut dest[..length];
    let status = read_string(memory, address, dest)?;
    if status >= PATH_MAX {
        return Err(-36); // -ENAMETOOLONG
    }
    Ok(status)
}

/// The word-by-word fallback of `read_string()`.
fn read_string_by_words(
    memory: &dyn RemoteMemory,
    address: u64,
    dest: &mut [u8],
) -> Result<usize, i32> {
    let max_size = dest.len();
    // The C's fallback walks host words, whatever the tracee's ABI.
    let word_size = std::mem::size_of::<usize>();
    let nb_trailing_bytes = max_size % word_size;
    let nb_full_words = (max_size - nb_trailing_bytes) / word_size;

    // Copy one word by one word, except for the last one.
    for i in 0..nb_full_words {
        let word = memory
            .peek_word(address + (i * word_size) as u64)
            .map_err(|_| -14)?; // -EFAULT
        store_word(dest, i, word);

        // Stop once an end-of-string is detected.
        let source_word = word.to_ne_bytes();
        for (j, &byte) in source_word.iter().enumerate() {
            if byte == 0 {
                return Ok(i * word_size + j + 1);
            }
        }
    }

    let word = memory
        .peek_word(address + (nb_full_words * word_size) as u64)
        .map_err(|_| -14)?; // -EFAULT
    let source_word = word.to_ne_bytes();
    let dest_word = &mut dest[nb_full_words * word_size..];
    let mut j = 0;
    while j < nb_trailing_bytes {
        dest_word[j] = source_word[j];
        if source_word[j] == 0 {
            break;
        }
        j += 1;
    }
    Ok(nb_full_words * word_size + j + 1)
}

/// `peek_word(tracee, address)`: the word at `address`, or -errno.
///
/// The C returns the value and leaves the error in `errno`; here it is an
/// error code, and EIO is reported as EFAULT as the C maps it.
pub fn peek_word(memory: &dyn RemoteMemory, address: u64) -> Result<u64, i32> {
    let address = untag_pointer(address);
    let mut result = memory.peek_word(address).map_err(map_peek_errno)?;
    // Use only the 32 LSB when running a 32-bit process on a 64-bit kernel.
    if memory.is_32on64() {
        result &= 0xFFFFFFFF;
    }
    Ok(result)
}

/// `poke_word(tracee, address, value)`: sets the word at `address`, or
/// -errno.
pub fn poke_word(memory: &dyn RemoteMemory, address: u64, value: u64) -> Result<(), i32> {
    let address = untag_pointer(address);
    let word_size = memory.sizeof_word();

    if memory
        .write_vm(&value.to_ne_bytes()[..word_size], address)
        .is_ok()
    {
        return Ok(());
    }

    // Don't overwrite the 32 MSB when running a 32-bit process on a 64-bit
    // kernel.
    let mut value = value;
    if memory.is_32on64() {
        let tmp = memory.peek_word(address).map_err(map_peek_errno)?;
        value |= tmp & 0xFFFFFFFF_00000000;
    }

    memory.poke_word(address, value).map_err(map_peek_errno)
}

/// The C maps EIO to EFAULT ("different variations of this fault will return
/// EIO or EFAULT more or less arbitrarily" -- ptrace(2)).
fn map_peek_errno(status: i32) -> i32 {
    if status == -5 {
        -14 // -EIO -> -EFAULT
    } else {
        status
    }
}

/// `alloc_mem(tracee, size)`: moves the tracee's stack pointer by `size` and
/// returns the new address, or -errno.
///
/// `red_zone` is `RED_ZONE_SIZE` when no stack space was used yet (the stack
/// pointer equals the original one), 0 otherwise; `is_in_sysenter` is the C
/// assertion, checked here as an error.
pub fn alloc_mem(
    stack_pointer: u64,
    original_stack_pointer: u64,
    size: i64,
    red_zone: u64,
    is_in_sysenter: bool,
) -> Result<u64, i32> {
    // This function should be called in sysenter only since the stack pointer
    // is systematically restored at the end of sysexit.
    if !is_in_sysenter {
        return Err(-22); // -EINVAL
    }

    let mut size = size as i128;
    if stack_pointer == original_stack_pointer {
        size += red_zone as i128;
    }

    // Sanity check: the stack pointer would wrap around.
    if (size > 0 && (stack_pointer as i128) <= size)
        || (size < 0 && (stack_pointer as i128) >= u64::MAX as i128 + size)
    {
        return Err(-34); // -ERANGE
    }

    // Remember the stack grows downward.
    Ok((stack_pointer as i128 - size) as u64)
}

/// `clear_mem(tracee, address, size)`: writes `size` zero bytes at `address`,
/// or -errno.
pub fn clear_mem(memory: &dyn RemoteMemory, address: u64, size: usize) -> Result<(), i32> {
    let address = untag_pointer(address);
    write_data(memory, address, &vec![0u8; size])
}

/// `untag_pointer()` (`compat.h`): on AArch64 the top byte of a pointer is a
/// tag, dropped here; elsewhere the address is returned unchanged.
pub fn untag_pointer(address: u64) -> u64 {
    if cfg!(target_arch = "aarch64") {
        address & 0x00FF_FFFF_FFFF_FFFF
    } else {
        address
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;

    /// A flat tracee memory a test controls.
    struct Image {
        bytes: Rc<RefCell<Vec<u8>>>,
        word_size: usize,
        is_32on64: bool,
        page_size: usize,
        fail_vm: bool,
    }

    impl Image {
        fn new(size: usize, word_size: usize) -> Self {
            Image {
                bytes: Rc::new(RefCell::new(vec![0; size])),
                word_size,
                is_32on64: word_size == 4,
                page_size: 4096,
                fail_vm: false,
            }
        }

        fn write(&self, address: usize, data: &[u8]) {
            self.bytes.borrow_mut()[address..address + data.len()].copy_from_slice(data);
        }

        fn read(&self, address: usize, len: usize) -> Vec<u8> {
            self.bytes.borrow()[address..address + len].to_vec()
        }
    }

    impl RemoteMemory for Image {
        fn read_vm(&self, dest: &mut [u8], address: u64) -> Result<(), ShortRead> {
            if self.fail_vm {
                return Err(ShortRead);
            }
            let start = address as usize;
            let bytes = self.bytes.borrow();
            let source = bytes.get(start..start + dest.len()).ok_or(ShortRead)?;
            dest.copy_from_slice(source);
            Ok(())
        }

        fn write_vm(&self, source: &[u8], address: u64) -> Result<(), ShortRead> {
            if self.fail_vm {
                return Err(ShortRead);
            }
            let start = address as usize;
            let mut bytes = self.bytes.borrow_mut();
            let dest = bytes
                .get_mut(start..start + source.len())
                .ok_or(ShortRead)?;
            dest.copy_from_slice(source);
            Ok(())
        }

        fn write_vectored(&self, sources: &[&[u8]], address: u64) -> Result<(), ShortRead> {
            if self.fail_vm {
                return Err(ShortRead);
            }
            let mut at = address as usize;
            for source in sources {
                let mut bytes = self.bytes.borrow_mut();
                let dest = bytes.get_mut(at..at + source.len()).ok_or(ShortRead)?;
                dest.copy_from_slice(source);
                at += source.len();
            }
            Ok(())
        }

        fn peek_word(&self, address: u64) -> Result<u64, i32> {
            // ptrace(PTRACE_PEEKDATA) always transfers a host word.
            let start = address as usize;
            let bytes = self.bytes.borrow();
            let word = bytes.get(start..start + 8).ok_or(-14)?;
            let mut value = [0u8; 8];
            value.copy_from_slice(word);
            Ok(u64::from_ne_bytes(value))
        }

        fn poke_word(&self, address: u64, value: u64) -> Result<(), i32> {
            let start = address as usize;
            let mut bytes = self.bytes.borrow_mut();
            let dest = bytes.get_mut(start..start + 8).ok_or(-14)?;
            dest.copy_from_slice(&value.to_ne_bytes());
            Ok(())
        }

        fn sizeof_word(&self) -> usize {
            self.word_size
        }

        fn is_32on64(&self) -> bool {
            self.is_32on64
        }

        fn page_size(&self) -> usize {
            self.page_size
        }
    }

    #[test]
    fn write_data_whole_buffer() {
        let memory = Image::new(64, 8);
        write_data(&memory, 8, b"hello world").unwrap();
        assert_eq!(memory.read(8, 11), b"hello world");
    }

    #[test]
    fn write_data_word_by_word_keeps_the_tail() {
        let mut memory = Image::new(64, 8);
        memory.write(8, &[0xAA; 8]);
        memory.fail_vm = true;
        write_data(&memory, 8, b"abc").unwrap();
        assert_eq!(
            memory.read(8, 8),
            [b'a', b'b', b'c', 0xAA, 0xAA, 0xAA, 0xAA, 0xAA]
        );
    }

    #[test]
    fn write_data_word_by_word_full_words() {
        let mut memory = Image::new(64, 8);
        memory.fail_vm = true;
        write_data(&memory, 16, &[1u8, 2, 3, 4, 5, 6, 7, 8, 9, 10]).unwrap();
        assert_eq!(
            memory.read(16, 16),
            [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 0, 0, 0, 0, 0, 0]
        );
    }

    #[test]
    fn write_data_unmapped_is_efault() {
        let memory = Image::new(16, 8);
        assert_eq!(write_data(&memory, 12, &[0u8; 8]), Err(-14));
    }

    #[test]
    fn read_data_whole_buffer() {
        let memory = Image::new(64, 8);
        memory.write(4, b"abcdefghijk");
        let mut dest = [0u8; 11];
        read_data(&memory, 4, &mut dest).unwrap();
        assert_eq!(&dest, b"abcdefghijk");
    }

    #[test]
    fn read_data_word_by_word() {
        let mut memory = Image::new(64, 8);
        memory.write(0, &[10u8, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20]);
        memory.fail_vm = true;
        let mut dest = [0u8; 11];
        read_data(&memory, 0, &mut dest).unwrap();
        assert_eq!(dest, [10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20]);
    }

    #[test]
    fn read_path_refuses_a_string_that_does_not_fit() {
        let memory = Image::new(8192, 8);
        memory.write(100, b"/tmp/a\0");
        let mut dest = [0u8; 4096];
        assert_eq!(read_path(&memory, 100, &mut dest), Ok(7));

        // A string without terminator in PATH_MAX bytes: -ENAMETOOLONG.
        for offset in 0..4096 {
            memory.write(200 + offset, b"x");
        }
        assert_eq!(read_path(&memory, 200, &mut dest), Err(-36));
    }

    #[test]
    fn read_string_stops_at_the_terminator() {
        let memory = Image::new(4096, 8);
        memory.write(100, b"hello\0world");
        let mut dest = [0u8; 32];
        assert_eq!(read_string(&memory, 100, &mut dest), Ok(6));
        assert_eq!(&dest[..6], b"hello\0");
    }

    #[test]
    fn read_string_stops_at_a_chunk_boundary() {
        let memory = Image::new(4096, 8);
        // The terminator is the last byte of the first chunk.
        memory.write(1023, b"x\0");
        let mut dest = [0u8; 32];
        assert_eq!(read_string(&memory, 1023, &mut dest), Ok(2));
    }

    #[test]
    fn read_string_falls_back_to_words() {
        let mut memory = Image::new(4096, 8);
        memory.write(64, b"abc\0");
        memory.fail_vm = true;
        let mut dest = [0u8; 16];
        assert_eq!(read_string(&memory, 64, &mut dest), Ok(4));
        assert_eq!(&dest[..4], b"abc\0");
    }

    #[test]
    fn read_string_without_terminator_is_full() {
        let memory = Image::new(4096, 8);
        memory.write(0, &[b'a'; 16]);
        let mut dest = [0u8; 16];
        assert_eq!(read_string(&memory, 0, &mut dest), Ok(16));
    }

    #[test]
    fn peek_word_masks_32bit_values() {
        let mut memory = Image::new(64, 8);
        memory.write(0, &0x1122_3344_5566_7788u64.to_ne_bytes());
        memory.is_32on64 = false;
        assert_eq!(peek_word(&memory, 0), Ok(0x1122_3344_5566_7788));
        memory.is_32on64 = true;
        assert_eq!(peek_word(&memory, 0), Ok(0x5566_7788));
        assert_eq!(peek_word(&memory, 60), Err(-14));
    }

    #[test]
    fn poke_word_keeps_the_high_half_32on64() {
        let mut memory = Image::new(64, 8);
        memory.write(0, &0xAAAA_BBBB_CCCC_DDDDu64.to_ne_bytes());
        memory.fail_vm = true;
        memory.is_32on64 = true;
        poke_word(&memory, 0, 0x1234_5678).unwrap();
        assert_eq!(
            memory.read(0, 8),
            [0x78, 0x56, 0x34, 0x12, 0xBB, 0xBB, 0xAA, 0xAA]
        );
    }

    #[test]
    fn poke_word_whole_word_when_possible() {
        let memory = Image::new(64, 8);
        poke_word(&memory, 0, 7).unwrap();
        assert_eq!(memory.read(0, 8), 7u64.to_ne_bytes());
    }

    #[test]
    fn writev_data_writes_each_buffer() {
        let memory = Image::new(64, 8);
        writev_data(&memory, 8, &[b"abc", b"de"]).unwrap();
        assert_eq!(memory.read(8, 5), b"abcde");

        let mut memory = Image::new(64, 8);
        memory.fail_vm = true;
        writev_data(&memory, 8, &[b"abc", b"de"]).unwrap();
        assert_eq!(memory.read(8, 5), b"abcde");
    }

    #[test]
    fn alloc_mem_moves_the_stack_pointer_down() {
        // No red zone: the stack pointer already moved.
        assert_eq!(alloc_mem(1000, 2000, 10, 128, true), Ok(990));
        // The red zone is only added when the stack pointer is the original.
        assert_eq!(alloc_mem(1000, 1000, 10, 128, true), Ok(862));
    }

    #[test]
    fn alloc_mem_underflow_is_an_error() {
        assert_eq!(alloc_mem(5, 5, 10, 0, true), Err(-34));
        // Growing the stack upward would wrap around the top of the address space.
        assert_eq!(alloc_mem(u64::MAX - 5, 0, -10, 0, true), Err(-34));
        assert_eq!(alloc_mem(5, 5, 10, 0, false), Err(-22));
        // A negative size away from the top simply grows the stack pointer.
        assert_eq!(alloc_mem(5, 5, -10, 0, true), Ok(15));
    }

    #[test]
    fn clear_mem_zeroes() {
        let memory = Image::new(64, 8);
        memory.write(0, &[0xFF; 16]);
        clear_mem(&memory, 0, 16).unwrap();
        assert_eq!(memory.read(0, 16), [0u8; 16]);
    }

    #[test]
    fn load_and_store_word_are_neutral() {
        let mut data = [0u8; 16];
        store_word(&mut data, 0, 0x0123_4567_89AB_CDEF);
        assert_eq!(load_word(&data, 0), 0x0123_4567_89AB_CDEF);
    }

    #[test]
    fn load_word_past_the_end_is_zero() {
        let data = [1u8, 2, 3];
        assert_eq!(load_word(&data, 0) & 0xFFFF, 0x0201);
        assert_eq!(load_word(&data, 1), 0);
    }

    #[test]
    fn an_untagged_address_is_unchanged() {
        assert_eq!(untag_pointer(0x1234), 0x1234);
    }
}
