//! Port of `proot/src/main/cpp/extension/ashmem_memfd/ashmem_memfd.c`:
//! emulate memfd_create(2) with /dev/ashmem, and make fstat() on an ashmem
//! descriptor report the memfd size.
//!
//! The C file is compiled only on Android/Bionic; here it is always
//! available, and [`detect_memfd_support`] is the only part that touches
//! the environment.

#![forbid(unsafe_code)]

use std::collections::BTreeMap;

use chain_rs::{register_chained_syscall, Tracee as ChainState};
use sysnum_rs::sysnum::Sysnum;

/// The path memfd_create is emulated with.
pub const ASHMEM_PATH: &str = "/dev/ashmem";
/// `ASHMEM_SET_SIZE` (linux/ashmem.h).
pub const ASHMEM_SET_SIZE: u64 = 0x4008_7703;
/// `ASHMEM_GET_SIZE` (linux/ashmem.h).
pub const ASHMEM_GET_SIZE: u64 = 0x4008_7704;
/// `MFD_CLOEXEC`.
pub const MFD_CLOEXEC: u64 = 0x0001;
/// `AT_FDCWD`.
pub const AT_FDCWD: u64 = (-100i64) as u64;
/// `O_RDWR | O_CLOEXEC`: the open flags of the emulated memfd.
pub const O_RDWR: u64 = 2;
/// `O_CLOEXEC`.
pub const O_CLOEXEC: u64 = 0o2000000;

/// The offset of `st_size` in `struct stat`, for the 64-bit layout (see
/// fix-symlink-size-rs).
pub const STAT_SIZE_OFFSET: u64 = 48;

/// The register numbers the C uses.
pub const SYSARG_1: u32 = 1;
/// The second argument.
pub const SYSARG_2: u32 = 2;
/// The third argument.
pub const SYSARG_3: u32 = 3;
/// The fourth argument.
pub const SYSARG_4: u32 = 4;
/// The syscall result.
pub const SYSARG_RESULT: u32 = 0;

/// The chain state (enum AshmemMemfdChainState).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum ChainStateKind {
    /// Nothing in flight.
    #[default]
    Idle,
    /// fstat was entered on an ashmem fd: its exit is inspected.
    StatEntered,
    /// The chained ioctl(ASHMEM_GET_SIZE) is running.
    StatChainedIoctl,
}

/// The extension's configuration (AshmemMemfdState).
#[derive(Clone, Debug, Default)]
pub struct AshmemMemfdState {
    /// `memfd_supported`: whether the host has memfd_create.
    pub memfd_supported: bool,
    /// `chain_state`.
    pub chain_state: ChainStateKind,
    /// `fd`: the ashmem descriptor being inspected.
    pub fd: i32,
    /// `addr`: where `st_size` lies in the tracee's stat buffer.
    pub addr: u64,
}

/// `detect_memfd_support()` without the fork: the environment override
/// (`PROOT_ASSUME_MEMFD_UNSUPPORTED`) is honoured, and the probe answer is
/// supplied by the caller (the C forks a child and tries memfd_create).
///
/// Returns 0 or 1, or -1 when the probe failed.
pub fn detect_memfd_support<V: AttemptMemfd>(
    vars: &BTreeMap<String, String>,
    probe: &mut V,
) -> i32 {
    if let Some(assume) = vars.get("PROOT_ASSUME_MEMFD_UNSUPPORTED") {
        if assume == "1" {
            return 0;
        }
        if assume == "0" {
            return 1;
        }
    }
    match probe.attempt_memfd_create("support_probe", 0) {
        Ok(fd) => {
            probe.close(fd);
            1
        }
        Err(_) => 0,
    }
}

/// What the memfd probe needs from the host: the C's child process.
pub trait AttemptMemfd {
    /// `syscall(__NR_memfd_create, name, flags)`: the descriptor, or -errno.
    fn attempt_memfd_create(&mut self, name: &str, flags: u64) -> Result<i32, i32>;
    /// `close(fd)`.
    fn close(&mut self, fd: i32);
}

/// What the extension needs from the C's `Tracee`.
pub trait AshmemTracee {
    /// `peek_reg(tracee, CURRENT, arg)`.
    fn peek_reg(&mut self, arg: u32) -> u64;
    /// `poke_reg(tracee, arg, value)`.
    fn poke_reg(&mut self, arg: u32, value: u64);
    /// `get_sysnum(tracee, CURRENT)`.
    fn get_sysnum(&mut self) -> i32;
    /// `set_sysnum(tracee, sysnum)`.
    fn set_sysnum(&mut self, sysnum: i32);
    /// `peek_word(tracee, addr)`: one word of the tracee's memory.
    fn peek_word(&mut self, addr: u64) -> u64;
    /// `poke_uint32(tracee, addr, value)`.
    fn poke_uint32(&mut self, addr: u64, value: u32);
    /// `set_sysarg_data(tracee, data, size, arg)`: write a buffer and point
    /// the argument at it.
    fn set_sysarg_data(&mut self, arg: u32, data: &[u8]);
    /// `readlink_proc_pid_fd(pid, fd, path)`: the host path of a descriptor.
    fn readlink_proc_pid_fd(&mut self, fd: i32) -> Result<Vec<u8>, i32>;
    /// `tracee->restart_how = PTRACE_SYSCALL`.
    fn restart_with_syscall(&mut self);
    /// `restart_syscall_after_seccomp(tracee)`.
    fn restart_syscall_after_seccomp(&mut self);
    /// `tracee->chain`, for register_chained_syscall().
    fn chain_state(&mut self) -> &mut ChainState;
}

/// `is_ashmem_fd(tracee, fd)`: whether the descriptor refers to /dev/ashmem.
pub fn is_ashmem_fd<T: AshmemTracee>(tracee: &mut T, fd: i32) -> bool {
    match tracee.readlink_proc_pid_fd(fd) {
        Ok(path) => path == ASHMEM_PATH.as_bytes(),
        Err(_) => false,
    }
}

/// `ashmem_memfd_handle_stat(extension, tracee, fd, stat_reg)`.
pub fn handle_stat<T: AshmemTracee>(
    state: &mut AshmemMemfdState,
    tracee: &mut T,
    fd: i32,
    stat_reg: u32,
) {
    if is_ashmem_fd(tracee, fd) {
        state.chain_state = ChainStateKind::StatEntered;
        state.fd = fd;
        state.addr = tracee.peek_reg(stat_reg) + STAT_SIZE_OFFSET;
        tracee.restart_with_syscall();
    }
}

/// `ashmem_memfd_handle_memfd_create(extension, tracee, from_sigsys)`.
///
/// Returns 0, or 2 when the seccomp restart means the caller must skip the
/// rest of the SIGSYS handling.
pub fn handle_memfd_create<T: AshmemTracee>(
    state: &mut AshmemMemfdState,
    tracee: &mut T,
    from_sigsys: bool,
) -> i32 {
    if !state.memfd_supported {
        let flags = tracee.peek_reg(SYSARG_2);
        tracee.set_sysnum(Sysnum::openat as i32);
        tracee.set_sysarg_data(SYSARG_2, b"/dev/ashmem\0");
        tracee.poke_reg(SYSARG_1, AT_FDCWD);
        tracee.poke_reg(
            SYSARG_3,
            O_RDWR
                | if flags & MFD_CLOEXEC != 0 {
                    O_CLOEXEC
                } else {
                    0
                },
        );
        tracee.poke_reg(SYSARG_4, 0);
        if from_sigsys {
            tracee.restart_syscall_after_seccomp();
            // Skip further processing (such as forcing the syscall result)
            // from the SIGSYS handler.
            return 2;
        }
    }
    0
}

/// `ashmem_memfd_handle_syscall(extension)`: at SYSCALL_ENTER_END.
pub fn handle_syscall<T: AshmemTracee>(state: &mut AshmemMemfdState, tracee: &mut T) {
    match tracee.get_sysnum() {
        sysnum if sysnum == Sysnum::memfd_create as i32 => {
            handle_memfd_create(state, tracee, false);
        }
        sysnum if sysnum == Sysnum::ftruncate as i32 || sysnum == Sysnum::ftruncate64 as i32 => {
            let fd = tracee.peek_reg(SYSARG_1) as i32;
            if is_ashmem_fd(tracee, fd) {
                tracee.set_sysnum(Sysnum::ioctl as i32);
                let size = tracee.peek_reg(SYSARG_2);
                tracee.poke_reg(SYSARG_3, size);
                tracee.poke_reg(SYSARG_2, ASHMEM_SET_SIZE);
            }
            // The C falls through to PR_fstat: handle the stat too.
            let fd = tracee.peek_reg(SYSARG_1) as i32;
            handle_stat(state, tracee, fd, SYSARG_2);
        }
        sysnum if sysnum == Sysnum::fstat as i32 => {
            let fd = tracee.peek_reg(SYSARG_1) as i32;
            handle_stat(state, tracee, fd, SYSARG_2);
        }
        sysnum if sysnum == Sysnum::fstatat64 as i32 => {
            let fd = tracee.peek_reg(SYSARG_1) as i32;
            if fd >= 0 {
                // Is the path argument an empty string?
                let path = tracee.peek_reg(SYSARG_2);
                if tracee.peek_word(path) & 0xff == 0 {
                    handle_stat(state, tracee, fd, SYSARG_3);
                }
            }
        }
        _ => {}
    }
}

/// `ashmem_memfd_handle_stat_exit(tracee, state)`: when fstat succeeded and
/// the size field is still 0, chain ioctl(fd, ASHMEM_GET_SIZE).
pub fn handle_stat_exit<T: AshmemTracee>(state: &mut AshmemMemfdState, tracee: &mut T) {
    if tracee.peek_reg(SYSARG_RESULT) != 0 || tracee.peek_word(state.addr) != 0 {
        state.chain_state = ChainStateKind::Idle;
        return;
    }
    let fd = state.fd;
    let _ = register_chained_syscall(
        tracee.chain_state(),
        Sysnum::ioctl,
        [fd as u64, ASHMEM_GET_SIZE, 0, 0, 0, 0],
    );
    state.chain_state = ChainStateKind::StatChainedIoctl;
}

/// The extension events (the C's `enum ExtensionEvent` names used here).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Event {
    /// Initialize the configuration.
    Initialization,
    /// Inheritance question.
    InheritParent,
    /// Initialize the child from the parent.
    InheritChild,
    /// After the syscall entry translation.
    SyscallEnterEnd,
    /// Before the syscall exit translation.
    SyscallExitStart,
    /// A SIGSYS was caught (seccomp).
    SigsysOcc,
    /// A chained syscall exited.
    SyscallChainedExit,
}

/// The filtered syscalls: memfd_create, ftruncate and fstat.
pub fn filtered_sysnums() -> Vec<(i32, bool)> {
    vec![
        (Sysnum::memfd_create as i32, false),
        (Sysnum::ftruncate as i32, false),
        (Sysnum::fstat as i32, false),
    ]
}

/// `ashmem_memfd_callback(extension, event, data1, data2)`: the dispatcher.
///
/// `parent` is the parent's state for INHERIT_CHILD; `memfd_probe` is used
/// at INITIALIZATION.
pub fn callback<T: AshmemTracee, V: AttemptMemfd>(
    state: &mut AshmemMemfdState,
    tracee: &mut T,
    event: Event,
    parent: Option<&AshmemMemfdState>,
    vars: &BTreeMap<String, String>,
    memfd_probe: &mut V,
) -> i32 {
    match event {
        Event::Initialization => {
            *state = AshmemMemfdState {
                memfd_supported: detect_memfd_support(vars, memfd_probe) != 0,
                ..AshmemMemfdState::default()
            };
            0
        }
        Event::InheritParent => 1,
        Event::InheritChild => {
            state.memfd_supported = parent.map(|parent| parent.memfd_supported).unwrap_or(false);
            0
        }
        Event::SyscallEnterEnd => {
            handle_syscall(state, tracee);
            0
        }
        Event::SyscallExitStart => {
            match state.chain_state {
                ChainStateKind::Idle | ChainStateKind::StatChainedIoctl => {}
                ChainStateKind::StatEntered => handle_stat_exit(state, tracee),
            }
            0
        }
        Event::SigsysOcc => {
            if tracee.get_sysnum() == Sysnum::memfd_create as i32 {
                return handle_memfd_create(state, tracee, true);
            }
            0
        }
        Event::SyscallChainedExit => {
            if state.chain_state == ChainStateKind::StatChainedIoctl {
                state.chain_state = ChainStateKind::Idle;
                let result = tracee.peek_reg(SYSARG_RESULT);
                let addr = state.addr;
                tracee.poke_uint32(addr, result as u32);
                tracee.poke_reg(SYSARG_RESULT, 0);
            }
            0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fake {
        registers: BTreeMap<u32, u64>,
        sysnum: i32,
        words: BTreeMap<u64, u64>,
        poked: Vec<(u64, u32)>,
        sysarg_data: Vec<(u32, Vec<u8>)>,
        fd_paths: BTreeMap<i32, Vec<u8>>,
        restarted: usize,
        seccomp_restarted: usize,
        state: ChainState,
    }

    impl AshmemTracee for Fake {
        fn peek_reg(&mut self, arg: u32) -> u64 {
            self.registers.get(&arg).copied().unwrap_or(0)
        }
        fn poke_reg(&mut self, arg: u32, value: u64) {
            self.registers.insert(arg, value);
        }
        fn get_sysnum(&mut self) -> i32 {
            self.sysnum
        }
        fn set_sysnum(&mut self, sysnum: i32) {
            self.sysnum = sysnum;
        }
        fn peek_word(&mut self, addr: u64) -> u64 {
            self.words.get(&addr).copied().unwrap_or(0)
        }
        fn poke_uint32(&mut self, addr: u64, value: u32) {
            self.poked.push((addr, value));
        }
        fn set_sysarg_data(&mut self, arg: u32, data: &[u8]) {
            self.sysarg_data.push((arg, data.to_vec()));
        }
        fn readlink_proc_pid_fd(&mut self, fd: i32) -> Result<Vec<u8>, i32> {
            self.fd_paths.get(&fd).cloned().ok_or(-9)
        }
        fn restart_with_syscall(&mut self) {
            self.restarted += 1;
        }
        fn restart_syscall_after_seccomp(&mut self) {
            self.seccomp_restarted += 1;
        }
        fn chain_state(&mut self) -> &mut ChainState {
            &mut self.state
        }
    }

    fn fake(sysnum: Sysnum) -> Fake {
        Fake {
            registers: BTreeMap::new(),
            sysnum: sysnum as i32,
            words: BTreeMap::new(),
            poked: Vec::new(),
            sysarg_data: Vec::new(),
            fd_paths: BTreeMap::new(),
            restarted: 0,
            seccomp_restarted: 0,
            state: ChainState::new(0),
        }
    }

    /// A probe that succeeds or fails.
    struct Probe {
        supported: bool,
        closed: Vec<i32>,
    }
    impl AttemptMemfd for Probe {
        fn attempt_memfd_create(&mut self, _name: &str, _flags: u64) -> Result<i32, i32> {
            if self.supported {
                Ok(7)
            } else {
                Err(-38)
            }
        }
        fn close(&mut self, fd: i32) {
            self.closed.push(fd);
        }
    }

    #[test]
    fn the_environment_can_force_the_probe() {
        let mut probe = Probe {
            supported: false,
            closed: vec![],
        };
        let mut vars = BTreeMap::new();
        vars.insert(
            "PROOT_ASSUME_MEMFD_UNSUPPORTED".to_string(),
            "0".to_string(),
        );
        assert_eq!(detect_memfd_support(&vars, &mut probe), 1);
        vars.insert(
            "PROOT_ASSUME_MEMFD_UNSUPPORTED".to_string(),
            "1".to_string(),
        );
        assert_eq!(detect_memfd_support(&vars, &mut probe), 0);
        // Anything else falls through to the probe.
        vars.insert(
            "PROOT_ASSUME_MEMFD_UNSUPPORTED".to_string(),
            "x".to_string(),
        );
        assert_eq!(detect_memfd_support(&vars, &mut probe), 0);
    }

    #[test]
    fn the_probe_closes_the_descriptor() {
        let mut probe = Probe {
            supported: true,
            closed: vec![],
        };
        assert_eq!(detect_memfd_support(&BTreeMap::new(), &mut probe), 1);
        assert_eq!(probe.closed, vec![7]);
    }

    #[test]
    fn an_ashmem_fd_is_recognized() {
        let mut tracee = fake(Sysnum::fstat);
        tracee.fd_paths.insert(3, b"/dev/ashmem".to_vec());
        assert!(is_ashmem_fd(&mut tracee, 3));
        tracee.fd_paths.insert(4, b"/dev/null".to_vec());
        assert!(!is_ashmem_fd(&mut tracee, 4));
        // A descriptor with no path: not ashmem.
        assert!(!is_ashmem_fd(&mut tracee, 9));
    }

    #[test]
    fn memfd_create_becomes_openat_without_support() {
        let mut state = AshmemMemfdState::default();
        let mut tracee = fake(Sysnum::memfd_create);
        tracee.registers.insert(SYSARG_2, MFD_CLOEXEC);
        assert_eq!(handle_memfd_create(&mut state, &mut tracee, false), 0);
        assert_eq!(tracee.sysnum, Sysnum::openat as i32);
        assert_eq!(
            tracee.sysarg_data,
            vec![(SYSARG_2, b"/dev/ashmem\0".to_vec())]
        );
        assert_eq!(tracee.registers[&SYSARG_1], AT_FDCWD);
        assert_eq!(tracee.registers[&SYSARG_3], O_RDWR | O_CLOEXEC);
        assert_eq!(tracee.registers[&SYSARG_4], 0);
    }

    #[test]
    fn memfd_create_is_kept_when_supported() {
        let mut state = AshmemMemfdState {
            memfd_supported: true,
            ..AshmemMemfdState::default()
        };
        let mut tracee = fake(Sysnum::memfd_create);
        assert_eq!(handle_memfd_create(&mut state, &mut tracee, false), 0);
        assert_eq!(tracee.sysnum, Sysnum::memfd_create as i32);
        assert!(tracee.sysarg_data.is_empty());
    }

    #[test]
    fn the_seccomp_case_restarts_and_skips() {
        let mut state = AshmemMemfdState::default();
        let mut tracee = fake(Sysnum::memfd_create);
        assert_eq!(handle_memfd_create(&mut state, &mut tracee, true), 2);
        assert_eq!(tracee.seccomp_restarted, 1);
    }

    #[test]
    fn ftruncate_on_ashmem_becomes_an_ioctl() {
        let mut state = AshmemMemfdState::default();
        let mut tracee = fake(Sysnum::ftruncate);
        tracee.fd_paths.insert(3, b"/dev/ashmem".to_vec());
        tracee.registers.insert(SYSARG_1, 3);
        tracee.registers.insert(SYSARG_2, 4096);
        handle_syscall(&mut state, &mut tracee);
        assert_eq!(tracee.sysnum, Sysnum::ioctl as i32);
        assert_eq!(tracee.registers[&SYSARG_3], 4096);
        assert_eq!(tracee.registers[&SYSARG_2], ASHMEM_SET_SIZE);
        // The C falls through to the stat handling of the same fd, with
        // SYSARG_2 as the stat register -- now holding ASHMEM_SET_SIZE, so
        // the address it computes is that value plus the field offset (the
        // C's quirk, kept).
        assert_eq!(state.chain_state, ChainStateKind::StatEntered);
        assert_eq!(state.fd, 3);
        assert_eq!(state.addr, ASHMEM_SET_SIZE + STAT_SIZE_OFFSET);
    }

    #[test]
    fn fstat_on_ashmem_is_followed() {
        let mut state = AshmemMemfdState::default();
        let mut tracee = fake(Sysnum::fstat);
        tracee.fd_paths.insert(5, b"/dev/ashmem".to_vec());
        tracee.registers.insert(SYSARG_1, 5);
        tracee.registers.insert(SYSARG_2, 0x2000);
        handle_syscall(&mut state, &mut tracee);
        assert_eq!(state.chain_state, ChainStateKind::StatEntered);
        assert_eq!(state.addr, 0x2000 + STAT_SIZE_OFFSET);
        assert_eq!(tracee.restarted, 1);

        // Not ashmem: nothing happens.
        let mut state = AshmemMemfdState::default();
        let mut tracee = fake(Sysnum::fstat);
        tracee.registers.insert(SYSARG_1, 5);
        handle_syscall(&mut state, &mut tracee);
        assert_eq!(state.chain_state, ChainStateKind::Idle);
    }

    #[test]
    fn fstatat64_requires_an_empty_path() {
        let mut state = AshmemMemfdState::default();
        let mut tracee = fake(Sysnum::fstatat64);
        tracee.fd_paths.insert(3, b"/dev/ashmem".to_vec());
        tracee.registers.insert(SYSARG_1, 3);
        tracee.registers.insert(SYSARG_2, 0x1000);
        tracee.registers.insert(SYSARG_3, 0x2000);
        // An empty string at 0x1000.
        tracee.words.insert(0x1000, 0);
        handle_syscall(&mut state, &mut tracee);
        assert_eq!(state.chain_state, ChainStateKind::StatEntered);
        assert_eq!(state.addr, 0x2000 + STAT_SIZE_OFFSET);

        // A non-empty path: nothing.
        let mut state = AshmemMemfdState::default();
        let mut tracee = fake(Sysnum::fstatat64);
        tracee.fd_paths.insert(3, b"/dev/ashmem".to_vec());
        tracee.registers.insert(SYSARG_1, 3);
        tracee.registers.insert(SYSARG_2, 0x1000);
        tracee.words.insert(0x1000, b'x' as u64);
        handle_syscall(&mut state, &mut tracee);
        assert_eq!(state.chain_state, ChainStateKind::Idle);
    }

    #[test]
    fn a_zero_size_chains_the_size_ioctl() {
        let mut state = AshmemMemfdState {
            chain_state: ChainStateKind::StatEntered,
            fd: 3,
            addr: 0x2000,
            ..AshmemMemfdState::default()
        };
        let mut tracee = fake(Sysnum::fstat);
        handle_stat_exit(&mut state, &mut tracee);
        assert_eq!(state.chain_state, ChainStateKind::StatChainedIoctl);
        let chained = tracee.state.chain.syscalls.as_ref().unwrap();
        assert_eq!(chained[0].sysnum, Sysnum::ioctl);
        assert_eq!(chained[0].sysargs[0], 3);
        assert_eq!(chained[0].sysargs[1], ASHMEM_GET_SIZE);
    }

    #[test]
    fn a_nonzero_size_stops_the_chain() {
        let mut state = AshmemMemfdState {
            chain_state: ChainStateKind::StatEntered,
            fd: 3,
            addr: 0x2000,
            ..AshmemMemfdState::default()
        };
        let mut tracee = fake(Sysnum::fstat);
        tracee.words.insert(0x2000, 4096);
        handle_stat_exit(&mut state, &mut tracee);
        assert_eq!(state.chain_state, ChainStateKind::Idle);
        assert!(tracee.state.chain.syscalls.is_none());
    }

    #[test]
    fn the_chained_result_fills_the_stat() {
        let mut state = AshmemMemfdState {
            chain_state: ChainStateKind::StatChainedIoctl,
            addr: 0x2000,
            ..AshmemMemfdState::default()
        };
        let mut tracee = fake(Sysnum::ioctl);
        tracee.registers.insert(SYSARG_RESULT, 8192);
        assert_eq!(
            callback(
                &mut state,
                &mut tracee,
                Event::SyscallChainedExit,
                None,
                &BTreeMap::new(),
                &mut Probe {
                    supported: false,
                    closed: vec![]
                },
            ),
            0
        );
        assert_eq!(state.chain_state, ChainStateKind::Idle);
        assert_eq!(tracee.poked, vec![(0x2000, 8192)]);
        assert_eq!(tracee.registers[&SYSARG_RESULT], 0);
    }

    #[test]
    fn the_callback_initializes_and_inherits() {
        let mut state = AshmemMemfdState::default();
        let mut tracee = fake(Sysnum::fstat);
        let mut vars = BTreeMap::new();
        vars.insert(
            "PROOT_ASSUME_MEMFD_UNSUPPORTED".to_string(),
            "1".to_string(),
        );
        assert_eq!(
            callback(
                &mut state,
                &mut tracee,
                Event::Initialization,
                None,
                &vars,
                &mut Probe {
                    supported: true,
                    closed: vec![]
                }
            ),
            0
        );
        assert!(!state.memfd_supported);
        assert_eq!(
            callback(
                &mut state,
                &mut tracee,
                Event::InheritParent,
                None,
                &vars,
                &mut Probe {
                    supported: true,
                    closed: vec![]
                }
            ),
            1
        );
        let parent = AshmemMemfdState {
            memfd_supported: true,
            ..AshmemMemfdState::default()
        };
        let mut child = AshmemMemfdState::default();
        callback(
            &mut child,
            &mut tracee,
            Event::InheritChild,
            Some(&parent),
            &vars,
            &mut Probe {
                supported: false,
                closed: vec![],
            },
        );
        assert!(child.memfd_supported);
    }
}
