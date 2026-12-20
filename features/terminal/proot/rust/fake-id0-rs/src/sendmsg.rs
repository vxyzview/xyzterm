//! Port of `extension/fake_id0/sendmsg.c`: rewrite the SCM_CREDENTIALS
//! control messages of a sendmsg(2) with the uid and gid PRoot really has.

use crate::{Host, RegVersion, SYSARG_1, SYSARG_2, Tracee, errno, pr};

/// `MAX_CONTROLLEN`: the largest control buffer that is rewritten.
pub const MAX_CONTROLLEN: usize = 1024;

/// `SOL_SOCKET` (`sys/socket.h`).
pub const SOL_SOCKET: i32 = 1;
/// `SCM_CREDENTIALS`.
pub const SCM_CREDENTIALS: i32 = 2;
/// `sizeof(struct ucred)`.
pub const SIZEOF_UCRED: usize = 12;

/// `SYS_SENDMSG` (`linux/net.h`): the socketcall(2) number of sendmsg(2).
pub const SYS_SENDMSG: u64 = 16;

/// The layout of `struct msghdr` and `struct cmsghdr` for the tracee ABI.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct CmsgLayout {
    /// Where `msg_control` is in `struct msghdr`.
    pub control_offset: usize,
    /// The size of a word of the ABI.
    pub word_size: usize,
    /// `sizeof(struct msghdr)`.
    pub sizeof_msghdr: usize,
    /// `sizeof(struct cmsghdr)`.
    pub sizeof_cmsghdr: usize,
    /// `sizeof(long) - 1`, the alignment mask of a cmsghdr.
    pub alignofmask_cmsghdr: usize,
}

/// `struct msghdr` of the C library, for its field offsets: only the start
/// of it matters.
#[repr(C)]
struct Msghdr {
    msg_name: *mut std::ffi::c_void,
    msg_namelen: u32,
    msg_iov: *mut std::ffi::c_void,
    msg_iovlen: usize,
    msg_control: *mut std::ffi::c_void,
    msg_controllen: usize,
    msg_flags: i32,
}

/// `struct cmsghdr` of the C library, for its size.
#[repr(C)]
struct Cmsghdr {
    cmsg_len: usize,
    cmsg_level: i32,
    cmsg_type: i32,
}

impl CmsgLayout {
    /// The layout of the tracee ABI: the host's, or the 32-bit one when
    /// `is_32on64_mode`.
    pub fn new(is_32on64_mode: bool) -> CmsgLayout {
        if is_32on64_mode {
            CmsgLayout {
                control_offset: 16,
                word_size: 4,
                sizeof_msghdr: 28,
                sizeof_cmsghdr: 12,
                alignofmask_cmsghdr: 3,
            }
        } else {
            CmsgLayout {
                control_offset: std::mem::offset_of!(Msghdr, msg_control),
                word_size: std::mem::size_of::<usize>(),
                sizeof_msghdr: std::mem::size_of::<Msghdr>(),
                sizeof_cmsghdr: std::mem::size_of::<Cmsghdr>(),
                alignofmask_cmsghdr: std::mem::size_of::<std::ffi::c_long>() - 1,
            }
        }
    }
}

/// `sendmsg_unpack_control_and_len(msghdr, out_control, out_controllen)`:
/// the `msg_control` and `msg_controllen` fields of a tracee msghdr.
fn sendmsg_unpack_control_and_len(msghdr: &[u8], layout: &CmsgLayout) -> (u64, usize) {
    let at = layout.control_offset;
    let control = read_word(&msghdr[at..], layout.word_size);
    let controllen = read_word(&msghdr[at + layout.word_size..], layout.word_size) as usize;
    (control, controllen)
}

/// A word of the tracee's ABI, read from memory.
fn read_word(bytes: &[u8], word_size: usize) -> u64 {
    if word_size == 4 {
        u32::from_ne_bytes(bytes[..4].try_into().unwrap()) as u64
    } else {
        u64::from_ne_bytes(bytes[..8].try_into().unwrap())
    }
}

/// A word of the tracee's ABI, written to memory.
fn write_word(bytes: &mut [u8], word_size: usize, value: u64) {
    if word_size == 4 {
        bytes[..4].copy_from_slice(&(value as u32).to_ne_bytes());
    } else {
        bytes[..8].copy_from_slice(&value.to_ne_bytes());
    }
}

/// `sendmsg_pack_control(msghdr, control)`: set the `msg_control` field.
fn sendmsg_pack_control(msghdr: &mut [u8], layout: &CmsgLayout, control: u64) {
    let at = layout.control_offset;
    write_word(&mut msghdr[at..], layout.word_size, control);
}

/// `sendmsg_unpack_cmsghdr(cmsghdr, out_len, out_level, out_type)`.
fn sendmsg_unpack_cmsghdr(cmsghdr: &[u8], layout: &CmsgLayout) -> (usize, i32, i32) {
    if layout.word_size == 4 {
        let word = |at: usize| u32::from_ne_bytes(cmsghdr[at..at + 4].try_into().unwrap());
        (word(0) as usize, word(4) as i32, word(8) as i32)
    } else {
        let len = usize::from_ne_bytes(cmsghdr[0..8].try_into().unwrap());
        let level = i32::from_ne_bytes(cmsghdr[8..12].try_into().unwrap());
        let kind = i32::from_ne_bytes(cmsghdr[12..16].try_into().unwrap());
        (len, level, kind)
    }
}

/// `handle_sendmsg_enter_end(tracee, sysnum)`: read the sendmsg(2) header
/// (directly or through socketcall(2)), and when its control buffer holds
/// SCM_CREDENTIALS messages, set their uid and gid to the ones PRoot really
/// has, in a new buffer and header written into the tracee.
pub fn handle_sendmsg_enter_end(tracee: &mut dyn Tracee, host: &mut dyn Host, sysnum: i32) -> i32 {
    let is_socketcall = sysnum == pr::socketcall;
    let layout = CmsgLayout::new(tracee.is_32on64_mode());

    // Read sendmsg header.
    let mut msg;
    let mut socketcall_args = [0u64; 3];
    if !is_socketcall {
        let address = tracee.peek_reg(RegVersion::Current, SYSARG_2);
        match tracee.read_data(address, layout.sizeof_msghdr) {
            Ok(data) => msg = data,
            Err(status) => return status,
        }
    } else {
        // Check if socketcall(2) is a sendmsg(2).
        if tracee.peek_reg(RegVersion::Current, SYSARG_1) != SYS_SENDMSG {
            return 0;
        }

        // Read socketcall args structure, words of the tracee.
        let address = tracee.peek_reg(RegVersion::Current, SYSARG_2);
        match tracee.peek_socketcall_args(address, 3) {
            Ok(args) => socketcall_args.copy_from_slice(&args),
            Err(status) => return status,
        }

        // Read sendmsg header.
        match tracee.read_data(socketcall_args[1], layout.sizeof_msghdr) {
            Ok(data) => msg = data,
            Err(status) => return status,
        }
    }

    let (msg_control, msg_controllen) = sendmsg_unpack_control_and_len(&msg, &layout);
    if msg_control != 0 && msg_controllen != 0 {
        let mut did_modify = false;

        if msg_controllen > MAX_CONTROLLEN {
            tracee.verbose(
                1,
                &format!(
                    "sendmsg() with msg_controllen={}, is_32on64_mode={}, not doing fixup",
                    msg_controllen,
                    tracee.is_32on64_mode() as i32
                ),
            );
            return 0;
        }

        // Read cmsg header.
        let mut cmsg_buf = match tracee.read_data(msg_control, msg_controllen) {
            Ok(data) => data,
            Err(status) => return status,
        };

        // Iterate over control messages.
        let mut position = 0;
        while position < msg_controllen {
            if msg_controllen - position < layout.sizeof_cmsghdr {
                // Malformed - header didn't fit in last entry.
                return 0;
            }

            let (cmsg_len, cmsg_level, cmsg_type) =
                sendmsg_unpack_cmsghdr(&cmsg_buf[position..], &layout);

            if !(cmsg_len >= layout.sizeof_cmsghdr && cmsg_len <= msg_controllen - position) {
                // Malformed - header or body didn't fit in entry.
                return 0;
            }

            // Look into cmsg data.
            if cmsg_level == SOL_SOCKET && cmsg_type == SCM_CREDENTIALS {
                // cmsg_len != CMSG_LEN(sizeof(struct ucred)).
                if cmsg_len != layout.sizeof_cmsghdr + SIZEOF_UCRED {
                    // Malformed - struct ucred size mismatch.
                    return 0;
                }
                let cred = position + layout.sizeof_cmsghdr;
                // Set uid and gid of SCM_CREDENTIALS to the ones proot really
                // has. Pid is not changed as we don't fiddle with getpid().
                cmsg_buf[cred + 4..cred + 8].copy_from_slice(&host.getuid().to_ne_bytes());
                cmsg_buf[cred + 8..cred + 12].copy_from_slice(&host.getgid().to_ne_bytes());
                did_modify = true;
            }

            // Advance to next message (CMSG_NXTHDR).
            position += (cmsg_len + layout.alignofmask_cmsghdr) & !layout.alignofmask_cmsghdr;
        }

        if did_modify {
            // Write cmsg data into tracee.
            let new_control = tracee.alloc_mem(msg_controllen);
            if new_control == 0 {
                return -errno::ENOMEM;
            }

            if tracee.write_data(new_control, &cmsg_buf).is_err() {
                return -errno::ENOMEM;
            }

            // Write sendmsg header.
            let sendmsg_header_addr = tracee.alloc_mem(layout.sizeof_msghdr);
            if sendmsg_header_addr == 0 {
                return -errno::ENOMEM;
            }

            sendmsg_pack_control(&mut msg, &layout, new_control);
            if tracee.write_data(sendmsg_header_addr, &msg).is_err() {
                return -errno::ENOMEM;
            }

            // Write address of the new sendmsg header.
            if !is_socketcall {
                tracee.poke_reg(SYSARG_2, sendmsg_header_addr);
            } else {
                socketcall_args[1] = sendmsg_header_addr;
                if let Err(status) = tracee.push_socketcall_args(&socketcall_args) {
                    return status;
                }
            }
        }
    }

    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SYSARG_3;
    use crate::test_support::{FakeHost, FakeTracee};

    /// A control buffer with one SCM_CREDENTIALS message: len, level, type,
    /// then a ucred (pid, uid, gid).
    fn credentials_control(word_size: usize) -> Vec<u8> {
        let len = if word_size == 4 { 12 + 12 } else { 16 + 12 };
        let mut control = Vec::new();
        if word_size == 4 {
            control.extend_from_slice(&(len as u32).to_ne_bytes());
            control.extend_from_slice(&(SOL_SOCKET as u32).to_ne_bytes());
            control.extend_from_slice(&(SCM_CREDENTIALS as u32).to_ne_bytes());
        } else {
            control.extend_from_slice(&(len as usize).to_ne_bytes());
            control.extend_from_slice(&SOL_SOCKET.to_ne_bytes());
            control.extend_from_slice(&SCM_CREDENTIALS.to_ne_bytes());
        }
        control.extend_from_slice(&7i32.to_ne_bytes()); // pid
        control.extend_from_slice(&8u32.to_ne_bytes()); // uid
        control.extend_from_slice(&9u32.to_ne_bytes()); // gid
        control
    }

    fn msghdr(control: u64, controllen: usize, layout: &CmsgLayout) -> Vec<u8> {
        let mut msg = vec![0u8; layout.sizeof_msghdr];
        let at = layout.control_offset;
        write_word(&mut msg[at..], layout.word_size, control);
        write_word(
            &mut msg[at + layout.word_size..],
            layout.word_size,
            controllen as u64,
        );
        msg
    }

    #[test]
    fn the_64_bit_layout_is_the_hosts() {
        let layout = CmsgLayout::new(false);
        assert_eq!(layout.word_size, std::mem::size_of::<usize>());
        assert_eq!(layout.sizeof_cmsghdr, 16);
        assert_eq!(layout.sizeof_msghdr, 56);
        assert_eq!(layout.control_offset, 32);
        assert_eq!(layout.alignofmask_cmsghdr, 7);
    }

    #[test]
    fn the_32_on_64_layout_is_the_32_bit_abis() {
        let layout = CmsgLayout::new(true);
        assert_eq!(layout.word_size, 4);
        assert_eq!(layout.sizeof_cmsghdr, 12);
        assert_eq!(layout.sizeof_msghdr, 28);
        assert_eq!(layout.control_offset, 16);
        assert_eq!(layout.alignofmask_cmsghdr, 3);
    }

    #[test]
    fn the_control_and_length_round_trip() {
        for layout in [CmsgLayout::new(false), CmsgLayout::new(true)] {
            let msg = msghdr(0x1234, 0x40, &layout);
            assert_eq!(
                sendmsg_unpack_control_and_len(&msg, &layout),
                (0x1234, 0x40)
            );
            let mut packed = msg.clone();
            sendmsg_pack_control(&mut packed, &layout, 0x5678);
            assert_eq!(
                sendmsg_unpack_control_and_len(&packed, &layout),
                (0x5678, 0x40)
            );
        }
    }

    #[test]
    fn the_credentials_are_rewritten() {
        let layout = CmsgLayout::new(false);
        let control = credentials_control(8);
        let mut tracee = FakeTracee::new()
            .with_current(SYSARG_2, 0x3000)
            .with_memory(0x3000, msghdr(0x4000, control.len(), &layout))
            .with_memory(0x4000, control);
        let mut host = FakeHost::new();
        host.uid = 1000;
        host.gid = 1001;
        assert_eq!(
            handle_sendmsg_enter_end(&mut tracee, &mut host, pr::sendmsg),
            0
        );
        // The rewritten control buffer: pid kept, uid/gid the host's.
        let written_control = tracee
            .written
            .iter()
            .find(|(address, _)| *address == 0x10000)
            .unwrap();
        let cred = &written_control.1[16..];
        assert_eq!(i32::from_ne_bytes(cred[0..4].try_into().unwrap()), 7);
        assert_eq!(u32::from_ne_bytes(cred[4..8].try_into().unwrap()), 1000);
        assert_eq!(u32::from_ne_bytes(cred[8..12].try_into().unwrap()), 1001);
        // And the header points at it.
        let header = tracee
            .written
            .iter()
            .find(|(address, _)| *address == 0x10020)
            .unwrap();
        let (new_control, _) = sendmsg_unpack_control_and_len(&header.1, &layout);
        assert_eq!(new_control, 0x10000);
        assert_eq!(tracee.current[&SYSARG_2.0], 0x10020);
    }

    #[test]
    fn another_control_message_is_left_alone() {
        let layout = CmsgLayout::new(false);
        let mut control = credentials_control(8);
        // Change the type to something else.
        control[12..16].copy_from_slice(&1i32.to_ne_bytes());
        let mut tracee = FakeTracee::new()
            .with_current(SYSARG_2, 0x3000)
            .with_memory(0x3000, msghdr(0x4000, control.len(), &layout))
            .with_memory(0x4000, control);
        let mut host = FakeHost::new();
        assert_eq!(
            handle_sendmsg_enter_end(&mut tracee, &mut host, pr::sendmsg),
            0
        );
        assert!(tracee.written.is_empty());
    }

    #[test]
    fn a_malformed_length_is_left_alone() {
        let layout = CmsgLayout::new(false);
        let mut control = credentials_control(8);
        control[0..8].copy_from_slice(&1000usize.to_ne_bytes());
        let mut tracee = FakeTracee::new()
            .with_current(SYSARG_2, 0x3000)
            .with_memory(0x3000, msghdr(0x4000, control.len(), &layout))
            .with_memory(0x4000, control);
        let mut host = FakeHost::new();
        assert_eq!(
            handle_sendmsg_enter_end(&mut tracee, &mut host, pr::sendmsg),
            0
        );
        assert!(tracee.written.is_empty());
    }

    #[test]
    fn a_mismatched_ucred_size_is_left_alone() {
        let layout = CmsgLayout::new(false);
        let mut control = credentials_control(8);
        control[0..8].copy_from_slice(&20usize.to_ne_bytes());
        let mut tracee = FakeTracee::new()
            .with_current(SYSARG_2, 0x3000)
            .with_memory(0x3000, msghdr(0x4000, control.len(), &layout))
            .with_memory(0x4000, control);
        let mut host = FakeHost::new();
        assert_eq!(
            handle_sendmsg_enter_end(&mut tracee, &mut host, pr::sendmsg),
            0
        );
        assert!(tracee.written.is_empty());
    }

    #[test]
    fn a_too_long_control_buffer_is_not_fixed_up() {
        let layout = CmsgLayout::new(false);
        let control = vec![0u8; MAX_CONTROLLEN + 1];
        let mut tracee = FakeTracee::new()
            .with_current(SYSARG_2, 0x3000)
            .with_memory(0x3000, msghdr(0x4000, control.len(), &layout))
            .with_memory(0x4000, control);
        let mut host = FakeHost::new();
        assert_eq!(
            handle_sendmsg_enter_end(&mut tracee, &mut host, pr::sendmsg),
            0
        );
        assert!(tracee.written.is_empty());
        assert_eq!(tracee.verbose.len(), 1);
        assert!(tracee.verbose[0].contains("not doing fixup"));
    }

    #[test]
    fn no_control_buffer_is_nothing_to_do() {
        let layout = CmsgLayout::new(false);
        let mut tracee = FakeTracee::new()
            .with_current(SYSARG_2, 0x3000)
            .with_memory(0x3000, msghdr(0, 0, &layout));
        let mut host = FakeHost::new();
        assert_eq!(
            handle_sendmsg_enter_end(&mut tracee, &mut host, pr::sendmsg),
            0
        );
        assert!(tracee.written.is_empty());
    }

    #[test]
    fn an_unreadable_header_is_an_error() {
        let mut tracee = FakeTracee::new().with_current(SYSARG_2, 0x9000);
        let mut host = FakeHost::new();
        assert_eq!(
            handle_sendmsg_enter_end(&mut tracee, &mut host, pr::sendmsg),
            -errno::EFAULT
        );
    }

    #[test]
    fn an_allocation_failure_is_enomem() {
        let layout = CmsgLayout::new(false);
        let control = credentials_control(8);
        let mut tracee = FakeTracee::new()
            .with_current(SYSARG_2, 0x3000)
            .with_memory(0x3000, msghdr(0x4000, control.len(), &layout))
            .with_memory(0x4000, control);
        tracee.alloc_fails = true;
        let mut host = FakeHost::new();
        assert_eq!(
            handle_sendmsg_enter_end(&mut tracee, &mut host, pr::sendmsg),
            -errno::ENOMEM
        );
    }

    #[test]
    fn a_32_on_64_control_buffer_is_rewritten_too() {
        let layout = CmsgLayout::new(true);
        let control = credentials_control(4);
        let mut tracee = FakeTracee::new()
            .with_current(SYSARG_2, 0x3000)
            .with_memory(0x3000, msghdr(0x4000, control.len(), &layout))
            .with_memory(0x4000, control);
        tracee.abi = crate::Abi::Abi2;
        let mut host = FakeHost::new();
        assert_eq!(
            handle_sendmsg_enter_end(&mut tracee, &mut host, pr::sendmsg),
            0
        );
        assert!(
            tracee
                .written
                .iter()
                .any(|(address, _)| *address == 0x10000)
        );
    }

    #[test]
    fn a_socketcall_sendmsg_is_rewritten_and_its_args_updated() {
        let layout = CmsgLayout::new(false);
        let control = credentials_control(8);
        let mut tracee = FakeTracee::new()
            .with_current(SYSARG_1, SYS_SENDMSG)
            .with_current(SYSARG_2, 0x5000)
            .with_memory(0x5000, {
                let mut args = Vec::new();
                args.extend_from_slice(&9u64.to_ne_bytes());
                args.extend_from_slice(&0x3000u64.to_ne_bytes());
                args.extend_from_slice(&0u64.to_ne_bytes());
                args
            })
            .with_memory(0x3000, msghdr(0x4000, control.len(), &layout))
            .with_memory(0x4000, control);
        tracee.socketcall_args = vec![9, 0x3000, 0];
        let mut host = FakeHost::new();
        assert_eq!(
            handle_sendmsg_enter_end(&mut tracee, &mut host, pr::socketcall),
            0
        );
        // The new header address went back into the socketcall args.
        assert_eq!(tracee.socketcall_args[1], 0x10020);
    }

    #[test]
    fn another_socketcall_is_ignored() {
        let mut tracee = FakeTracee::new().with_current(SYSARG_1, 2);
        let mut host = FakeHost::new();
        assert_eq!(
            handle_sendmsg_enter_end(&mut tracee, &mut host, pr::socketcall),
            0
        );
        assert!(tracee.written.is_empty());
    }

    #[test]
    fn an_unreadable_socketcall_args_is_an_error() {
        let mut tracee = FakeTracee::new()
            .with_current(SYSARG_1, SYS_SENDMSG)
            .with_current(SYSARG_2, 0x5000);
        let mut host = FakeHost::new();
        assert_eq!(
            handle_sendmsg_enter_end(&mut tracee, &mut host, pr::socketcall),
            -errno::EFAULT
        );
    }

    #[test]
    fn the_control_of_an_empty_buffer_is_zero() {
        let layout = CmsgLayout::new(false);
        let msg = msghdr(0, 0, &layout);
        assert_eq!(sendmsg_unpack_control_and_len(&msg, &layout), (0, 0));
    }

    #[test]
    fn the_third_sysarg_is_only_a_convenience() {
        // The module reads SYSARG_2; SYSARG_3 stays untouched.
        let layout = CmsgLayout::new(false);
        let mut tracee = FakeTracee::new()
            .with_current(SYSARG_2, 0x3000)
            .with_memory(0x3000, msghdr(0, 0, &layout));
        let before = tracee.peek_reg(RegVersion::Current, SYSARG_3);
        let mut host = FakeHost::new();
        handle_sendmsg_enter_end(&mut tracee, &mut host, pr::sendmsg);
        assert_eq!(tracee.peek_reg(RegVersion::Current, SYSARG_3), before);
    }
}
