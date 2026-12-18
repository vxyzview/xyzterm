//! Port of `transfer_load_script()` (`execve/exit.c`): turn the load info of
//! an execve(2) into the loader's script and put it on the tracee's stack.
//!
//! The script is a sequence of [`LoadStatement`]s (open, mmap, ..., start)
//! followed by the strings they refer to (the program path, the interpreter
//! path, the raw path), all word-aligned.  The C writes it with `memcpy` into
//! a talloc buffer then copies it into the tracee with `write_data()`; here
//! the buffer is a `Vec<u8>` built by [`LoadScript`], and only the memory
//! write is left to the caller (the [`TraceeMemory`] trait).
//!
//! This crate ports the script generation and its layout, not the register
//! pokes: `transfer_load_script()` returns the new stack pointer and the
//! payload so the caller can `poke_reg(STACK_POINTER)`, `poke_reg(USERARG_1)`
//! and `write_data()` exactly as the C does.

#![forbid(unsafe_code)]

use elf_rs::elf::ElfHeader;
use loader_script_rs::{LoadStatement, MakeStackExec, Mmap, Open, Start};

/// One `Mapping` of `execve/execve.h`, with the fields the script uses.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mapping {
    /// `addr`.
    pub addr: u64,
    /// `length`.
    pub length: u64,
    /// `clear_length`.
    pub clear_length: u64,
    /// `prot`.
    pub prot: u64,
    /// `flags`.
    pub flags: u64,
    /// `fd`.
    pub fd: u64,
    /// `offset`.
    pub offset: u64,
}

/// `MAP_ANONYMOUS` of the C (`#define MAP_ANONYMOUS MAP_ANON` where needed).
pub const MAP_ANONYMOUS: u64 = 0x20;

/// One `LoadInfo` of `execve/execve.h`, reduced to the fields used.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LoadInfo {
    /// `host_path`.
    pub host_path: String,
    /// `user_path`.
    pub user_path: String,
    /// `raw_path`.
    pub raw_path: String,
    /// `mappings`.
    pub mappings: Vec<Mapping>,
    /// `elf_header`.
    pub elf_header: ElfHeader,
    /// `needs_executable_stack`.
    pub needs_executable_stack: bool,
    /// `interp`, if the program has one.
    pub interp: Option<Box<Interp>>,
}

/// The `interp` of a `LoadInfo`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Interp {
    /// `host_path`.
    pub host_path: String,
    /// `user_path`.
    pub user_path: String,
    /// `mappings`.
    pub mappings: Vec<Mapping>,
    /// `elf_header`.
    pub elf_header: ElfHeader,
    /// `needs_executable_stack`.
    pub needs_executable_stack: bool,
}

/// The parameters `transfer_load_script()` reads from the tracee.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TransferParams {
    /// `peek_reg(tracee, CURRENT, STACK_POINTER)`.
    pub stack_pointer: u64,
    /// `sizeof_word(tracee)`: 4 or 8.  This is where the C's is_32on64
    /// conversion of the script words lands: each statement field is
    /// encoded at this size.
    pub word_size: u64,
    /// `tracee->as_ptracee.ptracer != NULL`: the start action is TRACED.
    pub is_ptraced: bool,
    /// `sysconf(_SC_PAGE_SIZE)`.
    pub page_size: u64,
}

/// `page_align(stack_pointer & page_mask)`: the C caches the page size in
/// statics, a parameter here.
fn page_mask(page_size: u64) -> u64 {
    !(page_size - 1)
}

/// The load script of `transfer_load_script()`, before it is copied into the
/// tracee: the script statements and the strings area.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoadScript {
    /// The statements, in the order the C writes them.
    pub statements: Vec<LoadStatement>,
    /// The offset of the strings area in the buffer (== the script size).
    pub strings_offset: usize,
    /// The strings area (`user_path`, `interp->user_path`, `raw_path`) and
    /// its padding.
    pub strings: Vec<u8>,
    /// `string1_address`: the program path.
    pub string1_address: u64,
    /// `string2_address`: the interpreter path.
    pub string2_address: u64,
    /// `string3_address`: the raw path, or `string1_address` when it is the
    /// same.
    pub string3_address: u64,
}

impl LoadScript {
    /// The whole buffer the C hands to `write_data()`: the encoded script
    /// followed by the strings area.
    pub fn buffer(&self, word_size: usize) -> Vec<u8> {
        let mut buffer = Vec::new();
        for statement in &self.statements {
            buffer.extend(statement.encode(word_size));
        }
        debug_assert_eq!(buffer.len(), self.strings_offset);
        buffer.extend(&self.strings);
        buffer
    }

    /// The new stack pointer and `USERARG_1`, which the C pokes before
    /// writing the buffer: `stack_pointer - buffer_size`.
    pub fn new_stack_pointer(&self, stack_pointer: u64, word_size: usize) -> u64 {
        stack_pointer - self.buffer(word_size).len() as u64
    }
}

/// Compute the load script of `load_info`, exactly as `transfer_load_script()`
/// does.  Returns the script, or `-ENOMEM` on a stack-pointer underflow
/// (the C's talloc allocation failure is the only other error and cannot
/// happen here).
///
/// `execfn_addr` is the C's `tracee->execfn_addr = peek_word(tracee,
/// stack_pointer + sizeof_word(tracee))`, returned separately since the C
/// stores it in the tracee.
pub fn build_load_script(
    load_info: &LoadInfo,
    params: TransferParams,
) -> Result<(LoadScript, u64), i32> {
    let word_size = params.word_size as usize;
    let stack_pointer = params.stack_pointer;

    let execfn_addr = params.stack_pointer.wrapping_add(params.word_size);

    let needs_executable_stack = load_info.needs_executable_stack
        || load_info
            .interp
            .as_ref()
            .is_some_and(|interp| interp.needs_executable_stack);

    // Strings addresses are required to generate the load script, for
    // "open" actions: the strings are put right below the stack pointer.
    let string1 = load_info.user_path.as_bytes();
    let string1_size = string1.len() as u64 + 1;

    let string2_size = match &load_info.interp {
        None => 0,
        Some(interp) => interp.user_path.len() as u64 + 1,
    };

    let string3_size = if load_info.raw_path == load_info.user_path {
        0
    } else {
        load_info.raw_path.len() as u64 + 1
    };

    // A padding is appended at the end of the load script (the "strings
    // area") to align it: 16 bytes on AArch64 (SP must be 16-byte aligned),
    // a word elsewhere (the C's `#ifdef ARCH_ARM64`).
    let alignment = if cfg!(target_arch = "aarch64") {
        16
    } else {
        params.word_size
    };
    let padding_size = (stack_pointer - string1_size - string2_size - string3_size) % alignment;

    let strings_size = string1_size + string2_size + string3_size + padding_size;
    let string1_address = stack_pointer - strings_size;
    let string2_address = stack_pointer - strings_size + string1_size;
    let string3_address = if string3_size == 0 {
        string1_address
    } else {
        stack_pointer - strings_size + string1_size + string2_size
    };

    // Compute the statements of the load script.
    let mut statements = Vec::new();

    // open: the program.
    statements.push(LoadStatement::Open(Open {
        string_address: string1_address,
    }));

    // mmap: the program's mappings.
    statements.extend(transcript_mappings(&load_info.mappings));

    if let Some(interp) = &load_info.interp {
        // open next: the interpreter.
        statements.push(LoadStatement::OpenNext(Open {
            string_address: string2_address,
        }));

        // mmap: the interpreter's mappings.
        statements.extend(transcript_mappings(&interp.mappings));
    }

    let entry_point = match &load_info.interp {
        Some(interp) => interp.elf_header.e_entry,
        None => load_info.elf_header.e_entry,
    };

    if needs_executable_stack {
        statements.push(LoadStatement::MakeStackExec(MakeStackExec {
            start: stack_pointer & page_mask(params.page_size),
        }));
    }

    // start: the start of the program slightly differs when ptraced.
    let start = Start {
        stack_pointer,
        entry_point,
        at_phent: u64::from(load_info.elf_header.e_phentsize),
        at_phnum: u64::from(load_info.elf_header.e_phnum),
        at_entry: load_info.elf_header.e_entry,
        at_phdr: load_info.elf_header.e_phoff
            + load_info
                .mappings
                .first()
                .map(|mapping| mapping.addr)
                .unwrap_or(0),
        at_execfn: string3_address,
    };
    if params.is_ptraced {
        statements.push(LoadStatement::StartTraced(start));
    } else {
        statements.push(LoadStatement::Start(start));
    }

    let strings_offset: usize = statements.iter().map(|s| s.size(word_size)).sum();

    // The strings area: user_path, interp->user_path, raw_path, padding.
    let mut strings = Vec::new();
    strings.extend(string1);
    strings.push(0);
    if let Some(interp) = &load_info.interp {
        strings.extend(interp.user_path.as_bytes());
        strings.push(0);
    }
    if string3_size != 0 {
        strings.extend(load_info.raw_path.as_bytes());
        strings.push(0);
    }
    strings.resize(strings.len() + padding_size as usize, 0);

    if stack_pointer < strings_size {
        return Err(-12); // -ENOMEM: the C subtracts into a word_t
    }

    Ok((
        LoadScript {
            statements,
            strings_offset,
            strings,
            string1_address,
            string2_address,
            string3_address,
        },
        execfn_addr,
    ))
}

/// `transcript_mappings()`: one mmap statement per mapping, anonymous or
/// file-backed.
fn transcript_mappings(mappings: &[Mapping]) -> Vec<LoadStatement> {
    mappings
        .iter()
        .map(|mapping| {
            let mmap = Mmap {
                addr: mapping.addr,
                length: mapping.length,
                prot: mapping.prot,
                offset: mapping.offset,
                clear_length: mapping.clear_length,
            };
            if mapping.flags & MAP_ANONYMOUS != 0 {
                LoadStatement::MmapAnon(mmap)
            } else {
                LoadStatement::MmapFile(mmap)
            }
        })
        .collect()
}

/// The tracee memory operations `transfer_load_script()` ends with, as the C
/// does them: `poke_reg(STACK_POINTER)`, `poke_reg(USERARG_1)` then
/// `write_data(buffer)`.  Implemented by the ptrace layer of the full port.
pub trait TraceeMemory {
    /// `poke_reg(tracee, STACK_POINTER, value)`.
    fn poke_stack_pointer(&mut self, value: u64);
    /// `poke_reg(tracee, USERARG_1, value)`.
    fn poke_userarg1(&mut self, value: u64);
    /// `write_data(tracee, address, data)`.
    fn write_data(&mut self, address: u64, data: &[u8]) -> Result<(), i32>;
    /// `save_current_regs(tracee, ORIGINAL)` and `_regs_were_changed = true`.
    fn keep_current_registers(&mut self);
}

/// The end of `transfer_load_script()`: poke the new stack pointer and
/// USERARG_1, write the buffer and keep the registers as they are.
///
/// Returns the C's status (0, or the negative errno of `write_data()`); the
/// pokes happen before the write even when it fails, as in the C.
pub fn transfer_load_script(
    memory: &mut dyn TraceeMemory,
    load_info: &LoadInfo,
    params: TransferParams,
) -> Result<LoadScript, i32> {
    let (script, _execfn_addr) = build_load_script(load_info, params)?;
    let buffer = script.buffer(params.word_size as usize);
    let new_stack_pointer = params.stack_pointer - buffer.len() as u64;

    // The stack pointer is updated manually since this is the execve exit
    // stage; it must be done before writing, the kernel might not allow page
    // faults below the stack pointer.
    memory.poke_stack_pointer(new_stack_pointer);
    memory.poke_userarg1(new_stack_pointer);

    memory.write_data(new_stack_pointer, &buffer)?;

    memory.keep_current_registers();
    Ok(script)
}

#[cfg(test)]
mod tests {
    use super::*;
    use elf_rs::elf::ElfHeader;

    fn header(entry: u64, phoff: u64, phentsize: u16, phnum: u16) -> ElfHeader {
        ElfHeader {
            e_entry: entry,
            e_phoff: phoff,
            e_phentsize: phentsize,
            e_phnum: phnum,
            ..ElfHeader::default()
        }
    }

    fn mapping(addr: u64, length: u64, flags: u64) -> Mapping {
        Mapping {
            addr,
            length,
            clear_length: 0x10,
            prot: 5,
            flags,
            fd: 3,
            offset: 0x1000,
        }
    }

    fn params() -> TransferParams {
        TransferParams {
            stack_pointer: 0x7fff_0000,
            word_size: 8,
            is_ptraced: false,
            page_size: 0x1000,
        }
    }

    fn sample(interp: bool) -> LoadInfo {
        LoadInfo {
            host_path: "/host/bin/ls".to_string(),
            user_path: "/bin/ls".to_string(),
            raw_path: "/bin/ls".to_string(),
            mappings: vec![
                mapping(0x40_0000, 0x1000, 5),
                mapping(0x40_1000, 0x2000, MAP_ANONYMOUS),
            ],
            elf_header: header(0x40_1000, 0x40, 56, 4),
            needs_executable_stack: false,
            interp: if interp {
                Some(Box::new(Interp {
                    host_path: "/host/lib/ld.so".to_string(),
                    user_path: "/lib/ld.so".to_string(),
                    mappings: vec![mapping(0x7f00_0000, 0x1000, 5)],
                    elf_header: header(0x7f00_0100, 0x34, 32, 2),
                    needs_executable_stack: false,
                }))
            } else {
                None
            },
        }
    }

    #[test]
    fn statement_order_without_interp() {
        let (script, _) = build_load_script(&sample(false), params()).unwrap();
        let actions: Vec<u32> = script
            .statements
            .iter()
            .map(LoadStatement::action)
            .collect();
        // open, mmap file, mmap anon, start.
        assert_eq!(actions, vec![1, 2, 3, 6]);
    }

    #[test]
    fn statement_order_with_interp_and_exec_stack() {
        let mut load_info = sample(true);
        load_info.needs_executable_stack = true;
        let params = TransferParams {
            is_ptraced: true,
            ..params()
        };
        let (script, _) = build_load_script(&load_info, params).unwrap();
        let actions: Vec<u32> = script
            .statements
            .iter()
            .map(LoadStatement::action)
            .collect();
        // open, mmap, mmap, open next, mmap, make stack exec, start traced.
        assert_eq!(actions, vec![1, 2, 3, 0, 2, 4, 5]);

        let LoadStatement::StartTraced(start) = script.statements.last().unwrap() else {
            panic!("last statement is the start");
        };
        // The entry point comes from the interpreter.
        assert_eq!(start.entry_point, 0x7f00_0100);
        // AT_ENTRY from the program's header, AT_PHDR from its phoff plus the
        // first mapping address.
        assert_eq!(start.at_entry, 0x40_1000);
        assert_eq!(start.at_phdr, 0x40 + 0x40_0000);
        assert_eq!(start.at_phent, 56);
        assert_eq!(start.at_phnum, 4);
        assert_eq!(start.stack_pointer, 0x7fff_0000);
    }

    #[test]
    fn strings_are_below_the_stack_pointer() {
        let (script, _) = build_load_script(&sample(true), params()).unwrap();
        // "/bin/ls\0" + "/lib/ld.so\0" + padding to a word.
        let base = 0x7fff_0000 - script.strings.len() as u64;
        assert_eq!(script.string1_address, base);
        assert_eq!(script.string2_address, base + 8);
        // raw_path == user_path: string3 is string1.
        assert_eq!(script.string3_address, script.string1_address);
        assert_eq!(&script.strings[..7], b"/bin/ls");
        assert_eq!(&script.strings[8..18], b"/lib/ld.so");
        assert_eq!(script.strings.len() % 8, 0);
    }

    #[test]
    fn raw_path_gets_its_own_string() {
        let mut load_info = sample(false);
        load_info.user_path = "/bin/sh".to_string();
        load_info.raw_path = "/bin/dash".to_string();
        let (script, _) = build_load_script(&load_info, params()).unwrap();
        assert_ne!(script.string3_address, script.string1_address);
        assert!(
            script
                .strings
                .windows(9)
                .any(|window| window == &b"/bin/dash"[..])
        );
    }

    #[test]
    fn buffer_is_the_script_then_the_strings() {
        let params = params();
        let (script, _) = build_load_script(&sample(true), params).unwrap();
        let buffer = script.buffer(8);
        assert_eq!(buffer.len(), script.strings_offset + script.strings.len());
        // Decoding the statement part gives the statements back.
        let mut offset = 0;
        let mut decoded = Vec::new();
        while offset < script.strings_offset {
            let (statement, consumed) = LoadStatement::decode(&buffer[offset..], 8).unwrap();
            decoded.push(statement);
            offset += consumed;
        }
        assert_eq!(decoded, script.statements);
        // The strings follow.
        assert_eq!(&buffer[script.strings_offset..], &script.strings[..]);
    }

    #[test]
    fn the_stack_pointer_moves_below_the_buffer() {
        let params = params();
        let (script, _) = build_load_script(&sample(false), params).unwrap();
        let size = script.buffer(8).len() as u64;
        assert_eq!(
            script.new_stack_pointer(params.stack_pointer, 8),
            0x7fff_0000 - size
        );
    }

    #[test]
    fn execfn_address_is_one_word_above_the_stack_pointer() {
        let (_, execfn_addr) = build_load_script(&sample(false), params()).unwrap();
        assert_eq!(execfn_addr, 0x7fff_0008);
    }

    #[test]
    fn stack_exec_is_page_aligned() {
        let mut load_info = sample(false);
        load_info.needs_executable_stack = true;
        let params = TransferParams {
            stack_pointer: 0x7fff_0123,
            ..params()
        };
        let (script, _) = build_load_script(&load_info, params).unwrap();
        let LoadStatement::MakeStackExec(make_stack_exec) =
            script.statements[script.statements.len() - 2]
        else {
            panic!("the statement before start");
        };
        assert_eq!(make_stack_exec.start, 0x7fff_0000);
    }

    #[test]
    fn transfer_pokes_then_writes() {
        #[derive(Default)]
        struct Memory {
            pokes: Vec<(&'static str, u64)>,
            written: Option<(u64, Vec<u8>)>,
            kept: bool,
            fail: bool,
        }
        impl TraceeMemory for Memory {
            fn poke_stack_pointer(&mut self, value: u64) {
                self.pokes.push(("sp", value));
            }
            fn poke_userarg1(&mut self, value: u64) {
                self.pokes.push(("userarg1", value));
            }
            fn write_data(&mut self, address: u64, data: &[u8]) -> Result<(), i32> {
                if self.fail {
                    return Err(-14);
                }
                self.written = Some((address, data.to_vec()));
                Ok(())
            }
            fn keep_current_registers(&mut self) {
                self.kept = true;
            }
        }

        let params = params();
        let mut memory = Memory::default();
        let script = transfer_load_script(&mut memory, &sample(false), params).unwrap();
        let buffer = script.buffer(8);
        let new_sp = params.stack_pointer - buffer.len() as u64;
        assert_eq!(memory.pokes, vec![("sp", new_sp), ("userarg1", new_sp)]);
        assert_eq!(memory.written, Some((new_sp, buffer)));
        assert!(memory.kept);

        // On a write error the pokes still happened and the registers are
        // not kept (the C returns before).
        let mut memory = Memory {
            fail: true,
            ..Memory::default()
        };
        assert_eq!(
            transfer_load_script(&mut memory, &sample(false), params),
            Err(-14)
        );
        assert_eq!(memory.pokes.len(), 2);
        assert!(!memory.kept);
    }
}
