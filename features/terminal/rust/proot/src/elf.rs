//! Port of `execve/elf.c` and `execve/elf.h`: the minimal ELF reader used to
//! check architectures and to collect program headers.

#![allow(non_upper_case_globals)]

use std::os::raw::{c_int, c_void};

use crate::compat::errno_location;
use crate::note::{self, INTERNAL, WARNING};
use crate::tracee::Tracee;

pub const EI_NIDENT: usize = 16;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct ElfHeader32 {
    pub e_ident: [u8; EI_NIDENT],
    pub e_type: u16,
    pub e_machine: u16,
    pub e_version: u32,
    pub e_entry: u32,
    pub e_phoff: u32,
    pub e_shoff: u32,
    pub e_flags: u32,
    pub e_ehsize: u16,
    pub e_phentsize: u16,
    pub e_phnum: u16,
    pub e_shentsize: u16,
    pub e_shnum: u16,
    pub e_shstrndx: u16,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct ElfHeader64 {
    pub e_ident: [u8; EI_NIDENT],
    pub e_type: u16,
    pub e_machine: u16,
    pub e_version: u32,
    pub e_entry: u64,
    pub e_phoff: u64,
    pub e_shoff: u64,
    pub e_flags: u32,
    pub e_ehsize: u16,
    pub e_phentsize: u16,
    pub e_phnum: u16,
    pub e_shentsize: u16,
    pub e_shnum: u16,
    pub e_shstrndx: u16,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub union ElfHeader {
    pub class32: ElfHeader32,
    pub class64: ElfHeader64,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct ProgramHeader32 {
    pub p_type: u32,
    pub p_offset: u32,
    pub p_vaddr: u32,
    pub p_paddr: u32,
    pub p_filesz: u32,
    pub p_memsz: u32,
    pub p_flags: u32,
    pub p_align: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct ProgramHeader64 {
    pub p_type: u32,
    pub p_flags: u32,
    pub p_offset: u64,
    pub p_vaddr: u64,
    pub p_paddr: u64,
    pub p_filesz: u64,
    pub p_memsz: u64,
    pub p_align: u64,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub union ProgramHeader {
    pub class32: ProgramHeader32,
    pub class64: ProgramHeader64,
}

pub const ET_REL: u32 = 1;
pub const ET_EXEC: u32 = 2;
pub const ET_DYN: u32 = 3;
pub const ET_CORE: u32 = 4;

pub const PF_X: u32 = 1;
pub const PF_W: u32 = 2;
pub const PF_R: u32 = 4;

pub const PT_LOAD: u32 = 1;
pub const PT_DYNAMIC: u32 = 2;
pub const PT_INTERP: u32 = 3;
pub const PT_GNU_STACK: u32 = 0x6474_e551;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct DynamicEntry32 {
    pub d_tag: i32,
    pub d_val: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct DynamicEntry64 {
    pub d_tag: i64,
    pub d_val: u64,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub union DynamicEntry {
    pub class32: DynamicEntry32,
    pub class64: DynamicEntry64,
}

pub const DT_STRTAB: i32 = 5;
pub const DT_RPATH: i32 = 15;
pub const DT_RUNPATH: i32 = 29;

/// `ELF_IDENT(header, index)`.
pub fn elf_ident(header: &ElfHeader, index: usize) -> u8 {
    unsafe { header.class32.e_ident[index] }
}

pub fn elf_class(header: &ElfHeader) -> u8 {
    elf_ident(header, 4)
}

pub fn is_class32(header: &ElfHeader) -> bool {
    elf_class(header) == 1
}

pub fn is_class64(header: &ElfHeader) -> bool {
    elf_class(header) == 2
}

/// `ELF_FIELD(header, type)`.
pub fn elf_type(header: &ElfHeader) -> u32 {
    unsafe {
        if is_class64(header) {
            header.class64.e_type as u32
        } else {
            header.class32.e_type as u32
        }
    }
}

/// `ELF_FIELD(header, machine)`.
pub fn elf_machine(header: &ElfHeader) -> u16 {
    unsafe {
        if is_class64(header) {
            header.class64.e_machine
        } else {
            header.class32.e_machine
        }
    }
}

/// `ELF_FIELD(header, phoff)`.
pub fn elf_phoff(header: &ElfHeader) -> u64 {
    unsafe {
        if is_class64(header) {
            header.class64.e_phoff
        } else {
            header.class32.e_phoff as u64
        }
    }
}

/// `ELF_FIELD(header, phnum)`.
pub fn elf_phnum(header: &ElfHeader) -> u16 {
    unsafe {
        if is_class64(header) {
            header.class64.e_phnum
        } else {
            header.class32.e_phnum
        }
    }
}

/// `ELF_FIELD(header, phentsize)`.
pub fn elf_phentsize(header: &ElfHeader) -> u16 {
    unsafe {
        if is_class64(header) {
            header.class64.e_phentsize
        } else {
            header.class32.e_phentsize
        }
    }
}

/// `PROGRAM_FIELD(ehdr, phdr, type)`.
pub fn program_type(header: &ElfHeader, program: &ProgramHeader) -> u32 {
    unsafe {
        if is_class64(header) {
            program.class64.p_type
        } else {
            program.class32.p_type
        }
    }
}

/// `PROGRAM_FIELD(ehdr, phdr, flags)`.
pub fn program_flags(header: &ElfHeader, program: &ProgramHeader) -> u32 {
    unsafe {
        if is_class64(header) {
            program.class64.p_flags
        } else {
            program.class32.p_flags
        }
    }
}

/// `PROGRAM_FIELD(ehdr, phdr, offset)`.
pub fn program_offset(header: &ElfHeader, program: &ProgramHeader) -> u64 {
    unsafe {
        if is_class64(header) {
            program.class64.p_offset
        } else {
            program.class32.p_offset as u64
        }
    }
}

/// `PROGRAM_FIELD(ehdr, phdr, vaddr)`.
pub fn program_vaddr(header: &ElfHeader, program: &ProgramHeader) -> u64 {
    unsafe {
        if is_class64(header) {
            program.class64.p_vaddr
        } else {
            program.class32.p_vaddr as u64
        }
    }
}

/// `PROGRAM_FIELD(ehdr, phdr, filesz)`.
pub fn program_filesz(header: &ElfHeader, program: &ProgramHeader) -> u64 {
    unsafe {
        if is_class64(header) {
            program.class64.p_filesz
        } else {
            program.class32.p_filesz as u64
        }
    }
}

/// `PROGRAM_FIELD(ehdr, phdr, memsz)`.
pub fn program_memsz(header: &ElfHeader, program: &ProgramHeader) -> u64 {
    unsafe {
        if is_class64(header) {
            program.class64.p_memsz
        } else {
            program.class32.p_memsz as u64
        }
    }
}

/// `DYNAMIC_FIELD(ehdr, dynent, tag)`.
pub fn dynamic_tag(header: &ElfHeader, entry: &DynamicEntry) -> i32 {
    unsafe {
        if is_class64(header) {
            entry.class64.d_tag as i32
        } else {
            entry.class32.d_tag
        }
    }
}

/// `DYNAMIC_FIELD(ehdr, dynent, val)`.
pub fn dynamic_val(header: &ElfHeader, entry: &DynamicEntry) -> u64 {
    unsafe {
        if is_class64(header) {
            entry.class64.d_val
        } else {
            entry.class32.d_val as u64
        }
    }
}

fn known_phentsize(header: &ElfHeader, size: usize) -> bool {
    (is_class32(header) && size == std::mem::size_of::<ProgramHeader32>())
        || (is_class64(header) && size == std::mem::size_of::<ProgramHeader64>())
}

fn errno() -> c_int {
    unsafe { *errno_location() }
}

/// Open the ELF file `t_path` and extract its header into `elf_header`.
/// Returns `-errno` on error, otherwise the file descriptor.
pub fn open_elf(t_path: &[u8]) -> Result<(c_int, ElfHeader), c_int> {
    let Ok(path) = std::ffi::CString::new(t_path) else {
        return Err(-libc::EINVAL);
    };

    let fd = unsafe { libc::open(path.as_ptr(), libc::O_RDONLY) };
    if fd < 0 {
        return Err(-errno());
    }

    let mut elf_header = ElfHeader {
        class64: ElfHeader64 {
            e_ident: [0; EI_NIDENT],
            e_type: 0,
            e_machine: 0,
            e_version: 0,
            e_entry: 0,
            e_phoff: 0,
            e_shoff: 0,
            e_flags: 0,
            e_ehsize: 0,
            e_phentsize: 0,
            e_phnum: 0,
            e_shentsize: 0,
            e_shnum: 0,
            e_shstrndx: 0,
        },
    };

    let header_size = std::mem::size_of::<ElfHeader>();
    let status = unsafe {
        libc::read(
            fd,
            &mut elf_header as *mut ElfHeader as *mut c_void,
            header_size,
        )
    };

    if status < 0 {
        let status = -errno();
        unsafe { libc::close(fd) };
        return Err(status);
    }

    if status as usize != header_size
        || elf_ident(&elf_header, 0) != 0x7f
        || elf_ident(&elf_header, 1) != b'E'
        || elf_ident(&elf_header, 2) != b'L'
        || elf_ident(&elf_header, 3) != b'F'
        || (!is_class32(&elf_header) && !is_class64(&elf_header))
    {
        unsafe { libc::close(fd) };
        return Err(-libc::ENOEXEC);
    }

    Ok((fd, elf_header))
}

/// Call `callback` for each program header of the ELF file `fd`. Returns
/// `-errno` on error, the first non-zero callback value, or 0.
pub fn iterate_program_headers(
    tracee: Option<&Tracee>,
    fd: c_int,
    elf_header: &ElfHeader,
    callback: &mut dyn FnMut(&ElfHeader, &ProgramHeader) -> c_int,
) -> c_int {
    // Most ELF files have far fewer program headers.
    let elf_phnum = elf_phnum(elf_header);
    let elf_phentsize = elf_phentsize(elf_header) as usize;
    let elf_phoff = elf_phoff(elf_header);

    if elf_phnum >= 0xffff {
        note::note(
            tracee,
            WARNING,
            INTERNAL,
            &format!("{}: big PH tables are not yet supported.", fd),
        );
        return -libc::ENOTSUP;
    }

    if !known_phentsize(elf_header, elf_phentsize) {
        note::note(
            tracee,
            WARNING,
            INTERNAL,
            &format!("{}: unsupported size of program header.", fd),
        );
        return -libc::ENOTSUP;
    }

    let mut buffer = [0u8; 16 * std::mem::size_of::<ProgramHeader>()];
    let max_headers = buffer.len() / elf_phentsize;

    let mut i: usize = 0;
    while i < elf_phnum as usize {
        let mut nb_wanted = elf_phnum as usize - i;
        if nb_wanted > max_headers {
            nb_wanted = max_headers;
        }

        let size = unsafe {
            libc::pread(
                fd,
                buffer.as_mut_ptr() as *mut c_void,
                nb_wanted * elf_phentsize,
                (elf_phoff + (i as u64) * elf_phentsize as u64) as libc::off_t,
            )
        };
        if size < 0 {
            return -errno();
        }

        // Only complete headers can be used, the file is truncated otherwise.
        let nb_read = size as usize / elf_phentsize;

        for j in 0..nb_read {
            let mut program_header = ProgramHeader {
                class64: ProgramHeader64 {
                    p_type: 0,
                    p_flags: 0,
                    p_offset: 0,
                    p_vaddr: 0,
                    p_paddr: 0,
                    p_filesz: 0,
                    p_memsz: 0,
                    p_align: 0,
                },
            };
            unsafe {
                std::ptr::copy_nonoverlapping(
                    buffer.as_ptr().add(j * elf_phentsize),
                    &mut program_header as *mut ProgramHeader as *mut u8,
                    elf_phentsize,
                );
            }

            let status = callback(elf_header, &program_header);
            if status != 0 {
                return status;
            }
            i += 1;
        }

        if nb_read < nb_wanted {
            return -libc::ENOTSUP;
        }
    }

    0
}

#[cfg(target_arch = "x86_64")]
const HOST_ELF_MACHINE: [u16; 4] = [62, 3, 6, 0];
#[cfg(target_arch = "arm")]
const HOST_ELF_MACHINE: [u16; 2] = [40, 0];
#[cfg(target_arch = "aarch64")]
const HOST_ELF_MACHINE: [u16; 2] = [183, 0];
#[cfg(target_arch = "x86")]
const HOST_ELF_MACHINE: [u16; 3] = [3, 6, 0];

/// Check if `host_path` is an ELF file for the host architecture.
pub fn is_host_elf(tracee: &Tracee, host_path: &[u8]) -> bool {
    static mut FORCE_FOREIGN: i32 = -1;

    let force_foreign = unsafe {
        if FORCE_FOREIGN < 0 {
            FORCE_FOREIGN = std::env::var_os("PROOT_FORCE_FOREIGN_BINARY").is_some() as i32;
        }
        FORCE_FOREIGN
    };

    if force_foreign > 0 || tracee.qemu.is_null() {
        return false;
    }

    let Ok((fd, elf_header)) = open_elf(host_path) else {
        return false;
    };
    unsafe { libc::close(fd) };

    let elf_machine = elf_machine(&elf_header);
    for machine in HOST_ELF_MACHINE {
        if machine == 0 {
            break;
        }
        if machine == elf_machine {
            note::verbose(
                tracee,
                1,
                &format!(
                    "'{}' is a host ELF",
                    String::from_utf8_lossy(host_path)
                ),
            );
            return true;
        }
    }

    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_match_the_c_layout() {
        assert_eq!(std::mem::size_of::<ElfHeader32>(), 52);
        assert_eq!(std::mem::size_of::<ElfHeader64>(), 64);
        assert_eq!(std::mem::size_of::<ProgramHeader32>(), 32);
        assert_eq!(std::mem::size_of::<ProgramHeader64>(), 56);
        assert_eq!(std::mem::size_of::<ElfHeader>(), 64);
        assert_eq!(std::mem::size_of::<ProgramHeader>(), 56);
    }
}
