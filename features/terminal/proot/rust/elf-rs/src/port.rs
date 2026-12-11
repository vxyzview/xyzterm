//! The Rust port of `execve/elf.c`: safe Rust; `lib.rs` exports each function under its C name.
//!
//! C has no error channel: return what the C code returns, and never panic (a panic aborts
//! at the C boundary).

#![forbid(unsafe_code)]

use crate::elf;
use std::io::{Read, Seek, SeekFrom};

/// Port of `int open_elf(const char *t_path, ElfHeader *elf_header)`
/// (`execve/elf.c:45`): the file descriptor of the ELF file `path`, its header
/// decoded into `elf_header`, or `-errno`.
///
/// `-ENOEXEC` where the file is not an ELF file of a known class, as the C
/// checks after reading `sizeof(ElfHeader)` bytes.
pub fn open_elf(path: &[u8], elf_header: &mut elf::ElfHeader) -> Result<std::fs::File, i32> {
    use std::os::unix::ffi::OsStrExt;

    let mut file = std::fs::File::open(std::ffi::OsStr::from_bytes(path))
        .map_err(|error| -error.raw_os_error().unwrap_or(5))?;

    let mut buffer = [0u8; elf::ELF_HEADER64_SIZE];
    let status = match file.read(&mut buffer) {
        Ok(status) => status,
        Err(error) => return Err(-error.raw_os_error().unwrap_or(5)),
    };
    *elf_header = elf::ElfHeader::decode(&buffer);

    // Check if it is an ELF file.
    if status < elf::ELF_HEADER64_SIZE
        || elf_header.e_ident[0] != 0x7f
        || elf_header.e_ident[1] != b'E'
        || elf_header.e_ident[2] != b'L'
        || elf_header.e_ident[3] != b'F'
    {
        return Err(-8); // -ENOEXEC
    }
    // Check if it is a known class (32-bit or 64-bit).
    if !elf_header.is_class32() && !elf_header.is_class64() {
        return Err(-8); // -ENOEXEC
    }

    Ok(file)
}

/// Port of `int iterate_program_headers(const Tracee *tracee, int fd, const
/// ElfHeader *elf_header, program_headers_iterator_t callback, void *data)`
/// (`execve/elf.c:97`): calls `callback` on each program header of the file
/// `file`, and returns the first non-zero answer, `-ENOTSUP` for a file whose
/// headers cannot be read whole, or 0.
///
/// The C reads the headers by batches through `fd`; here the file is seeked
/// the same way, one batch of up to 16 headers at a time.
pub fn iterate_program_headers<F>(
    file: &mut std::fs::File,
    elf_header: &elf::ElfHeader,
    mut callback: F,
) -> Result<i32, i32>
where
    F: FnMut(&elf::ElfHeader, &elf::ProgramHeader) -> i32,
{
    // Most ELF files have far fewer program headers.
    let mut buffer = [0u8; 16 * elf::PROGRAM_HEADER64_SIZE];

    let elf_phnum = elf_header.e_phnum;
    let elf_phentsize = elf_header.e_phentsize;
    let elf_phoff = elf_header.e_phoff;

    // Some sanity checks regarding the current support of the ELF
    // specification in PRoot.
    // The C checks `>= 0xffff`, which for a 16-bit field is only 0xffff.
    if elf_phnum == 0xffff {
        return Err(-95); // -ENOTSUP
    }
    if usize::from(elf_phentsize) != elf_header.program_header_size() {
        return Err(-95); // -ENOTSUP
    }
    let phentsize = usize::from(elf_phentsize);
    if phentsize == 0 {
        return Err(-95);
    }

    let mut i: usize = 0;
    while i < usize::from(elf_phnum) {
        let mut nb_wanted = usize::from(elf_phnum) - i;
        if nb_wanted > buffer.len() / phentsize {
            nb_wanted = buffer.len() / phentsize;
        }

        file.seek(SeekFrom::Start(elf_phoff + (i as u64) * (phentsize as u64)))
            .map_err(|error| -error.raw_os_error().unwrap_or(5))?;
        let mut read = 0;
        while read < nb_wanted * phentsize {
            match file.read(&mut buffer[read..nb_wanted * phentsize]) {
                Ok(0) => break,
                Ok(count) => read += count,
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
                Err(error) => return Err(-error.raw_os_error().unwrap_or(5)),
            }
        }

        // Only complete headers can be used, the file is truncated
        // otherwise.
        let nb_read = read / phentsize;
        let mut j = 0;
        while j < nb_read {
            let program_header =
                elf::ProgramHeader::decode(elf_header, &buffer[j * phentsize..(j + 1) * phentsize]);
            let status = callback(elf_header, &program_header);
            if status != 0 {
                return Ok(status);
            }
            i += 1;
            j += 1;
        }

        if nb_read < nb_wanted {
            return Err(-95); // -ENOTSUP
        }
    }

    Ok(0)
}

/// Port of `bool is_host_elf(const Tracee *tracee, const char *host_path)`
/// (`execve/elf.c:169`): whether `path` is an ELF file for the host
/// architecture.
///
/// The C answers false unless a QEMU or the `PROOT_FORCE_FOREIGN_BINARY`
/// environment variable is in play; here `qemu` says whether one is (the
/// tracee's, or a set variable).
pub fn is_host_elf(qemu: bool, path: &[u8], host_elf_machine: &[u32]) -> bool {
    let force_foreign = std::env::var_os("PROOT_FORCE_FOREIGN_BINARY").is_some();
    if force_foreign || !qemu {
        return false;
    }

    let mut elf_header = elf::ElfHeader::default();
    // The C only reads the header here: the file is closed on drop.
    if open_elf(path, &mut elf_header).is_err() {
        return false;
    }

    host_elf_machine.contains(&u32::from(elf_header.e_machine))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_elf_needs_qemu_and_a_known_machine() {
        // Without qemu it is never a host ELF (whatever the file).
        assert!(!is_host_elf(false, b"/bin/sh", &[62]));
        assert!(!is_host_elf(true, b"/nonexistent-elf-xyz", &[62]));
    }

    #[test]
    fn a_position_independent_header_is_recognized() {
        let mut bytes = vec![0u8; elf::ELF_HEADER64_SIZE];
        bytes[4] = elf::ELFCLASS64;
        bytes[16..18].copy_from_slice(&elf::ET_DYN.to_le_bytes());
        let header = elf::ElfHeader::decode(&bytes);
        assert!(header.is_position_independent());
        assert_eq!(header.program_header_size(), elf::PROGRAM_HEADER64_SIZE);
    }
}
