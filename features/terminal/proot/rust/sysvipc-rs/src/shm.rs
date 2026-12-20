//! Port of `proot/src/main/cpp/extension/sysvipc/sysvipc_shm.c`: the shared
//! memory handlers.
//!
//! The C's helper process (a forked `--shm-helper` exchanging descriptors over
//! pipes and a `SOCK_SEQPACKET` socket) is behind [`ShmHost`]: the port keeps
//! every decision, the host keeps the process and socket plumbing.

#![forbid(unsafe_code)]

use crate::{
    ipc_object_id, lookup_ipc_object, ChainStateKind, Config, ForEach, SharedMem, ShmidDs, VipcHost,
};

/// `SYSVIPC_MAX_SHM_SIZE`.
pub const MAX_SHM_SIZE: usize = 100 * 4096;
/// `SYSVIPC_SHMHELPER_SOCKET_LEN`.
pub const SHMHELPER_SOCKET_LEN: usize = 108;

/// The size of `struct sockaddr_un`.
pub const SOCKADDR_UN_SIZE: usize = 110;

/// `IPC_PRIVATE`.
pub const IPC_PRIVATE: u64 = 0;
/// `IPC_CREAT`.
pub const IPC_CREAT: u64 = 0o1000;
/// `IPC_EXCL`.
pub const IPC_EXCL: u64 = 0o2000;
/// `IPC_RMID`.
pub const IPC_RMID: u64 = 0;
/// `IPC_STAT`.
pub const IPC_STAT: u64 = 2;
/// `SYSVIPC_IPC_64` (`__IPC_64`).
pub const IPC_64: u64 = 0x100;

/// `enum SysVIpcShmHelperRequestOp`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum HelperRequestOp {
    /// Hand a descriptor to the tracee over its socket.
    Distribute,
    /// Allocate a backing file.
    Alloc,
    /// Close a backing file.
    Free,
    /// libandroid-shmem shmget.
    LibandroidShmget,
    /// libandroid-shmem shmat.
    LibandroidShmat,
    /// libandroid-shmem shmdt.
    LibandroidShmdt,
    /// libandroid-shmem shmctl(IPC_RMID).
    LibandroidShmctlRmid,
    /// libandroid-shmem shmctl(IPC_STAT).
    LibandroidShmctlStat,
}

/// `struct SysVIpcShmHelperRequest`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct HelperRequest {
    /// The operation.
    pub op: HelperRequestOp,
    /// A descriptor, or the object id for the libandroid calls.
    pub fd: i32,
    /// The size.
    pub size: usize,
    /// The key.
    pub key: u64,
}

/// `struct SysVIpcShmHelperShmatResponse`.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct HelperShmatResponse {
    /// The received descriptor.
    pub fd: i32,
    /// The segment size.
    pub size: usize,
}

/// `struct SysVIpcShmHelperShctlStatResponse`.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct HelperShctlStatResponse {
    /// The segment size.
    pub size: usize,
    /// The status of the shmctl.
    pub status: i32,
}

/// `struct SysVIpcRecvMsgPointers`: the addresses of the fields of the
/// message the tracee receives the descriptor with.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct RecvMsgPointers {
    /// The `struct msghdr`.
    pub msghdr_ptr: u64,
    /// `msg_controllen`.
    pub cmsg_controllen_ptr: u64,
    /// `msg_control`.
    pub cmsg_control_ptr: u64,
}

/// `is_32on64_mode(tracee)`: whether the guest is a 32-bit one.
pub fn is_32on64_mode(abi: i32) -> bool {
    // The C's default ABI is the 64-bit one on x86_64/arm64; ABI 2 is the
    // 32-bit one, and on other architectures everything is 32-bit.
    abi != 1
}

/// `sysvipc_shm_recvmsg_pointers()`: compute the addresses (and, when
/// `do_write`, fill) the msghdr/iovec/control-data structure the tracee
/// receives the descriptor with, laid out at the bottom of its stack.
pub fn shm_recvmsg_pointers<H: VipcHost>(
    host: &mut H,
    guest_buf: u64,
    do_write: bool,
    is_32: bool,
) -> Result<RecvMsgPointers, i32> {
    let ptr_len: u64 = if is_32 { 4 } else { 8 };
    let buf_end = guest_buf + SOCKADDR_UN_SIZE as u64;
    let data_addr = buf_end - 4;
    let data_iov_length = data_addr - ptr_len;
    let data_iov_addr = data_iov_length - ptr_len;
    let msghdr_flags = data_iov_addr - ptr_len;
    let msghdr_controllen = msghdr_flags - ptr_len;
    let msghdr_control = msghdr_controllen - ptr_len;
    let msghdr_iovlen = msghdr_control - ptr_len;
    let msghdr_iov = msghdr_iovlen - ptr_len;
    // name & namelen unused
    let msghdr = msghdr_iov - ptr_len * 2;

    if do_write {
        let mut data = vec![0u8; SOCKADDR_UN_SIZE];
        let write_ptr = |data: &mut [u8], at: u64, value: u64| {
            let at = (at - guest_buf) as usize;
            if is_32 {
                data[at..at + 4].copy_from_slice(&(value as u32).to_ne_bytes());
            } else {
                data[at..at + 8].copy_from_slice(&value.to_ne_bytes());
            }
        };
        write_ptr(&mut data, data_iov_addr, data_addr);
        write_ptr(&mut data, data_iov_length, 1);
        write_ptr(&mut data, msghdr_iov, data_iov_addr);
        write_ptr(&mut data, msghdr_iovlen, 1);
        write_ptr(&mut data, msghdr_control, guest_buf);
        // sizeof(cmsghdr) + sizeof(uint64_t)
        write_ptr(&mut data, msghdr_controllen, 20);

        host.write_data(guest_buf, &data)?;
    }

    Ok(RecvMsgPointers {
        msghdr_ptr: msghdr,
        cmsg_controllen_ptr: msghdr_controllen,
        cmsg_control_ptr: guest_buf,
    })
}

/// The `struct cmsghdr` fields the port reads.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct CmsgHdr {
    /// `cmsg_len`.
    pub cmsg_len: u64,
    /// `cmsg_level`.
    pub cmsg_level: i32,
    /// `cmsg_type`.
    pub cmsg_type: i32,
}

/// `SOL_SOCKET`.
pub const SOL_SOCKET: i32 = 1;
/// `SCM_RIGHTS`.
pub const SCM_RIGHTS: i32 = 1;

/// The C `sizeof(struct cmsghdr)` on 64-bit: `cmsg_len` is a `size_t`, then
/// the two `int`s.
pub const CMSG_HDR_SIZE: usize = 16;

/// The C `sizeof(struct cmsghdr)` for the tracee's ABI: 12 on 32-bit, where
/// `cmsg_len` is 4 bytes too.
pub fn cmsg_hdr_size(is_32: bool) -> usize {
    if is_32 {
        12
    } else {
        CMSG_HDR_SIZE
    }
}

/// The `struct cmsghdr` at the start of `bytes`, read with the tracee's ABI
/// (`read_cmsg_hdr()` of the C's `read_data` into `struct cmsghdr`).
pub fn read_cmsg_hdr(is_32: bool, bytes: &[u8]) -> CmsgHdr {
    if is_32 {
        CmsgHdr {
            cmsg_len: u32::from_ne_bytes(bytes[0..4].try_into().unwrap()) as u64,
            cmsg_level: i32::from_ne_bytes(bytes[4..8].try_into().unwrap()),
            cmsg_type: i32::from_ne_bytes(bytes[8..12].try_into().unwrap()),
        }
    } else {
        CmsgHdr {
            cmsg_len: u64::from_ne_bytes(bytes[0..8].try_into().unwrap()),
            cmsg_level: i32::from_ne_bytes(bytes[8..12].try_into().unwrap()),
            cmsg_type: i32::from_ne_bytes(bytes[12..16].try_into().unwrap()),
        }
    }
}

/// What the shared memory handlers need from the tracee, the helper and the
/// host, beyond [`VipcHost`].
pub trait ShmHost: VipcHost {
    /// `sysvipc_shm_send_helper_request(request, response, response_size)`.
    fn send_helper_request(&mut self, request: &HelperRequest, response: &mut [u8]);
    /// The path of the helper socket, once launched (`sysvipc_shm_helper_addr`).
    fn helper_address(&mut self) -> Option<[u8; SHMHELPER_SOCKET_LEN]>;
    /// `detranslate_sysnum(get_abi(tracee), PR_mmap2) != SYSCALL_AVOIDER`.
    fn mmap2_is_avoided(&mut self) -> bool;
    /// `is_32on64_mode(tracee)`: whether the guest ABI is the 32-bit one.
    fn is_32on64_mode(&mut self) -> bool;
    /// The tracee's stack pointer (`STACK_POINTER`).
    fn stack_pointer(&mut self) -> u64;
    /// `register_chained_syscall(tracee, sysnum, x6)`.
    fn register_chained_syscall(&mut self, sysnum: sysnum_rs::sysnum::Sysnum, sysargs: [u64; 6]);
    /// `force_chain_final_result(tracee, result)`.
    fn force_chain_final_result(&mut self, result: u64);
    /// Close a descriptor of the tracee's (or of the helper).
    fn close_fd(&mut self, fd: i32);
    /// A talloc-free of a mapping: remove it from both lists.
    fn free_mapping(&mut self, mapping: usize);
    /// `sysvipc_shm_wake_pending_shmat()`.
    fn wake_pending_shmat(&mut self);
    /// The pid of the process owning a mapping.
    fn mapping_process(&mut self, mapping: usize) -> i32;
    /// Set the address and size of a pending mapping.
    fn set_mapping(&mut self, mapping: usize, addr: u64, size: usize);
    /// Find the pending mapping of a process: `(addr == 0 && size == 0)`.
    fn find_pending_mapping(&mut self, process: i32, shm_index: usize) -> Option<usize>;
}

/// `sysvipc_shmget()`.
pub fn shmget<H: ShmHost>(host: &mut H, config: &mut Config) -> i32 {
    let shm_key = host.peek_reg(1);
    let shm_size = host.peek_reg(2) as usize;
    let shmflg = host.peek_reg(3);

    if config.ipc_namespace.borrow().shm_use_libandroid {
        let request = HelperRequest {
            op: HelperRequestOp::LibandroidShmget,
            fd: shmflg as i32,
            size: shm_size,
            key: shm_key,
        };
        let mut response = (-5i32/* -EIO */).to_ne_bytes();
        host.send_helper_request(&request, &mut response);
        return i32::from_ne_bytes(response);
    }

    let mut namespace = config.ipc_namespace.borrow_mut();
    let mut unused_slot = 0;
    let mut found_unused_slot = false;
    let mut found_shm = false;
    let mut shm_index = 0;
    while shm_index < namespace.shms.len() {
        if namespace.shms[shm_index].valid {
            if shm_key != IPC_PRIVATE && i64::from(namespace.shms[shm_index].key) == shm_key as i64
            {
                found_shm = true;
                break;
            }
        } else if !found_unused_slot {
            unused_slot = shm_index;
            found_unused_slot = true;
        }
        shm_index += 1;
    }

    if !found_shm {
        if shmflg & IPC_CREAT == 0 {
            return -2; // -ENOENT
        }
        if found_unused_slot {
            shm_index = unused_slot;
        } else {
            shm_index = namespace.shms.len();
            namespace.shms.push(SharedMem::default());
        }
        let id = ipc_object_id(shm_index, namespace.shms[shm_index].generation);
        let request = HelperRequest {
            op: HelperRequestOp::Alloc,
            fd: id,
            size: shm_size,
            key: 0,
        };
        let mut fd = (-1i32).to_ne_bytes();
        host.send_helper_request(&request, &mut fd);
        let fd = i32::from_ne_bytes(fd);
        if fd < 0 {
            return -28; // -ENOSPC
        }
        let shm = &mut namespace.shms[shm_index];
        shm.fd = fd;
        shm.stats.shm_perm_mode = (shmflg & 0o777) as u32;
        shm.stats.shm_segsz = shm_size;
        shm.stats.shm_cpid = config.process.borrow().pgid;
        shm.key = shm_key as i32;
        shm.valid = true;
    } else {
        if shmflg & IPC_CREAT != 0 && shmflg & IPC_EXCL != 0 {
            return -17; // -EEXIST
        }
        if shm_size != 0 && shm_size != namespace.shms[shm_index].stats.shm_segsz {
            return -22;
        }
    }
    ipc_object_id(shm_index, namespace.shms[shm_index].generation)
}

/// Port of `sysvipc_do_rmid()`: close the backing file and free the slot,
/// only used when `shm_use_libandroid` is false and no mapping is left.
pub fn do_rmid<H: ShmHost>(host: &mut H, shm_index: usize, config: &Config) {
    let mut send = |request: &HelperRequest| host.send_helper_request(request, &mut []);
    do_rmid_with(shm_index, config, &mut send);
}

/// [`do_rmid`] with the helper requests sent by `send`, for a caller without
/// a full [`ShmHost`] (the process teardown).
pub fn do_rmid_with(shm_index: usize, config: &Config, send: &mut dyn FnMut(&HelperRequest)) {
    let shm = {
        let namespace = config.ipc_namespace.borrow();
        namespace.shms[shm_index].clone()
    };
    assert!(shm.mappings.is_empty());

    let request = HelperRequest {
        op: HelperRequestOp::Free,
        fd: shm.fd,
        size: 0,
        key: 0,
    };
    send(&request);

    let mut namespace = config.ipc_namespace.borrow_mut();
    let shm = &mut namespace.shms[shm_index];
    shm.valid = false;
    shm.rmid_pending = false;
    shm.generation = (shm.generation as u16).wrapping_add(1) as i16;
    shm.fd = -1;
}

/// Port of `sysvipc_shm_memmap_destructor()`: unlink a mapping from both
/// lists and,
/// when it was the last one, complete a pending IPC_RMID.
pub fn memmap_destructor<H: ShmHost>(host: &mut H, mapping: usize, config: &Config) {
    let mut send = |request: &HelperRequest| host.send_helper_request(request, &mut []);
    memmap_destructor_with(mapping, config, &mut send);
}

/// [`memmap_destructor`] with the helper requests sent by `send`, for a
/// caller without a full [`ShmHost`] (the process teardown).
pub fn memmap_destructor_with(
    mapping: usize,
    config: &Config,
    send: &mut dyn FnMut(&HelperRequest),
) {
    let (shm_index, shm_use_libandroid) = {
        let mut namespace = config.ipc_namespace.borrow_mut();
        let mapped = namespace.mappings[mapping].clone();
        let shm_index = mapped.shm_index;
        let shm_use_libandroid = namespace.shm_use_libandroid;
        namespace.shms[shm_index].mappings.retain(|&m| m != mapping);
        (shm_index, shm_use_libandroid)
    };

    let mappings_empty = config.ipc_namespace.borrow().shms[shm_index]
        .mappings
        .is_empty();
    if !mappings_empty {
        return;
    }
    if !shm_use_libandroid {
        let rmid_pending = config.ipc_namespace.borrow().shms[shm_index].rmid_pending;
        if rmid_pending {
            do_rmid_with(shm_index, config, send);
        }
    } else {
        let shm = {
            let namespace = config.ipc_namespace.borrow();
            namespace.shms[shm_index].clone()
        };
        let request = HelperRequest {
            op: HelperRequestOp::LibandroidShmdt,
            fd: shm.fd,
            size: 0,
            key: 0,
        };
        send(&request);
        if shm.rmid_pending {
            let request = HelperRequest {
                op: HelperRequestOp::LibandroidShmctlRmid,
                fd: 0,
                size: 0,
                key: shm.key as u64,
            };
            send(&request);
        }
        let mut namespace = config.ipc_namespace.borrow_mut();
        let shm = &mut namespace.shms[shm_index];
        shm.valid = false;
        shm.rmid_pending = false;
    }
}

/// `sysvipc_shmat()`.
pub fn shmat<H: ShmHost>(host: &mut H, config: &mut Config) -> i32 {
    let object_id = host.peek_reg(1) as i32;
    let shm_use_libandroid = config.ipc_namespace.borrow().shm_use_libandroid;

    let shm_index = if !shm_use_libandroid {
        let namespace = config.ipc_namespace.borrow();
        match lookup_ipc_object(object_id, namespace.shms.len()) {
            Ok((index, generation)) => {
                if !namespace.shms[index].valid || namespace.shms[index].generation != generation {
                    return -22;
                }
                index
            }
            Err(status) => return status,
        }
    } else {
        let mut namespace = config.ipc_namespace.borrow_mut();
        let mut unused_slot = 0;
        let mut found_unused_slot = false;
        let mut found_shm = false;
        let mut shm_index = 0;
        while shm_index < namespace.shms.len() {
            if namespace.shms[shm_index].valid {
                if i64::from(namespace.shms[shm_index].key) == i64::from(object_id) {
                    found_shm = true;
                    break;
                }
            } else if !found_unused_slot {
                unused_slot = shm_index;
                found_unused_slot = true;
            }
            shm_index += 1;
        }
        if !found_shm {
            let request = HelperRequest {
                op: HelperRequestOp::LibandroidShmat,
                fd: 0,
                size: 0,
                key: object_id as u64,
            };
            let mut response = [0u8; 16];
            // struct SysVIpcShmHelperShmatResponse { int fd; size_t size; }
            response[0..4].copy_from_slice(&(-5i32).to_ne_bytes());
            host.send_helper_request(&request, &mut response);
            let fd = i32::from_ne_bytes(response[0..4].try_into().unwrap());
            let size = usize::from_ne_bytes(response[8..16].try_into().unwrap());
            if fd < 0 {
                return fd;
            }
            if found_unused_slot {
                shm_index = unused_slot;
            } else {
                shm_index = namespace.shms.len();
                namespace.shms.push(SharedMem::default());
            }
            let shm = &mut namespace.shms[shm_index];
            shm.valid = true;
            shm.key = object_id;
            shm.fd = fd;
            shm.stats.shm_segsz = size;
        }
        shm_index
    };

    config.waiting_object_index = shm_index;

    // Register the mapping for this process (to prevent IPC_RMID concurrent
    // to shmat).
    let mapping = {
        let mut namespace = config.ipc_namespace.borrow_mut();
        let index = namespace.mappings.len();
        namespace.mappings.push(crate::SharedMemMap {
            addr: 0,
            size: 0,
            shm_index,
            process: config.process.borrow().pgid,
        });
        namespace.shms[shm_index].mappings.insert(0, index);
        index
    };
    config.process.borrow_mut().mapped_shms.insert(0, mapping);

    // Check if any tracee is running a concurrent shmat and wait if so.
    let busy = {
        let mut busy = false;
        let mut found = false;
        host.for_each_tracee(&mut |_, other| {
            if other.chain_state > ChainStateKind::ShmatSocket
                && other.chain_state <= ChainStateKind::ShmatMmap
            {
                busy = true;
                found = true;
                ForEach::Stop
            } else {
                ForEach::Continue
            }
        });
        let _ = found;
        busy
    };
    if busy {
        config.wait_reason = crate::WaitReason::ShmatHelperBusy;
        return 0;
    }

    // Start the operation with socket(AF_UNIX, SOCK_SEQPACKET, 0).
    init_shmat_chain(host, config);
    0
}

/// The first step of a shmat chain: `socket(AF_UNIX, SOCK_SEQPACKET, 0)`.
fn init_shmat_chain<H: ShmHost>(host: &mut H, config: &mut Config) {
    host.set_sysnum(sysnum_rs::sysnum::Sysnum::socket as i32);
    host.poke_reg(1, AF_UNIX);
    host.poke_reg(2, SOCK_SEQPACKET);
    host.poke_reg(3, 0);
    config.chain_state = ChainStateKind::ShmatSocket;
}

/// `AF_UNIX`.
pub const AF_UNIX: u64 = 1;
/// `SOCK_SEQPACKET`.
pub const SOCK_SEQPACKET: u64 = 5;
/// `PROT_READ | PROT_WRITE`.
pub const PROT_READ_WRITE: u64 = 0x1 | 0x2;
/// `MAP_SHARED`.
pub const MAP_SHARED: u64 = 0x01;

/// What the main loop of the `--shm-helper` process asks its host to do for
/// one request.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum HelperAction {
    /// `SHMHELPER_ALLOC`: allocate a backing file of `size` bytes for the
    /// object `shmid`, and answer the descriptor (or -errno).
    Allocate { size: usize, shmid: i32 },
    /// `SHMHELPER_FREE`: close the backing file `fd`.
    Free { fd: i32 },
    /// `SHMHELPER_DISTRIBUTE`: send the backing file `fd` to the next
    /// client that accepted on the helper socket.
    Distribute { fd: i32 },
    /// libandroid-shmem shmget: `shmget(key, size, fd)`, answered with the
    /// id or -errno.
    LibandroidShmget { key: u64, size: usize, fd: i32 },
    /// libandroid-shmem shmat: answered with a [`HelperShmatResponse`].
    LibandroidShmat { key: u64 },
    /// libandroid-shmem shmdt: detach the mapping of `fd`.
    LibandroidShmdt { fd: i32 },
    /// libandroid-shmem shmctl(IPC_RMID): remove `key`.
    LibandroidShmctlRmid { key: u64 },
    /// libandroid-shmem shmctl(IPC_STAT): answered with a
    /// [`HelperShctlStatResponse`].
    LibandroidShmctlStat { key: u64 },
    /// The request op is unknown: "proot-shm-helper: Bad request".
    BadRequest,
}

/// Port of the switch of the `--shm-helper` main loop
/// (`sysvipc_shm_helper_main()` in `sysvipc_shm.c`): what to do for
/// `request`.  The host owns the process and socket plumbing; the answers
/// are written to the pipe as the C does (`write(1, &fd, sizeof(int))`,
/// `write(1, &response, sizeof(response))`).
pub fn helper_action(request: &HelperRequest) -> HelperAction {
    match request.op {
        HelperRequestOp::Alloc => HelperAction::Allocate {
            size: request.size,
            shmid: request.fd,
        },
        HelperRequestOp::Free => HelperAction::Free { fd: request.fd },
        HelperRequestOp::Distribute => HelperAction::Distribute { fd: request.fd },
        HelperRequestOp::LibandroidShmget => HelperAction::LibandroidShmget {
            key: request.key,
            size: request.size,
            fd: request.fd,
        },
        HelperRequestOp::LibandroidShmat => HelperAction::LibandroidShmat { key: request.key },
        HelperRequestOp::LibandroidShmdt => HelperAction::LibandroidShmdt { fd: request.fd },
        HelperRequestOp::LibandroidShmctlRmid => {
            HelperAction::LibandroidShmctlRmid { key: request.key }
        }
        HelperRequestOp::LibandroidShmctlStat => {
            HelperAction::LibandroidShmctlStat { key: request.key }
        }
    }
}

/// `sysvipc_shmat_chain()`: continue the shmat operation through its chain
/// of syscalls.
pub fn shmat_chain<H: ShmHost>(host: &mut H, config: &mut Config) -> i32 {
    let shm_index = config.waiting_object_index;
    {
        let namespace = config.ipc_namespace.borrow();
        assert!(shm_index < namespace.shms.len());
        assert!(namespace.shms[shm_index].valid);
    }
    match config.chain_state {
        ChainStateKind::ShmatSocket => {
            config.shmat_socket_fd = host.peek_reg(0) as i32;
            if config.shmat_socket_fd < 0 {
                return fail_dont_close(host, config);
            }
            let guest_addr = host.stack_pointer().wrapping_sub(SOCKADDR_UN_SIZE as u64);
            if guest_addr == 0 {
                return fail_dont_close(host, config);
            }
            let Some(address) = host.helper_address() else {
                return fail_dont_close(host, config);
            };
            // The C writes the whole struct sockaddr_un (the family, then
            // the helper's socket path).
            let mut sockaddr = [0u8; SOCKADDR_UN_SIZE];
            sockaddr[..2].copy_from_slice(&(AF_UNIX as u16).to_ne_bytes());
            sockaddr[2..].copy_from_slice(&address);
            if host.write_data(guest_addr, &sockaddr).is_err() {
                return fail_dont_close(host, config);
            }
            host.register_chained_syscall(
                sysnum_rs::sysnum::Sysnum::connect,
                [
                    config.shmat_socket_fd as u64,
                    guest_addr,
                    SOCKADDR_UN_SIZE as u64,
                    0,
                    0,
                    0,
                ],
            );
            config.shmat_guest_buf = guest_addr;
            config.chain_state = ChainStateKind::ShmatConnect;
            1
        }
        ChainStateKind::ShmatConnect => {
            if host.peek_reg(0) != 0 {
                return fail_close_socket(host, config);
            }
            let is_32 = host.is_32on64_mode();
            let pointers = match shm_recvmsg_pointers(host, config.shmat_guest_buf, true, is_32) {
                Ok(pointers) => pointers,
                Err(_) => return fail_close_socket(host, config),
            };
            let shm_fd = config.ipc_namespace.borrow().shms[shm_index].fd;
            let request = HelperRequest {
                op: HelperRequestOp::Distribute,
                fd: shm_fd,
                size: 0,
                key: 0,
            };
            host.send_helper_request(&request, &mut []);
            host.register_chained_syscall(
                sysnum_rs::sysnum::Sysnum::recvmsg,
                [
                    config.shmat_socket_fd as u64,
                    pointers.msghdr_ptr,
                    0,
                    0,
                    0,
                    0,
                ],
            );
            config.chain_state = ChainStateKind::ShmatRecvmsg;
            1
        }
        ChainStateKind::ShmatRecvmsg => {
            let is_32 = host.is_32on64_mode();
            let pointers = match shm_recvmsg_pointers(host, config.shmat_guest_buf, false, is_32) {
                Ok(pointers) => pointers,
                Err(_) => return fail_close_socket(host, config),
            };
            let cmsg_size = cmsg_hdr_size(is_32);
            let mut cmsg_bytes = [0u8; CMSG_HDR_SIZE];
            if host
                .read_data(&mut cmsg_bytes[..cmsg_size], pointers.cmsg_control_ptr)
                .is_err()
            {
                return fail_close_socket(host, config);
            }
            let cmsg = read_cmsg_hdr(is_32, &cmsg_bytes);
            let _ = cmsg.cmsg_len;
            if cmsg.cmsg_level != SOL_SOCKET || cmsg.cmsg_type != SCM_RIGHTS {
                return fail_close_socket(host, config);
            }
            let mut fd_bytes = [0u8; 4];
            if host
                .read_data(&mut fd_bytes, pointers.cmsg_control_ptr + cmsg_size as u64)
                .is_err()
            {
                return fail_close_socket(host, config);
            }
            let fd = i32::from_ne_bytes(fd_bytes);
            if !(0..=0xFFFF).contains(&fd) {
                return fail_close_socket(host, config);
            }
            config.shmat_mem_fd = fd;

            let page_size = host.page_size();
            let map_size = config.ipc_namespace.borrow().shms[shm_index]
                .stats
                .shm_segsz as u64;
            let map_size = (map_size + (page_size - 1)) & !(page_size - 1);

            let mmap_sysnum = if host.mmap2_is_avoided() {
                sysnum_rs::sysnum::Sysnum::mmap
            } else {
                sysnum_rs::sysnum::Sysnum::mmap2
            };
            host.register_chained_syscall(
                mmap_sysnum,
                [0, map_size, PROT_READ_WRITE, MAP_SHARED, fd as u64, 0],
            );
            config.chain_state = ChainStateKind::ShmatMmap;
            1
        }
        ChainStateKind::ShmatMmap => {
            let addr = host.peek_reg(0);
            let pgid = config.process.borrow().pgid;
            let mapping = match host.find_pending_mapping(pgid, shm_index) {
                Some(mapping) => mapping,
                None => unreachable!("No pending mapping found"),
            };
            let size = host.peek_reg(2) as usize;
            host.set_mapping(mapping, addr, size);

            let mem_fd = config.shmat_mem_fd;
            let socket_fd = config.shmat_socket_fd;
            host.register_chained_syscall(
                sysnum_rs::sysnum::Sysnum::close,
                [mem_fd as u64, 0, 0, 0, 0, 0],
            );
            host.register_chained_syscall(
                sysnum_rs::sysnum::Sysnum::close,
                [socket_fd as u64, 0, 0, 0, 0, 0],
            );
            host.force_chain_final_result(addr);
            config.chain_state = ChainStateKind::NotChained;
            host.wake_pending_shmat();
            1
        }
        _ => unreachable!("Invalid chain_state in sysvipc_shmat_chain"),
    }
}

fn fail_close_socket<H: ShmHost>(host: &mut H, config: &mut Config) -> i32 {
    let socket_fd = config.shmat_socket_fd;
    host.register_chained_syscall(
        sysnum_rs::sysnum::Sysnum::close,
        [socket_fd as u64, 0, 0, 0, 0, 0],
    );
    host.force_chain_final_result((-12i64/* -ENOMEM */) as u64);
    config.chain_state = ChainStateKind::NotChained;
    let pgid = config.process.borrow().pgid;
    if let Some(mapping) = host.find_pending_mapping(pgid, config.waiting_object_index) {
        host.free_mapping(mapping);
    }
    host.wake_pending_shmat();
    1
}

fn fail_dont_close<H: ShmHost>(host: &mut H, config: &mut Config) -> i32 {
    config.chain_state = ChainStateKind::NotChained;
    let pgid = config.process.borrow().pgid;
    if let Some(mapping) = host.find_pending_mapping(pgid, config.waiting_object_index) {
        host.free_mapping(mapping);
    }
    host.wake_pending_shmat();
    -12 // -ENOMEM
}

/// `sysvipc_shmdt()`.
pub fn shmdt<H: ShmHost>(host: &mut H, config: &mut Config) -> i32 {
    let addr = host.peek_reg(1);
    let mapped = {
        let process = config.process.borrow();
        process
            .mapped_shms
            .iter()
            .copied()
            .find(|&mapping| config.ipc_namespace.borrow().mappings[mapping].addr == addr)
    };
    if let Some(mapping) = mapped {
        let size = config.ipc_namespace.borrow().mappings[mapping].size;
        host.set_sysnum(sysnum_rs::sysnum::Sysnum::munmap as i32);
        host.poke_reg(2, size as u64);
        config.chain_state = ChainStateKind::Single;
        // This executes the destructor and unlinks the region.
        config
            .process
            .borrow_mut()
            .mapped_shms
            .retain(|&m| m != mapping);
        memmap_destructor(host, mapping, config);
        0
    } else {
        -22 // -EINVAL
    }
}

/// Port of `sysvipc_shm_update_stats()`: the number of attached mappings.
pub fn update_stats(shm: &mut SharedMem) {
    shm.stats.shm_nattch = shm.mappings.len() as u64;
}

/// `sysvipc_shmctl()`.
pub fn shmctl<H: ShmHost>(host: &mut H, config: &mut Config) -> i32 {
    let object_id = host.peek_reg(1) as i32;
    let shm_use_libandroid = config.ipc_namespace.borrow().shm_use_libandroid;
    let mut shm_index: Option<usize> = None;
    if !shm_use_libandroid {
        let namespace = config.ipc_namespace.borrow();
        match lookup_ipc_object(object_id, namespace.shms.len()) {
            Ok((index, generation)) => {
                if !namespace.shms[index].valid || namespace.shms[index].generation != generation {
                    return -22;
                }
                shm_index = Some(index);
            }
            Err(status) => return status,
        }
    } else {
        let namespace = config.ipc_namespace.borrow();
        for (index, shm) in namespace.shms.iter().enumerate() {
            if shm.valid && i64::from(shm.key) == i64::from(object_id) {
                shm_index = Some(index);
                break;
            }
        }
    }

    let cmd = host.peek_reg(2);
    let buf = host.peek_reg(3);

    match cmd {
        // IPC_RMID is 0, so `IPC_RMID | IPC_64` is IPC_64.
        IPC_RMID | IPC_64 => {
            let Some(shm_index) = shm_index else {
                // libandroid memory not mapped under PRoot: pass it on.
                let request = HelperRequest {
                    op: HelperRequestOp::LibandroidShmctlRmid,
                    fd: 0,
                    size: 0,
                    key: object_id as u64,
                };
                host.send_helper_request(&request, &mut []);
                return 0;
            };
            let mappings_empty = config.ipc_namespace.borrow().shms[shm_index]
                .mappings
                .is_empty();
            if mappings_empty {
                // If libandroid-shmem mode the shm is removed upon unmap.
                assert!(!config.ipc_namespace.borrow().shm_use_libandroid);
                do_rmid(host, shm_index, config);
            } else {
                config.ipc_namespace.borrow_mut().shms[shm_index].rmid_pending = true;
            }
            0
        }
        IPC_STAT => {
            let stats = match shm_index {
                Some(shm_index) => {
                    let mut namespace = config.ipc_namespace.borrow_mut();
                    update_stats(&mut namespace.shms[shm_index]);
                    namespace.shms[shm_index].stats
                }
                None => {
                    assert!(config.ipc_namespace.borrow().shm_use_libandroid);
                    let mut stats = ShmidDs::default();
                    let request = HelperRequest {
                        op: HelperRequestOp::LibandroidShmctlStat,
                        fd: 0,
                        size: 0,
                        key: object_id as u64,
                    };
                    let mut response = [0u8; 16];
                    // { size_t size; int status; } with the status at 8.
                    response[8..12].copy_from_slice(&(-5i32).to_ne_bytes());
                    host.send_helper_request(&request, &mut response);
                    let status = i32::from_ne_bytes(response[8..12].try_into().unwrap());
                    if status < 0 {
                        return status;
                    }
                    stats.shm_segsz = usize::from_ne_bytes(response[0..8].try_into().unwrap());
                    stats
                }
            };
            let mut stats = stats;
            if config.ipc_namespace.borrow().shm_use_libandroid {
                stats.shm_perm_mode = 0o666;
            }
            let bytes = shmid_ds_bytes(&stats);
            match host.write_data(buf, &bytes) {
                Ok(()) => 0,
                Err(status) => status,
            }
        }
        _ => -22,
    }
}

/// `sizeof(struct SysVIpcShmidDs)` on 64-bit glibc: `ipc_perm` (6 ints, seq
/// as a short, then 2 longs) = 48, then `shm_segsz`, 3 times, 2 ints and 3
/// words.
pub const SHMID_DS_SIZE: usize = 112;

/// The C layout of `struct SysVIpcShmidDs`, as the tracee receives it.
pub fn shmid_ds_bytes(stats: &ShmidDs) -> Vec<u8> {
    // struct ipc_perm { key_t key; uid_t uid; gid_t gid; uid_t cuid;
    //                   gid_t cgid; mode_t mode; unsigned short seq;
    //                   unsigned short __pad2; unsigned long __unused1;
    //                   unsigned long __unused2; }  // 48 bytes
    let mut bytes = vec![0u8; SHMID_DS_SIZE];
    let mut put =
        |offset: usize, value: &[u8]| bytes[offset..offset + value.len()].copy_from_slice(value);
    put(4, &stats.shm_perm_uid.to_ne_bytes()); // perm.uid
    put(8, &stats.shm_perm_gid.to_ne_bytes()); // perm.gid
    put(12, &stats.shm_perm_cuid.to_ne_bytes()); // perm.cuid
    put(16, &stats.shm_perm_cgid.to_ne_bytes()); // perm.cgid
    put(20, &stats.shm_perm_mode.to_ne_bytes()); // perm.mode
    put(48, &stats.shm_segsz.to_ne_bytes());
    put(56, &stats.shm_atime.to_ne_bytes());
    put(64, &stats.shm_dtime.to_ne_bytes());
    put(72, &stats.shm_ctime.to_ne_bytes());
    put(80, &stats.shm_cpid.to_ne_bytes());
    put(84, &stats.shm_lpid.to_ne_bytes());
    put(88, &stats.shm_nattch.to_ne_bytes());
    bytes
}

/// `sysvipc_shm_inherit_process(parent, child)`: the child gets a copy of
/// each of its parent's mappings, registered in the same segment lists.
pub fn inherit_process(config: &Config, parent: &Config, child: &mut Config) {
    let parent_mappings: Vec<usize> = parent.process.borrow().mapped_shms.clone();
    let mut namespace = config.ipc_namespace.borrow_mut();
    let mut new_mappings = Vec::new();
    for parent_mapping in parent_mappings {
        let mapped = namespace.mappings[parent_mapping].clone();
        let index = namespace.mappings.len();
        namespace.mappings.push(crate::SharedMemMap {
            process: child.process.borrow().pgid,
            ..mapped.clone()
        });
        // LIST_INSERT_AFTER(parent_mapping, new_mapping, link_shmid)
        let position = namespace.shms[mapped.shm_index]
            .mappings
            .iter()
            .position(|&m| m == parent_mapping)
            .map(|position| position + 1)
            .unwrap_or(0);
        namespace.shms[mapped.shm_index]
            .mappings
            .insert(position, index);
        new_mappings.push(index);
    }
    // LIST_INSERT_AFTER(prev, new, link_process): the list is built in order.
    child.process.borrow_mut().mapped_shms = new_mappings;
}

/// `sysvipc_shm_remove_mappings_from_process(process)`: free every mapping.
pub fn remove_mappings_from_process<H: ShmHost>(host: &mut H, config: &mut Config) {
    let mappings: Vec<usize> = config.process.borrow().mapped_shms.clone();
    for mapping in mappings {
        host.free_mapping(mapping);
    }
    config.process.borrow_mut().mapped_shms.clear();
}

/// [`remove_mappings_from_process`] with the helper requests sent by `send`,
/// for a caller without a full [`ShmHost`] (the process teardown).
pub fn remove_mappings_from_process_with(
    config: &mut Config,
    send: &mut dyn FnMut(&HelperRequest),
) {
    let mappings: Vec<usize> = config.process.borrow().mapped_shms.clone();
    for mapping in mappings {
        memmap_destructor_with(mapping, config, send);
    }
    config.process.borrow_mut().mapped_shms.clear();
}

/// `sysvipc_shm_fill_proc(proc_file, ipc_namespace)`.
pub fn fill_proc(namespace: &crate::Namespace, page_size: u64) -> String {
    let mut out = String::new();
    out.push_str(HEADER);
    if namespace.shm_use_libandroid {
        // In libandroid-shmem share mode, existing SHM regions can't be
        // queried.
        return out;
    }
    for (index, shm) in namespace.shms.iter().enumerate() {
        if !shm.valid {
            continue;
        }
        let mut shm = shm.clone();
        update_stats(&mut shm);
        let map_size = shm.stats.shm_segsz as u64;
        let map_size = (map_size + (page_size - 1)) & !(page_size - 1);
        out.push_str(&format!(
            "{:10} {:10}  {:4o} {:21} {:5} {:5}  {:5} {:5} {:5} {:5} {:5} {:10} {:10} {:10} {:21} {:21}\n",
            shm.key,
            ipc_object_id(index, shm.generation),
            shm.stats.shm_perm_mode,
            shm.stats.shm_segsz,
            shm.stats.shm_cpid,
            shm.stats.shm_lpid,
            shm.stats.shm_nattch,
            shm.stats.shm_perm_uid,
            shm.stats.shm_perm_gid,
            shm.stats.shm_perm_cuid,
            shm.stats.shm_perm_cgid,
            shm.stats.shm_atime as u64,
            shm.stats.shm_dtime as u64,
            shm.stats.shm_ctime as u64,
            map_size,
            0u64
        ));
    }
    out
}

/// The header line of `/proc/sysvipc/shm`.
pub const HEADER: &str = "       key      shmid perms                  size  cpid  lpid nattch   uid   gid  cuid  cgid      atime      dtime      ctime                   rss                  swap\n";

/// `sysvipc_shm_namespace_destructor(ipc_namespace)`: clear the destructors
/// of the remaining mappings, so a later free does not touch the namespace.
pub fn namespace_destructor(namespace: &mut crate::Namespace) {
    for shm in &namespace.shms {
        if shm.valid {
            // The C clears the destructor of each mappings' talloc context,
            // so a later free does not touch the namespace.
            let _ = &shm.mappings;
        }
    }
}

#[cfg(test)]
mod helper_tests {
    use super::*;

    /// The tracee's `struct cmsghdr` is read with its own ABI: the length is
    /// a word, so the level and type move with it.
    #[test]
    fn the_cmsg_header_is_read_in_the_tracees_abi() {
        // 64-bit: size_t len, int level, int type, then the data.
        let mut bytes = [0u8; CMSG_HDR_SIZE];
        bytes[0..8].copy_from_slice(&20u64.to_ne_bytes());
        bytes[8..12].copy_from_slice(&SOL_SOCKET.to_ne_bytes());
        bytes[12..16].copy_from_slice(&SCM_RIGHTS.to_ne_bytes());
        assert_eq!(cmsg_hdr_size(false), 16);
        let cmsg = read_cmsg_hdr(false, &bytes);
        assert_eq!(
            (cmsg.cmsg_len, cmsg.cmsg_level, cmsg.cmsg_type),
            (20, SOL_SOCKET, SCM_RIGHTS)
        );

        // 32-bit: the length is 4 bytes, so everything shifts by 4.
        let mut bytes = [0u8; CMSG_HDR_SIZE];
        bytes[0..4].copy_from_slice(&20u32.to_ne_bytes());
        bytes[4..8].copy_from_slice(&SOL_SOCKET.to_ne_bytes());
        bytes[8..12].copy_from_slice(&SCM_RIGHTS.to_ne_bytes());
        assert_eq!(cmsg_hdr_size(true), 12);
        let cmsg = read_cmsg_hdr(true, &bytes);
        assert_eq!(
            (cmsg.cmsg_len, cmsg.cmsg_level, cmsg.cmsg_type),
            (20, SOL_SOCKET, SCM_RIGHTS)
        );
    }

    fn request(op: HelperRequestOp) -> HelperRequest {
        HelperRequest {
            op,
            fd: 7,
            size: 4096,
            key: 0x1234,
        }
    }

    #[test]
    fn every_helper_request_op_is_dispatched() {
        assert_eq!(
            helper_action(&request(HelperRequestOp::Alloc)),
            HelperAction::Allocate {
                size: 4096,
                shmid: 7
            }
        );
        assert_eq!(
            helper_action(&request(HelperRequestOp::Free)),
            HelperAction::Free { fd: 7 }
        );
        assert_eq!(
            helper_action(&request(HelperRequestOp::Distribute)),
            HelperAction::Distribute { fd: 7 }
        );
        assert_eq!(
            helper_action(&request(HelperRequestOp::LibandroidShmget)),
            HelperAction::LibandroidShmget {
                key: 0x1234,
                size: 4096,
                fd: 7
            }
        );
        assert_eq!(
            helper_action(&request(HelperRequestOp::LibandroidShmat)),
            HelperAction::LibandroidShmat { key: 0x1234 }
        );
        assert_eq!(
            helper_action(&request(HelperRequestOp::LibandroidShmdt)),
            HelperAction::LibandroidShmdt { fd: 7 }
        );
        assert_eq!(
            helper_action(&request(HelperRequestOp::LibandroidShmctlRmid)),
            HelperAction::LibandroidShmctlRmid { key: 0x1234 }
        );
        assert_eq!(
            helper_action(&request(HelperRequestOp::LibandroidShmctlStat)),
            HelperAction::LibandroidShmctlStat { key: 0x1234 }
        );
    }
}
