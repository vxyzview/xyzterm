//! The Rust port of `execve/elf.c`: safe Rust; `lib.rs` exports each function under its C name.
//!
//! C has no error channel: return what the C code returns, and never panic (a panic aborts
//! at the C boundary).

#![forbid(unsafe_code)]

use crate::elf;
use crate::elf::ProgramHeader;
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

/// What `find_program_header()` looks for.
pub struct FindProgramHeaderData {
    /// `data->type`.
    pub r#type: u32,
    /// `data->address`, or `u64::MAX` for any.
    pub address: u64,
    /// The header found, as `data->program_header` points to it.
    pub program_header: Option<ProgramHeader>,
    /// How many headers were looked at, for tests.
    pub examined: usize,
}

/// Port of `static int find_program_header(const ElfHeader *elf_header,
/// const ProgramHeader *program_header, void *data_)` (`execve/ldso.c:245`):
/// the `iterate_program_headers()` callback that keeps the first program
/// header of `data.type`, and of those that contains `data.address` when it
/// is not `u64::MAX`.  Returns 1 when found (stopping the iteration), 0
/// otherwise; `data.program_header` holds the found header.
pub fn find_program_header(
    data: &mut FindProgramHeaderData,
    program_header: &ProgramHeader,
) -> i32 {
    data.examined += 1;
    if program_header.p_type == data.r#type {
        data.program_header = Some(*program_header);

        if data.address == u64::MAX {
            return 1;
        }

        let start = program_header.p_vaddr;
        let end = start.wrapping_add(program_header.p_memsz);

        if start < end && data.address >= start && data.address <= end {
            return 1;
        }
    }

    0
}

/// Port of `static int add_xpaths(const Tracee *tracee, int fd, uint64_t
/// offset, char **xpaths)` (`execve/ldso.c:276`): read the `:`-separated
/// list of paths at `offset` in `file` and concatenate it to `xpaths` (with
/// a `:` separator).  Returns `-errno` on error, 0 otherwise.
pub fn add_xpaths(
    file: &mut std::fs::File,
    offset: u64,
    xpaths: &mut Option<Vec<u8>>,
) -> Result<(), i32> {
    file.seek(SeekFrom::Start(offset))
        .map_err(|error| -error.raw_os_error().unwrap_or(5))?;

    // Read the complete list of paths.
    let mut paths = Vec::new();
    let mut length = 0;
    loop {
        let size = length + 1024;
        let mut chunk = vec![0u8; 1024];
        let status = match file.read(&mut chunk) {
            Ok(status) => status,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            // The C returns the raw -errno of read.
            Err(error) => return Err(-error.raw_os_error().unwrap_or(5)),
        };
        paths.extend_from_slice(&chunk[..status]);

        // strnlen(paths + length, 1024): the paths stop at the first NUL.
        length += chunk[..status]
            .iter()
            .position(|&byte| byte == 0)
            .unwrap_or(status);
        if length != size {
            break;
        }
    }
    paths.truncate(length);

    // Concatenate this list of paths to xpaths.
    match xpaths {
        None => *xpaths = Some(paths),
        Some(existing) => {
            existing.push(b':');
            existing.extend_from_slice(&paths);
        }
    }

    // I don't know if DT_R*PATH entries are unique.  In doubt I support
    // multiple entries.
    Ok(())
}

/// The offsets and sizes of the pieces of an ELF file that
/// `read_ldso_rpaths()` reads, as `iterate_program_headers()` gets them.
fn program_field(header: &ProgramHeader, field: ProgramField) -> u64 {
    match field {
        ProgramField::Offset => header.p_offset,
        ProgramField::Vaddr => header.p_vaddr,
        ProgramField::Filesz => header.p_filesz,
    }
}

#[derive(Clone, Copy)]
enum ProgramField {
    Offset,
    Vaddr,
    Filesz,
}

/// Port of `static int read_ldso_rpaths(const Tracee* tracee, int fd, const
/// ElfHeader *elf_header, char **rpaths, char **runpaths)`
/// (`execve/ldso.c:339`): put the RPATH and RUNPATH dynamic entries from
/// `file` into `rpaths` and `runpaths` respectively.  Returns `-errno` on
/// error, 0 otherwise.
pub fn read_ldso_rpaths(
    file: &mut std::fs::File,
    elf_header: &elf::ElfHeader,
    rpaths: &mut Option<Vec<u8>>,
    runpaths: &mut Option<Vec<u8>>,
    mut iterate: impl FnMut(
        &elf::ElfHeader,
        &mut dyn FnMut(&elf::ElfHeader, &ProgramHeader) -> i32,
    ) -> Result<i32, i32>,
) -> Result<(), i32> {
    const PT_DYNAMIC: u32 = 2;
    const PT_LOAD: u32 = 1;
    const DT_STRTAB: i64 = 5;
    const DT_RPATH: i64 = 15;
    const DT_RUNPATH: i64 = 29;

    let mut strtab_address = u64::MAX;

    let mut data = FindProgramHeaderData {
        r#type: PT_DYNAMIC,
        address: u64::MAX,
        program_header: None,
        examined: 0,
    };
    let status = iterate(elf_header, &mut |_, program_header| {
        find_program_header(&mut data, program_header)
    })?;
    if status <= 0 {
        return Ok(());
    }
    let dynamic_segment = data.program_header.unwrap_or_default();

    let offsetof_dynamic_segment = program_field(&dynamic_segment, ProgramField::Offset);
    let sizeof_dynamic_segment = program_field(&dynamic_segment, ProgramField::Filesz);
    let sizeof_dynamic_entry = if elf_header.is_class32() { 8 } else { 16 };

    if !sizeof_dynamic_segment.is_multiple_of(sizeof_dynamic_entry) {
        return Err(-8); // -ENOEXEC
    }

    let entries = sizeof_dynamic_segment / sizeof_dynamic_entry;
    let read_entry = |file: &mut std::fs::File, i: u64| -> Result<elf::DynamicEntry, i32> {
        file.seek(SeekFrom::Start(
            offsetof_dynamic_segment + i * sizeof_dynamic_entry,
        ))
        .map_err(|error| -error.raw_os_error().unwrap_or(5))?;
        let mut bytes = [0u8; 16];
        let wanted = sizeof_dynamic_entry as usize;
        file.read_exact(&mut bytes[..wanted])
            .map_err(|error| -error.raw_os_error().unwrap_or(5))?;
        Ok(elf::DynamicEntry::decode(elf_header, &bytes[..wanted]))
    };

    // Get the address of the *first* string table.  The ELF
    // specification doesn't mention if it may have several string
    // table references.
    for i in 0..entries {
        let entry = read_entry(file, i)?;
        if entry.d_tag == DT_STRTAB {
            strtab_address = entry.d_val;
            break;
        }
    }

    if strtab_address == u64::MAX {
        return Ok(());
    }

    data = FindProgramHeaderData {
        r#type: PT_LOAD,
        address: strtab_address,
        program_header: None,
        examined: 0,
    };
    let status = iterate(elf_header, &mut |_, program_header| {
        find_program_header(&mut data, program_header)
    })?;
    if status < 0 {
        return Err(status);
    }
    let strtab_segment = data.program_header.unwrap_or_default();

    let strtab_offset = program_field(&strtab_segment, ProgramField::Offset).wrapping_add(
        strtab_address.wrapping_sub(program_field(&strtab_segment, ProgramField::Vaddr)),
    );

    for i in 0..entries {
        let entry = read_entry(file, i)?;
        if entry.d_tag != DT_RPATH {
            continue;
        }
        let value = entry.d_val;
        if (strtab_offset as i64) < 0 || strtab_offset > u64::MAX - value {
            return Err(-8); // -ENOEXEC
        }
        add_xpaths(file, strtab_offset + value, rpaths)?;
    }

    for i in 0..entries {
        let entry = read_entry(file, i)?;
        if entry.d_tag != DT_RUNPATH {
            continue;
        }
        let value = entry.d_val;
        if (strtab_offset as i64) < 0 || strtab_offset > u64::MAX - value {
            return Err(-8); // -ENOEXEC
        }
        add_xpaths(file, strtab_offset + value, runpaths)?;
    }

    Ok(())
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

    #[test]
    fn a_program_header_is_found_by_type_and_address() {
        let load = ProgramHeader {
            p_type: 1, // PT_LOAD
            p_vaddr: 0x1000,
            p_memsz: 0x1000,
            ..Default::default()
        };
        let dynamic = ProgramHeader {
            p_type: 2, // PT_DYNAMIC
            p_vaddr: 0x2000,
            p_memsz: 0x100,
            ..Default::default()
        };

        // The first header of the type wins when no address is asked.
        let mut data = FindProgramHeaderData {
            r#type: 1,
            address: u64::MAX,
            program_header: None,
            examined: 0,
        };
        assert_eq!(find_program_header(&mut data, &load), 1);
        assert_eq!(data.program_header, Some(load));

        // With an address, only a header containing it is kept.
        let mut data = FindProgramHeaderData {
            r#type: 1,
            address: 0x1800,
            program_header: None,
            examined: 0,
        };
        assert_eq!(find_program_header(&mut data, &load), 1);
        let mut data = FindProgramHeaderData {
            r#type: 1,
            address: 0x4000,
            program_header: None,
            examined: 0,
        };
        assert_eq!(find_program_header(&mut data, &load), 0);
        assert_eq!(data.program_header, Some(load));

        // Another type is not kept.
        let mut data = FindProgramHeaderData {
            r#type: 2,
            address: u64::MAX,
            program_header: None,
            examined: 0,
        };
        assert_eq!(find_program_header(&mut data, &load), 0);
        assert_eq!(data.program_header, None);
        assert_eq!(find_program_header(&mut data, &dynamic), 1);
    }

    #[test]
    fn xpaths_are_concatenated_with_a_colon() {
        use std::io::Write;
        let mut file = tempfile();
        file.write_all(b"/usr/lib\0/opt/lib\0").unwrap();
        file.flush().unwrap();

        let mut xpaths = None;
        assert_eq!(add_xpaths(&mut file, 0, &mut xpaths), Ok(()));
        assert_eq!(xpaths, Some(b"/usr/lib".to_vec()));

        assert_eq!(add_xpaths(&mut file, 0, &mut xpaths), Ok(()));
        assert_eq!(xpaths, Some(b"/usr/lib:/usr/lib".to_vec()));
    }

    /// A file holding `content`, rewound.
    fn tempfile_with(content: &[u8]) -> std::fs::File {
        use std::io::Write;
        let path = std::env::temp_dir().join(format!(
            "elf-rs-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let mut file = std::fs::File::create(&path).unwrap();
        file.write_all(content).unwrap();
        drop(file);
        let mut file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&path)
            .unwrap();
        std::fs::remove_file(&path).unwrap();
        use std::io::Seek;
        file.rewind().unwrap();
        file
    }

    fn tempfile() -> std::fs::File {
        tempfile_with(b"")
    }

    #[test]
    fn the_rpaths_are_read_from_the_dynamic_segment() {
        // A 64-bit ELF header with two program headers: a PT_LOAD holding
        // the string table, then the PT_DYNAMIC entries.  DT_STRTAB points
        // into the load segment; DT_RPATH is at strtab + 0 and
        // DT_RUNPATH at strtab + 8.
        let mut bytes = vec![0u8; 1024];
        bytes[4] = elf::ELFCLASS64;
        bytes[16..18].copy_from_slice(&elf::ET_DYN.to_le_bytes());
        let phoff = 64usize;
        bytes[32..40].copy_from_slice(&(phoff as u64).to_le_bytes());
        bytes[54..56].copy_from_slice(&64u16.to_le_bytes()); // e_phentsize
        bytes[56..58].copy_from_slice(&2u16.to_le_bytes()); // e_phnum

        // PT_LOAD: offset 0x200, vaddr 0x1000.
        let load = phoff;
        bytes[load..load + 4].copy_from_slice(&1u32.to_le_bytes());
        bytes[load + 8..load + 16].copy_from_slice(&0x200u64.to_le_bytes());
        bytes[load + 16..load + 24].copy_from_slice(&0x1000u64.to_le_bytes());
        bytes[load + 32..load + 40].copy_from_slice(&0x100u64.to_le_bytes());
        bytes[load + 40..load + 48].copy_from_slice(&0x100u64.to_le_bytes());

        // PT_DYNAMIC: offset 0x300, 3 entries.
        let dynamic = phoff + 56;
        bytes[dynamic..dynamic + 4].copy_from_slice(&2u32.to_le_bytes());
        bytes[dynamic + 8..dynamic + 16].copy_from_slice(&0x300u64.to_le_bytes());
        bytes[dynamic + 32..dynamic + 40].copy_from_slice(&48u64.to_le_bytes());
        bytes[dynamic + 40..dynamic + 48].copy_from_slice(&48u64.to_le_bytes());

        // The string table: "/rp\0/rn\0" at file offset 0x200.
        bytes[0x200..0x208].copy_from_slice(b"/rp\0/rn\0");
        // DT_STRTAB = 0x1000 (the load segment's vaddr),
        // DT_RPATH = 0 (so strtab offset + 0), DT_RUNPATH = 4.
        let mut entry = |i: usize, tag: i64, value: u64| {
            let at = 0x300 + i * 16;
            bytes[at..at + 8].copy_from_slice(&tag.to_le_bytes());
            bytes[at + 8..at + 16].copy_from_slice(&value.to_le_bytes());
        };
        entry(0, 5, 0x1000);
        entry(1, 15, 0);
        entry(2, 29, 4);

        let mut file = tempfile_with(&bytes);
        let header = elf::ElfHeader::decode(&bytes);
        let mut rpaths = None;
        let mut runpaths = None;
        let iterate = {
            // The callback reads the program headers from its own copy.
            let bytes = bytes.clone();
            move |elf_header: &elf::ElfHeader,
                  callback: &mut dyn FnMut(&elf::ElfHeader, &ProgramHeader) -> i32|
                  -> Result<i32, i32> {
                for i in 0..2usize {
                    let at = phoff + i * 56;
                    let header = ProgramHeader::decode(elf_header, &bytes[at..at + 56]);
                    let status = callback(elf_header, &header);
                    if status != 0 {
                        return Ok(status);
                    }
                }
                Ok(0)
            }
        };

        assert_eq!(
            read_ldso_rpaths(&mut file, &header, &mut rpaths, &mut runpaths, iterate),
            Ok(())
        );
        assert_eq!(rpaths, Some(b"/rp".to_vec()));
        assert_eq!(runpaths, Some(b"/rn".to_vec()));

        // A dynamic segment whose size is not a multiple of the entry size
        // is not an executable.
        let mut file = tempfile_with(&bytes);
        let header = elf::ElfHeader::decode(&bytes);
        let iterate = |elf_header: &elf::ElfHeader,
                       callback: &mut dyn FnMut(&elf::ElfHeader, &ProgramHeader) -> i32|
         -> Result<i32, i32> {
            let dynamic = ProgramHeader {
                p_type: 2,
                p_offset: 0x300,
                p_filesz: 47,
                ..Default::default()
            };
            Ok(callback(elf_header, &dynamic))
        };
        assert_eq!(
            read_ldso_rpaths(&mut file, &header, &mut None, &mut None, iterate),
            Err(-8)
        );
    }
}
