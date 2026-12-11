//! C ABI for `execve/elf.c`: drop-in replacements with the original names and signatures.
//! All of the crate's `unsafe` code lives in this file.

pub mod elf;
pub mod port;

use std::ffi::c_char;

/// The C `ElfHeader` union: `max(sizeof(ElfHeader32), sizeof(ElfHeader64))`
/// bytes, aligned like either.
#[repr(C, align(8))]
pub struct CElfHeader(pub [u8; elf::ELF_HEADER64_SIZE]);

/// The C `ProgramHeader` union.
#[repr(C, align(8))]
pub struct CProgramHeader(pub [u8; elf::PROGRAM_HEADER64_SIZE]);

mod __rust_anything_c_abi {
    use std::ffi::{CStr, c_char};

    /// A `const char *` argument as bytes; `None` for `NULL`.
    pub(super) fn c_str<'a>(ptr: *const c_char) -> Option<&'a [u8]> {
        if ptr.is_null() {
            return None;
        }

        // SAFETY: the C API takes NUL-terminated strings that stay valid for the call;
        // NULL is handled above.
        Some(unsafe { CStr::from_ptr(ptr) }.to_bytes())
    }
}

/// `int open_elf(const char *t_path, ElfHeader *elf_header)` (`execve/elf.c:45`).
#[allow(clippy::not_unsafe_ptr_arg_deref)] // the C signature is not unsafe either
#[cfg(not(feature = "shadow"))]
// SAFETY: exported under the C name it replaces: link it instead of the original object.
#[unsafe(no_mangle)]
pub extern "C" fn open_elf(t_path: *const c_char, elf_header: *mut CElfHeader) -> std::ffi::c_int {
    if elf_header.is_null() {
        return -14; // -EFAULT
    }
    let path = crate::__rust_anything_c_abi::c_str(t_path).unwrap_or(b"");
    let mut header = elf::ElfHeader::default();
    match port::open_elf(path, &mut header) {
        Ok(file) => {
            // SAFETY: the caller passes a writable ElfHeader, checked above.
            unsafe { (*elf_header).0 = encode_header(&header) };
            use std::os::fd::IntoRawFd;
            file.into_raw_fd()
        }
        Err(status) => status,
    }
}

/// `open_elf` as `rust_anything_open_elf`, for shadow builds beside the original.
#[allow(clippy::not_unsafe_ptr_arg_deref)] // the C signature is not unsafe either
// SAFETY: a name no C code defines.
#[unsafe(no_mangle)]
pub extern "C" fn rust_anything_open_elf(
    t_path: *const c_char,
    elf_header: *mut CElfHeader,
) -> std::ffi::c_int {
    if elf_header.is_null() {
        return -14; // -EFAULT
    }
    let path = crate::__rust_anything_c_abi::c_str(t_path).unwrap_or(b"");
    let mut header = elf::ElfHeader::default();
    match port::open_elf(path, &mut header) {
        Ok(file) => {
            // SAFETY: the caller passes a writable ElfHeader, checked above.
            unsafe { (*elf_header).0 = encode_header(&header) };
            use std::os::fd::IntoRawFd;
            file.into_raw_fd()
        }
        Err(status) => status,
    }
}

fn encode_header(header: &elf::ElfHeader) -> [u8; elf::ELF_HEADER64_SIZE] {
    let mut bytes = [0u8; elf::ELF_HEADER64_SIZE];
    bytes[..elf::EI_NIDENT].copy_from_slice(&header.e_ident);
    bytes[16..18].copy_from_slice(&header.e_type.to_le_bytes());
    bytes[18..20].copy_from_slice(&header.e_machine.to_le_bytes());
    bytes[20..24].copy_from_slice(&header.e_version.to_le_bytes());
    if header.is_class64() {
        bytes[24..32].copy_from_slice(&header.e_entry.to_le_bytes());
        bytes[32..40].copy_from_slice(&header.e_phoff.to_le_bytes());
        bytes[40..48].copy_from_slice(&header.e_shoff.to_le_bytes());
        bytes[48..52].copy_from_slice(&header.e_flags.to_le_bytes());
        bytes[52..54].copy_from_slice(&header.e_ehsize.to_le_bytes());
        bytes[54..56].copy_from_slice(&header.e_phentsize.to_le_bytes());
        bytes[56..58].copy_from_slice(&header.e_phnum.to_le_bytes());
        bytes[58..60].copy_from_slice(&header.e_shentsize.to_le_bytes());
        bytes[60..62].copy_from_slice(&header.e_shnum.to_le_bytes());
        bytes[62..64].copy_from_slice(&header.e_shstrndx.to_le_bytes());
    } else {
        bytes[24..28].copy_from_slice(&(header.e_entry as u32).to_le_bytes());
        bytes[28..32].copy_from_slice(&(header.e_phoff as u32).to_le_bytes());
        bytes[32..36].copy_from_slice(&(header.e_shoff as u32).to_le_bytes());
        bytes[36..40].copy_from_slice(&header.e_flags.to_le_bytes());
        bytes[40..42].copy_from_slice(&header.e_ehsize.to_le_bytes());
        bytes[42..44].copy_from_slice(&header.e_phentsize.to_le_bytes());
        bytes[44..46].copy_from_slice(&header.e_phnum.to_le_bytes());
        bytes[46..48].copy_from_slice(&header.e_shentsize.to_le_bytes());
        bytes[48..50].copy_from_slice(&header.e_shnum.to_le_bytes());
        bytes[50..52].copy_from_slice(&header.e_shstrndx.to_le_bytes());
    }
    bytes
}
