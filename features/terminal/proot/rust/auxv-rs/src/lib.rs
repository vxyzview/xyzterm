//! C ABI for `execve/auxv.c`: drop-in replacements with the original names and
//! signatures (see `include/auxv_rs.h`). All of the crate's `unsafe` code lives
//! in this file.

pub mod port;

use port::ElfAuxVector;
use std::ffi::c_int;

/// proot's `word_t` (`arch.h`): `unsigned long`. The host runs proot as a
/// 64-bit program (`sizeof(word_t) == sizeof(u64)`), so the C ABI uses `u64`.
pub type Word = u64;

/// The opaque `Tracee` of proot (`tracee/tracee.h`).
#[repr(C)]
pub struct Tracee {
    _private: [u8; 0],
}

/// proot's `ElfAuxVector` (`execve/auxv.h`), the same layout as
/// [`port::ElfAuxVector`].
#[repr(C)]
#[derive(Clone, Copy)]
pub struct CElfAuxVector {
    /// The `AT_*` type.
    pub r#type: Word,
    /// Its value.
    pub value: Word,
}

unsafe extern "C" {
    /// `word_t peek_reg(const Tracee *tracee, Reg, Reg)` (`tracee/reg.c`):
    /// the stack pointer is read with `STACK_POINTER`.
    fn peek_reg(tracee: *const Tracee, version: c_int, reg: c_int) -> Word;

    /// `word_t peek_word(const Tracee *tracee, word_t address)` (`tracee/mem.c`).
    fn peek_word(tracee: *const Tracee, address: Word) -> Word;

    /// `int write_data(Tracee *tracee, word_t address, const void *data, word_t size)`
    /// (`tracee/mem.c`).
    fn write_data(tracee: *mut Tracee, address: Word, data: *const u8, size: Word) -> c_int;

    /// `size_t sizeof_word(const Tracee *tracee)` (`tracee/abi.c`).
    fn sizeof_word(tracee: *const Tracee) -> usize;

    /// `pid_t tracee_pid(const Tracee *tracee)`, the `pid` field.
    fn get_tracee_pid(tracee: *const Tracee) -> std::ffi::c_int;

    /// `ssize_t process_vm_readv(pid_t, const struct iovec *, unsigned long,
    /// const struct iovec *, unsigned long, unsigned long)`.
    fn process_vm_readv(
        pid: std::ffi::c_int,
        local_iov: *const CIovec,
        liovcnt: std::ffi::c_ulong,
        remote_iov: *const CIovec,
        riovcnt: std::ffi::c_ulong,
        flags: std::ffi::c_ulong,
    ) -> isize;
}

/// `struct iovec`.
#[repr(C)]
pub struct CIovec {
    /// Base address.
    pub iov_base: *mut std::ffi::c_void,
    /// Length.
    pub iov_len: usize,
}

/// `CURRENT` (`tracee/reg.h`).
const CURRENT: c_int = 1;
/// `STACK_POINTER` (`tracee/reg.h`).
const STACK_POINTER: c_int = 0;

/// The tracee as `port::RemoteMemory` sees it: its memory through
/// `process_vm_readv(2)` and `peek_word(2)`.
struct TraceeMemory {
    tracee: *const Tracee,
    pid: std::ffi::c_int,
}

impl port::RemoteMemory for TraceeMemory {
    fn read_vm(&self, dest: &mut [u8], address: u64) -> Result<(), port::ShortRead> {
        let local = CIovec {
            iov_base: dest.as_mut_ptr().cast(),
            iov_len: dest.len(),
        };
        let remote = CIovec {
            iov_base: address as usize as *mut std::ffi::c_void,
            iov_len: dest.len(),
        };
        // SAFETY: both iovec arrays point to valid buffers of their lengths:
        // `dest` is borrowed for the call and the remote one is the tracee's
        // memory, which the kernel validates.
        let status = unsafe { process_vm_readv(self.pid, &local, 1, &remote, 1, 0) };
        if status == dest.len() as isize {
            Ok(())
        } else {
            Err(port::ShortRead)
        }
    }

    fn peek_word(&self, address: u64) -> Result<u64, i32> {
        // SAFETY: the tracee is the live one the C API was given.
        let value = unsafe { peek_word(self.tracee, address) };
        // The C checks errno after the call, without clearing it first, and
        // returns -errno; a failure here is -EFAULT.
        if value == Word::MAX && address != Word::MAX {
            return Err(-14); // -EFAULT
        }
        Ok(value)
    }

    fn sizeof_word(&self) -> usize {
        // SAFETY: the tracee is the live one the C API was given.
        unsafe { sizeof_word(self.tracee) }
    }
}

/// `word_t get_elf_aux_vectors_address(const Tracee *tracee)` (`execve/auxv.c`).
#[cfg(not(feature = "shadow"))]
// SAFETY: exported under the C name it replaces: link it instead of the original object.
#[unsafe(no_mangle)]
pub extern "C" fn get_elf_aux_vectors_address(tracee: *const Tracee) -> Word {
    aux_vectors_address(tracee)
}

/// `get_elf_aux_vectors_address` as `rust_anything_get_elf_aux_vectors_address`,
/// for shadow builds beside the original.
// SAFETY: a name no C code defines.
#[unsafe(no_mangle)]
pub extern "C" fn rust_anything_get_elf_aux_vectors_address(tracee: *const Tracee) -> Word {
    aux_vectors_address(tracee)
}

fn aux_vectors_address(tracee: *const Tracee) -> Word {
    // SAFETY: the tracee is the live one the C API was given.
    let stack_pointer = unsafe { peek_reg(tracee, CURRENT, STACK_POINTER) };
    let pid = unsafe { get_tracee_pid(tracee) };
    let memory = TraceeMemory { tracee, pid };
    // The C returns 0 on error.
    port::get_elf_aux_vectors_address(&memory, stack_pointer).unwrap_or(0)
}

/// `ElfAuxVector *fetch_elf_aux_vectors(const Tracee *tracee, word_t address)`
/// (`execve/auxv.c`).
#[cfg(not(feature = "shadow"))]
// SAFETY: exported under the C name it replaces: link it instead of the original object.
#[unsafe(no_mangle)]
pub extern "C" fn fetch_elf_aux_vectors(
    tracee: *const Tracee,
    address: Word,
) -> *mut CElfAuxVector {
    fetch(tracee, address)
}

/// `fetch_elf_aux_vectors` as `rust_anything_fetch_elf_aux_vectors`, for
/// shadow builds beside the original.
// SAFETY: a name no C code defines.
#[unsafe(no_mangle)]
pub extern "C" fn rust_anything_fetch_elf_aux_vectors(
    tracee: *const Tracee,
    address: Word,
) -> *mut CElfAuxVector {
    fetch(tracee, address)
}

fn fetch(tracee: *const Tracee, address: Word) -> *mut CElfAuxVector {
    let pid = unsafe { get_tracee_pid(tracee) };
    let memory = TraceeMemory { tracee, pid };
    let Ok(vectors) = port::fetch_elf_aux_vectors(&memory, address) else {
        return std::ptr::null_mut();
    };
    // The C allocates the vectors on the tracee's context with talloc; the
    // caller frees them. The block is length-prefixed and allocated with the
    // alignment of the vectors, so free_elf_aux_vectors() can deallocate it
    // with the same layout (a Vec<u8> block would only be aligned for u8).
    let size = 8 + vectors.len() * std::mem::size_of::<CElfAuxVector>();
    let layout =
        std::alloc::Layout::from_size_align(size, std::mem::align_of::<CElfAuxVector>()).unwrap();
    // SAFETY: the layout has a nonzero size.
    let block = unsafe { std::alloc::alloc(layout) };
    if block.is_null() {
        std::alloc::handle_alloc_error(layout);
    }
    // SAFETY: `block` is a fresh allocation of `size` bytes; the length and
    // every vector are written inside it before the caller reads them.
    unsafe {
        std::ptr::write(block as *mut u64, vectors.len() as u64);
        let mut offset = 8;
        for vector in &vectors {
            std::ptr::write_unaligned(block.add(offset) as *mut u64, vector.r#type);
            std::ptr::write_unaligned(block.add(offset + 8) as *mut u64, vector.value);
            offset += std::mem::size_of::<CElfAuxVector>();
        }
        block.add(8) as *mut CElfAuxVector
    }
}

/// `int add_elf_aux_vector(ElfAuxVector **vectors, word_t type, word_t value)`
/// (`execve/auxv.c`).
#[cfg(not(feature = "shadow"))]
// SAFETY: exported under the C name it replaces: link it instead of the original object.
#[unsafe(no_mangle)]
pub extern "C" fn add_elf_aux_vector(
    vectors: *mut *mut CElfAuxVector,
    r#type: Word,
    value: Word,
) -> c_int {
    add(vectors, r#type, value)
}

/// `add_elf_aux_vector` as `rust_anything_add_elf_aux_vector`, for shadow
/// builds beside the original.
// SAFETY: a name no C code defines.
#[unsafe(no_mangle)]
pub extern "C" fn rust_anything_add_elf_aux_vector(
    vectors: *mut *mut CElfAuxVector,
    r#type: Word,
    value: Word,
) -> c_int {
    add(vectors, r#type, value)
}

fn add(vectors: *mut *mut CElfAuxVector, r#type: Word, value: Word) -> c_int {
    // The C asserts both are non-NULL and that the last vector is the sentinel:
    // here that is checked and reported as -EINVAL instead of aborting.
    if vectors.is_null() {
        return -22; // -EINVAL
    }
    // SAFETY: `vectors` is a valid pointer, checked above.
    let pointer = unsafe { *vectors };
    if pointer.is_null() {
        return -22; // -EINVAL
    }
    // SAFETY: the caller promises `pointer` points to the length-prefixed block
    // fetch_elf_aux_vectors() returned, the sentinel last.
    let mut list = unsafe { vectors_from(pointer) };
    if list.last().map(|vector| vector.r#type) != Some(port::AT_NULL) {
        return -22; // -EINVAL
    }
    port::add_elf_aux_vector(&mut list, r#type, value);
    let size = 8 + list.len() * std::mem::size_of::<CElfAuxVector>();
    let layout = std::alloc::Layout::from_size_align(size, std::mem::align_of::<CElfAuxVector>())
        .expect("the block layout is valid");
    // Grow in place is not possible for a raw block: allocate a new one with
    // the layout free_elf_aux_vectors() deallocates with, and free the old.
    // SAFETY: the layout is non-zero sized and valid; the block is filled below.
    let new = unsafe { std::alloc::alloc(layout) };
    if new.is_null() {
        return -12; // -ENOMEM
    }
    // SAFETY: just allocated, `size` bytes, written through a byte slice.
    let block = unsafe { std::slice::from_raw_parts_mut(new, size) };
    block[..8].copy_from_slice(&(list.len() as u64).to_ne_bytes());
    let mut offset = 8;
    for vector in &list {
        block[offset..offset + 8].copy_from_slice(&vector.r#type.to_ne_bytes());
        block[offset + 8..offset + 16].copy_from_slice(&vector.value.to_ne_bytes());
        offset += std::mem::size_of::<CElfAuxVector>();
    }
    // SAFETY: `pointer` is the block being replaced; it is freed once.
    unsafe {
        free_elf_aux_vectors(pointer);
        *vectors = new.add(8) as *mut CElfAuxVector;
    }
    0
}

/// `int push_elf_aux_vectors(Tracee *tracee, ElfAuxVector *vectors, word_t
/// address)` (`execve/auxv.c`).
#[cfg(not(feature = "shadow"))]
// SAFETY: exported under the C name it replaces: link it instead of the original object.
#[unsafe(no_mangle)]
pub extern "C" fn push_elf_aux_vectors(
    tracee: *mut Tracee,
    vectors: *mut CElfAuxVector,
    address: Word,
) -> c_int {
    push(tracee, vectors, address)
}

/// `push_elf_aux_vectors` as `rust_anything_push_elf_aux_vectors`, for shadow
/// builds beside the original.
// SAFETY: a name no C code defines.
#[unsafe(no_mangle)]
pub extern "C" fn rust_anything_push_elf_aux_vectors(
    tracee: *mut Tracee,
    vectors: *mut CElfAuxVector,
    address: Word,
) -> c_int {
    push(tracee, vectors, address)
}

fn push(tracee: *mut Tracee, vectors: *mut CElfAuxVector, address: Word) -> c_int {
    if vectors.is_null() {
        return -22; // -EINVAL
    }
    // SAFETY: the caller promises the length-prefixed block, sentinel last.
    let list = unsafe { vectors_from(vectors) };
    // SAFETY: the tracee is the live one the C API was given.
    let word_size = unsafe { sizeof_word(tracee) };
    let Ok(data) = port::push_elf_aux_vectors(&list, word_size) else {
        return -12; // -ENOMEM
    };
    // SAFETY: `data` is a valid buffer of its length; the tracee is live.
    unsafe { write_data(tracee, address, data.as_ptr(), data.len() as Word) }
}

/// A heap block as fetch_elf_aux_vectors() makes it: the length, then the
/// vectors.
struct BlockPointer(*mut u8);

impl BlockPointer {
    fn from_vectors(pointer: *mut CElfAuxVector) -> Self {
        // SAFETY: the vectors start 8 bytes into the block.
        BlockPointer(unsafe { (pointer as *mut u8).sub(8) })
    }
}

/// The vectors of a length-prefixed block.
///
/// # Safety
/// `pointer` must come from `fetch_elf_aux_vectors` (or be its prefix).
unsafe fn vectors_from(pointer: *mut CElfAuxVector) -> Vec<ElfAuxVector> {
    let block = BlockPointer::from_vectors(pointer).0;
    // SAFETY: the block starts with its length as a u64.
    let length = unsafe { std::ptr::read_unaligned(block as *const u64) } as usize;
    // SAFETY: the block holds `length` vectors after the length.
    let vectors = unsafe { std::slice::from_raw_parts(pointer, length) };
    vectors
        .iter()
        .map(|vector| ElfAuxVector {
            r#type: vector.r#type,
            value: vector.value,
        })
        .collect()
}

/// Frees the vectors `fetch_elf_aux_vectors()` returned; the C frees them with
/// talloc.
///
/// # Safety
/// `pointer` must come from `fetch_elf_aux_vectors` and be freed once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn free_elf_aux_vectors(pointer: *mut CElfAuxVector) {
    if pointer.is_null() {
        return;
    }
    let BlockPointer(block) = BlockPointer::from_vectors(pointer);
    // SAFETY: the caller promises a block from fetch_elf_aux_vectors.
    let length = unsafe { std::ptr::read_unaligned(block as *const u64) } as usize;
    let layout =
        std::alloc::Layout::from_size_align(8 + length * std::mem::size_of::<CElfAuxVector>(), 8)
            .unwrap();
    // SAFETY: the block was allocated with this layout by fetch().
    unsafe { std::alloc::dealloc(block, layout) };
}
