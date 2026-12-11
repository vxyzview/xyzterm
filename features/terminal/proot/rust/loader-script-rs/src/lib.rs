//! The load script format of proot's loader: `loader/script.h` as read by
//! `loader/loader.c`.
//!
//! The script is a sequence of statements, each a word-sized `action` followed
//! by the payload of that action, all in the word size of the tracee (4 bytes
//! for a 32-bit process, 8 for a 64-bit one, see `sizeof_word()` in
//! `tracee/abi.h`). The C struct is `PACKED`, so there is no padding between
//! the fields or between statements: a statement is exactly
//! `word + payload words` long, which is what [`LoadStatement::size`] and
//! [`LoadStatement::decode`] account for.
//!
//! The C writes the script with native `word_t` fields; when the tracee is
//! 32-bit on a 64-bit host, `transfer_load_script()` (`execve/exit.c`)
//! rewrites it in place: `((uint32_t *) buffer)[i] = ((uint64_t *) buffer)[i]`,
//! taking the low half of each 64-bit word. That is why the layout is described
//! here as little-endian words: the rewrite only makes sense as such.

/// `LOAD_ACTION_OPEN_NEXT`: close the previous file, then open another one.
pub const LOAD_ACTION_OPEN_NEXT: u32 = 0;
/// `LOAD_ACTION_OPEN`: open a file.
pub const LOAD_ACTION_OPEN: u32 = 1;
/// `LOAD_ACTION_MMAP_FILE`: map a part of the open file.
pub const LOAD_ACTION_MMAP_FILE: u32 = 2;
/// `LOAD_ACTION_MMAP_ANON`: map anonymous memory.
pub const LOAD_ACTION_MMAP_ANON: u32 = 3;
/// `LOAD_ACTION_MAKE_STACK_EXEC`: make the stack executable.
pub const LOAD_ACTION_MAKE_STACK_EXEC: u32 = 4;
/// `LOAD_ACTION_START_TRACED`: start, under a ptracer.
pub const LOAD_ACTION_START_TRACED: u32 = 5;
/// `LOAD_ACTION_START`: start.
pub const LOAD_ACTION_START: u32 = 6;

/// The words of each action's payload, as the C union members have them:
/// `open` 1, `mmap` 5, `make_stack_exec` 1, `start` 7.
fn payload_words(action: u32) -> Option<usize> {
    match action {
        LOAD_ACTION_OPEN_NEXT | LOAD_ACTION_OPEN => Some(1),
        LOAD_ACTION_MMAP_FILE | LOAD_ACTION_MMAP_ANON => Some(5),
        LOAD_ACTION_MAKE_STACK_EXEC => Some(1),
        LOAD_ACTION_START_TRACED | LOAD_ACTION_START => Some(7),
        _ => None,
    }
}

/// The payload of `LOAD_ACTION_OPEN_NEXT` and `LOAD_ACTION_OPEN`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Open {
    /// `open.string_address`: the address of the NUL-terminated path.
    pub string_address: u64,
}

/// The payload of `LOAD_ACTION_MMAP_FILE` and `LOAD_ACTION_MMAP_ANON`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mmap {
    /// `mmap.addr`: the requested address, mapped with `MAP_FIXED`.
    pub addr: u64,
    /// `mmap.length`: the length of the mapping.
    pub length: u64,
    /// `mmap.prot`: the protection of the mapping.
    pub prot: u64,
    /// `mmap.offset`: the file offset, shifted right by `MMAP_OFFSET_SHIFT`
    /// (12 on the 32-bit loaders, 0 elsewhere) when the loader maps the file.
    pub offset: u64,
    /// `mmap.clear_length`: the trailing bytes to zero after a file mapping.
    pub clear_length: u64,
}

/// The payload of `LOAD_ACTION_MAKE_STACK_EXEC`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MakeStackExec {
    /// `make_stack_exec.start`: the page-aligned start of the stack.
    pub start: u64,
}

/// The payload of `LOAD_ACTION_START_TRACED` and `LOAD_ACTION_START`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Start {
    /// `start.stack_pointer`: the final stack pointer.
    pub stack_pointer: u64,
    /// `start.entry_point`: where to branch, or the `execve` entry argument.
    pub entry_point: u64,
    /// `start.at_phdr`: the value to put in `AT_PHDR`.
    pub at_phdr: u64,
    /// `start.at_phent`: the value to put in `AT_PHENT`.
    pub at_phent: u64,
    /// `start.at_phnum`: the value to put in `AT_PHNUM`.
    pub at_phnum: u64,
    /// `start.at_entry`: the value to put in `AT_ENTRY`.
    pub at_entry: u64,
    /// `start.at_execfn`: the address of the executable name string.
    pub at_execfn: u64,
}

/// One statement of the load script, the Rust form of the C `LoadStatement`:
/// an action and its payload.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoadStatement {
    /// `LOAD_ACTION_OPEN_NEXT`.
    OpenNext(Open),
    /// `LOAD_ACTION_OPEN`.
    Open(Open),
    /// `LOAD_ACTION_MMAP_FILE`.
    MmapFile(Mmap),
    /// `LOAD_ACTION_MMAP_ANON`.
    MmapAnon(Mmap),
    /// `LOAD_ACTION_MAKE_STACK_EXEC`.
    MakeStackExec(MakeStackExec),
    /// `LOAD_ACTION_START_TRACED`.
    StartTraced(Start),
    /// `LOAD_ACTION_START`.
    Start(Start),
}

impl LoadStatement {
    /// The `LOAD_ACTION_*` value of this statement.
    pub fn action(&self) -> u32 {
        match self {
            LoadStatement::OpenNext(_) => LOAD_ACTION_OPEN_NEXT,
            LoadStatement::Open(_) => LOAD_ACTION_OPEN,
            LoadStatement::MmapFile(_) => LOAD_ACTION_MMAP_FILE,
            LoadStatement::MmapAnon(_) => LOAD_ACTION_MMAP_ANON,
            LoadStatement::MakeStackExec(_) => LOAD_ACTION_MAKE_STACK_EXEC,
            LoadStatement::StartTraced(_) => LOAD_ACTION_START_TRACED,
            LoadStatement::Start(_) => LOAD_ACTION_START,
        }
    }

    /// `LOAD_STATEMENT_SIZE(statement, type)` for a word size of 4 or 8
    /// bytes: the action plus the payload, no padding.
    pub fn size(&self, word_size: usize) -> usize {
        // The actions all have a payload, so this never falls back.
        word_size * (1 + payload_words(self.action()).unwrap_or(0))
    }

    /// The statement as the loader's `cursor` would see it, in little-endian
    /// words of `word_size` bytes: each field truncated to a word, as the
    /// tracee's word size does to the C `word_t` fields.
    pub fn encode(&self, word_size: usize) -> Vec<u8> {
        let mut words = vec![u64::from(self.action())];
        match self {
            LoadStatement::OpenNext(open) | LoadStatement::Open(open) => {
                words.push(open.string_address);
            }
            LoadStatement::MmapFile(mmap) | LoadStatement::MmapAnon(mmap) => words.extend([
                mmap.addr,
                mmap.length,
                mmap.prot,
                mmap.offset,
                mmap.clear_length,
            ]),
            LoadStatement::MakeStackExec(make_stack_exec) => {
                words.push(make_stack_exec.start);
            }
            LoadStatement::StartTraced(start) | LoadStatement::Start(start) => words.extend([
                start.stack_pointer,
                start.entry_point,
                start.at_phdr,
                start.at_phent,
                start.at_phnum,
                start.at_entry,
                start.at_execfn,
            ]),
        }

        let mut bytes = Vec::with_capacity(words.len() * word_size);
        for word in words {
            bytes.extend_from_slice(&word.to_le_bytes()[..word_size]);
        }
        bytes
    }

    /// Decode one statement from the start of `bytes`, as `loader.c` reads
    /// `cursor` in the tracee's word size.
    ///
    /// Truncated input is an error, never a panic: the C loader would read
    /// past the script (the script is followed by the strings area, so in
    /// practice it reads garbage and `FATAL()`s on the unknown action or maps
    /// nonsense); here the missing words are reported instead.
    pub fn decode(bytes: &[u8], word_size: usize) -> Result<(LoadStatement, usize), DecodeError> {
        if word_size != 4 && word_size != 8 {
            return Err(DecodeError::BadWordSize(word_size));
        }
        let action = read_word(bytes, 0, word_size)?;
        let action = u32::try_from(action).map_err(|_| DecodeError::UnknownAction(action))?;
        let payload = payload_words(action).ok_or(DecodeError::UnknownAction(u64::from(action)))?;
        let consumed = word_size * (1 + payload);
        if bytes.len() < consumed {
            return Err(DecodeError::Truncated {
                needed: consumed,
                available: bytes.len(),
            });
        }
        let mut cursor = word_size;
        let mut next = || {
            let word = read_word(bytes, cursor, word_size);
            cursor += word_size;
            word
        };
        let statement = match action {
            LOAD_ACTION_OPEN_NEXT => LoadStatement::OpenNext(Open {
                string_address: next().unwrap(),
            }),
            LOAD_ACTION_OPEN => LoadStatement::Open(Open {
                string_address: next().unwrap(),
            }),
            LOAD_ACTION_MMAP_FILE => LoadStatement::MmapFile(Mmap {
                addr: next().unwrap(),
                length: next().unwrap(),
                prot: next().unwrap(),
                offset: next().unwrap(),
                clear_length: next().unwrap(),
            }),
            LOAD_ACTION_MMAP_ANON => LoadStatement::MmapAnon(Mmap {
                addr: next().unwrap(),
                length: next().unwrap(),
                prot: next().unwrap(),
                offset: next().unwrap(),
                clear_length: next().unwrap(),
            }),
            LOAD_ACTION_MAKE_STACK_EXEC => LoadStatement::MakeStackExec(MakeStackExec {
                start: next().unwrap(),
            }),
            LOAD_ACTION_START_TRACED => LoadStatement::StartTraced(Start {
                stack_pointer: next().unwrap(),
                entry_point: next().unwrap(),
                at_phdr: next().unwrap(),
                at_phent: next().unwrap(),
                at_phnum: next().unwrap(),
                at_entry: next().unwrap(),
                at_execfn: next().unwrap(),
            }),
            LOAD_ACTION_START => LoadStatement::Start(Start {
                stack_pointer: next().unwrap(),
                entry_point: next().unwrap(),
                at_phdr: next().unwrap(),
                at_phent: next().unwrap(),
                at_phnum: next().unwrap(),
                at_entry: next().unwrap(),
                at_execfn: next().unwrap(),
            }),
            other => return Err(DecodeError::UnknownAction(u64::from(other))),
        };
        Ok((statement, consumed))
    }
}

/// Why [`LoadStatement::decode`] gave up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DecodeError {
    /// The action is not one of the `LOAD_ACTION_*` values (the C `default:`).
    UnknownAction(u64),
    /// Fewer bytes than the statement needs.
    Truncated {
        /// The bytes the statement needs.
        needed: usize,
        /// The bytes given.
        available: usize,
    },
    /// A word size other than 4 or 8.
    BadWordSize(usize),
}

impl std::fmt::Display for DecodeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DecodeError::UnknownAction(action) => write!(f, "unknown load action {action}"),
            DecodeError::Truncated { needed, available } => write!(
                f,
                "truncated load statement: {needed} bytes needed, {available} available"
            ),
            DecodeError::BadWordSize(word_size) => write!(f, "bad word size {word_size}"),
        }
    }
}

impl std::error::Error for DecodeError {}

/// One little-endian word at `offset`; 0 bytes beyond the end, which callers
/// check first.
fn read_word(bytes: &[u8], offset: usize, word_size: usize) -> Result<u64, DecodeError> {
    let end = offset + word_size;
    if end > bytes.len() {
        return Err(DecodeError::Truncated {
            needed: end,
            available: bytes.len(),
        });
    }
    let mut word = [0u8; 8];
    word[..word_size].copy_from_slice(&bytes[offset..end]);
    Ok(u64::from_le_bytes(word))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_start() -> Start {
        Start {
            stack_pointer: 0x7fff_ffff_f000,
            entry_point: 0x0040_1000,
            at_phdr: 0x0040_0040,
            at_phent: 56,
            at_phnum: 4,
            at_entry: 0x0040_1000,
            at_execfn: 0x7fff_ffff_e000,
        }
    }

    fn sample_mmap() -> Mmap {
        Mmap {
            addr: 0x0040_0000,
            length: 0x1000,
            prot: 5,
            offset: 0x2000,
            clear_length: 0x10,
        }
    }

    fn all_statements() -> Vec<LoadStatement> {
        vec![
            LoadStatement::OpenNext(Open { string_address: 1 }),
            LoadStatement::Open(Open {
                string_address: 0xdead_beef,
            }),
            LoadStatement::MmapFile(sample_mmap()),
            LoadStatement::MmapAnon(sample_mmap()),
            LoadStatement::MakeStackExec(MakeStackExec { start: 0x7fff_e000 }),
            LoadStatement::StartTraced(sample_start()),
            LoadStatement::Start(sample_start()),
        ]
    }

    #[test]
    fn action_values_match_the_c_header() {
        assert_eq!(LOAD_ACTION_OPEN_NEXT, 0);
        assert_eq!(LOAD_ACTION_OPEN, 1);
        assert_eq!(LOAD_ACTION_MMAP_FILE, 2);
        assert_eq!(LOAD_ACTION_MMAP_ANON, 3);
        assert_eq!(LOAD_ACTION_MAKE_STACK_EXEC, 4);
        assert_eq!(LOAD_ACTION_START_TRACED, 5);
        assert_eq!(LOAD_ACTION_START, 6);
        let actions: Vec<u32> = all_statements().iter().map(LoadStatement::action).collect();
        assert_eq!(actions, vec![0, 1, 2, 3, 4, 5, 6]);
    }

    #[test]
    fn round_trips_each_action_in_both_word_sizes() {
        for word_size in [4, 8] {
            for statement in all_statements() {
                let bytes = statement.encode(word_size);
                assert_eq!(bytes.len(), statement.size(word_size));
                let (decoded, consumed) = LoadStatement::decode(&bytes, word_size).unwrap();
                assert_eq!(consumed, bytes.len());
                if word_size == 8 {
                    assert_eq!(decoded, statement, "word size {word_size}");
                } else {
                    // 32-bit words truncate the fields, as the C cast does.
                    assert_eq!(decoded.action(), statement.action());
                }
            }
        }
    }

    #[test]
    fn round_trips_small_values_in_32_bit_words() {
        let statements = [
            LoadStatement::Open(Open {
                string_address: 0x1234,
            }),
            LoadStatement::MmapFile(Mmap {
                addr: 0x1000,
                length: 0x200,
                prot: 7,
                offset: 0x40,
                clear_length: 0,
            }),
            LoadStatement::MakeStackExec(MakeStackExec { start: 0x8000 }),
            LoadStatement::Start(Start {
                stack_pointer: 0xff00,
                entry_point: 0x1000,
                at_phdr: 0x1000,
                at_phent: 32,
                at_phnum: 3,
                at_entry: 0x1000,
                at_execfn: 0xfe00,
            }),
        ];
        for statement in statements {
            let bytes = statement.encode(4);
            let (decoded, consumed) = LoadStatement::decode(&bytes, 4).unwrap();
            assert_eq!(consumed, bytes.len());
            assert_eq!(decoded, statement);
        }
    }

    #[test]
    fn sizes_for_32_and_64_bit_words() {
        // LOAD_STATEMENT_SIZE = sizeof(action) + sizeof(payload member).
        let cases = [
            (LoadStatement::Open(Open { string_address: 0 }), 2),
            (LoadStatement::OpenNext(Open { string_address: 0 }), 2),
            (LoadStatement::MmapFile(sample_mmap()), 6),
            (LoadStatement::MmapAnon(sample_mmap()), 6),
            (LoadStatement::MakeStackExec(MakeStackExec { start: 0 }), 2),
            (LoadStatement::StartTraced(sample_start()), 8),
            (LoadStatement::Start(sample_start()), 8),
        ];
        for (statement, words) in cases {
            assert_eq!(statement.size(4), words * 4);
            assert_eq!(statement.size(8), words * 8);
        }
    }

    #[test]
    fn encode_layout_is_action_then_payload_words() {
        let statement = LoadStatement::MmapFile(Mmap {
            addr: 0x11,
            length: 0x22,
            prot: 0x33,
            offset: 0x44,
            clear_length: 0x55,
        });
        let mut expected = Vec::new();
        for word in [2u32, 0x11, 0x22, 0x33, 0x44, 0x55] {
            expected.extend_from_slice(&word.to_le_bytes());
        }
        assert_eq!(statement.encode(4), expected);
    }

    #[test]
    fn decodes_a_script_of_several_statements() {
        let script = [
            LoadStatement::Open(Open {
                string_address: 0x1000,
            }),
            LoadStatement::MmapFile(sample_mmap()),
            LoadStatement::OpenNext(Open {
                string_address: 0x2000,
            }),
            LoadStatement::MmapAnon(sample_mmap()),
            LoadStatement::MakeStackExec(MakeStackExec { start: 0x9000 }),
            LoadStatement::StartTraced(sample_start()),
        ];
        let mut bytes = Vec::new();
        for statement in script {
            bytes.extend(statement.encode(8));
        }
        let mut offset = 0;
        let mut decoded = Vec::new();
        while offset < bytes.len() {
            let (statement, consumed) = LoadStatement::decode(&bytes[offset..], 8).unwrap();
            decoded.push(statement);
            offset += consumed;
        }
        assert_eq!(offset, bytes.len());
        assert_eq!(decoded, script);
    }

    #[test]
    fn truncated_input_is_an_error() {
        for word_size in [4, 8] {
            for statement in all_statements() {
                let bytes = statement.encode(word_size);
                for length in 0..bytes.len() {
                    let error = LoadStatement::decode(&bytes[..length], word_size).unwrap_err();
                    // The action word comes first: without it, that is what
                    // is reported missing; after it, the whole statement.
                    let needed = if length < word_size {
                        word_size
                    } else {
                        bytes.len()
                    };
                    assert_eq!(
                        error,
                        DecodeError::Truncated {
                            needed,
                            available: length
                        },
                        "{statement:?} cut to {length} of {word_size}-byte words"
                    );
                }
            }
        }
    }

    #[test]
    fn a_missing_action_word_is_truncated() {
        assert_eq!(
            LoadStatement::decode(&[], 8),
            Err(DecodeError::Truncated {
                needed: 8,
                available: 0
            })
        );
    }

    #[test]
    fn unknown_actions_are_errors() {
        let mut bytes = 7u64.to_le_bytes().to_vec();
        bytes.extend([0u8; 8 * 7]);
        assert_eq!(
            LoadStatement::decode(&bytes, 8),
            Err(DecodeError::UnknownAction(7))
        );
        // An action word too large for the C action field.
        let too_large = (1u64 << 32 | 1).to_le_bytes();
        assert_eq!(
            LoadStatement::decode(&too_large, 8),
            Err(DecodeError::UnknownAction(1u64 << 32 | 1))
        );
    }

    #[test]
    fn bad_word_sizes_are_errors() {
        for word_size in [0, 1, 2, 3, 5, 6, 16] {
            assert_eq!(
                LoadStatement::decode(&[0u8; 64], word_size),
                Err(DecodeError::BadWordSize(word_size))
            );
        }
    }

    #[test]
    fn a_word_is_the_low_half_of_the_64_bit_word() {
        // The 32on64 conversion: ((uint32_t *) buffer)[i] = ((uint64_t *) buffer)[i].
        let statement = LoadStatement::Start(sample_start());
        let wide = statement.encode(8);
        let narrow = statement.encode(4);
        for (i, word) in narrow.chunks(4).enumerate() {
            let wide_word = u64::from_le_bytes(wide[i * 8..i * 8 + 8].try_into().unwrap());
            assert_eq!(
                u32::from_le_bytes(word.try_into().unwrap()),
                wide_word as u32
            );
        }
    }
}
