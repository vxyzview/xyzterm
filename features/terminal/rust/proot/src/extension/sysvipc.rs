//! Port of `extension/sysvipc/` (System V message queues, semaphores and
//! shared memory emulation).

#![allow(dead_code, non_snake_case)]

use std::os::raw::{c_char, c_int, c_long, c_uint, c_void};

use crate::chain::{force_chain_final_result, register_chained_syscall};
use crate::compat::{Word, PATH_MAX};
use crate::extension::{get_extension, Callback, Event, Extension, FilteredSysnum};
use crate::mem::{read_data, write_data};
use crate::path::temp::{create_temp_file, create_temp_name};
use crate::reg::{peek_reg, poke_reg, RegVersion, SYSARG_1, SYSARG_2, SYSARG_3, SYSARG_4, SYSARG_5, SYSARG_6, SYSARG_RESULT, STACK_POINTER};
use crate::sysnum::*;
use crate::talloc::{self, Ctx};
use crate::tracee::Tracee;

const IPC_PRIVATE: Word = 0;
const IPC_CREAT: Word = 0o1000;
const IPC_EXCL: Word = 0o2000;
const IPC_NOWAIT: Word = 0o4000;
const IPC_RMID: c_int = 0;
const IPC_STAT: c_int = 2;
const IPC_INFO: c_int = 3;
const SYSVIPC_IPC_64: c_int = 0x100;
const MSG_NOERROR: Word = 0o1000;
const MSG_EXCEPT: Word = 0o20000;
const MSG_COPY: Word = 0o40000;
const SYSVIPC_MAX_MSG_SIZE: usize = 0xFFFF;
const SYSVIPC_MAX_SEMS: usize = 512;
const SYSVIPC_MAX_NSEMS: usize = 512;
const SYSVIPC_MAX_NSOPS: usize = 512;
const SYSVIPC_MAX_SEMVAL: i32 = 0x7000;
const SYSVIPC_GETVAL: c_int = 12;
const SYSVIPC_GETALL: c_int = 13;
const SYSVIPC_SETVAL: c_int = 16;
const SYSVIPC_SEM_INFO: c_int = 19;
const SYSVIPC_MAX_SHM_SIZE: usize = 100 * 4096;
const SYSVIPC_SHMHELPER_SOCKET_LEN: usize = 108;

unsafe extern "C" { fn mktemp(template: *mut c_char) -> *mut c_char; }

#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
pub enum WaitReason {
    NotWaiting = 0,
    QueueRecv,
    Semop,
    ShmatHelperBusy,
}

#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
pub enum WaitState {
    NotWaiting = 0,
    RestartedIntoPpollCanceled,
    RestartedIntoPpoll,
    EnteredPpoll,
    SignaledPpoll,
    EnteredGetpid,
}

#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
pub enum ChainState {
    NotChained = 0,
    Single,
    ShmatSocket,
    ShmatConnect,
    ShmatRecvmsg,
    ShmatMmap,
    MsgrcvRetry,
}

pub struct MsgItem {
    pub mtype: c_long,
    pub mtext: Vec<u8>,
}

pub struct MsgQueue {
    pub key: i32,
    pub generation: u16,
    pub valid: bool,
    pub items: Vec<MsgItem>,
    pub stats: MsqidDs,
}

pub struct Semaphore {
    pub key: i32,
    pub generation: u16,
    pub valid: bool,
    pub sems: Vec<u16>,
}

#[repr(C)]
pub struct IpcPerm {
    pub key: u32,
    pub uid: u32,
    pub gid: u32,
    pub cuid: u32,
    pub cgid: u32,
    pub mode: u16,
    pub pad1: u16,
    pub seq: u16,
    pub pad2: u16,
    pub unused1: u64,
    pub unused2: u64,
}

#[repr(C)]
pub struct ShmidDs {
    pub perm: IpcPerm,
    pub segsz: usize,
    pub atime: i64,
    pub dtime: i64,
    pub ctime: i64,
    pub cpid: i32,
    pub lpid: i32,
    pub nattch: u64,
    pub reserved5: u64,
    pub reserved6: u64,
}

#[repr(C)]
pub struct MsqidDs {
    pub perm: IpcPerm,
    pub stime: i64,
    pub rtime: i64,
    pub ctime: i64,
    pub cbytes: u64,
    pub qnum: u64,
    pub qbytes: u64,
    pub lspid: i32,
    pub lrpid: i32,
    pub unused4: u64,
    pub unused5: u64,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Sembuf {
    pub sem_num: u16,
    pub sem_op: i16,
    pub sem_flg: i16,
}

#[repr(C)]
pub struct Seminfo {
    pub semmap: c_int,
    pub semmni: c_int,
    pub semmns: c_int,
    pub semmnu: c_int,
    pub semmsl: c_int,
    pub semopm: c_int,
    pub semume: c_int,
    pub semusz: c_int,
    pub semvmx: c_int,
    pub semaem: c_int,
}

pub struct SharedMemMap {
    pub addr: Word,
    pub size: usize,
    pub namespace: *mut Namespace,
    pub shm_index: usize,
    pub in_shmid: bool,
    pub in_process: bool,
}

pub struct SharedMem {
    pub key: i32,
    pub generation: u16,
    pub valid: bool,
    pub rmid_pending: bool,
    pub fd: c_int,
    pub stats: ShmidDs,
    pub mappings: Vec<*mut SharedMemMap>,
}

pub struct Namespace {
    pub queues: Vec<MsgQueue>,
    pub semaphores: Vec<Semaphore>,
    pub shms: Vec<SharedMem>,
}

pub struct Process {
    pub pgid: i32,
    pub mapped_shms: Vec<*mut SharedMemMap>,
}

#[repr(C)]
pub struct Config {
    pub ipc_namespace: *mut Namespace,
    pub process: *mut Process,
    pub wait_reason: WaitReason,
    pub wait_state: WaitState,
    pub chain_state: ChainState,
    pub status_after_wait: Word,
    pub waiting_object_index: usize,
    pub msgrcv_msgp: Word,
    pub msgrcv_msgsz: usize,
    pub msgrcv_msgtyp: c_int,
    pub msgrcv_msgflg: Word,
    pub semop_sops: *mut Sembuf,
    pub semop_nsops: usize,
    pub shmat_guest_buf: Word,
    pub shmat_socket_fd: c_int,
    pub shmat_mem_fd: c_int,
}

static FILTERED_SYSNUMS: [FilteredSysnum; 13] = [
    FilteredSysnum { value: PR_msgget, flags: 0 },
    FilteredSysnum { value: PR_msgsnd, flags: 0 },
    FilteredSysnum { value: PR_msgrcv, flags: 0 },
    FilteredSysnum { value: PR_msgctl, flags: 0 },
    FilteredSysnum { value: PR_semget, flags: 0 },
    FilteredSysnum { value: PR_semop, flags: 0 },
    FilteredSysnum { value: PR_semtimedop, flags: 0 },
    FilteredSysnum { value: PR_semctl, flags: 0 },
    FilteredSysnum { value: PR_shmget, flags: 0 },
    FilteredSysnum { value: PR_shmat, flags: 0 },
    FilteredSysnum { value: PR_shmdt, flags: 0 },
    FilteredSysnum { value: PR_shmctl, flags: 0 },
    FilteredSysnum { value: PR_void, flags: 0 },
];

/// `sysvipc_get_config()`.
pub unsafe fn get_config(tracee: &Tracee) -> *mut Config {
    let extension = get_extension(tracee, Callback::Sysvipc);
    if extension.is_null() {
        return std::ptr::null_mut();
    }
    (*extension).config as *mut Config
}

unsafe fn namespace(config: *mut Config) -> &'static mut Namespace {
    &mut *(*config).ipc_namespace
}

unsafe fn process(config: *mut Config) -> &'static mut Process {
    &mut *(*config).process
}

fn object_id(index: usize, generation: u16) -> Word {
    ((index + 1) as Word) | ((generation as Word) << 12)
}

unsafe fn drop_namespace(namespace: *mut Namespace) {
    let ns = &mut *namespace;
    for queue in ns.queues.iter_mut() {
        queue.items.clear();
    }
    for sem in ns.semaphores.iter_mut() {
        sem.sems.clear();
    }
    for shm in ns.shms.iter_mut() {
        shm.mappings.clear();
    }
    ns.queues.clear();
    ns.semaphores.clear();
    ns.shms.clear();
}

unsafe fn namespace_destructor(namespace: *mut u8) -> c_int {
    drop_namespace(namespace as *mut Namespace);
    0
}

unsafe fn process_destructor(process: *mut u8) -> c_int {
    let process = &mut *(process as *mut Process);
    process.mapped_shms.clear();
    0
}

// ---------------------------------------------------------------------------
// Message queues
// ---------------------------------------------------------------------------

unsafe fn msgget(tracee: &mut Tracee, config: *mut Config) -> c_int {
    let queue_id = peek_reg(tracee, RegVersion::Current, SYSARG_1);
    let msgflg = peek_reg(tracee, RegVersion::Current, SYSARG_2);
    let ns = namespace(config);
    let mut unused_slot = 0;
    let mut queue_index = 0;
    let mut found_unused_slot = false;
    let mut found_queue = false;
    while queue_index < ns.queues.len() {
        let queue = &ns.queues[queue_index];
        if queue.valid {
            if queue_id != IPC_PRIVATE && queue.key == queue_id as i32 {
                found_queue = true;
                break;
            }
        } else if !found_unused_slot {
            unused_slot = queue_index;
            found_unused_slot = true;
        }
        queue_index += 1;
    }
    if !found_queue {
        if msgflg & IPC_CREAT == 0 {
            return -libc::ENOENT;
        }
        if found_unused_slot {
            queue_index = unused_slot;
        } else {
            queue_index = ns.queues.len();
            ns.queues.push(MsgQueue {
                key: queue_id as i32,
                generation: 0,
                valid: true,
                items: Vec::new(),
                stats: unsafe { std::mem::zeroed() },
            });
            ns.queues[queue_index].stats.qbytes = (1024 * 64) as _;
            return object_id(queue_index, 0) as c_int;
        }
        let queue = &mut ns.queues[queue_index];
        queue.key = queue_id as i32;
        queue.valid = true;
        queue.items = Vec::new();
        queue.stats = unsafe { std::mem::zeroed() };
        queue.stats.qbytes = (1024 * 64) as _;
    } else if msgflg & IPC_CREAT != 0 && msgflg & IPC_EXCL != 0 {
        return -libc::EEXIST;
    }
    let queue = &ns.queues[queue_index];
    object_id(queue_index, queue.generation) as c_int
}

fn msg_match(sender_type: c_long, receiver_filter: c_int, receiver_flag: Word) -> bool {
    let mut matched = receiver_filter == 0
        || sender_type == receiver_filter as c_long
        || (receiver_filter < 0 && sender_type <= -receiver_filter as c_long);
    if receiver_flag & MSG_EXCEPT != 0 {
        matched = !matched;
    }
    matched
}

unsafe fn msg_deliver(
    tracee: &mut Tracee,
    config: *mut Config,
    queue: &mut MsgQueue,
    position: usize,
    delivery_time: i64,
) -> c_int {
    let mut msgsz = (*config).msgrcv_msgsz;
    let (mtype, mtext_len) = {
        let item = &queue.items[position];
        (item.mtype, item.mtext.len())
    };
    if mtext_len > msgsz {
        if (*config).msgrcv_msgflg & MSG_NOERROR == 0 {
            return -libc::E2BIG;
        }
    } else {
        msgsz = mtext_len;
    }
    let status = write_data(tracee, (*config).msgrcv_msgp, &mtype as *const c_long as *const u8, std::mem::size_of::<c_long>() as Word);
    if status < 0 {
        return status;
    }
    let status = write_data(tracee, (*config).msgrcv_msgp + std::mem::size_of::<c_long>() as Word, queue.items[position].mtext.as_ptr(), msgsz as Word);
    if status < 0 {
        return status;
    }
    queue.stats.lrpid = tracee.pid as _;
    queue.stats.rtime = delivery_time as _;
    msgsz as c_int
}

unsafe fn msgsnd(tracee: &mut Tracee, config: *mut Config) -> c_int {
    let object_id = peek_reg(tracee, RegVersion::Current, SYSARG_1);
    let msgp = peek_reg(tracee, RegVersion::Current, SYSARG_2);
    let msgsz = peek_reg(tracee, RegVersion::Current, SYSARG_3) as usize;
    if msgsz > SYSVIPC_MAX_MSG_SIZE {
        return -libc::EINVAL;
    }
    let ns = namespace(config);
    let index = (object_id & 0xFFF) as usize;
    if index == 0 || index > ns.queues.len() {
        return -libc::EINVAL;
    }
    let queue_index = index - 1;
    let queue = &mut ns.queues[queue_index];
    if !queue.valid || queue.generation as Word != (object_id >> 12) & 0xFFFF {
        return -libc::EINVAL;
    }
    let mut mtype: c_long = 0;
    let status = read_data(tracee, &mut mtype as *mut c_long as *mut u8, msgp, std::mem::size_of::<c_long>() as Word);
    if status < 0 {
        return status;
    }
    if mtype < 1 {
        return -libc::EINVAL;
    }
    let mut mtext = vec![0u8; msgsz];
    let status = read_data(tracee, mtext.as_mut_ptr(), msgp + std::mem::size_of::<c_long>() as Word, msgsz as Word);
    if status < 0 {
        return status;
    }
    let current_time = unsafe { libc::time(std::ptr::null_mut()) };
    queue.stats.lspid = tracee.pid as _;
    queue.stats.stime = current_time as _;

    for other in crate::tracee::tracees_snapshot() {
        if other.is_null() || other == tracee as *mut Tracee {
            continue;
        }
        let other_config = get_config(&*other);
        if other_config.is_null() || (*other_config).ipc_namespace != (*config).ipc_namespace {
            continue;
        }
        if (*other_config).wait_reason == WaitReason::QueueRecv
            && (*other_config).waiting_object_index == queue_index
            && msg_match(mtype, (*other_config).msgrcv_msgtyp, (*other_config).msgrcv_msgflg)
        {
            (*other_config).chain_state = ChainState::MsgrcvRetry;
            wake_tracee(&mut *other, other_config, -libc::EAGAIN);
            break;
        }
    }

    queue.items.push(MsgItem { mtype, mtext });
    queue.stats.qnum += 1;
    queue.stats.cbytes += msgsz as u64;

    0
}

unsafe fn do_msgrcv(tracee: &mut Tracee, config: *mut Config, queue_index: usize) -> c_int {
    if ((*config).msgrcv_msgsz as isize) < 0 {
        return -libc::EINVAL;
    }
    let flags = (*config).msgrcv_msgflg;
    if flags & !(IPC_NOWAIT | MSG_NOERROR | MSG_COPY | MSG_EXCEPT) != 0 {
        return -libc::EINVAL;
    }
    let copy = flags & MSG_COPY != 0;
    if copy {
        if flags & IPC_NOWAIT == 0 {
            return -libc::EINVAL;
        }
        if flags & MSG_EXCEPT != 0 {
            return -libc::EINVAL;
        }
    }
    let queue = &mut namespace(config).queues[queue_index];
    let position = if copy {
        let index = (*config).msgrcv_msgtyp as usize;
        if index >= queue.items.len() {
            return -libc::ENOMSG;
        }
        index
    } else {
        match queue.items.iter().position(|item| {
            msg_match(item.mtype, (*config).msgrcv_msgtyp, (*config).msgrcv_msgflg)
        }) {
            Some(index) => index,
            None => {
                if flags & IPC_NOWAIT != 0 {
                    return -libc::ENOMSG;
                }
                (*config).wait_reason = WaitReason::QueueRecv;
                (*config).waiting_object_index = queue_index;
                return 0;
            }
        }
    };
    let mtext_len = queue.items[position].mtext.len();
    let now = unsafe { libc::time(std::ptr::null_mut()) };
    let status = msg_deliver(tracee, config, queue, position, now);
    if status >= 0 && !copy {
        queue.stats.qnum -= 1;
        queue.stats.cbytes -= mtext_len as u64;
        queue.items.remove(position);
    }
    status
}

unsafe fn msgrcv(tracee: &mut Tracee, config: *mut Config) -> c_int {
    let object_id = peek_reg(tracee, RegVersion::Current, SYSARG_1);
    let ns = namespace(config);
    let index = (object_id & 0xFFF) as usize;
    if index == 0 || index > ns.queues.len() {
        return -libc::EINVAL;
    }
    (*config).msgrcv_msgp = peek_reg(tracee, RegVersion::Current, SYSARG_2);
    (*config).msgrcv_msgsz = peek_reg(tracee, RegVersion::Current, SYSARG_3) as usize;
    (*config).msgrcv_msgtyp = peek_reg(tracee, RegVersion::Current, SYSARG_4) as c_int;
    (*config).msgrcv_msgflg = peek_reg(tracee, RegVersion::Current, SYSARG_5);
    do_msgrcv(tracee, config, index - 1)
}

unsafe fn msgrcv_retry(tracee: &mut Tracee, config: *mut Config) -> c_int {
    let mut status = (*config).status_after_wait as c_int;
    if status == -libc::EAGAIN {
        let queue_index = (*config).waiting_object_index;
        status = do_msgrcv(tracee, config, queue_index);
        if (*config).wait_reason != WaitReason::NotWaiting {
            status = -libc::EINTR;
            (*config).wait_reason = WaitReason::NotWaiting;
        }
    }
    (*config).chain_state = ChainState::NotChained;
    status
}

unsafe fn msgctl(tracee: &mut Tracee, config: *mut Config) -> c_int {
    let object_id = peek_reg(tracee, RegVersion::Current, SYSARG_1);
    let ns = namespace(config);
    let index = (object_id & 0xFFF) as usize;
    if index == 0 || index > ns.queues.len() {
        return -libc::EINVAL;
    }
    let queue_index = index - 1;
    let cmd = peek_reg(tracee, RegVersion::Current, SYSARG_2) as c_int;
    let buf = peek_reg(tracee, RegVersion::Current, SYSARG_3);
    let queue = &mut ns.queues[queue_index];
    if !queue.valid || queue.generation as Word != (object_id >> 12) & 0xFFFF {
        return -libc::EINVAL;
    }
    match cmd {
        IPC_RMID | (IPC_RMID | SYSVIPC_IPC_64) => {
            for other in crate::tracee::tracees_snapshot() {
                if other.is_null() || other == tracee as *mut Tracee {
                    continue;
                }
                let other_config = get_config(&*other);
                if other_config.is_null() || (*other_config).ipc_namespace != (*config).ipc_namespace {
                    continue;
                }
                if (*other_config).wait_reason == WaitReason::QueueRecv
                    && (*other_config).waiting_object_index == queue_index
                {
                    wake_tracee(&mut *other, other_config, -libc::EIDRM);
                }
            }
            queue.valid = false;
            queue.generation = queue.generation.wrapping_add(1);
            queue.items.clear();
            0
        }
        IPC_STAT | (IPC_STAT | SYSVIPC_IPC_64) => {
            let status = write_data(tracee, buf, &queue.stats as *const MsqidDs as *const u8, std::mem::size_of::<MsqidDs>() as Word);
            if status < 0 { status } else { 0 }
        }
        _ => -libc::EINVAL,
    }
}

// ---------------------------------------------------------------------------
// Semaphores
// ---------------------------------------------------------------------------

unsafe fn semget(tracee: &mut Tracee, config: *mut Config) -> c_int {
    let semaphore_id = peek_reg(tracee, RegVersion::Current, SYSARG_1);
    let nsems = peek_reg(tracee, RegVersion::Current, SYSARG_2) as c_int;
    let semflg = peek_reg(tracee, RegVersion::Current, SYSARG_3);
    if nsems <= 0 || nsems as usize > SYSVIPC_MAX_NSEMS {
        return -libc::EINVAL;
    }
    let ns = namespace(config);
    let mut unused_slot = 0;
    let mut semaphore_index = 0;
    let mut found_unused_slot = false;
    let mut found = false;
    while semaphore_index < ns.semaphores.len() {
        let sem = &ns.semaphores[semaphore_index];
        if sem.valid {
            if semaphore_id != IPC_PRIVATE && sem.key == semaphore_id as i32 {
                found = true;
                break;
            }
        } else if !found_unused_slot {
            unused_slot = semaphore_index;
            found_unused_slot = true;
        }
        semaphore_index += 1;
    }
    if !found {
        if semflg & IPC_CREAT == 0 {
            return -libc::ENOENT;
        }
        if found_unused_slot {
            semaphore_index = unused_slot;
            let sem = &mut ns.semaphores[semaphore_index];
            sem.key = semaphore_id as i32;
            sem.valid = true;
            sem.sems = vec![0; nsems as usize];
        } else {
            if ns.semaphores.len() >= SYSVIPC_MAX_SEMS {
                return -libc::ENOSPC;
            }
            semaphore_index = ns.semaphores.len();
            ns.semaphores.push(Semaphore {
                key: semaphore_id as i32,
                generation: 0,
                valid: true,
                sems: vec![0; nsems as usize],
            });
        }
    } else {
        if semflg & IPC_CREAT != 0 && semflg & IPC_EXCL != 0 {
            return -libc::EEXIST;
        }
        let sem = &ns.semaphores[semaphore_index];
        if sem.sems.len() < nsems as usize {
            return -libc::EINVAL;
        }
    }
    let sem = &ns.semaphores[semaphore_index];
    object_id(semaphore_index, sem.generation) as c_int
}

unsafe fn sem_check(config: *mut Config, semaphore_index: usize, out_wait_type: Option<&mut u8>) -> c_int {
    let nsops = (*config).semop_nsops;
    let sops = std::slice::from_raw_parts((*config).semop_sops, nsops);
    let semaphore = &mut namespace(config).semaphores[semaphore_index];
    let mut new_sems = semaphore.sems.clone();
    let mut out_wait_type = out_wait_type;
    for i in 0..nsops {
        let op = sops[i].sem_op as i32;
        let sem_num = sops[i].sem_num as usize;
        if op == 0 {
            if new_sems[sem_num] != 0 {
                if sops[i].sem_flg as c_int & IPC_NOWAIT as c_int != 0 {
                    return -libc::EAGAIN;
                }
                if let Some(ref mut wait) = out_wait_type {
                    **wait = b'z';
                }
                return 1;
            }
        } else {
            let new_value = new_sems[sem_num] as i32 + op;
            if new_value < 0 {
                if sops[i].sem_flg as c_int & IPC_NOWAIT as c_int != 0 {
                    return -libc::EAGAIN;
                }
                if let Some(ref mut wait) = out_wait_type {
                    **wait = b'n';
                }
                return 1;
            }
            if new_value > SYSVIPC_MAX_SEMVAL {
                return -libc::ERANGE;
            }
            new_sems[sem_num] = new_value as u16;
        }
    }
    semaphore.sems = new_sems;
    0
}

unsafe fn semop(tracee: &mut Tracee, config: *mut Config) -> c_int {
    let object_id = peek_reg(tracee, RegVersion::Current, SYSARG_1);
    let ns = namespace(config);
    let index = (object_id & 0xFFF) as usize;
    if index == 0 || index > ns.semaphores.len() {
        return -libc::EINVAL;
    }
    let semaphore_index = index - 1;
    let semaphore = &ns.semaphores[semaphore_index];
    if !semaphore.valid || semaphore.generation as Word != (object_id >> 12) & 0xFFFF {
        return -libc::EINVAL;
    }
    let sops_ptr = peek_reg(tracee, RegVersion::Current, SYSARG_2);
    let nsops = peek_reg(tracee, RegVersion::Current, SYSARG_3) as usize;
    if nsops > SYSVIPC_MAX_NSOPS {
        return -libc::E2BIG;
    }
    if nsops == 0 {
        return -libc::EINVAL;
    }
    let mut sops = vec![Sembuf { sem_num: 0, sem_op: 0, sem_flg: 0 }; nsops];
    let status = read_data(tracee, sops.as_mut_ptr() as *mut u8, sops_ptr, (std::mem::size_of::<Sembuf>() * nsops) as Word);
    if status < 0 {
        return status;
    }
    for sop in &sops {
        if sop.sem_num as usize >= semaphore.sems.len() {
            return -libc::EFBIG;
        }
    }
    let leaked = Box::into_raw(sops.into_boxed_slice()) as *mut Sembuf;
    (*config).wait_reason = WaitReason::Semop;
    (*config).waiting_object_index = semaphore_index;
    (*config).semop_sops = leaked;
    (*config).semop_nsops = nsops;
    let this_status = sem_check(config, semaphore_index, None);

    for other in crate::tracee::tracees_snapshot() {
        if other.is_null() {
            continue;
        }
        let other_config = get_config(&*other);
        if other_config.is_null() || other_config == config
            || (*other_config).ipc_namespace != (*config).ipc_namespace
        {
            continue;
        }
        if (*other_config).wait_reason == WaitReason::Semop
            && (*other_config).waiting_object_index == semaphore_index
        {
            let other_status = sem_check(other_config, semaphore_index, None);
            if other_status != 1 {
                free_sops(other_config);
                wake_tracee(&mut *other, other_config, other_status);
            }
        }
    }

    if this_status == 1 {
        0
    } else {
        free_sops(config);
        (*config).wait_reason = WaitReason::NotWaiting;
        this_status
    }
}

unsafe fn free_sops(config: *mut Config) {
    if !(*config).semop_sops.is_null() {
        let slice = std::ptr::slice_from_raw_parts_mut((*config).semop_sops, (*config).semop_nsops);
        drop(Box::from_raw(slice));
        (*config).semop_sops = std::ptr::null_mut();
        (*config).semop_nsops = 0;
    }
}

unsafe fn semop_timedout(_tracee: &mut Tracee, config: *mut Config) {
    free_sops(config);
    (*config).wait_reason = WaitReason::NotWaiting;
}

unsafe fn semctl(tracee: &mut Tracee, config: *mut Config) -> c_int {
    let object_id = peek_reg(tracee, RegVersion::Current, SYSARG_1);
    let ns = namespace(config);
    let index = (object_id & 0xFFF) as usize;
    if index == 0 || index > ns.semaphores.len() {
        return -libc::EINVAL;
    }
    let semaphore_index = index - 1;
    let semaphore = &mut ns.semaphores[semaphore_index];
    if !semaphore.valid || semaphore.generation as Word != (object_id >> 12) & 0xFFFF {
        return -libc::EINVAL;
    }
    let semnum = peek_reg(tracee, RegVersion::Current, SYSARG_2) as c_int;
    let cmd = peek_reg(tracee, RegVersion::Current, SYSARG_3) as c_int;
    let cmdarg = peek_reg(tracee, RegVersion::Current, SYSARG_4);
    match cmd & !SYSVIPC_IPC_64 {
        SYSVIPC_GETVAL => {
            if semnum < 0 || semnum as usize >= semaphore.sems.len() {
                return -libc::EINVAL;
            }
            semaphore.sems[semnum as usize] as c_int
        }
        SYSVIPC_SETVAL => {
            if cmdarg > SYSVIPC_MAX_SEMVAL as Word {
                return -libc::ERANGE;
            }
            if semnum < 0 || semnum as usize >= semaphore.sems.len() {
                return -libc::EINVAL;
            }
            semaphore.sems[semnum as usize] = cmdarg as u16;
            0
        }
        SYSVIPC_GETALL => {
            let status = write_data(tracee, cmdarg, semaphore.sems.as_ptr() as *const u8, semaphore.sems.len() as Word * 2);
            if status < 0 { status } else { 0 }
        }
        IPC_RMID => {
            for other in crate::tracee::tracees_snapshot() {
                if other.is_null() || other == tracee as *mut Tracee {
                    continue;
                }
                let other_config = get_config(&*other);
                if other_config.is_null() || (*other_config).ipc_namespace != (*config).ipc_namespace {
                    continue;
                }
                if (*other_config).wait_reason == WaitReason::Semop
                    && (*other_config).waiting_object_index == semaphore_index
                {
                    wake_tracee(&mut *other, other_config, -libc::EIDRM);
                }
            }
            semaphore.valid = false;
            semaphore.generation = semaphore.generation.wrapping_add(1);
            semaphore.sems.clear();
            0
        }
        IPC_INFO | SYSVIPC_SEM_INFO => {
            let mut info = Seminfo {
                semmap: 0,
                semmni: SYSVIPC_MAX_SEMS as c_int,
                semmns: (SYSVIPC_MAX_SEMS * SYSVIPC_MAX_NSEMS) as c_int,
                semmnu: 0,
                semmsl: SYSVIPC_MAX_NSEMS as c_int,
                semopm: SYSVIPC_MAX_NSOPS as c_int,
                semume: 0,
                semusz: 0,
                semvmx: SYSVIPC_MAX_SEMVAL,
                semaem: 0,
            };
            if cmd == SYSVIPC_SEM_INFO {
                info.semusz = ns.semaphores.len() as c_int;
                for sem in &ns.semaphores {
                    info.semaem += sem.sems.len() as c_int;
                }
            }
            let status = write_data(tracee, cmdarg, &info as *const Seminfo as *const u8, std::mem::size_of::<Seminfo>() as Word);
            if status < 0 { status } else { 0 }
        }
        _ => -libc::EINVAL,
    }
}

// ---------------------------------------------------------------------------
// Shared memory
// ---------------------------------------------------------------------------

#[repr(i32)]
enum HelperOp {
    Distribute,
    Alloc,
    Free,
}

#[repr(C)]
struct HelperRequest {
    op: HelperOp,
    fd: c_int,
    size: usize,
    key: Word,
}

struct HelperState {
    launched: bool,
    address: libc::sockaddr_un,
    proot2helper: c_int,
    helper2proot: c_int,
}

static mut HELPER: HelperState = HelperState {
    launched: false,
    address: unsafe { std::mem::zeroed() },
    proot2helper: -1,
    helper2proot: -1,
};

unsafe fn send_helper_request(request: &HelperRequest, response: *mut c_void, response_size: usize) {
    if !HELPER.launched {
        let mut pipe_proot2helper = [0; 2];
        let mut pipe_helper2proot = [0; 2];
        if libc::pipe2(pipe_proot2helper.as_mut_ptr(), libc::O_CLOEXEC) < 0 {
            return;
        }
        if libc::pipe2(pipe_helper2proot.as_mut_ptr(), libc::O_CLOEXEC) < 0 {
            libc::close(pipe_proot2helper[0]);
            libc::close(pipe_proot2helper[1]);
            return;
        }
        let forked = libc::fork();
        if forked == 0 {
            libc::close(pipe_proot2helper[1]);
            libc::close(pipe_helper2proot[0]);
            libc::dup2(pipe_proot2helper[0], 0);
            libc::dup2(pipe_helper2proot[1], 1);
            libc::close(pipe_proot2helper[0]);
            libc::close(pipe_helper2proot[1]);
            libc::fcntl(0, libc::F_SETFL, 0);
            libc::fcntl(1, libc::F_SETFL, 0);
            let second = libc::fork();
            if second == 0 {
                let program = b"/proc/self/exe\0";
                let arg0 = b"proot\0";
                let arg1 = b"--shm-helper\0";
                libc::execl(program.as_ptr() as *const c_char, arg0.as_ptr() as *const c_char, arg1.as_ptr() as *const c_char, std::ptr::null::<c_char>());
                libc::_exit(1);
            }
            libc::_exit(if second < 0 { 1 } else { 0 });
        } else if forked < 0 {
            libc::close(pipe_proot2helper[0]);
            libc::close(pipe_proot2helper[1]);
            libc::close(pipe_helper2proot[0]);
            libc::close(pipe_helper2proot[1]);
            return;
        } else {
            libc::close(pipe_proot2helper[0]);
            libc::close(pipe_helper2proot[1]);
            let mut address: libc::sockaddr_un = std::mem::zeroed();
            let mut read = 0usize;
            while read < SYSVIPC_SHMHELPER_SOCKET_LEN {
                let status = libc::read(
                    pipe_helper2proot[0],
                    address.sun_path.as_mut_ptr().add(read) as *mut c_void,
                    SYSVIPC_SHMHELPER_SOCKET_LEN - read,
                );
                if status <= 0 {
                    break;
                }
                read += status as usize;
            }
            if read != SYSVIPC_SHMHELPER_SOCKET_LEN {
                libc::close(pipe_proot2helper[1]);
                libc::close(pipe_helper2proot[0]);
                return;
            }
            address.sun_family = libc::AF_UNIX as u16;
            HELPER.address = address;
            HELPER.launched = true;
            HELPER.proot2helper = pipe_proot2helper[1];
            HELPER.helper2proot = pipe_helper2proot[0];
        }
    }

    let request_ptr = request as *const HelperRequest as *const c_void;
    let mut offset = 0usize;
    let request_size = std::mem::size_of::<HelperRequest>();
    while offset < request_size {
        let status = libc::write(HELPER.proot2helper, (request_ptr as *const u8).add(offset) as *const c_void, request_size - offset);
        if status <= 0 {
            break;
        }
        offset += status as usize;
    }
    let mut response = response as *mut u8;
    let mut remaining = response_size;
    while remaining > 0 {
        let status = libc::read(HELPER.helper2proot, response as *mut c_void, remaining);
        if status <= 0 {
            break;
        }
        response = response.add(status as usize);
        remaining -= status as usize;
    }
}

unsafe fn shmget(tracee: &mut Tracee, config: *mut Config) -> c_int {
    let shm_key = peek_reg(tracee, RegVersion::Current, SYSARG_1);
    let shm_size = peek_reg(tracee, RegVersion::Current, SYSARG_2) as usize;
    let shmflg = peek_reg(tracee, RegVersion::Current, SYSARG_3);
    let ns = namespace(config);
    let mut unused_slot = 0;
    let mut shm_index = 0;
    let mut found_unused_slot = false;
    let mut found = false;
    while shm_index < ns.shms.len() {
        let shm = &ns.shms[shm_index];
        if shm.valid {
            if shm_key != IPC_PRIVATE && shm.key == shm_key as i32 {
                found = true;
                break;
            }
        } else if !found_unused_slot {
            unused_slot = shm_index;
            found_unused_slot = true;
        }
        shm_index += 1;
    }
    if !found {
        if shmflg & IPC_CREAT == 0 {
            return -libc::ENOENT;
        }
        if !found_unused_slot {
            if ns.shms.len() >= 4096 {
                return -libc::ENOSPC;
            }
            shm_index = ns.shms.len();
            ns.shms.push(SharedMem {
                key: 0,
                generation: 0,
                valid: false,
                rmid_pending: false,
                fd: -1,
                stats: unsafe { std::mem::zeroed() },
                mappings: Vec::new(),
            });
        } else {
            shm_index = unused_slot;
        }
        let shm = &mut ns.shms[shm_index];
        let request = HelperRequest {
            op: HelperOp::Alloc,
            fd: ((shm_index + 1) | (shm.generation as usize) << 12) as c_int,
            size: shm_size,
            key: 0,
        };
        let mut fd: c_int = -1;
        send_helper_request(&request, &mut fd as *mut c_int as *mut c_void, std::mem::size_of::<c_int>());
        if fd < 0 {
            return -libc::ENOSPC;
        }
        shm.fd = fd;
        shm.stats.segsz = shm_size;
        shm.stats.perm.mode = (shmflg & 0o777) as u16;
        shm.stats.cpid = process(config).pgid;
        shm.key = shm_key as i32;
        shm.valid = true;
        shm.mappings = Vec::new();
        object_id(shm_index, shm.generation) as c_int
    } else {
        if shmflg & IPC_CREAT != 0 && shmflg & IPC_EXCL != 0 {
            return -libc::EEXIST;
        }
        let shm = &ns.shms[shm_index];
        if shm_size != 0 && shm_size != shm.stats.segsz {
            return -libc::EINVAL;
        }
        object_id(shm_index, shm.generation) as c_int
    }
}

unsafe fn do_rmid(shm: *mut SharedMem) {
    if !(*shm).mappings.is_empty() {
        return;
    }
    let request = HelperRequest {
        op: HelperOp::Free,
        fd: (*shm).fd,
        size: 0,
        key: 0,
    };
    send_helper_request(&request, std::ptr::null_mut(), 0);
    (*shm).valid = false;
    (*shm).rmid_pending = false;
    (*shm).generation = (*shm).generation.wrapping_add(1);
    (*shm).fd = -1;
    (*shm).mappings = Vec::new();
}

unsafe fn drop_mapping(mapping: *mut SharedMemMap) {
    if mapping.is_null() {
        return;
    }
    let map = &mut *mapping;
    let ns = &mut *map.namespace;
    if map.in_shmid && map.shm_index < ns.shms.len() {
        let shm = &mut ns.shms[map.shm_index];
        shm.mappings.retain(|other| *other != mapping);
    }
    map.in_shmid = false;
    let map = &mut *mapping;
    for tracee in crate::tracee::tracees_snapshot() {
        if tracee.is_null() {
            continue;
        }
        let config = get_config(&*tracee);
        if config.is_null() {
            continue;
        }
        let process = &mut *(*config).process;
        process.mapped_shms.retain(|other| *other != mapping);
    }
    let ns = &mut *(*mapping).namespace;
    if (*mapping).in_shmid && (*mapping).shm_index < ns.shms.len() {
        let shm = &mut ns.shms[(*mapping).shm_index];
        if shm.mappings.is_empty() && shm.rmid_pending {
            do_rmid(shm);
        }
    }
    drop(Box::from_raw(mapping));
}

unsafe fn wake_pending_shmat() {
    for other in crate::tracee::tracees_snapshot() {
        if other.is_null() {
            continue;
        }
        let other_config = get_config(&*other);
        if other_config.is_null() {
            continue;
        }
        if (*other_config).wait_reason == WaitReason::ShmatHelperBusy {
            wake_tracee(&mut *other, other_config, 0);
            register_chained_syscall(&mut *other, PR_socket, libc::AF_UNIX as Word, libc::SOCK_SEQPACKET as Word, 0, 0, 0, 0);
            (*other_config).chain_state = ChainState::ShmatSocket;
            return;
        }
    }
}

unsafe fn shmat(tracee: &mut Tracee, config: *mut Config) -> c_int {
    let object_id = peek_reg(tracee, RegVersion::Current, SYSARG_1);
    let ns = namespace(config);
    let index = (object_id & 0xFFF) as usize;
    if index == 0 || index > ns.shms.len() {
        return -libc::EINVAL;
    }
    let shm_index = index - 1;
    if !ns.shms[shm_index].valid || ns.shms[shm_index].generation as Word != (object_id >> 12) & 0xFFFF {
        return -libc::EINVAL;
    }
    (*config).waiting_object_index = shm_index;
    let mapping = Box::into_raw(Box::new(SharedMemMap {
        addr: 0,
        size: 0,
        namespace: (*config).ipc_namespace,
        shm_index,
        in_shmid: true,
        in_process: true,
    }));
    (*config).process.as_mut().unwrap().mapped_shms.insert(0, mapping);
    let shm = &mut ns.shms[shm_index];
    shm.mappings.insert(0, mapping);

    for other in crate::tracee::tracees_snapshot() {
        if other.is_null() {
            continue;
        }
        let other_config = get_config(&*other);
        if other_config.is_null() || other_config == config {
            continue;
        }
        if (*other_config).chain_state as i32 > ChainState::ShmatSocket as i32
            && (*other_config).chain_state as i32 <= ChainState::ShmatMmap as i32
        {
            (*config).wait_reason = WaitReason::ShmatHelperBusy;
            return 0;
        }
    }

    crate::sysnum::set_sysnum(tracee, PR_socket);
    poke_reg(tracee, SYSARG_1, libc::AF_UNIX as Word);
    poke_reg(tracee, SYSARG_2, libc::SOCK_SEQPACKET as Word);
    poke_reg(tracee, SYSARG_3, 0);
    (*config).chain_state = ChainState::ShmatSocket;
    0
}

unsafe fn find_pending_mapping(config: *mut Config, shm_index: usize) -> *mut SharedMemMap {
    let process = &mut *(*config).process;
    for mapping in &process.mapped_shms {
        if (**mapping).size == 0
            && (**mapping).shm_index == shm_index
            && (**mapping).namespace == (*config).ipc_namespace
        {
            return *mapping;
        }
    }
    std::ptr::null_mut()
}

#[repr(C)]
struct RecvMsgPointers {
    msghdr_ptr: Word,
    cmsg_controllen_ptr: Word,
    cmsg_control_ptr: Word,
}

unsafe fn shm_recvmsg_pointers(tracee: &mut Tracee, guest_buf: Word, do_write: bool) -> Option<RecvMsgPointers> {
    let is32 = crate::abi::is_32on64_mode(tracee);
    let ptr_len: Word = if is32 { 4 } else { 8 };
    let buf_end = guest_buf + std::mem::size_of::<libc::sockaddr_un>() as Word;
    let data_addr = buf_end - 4;
    let data_iov_length = data_addr - ptr_len;
    let data_iov_addr = data_iov_length - ptr_len;
    let msghdr_flags = data_iov_addr - ptr_len;
    let msghdr_controllen = msghdr_flags - ptr_len;
    let msghdr_control = msghdr_controllen - ptr_len;
    let msghdr_iovlen = msghdr_control - ptr_len;
    let msghdr_iov = msghdr_iovlen - ptr_len;
    let msghdr = msghdr_iov - ptr_len * 2;
    if do_write {
        let mut data = [0u8; std::mem::size_of::<libc::sockaddr_un>()];
        let put = |data: &mut [u8], address: Word, value: Word| {
            let offset = (address - guest_buf) as usize;
            if is32 {
                data[offset..offset + 4].copy_from_slice(&(value as u32).to_ne_bytes());
            } else {
                data[offset..offset + 8].copy_from_slice(&(value as u64).to_ne_bytes());
            }
        };
        put(&mut data, data_iov_addr, data_addr);
        put(&mut data, data_iov_length, 1);
        put(&mut data, msghdr_iov, data_iov_addr);
        put(&mut data, msghdr_iovlen, 1);
        put(&mut data, msghdr_control, guest_buf);
        put(&mut data, msghdr_controllen, 20);
        let status = write_data(tracee, guest_buf, data.as_ptr(), data.len() as Word);
        if status < 0 {
            return None;
        }
    }
    Some(RecvMsgPointers {
        msghdr_ptr: msghdr,
        cmsg_controllen_ptr: msghdr_controllen,
        cmsg_control_ptr: guest_buf,
    })
}

unsafe fn shmat_chain(tracee: &mut Tracee, config: *mut Config) -> c_int {
    let shm_index = (*config).waiting_object_index;
    let shm = &mut namespace(config).shms[shm_index];
    match (*config).chain_state {
        ChainState::ShmatSocket => {
            (*config).shmat_socket_fd = peek_reg(tracee, RegVersion::Current, SYSARG_RESULT) as c_int;
            if (*config).shmat_socket_fd < 0 {
                (*config).chain_state = ChainState::NotChained;
                let mapping = find_pending_mapping(config, shm_index);
                drop_mapping(mapping);
                wake_pending_shmat();
                return -libc::ENOMEM;
            }
            let guest_addr = peek_reg(tracee, RegVersion::Current, STACK_POINTER) - std::mem::size_of::<libc::sockaddr_un>() as Word;
            if guest_addr == 0
                || write_data(tracee, guest_addr, std::ptr::addr_of!(HELPER.address) as *const u8, std::mem::size_of::<libc::sockaddr_un>() as Word) < 0
            {
                (*config).chain_state = ChainState::NotChained;
                let mapping = find_pending_mapping(config, shm_index);
                drop_mapping(mapping);
                wake_pending_shmat();
                return -libc::ENOMEM;
            }
            register_chained_syscall(tracee, PR_connect, (*config).shmat_socket_fd as Word, guest_addr, std::mem::size_of::<libc::sockaddr_un>() as Word, 0, 0, 0);
            (*config).shmat_guest_buf = guest_addr;
            (*config).chain_state = ChainState::ShmatConnect;
            1
        }
        ChainState::ShmatConnect => {
            if peek_reg(tracee, RegVersion::Current, SYSARG_RESULT) as c_int != 0 {
                close_fail(tracee, config, shm_index);
                return 1;
            }
            let pointers = match shm_recvmsg_pointers(tracee, (*config).shmat_guest_buf, true) {
                Some(value) => value,
                None => { close_fail(tracee, config, shm_index); return 1; }
            };
            let request = HelperRequest { op: HelperOp::Distribute, fd: shm.fd, size: 0, key: 0 };
            send_helper_request(&request, std::ptr::null_mut(), 0);
            register_chained_syscall(tracee, PR_recvmsg, (*config).shmat_socket_fd as Word, pointers.msghdr_ptr, 0, 0, 0, 0);
            (*config).chain_state = ChainState::ShmatRecvmsg;
            1
        }
        ChainState::ShmatRecvmsg => {
            let pointers = match shm_recvmsg_pointers(tracee, (*config).shmat_guest_buf, false) {
                Some(value) => value,
                None => { close_fail(tracee, config, shm_index); return 1; }
            };
            let mut cmsg: libc::cmsghdr = std::mem::zeroed();
            if read_data(tracee, &mut cmsg as *mut libc::cmsghdr as *mut u8, pointers.cmsg_control_ptr, std::mem::size_of::<libc::cmsghdr>() as Word) < 0
                || cmsg.cmsg_level != libc::SOL_SOCKET
                || cmsg.cmsg_type != libc::SCM_RIGHTS
            {
                close_fail(tracee, config, shm_index);
                return 1;
            }
            let mut fd: c_int = 0;
            if read_data(tracee, &mut fd as *mut c_int as *mut u8, pointers.cmsg_control_ptr + std::mem::size_of::<libc::cmsghdr>() as Word, 4) < 0
                || fd > 0xFFFF
            {
                close_fail(tracee, config, shm_index);
                return 1;
            }
            (*config).shmat_mem_fd = fd;
            let page_size = libc::sysconf(libc::_SC_PAGESIZE) as usize;
            let mut map_size = shm.stats.segsz;
            map_size = (map_size + page_size - 1) & !(page_size - 1);
            let mmap_sysnum = if crate::sysnum::detranslate_sysnum(crate::abi::get_abi(tracee), PR_mmap2) != crate::compat::SYSCALL_AVOIDER {
                PR_mmap2
            } else {
                PR_mmap
            };
            register_chained_syscall(tracee, mmap_sysnum, 0, map_size as Word, (libc::PROT_READ | libc::PROT_WRITE) as Word, libc::MAP_SHARED as Word, fd as Word, 0);
            (*config).chain_state = ChainState::ShmatMmap;
            1
        }
        ChainState::ShmatMmap => {
            let address = peek_reg(tracee, RegVersion::Current, SYSARG_RESULT);
            let mapping = find_pending_mapping(config, shm_index);
            if !mapping.is_null() {
                (*mapping).addr = address;
                (*mapping).size = peek_reg(tracee, RegVersion::Current, SYSARG_2) as usize;
            }
            register_chained_syscall(tracee, PR_close, (*config).shmat_mem_fd as Word, 0, 0, 0, 0, 0);
            register_chained_syscall(tracee, PR_close, (*config).shmat_socket_fd as Word, 0, 0, 0, 0, 0);
            force_chain_final_result(tracee, address);
            (*config).chain_state = ChainState::NotChained;
            wake_pending_shmat();
            1
        }
        _ => 0,
    }
}

unsafe fn close_fail(tracee: &mut Tracee, config: *mut Config, shm_index: usize) {
    register_chained_syscall(tracee, PR_close, (*config).shmat_socket_fd as Word, 0, 0, 0, 0, 0);
    force_chain_final_result(tracee, (-libc::ENOMEM) as Word);
    (*config).chain_state = ChainState::NotChained;
    drop_mapping(find_pending_mapping(config, shm_index));
    wake_pending_shmat();
}

unsafe fn shmdt(tracee: &mut Tracee, config: *mut Config) -> c_int {
    let address = peek_reg(tracee, RegVersion::Current, SYSARG_1);
    let process = &mut *(*config).process;
    for mapping in process.mapped_shms.clone() {
        if (*mapping).addr == address {
            crate::sysnum::set_sysnum(tracee, PR_munmap);
            poke_reg(tracee, SYSARG_2, (*mapping).size as Word);
            (*config).chain_state = ChainState::Single;
            drop_mapping(mapping);
            return 0;
        }
    }
    -libc::EINVAL
}

unsafe fn update_stats(shm: &mut SharedMem) {
    shm.stats.nattch = shm.mappings.len() as u64;
}

unsafe fn shmctl(tracee: &mut Tracee, config: *mut Config) -> c_int {
    let object_id = peek_reg(tracee, RegVersion::Current, SYSARG_1);
    let ns = namespace(config);
    let index = (object_id & 0xFFF) as usize;
    if index == 0 || index > ns.shms.len() {
        return -libc::EINVAL;
    }
    let shm_index = index - 1;
    let shm = &mut ns.shms[shm_index];
    if !shm.valid || shm.generation as Word != (object_id >> 12) & 0xFFFF {
        return -libc::EINVAL;
    }
    let cmd = peek_reg(tracee, RegVersion::Current, SYSARG_2) as c_int;
    let buf = peek_reg(tracee, RegVersion::Current, SYSARG_3);
    match cmd {
        IPC_RMID | (IPC_RMID | SYSVIPC_IPC_64) => {
            if shm.mappings.is_empty() {
                do_rmid(shm);
            } else {
                shm.rmid_pending = true;
            }
            0
        }
        IPC_STAT => {
            update_stats(shm);
            let status = write_data(tracee, buf, &shm.stats as *const ShmidDs as *const u8, std::mem::size_of::<ShmidDs>() as Word);
            if status < 0 { status } else { 0 }
        }
        _ => -libc::EINVAL,
    }
}

unsafe fn inherit_process(parent: *mut Process, child: *mut Process) {
    for mapping in (*parent).mapped_shms.clone() {
        let new_mapping = Box::into_raw(Box::new(SharedMemMap {
            addr: (*mapping).addr,
            size: (*mapping).size,
            namespace: (*mapping).namespace,
            shm_index: (*mapping).shm_index,
            in_shmid: true,
            in_process: true,
        }));
        let ns = &mut *(*mapping).namespace;
        if (*mapping).shm_index < ns.shms.len() {
            ns.shms[(*mapping).shm_index].mappings.insert(0, new_mapping);
        }
        (*child).mapped_shms.insert(0, new_mapping);
    }
}

unsafe fn remove_mappings_from_process(process: *mut Process) {
    for mapping in (*process).mapped_shms.clone() {
        drop_mapping(mapping);
    }
    (*process).mapped_shms.clear();
}

unsafe fn fill_proc(file: *mut libc::FILE, namespace: *mut Namespace) {
    if file.is_null() {
        return;
    }
    let header = b"       key      shmid perms                  size  cpid  lpid nattch   uid   gid  cuid  cgid      atime      dtime      ctime                   rss                  swap\n";
    libc::fwrite(header.as_ptr() as *const c_void, 1, header.len(), file);
    let page_size = libc::sysconf(libc::_SC_PAGESIZE) as usize;
    for (index, shm) in (*namespace).shms.iter_mut().enumerate() {
        if !shm.valid {
            continue;
        }
        update_stats(shm);
        let map_size = (shm.stats.segsz + page_size - 1) & !(page_size - 1);
        let line = format!(
            "{:10} {:10}  {:4o} {:21} {:5} {:5}  {:5} {:5} {:5} {:5} {:5} {:10} {:10} {:10} {:21} {:21}\n",
            shm.key,
            object_id(index, shm.generation) as i32,
            shm.stats.perm.mode,
            shm.stats.segsz,
            shm.stats.cpid,
            shm.stats.lpid,
            shm.stats.nattch,
            shm.stats.perm.uid,
            shm.stats.perm.gid,
            shm.stats.perm.cuid,
            shm.stats.perm.cgid,
            shm.stats.atime,
            shm.stats.dtime,
            shm.stats.ctime,
            map_size,
            0
        );
        libc::fwrite(line.as_ptr() as *const c_void, 1, line.len(), file);
    }
}

unsafe fn proc_handler(extension: &mut Extension, user_path: &[u8], base: *mut Vec<u8>) -> c_int {
    if user_path != b"/proc/sysvipc/shm" {
        return 0;
    }
    let tracee = crate::extension::tracee(extension) as *mut Tracee;
    let config = (*extension).config as *mut Config;
    let path = match create_temp_file((*tracee).ctx, "prootseq") {
        Some(path) => path,
        None => return -libc::ENOMEM,
    };
    let mut c_path = path.clone();
    c_path.push(0);
    let file = libc::fopen(c_path.as_ptr() as *const c_char, b"w\0".as_ptr() as *const c_char);
    if file.is_null() {
        return -libc::ENOMEM;
    }
    if !config.is_null() {
        fill_proc(file, (*config).ipc_namespace);
    }
    libc::fclose(file);
    if !base.is_null() {
        let mut output = path.clone();
        output.push(0);
        let length = output.len().min(PATH_MAX);
        unsafe { (*base).clear(); (*base).extend_from_slice(&output[..length]); }
    }
    1
}

// ---------------------------------------------------------------------------
// Common callback helpers
// ---------------------------------------------------------------------------

unsafe fn wake_tracee(tracee: &mut Tracee, config: *mut Config, status: c_int) {
    (*config).wait_reason = WaitReason::NotWaiting;
    (*config).status_after_wait = status as Word;
    if (*config).wait_state == WaitState::EnteredPpoll {
        (*config).wait_state = WaitState::SignaledPpoll;
        libc::syscall(libc::SYS_tkill, tracee.pid, libc::SIGSTOP);
        tracee.sigstop = crate::tracee::Sigstop::Ignored;
    } else if (*config).wait_state == WaitState::RestartedIntoPpoll {
        (*config).wait_state = WaitState::RestartedIntoPpollCanceled;
    }
}

unsafe fn syscall_common(tracee: &mut Tracee, config: *mut Config, from_sigsys: bool) -> c_int {
    let mut timeout = 0;
    let sysnum = crate::sysnum::get_sysnum(tracee, RegVersion::Current);
    let status = match sysnum {
        PR_msgget => msgget(tracee, config),
        PR_msgsnd => msgsnd(tracee, config),
        PR_msgrcv => msgrcv(tracee, config),
        PR_msgctl => msgctl(tracee, config),
        PR_semget => semget(tracee, config),
        PR_semtimedop => {
            timeout = peek_reg(tracee, RegVersion::Current, SYSARG_4);
            semop(tracee, config)
        }
        PR_semop => semop(tracee, config),
        PR_semctl => semctl(tracee, config),
        PR_shmget => shmget(tracee, config),
        PR_shmat => shmat(tracee, config),
        PR_shmdt => shmdt(tracee, config),
        PR_shmctl => shmctl(tracee, config),
        _ => return 0,
    };

    if (*config).chain_state != ChainState::NotChained {
        if (*config).chain_state == ChainState::Single {
            (*config).chain_state = ChainState::NotChained;
        }
        tracee.restart_how = crate::compat::PTRACE_SYSCALL as c_int;
        if from_sigsys {
            crate::seccomp::restart_syscall_after_seccomp(tracee);
            return 2;
        }
        return 1;
    } else if (*config).wait_reason != WaitReason::NotWaiting {
        poke_reg(tracee, SYSARG_1, 0);
        poke_reg(tracee, SYSARG_2, 0);
        poke_reg(tracee, SYSARG_3, timeout);
        poke_reg(tracee, SYSARG_4, 0);
        crate::sysnum::set_sysnum(tracee, PR_ppoll);
        tracee.restart_how = crate::compat::PTRACE_SYSCALL as c_int;
        if from_sigsys {
            (*config).wait_state = WaitState::RestartedIntoPpoll;
            crate::seccomp::restart_syscall_after_seccomp(tracee);
            return 2;
        }
        (*config).wait_state = WaitState::EnteredPpoll;
        1
    } else {
        if from_sigsys {
            set_result_after_seccomp(tracee, status);
            2
        } else {
            (*config).status_after_wait = status as Word;
            (*config).wait_state = WaitState::EnteredGetpid;
            crate::sysnum::set_sysnum(tracee, PR_getpid);
            tracee.restart_how = crate::compat::PTRACE_SYSCALL as c_int;
            1
        }
    }
}

unsafe fn set_result_after_seccomp(tracee: &mut Tracee, result: c_int) {
    crate::seccomp::set_result_after_seccomp_public(tracee, result as Word);
}

/// `sysvipc_callback()`.
pub unsafe fn callback(extension: &mut Extension, event: &mut Event) -> c_int {
    match event {
        Event::Initialization(_) => {
            let config = talloc::talloc_zero_size(extension as *mut Extension as Ctx, std::mem::size_of::<Config>()) as *mut Config;
            if config.is_null() {
                return -libc::ENOMEM;
            }
            let namespace = talloc::talloc_zero_size(config as Ctx, std::mem::size_of::<Namespace>()) as *mut Namespace;
            let process = talloc::talloc_zero_size(config as Ctx, std::mem::size_of::<Process>()) as *mut Process;
            if namespace.is_null() || process.is_null() {
                return -libc::ENOMEM;
            }
            std::ptr::write(namespace, Namespace { queues: Vec::new(), semaphores: Vec::new(), shms: Vec::new() });
            std::ptr::write(process, Process { pgid: 0, mapped_shms: Vec::new() });
            talloc::talloc_set_destructor(namespace as Ctx, namespace_destructor);
            talloc::talloc_set_destructor(process as Ctx, process_destructor);
            (*config).ipc_namespace = namespace;
            (*config).process = process;
            (*process).pgid = (*crate::extension::tracee(extension)).pid;
            (*extension).config = config as Ctx;
            (*extension).filtered_sysnums = FILTERED_SYSNUMS.as_ptr();
            (*extension).nb_filtered_sysnums = FILTERED_SYSNUMS.len();
            0
        }
        Event::InheritParent { .. } => 1,
        Event::InheritChild { parent, clone_flags } => {
            let parent_config = (**parent).config as *mut Config;
            let child_config = talloc::talloc_zero_size(extension as *mut Extension as Ctx, std::mem::size_of::<Config>()) as *mut Config;
            if child_config.is_null() {
                return -libc::ENOMEM;
            }
            if *clone_flags & libc::CLONE_THREAD as Word != 0 {
                (*child_config).process = talloc::talloc_reference(child_config as Ctx, (*parent_config).process as Ctx) as *mut Process;
            } else {
                let process = talloc::talloc_zero_size(child_config as Ctx, std::mem::size_of::<Process>()) as *mut Process;
                std::ptr::write(process, Process { pgid: (*crate::extension::tracee(extension)).pid, mapped_shms: Vec::new() });
                talloc::talloc_set_destructor(process as Ctx, process_destructor);
                (*child_config).process = process;
                inherit_process((*parent_config).process, process);
            }
            (*child_config).ipc_namespace = talloc::talloc_reference(child_config as Ctx, (*parent_config).ipc_namespace as Ctx) as *mut Namespace;
            (*extension).config = child_config as Ctx;
            0
        }
        Event::SyscallEnterEnd(status) => {
            if *status == 0 {
                let tracee = crate::extension::tracee(extension);
                if crate::sysnum::get_sysnum(tracee, RegVersion::Current) == PR_execve {
                    let config = (*extension).config as *mut Config;
                    remove_mappings_from_process((*config).process);
                }
            }
            0
        }
        Event::SyscallEnterStart => {
            let tracee = crate::extension::tracee(extension);
            let config = (*extension).config as *mut Config;
            match (*config).wait_state {
                WaitState::NotWaiting => syscall_common(tracee, config, false),
                WaitState::RestartedIntoPpoll => {
                    (*config).wait_state = WaitState::EnteredPpoll;
                    tracee.restart_how = crate::compat::PTRACE_SYSCALL as c_int;
                    1
                }
                WaitState::RestartedIntoPpollCanceled => {
                    let mut status = (*config).status_after_wait as c_int;
                    if (*config).chain_state == ChainState::MsgrcvRetry {
                        status = msgrcv_retry(tracee, config);
                    }
                    poke_reg(tracee, SYSARG_RESULT, status as Word);
                    crate::sysnum::set_sysnum(tracee, PR_void);
                    (*config).wait_state = WaitState::NotWaiting;
                    1
                }
                _ => 0,
            }
        }
        Event::SigsysOcc => {
            let tracee = crate::extension::tracee(extension);
            let config = (*extension).config as *mut Config;
            syscall_common(tracee, config, true)
        }
        Event::SyscallExitStart => {
            let tracee = crate::extension::tracee(extension);
            let config = (*extension).config as *mut Config;
            if (*config).chain_state as i32 >= ChainState::ShmatSocket as i32
                && (*config).chain_state as i32 <= ChainState::ShmatMmap as i32
            {
                return shmat_chain(tracee, config);
            }
            match (*config).wait_state {
                WaitState::NotWaiting => 0,
                WaitState::EnteredPpoll => {
                    (*config).wait_state = WaitState::NotWaiting;
                    match (*config).wait_reason {
                        WaitReason::Semop => semop_timedout(tracee, config),
                        _ => (*config).wait_reason = WaitReason::NotWaiting,
                    }
                    let ppoll_status = peek_reg(tracee, RegVersion::Current, SYSARG_RESULT) as c_int;
                    if ppoll_status == -libc::EFAULT || ppoll_status == -libc::EINTR {
                        1
                    } else {
                        -libc::EINTR
                    }
                }
                WaitState::SignaledPpoll | WaitState::EnteredGetpid => {
                    (*config).wait_state = WaitState::NotWaiting;
                    let mut status = (*config).status_after_wait as c_int;
                    if (*config).chain_state == ChainState::MsgrcvRetry {
                        status = msgrcv_retry(tracee, config);
                    }
                    poke_reg(tracee, SYSARG_RESULT, status as Word);
                    1
                }
                _ => 0,
            }
        }
        Event::SyscallChainedEnter => {
            let config = (*extension).config as *mut Config;
            if (*config).wait_state == WaitState::RestartedIntoPpollCanceled {
                let tracee = crate::extension::tracee(extension);
                poke_reg(tracee, SYSARG_3, 1);
                (*config).wait_state = WaitState::SignaledPpoll;
            }
            0
        }
        Event::SyscallChainedExit => {
            let tracee = crate::extension::tracee(extension);
            let config = (*extension).config as *mut Config;
            if (*config).wait_state == WaitState::SignaledPpoll {
                (*config).wait_state = WaitState::NotWaiting;
                return 0;
            }
            if (*config).chain_state as i32 >= ChainState::ShmatSocket as i32
                && (*config).chain_state as i32 <= ChainState::ShmatMmap as i32
            {
                shmat_chain(tracee, config);
            }
            0
        }
        Event::GuestPath { base, user_path, user_path_len } => {
            let user_path = std::slice::from_raw_parts(*user_path, *user_path_len);
            proc_handler(extension, user_path, *base)
        }
        _ => 0,
    }
}

unsafe fn initialize_helper_shared(_extension: &mut Extension, _event: &mut Event) -> c_int {
    0
}

// ---------------------------------------------------------------------------
// shm helper process
// ---------------------------------------------------------------------------

unsafe fn allocate_shm(size: usize, shmid: c_int) -> c_int {
    let name = format!("sysvshm_0x{:X}\0", shmid);
    let fd = libc::syscall(libc::SYS_memfd_create, name.as_ptr() as *const c_char, 0) as c_int;
    if fd >= 0 {
        if libc::ftruncate(fd, size as libc::off_t) == 0 {
            return fd;
        }
        libc::close(fd);
    }
    let fd = libc::open(b"/dev/ashmem\0".as_ptr() as *const c_char, libc::O_RDWR);
    if fd < 0 {
        let name = match create_temp_file(std::ptr::null_mut(), "prootshm") {
            Some(path) => path,
            None => return -libc::ENOSPC,
        };
        let mut c_name = name.clone();
        c_name.push(0);
        let fd = libc::open(c_name.as_ptr() as *const c_char, libc::O_RDWR | libc::O_CREAT | libc::O_EXCL, 0o600);
        if fd >= 0 {
            libc::unlink(c_name.as_ptr() as *const c_char);
            if libc::ftruncate(fd, size as libc::off_t) == 0 {
                return fd;
            }
            libc::close(fd);
        }
        return -libc::ENOSPC;
    }
    let mut name_buffer = [0u8; 256];
    let text = format!("sysvshm_0x{:X}\0", shmid);
    let length = text.len().min(name_buffer.len());
    name_buffer[..length].copy_from_slice(&text.as_bytes()[..length]);
    libc::ioctl(fd, 0x41007701, name_buffer.as_ptr());
    if libc::ioctl(fd, 0x40087703, size as libc::c_ulong) < 0 {
        libc::close(fd);
        return -libc::ENOSPC;
    }
    fd
}

unsafe fn distribute_fd(server_fd: c_int, fd: c_int) {
    let client_fd = libc::accept(server_fd, std::ptr::null_mut(), std::ptr::null_mut());
    if client_fd < 0 {
        return;
    }
    let mut control = [0u8; 64];
    let ptr_size = std::mem::size_of::<usize>();
    let cmsg_len = ptr_size + 8;
    control[..ptr_size].copy_from_slice(&cmsg_len.to_ne_bytes());
    control[ptr_size..ptr_size + 4].copy_from_slice(&(libc::SOL_SOCKET as i32).to_ne_bytes());
    control[ptr_size + 4..ptr_size + 8].copy_from_slice(&(libc::SCM_RIGHTS as i32).to_ne_bytes());
    control[ptr_size + 8..ptr_size + 8 + 4].copy_from_slice(&fd.to_ne_bytes());
    let mut iov_data = [b'!' as u8; 1];
    let mut iov = libc::iovec { iov_base: iov_data.as_mut_ptr() as *mut c_void, iov_len: 1 };
    let mut msg: libc::msghdr = std::mem::zeroed();
    msg.msg_iov = &mut iov;
    msg.msg_iovlen = 1;
    msg.msg_control = control.as_mut_ptr() as *mut c_void;
    msg.msg_controllen = (ptr_size + 12) as _;
    libc::sendmsg(client_fd, &msg, 0);
    libc::close(client_fd);
}

pub unsafe fn shm_helper_main() -> ! {
    let server_fd = libc::socket(libc::AF_UNIX, libc::SOCK_SEQPACKET, 0);
    let mut address: libc::sockaddr_un = std::mem::zeroed();
    address.sun_family = libc::AF_UNIX as u16;
    let mut path: Vec<u8> = Vec::new();
    for attempt in 0..64 {
        let name = match create_temp_name(std::ptr::null_mut(), "prootshm") {
            Some(name) => name,
            None => libc::_exit(1),
        };
        let mut c_name = name.clone();
        c_name.push(0);
        mktemp(c_name.as_mut_ptr() as *mut c_char);
        let length = libc::strlen(c_name.as_ptr() as *const c_char);
        if length > SYSVIPC_SHMHELPER_SOCKET_LEN {
            libc::_exit(1);
        }
        address.sun_path.fill(0);
        for index in 0..length {
            address.sun_path[index] = c_name[index] as c_char;
        }
        if libc::bind(server_fd, &address as *const libc::sockaddr_un as *const libc::sockaddr, std::mem::size_of::<libc::sockaddr_un>() as libc::socklen_t) == 0 {
            path = c_name;
            break;
        }
        if attempt >= 63 {
            libc::_exit(1);
        }
    }
    if libc::listen(server_fd, 1) < 0 {
        libc::unlink(path.as_ptr() as *const c_char);
        libc::_exit(0);
    }
    let mut out_path = [0u8; SYSVIPC_SHMHELPER_SOCKET_LEN];
    for index in 0..SYSVIPC_SHMHELPER_SOCKET_LEN {
        out_path[index] = address.sun_path[index] as u8;
    }
    libc::write(1, out_path.as_ptr() as *const c_void, out_path.len());
    loop {
        let mut request: HelperRequest = std::mem::zeroed();
        let status = libc::read(0, &mut request as *mut HelperRequest as *mut c_void, std::mem::size_of::<HelperRequest>());
        if status <= 0 {
            break;
        }
        match request.op {
            HelperOp::Alloc => {
                let fd = allocate_shm(request.size, request.fd);
                libc::write(1, &fd as *const c_int as *const c_void, std::mem::size_of::<c_int>());
            }
            HelperOp::Free => {
                libc::close(request.fd);
            }
            HelperOp::Distribute => {
                distribute_fd(server_fd, request.fd);
            }
        }
    }
    libc::unlink(path.as_ptr() as *const c_char);
    libc::_exit(0);
}
