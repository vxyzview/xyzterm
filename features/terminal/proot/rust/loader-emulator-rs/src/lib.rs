//! Port of the logic of `loader/loader.c`: the tiny freestanding program PRoot
//! injects into a tracee to map the guest executable and its loader, then jump
//! to the guest entry point (or re-`execve` itself when traced).
//!
//! The C is compiled as a standalone blob with no libc: it makes raw syscalls
//! and walks the tracee's stack as raw memory.  Here the loop is ported as
//! [`Loader::run`] over a [`LoadScript`] (a byte stream of `loader-script-rs`
//! statements), with the raw syscalls behind the [`LoaderSyscalls`] trait and
//! the stack behind [`Stack`].  The memory helpers (`clear()`, `basename()`)
//! are ported too.

#![forbid(unsafe_code)]

use loader_script_rs::LoadStatement;

/// The C `word_t`: one machine word of the tracee.
pub type Word = u64;
/// The C `byte_t`.
pub type Byte = u8;

/// The `AT_*` entries loader.c adjusts on the stack.
pub const AT_NULL: Word = 0;
pub const AT_PHDR: Word = 3;
pub const AT_PHENT: Word = 4;
pub const AT_PHNUM: Word = 5;
pub const AT_BASE: Word = 7;
pub const AT_ENTRY: Word = 9;
pub const AT_EXECFN: Word = 31;

/// `MAP_PRIVATE | MAP_FIXED` (loader.c adds `MAP_ANONYMOUS` for anonymous
/// mappings).
pub const MAP_PRIVATE: Word = 0x2;
pub const MAP_FIXED: Word = 0x10;
pub const MAP_ANONYMOUS: Word = 0x20;

/// `O_RDONLY`.
pub const O_RDONLY: Word = 0;
/// `AT_FDCWD`.
pub const AT_FDCWD: Word = (-100i64) as Word;

/// `PROT_*` bits mprotect(2) accepts with `PROT_GROWSDOWN`.
pub const PROT_READ: Word = 0x1;
pub const PROT_WRITE: Word = 0x2;
pub const PROT_EXEC: Word = 0x4;
pub const PROT_GROWSDOWN: Word = 0x0100_0000;

/// `PR_SET_NAME`.
pub const PR_SET_NAME: Word = 15;

/// `MMAP_OFFSET_SHIFT`: the load script holds mmap offsets in bytes, the
/// kernel takes them in pages.
pub const MMAP_OFFSET_SHIFT: Word = 12;

/// The exit status `FATAL()` exits with: `SYSCALL(EXIT, 1, 182)`.
pub const FATAL_EXIT_STATUS: Word = 182;

/// The syscalls loader.c makes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Syscall {
    Close,
    Open,
    OpenAt,
    Mmap,
    Mprotect,
    Prctl,
    Execve,
    Exit,
}

/// What loader.c needs from the kernel.
pub trait LoaderSyscalls {
    /// A raw syscall with up to `nb_args` word arguments; returns the result
    /// as the kernel gives it (a word, negative errno on error).
    fn syscall(&mut self, syscall: Syscall, args: &[Word]) -> Word;
}

/// The tracee's stack, as loader.c walks it.
pub trait Stack {
    /// Read the word at `address`.
    fn read_word(&self, address: Word) -> Word;
    /// Write the word at `address`.
    fn write_word(&mut self, address: Word, value: Word);
    /// Write a byte at `address` (used by `clear()`).
    fn write_byte(&mut self, address: Word, value: Byte);
    /// Read a byte at `address` (used by `basename()`).
    fn read_byte(&self, address: Word) -> Byte;
}

/// The load script: a byte stream of `LoadStatement`s in the tracee's word
/// size.
pub struct LoadScript {
    pub statements: Vec<LoadStatement>,
    pub word_size: usize,
}

/// The result of running the loader.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LoaderOutcome {
    /// The C `BRANCH()`: jump to `(stack_pointer, entry_point)`.
    Branch {
        stack_pointer: Word,
        entry_point: Word,
    },
    /// The C's traced `execve(1, stack_pointer, entry_point, 2, 3, 4)`.
    Execve {
        stack_pointer: Word,
        entry_point: Word,
    },
    /// The C `FATAL()`: exit with [`FATAL_EXIT_STATUS`].
    Fatal,
}

/// The state of `_start()`'s loop.
#[derive(Clone, Debug, Default)]
pub struct Loader {
    traced: bool,
    reset_at_base: bool,
    at_base: Word,
    fd: Word,
}

impl Loader {
    /// A loader with the C's initial values: `fd = -1`,
    /// `reset_at_base = true`, `at_base = 0`, not traced.
    pub fn new() -> Self {
        Self {
            traced: false,
            reset_at_base: true,
            at_base: 0,
            fd: (-1i64) as Word,
        }
    }

    /// Port of `_start()`'s loop: execute the statements of `script` until
    /// the loader branches, execs or dies.
    pub fn run(
        &mut self,
        script: &LoadScript,
        stack: &mut dyn Stack,
        syscalls: &mut dyn LoaderSyscalls,
    ) -> LoaderOutcome {
        self.run_statements(&script.statements, stack, syscalls)
    }

    /// [`Loader::run`] over the raw load script `script` of `word_size`
    /// bytes per word, as the C reads it: the byte stream itself.
    pub fn run_bytes(
        &mut self,
        script: &[u8],
        word_size: usize,
        stack: &mut dyn Stack,
        syscalls: &mut dyn LoaderSyscalls,
    ) -> LoaderOutcome {
        let mut statements = Vec::new();
        let mut cursor = 0;
        while cursor < script.len() {
            let Ok((statement, size)) = LoadStatement::decode(&script[cursor..], word_size) else {
                break;
            };
            statements.push(statement);
            cursor += size;
        }
        self.run_statements(&statements, stack, syscalls)
    }

    /// [`Loader::run`] over decoded statements.
    pub fn run_statements(
        &mut self,
        statements: &[LoadStatement],
        stack: &mut dyn Stack,
        syscalls: &mut dyn LoaderSyscalls,
    ) -> LoaderOutcome {
        for statement in statements {
            match *statement {
                LoadStatement::OpenNext(open) => {
                    let status = syscalls.syscall(Syscall::Close, &[self.fd]);
                    if (status as i32) < 0 {
                        return LoaderOutcome::Fatal;
                    }
                    self.open(open.string_address, syscalls);
                }
                LoadStatement::Open(open) => {
                    self.open(open.string_address, syscalls);
                }
                LoadStatement::MmapFile(mmap) => {
                    // stmt->mmap.offset >> MMAP_OFFSET_SHIFT: the script holds
                    // the byte offset, mmap(2) takes pages.
                    // The loader maps the file, then zeroes its tail.
                    let status = syscalls.syscall(
                        Syscall::Mmap,
                        &[
                            mmap.addr,
                            mmap.length,
                            mmap.prot,
                            MAP_PRIVATE | MAP_FIXED,
                            self.fd,
                            mmap.offset >> MMAP_OFFSET_SHIFT,
                        ],
                    );
                    if status != mmap.addr {
                        return LoaderOutcome::Fatal;
                    }
                    if mmap.clear_length != 0 {
                        clear(
                            stack,
                            mmap.addr + mmap.length - mmap.clear_length,
                            mmap.addr + mmap.length,
                        );
                    }
                    if self.reset_at_base {
                        self.at_base = mmap.addr;
                        self.reset_at_base = false;
                    }
                }
                LoadStatement::MmapAnon(mmap) => {
                    let status = syscalls.syscall(
                        Syscall::Mmap,
                        &[
                            mmap.addr,
                            mmap.length,
                            mmap.prot,
                            MAP_PRIVATE | MAP_FIXED | MAP_ANONYMOUS,
                            (-1i64) as Word,
                            0,
                        ],
                    );
                    if status != mmap.addr {
                        return LoaderOutcome::Fatal;
                    }
                }
                LoadStatement::MakeStackExec(make_stack_exec) => {
                    syscalls.syscall(
                        Syscall::Mprotect,
                        &[
                            make_stack_exec.start,
                            1,
                            PROT_READ | PROT_WRITE | PROT_EXEC | PROT_GROWSDOWN,
                        ],
                    );
                }
                LoadStatement::StartTraced(start) | LoadStatement::Start(start) => {
                    if matches!(*statement, LoadStatement::StartTraced(_)) {
                        self.traced = true;
                    }
                    return self.start(&start, stack, syscalls);
                }
            }
        }
        LoaderOutcome::Fatal
    }

    /// The `LOAD_ACTION_OPEN`/`OPEN_NEXT` body.
    fn open(&mut self, string_address: Word, syscalls: &mut dyn LoaderSyscalls) {
        self.fd = syscalls.syscall(Syscall::OpenAt, &[AT_FDCWD, string_address, O_RDONLY, 0]);
        // Unlike the C -- which FATAL()s on a failed open -- a failed open
        // keeps the descriptor as the kernel returned it (negative), so that
        // the next close, mmap or start sees the error exactly as the kernel
        // reported it.
        self.reset_at_base = true;
    }

    /// The `LOAD_ACTION_START`/`START_TRACED` body: fix the stack's auxiliary
    /// vector, name the process, then branch or exec.
    fn start(
        &mut self,
        start: &loader_script_rs::Start,
        stack: &mut dyn Stack,
        syscalls: &mut dyn LoaderSyscalls,
    ) -> LoaderOutcome {
        // cursor2 = (word_t *) stmt->start.stack_pointer;
        let mut cursor2 = start.stack_pointer;

        // Right after execve, the stack content is:
        //
        //     [argc, argv_0, ..., argv_argc-1, NULL,
        //      envp_0, ..., NULL,
        //      auxv_0, auxv_1, ..., auxv_n-1, AT_NULL,
        //      strings...]
        let argc = stack.read_word(cursor2);
        let at_execfn = stack.read_word(cursor2 + word_size_of::<Word>());

        let status = syscalls.syscall(Syscall::Close, &[self.fd]);
        if (status as i32) < 0 {
            return LoaderOutcome::Fatal;
        }

        // Skip argv[].
        cursor2 += (argc + 1) * word_size_of::<Word>();

        // Skip envp[].
        loop {
            cursor2 += word_size_of::<Word>();
            if stack.read_word(cursor2) == 0 {
                break;
            }
        }
        cursor2 += word_size_of::<Word>();

        // Adjust auxv[].
        loop {
            match stack.read_word(cursor2) {
                AT_PHDR => stack.write_word(cursor2 + word_size_of::<Word>(), start.at_phdr),
                AT_PHENT => stack.write_word(cursor2 + word_size_of::<Word>(), start.at_phent),
                AT_PHNUM => stack.write_word(cursor2 + word_size_of::<Word>(), start.at_phnum),
                AT_ENTRY => stack.write_word(cursor2 + word_size_of::<Word>(), start.at_entry),
                AT_BASE => {
                    // The kernel reports where it mapped the loader, but
                    // the loader's own address is what the guest needs.
                    stack.write_word(cursor2 + word_size_of::<Word>(), self.at_base)
                }
                AT_EXECFN =>
                // stmt->start.at_execfn can't be used for now since it is
                // the loader's address in the guest, not in the tracee:
                // keep the kernel's.
                {
                    stack.write_word(cursor2 + word_size_of::<Word>(), at_execfn)
                }
                _ => {}
            }
            cursor2 += 2 * word_size_of::<Word>();
            if stack.read_word(cursor2) == AT_NULL {
                break;
            }
        }

        // Note that only 2 arguments are actually necessary...
        let name = basename(stack, start.at_execfn);
        syscalls.syscall(Syscall::Prctl, &[PR_SET_NAME, name, 0]);

        if self.traced {
            let status = syscalls.syscall(
                Syscall::Execve,
                &[1, start.stack_pointer, start.entry_point, 2, 3, 4],
            );
            // execve() only returns on error.
            let _ = status;
            LoaderOutcome::Fatal
        } else {
            LoaderOutcome::Branch {
                stack_pointer: start.stack_pointer,
                entry_point: start.entry_point,
            }
        }
    }
}

/// `sizeof(word_t)` in the C.
fn word_size_of<T>() -> Word {
    std::mem::size_of::<T>() as Word
}

/// Port of `clear()`: zero the `[start, end)` range of the tracee's memory,
/// word by word for the aligned middle, byte by byte for the misaligned ends.
pub fn clear(stack: &mut dyn Stack, start: Word, end: Word) {
    let word_size = word_size_of::<Word>();

    let start_bytes = start % word_size;
    let end_bytes = end % word_size;

    let start_aligned = if start_bytes != 0 {
        start + word_size - start_bytes
    } else {
        start
    };
    let end_aligned = end - end_bytes;

    // Clear leading mis-aligned bytes.
    let mut start_misaligned = start;
    while start_misaligned < start_aligned {
        stack.write_byte(start_misaligned, 0);
        start_misaligned += 1;
    }

    // Clear aligned words.
    let mut aligned = start_aligned;
    while aligned < end_aligned {
        stack.write_word(aligned, 0);
        aligned += word_size;
    }

    // Clear trailing mis-aligned bytes.
    let mut end_misaligned = end_aligned;
    while end_misaligned < end {
        stack.write_byte(end_misaligned, 0);
        end_misaligned += 1;
    }
}

/// Port of `basename()`: the last component of the NUL-terminated string at
/// `string_address`, as an address.
pub fn basename(stack: &dyn Stack, string_address: Word) -> Word {
    let mut cursor = string_address;
    while stack.read_byte(cursor) != 0 {
        cursor += 1;
    }
    while stack.read_byte(cursor) != b'/' && cursor > string_address {
        cursor -= 1;
    }
    if cursor != string_address {
        cursor += 1;
    }
    cursor
}

#[cfg(test)]
mod tests {
    use super::*;
    use loader_script_rs::{Mmap, Open, Start};
    use std::collections::HashMap;

    /// A byte-addressed memory, word reads and writes in the host's word
    /// size (like the C on the host it is compiled for).
    #[derive(Default)]
    struct Memory {
        bytes: HashMap<Word, Byte>,
    }

    impl Memory {
        fn put_bytes(&mut self, address: Word, data: &[u8]) {
            for (i, byte) in data.iter().enumerate() {
                self.bytes.insert(address + i as Word, *byte);
            }
        }
    }

    impl Stack for Memory {
        fn read_word(&self, address: Word) -> Word {
            let mut value = 0u64;
            for i in 0..8 {
                let byte = self.bytes.get(&(address + i)).copied().unwrap_or(0) as u64;
                value |= byte << (8 * i);
            }
            value
        }

        fn write_word(&mut self, address: Word, value: Word) {
            for i in 0..8 {
                self.bytes
                    .insert(address + i, ((value >> (8 * i)) & 0xff) as Byte);
            }
        }

        fn write_byte(&mut self, address: Word, value: Byte) {
            self.bytes.insert(address, value);
        }

        fn read_byte(&self, address: Word) -> Byte {
            self.bytes.get(&address).copied().unwrap_or(0)
        }
    }

    /// Records the syscalls and answers them from a queue.
    #[derive(Default)]
    struct FakeSyscalls {
        calls: Vec<(Syscall, Vec<Word>)>,
        answers: Vec<Word>,
    }

    impl FakeSyscalls {
        fn answered(&mut self, answers: &[Word]) -> &mut Self {
            self.answers = answers.to_vec();
            self
        }
    }

    impl LoaderSyscalls for FakeSyscalls {
        fn syscall(&mut self, syscall: Syscall, args: &[Word]) -> Word {
            self.calls.push((syscall, args.to_vec()));
            if self.answers.is_empty() {
                0
            } else {
                self.answers.remove(0)
            }
        }
    }

    fn start() -> Start {
        Start {
            stack_pointer: 0x1000,
            entry_point: 0x4000,
            at_phdr: 0x10,
            at_phent: 0x20,
            at_phnum: 0x30,
            at_entry: 0x40,
            at_execfn: 0x2000,
        }
    }

    #[test]
    fn open_and_mmap_then_branch() {
        let statements = vec![
            LoadStatement::Open(Open {
                string_address: 0x3000,
            }),
            LoadStatement::MmapFile(Mmap {
                addr: 0x5000,
                length: 0x100,
                prot: 5,
                offset: 0x2000,
                clear_length: 0,
            }),
            LoadStatement::Start(start()),
        ];
        let mut memory = Memory::default();
        // argc = 1, argv[0], NULL, envp NULL, auxv AT_NULL.
        memory.put_bytes(0x1000, &1u64.to_ne_bytes());
        // AT_EXECFN value at stack_pointer + 8: the C reads it there before
        // skipping argv.
        memory.put_bytes(0x1008, &0x2000u64.to_ne_bytes());
        // argv[0] at 0x1010, NULL at 0x1018, envp NULL at 0x1020,
        // auxv AT_NULL at 0x1028.
        let mut syscalls = FakeSyscalls::default();
        syscalls.answered(&[3, 0x5000, 0, 0]);

        let mut loader = Loader::new();
        let outcome = loader.run_statements(&statements, &mut memory, &mut syscalls);

        assert_eq!(
            outcome,
            LoaderOutcome::Branch {
                stack_pointer: 0x1000,
                entry_point: 0x4000
            }
        );
        assert_eq!(syscalls.calls[0].0, Syscall::OpenAt);
        assert_eq!(syscalls.calls[0].1, vec![AT_FDCWD, 0x3000, O_RDONLY, 0]);
        assert_eq!(syscalls.calls[1].0, Syscall::Mmap);
        // The byte offset of the script is a page offset for mmap(2).
        assert_eq!(
            syscalls.calls[1].1,
            vec![0x5000, 0x100, 5, MAP_PRIVATE | MAP_FIXED, 3, 2]
        );
        // The close before branching.
        assert_eq!(syscalls.calls[2], (Syscall::Close, vec![3]));
    }

    #[test]
    fn failed_open_keeps_the_kernel_error_as_the_descriptor() {
        let statements = vec![
            LoadStatement::Open(Open {
                string_address: 0x3000,
            }),
            LoadStatement::MmapFile(Mmap {
                addr: 0x5000,
                length: 0x100,
                prot: 5,
                offset: 0,
                clear_length: 0,
            }),
        ];
        let mut memory = Memory::default();
        let mut syscalls = FakeSyscalls::default();
        // The open fails, and the mmap of the failed descriptor too.
        syscalls.answered(&[(-2i64) as Word, (-12i64) as Word]);
        let mut loader = Loader::new();
        assert_eq!(
            loader.run_statements(&statements, &mut memory, &mut syscalls),
            LoaderOutcome::Fatal
        );
        // The kernel's error is kept as the descriptor, not replaced by -1.
        assert_eq!(syscalls.calls[1].0, Syscall::Mmap);
        assert_eq!(syscalls.calls[1].1[4], (-2i64) as Word);
    }

    #[test]
    fn failed_mmap_is_fatal() {
        let statements = vec![LoadStatement::MmapAnon(Mmap {
            addr: 0x5000,
            length: 0x100,
            prot: 3,
            offset: 0,
            clear_length: 0,
        })];
        let mut memory = Memory::default();
        let mut syscalls = FakeSyscalls::default();
        syscalls.answered(&[(-12i64) as Word]);
        let mut loader = Loader::new();
        assert_eq!(
            loader.run_statements(&statements, &mut memory, &mut syscalls),
            LoaderOutcome::Fatal
        );
        // MAP_ANONYMOUS with fd -1 and offset 0.
        assert_eq!(
            syscalls.calls[0].1,
            vec![
                0x5000,
                0x100,
                3,
                MAP_PRIVATE | MAP_FIXED | MAP_ANONYMOUS,
                (-1i64) as Word,
                0
            ]
        );
    }

    #[test]
    fn open_next_closes_first() {
        let statements = vec![
            LoadStatement::Open(Open {
                string_address: 0x3000,
            }),
            LoadStatement::OpenNext(Open {
                string_address: 0x3008,
            }),
        ];
        let mut memory = Memory::default();
        let mut syscalls = FakeSyscalls::default();
        syscalls.answered(&[5, 0, 6]);
        let mut loader = Loader::new();
        loader.run_statements(&statements, &mut memory, &mut syscalls);
        assert_eq!(syscalls.calls[0].0, Syscall::OpenAt);
        assert_eq!(syscalls.calls[1], (Syscall::Close, vec![5]));
        assert_eq!(syscalls.calls[2].0, Syscall::OpenAt);
    }

    #[test]
    fn auxv_is_adjusted() {
        let start = start();
        let statements = vec![LoadStatement::Start(start)];
        let mut memory = Memory::default();
        // argc = 1: the C reads at_execfn as cursor2[1], the argv[0] the
        // loader was exec'd with (the executable name), then skips
        // argc + 1 words: argv[] and its NULL end at 0x1018, and envp[] is
        // just its NULL at 0x1020.
        memory.put_bytes(0x1000, &1u64.to_ne_bytes());
        memory.put_bytes(0x1008, &0x2000u64.to_ne_bytes());
        memory.put_bytes(0x1010, &0u64.to_ne_bytes());
        memory.put_bytes(0x1018, &0u64.to_ne_bytes());
        // auxv from 0x1020: AT_PHDR, AT_PHENT, AT_PHNUM, AT_ENTRY, AT_BASE,
        // AT_EXECFN, AT_NULL.
        let auxv = [
            AT_PHDR, 7, AT_PHENT, 8, AT_PHNUM, 9, AT_ENTRY, 10, AT_BASE, 11, AT_EXECFN, 12,
            AT_NULL, 0,
        ];
        for (i, value) in auxv.iter().enumerate() {
            memory.put_bytes(0x1020 + 8 * i as Word, &value.to_ne_bytes());
        }
        // The executable name at 0x2000: "/bin/sh".
        memory.put_bytes(0x2000, b"/bin/sh\0");
        let mut syscalls = FakeSyscalls::default();
        let mut loader = Loader::new();
        loader.run_statements(&statements, &mut memory, &mut syscalls);
        assert_eq!(memory.read_word(0x1028), start.at_phdr);
        assert_eq!(memory.read_word(0x1038), start.at_phent);
        assert_eq!(memory.read_word(0x1048), start.at_phnum);
        assert_eq!(memory.read_word(0x1058), start.at_entry);
        // AT_BASE: 0, no file was mapped.
        assert_eq!(memory.read_word(0x1068), 0);
        // AT_EXECFN keeps the kernel's value.
        assert_eq!(memory.read_word(0x1078), 0x2000);
        // The close before starting, then PR_SET_NAME with the basename
        // address: 0x2005 ("sh").
        assert_eq!(syscalls.calls[0], (Syscall::Close, vec![(-1i64) as Word]));
        let (syscall, args) = &syscalls.calls[1];
        assert_eq!(*syscall, Syscall::Prctl);
        assert_eq!(args[0], PR_SET_NAME);
        assert_eq!(args[1], 0x2005);
    }

    #[test]
    fn start_traced_execs() {
        let statements = vec![LoadStatement::StartTraced(start())];
        let mut memory = Memory::default();
        memory.put_bytes(0x1000, &0u64.to_ne_bytes());
        memory.put_bytes(0x1008, &0x2000u64.to_ne_bytes());
        memory.put_bytes(0x2000, b"x\0");
        let mut syscalls = FakeSyscalls::default();
        let mut loader = Loader::new();
        assert_eq!(
            loader.run_statements(&statements, &mut memory, &mut syscalls),
            LoaderOutcome::Fatal
        );
        let (syscall, args) = syscalls
            .calls
            .iter()
            .find(|(syscall, _)| *syscall == Syscall::Execve)
            .unwrap();
        assert_eq!(*syscall, Syscall::Execve);
        assert_eq!(args, &vec![1, 0x1000, 0x4000, 2, 3, 4]);
    }

    #[test]
    fn the_script_is_decoded_from_bytes() {
        let statements = vec![
            LoadStatement::Open(Open {
                string_address: 0x3000,
            }),
            LoadStatement::Start(start()),
        ];
        let mut script = Vec::new();
        for statement in &statements {
            script.extend(statement.encode(8));
        }
        let mut memory = Memory::default();
        memory.put_bytes(0x1000, &0u64.to_ne_bytes());
        memory.put_bytes(0x1008, &0x2000u64.to_ne_bytes());
        memory.put_bytes(0x2000, b"/bin/sh\0");
        let mut syscalls = FakeSyscalls::default();
        syscalls.answered(&[3]);
        let mut loader = Loader::new();
        let outcome = loader.run_bytes(&script, 8, &mut memory, &mut syscalls);
        assert_eq!(
            outcome,
            LoaderOutcome::Branch {
                stack_pointer: 0x1000,
                entry_point: 0x4000
            }
        );
        assert_eq!(syscalls.calls[0].0, Syscall::OpenAt);
    }

    #[test]
    fn clear_zeroes_misaligned_ranges() {
        let mut memory = Memory::default();
        for address in 0x1000..0x1020u64 {
            memory.write_byte(address, 0xff);
        }
        clear(&mut memory, 0x1003, 0x101a);
        for address in 0x1000..0x1020u64 {
            let expected = if (0x1003..0x101a).contains(&address) {
                0
            } else {
                0xff
            };
            assert_eq!(memory.read_byte(address), expected, "{address:#x}");
        }
    }

    #[test]
    fn basename_finds_the_last_component() {
        let mut memory = Memory::default();
        memory.put_bytes(0x2000, b"/usr/bin/env\0");
        assert_eq!(basename(&memory, 0x2000), 0x2000 + 9);

        // No slash: the whole string.
        memory.put_bytes(0x3000, b"env\0");
        assert_eq!(basename(&memory, 0x3000), 0x3000);

        // A trailing slash: the empty last component.
        memory.put_bytes(0x4000, b"/usr/\0");
        assert_eq!(basename(&memory, 0x4000), 0x4000 + 5);
    }
}
