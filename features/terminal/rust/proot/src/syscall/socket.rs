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
            let (cmsg_len, cmsg_level, cmsg_type) = {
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


// ---------------------------------------------------------------------------
// Unix domain socket address translation (the rest of `syscall/socket.c`).

use std::os::raw::{c_char, c_void};
use std::ptr;

use crate::mem::errno;
use crate::compat::PATH_MAX;
use crate::path::temp::{create_temp_name, get_temp_directory};
use crate::path::{detranslate_path, translate_path};

pub const SYS_SENDMMSG: Word = 20;
pub const UIO_MAXIOV: Word = 1024;
pub const SOCKADDR_UN_SIZE: usize = std::mem::size_of::<libc::sockaddr_un>();
const OFFSETOF_PATH: usize = 2;
const SIZEOF_PATH: usize = 108;
pub const RENAME_NOREPLACE: c_int = 1;

extern "C" {
    fn mktemp(template: *mut c_char) -> *mut c_char;
}

/// The `bind(2)` prepared by `prepare_long_bind()`.
pub struct PendingBind {
    pub temporary: Vec<u8>,
    pub final_path: Vec<u8>,
    pub address: Vec<u8>,
    pub alias: *mut SocketAlias,
    pub guest: Vec<u8>,
    pub shorter: Vec<u8>,
}

impl PendingBind {
    fn new() -> PendingBind {
        PendingBind {
            temporary: Vec::new(),
            final_path: Vec::new(),
            address: Vec::new(),
            alias: ptr::null_mut(),
            guest: Vec::new(),
            shorter: Vec::new(),
        }
    }
}

/// A symbolic link in PRoot's temporary directory to a host path too long
/// for `sun_path`.
pub struct SocketAlias {
    path: Vec<u8>,
    target: Vec<u8>,
    next: *mut SocketAlias,
}

/// The host path a socket bound under a temporary name was renamed to.
struct SocketName {
    address: Vec<u8>,
    path: Vec<u8>,
    next: *mut SocketName,
}

static mut SOCKET_ALIASES: *mut SocketAlias = ptr::null_mut();
static mut SOCKET_NAMES: *mut SocketName = ptr::null_mut();

fn cstring(bytes: &[u8]) -> Option<Vec<c_char>> {
    if bytes.contains(&0) || bytes.len() >= PATH_MAX as usize {
        return None;
    }
    let mut buffer = Vec::with_capacity(bytes.len() + 1);
    buffer.extend(bytes.iter().map(|&byte| byte as c_char));
    buffer.push(0);
    Some(buffer)
}

fn readlink_bytes(path: &[u8]) -> Option<Vec<u8>> {
    let c_path = cstring(path)?;
    let mut buffer = vec![0u8; PATH_MAX as usize];
    let length = unsafe {
        libc::readlink(
            c_path.as_ptr(),
            buffer.as_mut_ptr() as *mut c_char,
            buffer.len(),
        )
    };
    if length < 0 {
        return None;
    }
    buffer.truncate(length as usize);
    Some(buffer)
}

fn lstat_bytes(path: &[u8]) -> Result<libc::stat, i32> {
    let c_path = cstring(path).ok_or(-libc::EINVAL)?;
    let mut stat: libc::stat = unsafe { std::mem::zeroed() };
    if unsafe { libc::lstat(c_path.as_ptr(), &mut stat) } < 0 {
        return Err(-errno());
    }
    Ok(stat)
}

fn is_socket_alias_intact(alias: &SocketAlias) -> bool {
    match readlink_bytes(&alias.path) {
        Some(target) => target == alias.target,
        None => false,
    }
}

fn get_socket_alias_length() -> usize {
    get_temp_directory().len() + b"/proot-XXXXXX".len()
}

fn make_alias_path(alias: &mut SocketAlias) -> bool {
    for _ in 0..100 {
        let mut path = get_temp_directory().to_vec();
        path.extend_from_slice(b"/proot-XXXXXX");
        path.push(0);
        let result = unsafe { mktemp(path.as_mut_ptr() as *mut c_char) };
        if result.is_null() || path[0] == 0 {
            return false;
        }
        path.pop();
        let c_path = match cstring(&path) {
            Some(path) => path,
            None => return false,
        };
        let c_target = match cstring(&alias.target) {
            Some(target) => target,
            None => return false,
        };
        if unsafe { libc::symlink(c_target.as_ptr(), c_path.as_ptr()) } == 0 {
            alias.path = path;
            return true;
        }
        if errno() != libc::EEXIST {
            return false;
        }
    }
    false
}

fn get_socket_alias(target: &[u8]) -> Result<*mut SocketAlias, i32> {
    unsafe {
        let mut alias = SOCKET_ALIASES;
        while !alias.is_null() {
            if (*alias).target == target {
                if is_socket_alias_intact(&*alias) {
                    return Ok(alias);
                }
                break;
            }
            alias = (*alias).next;
        }
        let mut new_alias = Box::new(SocketAlias {
            path: Vec::new(),
            target: target.to_vec(),
            next: ptr::null_mut(),
        });
        if !make_alias_path(&mut new_alias) {
            return Err(-errno());
        }
        let pointer = Box::into_raw(new_alias);
        (*pointer).next = SOCKET_ALIASES;
        SOCKET_ALIASES = pointer;
        Ok(pointer)
    }
}

fn expand_socket_alias(path: &mut Vec<u8>) -> c_int {
    unsafe {
        let mut name = SOCKET_NAMES;
        while !name.is_null() {
            if (*name).address == *path {
                *path = (*name).path.clone();
                return 0;
            }
            name = (*name).next;
        }
        let mut alias = SOCKET_ALIASES;
        while !alias.is_null() {
            let length = (*alias).path.len();
            if path.len() >= length
                && path[..length] == (&(*alias).path)[..]
                && (path.len() == length || path[length] == b'/')
            {
                let mut expanded = (*alias).target.clone();
                expanded.extend_from_slice(&path[length..]);
                if expanded.len() >= PATH_MAX as usize {
                    return -libc::ENAMETOOLONG;
                }
                *path = expanded;
                return 0;
            }
            alias = (*alias).next;
        }
    }
    0
}

fn get_final_component(path: &[u8]) -> usize {
    let mut final_index = path.len();
    while final_index > 0 && path[final_index - 1] == b'/' {
        final_index -= 1;
    }
    while final_index > 0 && path[final_index - 1] != b'/' {
        final_index -= 1;
    }
    final_index
}

fn get_directory(path: &[u8], final_index: usize) -> Vec<u8> {
    let end = if final_index > 1 { final_index - 1 } else { 1 };
    path[..end.min(path.len())].to_vec()
}

fn shorten_socket_path(path: &mut Vec<u8>, follow_final: bool) -> c_int {
    let alias_length = get_socket_alias_length();
    let final_index = get_final_component(path);
    if final_index > 0
        && alias_length + 1 + path.len() - final_index < SIZEOF_PATH
    {
        let directory = get_directory(path, final_index);
        let alias = match get_socket_alias(&directory) {
            Ok(alias) => alias,
            Err(status) => return status,
        };
        let mut shortened = unsafe { (*alias).path.clone() };
        shortened.push(b'/');
        shortened.extend_from_slice(&path[final_index..]);
        *path = shortened;
        return 1;
    }
    if !follow_final || alias_length >= SIZEOF_PATH {
        return 0;
    }
    let alias = match get_socket_alias(path) {
        Ok(alias) => alias,
        Err(status) => return status,
    };
    *path = unsafe { (*alias).path.clone() };
    1
}

fn remove_shorter_host_path(path: &[u8]) {
    if let Ok(stat) = lstat_bytes(path) {
        if (stat.st_mode & crate::compat::S_IFMT) == crate::compat::S_IFSOCK {
            if let Some(c_path) = cstring(path) {
                if unsafe { libc::unlink(c_path.as_ptr()) } < 0 {
                    crate::note::note_global(
                        crate::note::WARNING,
                        crate::note::SYSTEM,
                        &format!("can't remove '{}'", String::from_utf8_lossy(path)),
                    );
                }
            }
        }
    }
}

fn free_pending_bind(pending: *mut PendingBind) {
    if pending.is_null() {
        return;
    }
    unsafe {
        if !(*pending).temporary.is_empty() {
            if let Ok(stat) = lstat_bytes(&(*pending).temporary) {
                if (stat.st_mode & crate::compat::S_IFMT) == crate::compat::S_IFSOCK {
                    if let Some(c_path) = cstring(&(*pending).temporary) {
                        libc::unlink(c_path.as_ptr());
                    }
                }
            }
        }
        if !(*pending).shorter.is_empty() {
            remove_shorter_host_path(&(*pending).shorter);
        }
        drop(Box::from_raw(pending));
    }
}

fn rename_noreplace(old: &[u8], new: &[u8]) -> c_int {
    let c_old = match cstring(old) {
        Some(path) => path,
        None => return -libc::ENAMETOOLONG,
    };
    let c_new = match cstring(new) {
        Some(path) => path,
        None => return -libc::ENAMETOOLONG,
    };
    #[cfg(not(target_os = "android"))]
    unsafe {
        if libc::syscall(
            libc::SYS_renameat2,
            libc::AT_FDCWD,
            c_old.as_ptr(),
            libc::AT_FDCWD,
            c_new.as_ptr(),
            RENAME_NOREPLACE,
        ) == 0
        {
            return 0;
        }
        let status = errno();
        if status != libc::ENOSYS && status != libc::EINVAL && status != libc::EPERM {
            return -status;
        }
    }
    if lstat_bytes(new).is_ok() {
        return -libc::EEXIST;
    }
    if unsafe { libc::rename(c_old.as_ptr(), c_new.as_ptr()) } < 0 {
        return -errno();
    }
    0
}

fn prepare_long_bind(tracee: &mut Tracee, path: &mut Vec<u8>) -> c_int {
    let alias_length = get_socket_alias_length();
    let final_index = get_final_component(path);

    let mut temporary = path.clone();
    while temporary.len() > 1 && temporary.last() == Some(&b'/') {
        temporary.pop();
    }
    if lstat_bytes(&temporary).is_ok() {
        return -libc::EADDRINUSE;
    }
    if temporary.len() != path.len() {
        return -libc::ENOENT;
    }

    let mut pending = Box::new(PendingBind::new());

    if final_index > 0
        && alias_length + 1 + b".proot-XXXXXX".len() < SIZEOF_PATH
    {
        let directory = get_directory(path, final_index);
        let alias = match get_socket_alias(&directory) {
            Ok(alias) => alias,
            Err(status) => {
                drop(pending);
                return status;
            }
        };
        pending.alias = alias;

        let mut name = path[..final_index].to_vec();
        name.extend_from_slice(b".proot-XXXXXX");
        name.push(0);
        let result = unsafe { mktemp(name.as_mut_ptr() as *mut c_char) };
        if result.is_null() || name[0] == 0 {
            drop(pending);
            return -libc::EEXIST;
        }
        name.pop();

        pending.temporary = name;
        pending.final_path = path.clone();
        let mut address = unsafe { (*alias).path.clone() };
        address.push(b'/');
        address.extend_from_slice(&pending.temporary[final_index..]);
        pending.address = address;
        *path = unsafe { (*alias).path.clone() };
        path.push(b'/');
        path.extend_from_slice(&pending.temporary[final_index..]);
    } else {
        let shorter = match create_temp_name(ptr::null_mut(), "proot") {
            Some(shorter) => shorter,
            None => {
                drop(pending);
                return -libc::EINVAL;
            }
        };
        let mut shorter = shorter;
        shorter.push(0);
        let result = unsafe { mktemp(shorter.as_mut_ptr() as *mut c_char) };
        if result.is_null() || shorter[0] == 0 {
            drop(pending);
            return -libc::EINVAL;
        }
        shorter.pop();
        if shorter.len() >= SIZEOF_PATH {
            drop(pending);
            return -libc::EINVAL;
        }

        let mut guest_path = path.clone();
        if detranslate_path(tracee, &mut guest_path, None) < 0 {
            drop(pending);
            return -libc::EINVAL;
        }
        pending.guest = guest_path;
        pending.temporary = shorter.clone();
        pending.shorter = shorter.clone();
        *path = shorter;
    }

    tracee.pending_bind = Box::into_raw(pending);
    0
}

/// `finish_socket_bind()`.
pub fn finish_socket_bind(tracee: &mut Tracee, result: c_int) -> c_int {
    let pending = tracee.pending_bind;
    if pending.is_null() {
        return result;
    }
    tracee.pending_bind = ptr::null_mut();
    let pending_ref = unsafe { &mut *pending };
    if result < 0 {
        free_pending_bind(pending);
        return result;
    }
    if !pending_ref.guest.is_empty() {
        let binding = crate::path::binding::insort_binding3(
            tracee,
            tracee.ctx,
            &pending_ref.shorter,
            &pending_ref.guest,
        );
        if binding.is_null() {
            free_pending_bind(pending);
            return -libc::ENOMEM;
        }
        pending_ref.shorter.clear();
        pending_ref.temporary.clear();
        free_pending_bind(pending);
        return result;
    }

    let name = Box::into_raw(Box::new(SocketName {
        address: pending_ref.address.clone(),
        path: pending_ref.final_path.clone(),
        next: ptr::null_mut(),
    }));
    let status = rename_noreplace(&pending_ref.temporary, &pending_ref.final_path);
    if status < 0 {
        unsafe {
            drop(Box::from_raw(name));
        }
        free_pending_bind(pending);
        return if status == -libc::EEXIST {
            -libc::EADDRINUSE
        } else {
            status
        };
    }
    pending_ref.temporary.clear();
    unsafe {
        (*name).next = SOCKET_NAMES;
        SOCKET_NAMES = name;
    }
    free_pending_bind(pending);
    result
}

fn read_sockaddr_un(
    tracee: &Tracee,
    sockaddr: &mut libc::sockaddr_un,
    max_size: Word,
    path: &mut Vec<u8>,
    address: Word,
    size: c_int,
) -> c_int {
    if size <= OFFSETOF_PATH as c_int || size as Word > max_size {
        return 0;
    }
    unsafe {
        ptr::write_bytes(
            sockaddr as *mut libc::sockaddr_un as *mut u8,
            0,
            std::mem::size_of::<libc::sockaddr_un>(),
        );
    }
    let status = read_data(
        tracee,
        sockaddr as *mut libc::sockaddr_un as *mut u8,
        address,
        size as Word,
    );
    if status < 0 {
        return status;
    }
    if sockaddr.sun_family as c_int != libc::AF_UNIX || sockaddr.sun_path[0] == 0 {
        return 0;
    }
    path.clear();
    path.extend(
        sockaddr
            .sun_path
            .iter()
            .take(SIZEOF_PATH)
            .map(|&byte| byte as u8),
    );
    if let Some(position) = path.iter().position(|&byte| byte == 0) {
        path.truncate(position);
    }
    1
}

fn push_sockaddr_un(
    tracee: &mut Tracee,
    sockaddr: &mut libc::sockaddr_un,
    host_path: &[u8],
    address: &mut Word,
) -> c_int {
    sockaddr.sun_path = [0; SIZEOF_PATH];
    let length = host_path.len().min(SIZEOF_PATH);
    for (index, &byte) in host_path[..length].iter().enumerate() {
        sockaddr.sun_path[index] = byte as c_char;
    }
    let new_address = alloc_mem(tracee, std::mem::size_of::<libc::sockaddr_un>() as isize);
    if new_address == 0 {
        return -libc::EFAULT;
    }
    if write_data(
        tracee,
        new_address,
        sockaddr as *const libc::sockaddr_un as *const u8,
        std::mem::size_of::<libc::sockaddr_un>() as Word,
    ) < 0
    {
        return -errno();
    }
    *address = new_address;
    1
}

/// `translate_socketcall_enter()`.
pub fn translate_socketcall_enter(
    tracee: &mut Tracee,
    address: &mut Word,
    size: c_int,
    is_bind: bool,
) -> c_int {
    let pending = tracee.pending_bind;
    if !pending.is_null() {
        tracee.pending_bind = ptr::null_mut();
        free_pending_bind(pending);
    }
    if *address == 0 {
        return 0;
    }
    let mut sockaddr: libc::sockaddr_un = unsafe { std::mem::zeroed() };
    let mut user_path = Vec::new();
    let status = read_sockaddr_un(
        tracee,
        &mut sockaddr,
        SOCKADDR_UN_SIZE as Word,
        &mut user_path,
        *address,
        size,
    );
    if status <= 0 {
        return status;
    }
    let mut host_path = match translate_path(tracee, libc::AT_FDCWD, &user_path, true) {
        Ok(path) => path,
        Err(status) => return status,
    };
    if host_path.len() == SIZEOF_PATH && is_bind {
        let _ = shorten_socket_path(&mut host_path, false);
    } else if host_path.len() > SIZEOF_PATH {
        let status = shorten_socket_path(&mut host_path, !is_bind);
        if status < 0 {
            return status;
        }
        if status == 0 && !is_bind {
            return -libc::EINVAL;
        }
    }
    if host_path.len() > SIZEOF_PATH {
        let status = prepare_long_bind(tracee, &mut host_path);
        if status < 0 {
            return status;
        }
    }
    let status = push_sockaddr_un(tracee, &mut sockaddr, &host_path, address);
    if status < 0 {
        let pending = tracee.pending_bind;
        if !pending.is_null() {
            tracee.pending_bind = ptr::null_mut();
            free_pending_bind(pending);
        }
    }
    status
}

/// `translate_send_address()`.
pub fn translate_send_address(tracee: &mut Tracee, address: &mut Word, size: c_int) -> c_int {
    if *address == 0 {
        return 0;
    }
    let mut sockaddr: libc::sockaddr_un = unsafe { std::mem::zeroed() };
    let mut user_path = Vec::new();
    let status = read_sockaddr_un(
        tracee,
        &mut sockaddr,
        SOCKADDR_UN_SIZE as Word,
        &mut user_path,
        *address,
        size,
    );
    if status <= 0 {
        return status;
    }
    let mut host_path = Vec::new();
    let mut status = 0;
    match translate_path(tracee, libc::AT_FDCWD, &user_path, true) {
        Ok(path) => host_path = path,
        Err(error) => status = error,
    }
    if status == 0 && user_path.first() == Some(&b'/') {
        let saved_errno = errno();
        if lstat_bytes(&host_path).is_err() {
            let error = errno();
            if error == libc::ENOENT || error == libc::ENOTDIR {
                status = -error;
            }
        }
        unsafe {
            *crate::compat::errno_location() = saved_errno;
        }
    }
    if (status == -libc::ENOENT || status == -libc::ENOTDIR)
        && user_path.first() == Some(&b'/')
    {
        return 0;
    }
    if status < 0 {
        return status;
    }
    if host_path.len() > SIZEOF_PATH {
        let status = shorten_socket_path(&mut host_path, true);
        if status < 0 {
            return status;
        }
        if status == 0 {
            return -libc::ENAMETOOLONG;
        }
    }
    push_sockaddr_un(tracee, &mut sockaddr, &host_path, address)
}

fn sizeof_msg(tracee: &Tracee) -> usize {
    sizeof_word(tracee) * 7
}

fn sizeof_mmsghdr(tracee: &Tracee) -> usize {
    sizeof_word(tracee) * 8
}

fn get_word(tracee: &Tracee, data: &[u8]) -> Word {
    if sizeof_word(tracee) == 4 {
        u32::from_ne_bytes([data[0], data[1], data[2], data[3]]) as Word
    } else {
        let mut bytes = [0u8; 8];
        bytes.copy_from_slice(&data[..8]);
        u64::from_ne_bytes(bytes) as Word
    }
}

fn set_word(tracee: &Tracee, data: &mut [u8], value: Word) {
    if sizeof_word(tracee) == 4 {
        data[..4].copy_from_slice(&(value as u32).to_ne_bytes());
    } else {
        data[..8].copy_from_slice(&value.to_ne_bytes());
    }
}

fn translate_msg_name(tracee: &mut Tracee, msghdr: &mut [u8]) -> c_int {
    let offsetof_namelen = sizeof_word(tracee);
    let mut name = get_word(tracee, msghdr);
    let mut namelen = i32::from_ne_bytes([
        msghdr[offsetof_namelen],
        msghdr[offsetof_namelen + 1],
        msghdr[offsetof_namelen + 2],
        msghdr[offsetof_namelen + 3],
    ]);
    let status = translate_send_address(tracee, &mut name, namelen);
    if status <= 0 {
        return status;
    }
    set_word(tracee, msghdr, name);
    namelen = SOCKADDR_UN_SIZE as i32;
    msghdr[offsetof_namelen..offsetof_namelen + 4].copy_from_slice(&namelen.to_ne_bytes());
    1
}

fn push_data(tracee: &mut Tracee, data: &[u8], address: &mut Word) -> c_int {
    *address = alloc_mem(tracee, data.len() as isize);
    if *address == 0 {
        return -libc::EFAULT;
    }
    if write_data(tracee, *address, data.as_ptr(), data.len() as Word) < 0 {
        return -errno();
    }
    0
}

/// `translate_sendmsg_enter()`.
pub fn translate_sendmsg_enter(tracee: &mut Tracee, address: &mut Word) -> c_int {
    if *address == 0 {
        return 0;
    }
    let size = sizeof_msg(tracee);
    let mut msghdr = vec![0u8; size];
    if read_data(tracee, msghdr.as_mut_ptr(), *address, size as Word) < 0 {
        return 0;
    }
    let status = translate_msg_name(tracee, &mut msghdr);
    if status <= 0 {
        return status;
    }
    let status = push_data(tracee, &msghdr, address);
    if status < 0 {
        return status;
    }
    1
}

/// `translate_sendmmsg_enter()`.
pub fn translate_sendmmsg_enter(
    tracee: &mut Tracee,
    address: &mut Word,
    vlen: &mut Word,
) -> c_int {
    if *address == 0 || *vlen == 0 {
        return 0;
    }
    let size = sizeof_mmsghdr(tracee);
    let count = (*vlen).min(UIO_MAXIOV);
    let mut vector = vec![0u8; count as usize * size];
    if read_data(
        tracee,
        vector.as_mut_ptr(),
        *address,
        (count as usize * size) as Word,
    ) < 0
    {
        return 0;
    }
    let mut translated = false;
    let mut index = 0;
    let mut status = 0;
    while index < count {
        status = translate_msg_name(tracee, &mut vector[index as usize * size..][..size]);
        if status < 0 {
            break;
        }
        if status > 0 {
            translated = true;
        }
        index += 1;
    }
    let mut count = count;
    if status < 0 {
        if index == 0 {
            return status;
        }
        count = index;
    } else if !translated {
        return 0;
    }
    *vlen = count;
    if translated {
        let status = push_data(
            tracee,
            &vector[..count as usize * size],
            address,
        );
        if status < 0 {
            return status;
        }
    }
    1
}

fn peek_uint32(tracee: &Tracee, address: Word) -> Result<u32, i32> {
    let mut bytes = [0u8; 4];
    if read_data(tracee, bytes.as_mut_ptr(), address, 4) < 0 {
        return Err(-errno());
    }
    Ok(u32::from_ne_bytes(bytes))
}

fn poke_uint32(tracee: &mut Tracee, address: Word, value: u32) -> Result<(), i32> {
    if write_data(tracee, address, value.to_ne_bytes().as_ptr(), 4) < 0 {
        return Err(-errno());
    }
    Ok(())
}

fn peek_int32(tracee: &Tracee, address: Word) -> Result<i32, i32> {
    peek_uint32(tracee, address).map(|value| value as i32)
}

fn poke_int32(tracee: &mut Tracee, address: Word, value: i32) -> Result<(), i32> {
    poke_uint32(tracee, address, value as u32)
}

/// `translate_sendmmsg_exit()`.
pub fn translate_sendmmsg_exit(
    tracee: &mut Tracee,
    address: Word,
    copy: Word,
    count: Word,
) -> c_int {
    let offsetof_len = sizeof_msg(tracee);
    let size = sizeof_mmsghdr(tracee);
    let mut index = 0;
    while index < count {
        let length = match peek_uint32(tracee, copy + index * size as Word + offsetof_len as Word) {
            Ok(length) => length,
            Err(status) => return status,
        };
        if let Err(status) = poke_uint32(tracee, address + index * size as Word + offsetof_len as Word, length) {
            return status;
        }
        index += 1;
    }
    0
}

/// `translate_socketcall_send_enter()`.
pub fn translate_socketcall_send_enter(
    tracee: &mut Tracee,
    call: Word,
    address: &mut Word,
) -> c_int {
    let word_size = sizeof_word(tracee);
    let nb_args = match call {
        SYS_SENDTO => 6,
        SYS_SENDMSG => 3,
        SYS_SENDMMSG => 4,
        _ => return 0,
    };
    let mut args = vec![0u8; 6 * word_size];
    if read_data(
        tracee,
        args.as_mut_ptr(),
        *address,
        (nb_args * word_size) as Word,
    ) < 0
    {
        return 0;
    }
    let status = match call {
        SYS_SENDTO => {
            let mut value1 = get_word(tracee, &args[4 * word_size..]);
            let size = get_word(tracee, &args[5 * word_size..]) as c_int;
            let status = translate_send_address(tracee, &mut value1, size);
            if status <= 0 {
                return status;
            }
            set_word(tracee, &mut args[4 * word_size..], value1);
            set_word(
                tracee,
                &mut args[5 * word_size..],
                SOCKADDR_UN_SIZE as Word,
            );
            1
        }
        SYS_SENDMSG => {
            let mut value1 = get_word(tracee, &args[word_size..]);
            let status = translate_sendmsg_enter(tracee, &mut value1);
            if status <= 0 {
                return status;
            }
            set_word(tracee, &mut args[word_size..], value1);
            1
        }
        SYS_SENDMMSG => {
            let mut value1 = get_word(tracee, &args[word_size..]);
            let mut value2 = get_word(tracee, &args[2 * word_size..]);
            let status = translate_sendmmsg_enter(tracee, &mut value1, &mut value2);
            if status <= 0 {
                return status;
            }
            set_word(tracee, &mut args[word_size..], value1);
            set_word(tracee, &mut args[2 * word_size..], value2);
            1
        }
        _ => 0,
    };
    if status <= 0 {
        return status;
    }
    push_data(tracee, &args[..nb_args * word_size], address)
}

/// `translate_socketcall_exit()`.
pub fn translate_socketcall_exit(
    tracee: &mut Tracee,
    sock_addr: Word,
    size_addr: Word,
    max_size: Word,
) -> c_int {
    if sock_addr == 0 {
        return 0;
    }
    let size = match peek_int32(tracee, size_addr) {
        Ok(size) => size,
        Err(status) => return status,
    };
    let max_size = max_size.min(SOCKADDR_UN_SIZE as Word);
    let mut sockaddr: libc::sockaddr_un = unsafe { std::mem::zeroed() };
    let mut path = Vec::new();
    let status = read_sockaddr_un(tracee, &mut sockaddr, max_size, &mut path, sock_addr, size);
    if status <= 0 {
        return status;
    }
    if expand_socket_alias(&mut path) < 0 {
        return 0;
    }
    if detranslate_path(tracee, &mut path, None) < 0 {
        return 0;
    }
    let mut truncated = false;
    let mut size = OFFSETOF_PATH + path.len() + 1;
    if size > max_size as usize {
        size = max_size as usize;
        truncated = true;
    }
    for index in 0..SIZEOF_PATH {
        sockaddr.sun_path[index] = if index < path.len() {
            path[index] as c_char
        } else {
            0
        };
    }
    if write_data(
        tracee,
        sock_addr,
        &sockaddr as *const libc::sockaddr_un as *const u8,
        size as Word,
    ) < 0
    {
        return -errno();
    }
    if truncated {
        size = max_size as usize + 1;
    }
    if let Err(status) = poke_int32(tracee, size_addr, size as i32) {
        return status;
    }
    0
}

fn remember_name_sizes(tracee: &mut Tracee, sizes: &[u32]) -> bool {
    unsafe {
        if !tracee.recv_name_sizes.is_null() {
            libc::free(tracee.recv_name_sizes as *mut c_void);
        }
    }
    let pointer = unsafe {
        libc::malloc(sizes.len() * std::mem::size_of::<u32>()) as *mut u32
    };
    if pointer.is_null() {
        tracee.recv_name_sizes = ptr::null_mut();
        tracee.recv_name_sizes_count = 0;
        return false;
    }
    unsafe {
        ptr::copy_nonoverlapping(sizes.as_ptr(), pointer, sizes.len());
    }
    tracee.recv_name_sizes = pointer;
    tracee.recv_name_sizes_count = sizes.len();
    true
}

fn free_name_sizes(tracee: &mut Tracee) {
    unsafe {
        if !tracee.recv_name_sizes.is_null() {
            libc::free(tracee.recv_name_sizes as *mut c_void);
        }
    }
    tracee.recv_name_sizes = ptr::null_mut();
    tracee.recv_name_sizes_count = 0;
}

fn may_be_unix_socket(tracee: &Tracee, fd: c_int) -> bool {
    let link = format!("/proc/{}/fd/{}", tracee.pid, fd);
    let link = match cstring(link.as_bytes()) {
        Some(link) => link,
        None => return true,
    };
    let name = cstring(b"system.sockprotoname").unwrap();
    let mut buffer = [0u8; 32];
    let length = unsafe {
        libc::getxattr(
            link.as_ptr(),
            name.as_ptr(),
            buffer.as_mut_ptr() as *mut c_void,
            buffer.len() - 1,
        )
    };
    if length < 0 {
        return true;
    }
    buffer[length as usize] = 0;
    crate::path::compare_paths(&buffer[..length as usize], b"UNIX") == crate::path::Comparison::PathsAreEqual
        || (&buffer[..length as usize]).starts_with(b"UNIX")
}

/// `prepare_recvfrom_exit()`.
pub fn prepare_recvfrom_exit(
    tracee: &mut Tracee,
    fd: c_int,
    address: Word,
    size_address: Word,
) -> bool {
    free_name_sizes(tracee);
    if address == 0 || size_address == 0 || !may_be_unix_socket(tracee, fd) {
        return false;
    }
    let size = match peek_uint32(tracee, size_address) {
        Ok(size) => size,
        Err(_) => return false,
    };
    remember_name_sizes(tracee, &[size])
}

/// `prepare_recvmsg_exit()`.
pub fn prepare_recvmsg_exit(tracee: &mut Tracee, fd: c_int, address: Word) -> bool {
    free_name_sizes(tracee);
    if address == 0 {
        return false;
    }
    let size = sizeof_msg(tracee);
    let mut msghdr = vec![0u8; size];
    if read_data(tracee, msghdr.as_mut_ptr(), address, size as Word) < 0 {
        return false;
    }
    if get_word(tracee, &msghdr) == 0 || !may_be_unix_socket(tracee, fd) {
        return false;
    }
    let offset = sizeof_word(tracee);
    let namelen = u32::from_ne_bytes([
        msghdr[offset],
        msghdr[offset + 1],
        msghdr[offset + 2],
        msghdr[offset + 3],
    ]);
    remember_name_sizes(tracee, &[namelen])
}

/// `prepare_recvmmsg_exit()`.
pub fn prepare_recvmmsg_exit(
    tracee: &mut Tracee,
    fd: c_int,
    address: Word,
    vlen: Word,
) -> bool {
    let size = sizeof_mmsghdr(tracee);
    free_name_sizes(tracee);
    if address == 0 || vlen == 0 {
        return false;
    }
    let count = vlen.min(UIO_MAXIOV);
    let mut vector = vec![0u8; count as usize * size];
    if read_data(
        tracee,
        vector.as_mut_ptr(),
        address,
        (count as usize * size) as Word,
    ) < 0
    {
        return false;
    }
    let offset = sizeof_word(tracee);
    let mut sizes = Vec::with_capacity(count as usize);
    let mut named = false;
    for index in 0..count as usize {
        let message = &vector[index * size..];
        if get_word(tracee, message) != 0 {
            named = true;
        }
        sizes.push(u32::from_ne_bytes([
            message[offset],
            message[offset + 1],
            message[offset + 2],
            message[offset + 3],
        ]));
    }
    if !named || !may_be_unix_socket(tracee, fd) {
        return false;
    }
    remember_name_sizes(tracee, &sizes)
}

/// `translate_recvfrom_exit()`.
pub fn translate_recvfrom_exit(
    tracee: &mut Tracee,
    address: Word,
    size_address: Word,
    result: c_int,
) {
    if tracee.recv_name_sizes.is_null() {
        return;
    }
    if result >= 0 {
        let size = unsafe { *tracee.recv_name_sizes };
        let _ = translate_socketcall_exit(tracee, address, size_address, size as Word);
    }
    free_name_sizes(tracee);
}

/// `translate_recvmsg_exit()`.
pub fn translate_recvmsg_exit(tracee: &mut Tracee, address: Word, result: c_int) {
    if tracee.recv_name_sizes.is_null() {
        return;
    }
    if result >= 0 {
        let name = crate::mem::peek_word(tracee, address);
        if name != 0 {
            let size = unsafe { *tracee.recv_name_sizes };
            let _ = translate_socketcall_exit(
                tracee,
                name,
                address + sizeof_word(tracee) as Word,
                size as Word,
            );
        }
    }
    free_name_sizes(tracee);
}

/// `translate_recvmmsg_exit()`.
pub fn translate_recvmmsg_exit(tracee: &mut Tracee, address: Word, result: c_int) {
    if tracee.recv_name_sizes.is_null() {
        return;
    }
    let size = sizeof_mmsghdr(tracee);
    let count = tracee.recv_name_sizes_count;
    let mut index = 0;
    while index < result as usize && index < count {
        let message = address + index as Word * size as Word;
        let name = crate::mem::peek_word(tracee, message);
        if name != 0 {
            let name_size = unsafe { *tracee.recv_name_sizes.add(index) };
            let _ = translate_socketcall_exit(
                tracee,
                name,
                message + sizeof_word(tracee) as Word,
                name_size as Word,
            );
        }
        index += 1;
    }
    free_name_sizes(tracee);
}
