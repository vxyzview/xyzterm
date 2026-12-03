//! Port of `syscall/enter.c`.
//!
//! shortcut: the fake AF_NETLINK emulation and the mount/umount/pivot_root
//! emulation of the C file are not ported yet; those syscalls are left to the
//! kernel. Upgrade when the netlink block is ported.

#![allow(dead_code, non_snake_case)]

use std::os::raw::c_int;

use crate::abi::{get_abi, is_32on64_mode, Abi};
use crate::compat::{
    Word, AT_EMPTY_PATH, AT_FDCWD, PATH_MAX, PTRACE_SYSCALL,
};
use crate::execve::translate_execve_enter;
use crate::mem::{errno, read_data, write_data};
use crate::note;
use crate::path::{
    chop_finality, detranslate_path, get_fd_guest_path, getcwd2, join_paths, forget_fd_path,
    forget_closed_fd_paths, translate_path, translate_path_guest, Type,
};
use crate::ptrace::translate_ptrace_enter;
use crate::reg::{peek_reg, poke_reg, RegVersion, Reg, SYSARG_1, SYSARG_2, SYSARG_3, SYSARG_4};
use crate::syscall::heap::translate_brk_enter;
use crate::syscall::syscall::{get_sysarg_path, set_sysarg_path};
use crate::sysnum::*;
use crate::talloc;
use crate::tracee::Tracee;
use crate::wait::translate_wait_enter;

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
    let len = unsafe {
        libc::readlink(
            link.as_ptr() as *const libc::c_char,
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

fn set_cwd(tracee: &mut Tracee, guest: &[u8]) {
    if !tracee.fs.is_null() {
        unsafe { (*tracee.fs).cwd = guest.to_vec() };
    }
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
            let mut path = Vec::new();
            let status = get_sysarg_path(tracee, &mut path, SYSARG_1);
            if status < 0 {
                return status;
            }
            let host = match translate_path(tracee, AT_FDCWD, &path, true) {
                Ok(p) => p,
                Err(e) => return -e,
            };
            let mut st: libc::stat = unsafe { std::mem::zeroed() };
            let rc = unsafe { libc::stat(host.as_ptr() as *const libc::c_char, &mut st) };
            if rc < 0 {
                return -errno();
            }
            if st.st_mode & 0o100 == 0 {
                return -libc::EACCES;
            }
            let mut guest = host.clone();
            let status = detranslate_path(tracee, &mut guest, Some(b"."));
            if status < 0 {
                return status;
            }
            chop_finality(&mut guest);
            set_cwd(tracee, &guest);
        }
        PR_fchdir => {
            let fd = peek_reg(tracee, RegVersion::Original, SYSARG_1) as c_int;
            let mut guest = Vec::new();
            let status = get_fd_guest_path(tracee, fd, &mut guest);
            if status < 0 {
                return status;
            }
            set_cwd(tracee, &guest);
        }
        PR_open => {
            let mut path = Vec::new();
            let flags = peek_reg(tracee, RegVersion::Original, SYSARG_2);
            let status = get_sysarg_path(tracee, &mut path, SYSARG_1);
            if status < 0 {
                return status;
            }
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
        PR_clone | PR_fork | PR_vfork | PR_clone3 => {
            let flags: Word = if sysnum == PR_clone {
                peek_reg(tracee, RegVersion::Original, SYSARG_1)
            } else if sysnum == PR_clone3 {
                let addr = peek_reg(tracee, RegVersion::Original, SYSARG_1);
                let mut args = [0u8; 8];
                if read_data(tracee, args.as_mut_ptr(), addr, 8) < 0 {
                    0
                } else {
                    Word::from_ne_bytes(args)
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
            let cmd = peek_reg(tracee, RegVersion::Original, SYSARG_2) as u32;
            const TCGETS: u32 = 0x5401;
            const TCSETS: u32 = 0x5402;
            const TCSETSW: u32 = 0x5403;
            const TCSETSF: u32 = 0x5404;
            if cmd == TCGETS {
                poke_reg(tracee, SYSARG_2, TCGETS as Word);
            } else if cmd == TCSETS || cmd == TCSETSW || cmd == TCSETSF {
                poke_reg(tracee, SYSARG_2, (cmd + 1) as Word);
            } else if cmd == 0x80049409 {
                force_sysexit(tracee);
            }
        }
        _ => {}
    }

    // Absolute-path syscalls.
    let status = match get_sysnum(tracee, RegVersion::Current) {
        PR_access | PR_chmod | PR_chown | PR_lchown | PR_mknod | PR_rmdir | PR_truncate
        | PR_utime | PR_utimes | PR_stat | PR_lstat | PR_stat64 | PR_lstat64
        | PR_truncate64 => translate_sysarg(tracee, SYSARG_1, Type::Regular),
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
        PR_fchownat | PR_fstatat64 | PR_newfstatat | PR_utimensat | PR_faccessat2 => {
            translate_at(tracee, SYSARG_2, SYSARG_1, Type::Regular)
        }
        PR_mkdirat | PR_mknodat => translate_at(tracee, SYSARG_2, SYSARG_1, Type::Symlink),
        PR_symlinkat => translate_at(tracee, SYSARG_3, SYSARG_2, Type::Symlink),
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
