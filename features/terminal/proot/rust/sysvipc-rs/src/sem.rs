//! Port of `proot/src/main/cpp/extension/sysvipc/sysvipc_sem.c`: the
//! semaphore handlers.

#![forbid(unsafe_code)]

use std::rc::Rc;

use crate::{
    ipc_object_id, lookup_ipc_object, Config, ForEach, Semaphore, Sembuf, VipcHost, WaitReason,
};

/// `SYSVIPC_MAX_SEMS`.
pub const MAX_SEMS: usize = 512;
/// `SYSVIPC_MAX_NSEMS`.
pub const MAX_NSEMS: usize = 512;
/// `SYSVIPC_MAX_NSOPS`.
pub const MAX_NSOPS: usize = 512;
/// `SYSVIPC_MAX_SEMVAL`.
pub const MAX_SEMVAL: i32 = 0x7000;

/// `IPC_PRIVATE`.
pub const IPC_PRIVATE: u64 = 0;
/// `IPC_CREAT`.
pub const IPC_CREAT: u64 = 0o1000;
/// `IPC_EXCL`.
pub const IPC_EXCL: u64 = 0o2000;
/// `IPC_NOWAIT`.
pub const IPC_NOWAIT: i16 = 0o4000;
/// `IPC_RMID`.
pub const IPC_RMID: i32 = 0;
/// `SYSVIPC_IPC_64` (`__IPC_64`).
pub const IPC_64: i32 = 0x100;

/// The commands of `semctl` (`sysvipc_sys.h`).
pub mod cmd {
    /// `SYSVIPC_GETPID`.
    pub const GETPID: i32 = 11;
    /// `SYSVIPC_GETVAL`.
    pub const GETVAL: i32 = 12;
    /// `SYSVIPC_GETALL`.
    pub const GETALL: i32 = 13;
    /// `SYSVIPC_GETNCNT`.
    pub const GETNCNT: i32 = 14;
    /// `SYSVIPC_GETZCNT`.
    pub const GETZCNT: i32 = 15;
    /// `SYSVIPC_SETVAL`.
    pub const SETVAL: i32 = 16;
    /// `SYSVIPC_SETALL`.
    pub const SETALL: i32 = 17;
    /// `SYSVIPC_IPC_INFO`.
    pub const IPC_INFO: i32 = 3;
    /// `SYSVIPC_SEM_STAT`.
    pub const SEM_STAT: i32 = 18;
    /// `SYSVIPC_SEM_INFO`.
    pub const SEM_INFO: i32 = 19;
    /// `SYSVIPC_SEM_STAT_ANY`.
    pub const SEM_STAT_ANY: i32 = 20;
}

/// `struct SysVIpcSeminfo` (`sysvipc_sys.h`), as the C fills it.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Seminfo {
    /// `semmap`.
    pub semmap: i32,
    /// `semmni`.
    pub semmni: i32,
    /// `semmns`.
    pub semmns: i32,
    /// `semmnu`.
    pub semmnu: i32,
    /// `semmsl`.
    pub semmsl: i32,
    /// `semopm`.
    pub semopm: i32,
    /// `semume`.
    pub semume: i32,
    /// `semusz`.
    pub semusz: i32,
    /// `semvmx`.
    pub semvmx: i32,
    /// `semaem`.
    pub semaem: i32,
}

/// `sysvipc_semget()`.
pub fn semget<H: VipcHost>(host: &mut H, config: &mut Config) -> i32 {
    let semaphore_id = host.peek_reg(1);
    let nsems = host.peek_reg(2) as i32;
    let semflg = host.peek_reg(3);

    if nsems <= 0 || nsems as usize > MAX_NSEMS {
        return -22; // -EINVAL
    }

    let mut namespace = config.ipc_namespace.borrow_mut();
    let mut unused_slot = 0;
    let mut found_unused_slot = false;
    let mut found_semaphore = false;
    let mut semaphore_index = 0;
    while semaphore_index < namespace.semaphores.len() {
        if namespace.semaphores[semaphore_index].valid {
            if semaphore_id != IPC_PRIVATE
                && i64::from(namespace.semaphores[semaphore_index].key) == semaphore_id as i64
            {
                found_semaphore = true;
                break;
            }
        } else if !found_unused_slot {
            unused_slot = semaphore_index;
            found_unused_slot = true;
        }
        semaphore_index += 1;
    }

    if !found_semaphore {
        if semflg & IPC_CREAT == 0 {
            return -2; // -ENOENT
        }
        if found_unused_slot {
            semaphore_index = unused_slot;
        } else {
            if namespace.semaphores.len() >= MAX_SEMS {
                return -28; // -ENOSPC
            }
            semaphore_index = namespace.semaphores.len();
            namespace.semaphores.push(Semaphore::default());
        }
        let semaphore = &mut namespace.semaphores[semaphore_index];
        semaphore.key = semaphore_id as i32;
        semaphore.valid = true;
        semaphore.sems = vec![0; nsems as usize];
    } else {
        if semflg & IPC_CREAT != 0 && semflg & IPC_EXCL != 0 {
            return -17; // -EEXIST
        }
        if namespace.semaphores[semaphore_index].sems.len() < nsems as usize {
            return -22;
        }
    }
    ipc_object_id(
        semaphore_index,
        namespace.semaphores[semaphore_index].generation,
    )
}

/// `sysvipc_sem_check()`: check and apply a semop's operations.
///
/// Returns 1 when the tracee should still wait, otherwise the result the
/// semop returns. `out_wait_type` gets 'n' or 'z' for GETNCNT/GETZCNT.
pub fn sem_check(
    config: &mut Config,
    semaphore: &mut Semaphore,
    mut out_wait_type: Option<&mut u8>,
) -> i32 {
    assert_eq!(config.wait_reason, WaitReason::Semop);

    let mut new_sems = semaphore.sems.clone();

    for sop in &config.semop_sops {
        let op = sop.sem_op as i32;
        let sem_num = sop.sem_num as usize;
        if op == 0 {
            if new_sems[sem_num] != 0 {
                if sop.sem_flg & IPC_NOWAIT != 0 {
                    return -11; // -EAGAIN
                }
                if let Some(wait_type) = out_wait_type.as_deref_mut() {
                    *wait_type = b'z';
                }
                return 1;
            }
        } else {
            let new_value = i32::from(new_sems[sem_num]) + op;
            if new_value < 0 {
                if sop.sem_flg & IPC_NOWAIT != 0 {
                    return -11;
                }
                if let Some(wait_type) = out_wait_type.as_deref_mut() {
                    *wait_type = b'n';
                }
                return 1;
            }
            if new_value > MAX_SEMVAL {
                return -34; // -ERANGE
            }
            new_sems[sem_num] = new_value as u16;
        }
    }
    semaphore.sems = new_sems;

    0
}

/// `sysvipc_semop()`.
pub fn semop<H: VipcHost>(host: &mut H, config: &mut Config) -> i32 {
    let object_id = host.peek_reg(1) as i32;
    let semaphore_index = {
        let namespace = config.ipc_namespace.borrow();
        match lookup_ipc_object(object_id, namespace.semaphores.len()) {
            Ok((index, generation)) => {
                if !namespace.semaphores[index].valid
                    || namespace.semaphores[index].generation != generation
                {
                    return -22;
                }
                index
            }
            Err(status) => return status,
        }
    };

    let sops_ptr = host.peek_reg(2);
    let nsops = host.peek_reg(3) as usize;

    if nsops > MAX_NSOPS {
        return -7; // -E2BIG
    }
    if nsops == 0 {
        return -22;
    }

    // struct SysVIpcSembuf is three 16-bit fields, 6 bytes.
    let mut bytes = vec![0u8; nsops * 6];
    if let Err(status) = host.read_data(&mut bytes, sops_ptr) {
        return status;
    }
    let mut sops = Vec::with_capacity(nsops);
    for chunk in bytes.as_chunks::<6>().0 {
        sops.push(Sembuf {
            sem_num: u16::from_ne_bytes([chunk[0], chunk[1]]),
            sem_op: i16::from_ne_bytes([chunk[2], chunk[3]]),
            sem_flg: i16::from_ne_bytes([chunk[4], chunk[5]]),
        });
    }

    {
        let namespace = config.ipc_namespace.borrow();
        for sop in &sops {
            if (sop.sem_num as i32) >= namespace.semaphores[semaphore_index].sems.len() as i32 {
                return -27; // -EFBIG
            }
        }
    }

    config.wait_reason = WaitReason::Semop;
    config.waiting_object_index = semaphore_index;
    config.semop_sops = sops;

    let mut semaphore = config.ipc_namespace.borrow().semaphores[semaphore_index].clone();
    let this_semop_status = sem_check(config, &mut semaphore, None);
    config.ipc_namespace.borrow_mut().semaphores[semaphore_index] = semaphore;

    // Check the other waiting tracees: one that can proceed is woken.
    let namespace_rc = Rc::clone(&config.ipc_namespace);
    let this_config = config as *const Config;
    host.for_each_tracee(&mut |_, other_config| {
        if std::ptr::eq(other_config, this_config) {
            return ForEach::Continue;
        }
        if !Rc::ptr_eq(&other_config.ipc_namespace, &namespace_rc) {
            return ForEach::Continue;
        }
        if other_config.wait_reason != WaitReason::Semop
            || other_config.waiting_object_index != semaphore_index
        {
            return ForEach::Continue;
        }
        let mut semaphore = namespace_rc.borrow().semaphores[semaphore_index].clone();
        let other_semop_status = sem_check(other_config, &mut semaphore, None);
        // Only store the values back when the operations were applied (the
        // check makes no change when the tracee still waits).
        if other_semop_status != 1 {
            namespace_rc.borrow_mut().semaphores[semaphore_index] = semaphore;
        }
        if other_semop_status != 1 {
            other_config.semop_sops.clear();
            return ForEach::Wake(other_semop_status as i64);
        }
        ForEach::Continue
    });

    if this_semop_status == 1 {
        assert_eq!(config.wait_reason, WaitReason::Semop);
        0
    } else {
        config.semop_sops.clear();
        config.wait_reason = WaitReason::NotWaiting;
        this_semop_status
    }
}

/// `sysvipc_semop_timedout()`.
pub fn semop_timedout(config: &mut Config) {
    config.semop_sops.clear();
    config.wait_reason = WaitReason::NotWaiting;
}

/// `sysvipc_semctl()`.
pub fn semctl<H: VipcHost>(host: &mut H, config: &mut Config) -> i32 {
    let object_id = host.peek_reg(1) as i32;
    let semaphore_index = {
        let namespace = config.ipc_namespace.borrow();
        match lookup_ipc_object(object_id, namespace.semaphores.len()) {
            Ok((index, generation)) => {
                if !namespace.semaphores[index].valid
                    || namespace.semaphores[index].generation != generation
                {
                    return -22;
                }
                index
            }
            Err(status) => return status,
        }
    };

    let semnum = host.peek_reg(2) as i32;
    let cmd = host.peek_reg(3) as i32;
    let cmdarg = host.peek_reg(4);

    match cmd & !IPC_64 {
        cmd::GETVAL => {
            let namespace = config.ipc_namespace.borrow();
            let semaphore = &namespace.semaphores[semaphore_index];
            if semnum < 0 || semnum as usize >= semaphore.sems.len() {
                return -22;
            }
            i32::from(semaphore.sems[semnum as usize])
        }
        cmd::SETVAL => {
            if cmdarg > MAX_SEMVAL as u64 {
                return -34;
            }
            let mut namespace = config.ipc_namespace.borrow_mut();
            let semaphore = &mut namespace.semaphores[semaphore_index];
            if semnum < 0 || semnum as usize >= semaphore.sems.len() {
                return -22;
            }
            semaphore.sems[semnum as usize] = cmdarg as u16;
            0
        }
        cmd::GETALL => {
            let sems: Vec<u16> = {
                let namespace = config.ipc_namespace.borrow();
                namespace.semaphores[semaphore_index].sems.clone()
            };
            let mut bytes = Vec::with_capacity(sems.len() * 2);
            for value in sems {
                bytes.extend_from_slice(&value.to_ne_bytes());
            }
            match host.write_data(cmdarg, &bytes) {
                Ok(()) => 0,
                Err(status) => status,
            }
        }
        IPC_RMID => {
            let namespace_rc = Rc::clone(&config.ipc_namespace);
            host.for_each_tracee(&mut |_, waiting| {
                if !Rc::ptr_eq(&waiting.ipc_namespace, &namespace_rc) {
                    return ForEach::Continue;
                }
                if waiting.wait_reason == WaitReason::Semop
                    && waiting.waiting_object_index == semaphore_index
                {
                    return ForEach::Wake(-43 /* -EIDRM */);
                }
                ForEach::Continue
            });
            let mut namespace = config.ipc_namespace.borrow_mut();
            let semaphore = &mut namespace.semaphores[semaphore_index];
            semaphore.valid = false;
            semaphore.generation = semaphore.generation.wrapping_add(1);
            semaphore.sems.clear();
            0
        }
        cmd::IPC_INFO | cmd::SEM_INFO => {
            let mut info = Seminfo {
                semmni: MAX_SEMS as i32,
                semmns: (MAX_SEMS * MAX_NSEMS) as i32,
                semmsl: MAX_NSEMS as i32,
                semopm: MAX_NSOPS as i32,
                semvmx: MAX_SEMVAL,
                ..Seminfo::default()
            };
            if cmd == cmd::SEM_INFO {
                let namespace = config.ipc_namespace.borrow();
                info.semusz = namespace.semaphores.len() as i32;
                info.semaem = 0;
                for semaphore in &namespace.semaphores {
                    info.semaem += semaphore.sems.len() as i32;
                }
            }
            let bytes = seminfo_bytes(&info);
            match host.write_data(cmdarg, &bytes) {
                Ok(()) => 0,
                Err(status) => status,
            }
        }
        _ => -22,
    }
}

/// The C layout of `struct SysVIpcSeminfo`: ten `int`s.
pub fn seminfo_bytes(info: &Seminfo) -> Vec<u8> {
    let fields = [
        info.semmap,
        info.semmni,
        info.semmns,
        info.semmnu,
        info.semmsl,
        info.semopm,
        info.semume,
        info.semusz,
        info.semvmx,
        info.semaem,
    ];
    let mut bytes = Vec::with_capacity(fields.len() * 4);
    for field in fields {
        bytes.extend_from_slice(&field.to_ne_bytes());
    }
    bytes
}
