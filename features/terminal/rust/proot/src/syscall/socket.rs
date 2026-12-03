//! Port of the socket helpers of `syscall/socket.c` used by `fake_id0`:
//! socketcall argument marshalling, SCM_CREDENTIALS fixup and peer
//! credentials.

#![allow(dead_code, non_snake_case)]

use std::os::raw::{c_int, c_long};

use crate::abi::{is_32on64_mode, sizeof_word};
use crate::compat::Word;
use crate::extension::{get_extension, Callback};
use crate::mem::{alloc_mem, peek_word, poke_word, read_data, write_data};
use crate::reg::{peek_reg, poke_reg, Reg, RegVersion, SYSARG_1, SYSARG_2, SYSARG_3, SYSARG_4, SYSARG_RESULT};
use crate::sysnum::{get_sysnum, Sysnum, PR_getsockopt, PR_socket, PR_socketcall};
use crate::tracee::{get_tracee, Tracee};

pub const SYS_SOCKET: Word = 1;
pub const SYS_BIND: Word = 2;
pub const SYS_CONNECT: Word = 3;
pub const SYS_SENDTO: Word = 11;
pub const SYS_GETSOCKOPT: Word = 15;
pub const SYS_SENDMSG: Word = 16;

pub const SOL_SOCKET: Word = 1;
pub const SO_PEERCRED: Word = 17;
pub const SCM_CREDENTIALS: c_int = 2;
const MAX_CONTROLLEN: usize = 1024;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Ucred {
    pub pid: i32,
    pub uid: u32,
    pub gid: u32,
}

fn sysarg(index: usize) -> Reg {
    match index {
        0 => SYSARG_1,
        1 => SYSARG_2,
        2 => SYSARG_3,
        3 => SYSARG_4,
        _ => SYSARG_4,
    }
}

/// `peek_socketcall_args()`.
pub fn peek_socketcall_args(tracee: &Tracee, address: Word, args: &mut [Word], nb_args: usize) -> c_int {
    let word = sizeof_word(tracee) as Word;
    for (index, slot) in args.iter_mut().take(nb_args).enumerate() {
        *slot = peek_word(tracee, address + index as Word * word);
    }
    0
}

/// `push_socketcall_args()`.
pub fn push_socketcall_args(tracee: &mut Tracee, args: &[Word], nb_args: usize) -> c_int {
    let word = sizeof_word(tracee) as isize;
    let address = alloc_mem(tracee, nb_args as isize * word);
    if address == 0 {
        return -libc::EFAULT;
    }
    for (index, value) in args.iter().take(nb_args).enumerate() {
        poke_word(tracee, address + index as Word * word as Word, *value);
    }
    poke_reg(tracee, SYSARG_2, address);
    0
}

/// `get_socket_syscall_args()`.
pub fn get_socket_syscall_args(
    tracee: &Tracee,
    sysnum: Sysnum,
    call: Word,
    args: &mut [Word],
    nb_args: usize,
) -> bool {
    let current = get_sysnum(tracee, RegVersion::Original);
    if current == sysnum {
        for index in 0..nb_args {
            args[index] = peek_reg(tracee, RegVersion::Original, sysarg(index));
        }
        return true;
    }
    if current == PR_socketcall && peek_reg(tracee, RegVersion::Original, SYSARG_1) == call {
        return peek_socketcall_args(
            tracee,
            peek_reg(tracee, RegVersion::Original, SYSARG_2),
            args,
            nb_args,
        ) == 0;
    }
    false
}

/// `is_audit_socket()`.
pub fn is_audit_socket(tracee: &Tracee) -> bool {
    let mut args = [0 as Word; 3];
    get_socket_syscall_args(tracee, PR_socket, SYS_SOCKET, &mut args, 3)
        && args[0] == libc::AF_NETLINK as Word
        && args[2] == 9 // NETLINK_AUDIT
}

/// `is_peercred_getsockopt()`.
pub fn is_peercred_getsockopt(tracee: &Tracee, mut optval: Option<&mut Word>) -> bool {
    let mut args = [0 as Word; 4];
    if !get_socket_syscall_args(tracee, PR_getsockopt, SYS_GETSOCKOPT, &mut args, 4) {
        return false;
    }
    if args[1] != SOL_SOCKET || args[2] != SO_PEERCRED {
        return false;
    }
    if let Some(slot) = optval.as_mut() {
        **slot = args[3];
    }
    true
}

/// `sendmsg_unpack_control_and_len()`.
unsafe fn unpack_control(tracee: &Tracee, msg: &[u8], control: &mut Word, controllen: &mut usize) {
    if is_32on64_mode(tracee) {
        *control = u32::from_le_bytes(msg[16..20].try_into().unwrap()) as Word;
        *controllen = u32::from_le_bytes(msg[20..24].try_into().unwrap()) as usize;
    } else {
        let pointer = u64::from_le_bytes(msg[16..24].try_into().unwrap());
        *control = pointer as Word;
        *controllen = u64::from_le_bytes(msg[24..32].try_into().unwrap()) as usize;
    }
}

unsafe fn pack_control(tracee: &Tracee, msg: &mut [u8], control: Word) {
    if is_32on64_mode(tracee) {
        msg[16..20].copy_from_slice(&(control as u32).to_le_bytes());
    } else {
        msg[16..24].copy_from_slice(&(control as u64).to_le_bytes());
    }
}

/// `handle_sendmsg_enter_end()`.
pub fn handle_sendmsg_enter_end(tracee: &mut Tracee, sysnum: Sysnum) -> c_int {
    let is_socketcall = sysnum == PR_socketcall;
    let header_size = if is_32on64_mode(tracee) { 28 } else { std::mem::size_of::<libc::msghdr>() };
    let cmsghdr_size = if is_32on64_mode(tracee) { 12 } else { std::mem::size_of::<libc::cmsghdr>() };
    let align_mask = if is_32on64_mode(tracee) { 3usize } else { std::mem::size_of::<c_long>() - 1 };

    let mut socketcall_args = [0 as Word; 3];
    let mut header = [0u8; 56];
    let mut status;
    if !is_socketcall {
        let address = peek_reg(tracee, RegVersion::Current, SYSARG_2);
        status = read_data(tracee, header.as_mut_ptr(), address, header_size as Word);
    } else {
        if peek_reg(tracee, RegVersion::Current, SYSARG_1) != SYS_SENDMSG {
            return 0;
        }
        status = peek_socketcall_args(
            tracee,
            peek_reg(tracee, RegVersion::Current, SYSARG_2),
            &mut socketcall_args,
            3,
        );
        if status < 0 {
            return status;
        }
        status = read_data(tracee, header.as_mut_ptr(), socketcall_args[1], header_size as Word);
    }
    if status < 0 {
        return status;
    }

    let (mut control, mut controllen) = (0 as Word, 0usize);
    unsafe { unpack_control(tracee, &header[..28], &mut control, &mut controllen) };

    if control != 0 && controllen != 0 {
        if controllen > MAX_CONTROLLEN {
            return 0;
        }
        let mut cmsg_buf = vec![0u8; controllen];
        let status = read_data(tracee, cmsg_buf.as_mut_ptr(), control, controllen as Word);
        if status < 0 {
            return status;
        }

        let mut position = 0usize;
        let mut did_modify = false;
        while position < controllen {
            if controllen - position < cmsghdr_size {
                return 0;
            }
            let (cmsg_len, cmsg_level, cmsg_type) = unsafe {
                if is_32on64_mode(tracee) {
                    let base = &cmsg_buf[position..];
                    (
                        u32::from_le_bytes(base[0..4].try_into().unwrap()) as u64,
                        u32::from_le_bytes(base[4..8].try_into().unwrap()) as c_int,
                        u32::from_le_bytes(base[8..12].try_into().unwrap()) as c_int,
                    )
                } else {
                    let len = u64::from_le_bytes(cmsg_buf[position..position + 8].try_into().unwrap());
                    let level = i32::from_le_bytes(cmsg_buf[position + 8..position + 12].try_into().unwrap());
                    let kind = i32::from_le_bytes(cmsg_buf[position + 12..position + 16].try_into().unwrap());
                    (len, level, kind)
                }
            };

            if !(cmsg_len >= cmsghdr_size as u64
                && cmsg_len <= (controllen - position) as u64)
            {
                return 0;
            }

            if cmsg_level == SOL_SOCKET as c_int && cmsg_type == SCM_CREDENTIALS {
                if cmsg_len != cmsghdr_size as u64 + std::mem::size_of::<Ucred>() as u64 {
                    return 0;
                }
                let base = position + cmsghdr_size;
                let uid = unsafe { libc::getuid() };
                let gid = unsafe { libc::getgid() };
                cmsg_buf[base + 4..base + 8].copy_from_slice(&uid.to_le_bytes());
                cmsg_buf[base + 8..base + 12].copy_from_slice(&gid.to_le_bytes());
                did_modify = true;
            }

            position += (cmsg_len as usize + align_mask) & !align_mask;
        }

        if did_modify {
            let new_control = alloc_mem(tracee, controllen as isize);
            if new_control == 0 {
                return -libc::ENOMEM;
            }
            let status = write_data(tracee, new_control, cmsg_buf.as_ptr(), controllen as Word);
            if status < 0 {
                return -libc::ENOMEM;
            }
            let new_header = alloc_mem(tracee, header_size as isize);
            if new_header == 0 {
                return -libc::ENOMEM;
            }
            unsafe { pack_control(tracee, &mut header, new_control) };
            let status = write_data(tracee, new_header, header.as_ptr(), header_size as Word);
            if status < 0 {
                return -libc::ENOMEM;
            }
            if !is_socketcall {
                poke_reg(tracee, SYSARG_2, new_header);
            } else {
                socketcall_args[1] = new_header;
                let status = push_socketcall_args(tracee, &socketcall_args, 3);
                if status < 0 {
                    return status;
                }
            }
        }
    }
    0
}

/// `handle_socket_exit_end()`.
pub fn handle_socket_exit_end(tracee: &mut Tracee, fake_root: bool) -> c_int {
    let result = peek_reg(tracee, RegVersion::Current, SYSARG_RESULT) as c_int;
    if result != -libc::EPERM && result != -libc::EACCES {
        return 0;
    }
    if is_audit_socket(tracee) && fake_root {
        return -libc::EPROTONOSUPPORT;
    }
    0
}

fn get_fake_id_for_pid(pid: i32) -> Option<&'static mut crate::extension::fake_id0::Config> {
    unsafe {
        let tracee = get_tracee(std::ptr::null(), pid, false);
        if tracee.is_null() {
            return None;
        }
        let extension = get_extension(&mut *tracee, Callback::FakeId0);
        if extension.is_null() {
            return None;
        }
        Some(&mut *((*extension).config as *mut crate::extension::fake_id0::Config))
    }
}

/// `handle_getsockopt_exit_end()`.
pub fn handle_getsockopt_exit_end(tracee: &mut Tracee) -> c_int {
    let mut cred_addr = 0 as Word;
    if peek_reg(tracee, RegVersion::Current, SYSARG_RESULT) == 0
        && is_peercred_getsockopt(tracee, Some(&mut cred_addr))
    {
        let mut cred: Ucred = unsafe { std::mem::zeroed() };
        let status = read_data(
            tracee,
            &mut cred as *mut Ucred as *mut u8,
            cred_addr,
            std::mem::size_of::<Ucred>() as Word,
        );
        if status < 0 {
            return 0;
        }
        let peer = get_fake_id_for_pid(cred.pid);
        let peer = match peer {
            Some(config) => Some((config.euid, config.egid)),
            None => {
                if cred.uid == unsafe { libc::getuid() } {
                    get_fake_id_for_pid(tracee.pid).map(|c| (c.euid, c.egid))
                } else {
                    None
                }
            }
        };
        if let Some((uid, gid)) = peer {
            cred.uid = uid;
            cred.gid = gid;
            let bytes = unsafe {
                std::slice::from_raw_parts(&cred as *const Ucred as *const u8, std::mem::size_of::<Ucred>())
            };
            let _ = write_data(tracee, cred_addr, bytes.as_ptr(), bytes.len() as Word);
        }
    }
    0
}
