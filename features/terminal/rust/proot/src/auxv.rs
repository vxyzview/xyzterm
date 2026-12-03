//! Port of `execve/auxv.c` and `execve/auxv.h`: reading and pushing the ELF
//! auxiliary vectors of a tracee.

#![allow(dead_code)]

use std::os::raw::{c_int, c_void};

use crate::abi::sizeof_word;
use crate::compat::{AT_NULL, Word};
use crate::mem::{errno, peek_word, set_errno, write_data};
use crate::reg::{peek_reg, Reg, RegVersion};
use crate::sysnum::{get_sysnum, Sysnum};
use crate::talloc::{self, Ctx};
use crate::tracee::Tracee;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct ElfAuxVector {
    pub r#type: Word,
    pub value: Word,
}

/// `IS_IN_SYSEXIT2(tracee, PR_execve)`.
fn is_in_sysexit2(tracee: &Tracee, sysnum: Sysnum) -> bool {
    tracee.status != 0 && get_sysnum(tracee, RegVersion::Original) == sysnum
}

/// Add the vector `[type, value]` to `vectors`. Returns `-errno` on error.
pub fn add_elf_aux_vector(vectors: &mut *mut ElfAuxVector, r#type: Word, value: Word) -> c_int {
    assert!(!vectors.is_null());
    assert!(!(*vectors).is_null());

    let nb_vectors = talloc::talloc_array_length(*vectors as Ctx);

    // Sanity checks.
    assert!(nb_vectors > 0);
    assert!(unsafe { (*vectors.add(nb_vectors - 1)).r#type } == AT_NULL);

    let tmp = talloc::talloc_realloc_size(
        talloc::talloc_parent(*vectors as Ctx),
        *vectors as Ctx,
        (nb_vectors + 1) * std::mem::size_of::<ElfAuxVector>(),
    );
    if tmp.is_null() {
        return -libc::ENOMEM;
    }
    *vectors = tmp as *mut ElfAuxVector;
    let vectors = *vectors;

    // Replace the sentinel with the new vector.
    unsafe {
        (*vectors.add(nb_vectors - 1)).r#type = r#type;
        (*vectors.add(nb_vectors - 1)).value = value;

        // Restore the sentinel.
        (*vectors.add(nb_vectors)).r#type = AT_NULL;
        (*vectors.add(nb_vectors)).value = 0;
    }

    0
}

// The words of the initial stack -- argc, argv[], envp[], auxv[] -- are
// loaded by chunks, which spares a process_vm_readv(2) per word. A chunk
// never spans a CHUNK_SIZE boundary, hence never two pages.
const CHUNK_SIZE: usize = 1024;

struct WordCache<'a> {
    tracee: &'a Tracee,
    /// Address of the loaded chunk in the tracee.
    address: Word,
    /// Size of the loaded chunk, 0 if none.
    size: usize,
    data: [u8; CHUNK_SIZE],
}

impl<'a> WordCache<'a> {
    fn new(tracee: &'a Tracee) -> Self {
        WordCache {
            tracee,
            address: 0,
            size: 0,
            data: [0; CHUNK_SIZE],
        }
    }

    /// Load the chunk that starts at `address`. Returns -1 if it couldn't be
    /// loaded at once.
    fn load_chunk(&mut self, address: Word) -> c_int {
        let size = CHUNK_SIZE - address as usize % CHUNK_SIZE;

        let local = libc::iovec {
            iov_base: self.data.as_mut_ptr() as *mut c_void,
            iov_len: size,
        };
        let remote = libc::iovec {
            iov_base: address as *mut c_void,
            iov_len: size,
        };

        let status = unsafe {
            libc::process_vm_readv(self.tracee.pid, &local, 1, &remote, 1, 0)
        };
        if status as usize == size {
            self.address = address;
            self.size = size;
            return 0;
        }

        self.size = 0;
        -1
    }

    /// Put in `value` the word at `address`, loading the chunk it lies in
    /// unless it is already loaded. Returns `-errno` on error.
    fn read_word(&mut self, address: Word, value: &mut Word) -> c_int {
        let word_size = sizeof_word(self.tracee);

        if self.size == 0
            || address < self.address
            || address - self.address > self.size as Word - word_size as Word
        {
            // Read this word alone when its chunk can't be loaded, as before
            // chunks were used: process_vm_readv(2) may be missing, or a
            // misaligned word may span a chunk boundary. This fails silently.
            if self.load_chunk(address) < 0 || self.size < word_size {
                self.size = 0;
                set_errno(0);
                *value = peek_word(self.tracee, address);
                let error = errno();
                return if error != 0 { -error } else { 0 };
            }
        }

        let offset = (address - self.address) as usize;
        if word_size == std::mem::size_of::<u32>() {
            let mut value32 = 0u32;
            unsafe {
                std::ptr::copy_nonoverlapping(
                    self.data.as_ptr().add(offset),
                    &mut value32 as *mut u32 as *mut u8,
                    std::mem::size_of::<u32>(),
                )
            };
            *value = value32 as Word;
        } else {
            unsafe {
                std::ptr::copy_nonoverlapping(
                    self.data.as_ptr().add(offset),
                    value as *mut Word as *mut u8,
                    std::mem::size_of::<Word>(),
                )
            };
        }

        0
    }
}

/// Get the address of the ELF auxiliary vectors table for `tracee`.
/// Returns 0 if an error occurred.
pub fn get_elf_aux_vectors_address(tracee: &Tracee) -> Word {
    // Sanity check: this works only in execve sysexit.
    debug_assert!(is_in_sysexit2(tracee, crate::sysnum::PR_execve));

    let mut cache = WordCache::new(tracee);

    // Right after execve, the stack layout is:
    //
    //     argc, argv[0], ..., 0, envp[0], ..., 0, auxv[0].type, ...
    let mut address = peek_reg(tracee, RegVersion::Current, Reg::StackPointer);

    // Read: argc
    let mut data: Word = 0;
    if cache.read_word(address, &mut data) < 0 {
        return 0;
    }

    // Skip: argc, argv, 0
    address += (1 + data + 1) * sizeof_word(tracee) as Word;

    // Skip: envp, 0
    loop {
        if cache.read_word(address, &mut data) < 0 {
            return 0;
        }
        address += sizeof_word(tracee) as Word;
        if data == 0 {
            break;
        }
    }

    address
}

/// Fetch ELF auxiliary vectors stored at `address` in `tracee`'s memory.
/// Returns `NULL` if an error occurred.
pub fn fetch_elf_aux_vectors(tracee: &Tracee, mut address: Word) -> *mut ElfAuxVector {
    let mut vectors: *mut ElfAuxVector = std::ptr::null_mut();
    let mut vector = ElfAuxVector {
        r#type: 0,
        value: 0,
    };
    let mut cache = WordCache::new(tracee);

    // It is assumed the sentinel always exists.
    vectors = talloc::talloc_array_size(
        tracee.ctx,
        std::mem::size_of::<ElfAuxVector>(),
        1,
    ) as *mut ElfAuxVector;
    if vectors.is_null() {
        return std::ptr::null_mut();
    }
    unsafe {
        (*vectors).r#type = AT_NULL;
        (*vectors).value = 0;
    }

    loop {
        if cache.read_word(address, &mut vector.r#type) < 0 {
            return std::ptr::null_mut();
        }
        address += sizeof_word(tracee) as Word;

        if vector.r#type == AT_NULL {
            break; // Already added.
        }

        if cache.read_word(address, &mut vector.value) < 0 {
            return std::ptr::null_mut();
        }
        address += sizeof_word(tracee) as Word;

        if add_elf_aux_vector(&mut vectors, vector.r#type, vector.value) < 0 {
            return std::ptr::null_mut();
        }
    }

    vectors
}

/// Store `value` as the `index`-th word of `data`, an array of words of the
/// `tracee`'s ABI.
fn store_word(tracee: &Tracee, data: &mut [u8], index: usize, value: Word) {
    let word_size = sizeof_word(tracee);

    if word_size == std::mem::size_of::<u32>() {
        let value32 = value as u32;
        unsafe {
            std::ptr::copy_nonoverlapping(
                &value32 as *const u32 as *const u8,
                data.as_mut_ptr().add(index * word_size),
                std::mem::size_of::<u32>(),
            )
        };
    } else {
        unsafe {
            std::ptr::copy_nonoverlapping(
                &value as *const Word as *const u8,
                data.as_mut_ptr().add(index * word_size),
                std::mem::size_of::<Word>(),
            )
        };
    }
}

/// Push ELF auxiliary `vectors` to `address` in `tracee`'s memory, all at
/// once. Returns `-errno` on error.
pub fn push_elf_aux_vectors(
    tracee: &mut Tracee,
    vectors: *const ElfAuxVector,
    address: Word,
) -> c_int {
    let word_size = sizeof_word(tracee);

    // Count the vectors, including the sentinel.
    let mut nb_vectors: usize = 1;
    while unsafe { (*vectors.add(nb_vectors - 1)).r#type } != AT_NULL {
        nb_vectors += 1;
    }

    let size = 2 * nb_vectors * word_size;
    let data = talloc::talloc_size(tracee.ctx, size);
    if data.is_null() {
        return -libc::ENOMEM;
    }

    let mut data_slice = unsafe { std::slice::from_raw_parts_mut(data, size) };
    for i in 0..nb_vectors - 1 {
        let vector = unsafe { *vectors.add(i) };
        store_word(tracee, &mut data_slice, 2 * i, vector.r#type);
        store_word(tracee, &mut data_slice, 2 * i + 1, vector.value);
    }

    let i = nb_vectors - 1;
    store_word(tracee, &mut data_slice, 2 * i, AT_NULL);
    store_word(tracee, &mut data_slice, 2 * i + 1, 0);

    write_data(tracee, address, data, size as Word)
}
