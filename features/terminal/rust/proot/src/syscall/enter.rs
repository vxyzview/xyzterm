//! Port of `syscall/enter.c`: path/socket/auxv translation, AF_NETLINK
//! fallback, and emulated mount, umount, pivot_root, chroot and unshare.

#![allow(dead_code, non_snake_case)]

use std::os::raw::c_int;

use crate::abi::{get_abi, is_32on64_mode, Abi};
use crate::compat::{
    Word, AT_EMPTY_PATH, AT_FDCWD, PATH_MAX, PTRACE_SYSCALL,
};
use crate::execve::translate_execve_enter;
use crate::mem::{errno, read_data, read_string, write_data};
use crate::path::{
    detranslate_path, get_fd_guest_path, getcwd2, join_paths, forget_fd_path,
    forget_closed_fd_paths, translate_path, translate_path_guest, Type,
};
use crate::ptrace::translate_ptrace_enter;
use crate::reg::{peek_reg, poke_reg, RegVersion, Reg, SYSARG_1, SYSARG_2, SYSARG_3, SYSARG_4, SYSARG_5, SYSARG_6, SYSARG_RESULT};
use crate::syscall::heap::translate_brk_enter;
use crate::syscall::syscall::{get_sysarg_path, set_sysarg_path};
use crate::sysnum::*;
use crate::talloc;
use crate::tracee::Tracee;
use crate::wait::translate_wait_enter;
use crate::syscall::socket::{
    get_socket_syscall_args, translate_socketcall_enter, translate_send_address,
    translate_sendmsg_enter, translate_sendmmsg_enter,
};
use crate::syscall::netlink;

const CLONE_NEWNS: Word = 0x0002_0000;
const CLONE_NEWUTS: Word = 0x0400_0000;
const CLONE_NEWIPC: Word = 0x0800_0000;
const CLONE_NEWUSER: Word = 0x1000_0000;
const CLONE_NEWPID: Word = 0x2000_0000;
const CLONE_NEWNET: Word = 0x4000_0000;
const CLONE_NEWCGROUP: Word = 0x0200_0000;
const CLONE_NEWTIME: Word = 0x0000_0080;
const CLONE_NS_MASK: Word = CLONE_NEWNS
    | CLONE_NEWUTS
    | CLONE_NEWIPC
    | CLONE_NEWUSER
    | CLONE_NEWPID
    | CLONE_NEWNET
    | CLONE_NEWCGROUP
    | CLONE_NEWTIME;

const O_NOFOLLOW: Word = 0o400000;
const O_CREAT: Word = 0o100;
const O_EXCL: Word = 0o200;

/// Classic termios ioctls (the only ones Android's SELinux policy allows on a pty).
const TCGETS: u32 = 0x5401;
const TCSETS: u32 = 0x5402;
const TCSETSW: u32 = 0x5403;
const TCSETSF: u32 = 0x5404;
/// `termios2` variants used by glibc >= 2.42 (_IOR/_IOW('T', 0x2A..0x2D, struct termios2), 44 bytes).
const TCGETS2: u32 = 0x802c542a;
const TCSETS2: u32 = 0x402c542b;
const TCSETSW2: u32 = 0x402c542c;
const TCSETSF2: u32 = 0x402c542d;

fn force_sysexit(tracee: &mut Tracee) {
    tracee.sysexit_pending = true;
    tracee.restart_how = PTRACE_SYSCALL as i32;
}

/// `translate_path2()`.
fn translate_path2(
    tracee: &mut Tracee,
    dir_fd: c_int,
    path: &[u8],
    reg: Reg,
    access: Type,
) -> c_int {
    if path.is_empty() {
        return 0;
    }
    match translate_path(tracee, dir_fd, path, access != Type::Symlink) {
        Ok(new_path) => set_sysarg_path(tracee, &new_path, reg),
        Err(e) => -e,
    }
}

/// `translate_path2_parent()`.
fn translate_path2_parent(tracee: &mut Tracee, dir_fd: c_int, path: &[u8], reg: Reg) -> c_int {
    if path.is_empty() {
        return 0;
    }
    if *path.last().unwrap() == b'/' {
        return translate_path2(tracee, dir_fd, path, reg, Type::Symlink);
    }
    let (parent, leaf): (&[u8], &[u8]) = match path.iter().rposition(|&c| c == b'/') {
        None => (&b"."[..], path),
        Some(0) => (&b"/"[..], &path[1..]),
        Some(i) => (&path[..i], &path[i + 1..]),
    };
    if leaf.is_empty() || leaf == b"." || leaf == b".." {
        return translate_path2(tracee, dir_fd, path, reg, Type::Symlink);
    }
    let translated_parent = match translate_path(tracee, dir_fd, parent, true) {
        Ok(p) => p,
        Err(e) => return -e,
    };
    let translated_path = match join_paths(&[&translated_parent, leaf]) {
        Ok(p) => p,
        Err(e) => return e,
    };
    set_sysarg_path(tracee, &translated_path, reg)
}

/// `empty_path_at_cwd()`.
fn empty_path_at_cwd(tracee: &Tracee, dir_fd: c_int, path: &mut Vec<u8>, reg: Reg, flags: Word) {
    if path.is_empty()
        && dir_fd == AT_FDCWD
        && (flags & AT_EMPTY_PATH as Word) != 0
        && peek_reg(tracee, RegVersion::Current, reg) != 0
    {
        path.push(b'.');
    }
}

/// `translate_sysarg()`.
fn translate_sysarg(tracee: &mut Tracee, reg: Reg, access: Type) -> c_int {
    let mut path = Vec::new();
    let status = get_sysarg_path(tracee, &mut path, reg);
    if status < 0 {
        return status;
    }
    translate_path2(tracee, AT_FDCWD, &path, reg, access)
}

/// `translate_unlinked_path()`.
fn translate_unlinked_path(
    tracee: &mut Tracee,
    dir_fd: c_int,
    reg: Reg,
    keep: bool,
) -> c_int {
    let mut user_path = Vec::new();
    let status = get_sysarg_path(tracee, &mut user_path, reg);
    if status < 0 {
        return status;
    }
    if !keep {
        return translate_path2(tracee, dir_fd, &user_path, reg, Type::Symlink);
    }
    match translate_path_guest(tracee, dir_fd, &user_path, false) {
        Ok((host, _guest)) => set_sysarg_path(tracee, &host, reg),
        Err(e) => -e,
    }
}

/// `open_derefs_final()`.
fn open_derefs_final(flags: Word) -> bool {
    (flags & O_NOFOLLOW) == 0 && ((flags & O_EXCL) == 0 || (flags & O_CREAT) == 0)
}

/// `deref_fd_link()`.
fn deref_fd_link(tracee: &mut Tracee, guest_path: &mut Vec<u8>) -> c_int {
    let text = match std::str::from_utf8(guest_path) {
        Ok(t) => t,
        Err(_) => return 0,
    };
    let mut parts = text.strip_prefix("/proc/").map(|p| p.splitn(4, '/'));
    let it = &mut parts;
    let (fd_pid, fd_number);
    if let Some(it) = it {
        let pid = it.next().unwrap_or("");
        let fd = it.next().unwrap_or("");
        let num = it.next().unwrap_or("");
        if fd != "fd" || it.next().is_some() {
            return 0;
        }
        fd_pid = match pid.parse::<i32>() { Ok(v) => v, Err(_) => return 0 };
        fd_number = match num.parse::<i32>() { Ok(v) => v, Err(_) => return 0 };
    } else {
        return 0;
    }
    let _ = (fd_pid, fd_number);

    let mut link = guest_path.clone();
    if crate::path::binding::substitute_binding(tracee, crate::path::Side::Guest, &mut link) < 0 {
        return -errno();
    }
    let mut referee = vec![0u8; PATH_MAX];
    let c_link = crate::path::cstring(&link);
    let len = unsafe {
        libc::readlink(
            c_link.as_ptr(),
            referee.as_mut_ptr() as *mut libc::c_char,
            PATH_MAX - 1,
        )
    };
    if len < 0 {
        return -errno();
    }
    referee.truncate(len as usize);
    if referee.first() != Some(&b'/') {
        return -libc::ENOTDIR;
    }
    let status = detranslate_path(tracee, &mut referee, Some(&link));
    if status < 0 {
        return status;
    }
    *guest_path = referee;
    1
}

/// `translate_open_path()`.
fn translate_open_path(
    tracee: &mut Tracee,
    dir_fd: c_int,
    path: &[u8],
    reg: Reg,
    flags: Word,
    remember: bool,
) -> c_int {
    if !tracee.opened_guest_path.is_null() {
        talloc::talloc_free(tracee.opened_guest_path as talloc::Ctx);
        tracee.opened_guest_path = std::ptr::null_mut();
    }
    if !remember {
        return translate_path2(
            tracee,
            dir_fd,
            path,
            reg,
            if open_derefs_final(flags) { Type::Regular } else { Type::Symlink },
        );
    }
    if path.is_empty() {
        return 0;
    }
    let (host, mut guest) = match translate_path_guest(tracee, dir_fd, path, open_derefs_final(flags)) {
        Ok(v) => v,
        Err(e) => return -e,
    };
    let status = set_sysarg_path(tracee, &host, reg);
    if status < 0 {
        return status;
    }
    if guest.is_empty() {
        return 0;
    }
    if deref_fd_link(tracee, &mut guest) < 0 {
        return 0;
    }
    let c = match crate::execve::to_cstring(&guest) {
        Some(c) => c,
        None => return 0,
    };
    let ptr = talloc::talloc_strdup(tracee as *mut Tracee as talloc::Ctx, c.as_ptr());
    if ptr.is_null() {
        return 0;
    }
    tracee.opened_guest_path = ptr;
    force_sysexit(tracee);
    0
}

/// `translate_syscall_enter()`.
pub fn translate_syscall_enter(tracee: &mut Tracee) -> c_int {
    let status = crate::extension::notify_extensions(tracee, crate::extension::Event::SyscallEnterStart);
    if status < 0 {
        return status;
    }
    if status > 0 {
        return 0;
    }

    let mut status = translate_syscall_enter_inner(tracee);
    let status2 = crate::extension::notify_extensions(tracee, crate::extension::Event::SyscallEnterEnd(status));
    if status2 < 0 {
        status = status2;
    }
    status
}

fn translate_syscall_enter_inner(tracee: &mut Tracee) -> c_int {
    let sysnum = get_sysnum(tracee, RegVersion::Original);

    if matches!(sysnum, PR_open | PR_openat | PR_openat2) {
        forget_closed_fd_paths(tracee.pid);
    }

    match sysnum {
        PR_execve => return translate_execve_enter(tracee),
        PR_execveat => {
            let dirfd = peek_reg(tracee, RegVersion::Original, SYSARG_1) as c_int;
            if dirfd == AT_FDCWD {
                set_sysnum(tracee, PR_execve);
                return translate_execve_enter(tracee);
            }
        }
        PR_ptrace => return translate_ptrace_enter(tracee),
        PR_wait4 | PR_waitpid => return translate_wait_enter(tracee),
        PR_brk => translate_brk_enter(tracee),
        PR_getcwd => set_sysnum(tracee, PR_void),
        _ => {}
    }

    let sysnum = get_sysnum(tracee, RegVersion::Current);

    match sysnum {
        PR_chdir => {
            // The kernel validates and performs a real chdir() on the
            // translated host directory (ENOENT, ENOTDIR, EACCES come for
            // free); PRoot commits the new guest cwd at the exit stage, but
            // only if the kernel accepted it.
            if !tracee.fs.is_null() {
                unsafe { (*tracee.fs).pending_cwd.clear() };
            }
            let mut path = Vec::new();
            let status = get_sysarg_path(tracee, &mut path, SYSARG_1);
            if status < 0 {
                return status;
            }
            let (host, guest) = match translate_path_guest(tracee, AT_FDCWD, &path, true) {
                Ok(v) => v,
                Err(e) => return -e,
            };
            let status = set_sysarg_path(tracee, &host, SYSARG_1);
            if status < 0 {
                return status;
            }
            if !tracee.fs.is_null() {
                unsafe { (*tracee.fs).pending_cwd = guest };
            }
        }
        PR_fchdir => {
            if !tracee.fs.is_null() {
                unsafe { (*tracee.fs).pending_cwd.clear() };
            }
            let fd = peek_reg(tracee, RegVersion::Original, SYSARG_1) as c_int;
            let mut guest = Vec::new();
            let status = get_fd_guest_path(tracee, fd, &mut guest);
            if status < 0 {
                return status;
            }
            if !tracee.fs.is_null() {
                unsafe { (*tracee.fs).pending_cwd = guest };
            }
        }
        PR_open => {
            let mut path = Vec::new();
            let flags = peek_reg(tracee, RegVersion::Original, SYSARG_2);
            let status = get_sysarg_path(tracee, &mut path, SYSARG_1);
            if status < 0 {
                return status;
            }
            let _ = netlink::maybe_redirect_userns_file(tracee, SYSARG_1, flags);
            let status = translate_open_path(tracee, AT_FDCWD, &path, SYSARG_1, flags, true);
            if status < 0 {
                return status;
            }
        }
        PR_openat => {
            let mut path = Vec::new();
            let dirfd = peek_reg(tracee, RegVersion::Original, SYSARG_1) as c_int;
            let flags = peek_reg(tracee, RegVersion::Original, SYSARG_3);
            let status = get_sysarg_path(tracee, &mut path, SYSARG_2);
            if status < 0 {
                return status;
            }
            empty_path_at_cwd(tracee, dirfd, &mut path, SYSARG_2, flags);
            let status = translate_open_path(tracee, dirfd, &path, SYSARG_2, flags, true);
            if status < 0 {
                return status;
            }
        }
        PR_openat2 => {
            let dirfd = peek_reg(tracee, RegVersion::Current, SYSARG_1) as c_int;
            let address = peek_reg(tracee, RegVersion::Current, SYSARG_3);
            let mut how = [0u8; 24];
            let status = read_data(tracee, how.as_mut_ptr(), address, 24);
            if status < 0 {
                return status;
            }
            let flags = u64::from_ne_bytes(how[0..8].try_into().unwrap()) as Word;
            let mode = u64::from_ne_bytes(how[8..16].try_into().unwrap()) as Word;
            let resolve = u64::from_ne_bytes(how[16..24].try_into().unwrap()) as Word;
            let mut path = Vec::new();
            let status = get_sysarg_path(tracee, &mut path, SYSARG_2);
            if status < 0 {
                return status;
            }
            let status = resolve_openat2_in_root(tracee, flags, resolve);
            if status < 0 {
                return status;
            }
            poke_reg(tracee, SYSARG_3, flags);
            poke_reg(tracee, SYSARG_4, mode);
            set_sysnum(tracee, PR_openat);
            let status = translate_open_path(tracee, dirfd, &path, SYSARG_2, flags, true);
            if status < 0 {
                return status;
            }
        }
        PR_close => {
            let fd = peek_reg(tracee, RegVersion::Original, SYSARG_1) as c_int;
            forget_fd_path(tracee.pid, fd);
            crate::netlink_fds::forget_netlink_fd(tracee, fd);
            if fd == tracee.auxv_fd {
                tracee.auxv_fd = -1;
            }
        }
        PR_clone3 => {
            // Report clone3() as unimplemented. glibc (pthread_create(), fork())
            // then transparently falls back to clone(), whose stack and flags
            // live in registers and are tracked reliably. Threads created
            // through clone3 left the new thread stopped forever: curl's
            // resolver thread and `xz -T4` hung and ignored SIGTERM. This is
            // what Termux's PRoot and container runtimes do for the same reason.
            return -libc::ENOSYS;
        }
        PR_clone | PR_fork | PR_vfork => {
            let flags: Word = if sysnum == PR_clone {
                peek_reg(tracee, RegVersion::Original, SYSARG_1)
            } else if sysnum == PR_clone3 {
                let addr = peek_reg(tracee, RegVersion::Original, SYSARG_1);
                let mut args = [0u8; 8];
                if read_data(tracee, args.as_mut_ptr(), addr, 8) < 0 {
                    0
                } else {
                    u64::from_ne_bytes(args) as Word
                }
            } else {
                0
            };
            let ns = flags & CLONE_NS_MASK;
            if ns != 0 {
                let cleared = flags & !CLONE_NS_MASK;
                if sysnum == PR_clone {
                    poke_reg(tracee, SYSARG_1, cleared);
                } else if sysnum == PR_clone3 {
                    let addr = peek_reg(tracee, RegVersion::Original, SYSARG_1);
                    write_data(tracee, addr, cleared.to_ne_bytes().as_ptr(), 8);
                }
                if ns & CLONE_NEWNS != 0 {
                    tracee.clone_stripped_newns = true;
                }
                if ns & CLONE_NEWNET != 0 {
                    tracee.clone_stripped_newnet = true;
                }
            }
            force_sysexit(tracee);
        }
        PR_chroot => {
            let _ = set_sysarg_path(tracee, b"/", SYSARG_1);
            force_sysexit(tracee);
        }
        PR_unshare => {
            let status = apply_emulated_unshare(tracee);
            if status < 0 {
                return status;
            }
            poke_reg(tracee, SYSARG_RESULT, 0);
            set_sysnum(tracee, PR_void);
        }
        PR_setns => {
            poke_reg(tracee, SYSARG_RESULT, 0);
            set_sysnum(tracee, PR_void);
        }
        PR_umount | PR_umount2 => {
            apply_emulated_umount(tracee);
            poke_reg(tracee, SYSARG_RESULT, 0);
            set_sysnum(tracee, PR_void);
        }
        PR_mount => {
            apply_emulated_mount(tracee);
            poke_reg(tracee, SYSARG_RESULT, 0);
            set_sysnum(tracee, PR_void);
        }
        PR_pivot_root => {
            apply_emulated_pivot_root(tracee);
            poke_reg(tracee, SYSARG_RESULT, 0);
            set_sysnum(tracee, PR_void);
        }
        PR_fsopen | PR_fsconfig | PR_fsmount | PR_fspick | PR_move_mount | PR_mount_setattr | PR_open_tree_attr => {
            return -libc::ENOSYS;
        }
        PR_open_tree => {
            if peek_reg(tracee, RegVersion::Current, SYSARG_3) & 0x800 != 0 {
                return -libc::ENOSYS;
            }
            translate_sysarg(tracee, SYSARG_2, Type::Symlink);
        }
        PR_memfd_create => {
            let mut name = [0u8; 20];
            let status = read_string(tracee, name.as_mut_ptr(), peek_reg(tracee, RegVersion::Current, SYSARG_1), 19);
            if status >= 0 {
                let name = &name[..status as usize];
                if name.starts_with(b"JITCode:") || name == b"opcache_lock" || name.starts_with(b"lib/apk/exec/") {
                    return -libc::EACCES;
                }
            }
        }
        PR_prctl => {
            let option = peek_reg(tracee, RegVersion::Current, SYSARG_1) as c_int;
            if option == libc::PR_SET_DUMPABLE {
                poke_reg(tracee, SYSARG_RESULT, 0);
                set_sysnum(tracee, PR_void);
            } else if option == crate::compat::PR_SET_SECCOMP
                && peek_reg(tracee, RegVersion::Current, SYSARG_2) == 2
                && !crate::event::seccomp_ptrace_event_is_supported()
            {
                poke_reg(tracee, SYSARG_RESULT, (-libc::EPERM) as Word);
                set_sysnum(tracee, PR_void);
            } else if option == crate::compat::PR_GET_NO_NEW_PRIVS {
                poke_reg(tracee, SYSARG_RESULT, if tracee.no_new_privs { 1 } else { 0 });
                set_sysnum(tracee, PR_void);
            } else if option == crate::compat::PR_SET_NO_NEW_PRIVS
                || option == crate::compat::PR_GET_AUXV
            {
                tracee.sysexit_pending = true;
                tracee.restart_how = crate::compat::PTRACE_SYSCALL as i32;
            }
        }
        PR_socket => {
            let domain = peek_reg(tracee, RegVersion::Original, SYSARG_1) as c_int;
            let mut socket_type = peek_reg(tracee, RegVersion::Original, SYSARG_2) as c_int;
            let protocol = peek_reg(tracee, RegVersion::Original, SYSARG_3) as c_int;
            if protocol == 9 && domain == libc::AF_NETLINK {
                return -libc::EPROTONOSUPPORT;
            }
            if netlink::substitute_netlink_socket(tracee, domain, &mut socket_type, protocol) {
                poke_reg(tracee, SYSARG_1, libc::AF_UNIX as Word);
                poke_reg(tracee, SYSARG_2, socket_type as Word);
                poke_reg(tracee, SYSARG_3, 0);
                force_sysexit(tracee);
            }
        }
        PR_bind => {
            let fd = peek_reg(tracee, RegVersion::Original, SYSARG_1) as c_int;
            let mut netlink_handled = false;
            if let Some(socket) = crate::netlink_fds::get_netlink_socket(tracee, fd) {
                if unsafe { (*socket).fake } {
                    let status = netlink::connect_fake_netlink_socket(tracee, socket, fd, false);
                    if status < 0 {
                        return status;
                    }
                    netlink_handled = true;
                }
            }
            if !netlink_handled {
                let mut address = peek_reg(tracee, RegVersion::Original, SYSARG_2);
                let size = peek_reg(tracee, RegVersion::Original, SYSARG_3) as c_int;
                let status = translate_socketcall_enter(tracee, &mut address, size, true);
                if status < 0 {
                    return status;
                }
                if status > 0 {
                    poke_reg(tracee, SYSARG_2, address);
                    poke_reg(tracee, SYSARG_3, std::mem::size_of::<libc::sockaddr_un>() as Word);
                }
            }
        }
        PR_connect => {
            let mut address = peek_reg(tracee, RegVersion::Original, SYSARG_2);
            let size = peek_reg(tracee, RegVersion::Original, SYSARG_3) as c_int;
            let status = translate_socketcall_enter(tracee, &mut address, size, false);
            if status < 0 {
                return status;
            }
            if status > 0 {
                poke_reg(tracee, SYSARG_2, address);
                poke_reg(tracee, SYSARG_3, std::mem::size_of::<libc::sockaddr_un>() as Word);
            }
            let fd = peek_reg(tracee, RegVersion::Original, SYSARG_1) as c_int;
            if let Some(socket) = crate::netlink_fds::get_netlink_socket(tracee, fd) {
                if unsafe { (*socket).fake } {
                    let status = netlink::connect_fake_netlink_socket(tracee, socket, fd, false);
                    if status < 0 {
                        return status;
                    }
                }
            }
        }
        PR_sendto => {
            let fd = peek_reg(tracee, RegVersion::Current, SYSARG_1) as c_int;
            if let Some(socket) = crate::netlink_fds::get_netlink_socket(tracee, fd) {
                if unsafe { (*socket).fake } {
                    let length = peek_reg(tracee, RegVersion::Current, SYSARG_3);
                    if netlink::fake_netlink_sendto(
                        tracee,
                        fd,
                        peek_reg(tracee, RegVersion::Current, SYSARG_2),
                        length,
                    ) {
                        poke_reg(tracee, SYSARG_RESULT, length);
                        set_sysnum(tracee, PR_void);
                        return 0;
                    }
                }
            }
            let mut address = peek_reg(tracee, RegVersion::Current, SYSARG_5);
            let size = peek_reg(tracee, RegVersion::Current, SYSARG_6) as c_int;
            if address != 0 {
                let status = translate_send_address(tracee, &mut address, size);
                if status < 0 {
                    return status;
                }
                if status > 0 {
                    poke_reg(tracee, SYSARG_5, address);
                    poke_reg(tracee, SYSARG_6, std::mem::size_of::<libc::sockaddr_un>() as Word);
                }
            }
        }
        PR_sendmsg => {
            let fd = peek_reg(tracee, RegVersion::Current, SYSARG_1) as c_int;
            if let Some(socket) = crate::netlink_fds::get_netlink_socket(tracee, fd) {
                if unsafe { (*socket).fake } {
                    let length = netlink::emulate_fake_netlink_sendmsg(
                        tracee,
                        socket,
                        peek_reg(tracee, RegVersion::Current, SYSARG_2),
                    );
                    if length > 0 {
                        poke_reg(tracee, SYSARG_RESULT, length as Word);
                        set_sysnum(tracee, PR_void);
                        return 0;
                    }
                }
            }
            let mut address = peek_reg(tracee, RegVersion::Current, SYSARG_2);
            let status = translate_sendmsg_enter(tracee, &mut address);
            if status < 0 {
                return status;
            }
            if status > 0 {
                poke_reg(tracee, SYSARG_2, address);
            }
        }
        PR_sendmmsg => {
            let mut address = peek_reg(tracee, RegVersion::Current, SYSARG_2);
            let mut length = peek_reg(tracee, RegVersion::Current, SYSARG_3);
            let status = translate_sendmmsg_enter(tracee, &mut address, &mut length);
            if status < 0 {
                return status;
            }
            if status > 0 {
                poke_reg(tracee, SYSARG_2, address);
                poke_reg(tracee, SYSARG_3, length);
            }
        }
        PR_accept | PR_accept4 | PR_getsockname | PR_getpeername => {
            if sysnum == PR_accept || sysnum == PR_accept4 {
                let size_reg = if sysnum == PR_accept { SYSARG_3 } else { SYSARG_4 };
                let address = peek_reg(tracee, RegVersion::Original, if sysnum == PR_accept { SYSARG_2 } else { SYSARG_3 });
                let size = peek_reg(tracee, RegVersion::Original, size_reg);
                if address != 0 && size != 0 {
                    let mut value = [0u8; 4];
                    let status = read_data(tracee, value.as_mut_ptr(), size, 4);
                    if status >= 0 {
                        poke_reg(tracee, if sysnum == PR_accept { SYSARG_4 } else { SYSARG_6 }, u32::from_ne_bytes(value) as Word);
                    }
                }
            } else if sysnum == PR_getsockname || sysnum == PR_getpeername {
                let address = peek_reg(tracee, RegVersion::Original, SYSARG_2);
                let size = peek_reg(tracee, RegVersion::Original, SYSARG_3);
                if address != 0 && size != 0 {
                    let mut value = [0u8; 4];
                    let status = read_data(tracee, value.as_mut_ptr(), size, 4);
                    if status >= 0 {
                        poke_reg(tracee, SYSARG_4, u32::from_ne_bytes(value) as Word);
                    }
                }
            }
        }
        PR_recvfrom => {
            let fd = peek_reg(tracee, RegVersion::Current, SYSARG_1) as c_int;
            let mut result = 0 as c_int;
            if let Some(socket) = crate::netlink_fds::get_netlink_socket(tracee, fd) {
                if unsafe { (*socket).fake }
                    && netlink::emulate_fake_netlink_recvfrom(
                        tracee,
                        socket,
                        peek_reg(tracee, RegVersion::Current, SYSARG_2),
                        peek_reg(tracee, RegVersion::Current, SYSARG_3),
                        peek_reg(tracee, RegVersion::Current, SYSARG_4),
                        peek_reg(tracee, RegVersion::Current, SYSARG_5),
                        peek_reg(tracee, RegVersion::Current, SYSARG_6),
                        &mut result,
                    )
                {
                    poke_reg(tracee, SYSARG_RESULT, result as Word);
                    set_sysnum(tracee, PR_void);
                    return 0;
                }
                netlink::note_netns_netlink_reply(tracee, socket);
            }
            if crate::syscall::socket::prepare_recvfrom_exit(
                tracee,
                fd,
                peek_reg(tracee, RegVersion::Current, SYSARG_5),
                peek_reg(tracee, RegVersion::Current, SYSARG_6),
            ) {
                force_sysexit(tracee);
            }
        }
        PR_recvmsg => {
            let fd = peek_reg(tracee, RegVersion::Current, SYSARG_1) as c_int;
            let mut result = 0 as c_int;
            if let Some(socket) = crate::netlink_fds::get_netlink_socket(tracee, fd) {
                if unsafe { (*socket).fake }
                    && netlink::emulate_fake_netlink_recvmsg(
                        tracee,
                        socket,
                        peek_reg(tracee, RegVersion::Current, SYSARG_2),
                        peek_reg(tracee, RegVersion::Current, SYSARG_3),
                        &mut result,
                    )
                {
                    poke_reg(tracee, SYSARG_RESULT, result as Word);
                    set_sysnum(tracee, PR_void);
                    return 0;
                }
                netlink::note_netns_netlink_reply(tracee, socket);
            }
            if crate::syscall::socket::prepare_recvmsg_exit(
                tracee,
                fd,
                peek_reg(tracee, RegVersion::Current, SYSARG_2),
            ) {
                force_sysexit(tracee);
            }
        }
        PR_recvmmsg => {
            if crate::syscall::socket::prepare_recvmmsg_exit(
                tracee,
                peek_reg(tracee, RegVersion::Current, SYSARG_1) as c_int,
                peek_reg(tracee, RegVersion::Current, SYSARG_2),
                peek_reg(tracee, RegVersion::Current, SYSARG_3),
            ) {
                force_sysexit(tracee);
            }
        }
        PR_socketcall => {
            let call = peek_reg(tracee, RegVersion::Original, SYSARG_1) as c_int;
            let address = peek_reg(tracee, RegVersion::Original, SYSARG_2);
            if address != 0 {
                let mut args = [0 as Word; 6];
                let nb = match call {
                    1 | 3 | 9 | 10 | 12 => 3,
                    2 => 3,
                    11 | 4 | 5 | 6 | 7 | 8 | 13 | 14 | 15 | 16 | 17 | 18 => 6,
                    _ => 0,
                };
                if nb > 0 && get_socket_syscall_args(tracee, sysnum, address, &mut args, nb) {
                    match call {
                        2 => {
                            let mut addr = args[1];
                            let status = translate_socketcall_enter(tracee, &mut addr, args[2] as c_int, true);
                            if status < 0 { return status; }
                            if status > 0 {
                                args[1] = addr;
                                args[2] = std::mem::size_of::<libc::sockaddr_un>() as Word;
                            }
                        }
                        3 => {
                            let mut addr = args[1];
                            let status = translate_socketcall_enter(tracee, &mut addr, args[2] as c_int, false);
                            if status < 0 { return status; }
                            if status > 0 {
                                args[1] = addr;
                                args[2] = std::mem::size_of::<libc::sockaddr_un>() as Word;
                            }
                            if let Some(socket) = crate::netlink_fds::get_netlink_socket(tracee, args[0] as c_int) {
                                if unsafe { (*socket).fake } {
                                    let status = netlink::connect_fake_netlink_socket(tracee, socket, args[0] as c_int, true);
                                    if status < 0 { return status; }
                                }
                            }
                        }
                        11 => {
                            if args[4] != 0 {
                                let mut addr = args[4];
                                let status = translate_send_address(tracee, &mut addr, args[5] as c_int);
                                if status < 0 { return status; }
                                if status > 0 {
                                    args[4] = addr;
                                    args[5] = std::mem::size_of::<libc::sockaddr_un>() as Word;
                                }
                            }
                        }
                        16 => { let mut addr = args[1]; let status = translate_sendmsg_enter(tracee, &mut addr); if status < 0 { return status; } if status > 0 { args[1] = addr; } }
                        17 => { let mut addr = args[1]; let mut len = args[2]; let status = translate_sendmmsg_enter(tracee, &mut addr, &mut len); if status < 0 { return status; } if status > 0 { args[1] = addr; args[2] = len; } }
                        18 => {
                            if args[3] != 0 {
                                let mut value = [0u8; 4];
                                if read_data(tracee, value.as_mut_ptr(), args[3], 4) >= 0 {
                                    let saved = u32::from_ne_bytes(value);
                                    poke_reg(tracee, SYSARG_6, saved as Word);
                                }
                            }
                        }
                        4 | 5 | 6 | 7 | 9 | 10 | 13 | 14 | 15 => {}
                        _ => {}
                    }

                    if nb > 0 {
                        let _ = crate::syscall::socket::push_socketcall_args(tracee, &args, nb);
                    }
                }
            }
        }
        PR_setrlimit | PR_prlimit64 => {
            if peek_reg(tracee, RegVersion::Original, SYSARG_1) == libc::RLIMIT_STACK as Word {
                force_sysexit(tracee);
            }
        }
        PR_uname => {
            if is_32on64_mode(tracee) && get_abi(tracee) == Abi::Abi2 {
                force_sysexit(tracee);
            }
        }
        PR_ioctl => {
            // glibc >= 2.42 implements tcgetattr()/tcsetattr() - and therefore
            // isatty(), readline's raw mode and bash job control - with the
            // TCGETS2 / TCSETS{,W,F}2 ioctls. Android's SELinux policy only
            // lets an app use the classic TCGETS / TCSETS{,W,F} family on its
            // pty, so the kernel answers EACCES ("avc: denied { ioctl } ...
            // ioctlcmd=0x542a"). The guest then believes it has no terminal:
            // `ls` stops colouring and columnising, TAB completion and line
            // editing never start. `struct termios2` is `struct termios` plus
            // c_ispeed/c_ospeed, so the classic requests are a drop-in
            // replacement; the exit stage appends the two speed fields.
            let cmd = peek_reg(tracee, RegVersion::Original, SYSARG_2) as u32;
            if netlink::maybe_fake_siocgifindex(tracee, cmd as std::os::raw::c_ulong, peek_reg(tracee, RegVersion::Original, SYSARG_3)) {
                poke_reg(tracee, SYSARG_RESULT, 0);
                crate::sysnum::set_sysnum(tracee, PR_void);
            } else {
                match cmd {
                    TCGETS2 => {
                        poke_reg(tracee, SYSARG_2, TCGETS as Word);
                        force_sysexit(tracee);
                    }
                    TCSETS2 => poke_reg(tracee, SYSARG_2, TCSETS as Word),
                    TCSETSW2 => poke_reg(tracee, SYSARG_2, TCSETSW as Word),
                    TCSETSF2 => poke_reg(tracee, SYSARG_2, TCSETSF as Word),
                    0x80049409 => force_sysexit(tracee),
                    _ => {}
                }
            }
        }
        _ => {}
    }

    // Absolute-path syscalls.
    let status = match get_sysnum(tracee, RegVersion::Current) {
        PR_access | PR_chmod | PR_chown | PR_chown32 | PR_lchown | PR_lchown32
        | PR_mknod | PR_rmdir | PR_truncate | PR_utime | PR_utimes | PR_stat
        | PR_lstat | PR_stat64 | PR_lstat64 | PR_truncate64 | PR_acct | PR_getxattr
        | PR_listxattr | PR_removexattr | PR_setxattr | PR_statfs | PR_statfs64
        | PR_creat | PR_oldstat | PR_swapoff | PR_swapon | PR_uselib =>
            translate_sysarg(tracee, SYSARG_1, Type::Regular),
        PR_lsetxattr | PR_lgetxattr | PR_llistxattr | PR_lremovexattr | PR_oldlstat =>
            translate_sysarg(tracee, SYSARG_1, Type::Symlink),
        PR_mkdir => translate_sysarg(tracee, SYSARG_1, Type::Symlink),
        PR_symlink => translate_sysarg(tracee, SYSARG_2, Type::Symlink),
        PR_readlink | PR_unlink => translate_sysarg(tracee, SYSARG_1, Type::Symlink),
        PR_link => {
            let status = translate_sysarg(tracee, SYSARG_1, Type::Regular);
            if status < 0 {
                return status;
            }
            let mut path = Vec::new();
            let status = get_sysarg_path(tracee, &mut path, SYSARG_2);
            if status < 0 {
                return status;
            }
            translate_path2_parent(tracee, AT_FDCWD, &path, SYSARG_2)
        }
        PR_rename => {
            let status = translate_sysarg(tracee, SYSARG_1, Type::Regular);
            if status < 0 {
                return status;
            }
            translate_sysarg(tracee, SYSARG_2, Type::Symlink)
        }
        _ => 0,
    };
    if status < 0 {
        return status;
    }

    // *at() syscalls.
    let sysnum = get_sysnum(tracee, RegVersion::Current);
    let status = match sysnum {
        PR_faccessat | PR_fchmodat | PR_readlinkat => {
            translate_at(tracee, SYSARG_2, SYSARG_1, Type::Symlink)
        }
        PR_fchownat | PR_fstatat64 | PR_newfstatat | PR_utimensat | PR_faccessat2
        | PR_futimesat | PR_name_to_handle_at => {
            translate_at(tracee, SYSARG_2, SYSARG_1, Type::Regular)
        }
        PR_fchmodat2 => {
            if peek_reg(tracee, RegVersion::Original, SYSARG_3) & 0x100 != 0 {
                translate_at(tracee, SYSARG_2, SYSARG_1, Type::Symlink)
            } else {
                translate_at(tracee, SYSARG_2, SYSARG_1, Type::Regular)
            }
        }
        PR_statx => {
            if peek_reg(tracee, RegVersion::Original, SYSARG_3) & 0x100 != 0 {
                translate_at(tracee, SYSARG_2, SYSARG_1, Type::Symlink)
            } else {
                translate_at(tracee, SYSARG_2, SYSARG_1, Type::Regular)
            }
        }
        PR_mkdirat | PR_mknodat => translate_at(tracee, SYSARG_2, SYSARG_1, Type::Symlink),
        PR_symlinkat => translate_at(tracee, SYSARG_3, SYSARG_2, Type::Symlink),
        PR_inotify_add_watch => {
            if peek_reg(tracee, RegVersion::Original, SYSARG_3) & 0x0080_0000 != 0 {
                translate_at(tracee, SYSARG_2, SYSARG_1, Type::Symlink)
            } else {
                translate_at(tracee, SYSARG_2, SYSARG_1, Type::Regular)
            }
        }
        PR_linkat => {
            let mut oldpath = Vec::new();
            let status = get_sysarg_path(tracee, &mut oldpath, SYSARG_2);
            if status < 0 {
                return status;
            }
            let olddirfd = peek_reg(tracee, RegVersion::Original, SYSARG_1) as c_int;
            let follow = peek_reg(tracee, RegVersion::Original, SYSARG_5) & 0x400 != 0;
            let access = if follow { Type::Regular } else { Type::Symlink };
            let status = translate_path2(tracee, olddirfd, &oldpath, SYSARG_2, access);
            if status < 0 {
                return status;
            }
            let mut newpath = Vec::new();
            let status = get_sysarg_path(tracee, &mut newpath, SYSARG_4);
            if status < 0 {
                return status;
            }
            translate_path2_parent(tracee, peek_reg(tracee, RegVersion::Original, SYSARG_3) as c_int, &newpath, SYSARG_4)
        }
        PR_unlinkat => {
            let keep = peek_reg(tracee, RegVersion::Original, SYSARG_3)
                != crate::compat::AT_REMOVEDIR as Word;
            translate_unlinked_path(tracee, AT_FDCWD, SYSARG_2, keep)
        }
        PR_renameat | PR_renameat2 => {
            let status = translate_at(tracee, SYSARG_2, SYSARG_1, Type::Regular);
            if status < 0 {
                return status;
            }
            translate_at(tracee, SYSARG_4, SYSARG_3, Type::Symlink)
        }
        _ => 0,
    };
    if status < 0 {
        return status;
    }

    0
}

fn translate_at(tracee: &mut Tracee, path_reg: Reg, dirfd_reg: Reg, access: Type) -> c_int {
    let mut path = Vec::new();
    let status = get_sysarg_path(tracee, &mut path, path_reg);
    if status < 0 {
        return status;
    }
    let dirfd = peek_reg(tracee, RegVersion::Original, dirfd_reg) as c_int;
    translate_path2(tracee, dirfd, &path, path_reg, access)
}

/// `resolve_openat2_in_root()`.
pub fn resolve_openat2_in_root(tracee: &mut Tracee, flags: Word, resolve: Word) -> c_int {
    const RESOLVE_IN_ROOT: Word = 0x10;
    if resolve & RESOLVE_IN_ROOT == 0 {
        return 0;
    }
    let mut user_path = Vec::new();
    let status = get_sysarg_path(tracee, &mut user_path, SYSARG_2);
    if status < 0 {
        return status;
    }
    if user_path.is_empty() {
        return 0;
    }
    let dirfd = peek_reg(tracee, RegVersion::Current, SYSARG_1) as c_int;
    let root = if dirfd == AT_FDCWD {
        getcwd2(tracee)
    } else {
        let mut g = Vec::new();
        let s = get_fd_guest_path(tracee, dirfd, &mut g);
        if s < 0 { Err(-s) } else { Ok(g) }
    };
    let root = match root {
        Ok(r) => r,
        Err(e) => return e,
    };
    let mut guest = Vec::new();
    let status = crate::path::canon::canonicalize_in_root(
        tracee,
        &root,
        &user_path,
        open_derefs_final(flags),
        &mut guest,
    );
    if status < 0 {
        return status;
    }
    match translate_path(tracee, AT_FDCWD, &guest, open_derefs_final(flags)) {
        Ok(host) => set_sysarg_path(tracee, &host, SYSARG_2),
        Err(e) => -e,
    }
}

// --- mount(2)-like syscalls emulation -------------------------------------

fn mount_guest_path(tracee: &mut Tracee, user_path: &[u8]) -> Option<Vec<u8>> {
    let mut guest = crate::path::guest_canonicalize(tracee, user_path).ok()?;
    if deref_fd_link(tracee, &mut guest) < 0 {
        return None;
    }
    Some(guest)
}

fn cover_cwd(tracee: &mut Tracee, guest_path: &[u8]) {
    let fs = tracee.fs;
    if fs.is_null() {
        return;
    }
    unsafe {
        if !(*fs).covered_cwd.is_empty() {
            return;
        }
        let cwd = (*fs).cwd.clone();
        let comparison = crate::path::compare_paths(guest_path, &cwd);
        if comparison != crate::path::Comparison::PathsAreEqual
            && comparison != crate::path::Comparison::Path1IsPrefix
        {
            return;
        }
        if let Ok(host) = translate_path(tracee, AT_FDCWD, b".", false) {
            let c_host = crate::path::cstring(&host);
            let mut st: libc::stat = std::mem::zeroed();
            if libc::lstat(c_host.as_ptr(), &mut st) == 0 && st.st_mode & crate::compat::S_IFMT == crate::compat::S_IFDIR {
                (*fs).covered_cwd = host;
            }
        }
    }
}

fn emulate_mount(tracee: &mut Tracee, source: &[u8], target: &[u8], fstype: &[u8], flags: Word) {
    if flags & (libc::MS_REMOUNT as Word) != 0 {
        return;
    }
    let mut host;
    let mut tmpfs = false;
    if flags & (libc::MS_BIND as Word) != 0 {
        let Some(mut guest) = mount_guest_path(tracee, source) else { return };
        let status = deref_fd_link(tracee, &mut guest);
        if status < 0 {
            return;
        }
        if status == 0 {
            if let Ok(path) = translate_path(tracee, AT_FDCWD, source, true) {
                host = path;
            } else {
                return;
            }
        } else {
            host = guest;
        }
    } else {
        match fstype {
            b"proc" => host = b"/proc".to_vec(),
            b"sysfs" => host = b"/sys".to_vec(),
            b"devtmpfs" => host = b"/dev".to_vec(),
            b"devpts" => host = b"/dev/pts".to_vec(),
            b"tmpfs" => { host = Vec::new(); tmpfs = true; }
            _ => return,
        }
    }
    let Some(guest) = mount_guest_path(tracee, target) else { return };
    cover_cwd(tracee, &guest);
    if tmpfs {
        if !tracee.fs.is_null() {
            { crate::path::binding::insort_tmpfs_binding(tracee, tracee.fs as crate::talloc::Ctx, &guest); }
        }
        return;
    }
    crate::path::chop_finality(&mut host);
    if !tracee.fs.is_null() {
        { crate::path::binding::insort_binding3(tracee, tracee.fs as crate::talloc::Ctx, &host, &guest); }
    }
}

fn emulate_umount(tracee: &mut Tracee, target: &[u8]) {
    let Some(guest) = mount_guest_path(tracee, target) else { return };
    if guest == b"/" || tracee.fs.is_null() {
        return;
    }
    let fs = unsafe { &mut *tracee.fs };
    let mut found = None;
    for (index, binding) in fs.bindings.guest.list.iter().enumerate() {
        let binding_ref = unsafe { &**binding };
        if binding_ref.guest == guest {
            found = Some((index, *binding));
            break;
        }
    }
    if let Some((_, binding)) = found {
        crate::path::binding::free_binding(tracee, binding);
        unsafe { (*tracee.fs).bindings.guest.list.retain(|b| *b != binding); }
        unsafe { (*tracee.fs).bindings.host.list.retain(|b| *b != binding); }
    }
}

pub fn apply_emulated_umount(tracee: &mut Tracee) {
    let mut path = Vec::new();
    if get_sysarg_path(tracee, &mut path, SYSARG_1) >= 0 {
        emulate_umount(tracee, &path);
    }
}

pub fn apply_emulated_mount(tracee: &mut Tracee) {
    let mut source = Vec::new();
    let mut target = Vec::new();
    let mut fstype = Vec::new();
    if get_sysarg_path(tracee, &mut source, SYSARG_1) < 0
        || get_sysarg_path(tracee, &mut target, SYSARG_2) < 0
    {
        return;
    }
    if get_sysarg_path(tracee, &mut fstype, SYSARG_3) < 0 {
        fstype.clear();
    }
    let flags = peek_reg(tracee, RegVersion::Original, SYSARG_4);
    emulate_mount(tracee, &source, &target, &fstype, flags);
}

pub fn apply_emulated_pivot_root(tracee: &mut Tracee) {
    let mut new_root = Vec::new();
    let mut put_old = Vec::new();
    if get_sysarg_path(tracee, &mut new_root, SYSARG_1) < 0
        || get_sysarg_path(tracee, &mut put_old, SYSARG_2) < 0
    {
        return;
    }
    let Some(mut new_root_guest) = mount_guest_path(tracee, &new_root) else { return };
    crate::path::chop_finality(&mut new_root_guest);
    let mut new_root_host = match translate_path(tracee, AT_FDCWD, &new_root, true) {
        Ok(path) => path,
        Err(_) => return,
    };
    crate::path::chop_finality(&mut new_root_host);
    let old_root = { crate::path::binding::get_root(tracee) };
    if tracee.fs.is_null() {
        return;
    }
    let fs = unsafe { &mut *tracee.fs };
    let bindings: Vec<*mut crate::path::binding::Binding> = fs.bindings.guest.list.clone();
    let context = tracee.fs as crate::talloc::Ctx;
    unsafe {
        for binding in &bindings {
            let value = &**binding;
            if value.guest == new_root_guest {
                crate::path::binding::free_binding(tracee, *binding);
                (*tracee.fs).bindings.guest.list.retain(|b| *b != *binding);
                (*tracee.fs).bindings.host.list.retain(|b| *b != *binding);
            }
        }
        crate::path::binding::insort_binding3(tracee, context, &new_root_host, b"/");
        // Rebase bindings below the new root.
        let prefix = &new_root_guest;
        if prefix.len() > 1 {
            let list: Vec<*mut crate::path::binding::Binding> = (*tracee.fs).bindings.guest.list.clone();
            for binding in list {
                let value = &*binding;
                if value.guest.starts_with(prefix) && value.guest.get(prefix.len()) == Some(&b'/') {
                    let rebased = value.guest[prefix.len()..].to_vec();
                    let host = value.host.clone();
                    crate::path::binding::insort_binding3(tracee, context, &host, &rebased);
                }
            }
        }
        let _ = old_root;
    }
}

/// Emulate `chroot(2)` by replacing the root binding.
pub fn apply_emulated_chroot(tracee: &mut Tracee, address: Word, permitted: bool) -> c_int {
    let mut path = vec![0u8; PATH_MAX];
    let path_address = if address != 0 {
        address
    } else {
        peek_reg(tracee, RegVersion::Original, SYSARG_1)
    };
    let status = crate::syscall::syscall::read_path(tracee, &mut path, path_address);
    if status < 0 {
        return status;
    }
    path.truncate(status as usize);
    if path.is_empty() {
        return -libc::ENOENT;
    }
    let Some(guest) = crate::path::guest_canonicalize(tracee, &path).ok() else { return -libc::ENOENT };
    let host = match translate_path(tracee, AT_FDCWD, &guest, true) {
        Ok(path) => path,
        Err(e) => return -e,
    };
    let mut real = vec![0u8; PATH_MAX];
    let c_host = crate::path::cstring(&host);
    let resolved = unsafe { libc::realpath(c_host.as_ptr(), real.as_mut_ptr() as *mut libc::c_char) };
    if resolved.is_null() {
        return -errno();
    }
    let len = real.iter().position(|&b| b == 0).unwrap_or(0);
    real.truncate(len);
    let c_real = crate::path::cstring(&real);
    let mut st: libc::stat = unsafe { std::mem::zeroed() };
    if unsafe { libc::stat(c_real.as_ptr(), &mut st) } < 0 {
        return -errno();
    }
    if st.st_mode & crate::compat::S_IFMT != crate::compat::S_IFDIR {
        return -libc::ENOTDIR;
    }
    if !permitted {
        let access = unsafe { libc::access(c_real.as_ptr(), libc::X_OK) };
        return if access < 0 { -errno() } else { -libc::EPERM };
    }
    if tracee.fs.is_null() {
        return 0;
    }
    let context = tracee.fs as crate::talloc::Ctx;
    let bindings: Vec<*mut crate::path::binding::Binding> = unsafe { (*tracee.fs).bindings.guest.list.clone() };
    unsafe {
        for binding in &bindings {
            let value = &**binding;
            if value.guest == b"/" {
                crate::path::binding::free_binding(tracee, *binding);
                (*tracee.fs).bindings.guest.list.retain(|b| *b != *binding);
                (*tracee.fs).bindings.host.list.retain(|b| *b != *binding);
            }
        }
        crate::path::binding::insort_binding3(tracee, context, &real, b"/");
        let prefix = guest.clone();
        if prefix.len() > 1 {
            let list: Vec<*mut crate::path::binding::Binding> = (*tracee.fs).bindings.guest.list.clone();
            for binding in list {
                let value = &*binding;
                if value.guest.starts_with(&prefix) && value.guest.get(prefix.len()) == Some(&b'/') {
                    let rebased = value.guest[prefix.len()..].to_vec();
                    let host = value.host.clone();
                    crate::path::binding::insort_binding3(tracee, context, &host, &rebased);
                }
            }
        }
        (*tracee.fs).cwd = b"/".to_vec();
        (*tracee.fs).covered_cwd.clear();
    }
    let _ = address;
    0
}

pub fn apply_emulated_unshare(tracee: &mut Tracee) -> c_int {
    let flags = peek_reg(tracee, RegVersion::Original, SYSARG_1);
    if flags & (CLONE_NEWNS | CLONE_NEWUSER) != 0 {
        let status = unsafe { crate::tracee::unshare_fs(tracee, flags & CLONE_NEWNS != 0) };
        if status < 0 {
            return status;
        }
        force_sysexit(tracee);
    }
    0
}
