//! The Rust port of `syscall/heap.c`: the tracee's heap, emulated over a
//! regular memory mapping that PRoot grows with `mremap(2)` instead of
//! `brk(2)`, in safe Rust.
//!
//! The C functions take a `Tracee *` and peek/poke its registers, read the
//! mapping list of its load info and `set_sysnum()`. Here [`Tracee`] models
//! exactly the state they touch: the register banks, the modified syscall
//! number, the load info's last mapping (the BSS) and the [`Heap`].
//!
//! `heap_offset` is a global in the C, set on first use from
//! `sysconf(_SC_PAGE_SIZE)`; here it is a field of [`HeapState`], defaulting to
//! [`DEFAULT_HEAP_OFFSET`] (the C's 0x1000 fallback), so the address
//! computations can be tested with any page size.

#![forbid(unsafe_code)]

/// The C `word_t`: one machine word of a register.
pub type Word = u64;

/// The page size the C falls back to when `sysconf(_SC_PAGE_SIZE)` fails.
pub const DEFAULT_HEAP_OFFSET: Word = 0x1000;

/// `PROT_READ | PROT_WRITE` (`<sys/mman.h>`), on Linux.
pub const PROT_READ_WRITE: Word = 0x1 | 0x2;
/// `MAP_PRIVATE | MAP_ANONYMOUS` (`<sys/mman.h>`), on Linux.
pub const MAP_PRIVATE_ANONYMOUS: Word = 0x02 | 0x20;

/// The C `Reg` (`tracee/reg.h`), the registers `heap.c` peeks and pokes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
pub enum Reg {
    SysArgNum = 0,
    SysArg1,
    SysArg2,
    SysArg3,
    SysArg4,
    SysArg5,
    SysArg6,
    SysArgResult,
    StackPointer,
    InstrPointer,
    RtldFini,
    StateFlags,
    UserArg1,
}

impl Reg {
    /// Every register, in the C enum's order.
    pub const ALL: [Reg; 13] = [
        Reg::SysArgNum,
        Reg::SysArg1,
        Reg::SysArg2,
        Reg::SysArg3,
        Reg::SysArg4,
        Reg::SysArg5,
        Reg::SysArg6,
        Reg::SysArgResult,
        Reg::StackPointer,
        Reg::InstrPointer,
        Reg::RtldFini,
        Reg::StateFlags,
        Reg::UserArg1,
    ];

    /// `SYSARG_<n>` for `1 <= n <= 6`.
    pub fn sysarg(number: usize) -> Reg {
        assert!((1..=6).contains(&number));
        Reg::ALL[number]
    }
}

/// The C `RegVersion` (`tracee/tracee.h`): one register bank of the tracee.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
pub enum RegVersion {
    Current = 0,
    Original = 1,
    Modified = 2,
    OriginalSeccompRewrite = 3,
}

/// One register bank, `struct user_regs_struct _regs[NB_REG_VERSION]` reduced
/// to the registers `Reg` names.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Registers {
    values: [Word; Reg::ALL.len()],
}

impl Registers {
    /// `peek_reg(tracee, version, reg)` on one bank.
    pub fn get(&self, reg: Reg) -> Word {
        self.values[reg as usize]
    }

    /// The write side of `poke_reg(tracee, reg, value)` on one bank.
    pub fn set(&mut self, reg: Reg, value: Word) {
        self.values[reg as usize] = value;
    }
}

/// The neutral `Sysnum` values `heap.c` compares the modified syscall number
/// with. The C names them `PR_void`, `PR_mmap`, `PR_mmap2`, `PR_mremap` and
/// `PR_brk`; they are the first entries of `sysnums.list` after `PR_void`,
/// whose indexes every crate of this tree shares (see `sysnum-rs`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sysnum {
    /// `PR_void`: no syscall.
    Void,
    /// `PR_mmap`.
    Mmap,
    /// `PR_mmap2`.
    Mmap2,
    /// `PR_mremap`.
    Mremap,
    /// `PR_brk`.
    Brk,
    /// Any other neutral syscall.
    Other,
}

/// The C `Heap` (`tracee/tracee.h`): the emulated heap mapping.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Heap {
    /// Start of the heap in the tracee, 0 while not mapped yet.
    pub base: Word,
    /// Current size of the heap (the mapping is `size + heap_offset` long).
    pub size: Word,
    /// Set once a suspicious `brk(2)` turned out to be legit.
    pub disabled: bool,
}

/// One `Mapping` of the C (`execve/execve.h`), reduced to the fields used.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mapping {
    /// Start address of the mapping.
    pub addr: Word,
    /// Length of the mapping.
    pub length: Word,
}

/// The state of the C `Tracee` that `heap.c` reads and writes.
#[derive(Clone, Debug)]
pub struct Tracee {
    /// The ABI index, as `get_abi()` returns it (0: default, 1: ABI_2).
    pub abi: i32,
    /// `_regs[NB_REG_VERSION]`.
    pub regs: [Registers; 4],
    /// `get_sysnum(tracee, MODIFIED)`, the syscall the enter stage chose.
    pub modified_sysnum: Sysnum,
    /// `tracee->load_info->mappings`, in order: the last one is the BSS.
    pub mappings: Vec<Mapping>,
    /// `tracee->heap`.
    pub heap: Heap,
    /// `tracee->verbose`.
    pub verbose: i32,
}

impl Tracee {
    /// A tracee with zeroed registers, no mapping and an empty heap.
    pub fn new(abi: i32) -> Tracee {
        Tracee {
            abi,
            regs: [Registers::default(); 4],
            modified_sysnum: Sysnum::Other,
            mappings: Vec::new(),
            heap: Heap::default(),
            verbose: 0,
        }
    }

    /// `peek_reg(tracee, version, reg)`.
    pub fn peek_reg(&self, version: RegVersion, reg: Reg) -> Word {
        self.regs[version as usize].get(reg)
    }

    /// `poke_reg(tracee, reg, value)`: writes the CURRENT bank.
    pub fn poke_reg(&mut self, reg: Reg, value: Word) {
        self.regs[RegVersion::Current as usize].set(reg, value);
    }

    /// `set_sysnum(tracee, sysnum)`: records the neutral number the enter
    /// stage chose (the C detranslates it into `SYSARG_NUM`; the exit stage
    /// reads it back with `get_sysnum(tracee, MODIFIED)`).
    pub fn set_sysnum(&mut self, sysnum: Sysnum) {
        self.modified_sysnum = sysnum;
    }
}

/// The `heap_offset` global of the C, plus the tracee it applies to.
#[derive(Clone, Debug)]
pub struct HeapState {
    /// `heap_offset`: the page size, 0 while unknown (the C global).
    pub heap_offset: Word,
    /// What `sysconf(_SC_PAGE_SIZE)` answers here, injected so the address
    /// computations are testable.
    pub page_size: Option<Word>,
    /// Whether the ABI has `mmap2(2)`: `detranslate_sysnum(get_abi(tracee),
    /// PR_mmap2) != SYSCALL_AVOIDER`. The C prefers it when it has one.
    pub mmap2_available: bool,
    /// The tracee.
    pub tracee: Tracee,
}

impl HeapState {
    /// A fresh state for `tracee`: `heap_offset` unknown, as the C global.
    pub fn new(tracee: Tracee) -> HeapState {
        HeapState {
            heap_offset: 0,
            page_size: None,
            mmap2_available: true,
            tracee,
        }
    }

    /// The C's lazy initialisation of `heap_offset`:
    /// ```c
    /// heap_offset = sysconf(_SC_PAGE_SIZE);
    /// if ((int) heap_offset <= 0)
    ///     heap_offset = 0x1000;
    /// ```
    /// The `(int)` cast models a page size that does not fit an int as
    /// negative, hence the fallback.
    fn ensure_offset(&mut self) {
        if self.heap_offset != 0 {
            return;
        }
        self.heap_offset = match self.page_size {
            Some(size) if (size as i32) > 0 => size,
            _ => DEFAULT_HEAP_OFFSET,
        };
    }
}

/// Port of `void translate_brk_enter(Tracee *)`: turn the tracee's `brk(2)`
/// into the `mmap(2)`/`mremap(2)` that resizes the emulated heap, or into
/// `PR_void` when the new break is below the heap.
pub fn translate_brk_enter(state: &mut HeapState) {
    if state.tracee.heap.disabled {
        return;
    }

    state.ensure_offset();
    let heap_offset = state.heap_offset;
    let mmap2_available = state.mmap2_available;
    let tracee = &mut state.tracee;

    let new_brk_address = tracee.peek_reg(RegVersion::Current, Reg::SysArg1);

    // Allocate a new mapping for the emulated heap.
    if tracee.heap.base == 0 {
        // From PRoot's point-of-view this is the first time this tracee
        // calls brk(2), although an address was specified: likely a child
        // that has not execed yet (seccomp filters call malloc first).
        if new_brk_address != 0 {
            // The C only warns, at verbose > 0: "process %d is doing
            // suspicious brk()". It returns without changing the syscall.
            return;
        }

        // Put the heap right after the BSS: bss->addr + bss->length is
        // already page aligned (add_mapping() in execve/enter.c).
        // The C indexes the last mapping of load_info: it has at least
        // one (the executable itself), nothing is done without one.
        let Some(bss) = tracee.mappings.last().copied() else {
            return;
        };
        let new_brk_address = bss.addr.wrapping_add(bss.length);

        // I don't understand yet why mmap(2) fails (EFAULT) on
        // architectures that also have mmap2(2); the C prefers mmap2
        // unless its detranslation is SYSCALL_AVOIDER.
        tracee.set_sysnum(if mmap2_available {
            Sysnum::Mmap2
        } else {
            Sysnum::Mmap
        });
        tracee.poke_reg(Reg::SysArg1, new_brk_address); // address
        tracee.poke_reg(Reg::SysArg2, heap_offset); // length
        tracee.poke_reg(Reg::SysArg3, PROT_READ_WRITE); // prot
        tracee.poke_reg(Reg::SysArg4, MAP_PRIVATE_ANONYMOUS); // flags
        tracee.poke_reg(Reg::SysArg5, Word::MAX); // fd: -1
        tracee.poke_reg(Reg::SysArg6, 0); // offset

        return;
    }

    // The size of the heap can't be negative.
    if new_brk_address < tracee.heap.base {
        tracee.set_sysnum(Sysnum::Void);
        return;
    }

    let new_heap_size = new_brk_address - tracee.heap.base;
    let old_heap_size = tracee.heap.size;

    // Actually resizing.
    tracee.set_sysnum(Sysnum::Mremap);
    tracee.poke_reg(Reg::SysArg1, tracee.heap.base - heap_offset); // old_address
    tracee.poke_reg(Reg::SysArg2, old_heap_size + heap_offset); // old_size
    tracee.poke_reg(Reg::SysArg3, new_heap_size + heap_offset); // new_size
    tracee.poke_reg(Reg::SysArg4, 0); // flags
    tracee.poke_reg(Reg::SysArg5, 0); // new_address
}

/// Port of `void translate_brk_exit(Tracee *)`: fold the result of the
/// `mmap`/`mremap`/`brk` back into the heap and answer the tracee's `brk(2)`
/// with the new break.
pub fn translate_brk_exit(state: &mut HeapState) {
    let heap_offset = state.heap_offset;
    let tracee = &mut state.tracee;

    if tracee.heap.disabled {
        return;
    }

    assert!(heap_offset > 0);

    let sysnum = tracee.modified_sysnum;
    let result = tracee.peek_reg(RegVersion::Current, Reg::SysArgResult);
    // The C casts to int: the result of a failed syscall is -errno.
    let tracee_errno = result as i32;

    match sysnum {
        Sysnum::Void => {
            tracee.poke_reg(
                Reg::SysArgResult,
                tracee.heap.base.wrapping_add(tracee.heap.size),
            );
        }

        Sysnum::Mmap | Sysnum::Mmap2 => {
            // On error, mmap(2) returns -errno (the last 4k is reserved for
            // this), whereas brk(2) returns the previous value.
            if tracee_errno < 0 && tracee_errno > -4096 {
                tracee.poke_reg(Reg::SysArgResult, 0);
                return;
            }

            tracee.heap.base = result.wrapping_add(heap_offset);
            tracee.heap.size = 0;

            tracee.poke_reg(
                Reg::SysArgResult,
                tracee.heap.base.wrapping_add(tracee.heap.size),
            );
        }

        Sysnum::Mremap => {
            // On error, mremap(2) returns -errno, whereas brk(2) returns the
            // previous value.
            if (tracee_errno < 0 && tracee_errno > -4096)
                || tracee.heap.base != result.wrapping_add(heap_offset)
            {
                tracee.poke_reg(
                    Reg::SysArgResult,
                    tracee.heap.base.wrapping_add(tracee.heap.size),
                );
                return;
            }

            tracee.heap.size = tracee.peek_reg(RegVersion::Modified, Reg::SysArg3) - heap_offset;

            tracee.poke_reg(
                Reg::SysArgResult,
                tracee.heap.base.wrapping_add(tracee.heap.size),
            );
        }

        Sysnum::Brk => {
            // Is it confirmed that this suspicious call to brk(2) is
            // actually legit?
            if result == tracee.peek_reg(RegVersion::Original, Reg::SysArg1) {
                tracee.heap.disabled = true;
            }
        }

        Sysnum::Other => {
            // The C asserts(0).
            panic!("translate_brk_exit called for another syscall");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state() -> HeapState {
        let mut state = HeapState::new(Tracee::new(0));
        state.page_size = Some(DEFAULT_HEAP_OFFSET);
        state.heap_offset = DEFAULT_HEAP_OFFSET;
        state.tracee.mappings = vec![
            Mapping {
                addr: 0x1000,
                length: 0x1000,
            },
            Mapping {
                addr: 0x400000,
                length: 0x2000, // the BSS: its end is page aligned
            },
        ];
        state
    }

    #[test]
    fn without_mmap2_the_heap_uses_mmap() {
        let mut state = state();
        state.mmap2_available = false;
        state.tracee.poke_reg(Reg::SysArg1, 0);

        translate_brk_enter(&mut state);

        assert_eq!(state.tracee.modified_sysnum, Sysnum::Mmap);
    }

    #[test]
    fn first_brk_maps_the_heap_after_the_bss() {
        let mut state = state();
        state.tracee.poke_reg(Reg::SysArg1, 0);

        translate_brk_enter(&mut state);

        assert_eq!(state.tracee.modified_sysnum, Sysnum::Mmap2);
        assert_eq!(
            state.tracee.peek_reg(RegVersion::Current, Reg::SysArg1),
            0x402000
        );
        assert_eq!(
            state.tracee.peek_reg(RegVersion::Current, Reg::SysArg2),
            0x1000
        );
        assert_eq!(
            state.tracee.peek_reg(RegVersion::Current, Reg::SysArg3),
            PROT_READ_WRITE
        );
        assert_eq!(
            state.tracee.peek_reg(RegVersion::Current, Reg::SysArg4),
            MAP_PRIVATE_ANONYMOUS
        );
        assert_eq!(
            state.tracee.peek_reg(RegVersion::Current, Reg::SysArg5),
            Word::MAX
        );
        assert_eq!(state.tracee.peek_reg(RegVersion::Current, Reg::SysArg6), 0);
    }

    #[test]
    fn the_page_size_is_the_initial_delta() {
        let mut state = HeapState::new(Tracee::new(0));
        state.page_size = Some(0x4000);
        state.tracee.mappings = vec![Mapping {
            addr: 0x10000,
            length: 0x4000,
        }];
        state.tracee.poke_reg(Reg::SysArg1, 0);

        translate_brk_enter(&mut state);

        assert_eq!(state.heap_offset, 0x4000);
        assert_eq!(
            state.tracee.peek_reg(RegVersion::Current, Reg::SysArg1),
            0x14000
        );
        assert_eq!(
            state.tracee.peek_reg(RegVersion::Current, Reg::SysArg2),
            0x4000
        );
    }

    #[test]
    fn a_failed_page_size_keeps_the_fallback() {
        let mut state = HeapState::new(Tracee::new(0));
        state.tracee.mappings = vec![Mapping::default()];
        state.tracee.poke_reg(Reg::SysArg1, 0);

        // sysconf() failed.
        state.page_size = None;
        translate_brk_enter(&mut state);
        assert_eq!(state.heap_offset, DEFAULT_HEAP_OFFSET);

        // sysconf() answered 0.
        let mut state = HeapState::new(Tracee::new(0));
        state.tracee.mappings = vec![Mapping::default()];
        state.tracee.poke_reg(Reg::SysArg1, 0);
        state.page_size = Some(0);
        translate_brk_enter(&mut state);
        assert_eq!(state.heap_offset, DEFAULT_HEAP_OFFSET);

        // The (int) cast is negative: the C falls back too.
        let mut state = HeapState::new(Tracee::new(0));
        state.tracee.mappings = vec![Mapping::default()];
        state.tracee.poke_reg(Reg::SysArg1, 0);
        state.page_size = Some(0x1_0000_0000);
        translate_brk_enter(&mut state);
        assert_eq!(state.heap_offset, DEFAULT_HEAP_OFFSET);
    }

    #[test]
    fn a_suspicious_first_brk_is_left_alone() {
        let mut state = state();
        state.tracee.poke_reg(Reg::SysArg1, 0x500000);
        translate_brk_enter(&mut state);
        // No syscall change, registers untouched.
        assert_eq!(state.tracee.modified_sysnum, Sysnum::Other);
        assert_eq!(
            state.tracee.peek_reg(RegVersion::Current, Reg::SysArg1),
            0x500000
        );
    }

    #[test]
    fn growing_the_heap_mremaps_the_whole_mapping() {
        let mut state = state();
        state.tracee.heap = Heap {
            base: 0x500000,
            size: 0x1000,
            disabled: false,
        };
        state.tracee.poke_reg(Reg::SysArg1, 0x502000);

        translate_brk_enter(&mut state);

        assert_eq!(state.tracee.modified_sysnum, Sysnum::Mremap);
        // old_address is base - heap_offset: the first page is discarded.
        assert_eq!(
            state.tracee.peek_reg(RegVersion::Current, Reg::SysArg1),
            0x4ff000
        );
        assert_eq!(
            state.tracee.peek_reg(RegVersion::Current, Reg::SysArg2),
            0x2000
        );
        assert_eq!(
            state.tracee.peek_reg(RegVersion::Current, Reg::SysArg3),
            0x3000
        );
        assert_eq!(state.tracee.peek_reg(RegVersion::Current, Reg::SysArg4), 0);
        assert_eq!(state.tracee.peek_reg(RegVersion::Current, Reg::SysArg5), 0);
    }

    #[test]
    fn shrinking_below_the_base_voids_the_syscall() {
        let mut state = state();
        state.tracee.heap = Heap {
            base: 0x500000,
            size: 0x1000,
            disabled: false,
        };
        state.tracee.poke_reg(Reg::SysArg1, 0x4ff000);
        translate_brk_enter(&mut state);
        assert_eq!(state.tracee.modified_sysnum, Sysnum::Void);
    }

    #[test]
    fn a_disabled_heap_is_not_translated() {
        let mut state = state();
        state.tracee.heap.disabled = true;
        state.tracee.poke_reg(Reg::SysArg1, 0x1234);
        translate_brk_enter(&mut state);
        assert_eq!(state.tracee.modified_sysnum, Sysnum::Other);

        state.tracee.modified_sysnum = Sysnum::Mmap;
        state.tracee.poke_reg(Reg::SysArgResult, 0x900000);
        translate_brk_exit(&mut state);
        assert_eq!(state.tracee.heap.base, 0);
        assert_eq!(
            state
                .tracee
                .peek_reg(RegVersion::Current, Reg::SysArgResult),
            0x900000
        );
    }

    #[test]
    fn mmap_sets_the_base_and_answers_the_old_break() {
        let mut state = state();
        state.tracee.modified_sysnum = Sysnum::Mmap;
        state.tracee.poke_reg(Reg::SysArgResult, 0x700000);

        translate_brk_exit(&mut state);

        assert_eq!(state.tracee.heap.base, 0x701000);
        assert_eq!(state.tracee.heap.size, 0);
        assert_eq!(
            state
                .tracee
                .peek_reg(RegVersion::Current, Reg::SysArgResult),
            0x701000
        );
    }

    #[test]
    fn mmap2_is_handled_like_mmap() {
        let mut state = state();
        state.tracee.modified_sysnum = Sysnum::Mmap2;
        state.tracee.poke_reg(Reg::SysArgResult, 0x700000);
        translate_brk_exit(&mut state);
        assert_eq!(state.tracee.heap.base, 0x701000);
    }

    #[test]
    fn a_failed_mmap_answers_zero() {
        let mut state = state();
        state.tracee.modified_sysnum = Sysnum::Mmap;
        // -ENOMEM encoded as a word.
        state.tracee.poke_reg(Reg::SysArgResult, (-12i64) as Word);

        translate_brk_exit(&mut state);

        assert_eq!(state.tracee.heap.base, 0);
        assert_eq!(
            state
                .tracee
                .peek_reg(RegVersion::Current, Reg::SysArgResult),
            0
        );
    }

    #[test]
    fn mremap_updates_the_size_from_the_new_size_argument() {
        let mut state = state();
        state.tracee.heap = Heap {
            base: 0x701000,
            size: 0x1000,
            disabled: false,
        };
        state.tracee.modified_sysnum = Sysnum::Mremap;
        state.tracee.poke_reg(Reg::SysArgResult, 0x700000);
        state.tracee.regs[RegVersion::Modified as usize].set(Reg::SysArg3, 0x3000);

        translate_brk_exit(&mut state);

        assert_eq!(state.tracee.heap.size, 0x2000);
        assert_eq!(
            state
                .tracee
                .peek_reg(RegVersion::Current, Reg::SysArgResult),
            0x703000
        );
    }

    #[test]
    fn a_failed_mremap_answers_the_old_break() {
        let mut state = state();
        state.tracee.heap = Heap {
            base: 0x701000,
            size: 0x1000,
            disabled: false,
        };
        state.tracee.modified_sysnum = Sysnum::Mremap;
        state.tracee.poke_reg(Reg::SysArgResult, (-12i64) as Word);

        translate_brk_exit(&mut state);

        assert_eq!(state.tracee.heap.size, 0x1000);
        assert_eq!(
            state
                .tracee
                .peek_reg(RegVersion::Current, Reg::SysArgResult),
            0x702000
        );
    }

    #[test]
    fn a_mremap_that_moved_answers_the_old_break() {
        let mut state = state();
        state.tracee.heap = Heap {
            base: 0x701000,
            size: 0x1000,
            disabled: false,
        };
        state.tracee.modified_sysnum = Sysnum::Mremap;
        // A different address than base - heap_offset.
        state.tracee.poke_reg(Reg::SysArgResult, 0x900000);
        state.tracee.regs[RegVersion::Modified as usize].set(Reg::SysArg3, 0x5000);

        translate_brk_exit(&mut state);

        assert_eq!(state.tracee.heap.size, 0x1000);
        assert_eq!(
            state
                .tracee
                .peek_reg(RegVersion::Current, Reg::SysArgResult),
            0x702000
        );
    }

    #[test]
    fn a_legit_brk_disables_the_emulation() {
        let mut state = state();
        state.tracee.heap = Heap {
            base: 0x701000,
            size: 0x1000,
            disabled: false,
        };
        state.tracee.modified_sysnum = Sysnum::Brk;
        state.tracee.regs[RegVersion::Original as usize].set(Reg::SysArg1, 0x702000);
        state.tracee.poke_reg(Reg::SysArgResult, 0x702000);
        state.tracee.poke_reg(Reg::SysArg1, 0x999);

        translate_brk_exit(&mut state);

        assert!(state.tracee.heap.disabled);
        // The result is left to the kernel's brk(2).
        assert_eq!(
            state
                .tracee
                .peek_reg(RegVersion::Current, Reg::SysArgResult),
            0x702000
        );
    }

    #[test]
    fn a_suspicious_brk_stays_enabled() {
        let mut state = state();
        state.tracee.heap = Heap {
            base: 0x701000,
            size: 0x1000,
            disabled: false,
        };
        state.tracee.modified_sysnum = Sysnum::Brk;
        state.tracee.regs[RegVersion::Original as usize].set(Reg::SysArg1, 0x702000);
        state.tracee.poke_reg(Reg::SysArgResult, 0x123);

        translate_brk_exit(&mut state);

        assert!(!state.tracee.heap.disabled);
    }

    #[test]
    fn a_voided_brk_answers_the_current_break() {
        let mut state = state();
        state.tracee.heap = Heap {
            base: 0x701000,
            size: 0x1000,
            disabled: false,
        };
        state.tracee.modified_sysnum = Sysnum::Void;
        state.tracee.poke_reg(Reg::SysArgResult, 0xfffffffffffffff4);

        translate_brk_exit(&mut state);

        assert_eq!(
            state
                .tracee
                .peek_reg(RegVersion::Current, Reg::SysArgResult),
            0x702000
        );
    }

    #[test]
    #[should_panic]
    fn another_syscall_is_a_bug() {
        let mut state = state();
        state.tracee.modified_sysnum = Sysnum::Other;
        translate_brk_exit(&mut state);
    }
}
