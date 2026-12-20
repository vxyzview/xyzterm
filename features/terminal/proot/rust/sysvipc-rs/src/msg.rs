//! Port of `proot/src/main/cpp/extension/sysvipc/sysvipc_msg.c`: the message
//! queue handlers.
//!
//! The C's `STAILQ` of queue items is a `VecDeque`; the waiting tracees the C
//! walks from the global list are visited through
//! [`VipcHost::for_each_tracee`].

#![forbid(unsafe_code)]

use crate::{
    ipc_object_id, lookup_ipc_object, ChainStateKind, Config, ForEach, MsgQueue, MsgQueueItem,
    VipcHost, WaitReason,
};

/// `SYSVIPC_MAX_MSG_SIZE`.
pub const MAX_MSG_SIZE: usize = 0xFFFF;

/// `IPC_PRIVATE`.
pub const IPC_PRIVATE: u64 = 0;
/// `IPC_CREAT`.
pub const IPC_CREAT: u64 = 0o1000;
/// `IPC_EXCL`.
pub const IPC_EXCL: u64 = 0o2000;
/// `IPC_NOWAIT`.
pub const IPC_NOWAIT: i32 = 0o4000;
/// `IPC_RMID`.
pub const IPC_RMID: u64 = 0;
/// `IPC_STAT`.
pub const IPC_STAT: u64 = 2;
/// `MSG_NOERROR`.
pub const MSG_NOERROR: i32 = 0o10000;
/// `MSG_COPY`.
pub const MSG_COPY: i32 = 0o40000;
/// `MSG_EXCEPT`.
pub const MSG_EXCEPT: i32 = 0o20000;
/// `SYSVIPC_IPC_64` (`__IPC_64`).
pub const IPC_64: u64 = 0x100;
/// The `cmd` of a msgctl, with the IPC_64 flag masked off (`cmd & ~IPC_64`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MsgCtlCmd {
    /// `IPC_RMID`.
    Rmid,
    /// `IPC_STAT`.
    Stat,
    /// Another command: the C's default case.
    Other(u64),
}

impl MsgCtlCmd {
    /// `cmd` with the IPC_64 bit removed.
    pub fn from_cmd(cmd: u64) -> MsgCtlCmd {
        match cmd & !IPC_64 {
            0 => MsgCtlCmd::Rmid,
            2 => MsgCtlCmd::Stat,
            other => MsgCtlCmd::Other(other),
        }
    }
}

/// `-EAGAIN`.
pub const EAGAIN: i32 = -11;

/// `sysvipc_msg_match(sender_type, receiver_filter, receiver_flag)`.
pub fn msg_match(sender_type: i64, receiver_filter: i32, receiver_flag: i32) -> bool {
    let mut matched = receiver_filter == 0
        || sender_type == i64::from(receiver_filter)
        || (receiver_filter < 0 && sender_type <= -i64::from(receiver_filter));
    if receiver_flag & MSG_EXCEPT != 0 {
        matched = !matched;
    }
    matched
}

/// `sysvipc_msg_deliver()`: copy a message into the receiver's buffer.
///
/// Returns the message size delivered, or -errno.
pub fn msg_deliver<H: VipcHost>(
    host: &mut H,
    recipient: &mut Config,
    queue: &mut MsgQueue,
    msg: &MsgQueueItem,
    delivery_time: i64,
) -> i32 {
    let mut msgsz = recipient.msgrcv_msgsz;
    if msg.mtext.len() > msgsz {
        if recipient.msgrcv_msgflg & MSG_NOERROR == 0 {
            return -7; // -E2BIG
        }
    } else {
        msgsz = msg.mtext.len();
    }

    let word = host.sizeof_word();
    let mtype = if word == 4 {
        (msg.mtype as i32).to_ne_bytes().to_vec()
    } else {
        msg.mtype.to_ne_bytes().to_vec()
    };
    if let Err(status) = host.write_data(recipient.msgrcv_msgp, &mtype) {
        return status;
    }
    if let Err(status) = host.write_data(recipient.msgrcv_msgp + word as u64, &msg.mtext[..msgsz]) {
        return status;
    }
    queue.stats.msg_lrpid = host.pid();
    queue.stats.msg_rtime = delivery_time;
    msgsz as i32
}

/// `sysvipc_msgget()`.
pub fn msgget<H: VipcHost>(host: &mut H, config: &mut Config) -> i32 {
    let queue_id = host.peek_reg(1);
    let msgflg = host.peek_reg(2);
    let mut namespace = config.ipc_namespace.borrow_mut();

    let mut unused_slot = 0;
    let mut found_unused_slot = false;
    let mut found_queue = false;
    let mut queue_index = 0;
    while queue_index < namespace.queues.len() {
        if namespace.queues[queue_index].valid {
            if queue_id != IPC_PRIVATE
                && i64::from(namespace.queues[queue_index].key) == queue_id as i64
            {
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
            return -2; // -ENOENT
        }
        if found_unused_slot {
            queue_index = unused_slot;
        } else {
            queue_index = namespace.queues.len();
            namespace.queues.push(MsgQueue::default());
        }
        let queue = &mut namespace.queues[queue_index];
        queue.key = queue_id as i32;
        queue.valid = true;
        queue.stats.msg_qbytes = 1024 * 64; // Not an enforced limit.
    } else if msgflg & IPC_CREAT != 0 && msgflg & IPC_EXCL != 0 {
        return -17; // -EEXIST
    }

    ipc_object_id(queue_index, namespace.queues[queue_index].generation)
}

/// `sysvipc_msgsnd()`.
pub fn msgsnd<H: VipcHost>(host: &mut H, config: &mut Config) -> i32 {
    let object_id = host.peek_reg(1) as i32;
    let queue_index = {
        let namespace = config.ipc_namespace.borrow();
        match lookup_ipc_object(object_id, namespace.queues.len()) {
            Ok((index, generation)) => {
                if !namespace.queues[index].valid
                    || namespace.queues[index].generation != generation
                {
                    return -22;
                }
                index
            }
            Err(status) => return status,
        }
    };

    let msgp = host.peek_reg(2);
    let msgsz = host.peek_reg(3) as usize;
    if msgsz > MAX_MSG_SIZE {
        return -22; // -EINVAL
    }
    // The message type is a long: a word of the guest, not of the host.
    let word = host.sizeof_word();
    let mut mtype_bytes = [0u8; std::mem::size_of::<u64>()];
    if let Err(status) = host.read_data(&mut mtype_bytes[..word], msgp) {
        return status;
    }
    let mtype = if word == 4 {
        i64::from(i32::from_ne_bytes(mtype_bytes[..4].try_into().unwrap()))
    } else {
        i64::from_ne_bytes(mtype_bytes)
    };
    if mtype < 1 {
        return -22;
    }

    let mut mtext = vec![0u8; msgsz];
    if let Err(status) = host.read_data(&mut mtext, msgp + word as u64) {
        return status;
    }
    let item = MsgQueueItem { mtype, mtext };

    let current_time = host.now();
    let pid = host.pid();
    {
        let mut namespace = config.ipc_namespace.borrow_mut();
        let queue = &mut namespace.queues[queue_index];
        queue.stats.msg_lspid = pid;
        queue.stats.msg_stime = current_time;
    }

    // Deliver to a waiting msgrcv.
    let namespace_rc = std::rc::Rc::clone(&config.ipc_namespace);
    let matching = item.clone();
    host.for_each_tracee(&mut |_, receiver| {
        if !std::rc::Rc::ptr_eq(&receiver.ipc_namespace, &namespace_rc) {
            return ForEach::Continue;
        }
        if receiver.wait_reason == WaitReason::QueueRecv
            && receiver.waiting_object_index == queue_index
            && msg_match(
                matching.mtype,
                receiver.msgrcv_msgtyp,
                receiver.msgrcv_msgflg,
            )
        {
            receiver.chain_state = ChainStateKind::MsgrcvRetry;
            return ForEach::WakeAndStop(EAGAIN as i64);
        }
        ForEach::Continue
    });

    let mut namespace = config.ipc_namespace.borrow_mut();
    let queue = &mut namespace.queues[queue_index];
    let text_length = item.mtext.len() as u64;
    queue.items.push_back(item);
    queue.stats.msg_qnum += 1;
    queue.stats.msg_cbytes += text_length;
    0
}

/// `sysvipc_do_msgrcv()`.
pub fn do_msgrcv<H: VipcHost>(
    host: &mut H,
    config: &mut Config,
    queue_index: usize,
    queue: &mut MsgQueue,
) -> i32 {
    if (config.msgrcv_msgsz as i32) < 0 {
        return -22;
    }
    if config.msgrcv_msgflg & !(IPC_NOWAIT | MSG_NOERROR | MSG_COPY | MSG_EXCEPT) != 0 {
        return -22;
    }
    let copy = config.msgrcv_msgflg & MSG_COPY != 0;
    if copy {
        if config.msgrcv_msgflg & IPC_NOWAIT == 0 {
            return -22;
        }
        if config.msgrcv_msgflg & MSG_EXCEPT != 0 {
            return -22;
        }
    }

    let found = if copy {
        queue.items.get(config.msgrcv_msgtyp as usize).cloned()
    } else {
        queue
            .items
            .iter()
            .find(|item| msg_match(item.mtype, config.msgrcv_msgtyp, config.msgrcv_msgflg))
            .cloned()
    };

    let Some(found) = found else {
        if config.msgrcv_msgflg & IPC_NOWAIT != 0 {
            return -42; // -ENOMSG
        }
        config.wait_reason = WaitReason::QueueRecv;
        config.waiting_object_index = queue_index;
        return 0;
    };

    let now = host.now();
    let status = msg_deliver(host, config, queue, &found, now);

    if status >= 0 && !copy {
        queue.stats.msg_qnum -= 1;
        queue.stats.msg_cbytes -= found.mtext.len() as u64;
        if let Some(position) = queue.items.iter().position(|item| *item == found) {
            queue.items.remove(position);
        }
    }
    status
}

/// `sysvipc_msgrcv()`.
pub fn msgrcv<H: VipcHost>(host: &mut H, config: &mut Config) -> i32 {
    let object_id = host.peek_reg(1) as i32;
    let queue_index = {
        let namespace = config.ipc_namespace.borrow();
        match lookup_ipc_object(object_id, namespace.queues.len()) {
            Ok((index, generation)) => {
                if !namespace.queues[index].valid
                    || namespace.queues[index].generation != generation
                {
                    return -22;
                }
                index
            }
            Err(status) => return status,
        }
    };

    config.msgrcv_msgp = host.peek_reg(2);
    config.msgrcv_msgsz = host.peek_reg(3) as usize;
    config.msgrcv_msgtyp = host.peek_reg(4) as i32;
    config.msgrcv_msgflg = host.peek_reg(5) as i32;

    let mut queue = config.ipc_namespace.borrow().queues[queue_index].clone();
    let status = do_msgrcv(host, config, queue_index, &mut queue);
    config.ipc_namespace.borrow_mut().queues[queue_index] = queue;
    status
}

/// `sysvipc_msgrcv_retry()`.
pub fn msgrcv_retry<H: VipcHost>(host: &mut H, config: &mut Config) -> i32 {
    assert_eq!(config.chain_state, ChainStateKind::MsgrcvRetry);
    let mut status = config.status_after_wait as i32;

    if status == EAGAIN {
        let queue_index = config.waiting_object_index;
        let mut queue = {
            let namespace = config.ipc_namespace.borrow();
            assert!(queue_index < namespace.queues.len());
            assert!(namespace.queues[queue_index].valid);
            namespace.queues[queue_index].clone()
        };
        status = do_msgrcv(host, config, queue_index, &mut queue);
        config.ipc_namespace.borrow_mut().queues[queue_index] = queue;

        // A retry handler that requested a wait again: spurious wakeup.
        if config.wait_reason != WaitReason::NotWaiting {
            status = -4; // -EINTR
            config.wait_reason = WaitReason::NotWaiting;
        }
    }

    config.chain_state = ChainStateKind::NotChained;
    status
}

/// `sysvipc_msgctl()`.
pub fn msgctl<H: VipcHost>(host: &mut H, config: &mut Config) -> i32 {
    let object_id = host.peek_reg(1) as i32;
    let queue_index = {
        let namespace = config.ipc_namespace.borrow();
        match lookup_ipc_object(object_id, namespace.queues.len()) {
            Ok((index, generation)) => {
                if !namespace.queues[index].valid
                    || namespace.queues[index].generation != generation
                {
                    return -22;
                }
                index
            }
            Err(status) => return status,
        }
    };

    let cmd = host.peek_reg(2);
    let buf = host.peek_reg(3);

    // The C's switch has `case IPC_RMID: case IPC_RMID | SYSVIPC_IPC_64:`,
    // which is just `cmd & ~IPC_64`.
    match MsgCtlCmd::from_cmd(cmd) {
        MsgCtlCmd::Rmid => {
            let namespace_rc = std::rc::Rc::clone(&config.ipc_namespace);
            host.for_each_tracee(&mut |_, waiting| {
                if !std::rc::Rc::ptr_eq(&waiting.ipc_namespace, &namespace_rc) {
                    return ForEach::Continue;
                }
                if waiting.wait_reason == WaitReason::QueueRecv
                    && waiting.waiting_object_index == queue_index
                {
                    return ForEach::Wake(-43 /* -EIDRM */);
                }
                ForEach::Continue
            });
            let mut namespace = config.ipc_namespace.borrow_mut();
            let queue = &mut namespace.queues[queue_index];
            queue.valid = false;
            queue.generation = queue.generation.wrapping_add(1);
            queue.items = Default::default();
            0
        }
        MsgCtlCmd::Stat => {
            let stats = config.ipc_namespace.borrow().queues[queue_index].stats;
            let bytes = host.msqid_ds_bytes(&stats);
            match host.write_data(buf, &bytes) {
                Ok(()) => 0,
                Err(status) => status,
            }
        }
        _ => -22,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::fake_host;

    /// The message type is a long of the *guest*: one word, then the text.
    /// A 32-bit tracee gets 4 bytes, not the host's 8.
    #[test]
    fn the_message_type_is_a_guest_word() {
        for word_size in [8usize, 4] {
            let mut host = fake_host();
            host.word_size = word_size;
            let mut config = Config {
                msgrcv_msgp: 0x1000,
                msgrcv_msgsz: 16,
                ..Config::default()
            };
            let mut queue = MsgQueue::default();
            let msg = MsgQueueItem {
                mtype: 2,
                mtext: b"hi".to_vec(),
            };

            assert_eq!(msg_deliver(&mut host, &mut config, &mut queue, &msg, 0), 2);

            let expected_type = if word_size == 4 {
                2i32.to_ne_bytes().to_vec()
            } else {
                2i64.to_ne_bytes().to_vec()
            };
            assert_eq!(host.written[0], (0x1000, expected_type));
            assert_eq!(host.written[1], (0x1000 + word_size as u64, b"hi".to_vec()));
        }
    }
}
