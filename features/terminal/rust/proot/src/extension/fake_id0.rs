//! Port of `extension/fake_id0.c` and its non-USERLAND helpers: emulate
//! setuid/setgid, chown and stat ownership for the guest's fake ids.

#![allow(dead_code, non_snake_case)]

use std::os::raw::{c_char, c_int};

use crate::abi::{is_32on64_mode, offsetof_stat_gid, offsetof_stat_uid};
use crate::compat::{Word, PTRACE_SYSCALL};
use crate::extension::{tracee as tracee_of, Event, Extension, FilteredSysnum, FILTER_SYSEXIT, FILTERED_SYSNUM_END};
use crate::mem::{peek_word, poke_int32, write_data};
use crate::path::canon::HostPathAccess;
use crate::reg::{peek_reg, poke_reg, Reg, RegVersion, SYSARG_1, SYSARG_2, SYSARG_3, SYSARG_4, SYSARG_RESULT};
use crate::sysnum::*;
use crate::talloc::{self, Ctx};
use crate::tracee::Tracee;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Config {
    pub ruid: u32,
    pub euid: u32,
    pub suid: u32,
    pub fsuid: u32,
    pub rgid: u32,
    pub egid: u32,
    pub sgid: u32,
    pub fsgid: u32,
    pub umask: u32,
    pub caps_active: bool,
    pub keep_caps: bool,
}

const IGNORE_SYSARG: Reg = SYSARG_4;

/// `filtered_sysnums[]` of the non-USERLAND build.
pub static FILTERED_SYSNUMS: [FilteredSysnum; 76] = [
    FilteredSysnum { value: PR_capset, flags: FILTER_SYSEXIT },
    FilteredSysnum { value: PR_chmod, flags: FILTER_SYSEXIT },
    FilteredSysnum { value: PR_chown, flags: FILTER_SYSEXIT },
    FilteredSysnum { value: PR_chown32, flags: FILTER_SYSEXIT },
    FilteredSysnum { value: PR_chroot, flags: FILTER_SYSEXIT },
    FilteredSysnum { value: PR_execve, flags: FILTER_SYSEXIT },
    FilteredSysnum { value: PR_fchmod, flags: FILTER_SYSEXIT },
    FilteredSysnum { value: PR_fchmodat, flags: FILTER_SYSEXIT },
    FilteredSysnum { value: PR_fchmodat2, flags: FILTER_SYSEXIT },
    FilteredSysnum { value: PR_fchown, flags: FILTER_SYSEXIT },
    FilteredSysnum { value: PR_fchown32, flags: FILTER_SYSEXIT },
    FilteredSysnum { value: PR_fchownat, flags: FILTER_SYSEXIT },
    FilteredSysnum { value: PR_fstat, flags: FILTER_SYSEXIT },
    FilteredSysnum { value: PR_fstat64, flags: FILTER_SYSEXIT },
    FilteredSysnum { value: PR_fstatat64, flags: FILTER_SYSEXIT },
    FilteredSysnum { value: PR_getegid, flags: 0 },
    FilteredSysnum { value: PR_getegid32, flags: 0 },
    FilteredSysnum { value: PR_geteuid, flags: 0 },
    FilteredSysnum { value: PR_geteuid32, flags: 0 },
    FilteredSysnum { value: PR_getgid, flags: 0 },
    FilteredSysnum { value: PR_getgid32, flags: 0 },
    FilteredSysnum { value: PR_getgroups, flags: FILTER_SYSEXIT },
    FilteredSysnum { value: PR_getgroups32, flags: FILTER_SYSEXIT },
    FilteredSysnum { value: PR_getresgid, flags: FILTER_SYSEXIT },
    FilteredSysnum { value: PR_getresgid32, flags: FILTER_SYSEXIT },
    FilteredSysnum { value: PR_getresuid, flags: FILTER_SYSEXIT },
    FilteredSysnum { value: PR_getresuid32, flags: FILTER_SYSEXIT },
    FilteredSysnum { value: PR_getuid, flags: 0 },
    FilteredSysnum { value: PR_getuid32, flags: 0 },
    FilteredSysnum { value: PR_getsockopt, flags: 0 },
    FilteredSysnum { value: PR_lchown, flags: FILTER_SYSEXIT },
    FilteredSysnum { value: PR_lchown32, flags: FILTER_SYSEXIT },
    FilteredSysnum { value: PR_lstat, flags: FILTER_SYSEXIT },
    FilteredSysnum { value: PR_lstat64, flags: FILTER_SYSEXIT },
    FilteredSysnum { value: PR_mknod, flags: FILTER_SYSEXIT },
    FilteredSysnum { value: PR_mknodat, flags: FILTER_SYSEXIT },
    FilteredSysnum { value: PR_newfstatat, flags: FILTER_SYSEXIT },
    FilteredSysnum { value: PR_oldlstat, flags: FILTER_SYSEXIT },
    FilteredSysnum { value: PR_oldstat, flags: FILTER_SYSEXIT },
    FilteredSysnum { value: PR_prctl, flags: 0 },
    FilteredSysnum { value: PR_sendmsg, flags: 0 },
    FilteredSysnum { value: PR_setfsgid, flags: FILTER_SYSEXIT },
    FilteredSysnum { value: PR_setfsgid32, flags: FILTER_SYSEXIT },
    FilteredSysnum { value: PR_setfsuid, flags: FILTER_SYSEXIT },
    FilteredSysnum { value: PR_setfsuid32, flags: FILTER_SYSEXIT },
    FilteredSysnum { value: PR_setgid, flags: FILTER_SYSEXIT },
    FilteredSysnum { value: PR_setgid32, flags: FILTER_SYSEXIT },
    FilteredSysnum { value: PR_setgroups, flags: FILTER_SYSEXIT },
    FilteredSysnum { value: PR_setgroups32, flags: FILTER_SYSEXIT },
    FilteredSysnum { value: PR_setregid, flags: FILTER_SYSEXIT },
    FilteredSysnum { value: PR_setregid32, flags: FILTER_SYSEXIT },
    FilteredSysnum { value: PR_setreuid, flags: FILTER_SYSEXIT },
    FilteredSysnum { value: PR_setreuid32, flags: FILTER_SYSEXIT },
    FilteredSysnum { value: PR_setresgid, flags: FILTER_SYSEXIT },
    FilteredSysnum { value: PR_setresgid32, flags: FILTER_SYSEXIT },
    FilteredSysnum { value: PR_setresuid, flags: FILTER_SYSEXIT },
    FilteredSysnum { value: PR_setresuid32, flags: FILTER_SYSEXIT },
    FilteredSysnum { value: PR_setuid, flags: FILTER_SYSEXIT },
    FilteredSysnum { value: PR_setuid32, flags: FILTER_SYSEXIT },
    FilteredSysnum { value: PR_setxattr, flags: FILTER_SYSEXIT },
    FilteredSysnum { value: PR_setdomainname, flags: FILTER_SYSEXIT },
    FilteredSysnum { value: PR_sethostname, flags: FILTER_SYSEXIT },
    FilteredSysnum { value: PR_socket, flags: 0 },
    FilteredSysnum { value: PR_socketcall, flags: 0 },
    FilteredSysnum { value: PR_lsetxattr, flags: FILTER_SYSEXIT },
    FilteredSysnum { value: PR_fsetxattr, flags: FILTER_SYSEXIT },
    FilteredSysnum { value: PR_stat, flags: FILTER_SYSEXIT },
    FilteredSysnum { value: PR_stat64, flags: FILTER_SYSEXIT },
    FilteredSysnum { value: PR_statfs, flags: FILTER_SYSEXIT },
    FilteredSysnum { value: PR_statfs64, flags: FILTER_SYSEXIT },
    FilteredSysnum { value: PR_setfsuid, flags: FILTER_SYSEXIT },
    FilteredSysnum { value: PR_setfsgid, flags: FILTER_SYSEXIT },
    FilteredSysnum { value: PR_setfsuid32, flags: FILTER_SYSEXIT },
    FilteredSysnum { value: PR_setfsgid32, flags: FILTER_SYSEXIT },
    FilteredSysnum { value: PR_getuid32, flags: 0 },
    FILTERED_SYSNUM_END,
];

fn config(extension: &Extension) -> &'static mut Config {
    unsafe { &mut *(extension.config as *mut Config) }
}

fn is_16bit_id_syscall(tracee: &Tracee, sysnum: Sysnum) -> bool {
    if sysnum != PR_getresuid && sysnum != PR_getresgid {
        return false;
    }
    is_32on64_mode(tracee)
}

fn poke_mem_id(tracee: &mut Tracee, sysnum: Sysnum, sysarg: Reg, value: u32) -> c_int {
    let address = peek_reg(tracee, RegVersion::Original, sysarg);
    if is_16bit_id_syscall(tracee, sysnum) {
        let bytes = (value as u16).to_le_bytes();
        write_data(tracee, address, bytes.as_ptr(), 2)
    } else {
        poke_int32(tracee, address, value as i32)
    }
}

fn maybe_drop_caps(config: &mut Config, prev_root: bool) {
    if prev_root && !config.keep_caps && config.ruid != 0 && config.euid != 0 && config.suid != 0 {
        config.caps_active = false;
    }
}

fn prev_root(config: &Config) -> bool {
    config.ruid == 0 || config.euid == 0 || config.suid == 0
}

fn unset_id(id: Word) -> bool {
    id as u32 == u32::MAX
}

fn unchanged(_config: &Config, id: Word, field: u32) -> bool {
    unset_id(id) || id as u32 == field
}

/// `SETXID()`.
fn setxid(tracee: &mut Tracee, config: &mut Config, version: RegVersion, kind: UidKind) -> c_int {
    let id = peek_reg(tracee, version, SYSARG_1) as u32;
    let was_root = prev_root(config);
    let (cr, ce, cs) = kind.get(config);
    let allowed = config.euid == 0
        || config.caps_active
        || id == cr
        || id == ce
        || id == cs;
    if !allowed {
        return -libc::EPERM;
    }
    if config.euid == 0 || config.caps_active {
        kind.set_real(config, id);
        kind.set_saved(config, id);
    }
    kind.set_effective(config, id);
    kind.set_fs(config, id);
    maybe_drop_caps(config, was_root);
    poke_reg(tracee, SYSARG_RESULT, 0);
    0
}

#[derive(Clone, Copy)]
enum UidKind {
    Uid,
    Gid,
}

#[allow(unused_macros)]
macro_rules! uid_fields {
    ($kind:expr, $prefix:ident, $getr:ident, $gete:ident, $gets:ident, $getfs:ident, $setr:ident, $sete:ident, $sets:ident, $setfs:ident) => {};
}

impl UidKind {
    fn ruid(&self, c: &Config) -> u32 {
        match self {
            UidKind::Uid => c.ruid,
            UidKind::Gid => c.rgid,
        }
    }
    fn euid(&self, c: &Config) -> u32 {
        match self {
            UidKind::Uid => c.euid,
            UidKind::Gid => c.egid,
        }
    }
    fn suid(&self, c: &Config) -> u32 {
        match self {
            UidKind::Uid => c.suid,
            UidKind::Gid => c.sgid,
        }
    }
    fn fsid(&self, c: &Config) -> u32 {
        match self {
            UidKind::Uid => c.fsuid,
            UidKind::Gid => c.fsgid,
        }
    }
    fn get(&self, c: &Config) -> (u32, u32, u32) {
        (self.ruid(c), self.euid(c), self.suid(c))
    }
    fn set_real(&self, c: &mut Config, v: u32) {
        match self {
            UidKind::Uid => c.ruid = v,
            UidKind::Gid => c.rgid = v,
        }
    }
    fn set_effective(&self, c: &mut Config, v: u32) {
        match self {
            UidKind::Uid => c.euid = v,
            UidKind::Gid => c.egid = v,
        }
    }
    fn set_saved(&self, c: &mut Config, v: u32) {
        match self {
            UidKind::Uid => c.suid = v,
            UidKind::Gid => c.sgid = v,
        }
    }
    fn set_fs(&self, c: &mut Config, v: u32) {
        match self {
            UidKind::Uid => c.fsuid = v,
            UidKind::Gid => c.fsgid = v,
        }
    }
}

fn setre_xid(tracee: &mut Tracee, config: &mut Config, version: RegVersion, kind: UidKind) -> c_int {
    let r = peek_reg(tracee, version, SYSARG_1);
    let e = peek_reg(tracee, version, SYSARG_2);
    let was_root = prev_root(config);
    let (cr, ce, cs) = kind.get(config);
    let allowed = config.euid == 0
        || config.caps_active
        || (unchanged(config, e, ce) && unchanged(config, r, cr))
        || (r as u32 == ce && (e as u32 == cr || unchanged(config, e, ce)))
        || (e as u32 == cr && (r as u32 == ce || unchanged(config, r, cr)))
        || (e as u32 == cs && unchanged(config, r, cr));
    if !allowed {
        return -libc::EPERM;
    }
    if !unset_id(e) {
        if e as u32 != cr {
            kind.set_saved(config, e as u32);
        }
        kind.set_effective(config, e as u32);
        kind.set_fs(config, e as u32);
    }
    if !unset_id(r) {
        if !unset_id(e) {
            kind.set_saved(config, e as u32);
        }
        kind.set_real(config, r as u32);
    }
    maybe_drop_caps(config, was_root);
    poke_reg(tracee, SYSARG_RESULT, 0);
    0
}

fn setres_xid(tracee: &mut Tracee, config: &mut Config, version: RegVersion, kind: UidKind) -> c_int {
    let r = peek_reg(tracee, version, SYSARG_1) as u32;
    let e = peek_reg(tracee, version, SYSARG_2) as u32;
    let s = peek_reg(tracee, version, SYSARG_3) as u32;
    let was_root = prev_root(config);
    let (cr, ce, cs) = kind.get(config);
    let equals = |v: u32| v == cr || v == ce || v == cs;
    let allowed = config.euid == 0
        || config.caps_active
        || ((r == u32::MAX || equals(r))
            && (e == u32::MAX || equals(e))
            && (s == u32::MAX || equals(s)));
    if !allowed {
        return -libc::EPERM;
    }
    if r != u32::MAX {
        kind.set_real(config, r);
    }
    if e != u32::MAX {
        kind.set_effective(config, e);
        kind.set_fs(config, e);
    }
    if s != u32::MAX {
        kind.set_saved(config, s);
    }
    maybe_drop_caps(config, was_root);
    poke_reg(tracee, SYSARG_RESULT, 0);
    0
}

fn setfs_xid(tracee: &mut Tracee, config: &mut Config, kind: UidKind) -> c_int {
    let fs = peek_reg(tracee, RegVersion::Original, SYSARG_1) as u32;
    let old = kind.fsid(config);
    let (cr, ce, cs) = kind.get(config);
    let allowed = config.euid == 0
        || config.caps_active
        || fs == old
        || fs == cr
        || fs == ce
        || fs == cs;
    if allowed {
        kind.set_fs(config, fs);
    }
    poke_reg(tracee, SYSARG_RESULT, old as Word);
    0
}

/// `answer_at_enter()`.
fn answer_at_enter(tracee: &mut Tracee, result: Word) -> c_int {
    crate::sysnum::set_sysnum(tracee, PR_void);
    poke_reg(tracee, SYSARG_RESULT, result);
    0
}

/// `request_sysexit()`.
fn request_sysexit(tracee: &mut Tracee) -> c_int {
    tracee.sysexit_pending = true;
    tracee.restart_how = PTRACE_SYSCALL as c_int;
    0
}

fn handle_perm_err_exit_end(tracee: &mut Tracee, config: &Config, even_if_not_root: bool) -> c_int {
    let result = peek_reg(tracee, RegVersion::Current, SYSARG_RESULT) as c_int;
    if result != -libc::EPERM && result != -libc::EACCES {
        return 0;
    }
    if even_if_not_root || config.euid == 0 {
        poke_reg(tracee, SYSARG_RESULT, 0);
    }
    0
}

fn handle_getresuid_exit_end(tracee: &mut Tracee, config: &Config, sysnum: Sysnum) -> c_int {
    let status = poke_mem_id(tracee, sysnum, SYSARG_1, config.ruid);
    if status < 0 { return status; }
    let status = poke_mem_id(tracee, sysnum, SYSARG_2, config.euid);
    if status < 0 { return status; }
    poke_mem_id(tracee, sysnum, SYSARG_3, config.suid)
}

fn handle_getresgid_exit_end(tracee: &mut Tracee, config: &Config, sysnum: Sysnum) -> c_int {
    let status = poke_mem_id(tracee, sysnum, SYSARG_1, config.rgid);
    if status < 0 { return status; }
    let status = poke_mem_id(tracee, sysnum, SYSARG_2, config.egid);
    if status < 0 { return status; }
    poke_mem_id(tracee, sysnum, SYSARG_3, config.sgid)
}

fn handle_sysenter_end(tracee: &mut Tracee, config: &mut Config) -> c_int {
    let sysnum = crate::sysnum::get_sysnum(tracee, RegVersion::Original);
    match sysnum {
        PR_sendmsg => crate::syscall::socket::handle_sendmsg_enter_end(tracee, sysnum),
        PR_socketcall => {
            if crate::syscall::socket::is_audit_socket(tracee)
                || crate::syscall::socket::is_peercred_getsockopt(tracee, None)
            {
                return request_sysexit(tracee);
            }
            crate::syscall::socket::handle_sendmsg_enter_end(tracee, sysnum)
        }
        PR_setuid | PR_setuid32 | PR_setgid | PR_setgid32 | PR_setreuid | PR_setreuid32
        | PR_setregid | PR_setregid32 | PR_setresuid | PR_setresuid32 | PR_setresgid
        | PR_setresgid32 | PR_setfsuid | PR_setfsuid32 | PR_setfsgid | PR_setfsgid32 => {
            crate::sysnum::set_sysnum(tracee, PR_void);
            0
        }
        PR_fchownat => handle_chown_enter_end(tracee, config, SYSARG_3, SYSARG_4),
        PR_chown | PR_chown32 | PR_lchown | PR_lchown32 | PR_fchown | PR_fchown32 => {
            handle_chown_enter_end(tracee, config, SYSARG_2, SYSARG_3)
        }
        PR_getuid | PR_getuid32 => answer_at_enter(tracee, config.ruid as Word),
        PR_getgid | PR_getgid32 => answer_at_enter(tracee, config.rgid as Word),
        PR_geteuid | PR_geteuid32 => answer_at_enter(tracee, config.euid as Word),
        PR_getegid | PR_getegid32 => answer_at_enter(tracee, config.egid as Word),
        PR_prctl => {
            if peek_reg(tracee, RegVersion::Original, SYSARG_1) == libc::PR_SET_KEEPCAPS as Word {
                request_sysexit(tracee)
            } else {
                0
            }
        }
        PR_socket => {
            if crate::syscall::socket::is_audit_socket(tracee) {
                request_sysexit(tracee)
            } else {
                0
            }
        }
        PR_getsockopt => {
            if crate::syscall::socket::is_peercred_getsockopt(tracee, None) {
                request_sysexit(tracee)
            } else {
                0
            }
        }
        _ => 0,
    }
}

fn handle_chown_enter_end(tracee: &mut Tracee, config: &Config, uid_sysarg: Reg, gid_sysarg: Reg) -> c_int {
    let uid = peek_reg(tracee, RegVersion::Original, uid_sysarg) as u32;
    let gid = peek_reg(tracee, RegVersion::Original, gid_sysarg) as u32;
    if uid == config.ruid {
        poke_reg(tracee, uid_sysarg, unsafe { libc::getuid() } as Word);
    }
    if gid == config.rgid {
        poke_reg(tracee, gid_sysarg, unsafe { libc::getgid() } as Word);
    }
    0
}

fn handle_sysexit_end(tracee: &mut Tracee, config: &mut Config) -> c_int {
    let sysnum = crate::sysnum::get_sysnum(tracee, RegVersion::Original);
    match sysnum {
        PR_setuid | PR_setuid32 => setxid(tracee, config, RegVersion::Original, UidKind::Uid),
        PR_setgid | PR_setgid32 => setxid(tracee, config, RegVersion::Original, UidKind::Gid),
        PR_setreuid | PR_setreuid32 => setre_xid(tracee, config, RegVersion::Original, UidKind::Uid),
        PR_setregid | PR_setregid32 => setre_xid(tracee, config, RegVersion::Original, UidKind::Gid),
        PR_setresuid | PR_setresuid32 => setres_xid(tracee, config, RegVersion::Original, UidKind::Uid),
        PR_setresgid | PR_setresgid32 => setres_xid(tracee, config, RegVersion::Original, UidKind::Gid),
        PR_setfsuid | PR_setfsuid32 => setfs_xid(tracee, config, UidKind::Uid),
        PR_setfsgid | PR_setfsgid32 => setfs_xid(tracee, config, UidKind::Gid),
        PR_prctl => {
            let op = peek_reg(tracee, RegVersion::Original, SYSARG_1) as c_int;
            let result = peek_reg(tracee, RegVersion::Current, SYSARG_RESULT) as c_int;
            if result == 0 && op == libc::PR_SET_KEEPCAPS {
                config.keep_caps = peek_reg(tracee, RegVersion::Original, SYSARG_2) != 0;
            }
            0
        }
        PR_getuid | PR_getuid32 => { poke_reg(tracee, SYSARG_RESULT, config.ruid as Word); 0 }
        PR_getgid | PR_getgid32 => { poke_reg(tracee, SYSARG_RESULT, config.rgid as Word); 0 }
        PR_geteuid | PR_geteuid32 => { poke_reg(tracee, SYSARG_RESULT, config.euid as Word); 0 }
        PR_getegid | PR_getegid32 => { poke_reg(tracee, SYSARG_RESULT, config.egid as Word); 0 }
        PR_getresuid | PR_getresuid32 => handle_getresuid_exit_end(tracee, config, sysnum),
        PR_getresgid | PR_getresgid32 => handle_getresgid_exit_end(tracee, config, sysnum),
        PR_setdomainname | PR_sethostname | PR_setgroups | PR_setgroups32 | PR_mknod
        | PR_mknodat | PR_capset | PR_chmod | PR_chown | PR_fchmod | PR_fchown | PR_lchown
        | PR_chown32 | PR_fchown32 | PR_lchown32 | PR_fchmodat | PR_fchmodat2 | PR_fchownat => {
            handle_perm_err_exit_end(tracee, config, false)
        }
        PR_setxattr | PR_lsetxattr | PR_fsetxattr => handle_perm_err_exit_end(tracee, config, true),
        PR_socket => crate::syscall::socket::handle_socket_exit_end(tracee, config.euid == 0),
        PR_socketcall => match peek_reg(tracee, RegVersion::Original, SYSARG_1) as Word {
            crate::syscall::socket::SYS_SOCKET => {
                crate::syscall::socket::handle_socket_exit_end(tracee, config.euid == 0)
            }
            crate::syscall::socket::SYS_GETSOCKOPT => crate::syscall::socket::handle_getsockopt_exit_end(tracee),
            _ => 0,
        },
        PR_fstatat64 | PR_newfstatat => {
            let address = peek_reg(tracee, RegVersion::Original, SYSARG_3);
            handle_stat_exit_end(tracee, config, address)
        }
        PR_stat64 | PR_lstat64 | PR_fstat64 | PR_stat | PR_lstat | PR_fstat => {
            let address = peek_reg(tracee, RegVersion::Original, SYSARG_2);
            handle_stat_exit_end(tracee, config, address)
        }
        PR_getsockopt => crate::syscall::socket::handle_getsockopt_exit_end(tracee),
        _ => 0,
    }
}

fn handle_stat_exit_end(tracee: &mut Tracee, config: &Config, address: Word) -> c_int {
    if peek_reg(tracee, RegVersion::Current, SYSARG_RESULT) != 0 {
        return 0;
    }
    override_stat_owner(tracee, config, address);
    0
}

/// `override_stat_owner()`.
pub fn override_stat_owner(tracee: &mut Tracee, config: &Config, address: Word) {
    let uid_offset = offsetof_stat_uid(tracee);
    let gid_offset = offsetof_stat_gid(tracee);
    let host_uid = unsafe { libc::getuid() };
    let host_gid = unsafe { libc::getgid() };

    let uid = peek_word(tracee, address.wrapping_add(uid_offset as Word)) as u32;
    let gid = peek_word(tracee, address.wrapping_add(gid_offset as Word)) as u32;

    let override_uid = uid == host_uid;
    let override_gid = gid == host_gid;

    if gid_offset == uid_offset + 4 && override_uid && override_gid {
        let ids = [config.suid, config.sgid];
        let bytes = unsafe { std::slice::from_raw_parts(ids.as_ptr() as *const u8, 8) };
        let _ = write_data(tracee, address.wrapping_add(uid_offset as Word), bytes.as_ptr(), 8);
        return;
    }
    if override_uid {
        poke_int32(tracee, address.wrapping_add(uid_offset as Word), config.suid as i32);
    }
    if override_gid {
        poke_int32(tracee, address.wrapping_add(gid_offset as Word), config.sgid as i32);
    }
}

fn handle_sigsys(tracee: &mut Tracee, config: &mut Config) -> c_int {
    let sysnum = crate::sysnum::get_sysnum(tracee, RegVersion::Current);
    match sysnum {
        PR_setuid | PR_setuid32 => setxid(tracee, config, RegVersion::Current, UidKind::Uid),
        PR_setgid | PR_setgid32 => setxid(tracee, config, RegVersion::Current, UidKind::Gid),
        PR_setreuid | PR_setreuid32 => setre_xid(tracee, config, RegVersion::Current, UidKind::Uid),
        PR_setregid | PR_setregid32 => setre_xid(tracee, config, RegVersion::Current, UidKind::Gid),
        PR_setresuid | PR_setresuid32 => setres_xid(tracee, config, RegVersion::Current, UidKind::Uid),
        PR_setresgid | PR_setresgid32 => setres_xid(tracee, config, RegVersion::Current, UidKind::Gid),
        PR_chroot => crate::syscall::enter::apply_emulated_chroot(
            tracee,
            peek_reg(tracee, RegVersion::Current, SYSARG_1),
            config.euid == 0,
        ),
        _ => 0,
    }
}

fn adjust_elf_auxv(tracee: &mut Tracee, config: &Config) -> c_int {
    const AT_UID: Word = 11;
    const AT_EUID: Word = 12;
    const AT_GID: Word = 13;
    const AT_EGID: Word = 14;

    let address = crate::auxv::get_elf_aux_vectors_address(tracee);
    if address == 0 {
        return 0;
    }
    let vectors = crate::auxv::fetch_elf_aux_vectors(tracee, address);
    if vectors.is_null() {
        return 0;
    }
    let mut vector = vectors;
    while unsafe { (*vector).r#type } != crate::compat::AT_NULL {
        let value = match unsafe { (*vector).r#type } {
            AT_UID => config.ruid as Word,
            AT_EUID => config.euid as Word,
            AT_GID => config.rgid as Word,
            AT_EGID => config.egid as Word,
            _ => unsafe { (*vector).value },
        };
        unsafe { (*vector).value = value };
        vector = unsafe { vector.add(1) };
    }
    crate::auxv::push_elf_aux_vectors(tracee, vectors, address)
}

fn handle_sysexit_start(tracee: &mut Tracee, config: &mut Config) -> c_int {
    let result = peek_reg(tracee, RegVersion::Current, SYSARG_RESULT);
    let sysnum = crate::sysnum::get_sysnum(tracee, RegVersion::Original);

    if sysnum == PR_chroot {
        if tracee.status >= 0 && (result == 0 || result as c_int == -libc::EPERM) {
            poke_reg(
                tracee,
                SYSARG_RESULT,
                if config.euid == 0 { 0 } else { (-libc::EPERM) as Word },
            );
        }
        return 0;
    }

    if (result as c_int) < 0 || tracee.status < 0 || sysnum != PR_execve {
        return 0;
    }

    if !tracee.skip_proot_loader {
        adjust_elf_auxv(tracee, config);
    }

    config.keep_caps = false;

    let host_exe = &tracee.host_exe;
    let mut st: libc::stat = unsafe { std::mem::zeroed() };
    let status = unsafe {
        let path = std::ffi::CString::new(host_exe.as_slice()).unwrap_or_default();
        libc::stat(path.as_ptr(), &mut st)
    };
    if status < 0 {
        return 0;
    }
    if st.st_mode & crate::compat::S_ISUID != 0 {
        config.euid = 0;
        config.suid = 0;
        config.caps_active = true;
    }
    if st.st_mode & crate::compat::S_ISGID != 0 {
        config.egid = 0;
        config.sgid = 0;
    }
    0
}

fn fake_id0_handle_statx(tracee: &Tracee, config: &Config, state: *mut crate::syscall::statx::StatxSyscallState) -> c_int {
    let _ = tracee;
    let state = unsafe { &mut *state };
    let host_uid = unsafe { libc::getuid() };
    let host_gid = unsafe { libc::getgid() };
    if state.statx_buf.stx_mask & libc::STATX_UID != 0 && state.statx_buf.stx_uid == host_uid {
        state.statx_buf.stx_uid = config.suid;
        state.updated_stats = true;
    }
    if state.statx_buf.stx_mask & libc::STATX_GID != 0 && state.statx_buf.stx_gid == host_gid {
        state.statx_buf.stx_gid = config.sgid;
        state.updated_stats = true;
    }
    0
}

pub unsafe fn callback(extension: &mut Extension, event: &mut Event) -> c_int {
    match event {
        Event::Initialization(value) => {
            let text = value.as_deref().unwrap_or(b"0");
            let (uid, gid) = parse_ids(text);
            let config_ptr = talloc::talloc_zero_size(
                extension as *mut Extension as Ctx,
                std::mem::size_of::<Config>(),
            ) as *mut Config;
            if config_ptr.is_null() {
                return -1;
            }
            let c = &mut *config_ptr;
            c.ruid = uid;
            c.euid = uid;
            c.suid = uid;
            c.fsuid = uid;
            c.rgid = gid;
            c.egid = gid;
            c.sgid = gid;
            c.fsgid = gid;
            c.caps_active = uid == 0;
            c.keep_caps = false;
            c.umask = 0o22;
            extension.config = config_ptr as Ctx;
            extension.filtered_sysnums = FILTERED_SYSNUMS.as_ptr();
            extension.nb_filtered_sysnums = FILTERED_SYSNUMS.len();
            0
        }
        Event::InheritParent { .. } => 1,
        Event::InheritChild { parent, .. } => {
            let parent = &**parent;
            let config_ptr = talloc::talloc_zero_size(
                extension as *mut Extension as Ctx,
                std::mem::size_of::<Config>(),
            ) as *mut Config;
            if config_ptr.is_null() {
                return -1;
            }
            *config_ptr = *config(parent);
            extension.config = config_ptr as Ctx;
            0
        }
        Event::HostPath { path, access } => {
            let c = config(extension);
            if c.euid == 0 {
                override_permissions(tracee_of(extension), &**path, &**access);
            }
            0
        }
        Event::SyscallEnterEnd(_) => {
            let tracee = tracee_of(extension);
            let c = config(extension);
            handle_sysenter_end(tracee, c)
        }
        Event::SyscallExitEnd => {
            let tracee = tracee_of(extension);
            let c = config(extension);
            handle_sysexit_end(tracee, c)
        }
        Event::SyscallExitStart => {
            let tracee = tracee_of(extension);
            let c = config(extension);
            handle_sysexit_start(tracee, c)
        }
        Event::SigsysOcc => {
            let tracee = tracee_of(extension);
            let c = config(extension);
            let status = handle_sigsys(tracee, c);
            if status < 0 {
                return status;
            }
            1
        }
        Event::StatxSyscall(state) => {
            let tracee = tracee_of(extension);
            let c = config(extension);
            fake_id0_handle_statx(tracee, c, *state)
        }
        _ => 0,
    }
}

fn parse_ids(text: &[u8]) -> (u32, u32) {
    let text = text.split(|&b| b == 0).next().unwrap_or(b"");
    let colon = text.iter().position(|&b| b == b':');
    let parse = |slice: &[u8]| -> Option<u32> {
        std::str::from_utf8(slice).ok()?.parse::<u32>().ok()
    };
    let uid = parse(text).or_else(|| {
        let end = colon.unwrap_or(text.len());
        parse(&text[..end])
    }).unwrap_or_else(|| unsafe { libc::getuid() });
    let gid = match colon {
        Some(index) => parse(&text[index + 1..]).unwrap_or_else(|| unsafe { libc::getgid() }),
        None => unsafe { libc::getgid() },
    };
    (uid, gid)
}

#[repr(C)]
struct ModifiedNode {
    path: *mut c_char,
    mode: u32,
}

unsafe fn restore_mode(node: *mut u8) -> c_int {
    let node = &*(node as *const ModifiedNode);
    if !node.path.is_null() {
        libc::chmod(node.path, node.mode as libc::mode_t);
    }
    0
}

fn override_permissions(tracee: &mut Tracee, path: &[u8], access: &HostPathAccess) {
    let Some(lstat) = access.lstat else {
        return;
    };
    let is_final = access.is_final;
    let mut perms = lstat;
    if lstat.st_mode & crate::compat::S_IFMT == crate::compat::S_IFLNK {
        let c_path = std::ffi::CString::new(path).unwrap_or_default();
        let mut target: libc::stat = unsafe { std::mem::zeroed() };
        if unsafe { libc::stat(c_path.as_ptr(), &mut target) } < 0 {
            return;
        }
        perms = target;
    }

    let allowed = (crate::compat::S_IRWXU | crate::compat::S_IRWXG | crate::compat::S_IRWXO) as u32;
    let mut new_mode = perms.st_mode & allowed;
    new_mode |= crate::compat::S_IRUSR | crate::compat::S_IWUSR;
    if perms.st_mode & crate::compat::S_IFMT == crate::compat::S_IFDIR {
        new_mode |= crate::compat::S_IXUSR;
    }
    if new_mode == perms.st_mode & allowed {
        return;
    }

    unsafe {
        let node_ptr = talloc::talloc_zero_size(
            tracee.ctx as Ctx,
            std::mem::size_of::<ModifiedNode>(),
        );
        if node_ptr.is_null() {
            return;
        }
        let mode = if !is_final {
            perms.st_mode
        } else {
            match crate::sysnum::get_sysnum(tracee, RegVersion::Original) {
                PR_chmod => peek_reg(tracee, RegVersion::Original, SYSARG_2) as u32,
                PR_fchmodat => peek_reg(tracee, RegVersion::Original, SYSARG_3) as u32,
                PR_fchmodat2 => {
                    let flags = peek_reg(tracee, RegVersion::Original, SYSARG_4);
                    if flags & libc::AT_SYMLINK_NOFOLLOW as Word != 0
                        && lstat.st_mode & crate::compat::S_IFMT == crate::compat::S_IFLNK
                    {
                        perms.st_mode
                    } else {
                        peek_reg(tracee, RegVersion::Original, SYSARG_3) as u32
                    }
                }
                PR_fstatat64 | PR_lstat | PR_lstat64 | PR_newfstatat | PR_oldlstat
                | PR_oldstat | PR_stat | PR_stat64 | PR_statfs | PR_statfs64 | PR_statx => return,
                _ => perms.st_mode,
            }
        };

        let node = &mut *(node_ptr as *mut ModifiedNode);
        node.mode = mode;
        let c_node_path = std::ffi::CString::new(path).unwrap_or_default();
        node.path = talloc::talloc_strdup(node_ptr as Ctx, c_node_path.as_ptr());
        if node.path.is_null() {
            talloc::talloc_free(node_ptr);
            return;
        }
        talloc::talloc_set_destructor(node_ptr, restore_mode);
    }

    let c_path = std::ffi::CString::new(path).unwrap_or_default();
    unsafe {
        libc::chmod(c_path.as_ptr(), new_mode as libc::mode_t);
    }
}


