//! The C entry points of `tracee/mem.c`, exported under their C names, plus
//! the safe Rust port in [`port`].
//!
//! The C reads and writes the memory of a `Tracee` through ptrace(2) and
//! process_vm_readv(2)/process_vm_writev(2); here the tracee's address space is
//! the [`RemoteMemory`] trait of [`port`], so the logic stays safe and tested.
//!
//! `alloc_mem()` needs the tracee's stack pointer and `clear_mem()` its memory,
//! so those two are exported with the values they use instead of the `Tracee`
//! pointer: see [`alloc_mem`] and [`clear_mem`] for the shape.

#![forbid(unsafe_code)]

pub mod port;

pub use port::{
    alloc_mem, clear_mem, load_word, peek_word, poke_word, read_data, read_path, read_string,
    store_word, untag_pointer, write_data, writev_data, RemoteMemory, ShortRead,
};
