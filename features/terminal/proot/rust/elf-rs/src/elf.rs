//! The ELF structures of `execve/elf.h`, as Rust reads them.
//!
//! The C overlays a file's bytes on `ElfHeader`, `ProgramHeader` and
//! `DynamicEntry` unions; here the same fields are decoded from a byte buffer,
//! little-endian as the host is, with the class (32- or 64-bit) chosen by
//! `e_ident[EI_CLASS]`.

/// `EI_NIDENT`, the size of `e_ident`.
pub const EI_NIDENT: usize = 16;

/// The index of the class byte in `e_ident`.
pub const EI_CLASS: usize = 4;

/// The class of a 32-bit object.
pub const ELFCLASS32: u8 = 1;

/// The class of a 64-bit object.
pub const ELFCLASS64: u8 = 2;

/// `ET_REL`: a relocatable object.
pub const ET_REL: u16 = 1;

/// `ET_EXEC`: an executable.
pub const ET_EXEC: u16 = 2;

/// `ET_DYN`: a shared object, or a position-independent executable.
pub const ET_DYN: u16 = 3;

/// `ET_CORE`: a core file.
pub const ET_CORE: u16 = 4;

/// `PF_X`: a segment that is executable.
pub const PF_X: u32 = 1;

/// `PF_W`: a segment that is writable.
pub const PF_W: u32 = 2;

/// `PF_R`: a segment that is readable.
pub const PF_R: u32 = 4;

/// `ProgramHeader::p_type` of a segment that is loaded.
pub const PT_LOAD: u32 = 1;

/// `ProgramHeader::p_type` of the dynamic linking information.
pub const PT_DYNAMIC: u32 = 2;

/// `ProgramHeader::p_type` of the interpreter.
pub const PT_INTERP: u32 = 3;

/// `ProgramHeader::p_type` of the stack note (`PT_GNU_STACK`).
pub const PT_GNU_STACK: u32 = 0x6474_e551;

/// `DynamicEntry::d_tag` of the string table.
pub const DT_STRTAB: i64 = 5;

/// `DynamicEntry::d_tag` of the rpath.
pub const DT_RPATH: i64 = 15;

/// `DynamicEntry::d_tag` of the runpath.
pub const DT_RUNPATH: i64 = 29;

/// The bytes of `ElfHeader32` (52).
pub const ELF_HEADER32_SIZE: usize = 52;

/// The bytes of `ElfHeader64` (64).
pub const ELF_HEADER64_SIZE: usize = 64;

/// The bytes of `ProgramHeader32` (32).
pub const PROGRAM_HEADER32_SIZE: usize = 32;

/// The bytes of `ProgramHeader64` (56).
pub const PROGRAM_HEADER64_SIZE: usize = 56;

fn u16_at(bytes: &[u8], offset: usize) -> Option<u16> {
    let field = bytes.get(offset..offset.checked_add(2)?)?;
    Some(u16::from_le_bytes([field[0], field[1]]))
}

fn u32_at(bytes: &[u8], offset: usize) -> Option<u32> {
    let field = bytes.get(offset..offset.checked_add(4)?)?;
    Some(u32::from_le_bytes([field[0], field[1], field[2], field[3]]))
}

fn u64_at(bytes: &[u8], offset: usize) -> Option<u64> {
    let field = bytes.get(offset..offset.checked_add(8)?)?;
    let mut word = [0; 8];
    word.copy_from_slice(field);
    Some(u64::from_le_bytes(word))
}

/// The `ElfHeader` union of `execve/elf.h`, decoded from the file's first
/// bytes. A short buffer leaves the missing fields 0, as the C's uninitialized
/// tail would (it only checks the length before reading them).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ElfHeader {
    /// The `e_ident` bytes.
    pub e_ident: [u8; EI_NIDENT],
    /// `e_type`.
    pub e_type: u16,
    /// `e_machine`.
    pub e_machine: u16,
    /// `e_version`.
    pub e_version: u32,
    /// `e_entry`.
    pub e_entry: u64,
    /// `e_phoff`.
    pub e_phoff: u64,
    /// `e_shoff`.
    pub e_shoff: u64,
    /// `e_flags`.
    pub e_flags: u32,
    /// `e_ehsize`.
    pub e_ehsize: u16,
    /// `e_phentsize`.
    pub e_phentsize: u16,
    /// `e_phnum`.
    pub e_phnum: u16,
    /// `e_shentsize`.
    pub e_shentsize: u16,
    /// `e_shnum`.
    pub e_shnum: u16,
    /// `e_shstrndx`.
    pub e_shstrndx: u16,
}

impl ElfHeader {
    /// The header of `bytes`, decoded in the class `e_ident[EI_CLASS]` names
    /// (the 32-bit layout for anything but `ELFCLASS64`, as the C's
    /// `IS_CLASS64` test does).
    pub fn decode(bytes: &[u8]) -> Self {
        let mut e_ident = [0; EI_NIDENT];
        for (dest, src) in e_ident.iter_mut().zip(bytes) {
            *dest = *src;
        }
        let mut header = ElfHeader {
            e_ident,
            ..ElfHeader::default()
        };
        let is_64 = header.e_ident[EI_CLASS] == ELFCLASS64;
        // The field offsets of ElfHeader32 and ElfHeader64 after e_ident.
        header.e_type = u16_at(bytes, 16).unwrap_or(0);
        header.e_machine = u16_at(bytes, 18).unwrap_or(0);
        header.e_version = u32_at(bytes, 20).unwrap_or(0);
        if is_64 {
            header.e_entry = u64_at(bytes, 24).unwrap_or(0);
            header.e_phoff = u64_at(bytes, 32).unwrap_or(0);
            header.e_shoff = u64_at(bytes, 40).unwrap_or(0);
            header.e_flags = u32_at(bytes, 48).unwrap_or(0);
            header.e_ehsize = u16_at(bytes, 52).unwrap_or(0);
            header.e_phentsize = u16_at(bytes, 54).unwrap_or(0);
            header.e_phnum = u16_at(bytes, 56).unwrap_or(0);
            header.e_shentsize = u16_at(bytes, 58).unwrap_or(0);
            header.e_shnum = u16_at(bytes, 60).unwrap_or(0);
            header.e_shstrndx = u16_at(bytes, 62).unwrap_or(0);
        } else {
            header.e_entry = u64::from(u32_at(bytes, 24).unwrap_or(0));
            header.e_phoff = u64::from(u32_at(bytes, 28).unwrap_or(0));
            header.e_shoff = u64::from(u32_at(bytes, 32).unwrap_or(0));
            header.e_flags = u32_at(bytes, 36).unwrap_or(0);
            header.e_ehsize = u16_at(bytes, 40).unwrap_or(0);
            header.e_phentsize = u16_at(bytes, 42).unwrap_or(0);
            header.e_phnum = u16_at(bytes, 44).unwrap_or(0);
            header.e_shentsize = u16_at(bytes, 46).unwrap_or(0);
            header.e_shnum = u16_at(bytes, 48).unwrap_or(0);
            header.e_shstrndx = u16_at(bytes, 50).unwrap_or(0);
        }
        header
    }

    /// `IS_CLASS64()`: the header is of a 64-bit object.
    pub fn is_class64(&self) -> bool {
        self.e_ident[EI_CLASS] == ELFCLASS64
    }

    /// `IS_CLASS32()`: the header is of a 32-bit object.
    pub fn is_class32(&self) -> bool {
        self.e_ident[EI_CLASS] == ELFCLASS32
    }

    /// `IS_POSITION_INDENPENDANT()`: `e_type` is `ET_DYN`.
    pub fn is_position_independent(&self) -> bool {
        self.e_type == ET_DYN
    }

    /// The bytes of a program header of this class (`ProgramHeader32` or
    /// `ProgramHeader64`).
    pub fn program_header_size(&self) -> usize {
        if self.is_class64() {
            PROGRAM_HEADER64_SIZE
        } else {
            PROGRAM_HEADER32_SIZE
        }
    }
}

/// The `ProgramHeader` union of `execve/elf.h`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ProgramHeader {
    /// `p_type`.
    pub p_type: u32,
    /// `p_flags` (64-bit only; 32-bit has it after `p_memsz`, as `p_flags32`).
    pub p_flags: u32,
    /// `p_offset`.
    pub p_offset: u64,
    /// `p_vaddr`.
    pub p_vaddr: u64,
    /// `p_paddr`.
    pub p_paddr: u64,
    /// `p_filesz`.
    pub p_filesz: u64,
    /// `p_memsz`.
    pub p_memsz: u64,
    /// `p_align`.
    pub p_align: u64,
}

impl ProgramHeader {
    /// The header of `bytes`, decoded for `elf_header`'s class.
    pub fn decode(elf_header: &ElfHeader, bytes: &[u8]) -> Self {
        let p_type = u32_at(bytes, 0).unwrap_or(0);
        if elf_header.is_class64() {
            ProgramHeader {
                p_type,
                p_flags: u32_at(bytes, 4).unwrap_or(0),
                p_offset: u64_at(bytes, 8).unwrap_or(0),
                p_vaddr: u64_at(bytes, 16).unwrap_or(0),
                p_paddr: u64_at(bytes, 24).unwrap_or(0),
                p_filesz: u64_at(bytes, 32).unwrap_or(0),
                p_memsz: u64_at(bytes, 40).unwrap_or(0),
                p_align: u64_at(bytes, 48).unwrap_or(0),
            }
        } else {
            ProgramHeader {
                p_type,
                p_flags: u32_at(bytes, 24).unwrap_or(0),
                p_offset: u64::from(u32_at(bytes, 4).unwrap_or(0)),
                p_vaddr: u64::from(u32_at(bytes, 8).unwrap_or(0)),
                p_paddr: u64::from(u32_at(bytes, 12).unwrap_or(0)),
                p_filesz: u64::from(u32_at(bytes, 16).unwrap_or(0)),
                p_memsz: u64::from(u32_at(bytes, 20).unwrap_or(0)),
                p_align: u64::from(u32_at(bytes, 28).unwrap_or(0)),
            }
        }
    }
}

/// The `DynamicEntry` union of `execve/elf.h`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DynamicEntry {
    /// `d_tag`.
    pub d_tag: i64,
    /// `d_val`.
    pub d_val: u64,
}

impl DynamicEntry {
    /// The entry of `bytes`, decoded for `elf_header`'s class.
    pub fn decode(elf_header: &ElfHeader, bytes: &[u8]) -> Self {
        if elf_header.is_class64() {
            DynamicEntry {
                d_tag: u64_at(bytes, 0).map_or(0, |tag| tag as i64),
                d_val: u64_at(bytes, 8).unwrap_or(0),
            }
        } else {
            DynamicEntry {
                d_tag: i64::from(u32_at(bytes, 0).unwrap_or(0) as i32),
                d_val: u64::from(u32_at(bytes, 4).unwrap_or(0)),
            }
        }
    }
}
