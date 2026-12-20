//! Port of `proot/src/main/cpp/extension/sysvipc/sysvipc.c` and its
//! `sysvipc_internal.h` state: the extension's per-tracee configuration, the
//! wait/chained-syscall state machine, and the dispatcher.
//!
//! The syscall handlers live in [`msg`], [`sem`] and [`shm`]. The ipc
//! namespace is shared by every tracee of a process tree, so it is a
//! [`std::rc::Rc`] here where the C uses talloc references; the tracee list
//! the C walks as a global is reached through [`VipcHost::for_each_tracee`].

#![forbid(unsafe_code)]

pub mod msg;
pub mod sem;
pub mod shm;

#[cfg(test)]
pub(crate) mod test_support;

use std::collections::VecDeque;
use std::rc::Rc;

use chain_rs::Tracee as ChainState;
use sysnum_rs::sysnum::Sysnum;

/// The neutral syscall numbers the extension filters (`filtered_sysnums`).
pub fn filtered_sysnums() -> Vec<(Sysnum, bool)> {
    [
        Sysnum::msgget,
        Sysnum::msgsnd,
        Sysnum::msgrcv,
        Sysnum::msgctl,
        Sysnum::semget,
        Sysnum::semop,
        Sysnum::semtimedop,
        Sysnum::semctl,
        Sysnum::shmget,
        Sysnum::shmat,
        Sysnum::shmdt,
        Sysnum::shmctl,
    ]
    .into_iter()
    .map(|sysnum| (sysnum, false))
    .collect()
}

/// `enum SysVIpcWaitReason`.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum WaitReason {
    /// Nothing to wait for.
    #[default]
    NotWaiting,
    /// A msgrcv waits for a message.
    QueueRecv,
    /// A semop waits for a semaphore.
    Semop,
    /// A shmat waits for another tracee's shmat helper exchange.
    ShmatHelperBusy,
}

/// `enum SysVIpcWaitState`.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum WaitState {
    /// Nothing in flight.
    #[default]
    NotWaiting,
    /// The waiting syscall was restarted into ppoll, which was canceled.
    RestartedIntoPpollCanceled,
    /// The waiting syscall was restarted into ppoll.
    RestartedIntoPpoll,
    /// ppoll was entered.
    EnteredPpoll,
    /// ppoll was interrupted by the wake-up signal.
    SignaledPpoll,
    /// getpid was entered, to give the tracee a chance to run again.
    EnteredGetpid,
}

/// `enum SysVIpcChainState`.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Default)]
pub enum ChainStateKind {
    /// No chain in flight.
    #[default]
    NotChained,
    /// One chained syscall (shmdt's munmap).
    Single,
    /// shmat: the helper socket is being created.
    ShmatSocket,
    /// shmat: connect to the helper.
    ShmatConnect,
    /// shmat: recvmsg the descriptor.
    ShmatRecvmsg,
    /// shmat: mmap the shared memory.
    ShmatMmap,
    /// msgrcv: retry after a wake-up.
    MsgrcvRetry,
}

/// One message of a queue (`struct SysVIpcMsgQueueItem`).
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct MsgQueueItem {
    /// The message type.
    pub mtype: i64,
    /// The message text.
    pub mtext: Vec<u8>,
}

/// The `struct msqid_ds` fields the extension reads and answers.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct MsqidDs {
    /// `msg_perm.mode`.
    pub msg_perm_mode: u32,
    /// `msg_stime`.
    pub msg_stime: i64,
    /// `msg_rtime`.
    pub msg_rtime: i64,
    /// `msg_ctime`.
    pub msg_ctime: i64,
    /// `msg_cbytes`.
    pub msg_cbytes: u64,
    /// `msg_qnum`.
    pub msg_qnum: u64,
    /// `msg_qbytes`.
    pub msg_qbytes: u64,
    /// `msg_lspid`.
    pub msg_lspid: i32,
    /// `msg_lrpid`.
    pub msg_lrpid: i32,
}

/// `struct SysVIpcMsgQueue`.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct MsgQueue {
    /// The user key.
    pub key: i32,
    /// The generation, part of the id.
    pub generation: i16,
    /// Whether the slot is in use.
    pub valid: bool,
    /// The queued messages.
    pub items: VecDeque<MsgQueueItem>,
    /// The stats.
    pub stats: MsqidDs,
}

/// `struct SysVIpcSemaphore`.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Semaphore {
    /// The user key.
    pub key: i32,
    /// The generation, part of the id.
    pub generation: i16,
    /// Whether the slot is in use.
    pub valid: bool,
    /// The semaphore values.
    pub sems: Vec<u16>,
}

/// The `struct SysVIpcShmidDs` fields the extension keeps.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct ShmidDs {
    /// `shm_perm.mode`.
    pub shm_perm_mode: u32,
    /// `shm_perm.uid`.
    pub shm_perm_uid: u32,
    /// `shm_perm.gid`.
    pub shm_perm_gid: u32,
    /// `shm_perm.cuid`.
    pub shm_perm_cuid: u32,
    /// `shm_perm.cgid`.
    pub shm_perm_cgid: u32,
    /// `shm_segsz`.
    pub shm_segsz: usize,
    /// `shm_atime`.
    pub shm_atime: i64,
    /// `shm_dtime`.
    pub shm_dtime: i64,
    /// `shm_ctime`.
    pub shm_ctime: i64,
    /// `shm_cpid`.
    pub shm_cpid: i32,
    /// `shm_lpid`.
    pub shm_lpid: i32,
    /// `shm_nattch`.
    pub shm_nattch: u64,
}

/// `struct SysVIpcSharedMem`.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct SharedMem {
    /// The user key.
    pub key: i32,
    /// The generation, part of the id.
    pub generation: i16,
    /// Whether the slot is in use.
    pub valid: bool,
    /// Whether IPC_RMID waits for every mapping to be removed.
    pub rmid_pending: bool,
    /// The backing descriptor (-1 when none).
    pub fd: i32,
    /// The stats.
    pub stats: ShmidDs,
    /// The attached mappings, as indices in the namespace's map list, in
    /// the C's LIST order (newest first).
    pub mappings: Vec<usize>,
}

impl Default for SharedMem {
    fn default() -> Self {
        SharedMem {
            key: 0,
            generation: 0,
            valid: false,
            rmid_pending: false,
            fd: -1,
            stats: ShmidDs::default(),
            mappings: Vec::new(),
        }
    }
}

/// `struct SysVIpcSharedMemMap`: one attached region. The C stores it in two
/// lists at once (the segment's and the process's); here a namespace keeps
/// them by index and a process keeps the indices of its own.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct SharedMemMap {
    /// The address the region is mapped at (0 while pending).
    pub addr: u64,
    /// The size of the mapped region, 0 while scheduled in a chain.
    pub size: usize,
    /// The index of the shared memory in its namespace.
    pub shm_index: usize,
    /// The process that owns this mapping.
    pub process: i32,
}

/// `struct SysVIpcNamespace`: the arrays are 0-indexed, the ids 1-indexed.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Namespace {
    /// The message queues, `queues[id-1]`.
    pub queues: Vec<MsgQueue>,
    /// The semaphores.
    pub semaphores: Vec<Semaphore>,
    /// The shared memory segments.
    pub shms: Vec<SharedMem>,
    /// The attached mappings, indexed by [`SharedMem::mappings`].
    pub mappings: Vec<SharedMemMap>,
    /// Whether shm uses libandroid-shmem.
    pub shm_use_libandroid: bool,
}

/// `struct SysVIpcProcess`: the per-thread-group state.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Process {
    /// The thread group id.
    pub pgid: i32,
    /// The indices (in the namespace's mapping list) of this process's
    /// mappings, in the C's list order.
    pub mapped_shms: Vec<usize>,
}

/// `struct SysVIpcConfig`: the per-tracee state.
#[derive(Clone, Debug, Default)]
pub struct Config {
    /// The shared ipc namespace.
    pub ipc_namespace: Rc<std::cell::RefCell<Namespace>>,
    /// The process state.
    pub process: Rc<std::cell::RefCell<Process>>,
    /// Why this tracee waits.
    pub wait_reason: WaitReason,
    /// The internal wait state.
    pub wait_state: WaitState,
    /// The chain state.
    pub chain_state: ChainStateKind,
    /// The result reported after waiting.
    pub status_after_wait: i64,
    /// The index of the object waited on.
    pub waiting_object_index: usize,
    /// msgrcv: the destination buffer.
    pub msgrcv_msgp: u64,
    /// msgrcv: the buffer size.
    pub msgrcv_msgsz: usize,
    /// msgrcv: the type filter.
    pub msgrcv_msgtyp: i32,
    /// msgrcv: the flags.
    pub msgrcv_msgflg: i32,
    /// semop: the operations.
    pub semop_sops: Vec<Sembuf>,
    /// shmat: the guest buffer for the helper exchange.
    pub shmat_guest_buf: u64,
    /// shmat: the helper socket descriptor.
    pub shmat_socket_fd: i32,
    /// shmat: the received memory descriptor.
    pub shmat_mem_fd: i32,
}

/// `struct SysVIpcSembuf`.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Sembuf {
    /// The semaphore number.
    pub sem_num: u16,
    /// The operation.
    pub sem_op: i16,
    /// The flags.
    pub sem_flg: i16,
}

/// `IPC_OBJECT_ID(index, object)`.
pub fn ipc_object_id(index: usize, generation: i16) -> i32 {
    (index as i32 + 1) | ((generation as i32) << 12)
}

/// The C `LOOKUP_IPC_OBJECT` macro: the object id taken from `SYSARG_1`,
/// checked against the array, as `(index, generation)` or -EINVAL.
pub fn lookup_ipc_object(object_id: i32, array_length: usize) -> Result<(usize, i16), i32> {
    let object_index = object_id & 0xFFF;
    if object_index <= 0 || object_index as usize > array_length {
        return Err(-22 /* EINVAL */);
    }
    Ok((
        (object_index - 1) as usize,
        ((object_id >> 12) & 0xFFFF) as i16,
    ))
}

/// What [`VipcHost::for_each_tracee`] should do after one tracee.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ForEach {
    /// Keep walking.
    Continue,
    /// Stop walking.
    Stop,
    /// Wake this tracee with this status, then keep walking.
    Wake(i64),
    /// Wake this tracee with this status, then stop.
    WakeAndStop(i64),
}

/// The services the extension needs from the C's `Tracee`, the global tracee
/// list and the process environment.
pub trait VipcHost {
    /// `peek_reg(tracee, CURRENT, arg)`.
    fn peek_reg(&mut self, arg: u32) -> u64;
    /// `poke_reg(tracee, arg, value)`.
    fn poke_reg(&mut self, arg: u32, value: u64);
    /// `get_sysnum(tracee, CURRENT)`.
    fn get_sysnum(&mut self) -> i32;
    /// `set_sysnum(tracee, sysnum)`.
    fn set_sysnum(&mut self, sysnum: i32);
    /// `tracee->pid`.
    fn pid(&mut self) -> i32;
    /// `read_data(tracee, dest, src, size)`.
    fn read_data(&mut self, dest: &mut [u8], src: u64) -> Result<(), i32>;
    /// `write_data(tracee, dest, src, size)`.
    fn write_data(&mut self, dest: u64, src: &[u8]) -> Result<(), i32>;
    /// `time(NULL)`.
    fn now(&mut self) -> i64;
    /// `tracee->restart_how = PTRACE_SYSCALL`.
    fn restart_with_syscall(&mut self);
    /// `restart_syscall_after_seccomp(tracee)`.
    fn restart_syscall_after_seccomp(&mut self);
    /// `set_result_after_seccomp(tracee, status)`.
    fn set_result_after_seccomp(&mut self, status: i64);
    /// `tracee->chain`, for register_chained_syscall().
    fn chain_state(&mut self) -> &mut ChainState;
    /// The C's `SYSVIPC_FOREACH_TRACEE`: for each tracee of the program,
    /// call `f(pid, config)`; a `Wake` answer is performed by
    /// `sysvipc_wake_tracee` on that tracee.
    fn for_each_tracee(&mut self, f: &mut dyn FnMut(i32, &mut Config) -> ForEach);
    /// The C `struct msqid_ds` the tracee's buffer receives.
    fn msqid_ds_bytes(&self, stats: &MsqidDs) -> Vec<u8>;
    /// `create_temp_file(ctx, template)`.
    fn create_temp_file(&mut self, template: &str) -> Option<Vec<u8>>;
    /// `fopen(path, "w")` + writes.
    fn write_file(&mut self, path: &[u8], content: &[u8]) -> bool;
    /// `sysconf(_SC_PAGESIZE)`.
    fn page_size(&mut self) -> u64;
    /// The tracee's word size (`sizeof_word(tracee)`): `sizeof(long)` of the
    /// guest, 4 on a 32-bit ABI.
    fn sizeof_word(&mut self) -> usize;
    /// `syscall(__NR_tkill, pid, SIGSTOP)` + `tracee->sigstop = SIGSTOP_IGNORED`
    /// of [`wake_tracee`]'s ppoll case.
    fn stop_tracee(&mut self);
}

/// `sysvipc_wake_tracee(tracee, config, status)`: resume a waiting tracee.
///
/// The host performs the wake (its `for_each_tracee` does), the state changes
/// are here so they can be tested.
pub fn wake_tracee<H: VipcHost>(host: &mut H, config: &mut Config, status: i64) {
    if wake_tracee_state(config, status) {
        host.stop_tracee();
    }
}

/// The state changes of `sysvipc_wake_tracee()`: returns whether the ppoll of
/// the tracee has to be stopped (`tracee->sigstop = SIGSTOP_IGNORED`).
fn wake_tracee_state(config: &mut Config, status: i64) -> bool {
    // The C asserts wait_reason != WR_NOT_WAITING.
    assert_ne!(config.wait_reason, WaitReason::NotWaiting);
    config.wait_reason = WaitReason::NotWaiting;
    config.status_after_wait = status;
    match config.wait_state {
        WaitState::EnteredPpoll => {
            config.wait_state = WaitState::SignaledPpoll;
            true
        }
        WaitState::RestartedIntoPpoll => {
            config.wait_state = WaitState::RestartedIntoPpollCanceled;
            false
        }
        _ => unreachable!("Bad wait_state in sysvipc_wake_tracee"),
    }
}

/// The handlers of [`syscall_common`], the C's per-file functions.
pub trait Handlers {
    /// `sysvipc_msgget`.
    fn msgget(&mut self, config: &mut Config) -> i32;
    /// `sysvipc_msgsnd`.
    fn msgsnd(&mut self, config: &mut Config) -> i32;
    /// `sysvipc_msgrcv`.
    fn msgrcv(&mut self, config: &mut Config) -> i32;
    /// `sysvipc_msgctl`.
    fn msgctl(&mut self, config: &mut Config) -> i32;
    /// `sysvipc_semget`.
    fn semget(&mut self, config: &mut Config) -> i32;
    /// `sysvipc_semop`.
    fn semop(&mut self, config: &mut Config) -> i32;
    /// `sysvipc_semctl`.
    fn semctl(&mut self, config: &mut Config) -> i32;
    /// `sysvipc_shmget`.
    fn shmget(&mut self, config: &mut Config) -> i32;
    /// `sysvipc_shmat`.
    fn shmat(&mut self, config: &mut Config) -> i32;
    /// `sysvipc_shmdt`.
    fn shmdt(&mut self, config: &mut Config) -> i32;
    /// `sysvipc_shmctl`.
    fn shmctl(&mut self, config: &mut Config) -> i32;
}

/// The outcome of [`syscall_common`], as the C's return value.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Outcome {
    /// 0: keep going.
    Continue,
    /// 1: the syscall was restarted, skip the rest of the entry handling.
    Restart,
    /// 2: a seccomp-restarted syscall, skip the rest of the SIGSYS handling.
    SeccompRestart,
}

/// `sysvipc_syscall_common(tracee, config, from_sigsys)`: run the handler of
/// the current syscall, then decide how to restart the tracee.
pub fn syscall_common<H: VipcHost + Handlers>(
    host: &mut H,
    config: &mut Config,
    from_sigsys: bool,
) -> Outcome {
    let status: i32;
    let mut timeout: u64 = 0;

    // The C asserts wait_state == WSTATE_NOT_WAITING.
    assert_eq!(config.wait_state, WaitState::NotWaiting);

    match Sysnum::from_number(host.get_sysnum()) {
        Some(Sysnum::msgget) => status = host.msgget(config),
        Some(Sysnum::msgsnd) => status = host.msgsnd(config),
        Some(Sysnum::msgrcv) => status = host.msgrcv(config),
        Some(Sysnum::msgctl) => status = host.msgctl(config),
        Some(Sysnum::semget) => status = host.semget(config),
        Some(Sysnum::semtimedop) => {
            timeout = host.peek_reg(4);
            status = host.semop(config);
        }
        Some(Sysnum::semop) => status = host.semop(config),
        Some(Sysnum::semctl) => status = host.semctl(config),
        Some(Sysnum::shmget) => status = host.shmget(config),
        Some(Sysnum::shmat) => status = host.shmat(config),
        Some(Sysnum::shmdt) => status = host.shmdt(config),
        Some(Sysnum::shmctl) => status = host.shmctl(config),
        _ => return Outcome::Continue,
    }

    if config.chain_state != ChainStateKind::NotChained {
        // Check if chain_state is one of the initial ones (others don't go
        // through SYSCALL_ENTER_START).
        assert!(
            config.chain_state == ChainStateKind::Single
                || config.chain_state == ChainStateKind::ShmatSocket
        );
        if config.chain_state == ChainStateKind::Single {
            config.chain_state = ChainStateKind::NotChained;
        }
        host.restart_with_syscall();
        if from_sigsys {
            host.restart_syscall_after_seccomp();
            Outcome::SeccompRestart
        } else {
            Outcome::Restart
        }
    } else if config.wait_reason != WaitReason::NotWaiting {
        host.poke_reg(1, 0);
        host.poke_reg(2, 0);
        host.poke_reg(3, timeout);
        host.poke_reg(4, 0);
        host.set_sysnum(Sysnum::ppoll as i32);
        host.restart_with_syscall();
        if from_sigsys {
            config.wait_state = WaitState::RestartedIntoPpoll;
            host.restart_syscall_after_seccomp();
            Outcome::SeccompRestart
        } else {
            config.wait_state = WaitState::EnteredPpoll;
            Outcome::Restart
        }
    } else if from_sigsys {
        host.set_result_after_seccomp(status as i64);
        Outcome::SeccompRestart
    } else {
        config.status_after_wait = status as i64;
        config.wait_state = WaitState::EnteredGetpid;
        host.set_sysnum(Sysnum::getpid as i32);
        host.restart_with_syscall();
        Outcome::Restart
    }
}

/// The extension events used by sysvipc (a subset of the C's
/// `ExtensionEvent`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Event {
    /// Initialize the configuration.
    Initialization,
    /// Inheritance question.
    InheritParent,
    /// Initialize the child from the parent.
    InheritChild,
    /// After the syscall entry translation (`data1`: the translation status).
    SyscallEnterEnd,
    /// Before the syscall entry handling.
    SyscallEnterStart,
    /// A SIGSYS was caught.
    SigsysOcc,
    /// Before the syscall exit handling.
    SyscallExitStart,
    /// A chained syscall is entered.
    SyscallChainedEnter,
    /// A chained syscall exited.
    SyscallChainedExit,
    /// A guest path is translated (handled by [`guest_path`]).
    GuestPath,
}

/// The data of the events the dispatcher needs.
#[derive(Clone, Copy, Debug, Default)]
pub struct EventData {
    /// `data1`.
    pub data1: i64,
    /// `data2`.
    pub data2: i64,
}

/// The result of [`callback`], the C's int.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CallbackResult {
    /// 0.
    Ok,
    /// 1.
    Restarted,
    /// 2.
    Skip,
    /// A negative error, or another int the C returns.
    Code(i32),
}

impl CallbackResult {
    /// The C's int.
    pub fn code(self) -> i32 {
        match self {
            CallbackResult::Ok => 0,
            CallbackResult::Restarted => 1,
            CallbackResult::Skip => 2,
            CallbackResult::Code(code) => code,
        }
    }
}

/// The shm part of the dispatcher beyond [`Handlers`].
pub trait ShmChain {
    /// `sysvipc_shmat_chain`.
    fn shmat_chain(&mut self, config: &mut Config) -> i32;
    /// `sysvipc_msgrcv_retry`.
    fn msgrcv_retry(&mut self, config: &mut Config) -> i32;
    /// `sysvipc_semop_timedout`.
    fn semop_timedout(&mut self, config: &mut Config);
    /// `sysvipc_shm_remove_mappings_from_process`.
    fn shm_remove_mappings_from_process(&mut self, config: &mut Config);
    /// `sysvipc_shm_inherit_process(parent, child)`.
    fn shm_inherit_process(&mut self, parent: &Config, child: &mut Config);
    /// `CLONE_THREAD` in the clone that made the child.
    fn child_is_thread(&self) -> bool;
}

/// `sysvipc_callback(extension, event, data1, data2)`: the dispatcher.
///
/// `parent` is the parent's config for INHERIT_CHILD.
pub fn callback<H: VipcHost + Handlers + ShmChain>(
    host: &mut H,
    config: &mut Config,
    event: Event,
    data: EventData,
    parent: Option<&mut Config>,
) -> CallbackResult {
    match event {
        Event::Initialization => {
            config.ipc_namespace = Rc::new(std::cell::RefCell::new(Namespace::default()));
            config.process = Rc::new(std::cell::RefCell::new(Process {
                pgid: host.pid(),
                ..Process::default()
            }));
            CallbackResult::Ok
        }
        Event::InheritParent => CallbackResult::Restarted,
        Event::InheritChild => {
            let Some(parent) = parent else {
                return CallbackResult::Code(-1);
            };
            config.ipc_namespace = Rc::clone(&parent.ipc_namespace);
            if host.child_is_thread() {
                // A thread shares the process state.
                config.process = Rc::clone(&parent.process);
            } else {
                let mut child_process = Process {
                    pgid: host.pid(),
                    ..Process::default()
                };
                host.shm_inherit_process(parent, config);
                let inherited = config.process.borrow().clone();
                child_process.mapped_shms = inherited.mapped_shms;
                config.process = Rc::new(std::cell::RefCell::new(child_process));
            }
            CallbackResult::Ok
        }
        Event::SyscallEnterEnd => {
            // If execve just finished, remove mapped shms from this process.
            if data.data1 == 0 && host.get_sysnum() == Sysnum::execve as i32 {
                host.shm_remove_mappings_from_process(config);
            }
            CallbackResult::Ok
        }
        Event::SyscallEnterStart => match config.wait_state {
            WaitState::NotWaiting => outcome_to_result(syscall_common(host, config, false)),
            WaitState::RestartedIntoPpoll => {
                // The C asserts the sysnum is ppoll.
                assert_eq!(host.get_sysnum(), Sysnum::ppoll as i32);
                config.wait_state = WaitState::EnteredPpoll;
                host.restart_with_syscall();
                CallbackResult::Restarted
            }
            WaitState::RestartedIntoPpollCanceled => {
                let mut status = config.status_after_wait as i32;
                if config.chain_state == ChainStateKind::MsgrcvRetry {
                    status = host.msgrcv_retry(config);
                }
                // Poke the int sign-extended, as the C does into a word_t.
                host.poke_reg(0, status as i64 as u64);
                host.set_sysnum(Sysnum::void as i32);
                config.wait_state = WaitState::NotWaiting;
                CallbackResult::Restarted
            }
            _ => unreachable!("Bad wait_state on SYSCALL_ENTER_START"),
        },
        Event::SigsysOcc => outcome_to_result(syscall_common(host, config, true)),
        Event::SyscallExitStart => {
            if config.chain_state >= ChainStateKind::ShmatSocket
                && config.chain_state <= ChainStateKind::ShmatMmap
            {
                assert_eq!(config.chain_state, ChainStateKind::ShmatSocket);
                return CallbackResult::Code(host.shmat_chain(config));
            }
            match config.wait_state {
                WaitState::NotWaiting => CallbackResult::Ok,
                WaitState::EnteredPpoll => {
                    config.wait_state = WaitState::NotWaiting;
                    match config.wait_reason {
                        WaitReason::NotWaiting => unreachable!("Unexpected wait_reason"),
                        WaitReason::Semop => host.semop_timedout(config),
                        _ => config.wait_reason = WaitReason::NotWaiting,
                    }
                    assert_eq!(config.wait_reason, WaitReason::NotWaiting);
                    let ppoll_status = host.peek_reg(0) as i32;
                    if ppoll_status == -14 /* EFAULT */ || ppoll_status == -4
                    /* EINTR */
                    {
                        return CallbackResult::Restarted;
                    }
                    CallbackResult::Code(-4 /* -EINTR */)
                }
                WaitState::SignaledPpoll | WaitState::EnteredGetpid => {
                    assert_eq!(config.wait_reason, WaitReason::NotWaiting);
                    config.wait_state = WaitState::NotWaiting;
                    let mut status = config.status_after_wait as i32;
                    if config.chain_state == ChainStateKind::MsgrcvRetry {
                        status = host.msgrcv_retry(config);
                    }
                    // Poke the int sign-extended, as the C does into a word_t.
                    host.poke_reg(0, status as i64 as u64);
                    CallbackResult::Restarted
                }
                _ => unreachable!("Bad wait_state on SYSCALL_EXIT_START"),
            }
        }
        Event::SyscallChainedEnter => {
            match config.wait_state {
                WaitState::NotWaiting => {}
                WaitState::RestartedIntoPpollCanceled => {
                    host.poke_reg(3, 1);
                    config.wait_state = WaitState::SignaledPpoll;
                }
                _ => unreachable!("Bad wait_state on SYSCALL_CHAINED_ENTER"),
            }
            CallbackResult::Ok
        }
        Event::SyscallChainedExit => {
            match config.wait_state {
                WaitState::NotWaiting => {}
                WaitState::SignaledPpoll => {
                    config.wait_state = WaitState::NotWaiting;
                    // Don't run chain handlers, return instead of break.
                    return CallbackResult::Ok;
                }
                _ => unreachable!("Bad wait_state on SYSCALL_CHAINED_EXIT"),
            }
            if config.chain_state >= ChainStateKind::ShmatSocket
                && config.chain_state <= ChainStateKind::ShmatMmap
            {
                host.shmat_chain(config);
            }
            CallbackResult::Ok
        }
        Event::GuestPath => CallbackResult::Ok,
    }
}

fn outcome_to_result(outcome: Outcome) -> CallbackResult {
    match outcome {
        Outcome::Continue => CallbackResult::Ok,
        Outcome::Restart => CallbackResult::Restarted,
        Outcome::SeccompRestart => CallbackResult::Skip,
    }
}

/// The `GUEST_PATH` case of the dispatcher, with the path as bytes: when it
/// is `/proc/sysvipc/shm`, write a synthesized file and return its path.
pub fn guest_path<H: VipcHost>(host: &mut H, config: &mut Config, path: &[u8]) -> Option<Vec<u8>> {
    if path != b"/proc/sysvipc/shm" {
        return None;
    }
    let content = shm::fill_proc(&config.ipc_namespace.borrow(), host.page_size());
    let new_path = host.create_temp_file("prootseq")?;
    if !host.write_file(&new_path, content.as_bytes()) {
        return None;
    }
    Some(new_path)
}

/// `sysvipc_shm_wake_pending_shmat()` (`extension/sysvipc/sysvipc_shm.c`):
/// wake the first tracee waiting for a concurrent shmat to finish, and
/// restart its operation with `socket(AF_UNIX, SOCK_SEQPACKET, 0)`.
///
/// The host walks the tracees; the wake and the chained syscall are performed
/// here so they can be tested.
pub fn wake_pending_shmat<H: VipcHost + crate::shm::ShmHost>(host: &mut H) {
    let mut woken = false;
    let mut stopped = false;
    host.for_each_tracee(&mut |_, other| {
        if other.wait_reason == WaitReason::ShmatHelperBusy {
            woken = true;
            stopped = wake_tracee_state(other, 0);
            other.chain_state = ChainStateKind::ShmatSocket;
            ForEach::Stop
        } else {
            ForEach::Continue
        }
    });
    if stopped {
        host.stop_tracee();
    }
    if woken {
        // Restart the shmat operation with socket(AF_UNIX, SOCK_SEQPACKET, 0).
        // The C chains it on the woken tracee; the host's chain is the current
        // tracee's.
        host.register_chained_syscall(sysnum_rs::sysnum::Sysnum::socket, [1, 5, 0, 0, 0, 0]);
    }
}

#[cfg(test)]
mod tests {
    use super::test_support::{FakeHost, fake_host};
    use super::*;

    #[test]
    fn the_object_id_round_trips() {
        assert_eq!(ipc_object_id(0, 0), 1);
        assert_eq!(ipc_object_id(2, 3), 3 | (3 << 12));
        let id = ipc_object_id(2, 3);
        assert_eq!(lookup_ipc_object(id, 4).unwrap(), (2, 3));
    }

    #[test]
    fn a_bad_object_id_is_einval() {
        assert_eq!(lookup_ipc_object(0, 4), Err(-22));
        assert_eq!(lookup_ipc_object(5, 4), Err(-22));
        // The generation is checked by the caller against the object.
        assert_eq!(lookup_ipc_object(1 | (2 << 12), 4).unwrap(), (0, 2));
    }

    #[test]
    fn an_unknown_syscall_does_nothing() {
        let mut host = fake_host();
        host.sysnum = Sysnum::stat as i32;
        let mut config = Config::default();
        assert_eq!(
            syscall_common(&mut host, &mut config, false),
            Outcome::Continue
        );
        assert!(host.handler_calls.is_empty());
    }

    #[test]
    fn semtimedop_reads_the_timeout_and_runs_semop() {
        let mut host = fake_host();
        host.sysnum = Sysnum::semtimedop as i32;
        host.registers.insert(4, 1234);
        host.semop_waits = true;
        let mut config = Config::default();
        syscall_common(&mut host, &mut config, false);
        assert_eq!(host.handler_calls, vec!["semop"]);
        // The timeout is poked into SYSARG_3 of the ppoll.
        assert!(host.poked.contains(&(3, 1234)));
    }

    #[test]
    fn no_wait_chains_a_getpid_and_reports_the_status_after_it() {
        let mut host = fake_host();
        host.sysnum = Sysnum::shmget as i32;
        host.handler_status = 7;
        let mut config = Config::default();
        assert_eq!(
            syscall_common(&mut host, &mut config, false),
            Outcome::Restart
        );
        assert_eq!(host.sysnum, Sysnum::getpid as i32);
        assert_eq!(config.wait_state, WaitState::EnteredGetpid);
        assert_eq!(config.status_after_wait, 7);
    }

    #[test]
    fn a_wait_turns_the_syscall_into_a_ppoll() {
        let mut host = fake_host();
        host.sysnum = Sysnum::semop as i32;
        let mut config = Config {
            wait_reason: WaitReason::Semop,
            ..Config::default()
        };
        assert_eq!(
            syscall_common(&mut host, &mut config, false),
            Outcome::Restart
        );
        assert_eq!(host.sysnum, Sysnum::ppoll as i32);
        assert_eq!(config.wait_state, WaitState::EnteredPpoll);
        assert_eq!(host.poked[0..4], [(1, 0), (2, 0), (3, 0), (4, 0)]);
    }

    #[test]
    fn a_single_chain_is_not_chained_anymore_after_the_handler() {
        let mut host = fake_host();
        host.sysnum = Sysnum::shmdt as i32;
        let mut config = Config {
            chain_state: ChainStateKind::Single,
            ..Config::default()
        };
        assert_eq!(
            syscall_common(&mut host, &mut config, false),
            Outcome::Restart
        );
        assert_eq!(config.chain_state, ChainStateKind::NotChained);
        assert_eq!(host.restarted, 1);
    }

    #[test]
    fn the_seccomp_paths_restart_and_report() {
        // A chain: restart after seccomp.
        let mut host = fake_host();
        host.sysnum = Sysnum::shmdt as i32;
        let mut config = Config {
            chain_state: ChainStateKind::Single,
            ..Config::default()
        };
        assert_eq!(
            syscall_common(&mut host, &mut config, true),
            Outcome::SeccompRestart
        );
        assert_eq!(host.seccomp_restarted, 1);

        // A wait: ppoll after seccomp.
        let mut host = fake_host();
        host.sysnum = Sysnum::semop as i32;
        let mut config = Config {
            wait_reason: WaitReason::Semop,
            ..Config::default()
        };
        assert_eq!(
            syscall_common(&mut host, &mut config, true),
            Outcome::SeccompRestart
        );
        assert_eq!(config.wait_state, WaitState::RestartedIntoPpoll);

        // Nothing: the status is set directly.
        let mut host = fake_host();
        host.sysnum = Sysnum::semget as i32;
        host.handler_status = -5;
        let mut config = Config::default();
        assert_eq!(
            syscall_common(&mut host, &mut config, true),
            Outcome::SeccompRestart
        );
        assert_eq!(host.seccomp_result, Some(-5));
    }

    #[test]
    fn the_initialization_sets_the_process_id() {
        let mut host = fake_host();
        let mut config = Config::default();
        assert_eq!(
            callback(
                &mut host,
                &mut config,
                Event::Initialization,
                EventData::default(),
                None
            ),
            CallbackResult::Ok
        );
        assert_eq!(config.process.borrow().pgid, 42);
    }

    #[test]
    fn a_thread_child_shares_its_process_and_a_forked_one_inherits_it() {
        let mut host = fake_host();
        host.child_is_thread = true;
        let mut parent = Config::default();
        callback(
            &mut host,
            &mut parent,
            Event::Initialization,
            EventData::default(),
            None,
        );
        let mut child = Config::default();
        callback(
            &mut host,
            &mut child,
            Event::InheritChild,
            EventData::default(),
            Some(&mut parent),
        );
        assert!(Rc::ptr_eq(&child.process, &parent.process));
        assert!(Rc::ptr_eq(&child.ipc_namespace, &parent.ipc_namespace));
        assert_eq!(
            callback(
                &mut host,
                &mut parent,
                Event::InheritParent,
                EventData::default(),
                None
            ),
            CallbackResult::Restarted
        );
    }

    #[test]
    fn an_execve_removes_the_mappings() {
        let mut host = fake_host();
        let mut config = Config::default();
        callback(
            &mut host,
            &mut config,
            Event::Initialization,
            EventData::default(),
            None,
        );
        config.process.borrow_mut().mapped_shms.push(0);
        host.sysnum = Sysnum::execve as i32;
        callback(
            &mut host,
            &mut config,
            Event::SyscallEnterEnd,
            EventData { data1: 0, data2: 0 },
            None,
        );
        assert_eq!(host.removed_mappings, 1);
        // A failed translation (data1 != 0) does nothing.
        let mut host = fake_host();
        let mut config = Config::default();
        callback(
            &mut host,
            &mut config,
            Event::Initialization,
            EventData::default(),
            None,
        );
        config.process.borrow_mut().mapped_shms.push(0);
        host.sysnum = Sysnum::execve as i32;
        callback(
            &mut host,
            &mut config,
            Event::SyscallEnterEnd,
            EventData {
                data1: -1,
                data2: 0,
            },
            None,
        );
        assert_eq!(host.removed_mappings, 0);
    }

    #[test]
    fn the_ppoll_exit_states() {
        // ppoll returned EINTR: restart.
        let mut host = fake_host();
        let mut config = Config {
            wait_state: WaitState::EnteredPpoll,
            wait_reason: WaitReason::Semop,
            ..Config::default()
        };
        host.registers.insert(0, (-4i64) as u64);
        assert_eq!(
            callback(
                &mut host,
                &mut config,
                Event::SyscallExitStart,
                EventData::default(),
                None
            ),
            CallbackResult::Restarted
        );
        assert_eq!(host.semop_timedout, 1);
        assert_eq!(config.wait_state, WaitState::NotWaiting);
        assert_eq!(config.wait_reason, WaitReason::NotWaiting);

        // ppoll returned another error: -EINTR.
        let mut host = fake_host();
        let mut config = Config {
            wait_state: WaitState::EnteredPpoll,
            wait_reason: WaitReason::Semop,
            ..Config::default()
        };
        host.registers.insert(0, (-5i64) as u64);
        assert_eq!(
            callback(
                &mut host,
                &mut config,
                Event::SyscallExitStart,
                EventData::default(),
                None
            ),
            CallbackResult::Code(-4)
        );
    }

    #[test]
    fn the_signaled_ppoll_reports_the_waiting_status() {
        let mut host = fake_host();
        let mut config = Config {
            wait_state: WaitState::SignaledPpoll,
            status_after_wait: 99,
            ..Config::default()
        };
        assert_eq!(
            callback(
                &mut host,
                &mut config,
                Event::SyscallExitStart,
                EventData::default(),
                None
            ),
            CallbackResult::Restarted
        );
        assert_eq!(host.registers[&0], 99);
        assert_eq!(config.wait_state, WaitState::NotWaiting);
    }

    #[test]
    fn the_msgrcv_retry_chain_re_runs_the_handler() {
        let mut host = fake_host();
        host.msgrcv_retry = 5;
        let mut config = Config {
            wait_state: WaitState::EnteredGetpid,
            chain_state: ChainStateKind::MsgrcvRetry,
            status_after_wait: -11,
            ..Config::default()
        };
        callback(
            &mut host,
            &mut config,
            Event::SyscallExitStart,
            EventData::default(),
            None,
        );
        assert_eq!(host.registers[&0], 5);
    }

    #[test]
    fn the_restarted_into_ppoll_paths() {
        let mut host = fake_host();
        let mut config = Config {
            wait_state: WaitState::RestartedIntoPpoll,
            ..Config::default()
        };
        host.sysnum = Sysnum::ppoll as i32;
        assert_eq!(
            callback(
                &mut host,
                &mut config,
                Event::SyscallEnterStart,
                EventData::default(),
                None
            ),
            CallbackResult::Restarted
        );
        assert_eq!(config.wait_state, WaitState::EnteredPpoll);

        let mut host = fake_host();
        let mut config = Config {
            wait_state: WaitState::RestartedIntoPpollCanceled,
            status_after_wait: 3,
            ..Config::default()
        };
        assert_eq!(
            callback(
                &mut host,
                &mut config,
                Event::SyscallEnterStart,
                EventData::default(),
                None
            ),
            CallbackResult::Restarted
        );
        assert_eq!(host.sysnum, Sysnum::void as i32);
        assert_eq!(host.registers[&0], 3);
    }

    #[test]
    fn the_chained_enter_cancels_the_ppoll() {
        let mut host = fake_host();
        let mut config = Config {
            wait_state: WaitState::RestartedIntoPpollCanceled,
            ..Config::default()
        };
        callback(
            &mut host,
            &mut config,
            Event::SyscallChainedEnter,
            EventData::default(),
            None,
        );
        assert_eq!(host.registers[&3], 1);
        assert_eq!(config.wait_state, WaitState::SignaledPpoll);

        // A signaled ppoll at the chained exit does not run the shm chain.
        let mut config = Config {
            wait_state: WaitState::SignaledPpoll,
            chain_state: ChainStateKind::ShmatMmap,
            ..Config::default()
        };
        callback(
            &mut host,
            &mut config,
            Event::SyscallChainedExit,
            EventData::default(),
            None,
        );
        assert_eq!(config.wait_state, WaitState::NotWaiting);
    }

    #[test]
    fn the_shm_chain_runs_on_the_chained_exit() {
        let mut host = fake_host();
        host.shmat_chain_result = 1;
        let mut config = Config {
            chain_state: ChainStateKind::ShmatMmap,
            ..Config::default()
        };
        callback(
            &mut host,
            &mut config,
            Event::SyscallChainedExit,
            EventData::default(),
            None,
        );

        // And on the exit start, where only the first state is expected.
        let mut host = fake_host();
        host.shmat_chain_result = 3;
        let mut config = Config {
            chain_state: ChainStateKind::ShmatSocket,
            ..Config::default()
        };
        assert_eq!(
            callback(
                &mut host,
                &mut config,
                Event::SyscallExitStart,
                EventData::default(),
                None
            ),
            CallbackResult::Code(3)
        );
    }

    #[test]
    fn a_pending_shmat_is_woken_with_a_socket() {
        // A host whose tracee list is one busy tracee.
        struct BusyHost {
            inner: FakeHost,
            busy: Config,
        }
        impl VipcHost for BusyHost {
            fn for_each_tracee(&mut self, f: &mut dyn FnMut(i32, &mut Config) -> ForEach) {
                if f(1, &mut self.busy) != ForEach::Continue {
                    return;
                }
                let mut idle = Config::default();
                assert_eq!(f(2, &mut idle), ForEach::Continue);
            }
            fn peek_reg(&mut self, arg: u32) -> u64 {
                self.inner.peek_reg(arg)
            }
            fn poke_reg(&mut self, arg: u32, value: u64) {
                self.inner.poke_reg(arg, value)
            }
            fn get_sysnum(&mut self) -> i32 {
                self.inner.get_sysnum()
            }
            fn set_sysnum(&mut self, sysnum: i32) {
                self.inner.set_sysnum(sysnum)
            }
            fn pid(&mut self) -> i32 {
                self.inner.pid()
            }
            fn read_data(&mut self, dest: &mut [u8], src: u64) -> Result<(), i32> {
                self.inner.read_data(dest, src)
            }
            fn write_data(&mut self, dest: u64, src: &[u8]) -> Result<(), i32> {
                self.inner.write_data(dest, src)
            }
            fn now(&mut self) -> i64 {
                self.inner.now()
            }
            fn restart_with_syscall(&mut self) {
                self.inner.restart_with_syscall()
            }
            fn restart_syscall_after_seccomp(&mut self) {
                self.inner.restart_syscall_after_seccomp()
            }
            fn set_result_after_seccomp(&mut self, status: i64) {
                self.inner.set_result_after_seccomp(status)
            }
            fn chain_state(&mut self) -> &mut chain_rs::Tracee {
                self.inner.chain_state()
            }
            fn msqid_ds_bytes(&self, stats: &MsqidDs) -> Vec<u8> {
                self.inner.msqid_ds_bytes(stats)
            }
            fn create_temp_file(&mut self, template: &str) -> Option<Vec<u8>> {
                self.inner.create_temp_file(template)
            }
            fn write_file(&mut self, path: &[u8], content: &[u8]) -> bool {
                self.inner.write_file(path, content)
            }
            fn page_size(&mut self) -> u64 {
                self.inner.page_size()
            }
            fn sizeof_word(&mut self) -> usize {
                self.inner.sizeof_word()
            }
            fn stop_tracee(&mut self) {
                self.inner.stop_tracee()
            }
        }
        impl crate::shm::ShmHost for BusyHost {
            fn send_helper_request(
                &mut self,
                request: &crate::shm::HelperRequest,
                response: &mut [u8],
            ) {
                self.inner.send_helper_request(request, response)
            }
            fn helper_address(&mut self) -> Option<[u8; crate::shm::SHMHELPER_SOCKET_LEN]> {
                self.inner.helper_address()
            }
            fn mmap2_is_avoided(&mut self) -> bool {
                self.inner.mmap2_is_avoided()
            }
            fn is_32on64_mode(&mut self) -> bool {
                self.inner.is_32on64_mode()
            }
            fn stack_pointer(&mut self) -> u64 {
                self.inner.stack_pointer()
            }
            fn register_chained_syscall(
                &mut self,
                sysnum: sysnum_rs::sysnum::Sysnum,
                sysargs: [u64; 6],
            ) {
                self.inner.register_chained_syscall(sysnum, sysargs)
            }
            fn force_chain_final_result(&mut self, result: u64) {
                self.inner.force_chain_final_result(result)
            }
            fn close_fd(&mut self, fd: i32) {
                self.inner.close_fd(fd)
            }
            fn free_mapping(&mut self, mapping: usize) {
                self.inner.free_mapping(mapping)
            }
            fn wake_pending_shmat(&mut self) {
                self.inner.wake_pending_shmat()
            }
            fn mapping_process(&mut self, mapping: usize) -> i32 {
                self.inner.mapping_process(mapping)
            }
            fn set_mapping(&mut self, mapping: usize, addr: u64, size: usize) {
                self.inner.set_mapping(mapping, addr, size)
            }
            fn find_pending_mapping(&mut self, process: i32, shm_index: usize) -> Option<usize> {
                self.inner.find_pending_mapping(process, shm_index)
            }
        }

        let busy = Config {
            wait_reason: WaitReason::ShmatHelperBusy,
            wait_state: WaitState::EnteredPpoll,
            chain_state: ChainStateKind::ShmatMmap,
            ..Config::default()
        };
        let mut host = BusyHost {
            inner: fake_host(),
            busy,
        };
        wake_pending_shmat(&mut host);

        // The tracee was woken and its chain restarted with a socket.
        assert_eq!(host.busy.wait_reason, WaitReason::NotWaiting);
        assert_eq!(host.busy.wait_state, WaitState::SignaledPpoll);
        assert_eq!(host.busy.chain_state, ChainStateKind::ShmatSocket);
        assert_eq!(host.busy.status_after_wait, 0);
        assert_eq!(
            host.inner.chained.last().unwrap().0,
            sysnum_rs::sysnum::Sysnum::socket as i32
        );
        assert_eq!(host.inner.chained.last().unwrap().1[..3], [1, 5, 0]);
        assert_eq!(host.inner.stopped, 1);

        // Nothing waits: nothing happens.
        let mut host = BusyHost {
            inner: fake_host(),
            busy: Config::default(),
        };
        wake_pending_shmat(&mut host);
        assert!(host.inner.chained.is_empty());
        assert_eq!(host.inner.stopped, 0);
    }

    #[test]
    fn the_shmat_chain_of_the_shared_memory() {
        use crate::shm::{HelperRequestOp, shmat, shmat_chain};
        let mut host = fake_host();
        host.helper_address = Some([b'/'; crate::shm::SHMHELPER_SOCKET_LEN]);
        let mut config = Config::default();
        callback(
            &mut host,
            &mut config,
            Event::Initialization,
            EventData::default(),
            None,
        );
        {
            let mut namespace = config.ipc_namespace.borrow_mut();
            let mut shm = SharedMem {
                valid: true,
                fd: 7,
                ..SharedMem::default()
            };
            shm.stats.shm_segsz = 5000;
            namespace.shms.push(shm);
        }
        // shmat(id of the first shm)
        host.registers.insert(1, ipc_object_id(0, 0) as u64);
        host.registers.insert(3, 0);
        assert_eq!(shmat(&mut host, &mut config), 0);
        assert_eq!(config.chain_state, ChainStateKind::ShmatSocket);
        assert_eq!(host.sysnum, sysnum_rs::sysnum::Sysnum::socket as i32);

        // socket -> connect.
        host.registers.insert(0, 5);
        host.registers.insert(2, 0);
        assert_eq!(shmat_chain(&mut host, &mut config), 1);
        assert_eq!(config.shmat_socket_fd, 5);
        assert_eq!(config.chain_state, ChainStateKind::ShmatConnect);
        assert_eq!(
            host.chained.last().unwrap().0,
            sysnum_rs::sysnum::Sysnum::connect as i32
        );
        // The guest received the whole sockaddr_un at its stack pointer: the
        // family, then the helper's socket path.
        let (written_at, written) = host.written.last().unwrap();
        assert_eq!(*written_at, 0x100000 - crate::shm::SOCKADDR_UN_SIZE as u64);
        assert_eq!(written.len(), crate::shm::SOCKADDR_UN_SIZE);
        assert_eq!(written[..2], (crate::shm::AF_UNIX as u16).to_ne_bytes());
        assert_eq!(&written[2..], &[b'/'; crate::shm::SHMHELPER_SOCKET_LEN]);

        // connect -> a DISTRIBUTE request + recvmsg.
        host.registers.insert(0, 0);
        assert_eq!(shmat_chain(&mut host, &mut config), 1);
        assert_eq!(
            host.helper_requests.last().unwrap().op,
            HelperRequestOp::Distribute
        );
        assert_eq!(host.helper_requests.last().unwrap().fd, 7);
        assert_eq!(config.chain_state, ChainStateKind::ShmatRecvmsg);
        assert_eq!(
            host.chained.last().unwrap().0,
            sysnum_rs::sysnum::Sysnum::recvmsg as i32
        );

        // recvmsg: the SCM_RIGHTS descriptor is read, then mmap.
        let mut cmsg = [0u8; 16];
        cmsg[0..8].copy_from_slice(&20u64.to_ne_bytes());
        cmsg[8..12].copy_from_slice(&1i32.to_ne_bytes()); // SOL_SOCKET
        cmsg[12..16].copy_from_slice(&1i32.to_ne_bytes()); // SCM_RIGHTS
        let mut memory = cmsg.to_vec();
        memory.extend_from_slice(&9i32.to_ne_bytes());
        host.read_memory = memory;
        // The C reads the control header, then the descriptor right after it.
        host.read_base = config.shmat_guest_buf;
        assert_eq!(shmat_chain(&mut host, &mut config), 1);
        assert_eq!(config.shmat_mem_fd, 9);
        assert_eq!(config.chain_state, ChainStateKind::ShmatMmap);
        // The C uses mmap2 unless it is an avoider; the fake host is not
        // avoiding it, so the chained syscall is mmap2.
        assert_eq!(
            host.chained.last().unwrap().0,
            sysnum_rs::sysnum::Sysnum::mmap2 as i32
        );
        // A page-aligned size.
        assert_eq!(host.chained.last().unwrap().1[1], 8192);

        // mmap -> close the two descriptors and report the address.
        host.registers.insert(0, 0x5000);
        host.registers.insert(2, 8192);
        assert_eq!(shmat_chain(&mut host, &mut config), 1);
        assert_eq!(host.forced_result, Some(0x5000));
        assert_eq!(config.chain_state, ChainStateKind::NotChained);
        assert_eq!(host.woken, 1);

        // A bad recvmsg (no SCM_RIGHTS) closes the socket and fails.
        let mut host = fake_host();
        let mut config = Config {
            chain_state: ChainStateKind::ShmatRecvmsg,
            shmat_socket_fd: 5,
            waiting_object_index: 0,
            ..Config::default()
        };
        config.ipc_namespace.borrow_mut().shms.push(SharedMem {
            valid: true,
            ..SharedMem::default()
        });
        host.read_memory = vec![0u8; 32];
        assert_eq!(shmat_chain(&mut host, &mut config), 1);
        assert_eq!(config.chain_state, ChainStateKind::NotChained);
        assert_eq!(host.forced_result, Some((-12i64) as u64));
    }

    #[test]
    fn shmdt_unmaps_a_known_region() {
        use crate::shm::shmdt;
        let mut host = fake_host();
        let mut config = Config::default();
        callback(
            &mut host,
            &mut config,
            Event::Initialization,
            EventData::default(),
            None,
        );
        // One segment with one mapping at 0x1000.
        {
            let mut namespace = config.ipc_namespace.borrow_mut();
            namespace.shms.push(SharedMem {
                valid: true,
                fd: 3,
                ..SharedMem::default()
            });
            namespace.mappings.push(crate::SharedMemMap {
                addr: 0x1000,
                size: 4096,
                shm_index: 0,
                process: 42,
            });
            namespace.shms[0].mappings.push(0);
        }
        config.process.borrow_mut().mapped_shms.push(0);
        host.registers.insert(1, 0x1000);
        assert_eq!(shmdt(&mut host, &mut config), 0);
        assert_eq!(host.sysnum, sysnum_rs::sysnum::Sysnum::munmap as i32);
        assert_eq!(host.poked.last().unwrap(), &(2, 4096));
        assert!(config.process.borrow().mapped_shms.is_empty());

        // An unknown address is -EINVAL.
        let mut host = fake_host();
        host.registers.insert(1, 0x9000);
        assert_eq!(shmdt(&mut host, &mut config), -22);
    }

    #[test]
    fn the_proc_path_is_synthesized() {
        let mut host = fake_host();
        let mut config = Config::default();
        callback(
            &mut host,
            &mut config,
            Event::Initialization,
            EventData::default(),
            None,
        );
        {
            let mut namespace = config.ipc_namespace.borrow_mut();
            let mut shm = SharedMem {
                key: 0x1234,
                generation: 1,
                valid: true,
                fd: 3,
                ..SharedMem::default()
            };
            shm.stats.shm_segsz = 4096;
            shm.mappings = vec![0, 1];
            namespace.shms.push(shm);
            // An invalid slot is skipped.
            namespace.shms.push(SharedMem::default());
        }
        let path = guest_path(&mut host, &mut config, b"/proc/sysvipc/shm").unwrap();
        assert_eq!(path, b"/tmp/prootseq.1");
        let (template, content) = &host.temp_files[0];
        assert_eq!(template, "prootseq");
        assert!(content.starts_with(shm::HEADER));
        assert!(content.contains("4660")); // 0x1234
        assert!(content.contains("4096"));
        let lines: Vec<&str> = content.lines().collect();
        assert_eq!(lines.len(), 2); // header + one segment

        // Another path: nothing.
        assert_eq!(guest_path(&mut host, &mut config, b"/proc/self/maps"), None);
    }

    #[test]
    fn the_libandroid_mode_lists_nothing() {
        let mut host = fake_host();
        let mut config = Config::default();
        callback(
            &mut host,
            &mut config,
            Event::Initialization,
            EventData::default(),
            None,
        );
        config.ipc_namespace.borrow_mut().shm_use_libandroid = true;
        config.ipc_namespace.borrow_mut().shms.push(SharedMem {
            valid: true,
            ..SharedMem::default()
        });
        guest_path(&mut host, &mut config, b"/proc/sysvipc/shm");
        let (_, content) = &host.temp_files[0];
        assert_eq!(content, shm::HEADER);
    }

    #[test]
    fn the_filtered_sysnums_are_the_ipc_set() {
        let sysnums: Vec<Sysnum> = filtered_sysnums()
            .into_iter()
            .map(|(sysnum, _)| sysnum)
            .collect();
        assert!(sysnums.contains(&Sysnum::msgget));
        assert!(sysnums.contains(&Sysnum::semtimedop));
        assert!(sysnums.contains(&Sysnum::shmctl));
        assert_eq!(sysnums.len(), 12);
        assert!(
            filtered_sysnums()
                .iter()
                .all(|(_, filter_exit)| !filter_exit)
        );
    }

    #[test]
    fn the_wake_state_machine() {
        // A tracee waiting in ppoll is signaled.
        let mut host = fake_host();
        let mut config = Config {
            wait_reason: WaitReason::Semop,
            wait_state: WaitState::EnteredPpoll,
            ..Config::default()
        };
        wake_tracee(&mut host, &mut config, 7);
        assert_eq!(config.wait_state, WaitState::SignaledPpoll);
        assert_eq!(config.wait_reason, WaitReason::NotWaiting);
        assert_eq!(config.status_after_wait, 7);
        assert_eq!(host.stopped, 1);

        // One restarted into ppoll but not entered yet is canceled.
        let mut config = Config {
            wait_reason: WaitReason::QueueRecv,
            wait_state: WaitState::RestartedIntoPpoll,
            ..Config::default()
        };
        wake_tracee(&mut host, &mut config, -11);
        assert_eq!(config.wait_state, WaitState::RestartedIntoPpollCanceled);
    }

    #[test]
    fn the_namespace_is_shared_by_reference() {
        let mut host = fake_host();
        let mut parent = Config::default();
        callback(
            &mut host,
            &mut parent,
            Event::Initialization,
            EventData::default(),
            None,
        );
        let mut child = Config::default();
        callback(
            &mut host,
            &mut child,
            Event::InheritChild,
            EventData::default(),
            Some(&mut parent),
        );
        child
            .ipc_namespace
            .borrow_mut()
            .semaphores
            .push(Semaphore::default());
        assert_eq!(parent.ipc_namespace.borrow().semaphores.len(), 1);

        // A missing parent is an error.
        let mut orphan = Config::default();
        assert_eq!(
            callback(
                &mut host,
                &mut orphan,
                Event::InheritChild,
                EventData::default(),
                None
            ),
            CallbackResult::Code(-1)
        );
    }

    #[test]
    fn the_fake_host_is_the_one_of_the_module() {
        // Keep FakeHost in the signature so unused warnings don't creep in.
        fn takes(_host: FakeHost) {}
        let _ = takes;
    }
}
