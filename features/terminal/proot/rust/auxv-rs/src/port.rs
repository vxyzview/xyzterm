//! The Rust port of `execve/auxv.c`: safe Rust; `lib.rs` exports each function under its C name.
//!
//! The ELF auxiliary vectors live on a tracee's initial stack, right after
//! `argc`, `argv[]` and `envp[]`. The C reads them through `process_vm_readv(2)`
//! in 1024-byte chunks (a chunk never spans a `CHUNK_SIZE` boundary, hence never
//! two pages: the stack ends with the strings these arrays point to, and a read
//! that went beyond its last page would fail), falling back to one `peek_word`
//! at a time when a chunk cannot be read.

#![forbid(unsafe_code)]

/// Why a chunk of the tracee's memory could not be read in one go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShortRead;

/// The words of a tracee's memory, as the C reaches them through
/// `process_vm_readv(2)` and `peek_word(2)`.
pub trait RemoteMemory {
    /// `process_vm_readv` of `dest.len()` bytes at `address`, all at once:
    /// `Ok(())` only when the whole read succeeded.
    fn read_vm(&self, dest: &mut [u8], address: u64) -> Result<(), ShortRead>;

    /// `peek_word(tracee, address)`: the word at `address`, or -errno.
    fn peek_word(&self, address: u64) -> Result<u64, i32>;

    /// `sizeof_word(tracee)`: 4 for a 32-bit tracee on a 64-bit kernel, 8
    /// otherwise.
    fn sizeof_word(&self) -> usize;
}

/// The C `AT_NULL`.
pub const AT_NULL: u64 = 0;

/// One `ElfAuxVector`: two *host* words, like the C struct (the tracee's word
/// size only matters when reading or writing its memory).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct ElfAuxVector {
    /// The `AT_*` type.
    pub r#type: u64,
    /// Its value.
    pub value: u64,
}

/// `#define CHUNK_SIZE 1024`: the size of the chunks the initial stack is read by.
pub const CHUNK_SIZE: usize = 1024;

/// The C `WordCache`: the current chunk of the tracee's stack, if any.
#[derive(Debug)]
pub struct WordCache {
    /// Address of the loaded chunk in the tracee.
    address: u64,
    /// Size of the loaded chunk, 0 if none.
    size: usize,
    /// The chunk's bytes.
    data: [u8; CHUNK_SIZE],
}

impl Default for WordCache {
    fn default() -> Self {
        WordCache {
            address: 0,
            size: 0,
            data: [0; CHUNK_SIZE],
        }
    }
}

impl WordCache {
    /// An empty cache.
    pub fn new() -> Self {
        Self::default()
    }

    /// `load_chunk(cache, address)`: loads the chunk starting at `address`,
    /// which never crosses a `CHUNK_SIZE` boundary, and returns -1 if it
    /// could not be loaded at once, 0 otherwise.
    fn load_chunk(&mut self, memory: &dyn RemoteMemory, address: u64) -> i32 {
        let size = CHUNK_SIZE - address as usize % CHUNK_SIZE;
        let mut data = [0u8; CHUNK_SIZE];
        if memory.read_vm(&mut data[..size], address).is_ok() {
            self.address = address;
            self.size = size;
            self.data = data;
            return 0;
        }
        self.size = 0;
        -1
    }

    /// `read_word(cache, address, value)`: the word at `address` of the
    /// tracee, loading its chunk unless it is already loaded, or -errno.
    ///
    /// When the chunk cannot be loaded, the word is read alone, as before
    /// chunks were used. That fails silently, as the callers of the C report
    /// nothing either.
    pub fn read_word(&mut self, memory: &dyn RemoteMemory, address: u64) -> Result<u64, i32> {
        let word_size = memory.sizeof_word();
        // The C: `address < cache->address || address - cache->address > cache->size - word_size`
        // (the unsigned subtraction also catches an address below the chunk).
        let in_chunk = self.size != 0
            && address >= self.address
            && (address - self.address) as usize <= self.size - word_size;
        if !in_chunk && (self.load_chunk(memory, address) < 0 || self.size < word_size) {
            self.size = 0;
            return memory.peek_word(address);
        }
        let offset = (address - self.address) as usize;
        let bytes = &self.data[offset..offset + word_size];
        let mut value = [0u8; 8];
        value[..word_size].copy_from_slice(bytes);
        Ok(u64::from_ne_bytes(value))
    }
}

/// `get_elf_aux_vectors_address(tracee)`: the address of the ELF auxiliary
/// vectors of `tracee`, whose stack layout right after `execve` is
/// `argc, argv[0], ..., 0, envp[0], ..., 0, auxv[0].type, auxv[0].value, ..., 0, 0`.
/// Returns 0 if an error occurred.
pub fn get_elf_aux_vectors_address(
    memory: &dyn RemoteMemory,
    stack_pointer: u64,
) -> Result<u64, i32> {
    let mut cache = WordCache::new();
    let word = memory.sizeof_word() as u64;
    let mut address = stack_pointer;

    // Read: argc.
    let argc = cache.read_word(memory, address)?;

    // Skip: argc, argv, 0.
    address += (1 + argc + 1) * word;

    // Skip: envp, 0.
    loop {
        let data = cache.read_word(memory, address)?;
        address += word;
        if data == 0 {
            break;
        }
    }

    Ok(address)
}

/// `add_elf_aux_vector(vectors, type, value)`: appends the vector
/// `[type, value]` before the `AT_NULL` sentinel of `vectors`, and restores the
/// sentinel after it. `vectors` always holds the sentinel, as in the C.
pub fn add_elf_aux_vector(vectors: &mut Vec<ElfAuxVector>, r#type: u64, value: u64) {
    // Sanity checks of the C: `nb_vectors > 0` and the last is AT_NULL.
    assert!(!vectors.is_empty());
    assert_eq!(vectors[vectors.len() - 1].r#type, AT_NULL);

    // Replace the sentinel with the new vector, then restore the sentinel.
    let sentinel = vectors.len() - 1;
    vectors[sentinel] = ElfAuxVector { r#type, value };
    vectors.push(ElfAuxVector {
        r#type: AT_NULL,
        value: 0,
    });
}

/// `fetch_elf_aux_vectors(tracee, address)`: the vectors at `address`, in an
/// ABI independent form, the sentinel included, or -errno.
pub fn fetch_elf_aux_vectors(
    memory: &dyn RemoteMemory,
    address: u64,
) -> Result<Vec<ElfAuxVector>, i32> {
    let mut cache = WordCache::new();
    let word = memory.sizeof_word() as u64;
    let mut address = address;

    // It is assumed the sentinel always exists.
    let mut vectors = vec![ElfAuxVector {
        r#type: AT_NULL,
        value: 0,
    }];

    loop {
        let r#type = cache.read_word(memory, address)?;
        address += word;

        if r#type == AT_NULL {
            break; // Already added.
        }

        let value = cache.read_word(memory, address)?;
        address += word;

        add_elf_aux_vector(&mut vectors, r#type, value);
    }

    Ok(vectors)
}

/// `AT_EXECFN`, the type of the path of the program executed.
pub const AT_EXECFN: u64 = 31;

/// The `AT_NULL`-terminated vector `data` holds a `AT_EXECFN` entry among its
/// first `data.len()` bytes: replace its value with `execfn_addr`. Port of the
/// loop the read(2) and prctl(PR_GET_AUXV) exit stages share
/// (`for (offset = 0; offset + entry_size <= result; offset += entry_size)`).
///
/// Returns whether the entry was found and patched.
pub fn patch_execfn(data: &mut [u8], execfn_addr: u64, word_size: usize) -> bool {
    let entry_size = 2 * word_size;
    let mut offset = 0;
    while offset + entry_size <= data.len() {
        let r#type = read_word_at(&data[offset..], word_size);
        if r#type == AT_NULL {
            break;
        }
        if r#type == AT_EXECFN {
            write_word_at(&mut data[offset + word_size..], execfn_addr, word_size);
            return true;
        }
        offset += entry_size;
    }
    false
}

/// The first word of `data`, of the tracee's ABI.
fn read_word_at(data: &[u8], word_size: usize) -> u64 {
    let mut bytes = [0u8; 8];
    bytes[..word_size].copy_from_slice(&data[..word_size]);
    u64::from_ne_bytes(bytes)
}

/// Stores `value` as the first word of `data`, of the tracee's ABI.
fn write_word_at(data: &mut [u8], value: u64, word_size: usize) {
    data[..word_size].copy_from_slice(&value.to_ne_bytes()[..word_size]);
}

/// `store_word(tracee, data, index, value)`: stores `value` as the `index`-th
/// word of `data`, an array of words of the tracee's ABI.
pub fn store_word(data: &mut [u8], index: usize, value: u64, word_size: usize) {
    let bytes = value.to_ne_bytes();
    data[index * word_size..index * word_size + word_size].copy_from_slice(&bytes[..word_size]);
}

/// `push_elf_aux_vectors(tracee, vectors, address)`: writes `vectors`, the
/// sentinel included, as words of the tracee's ABI at `address`, all at once,
/// and returns the bytes to write, or -errno.
///
/// The C writes them itself with `write_data()`; here the caller does.
pub fn push_elf_aux_vectors(vectors: &[ElfAuxVector], word_size: usize) -> Result<Vec<u8>, i32> {
    // Count the vectors, including the sentinel.
    let mut nb_vectors = 1;
    while vectors[nb_vectors - 1].r#type != AT_NULL {
        nb_vectors += 1;
    }

    let mut data = vec![0u8; 2 * nb_vectors * word_size];
    let mut i = 0;
    while i < nb_vectors - 1 {
        store_word(&mut data, 2 * i, vectors[i].r#type, word_size);
        store_word(&mut data, 2 * i + 1, vectors[i].value, word_size);
        i += 1;
    }

    store_word(&mut data, 2 * i, AT_NULL, word_size);
    store_word(&mut data, 2 * i + 1, 0, word_size);

    Ok(data)
}

/// `fill_file_with_auxv(ptracee, path, vectors)`: writes `vectors`, the
/// sentinel included, to the file `path` as words of the tracee's ABI.
/// Returns -1 on error, 0 otherwise.
pub fn fill_file_with_auxv(path: &[u8], vectors: &[ElfAuxVector], word_size: usize) -> i32 {
    use std::io::Write;
    use std::os::unix::ffi::OsStrExt;

    let Ok(mut file) = std::fs::File::create(std::ffi::OsStr::from_bytes(path)) else {
        return -1;
    };

    let mut i = 0;
    loop {
        let mut entry = [0u8; 16];
        entry[..word_size].copy_from_slice(&vectors[i].r#type.to_ne_bytes()[..word_size]);
        entry[word_size..2 * word_size]
            .copy_from_slice(&vectors[i].value.to_ne_bytes()[..word_size]);
        if file.write_all(&entry[..2 * word_size]).is_err() {
            return -1;
        }
        let last = vectors[i].r#type == AT_NULL;
        i += 1;
        if last {
            break;
        }
    }

    0
}

/// A tracee's memory a test can control: a flat byte space.
#[derive(Debug, Clone)]
pub struct MemoryImage {
    /// The bytes of the address space, from address 0.
    pub bytes: std::rc::Rc<std::cell::RefCell<Vec<u8>>>,
    /// The tracee's word size (4 for 32-on-64, 8 otherwise).
    pub word_size: usize,
    /// Fail `read_vm` for every address, to exercise the one-word fallback.
    pub fail_chunks: bool,
}

impl MemoryImage {
    /// An image of `size` zero bytes.
    pub fn new(size: usize, word_size: usize) -> Self {
        MemoryImage {
            bytes: std::rc::Rc::new(std::cell::RefCell::new(vec![0; size])),
            word_size,
            fail_chunks: false,
        }
    }

    /// Writes `data` at `address`.
    pub fn write(&self, address: u64, data: &[u8]) {
        let start = address as usize;
        self.bytes.borrow_mut()[start..start + data.len()].copy_from_slice(data);
    }

    /// Writes a word at `address`.
    pub fn write_word(&self, address: u64, value: u64) {
        self.write(address, &value.to_ne_bytes()[..self.word_size]);
    }
}

impl RemoteMemory for MemoryImage {
    fn read_vm(&self, dest: &mut [u8], address: u64) -> Result<(), ShortRead> {
        if self.fail_chunks {
            return Err(ShortRead);
        }
        let start = address as usize;
        let bytes = self.bytes.borrow();
        let source = bytes.get(start..start + dest.len()).ok_or(ShortRead)?;
        dest.copy_from_slice(source);
        Ok(())
    }

    fn peek_word(&self, address: u64) -> Result<u64, i32> {
        let start = address as usize;
        let bytes = self.bytes.borrow();
        let word = bytes.get(start..start + self.word_size).ok_or(-14)?; // -EFAULT
        let mut value = [0u8; 8];
        value[..self.word_size].copy_from_slice(word);
        Ok(u64::from_ne_bytes(value))
    }

    fn sizeof_word(&self) -> usize {
        self.word_size
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_word_in_the_loaded_chunk() {
        let memory = MemoryImage::new(4096, 8);
        memory.write_word(100, 0x1122_3344_5566_7788);
        memory.write_word(108, 7);
        let mut cache = WordCache::new();
        assert_eq!(
            cache.read_word(&memory, 100).unwrap(),
            0x1122_3344_5566_7788
        );
        // The chunk is loaded once: the second word comes from the cache.
        assert_eq!(cache.read_word(&memory, 108).unwrap(), 7);
        // A write to the tracee after the load is not seen until the chunk is
        // left and reloaded, as in the C.
        memory.write_word(108, 9);
        assert_eq!(cache.read_word(&memory, 108).unwrap(), 7);
    }

    #[test]
    fn a_word_at_a_chunk_boundary() {
        let memory = MemoryImage::new(4096, 8);
        // A word that starts at the last byte of a chunk spans two chunks: the
        // chunk of its address is loaded from its start, so the word fits in
        // it only when the address is aligned; an unaligned one falls back.
        memory.write_word(1024 - 8, 0xabcd);
        let mut cache = WordCache::new();
        assert_eq!(cache.read_word(&memory, 1024 - 8).unwrap(), 0xabcd);
    }

    #[test]
    fn a_32bit_word() {
        let memory = MemoryImage::new(4096, 4);
        memory.write_word(16, 0xdead_beef);
        memory.write_word(20, 0x1234_5678);
        let mut cache = WordCache::new();
        assert_eq!(cache.read_word(&memory, 16).unwrap(), 0xdead_beef);
        // The next word is read at +4, not +8.
        assert_eq!(cache.read_word(&memory, 20).unwrap(), 0x1234_5678);
    }

    #[test]
    fn the_fallback_reads_one_word() {
        let mut memory = MemoryImage::new(4096, 8);
        memory.write_word(64, 42);
        memory.fail_chunks = true;
        let mut cache = WordCache::new();
        assert_eq!(cache.read_word(&memory, 64).unwrap(), 42);
        // And an unreadable word is -errno.
        assert_eq!(cache.read_word(&memory, 100_000), Err(-14));
    }

    #[test]
    fn the_aux_vectors_address_skips_argc_argv_envp() {
        let memory = MemoryImage::new(4096, 8);
        let stack = 512u64;
        // argc = 2, argv[0], argv[1], 0, envp[0], envp[1], 0, then auxv.
        memory.write_word(stack, 2);
        for i in 1..=2 {
            memory.write_word(stack + i * 8, 0x1000 + i);
        }
        memory.write_word(stack + 3 * 8, 0);
        memory.write_word(stack + 4 * 8, 0x2000);
        memory.write_word(stack + 5 * 8, 0x2001);
        memory.write_word(stack + 6 * 8, 0);
        assert_eq!(
            get_elf_aux_vectors_address(&memory, stack).unwrap(),
            stack + 7 * 8
        );
    }

    #[test]
    fn the_vectors_are_fetched_up_to_the_sentinel() {
        let memory = MemoryImage::new(4096, 8);
        memory.write_word(200, 6); // AT_PAGESZ
        memory.write_word(208, 4096);
        memory.write_word(216, 33); // AT_SYSINFO_EHDR
        memory.write_word(224, 0x7f00);
        memory.write_word(232, 0); // AT_NULL
        memory.write_word(240, 0);
        let vectors = fetch_elf_aux_vectors(&memory, 200).unwrap();
        assert_eq!(vectors.len(), 3);
        assert_eq!(
            vectors[0],
            ElfAuxVector {
                r#type: 6,
                value: 4096
            }
        );
        assert_eq!(
            vectors[1],
            ElfAuxVector {
                r#type: 33,
                value: 0x7f00
            }
        );
        assert_eq!(
            vectors[2],
            ElfAuxVector {
                r#type: AT_NULL,
                value: 0
            }
        );
    }

    #[test]
    fn a_sentinel_only() {
        let memory = MemoryImage::new(4096, 8);
        memory.write_word(8, 0);
        let vectors = fetch_elf_aux_vectors(&memory, 8).unwrap();
        assert_eq!(vectors.len(), 1);
        assert_eq!(vectors[0].r#type, AT_NULL);
    }

    #[test]
    fn adding_keeps_the_sentinel_last() {
        let mut vectors = vec![ElfAuxVector {
            r#type: AT_NULL,
            value: 0,
        }];
        add_elf_aux_vector(&mut vectors, 6, 4096);
        add_elf_aux_vector(&mut vectors, 33, 0x7f00);
        assert_eq!(
            vectors,
            vec![
                ElfAuxVector {
                    r#type: 6,
                    value: 4096
                },
                ElfAuxVector {
                    r#type: 33,
                    value: 0x7f00
                },
                ElfAuxVector {
                    r#type: AT_NULL,
                    value: 0
                },
            ]
        );
    }

    #[test]
    fn pushing_packs_the_words_of_the_tracee() {
        let vectors = vec![
            ElfAuxVector {
                r#type: 6,
                value: 4096,
            },
            ElfAuxVector {
                r#type: AT_NULL,
                value: 0,
            },
        ];
        let data = push_elf_aux_vectors(&vectors, 8).unwrap();
        assert_eq!(data.len(), 4 * 8);
        assert_eq!(u64::from_ne_bytes(data[0..8].try_into().unwrap()), 6);
        assert_eq!(u64::from_ne_bytes(data[8..16].try_into().unwrap()), 4096);
        assert_eq!(u64::from_ne_bytes(data[16..24].try_into().unwrap()), 0);

        let data = push_elf_aux_vectors(&vectors, 4).unwrap();
        assert_eq!(data.len(), 4 * 4);
        assert_eq!(u32::from_ne_bytes(data[0..4].try_into().unwrap()), 6);
        assert_eq!(u32::from_ne_bytes(data[4..8].try_into().unwrap()), 4096);
    }

    #[test]
    fn a_32bit_sentinel() {
        let memory = MemoryImage::new(4096, 4);
        memory.write_word(4, 6);
        memory.write_word(8, 4096);
        memory.write_word(12, 0);
        let vectors = fetch_elf_aux_vectors(&memory, 4).unwrap();
        assert_eq!(vectors.len(), 2);
        assert_eq!(
            vectors[0],
            ElfAuxVector {
                r#type: 6,
                value: 4096
            }
        );
    }

    #[test]
    fn vectors_are_written_to_a_file_in_the_tracee_abi() {
        let vectors = [
            ElfAuxVector {
                r#type: 6,
                value: 4096,
            },
            ElfAuxVector {
                r#type: AT_NULL,
                value: 0,
            },
        ];
        let path = std::env::temp_dir().join("auxv-rs-fill-file");
        let path_bytes = path.as_os_str().as_encoded_bytes();

        assert_eq!(fill_file_with_auxv(path_bytes, &vectors, 8), 0);
        let content = std::fs::read(&path).unwrap();
        assert_eq!(content.len(), 4 * 8);
        assert_eq!(u64::from_ne_bytes(content[0..8].try_into().unwrap()), 6);
        assert_eq!(u64::from_ne_bytes(content[8..16].try_into().unwrap()), 4096);

        assert_eq!(fill_file_with_auxv(path_bytes, &vectors, 4), 0);
        let content = std::fs::read(&path).unwrap();
        assert_eq!(content.len(), 4 * 4);
        assert_eq!(u32::from_ne_bytes(content[0..4].try_into().unwrap()), 6);
        assert_eq!(u32::from_ne_bytes(content[4..8].try_into().unwrap()), 4096);

        // A path that cannot be opened.
        assert_eq!(fill_file_with_auxv(b"/nonexistent-dir/x", &vectors, 8), -1);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn store_word_truncates_to_the_tracee_word() {
        let mut data = [0u8; 8];
        store_word(&mut data, 0, 0x1_0000_0002, 4);
        assert_eq!(u32::from_ne_bytes(data[0..4].try_into().unwrap()), 2);
    }

    #[test]
    fn the_execfn_entry_is_patched() {
        // AT_PHDR, then AT_EXECFN, then AT_NULL.
        let mut data = vec![0u8; 6 * 8];
        store_word(&mut data, 0, 3, 8);
        store_word(&mut data, 1, 0x1000, 8);
        store_word(&mut data, 2, AT_EXECFN, 8);
        store_word(&mut data, 3, 0x2000, 8);
        store_word(&mut data, 4, AT_NULL, 8);

        assert!(patch_execfn(&mut data, 0xfeed, 8));
        assert_eq!(read_word_at(&data[16..], 8), AT_EXECFN);
        assert_eq!(read_word_at(&data[24..], 8), 0xfeed);

        // No AT_EXECFN entry: nothing changes.
        let mut data = vec![0u8; 4 * 8];
        store_word(&mut data, 0, 3, 8);
        store_word(&mut data, 2, AT_NULL, 8);
        assert!(!patch_execfn(&mut data, 0xfeed, 8));
    }
}
