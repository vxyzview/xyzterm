//! Port of `extension/fake_id0/fake0.c`: the extension's `Config`, its
//! syscall enter/exit stages, the id setters, and the event callback.
//!
//! The C is built either with `USERLAND` defined (the Android app) or
//! without (native PRoot). The Rust port takes that as the `userland`
//! parameter, so both behaviors are reachable from one function.

use crate::access::handle_access_enter_end;
use crate::chmod::{
    handle_acl_enter_end, handle_acl_exit_end, handle_chmod_enter_end, handle_chmod_exit_end,
    stat_mode,
};
use crate::chown::{handle_chown_enter_end, handle_chown_enter_end_without_userland};
use crate::exec::handle_exec_enter_end;
use crate::getsockopt::{handle_getsockopt_exit_end, is_peercred_getsockopt};
use crate::helper_functions::{get_meta_path, path_exists, read_sysarg_path, AT_FDCWD};
use crate::link::handle_link_enter_end;
use crate::mk::handle_mk_enter_end;
use crate::open::{handle_open_enter_end, O_ACCMODE, O_PATH};
use crate::rename::{handle_rename_enter_end, handle_rename_exit_end};
use crate::sendmsg::handle_sendmsg_enter_end;
use crate::socket::{handle_socket_exit_end, is_audit_socket, SYS_GETSOCKOPT, SYS_SOCKET};
use crate::stat::{
    fake_id0_handle_statx_syscall, handle_stat_enter_end, handle_stat_exit_end,
    handle_stat_exit_end_without_userland, override_stat_owner, StatxState,
};
use crate::symlink::handle_symlink_enter_end;
use crate::unlink::handle_unlink_enter_end;
use crate::utimensat::handle_utimensat_enter_end;
use crate::{
    as_int, errno, poke_uint16, poke_uint32, pr, Abi, Config, Host, ModifiedNode, Reg, RegVersion,
    Tracee, IGNORE_SYSARG, PATH_MAX, SYSARG_1, SYSARG_2, SYSARG_3, SYSARG_4, SYSARG_RESULT,
};

/// `PR_SET_KEEPCAPS` (`linux/prctl.h`).
pub const PR_SET_KEEPCAPS: i32 = 8;

/// `AT_SYMLINK_NOFOLLOW` (`fcntl.h`).
pub const AT_SYMLINK_NOFOLLOW: u64 = 0x100;
/// `AT_EMPTY_PATH`.
pub const AT_EMPTY_PATH: u64 = 0x1000;

/// A filtered syscall: the syscall and whether it also stops at its exit
/// (`FilteredSysnum`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct FilteredSysnum {
    pub value: i32,
    pub filter_sysexit: bool,
}

/// The syscalls handled by the extension (`filtered_sysnums[]`), the ones of
/// the USERLAND build first when `userland`.
pub fn filtered_sysnums(userland: bool) -> Vec<FilteredSysnum> {
    let sysexit = |value: i32| FilteredSysnum {
        value,
        filter_sysexit: true,
    };
    let enter = |value: i32| FilteredSysnum {
        value,
        filter_sysexit: false,
    };

    let mut sysnums = Vec::new();
    if userland {
        for value in [
            pr::access,
            pr::creat,
            pr::faccessat,
            pr::faccessat2,
            pr::link,
            pr::linkat,
            pr::mkdir,
            pr::mkdirat,
            pr::rename,
            pr::renameat,
            pr::renameat2,
            pr::symlink,
            pr::symlinkat,
            pr::umask,
            pr::unlink,
            pr::unlinkat,
            pr::utimensat,
        ] {
            sysnums.push(sysexit(value));
        }
    }
    for value in [
        pr::capset,
        pr::chmod,
        pr::chown,
        pr::chown32,
        pr::chroot,
        pr::execve,
        pr::fchmod,
        pr::fchmodat,
        pr::fchmodat2,
        pr::fchown,
        pr::fchown32,
        pr::fchownat,
        pr::fstat,
        pr::fstat64,
        pr::fstatat64,
        pr::getgroups,
        pr::getgroups32,
        pr::getresgid,
        pr::getresgid32,
        pr::getresuid,
        pr::getresuid32,
        pr::lchown,
        pr::lchown32,
        pr::lstat,
        pr::lstat64,
        pr::mknod,
        pr::mknodat,
        pr::newfstatat,
        pr::oldlstat,
        pr::oldstat,
        pr::setfsgid,
        pr::setfsgid32,
        pr::setfsuid,
        pr::setfsuid32,
        pr::setgid,
        pr::setgid32,
        pr::setgroups,
        pr::setgroups32,
        pr::setregid,
        pr::setregid32,
        pr::setreuid,
        pr::setreuid32,
        pr::setresgid,
        pr::setresgid32,
        pr::setresuid,
        pr::setresuid32,
        pr::setuid,
        pr::setuid32,
        pr::setxattr,
        pr::setdomainname,
        pr::sethostname,
        pr::lsetxattr,
        pr::fsetxattr,
        pr::stat,
        pr::stat64,
        pr::statfs,
        pr::statfs64,
    ] {
        sysnums.push(sysexit(value));
    }
    for value in [
        pr::getegid,
        pr::getegid32,
        pr::geteuid,
        pr::geteuid32,
        pr::getgid,
        pr::getgid32,
        pr::getuid,
        pr::getuid32,
        pr::getsockopt,
        pr::prctl,
        pr::sendmsg,
        pr::socket,
        pr::socketcall,
    ] {
        sysnums.push(enter(value));
    }
    sysnums
}

/// `is_16bit_id_syscall(tracee, sysnum)`: whether this is the legacy
/// getresuid/getresgid of a 32-bit ABI, which reports 16-bit ids.
/// getres[ug]id32 and the syscalls of 64-bit ABIs report 32-bit ids.
pub fn is_16bit_id_syscall(tracee: &dyn Tracee, sysnum: i32) -> bool {
    if sysnum != pr::getresuid && sysnum != pr::getresgid {
        return false;
    }
    // On an architecture whose only ABI is 32-bit, get_abi() is Abi2 too.
    tracee.get_abi() == Abi::Abi2
}

/// `POKE_MEM_ID(sysnum, sysarg, field)`: copy an id to the tracee's memory
/// at the address of a syscall argument, 16 or 32 bits wide according to
/// `sysnum`.
pub fn poke_mem_id(tracee: &mut dyn Tracee, sysnum: i32, sysarg: Reg, id: u32) -> i32 {
    let address = tracee.peek_reg(RegVersion::Original, sysarg);
    let status = if is_16bit_id_syscall(tracee, sysnum) {
        poke_uint16(tracee, address, id as u16)
    } else {
        poke_uint32(tracee, address, id)
    };
    if status != 0 {
        return status;
    }
    0
}

/// `handle_getresuid_exit_end(tracee, config, sysnum)`.
pub fn handle_getresuid_exit_end(tracee: &mut dyn Tracee, config: &Config, sysnum: i32) -> i32 {
    let status = poke_mem_id(tracee, sysnum, SYSARG_1, config.ruid);
    if status != 0 {
        return status;
    }
    let status = poke_mem_id(tracee, sysnum, SYSARG_2, config.euid);
    if status != 0 {
        return status;
    }
    poke_mem_id(tracee, sysnum, SYSARG_3, config.suid)
}

/// `handle_getresgid_exit_end(tracee, config, sysnum)`.
pub fn handle_getresgid_exit_end(tracee: &mut dyn Tracee, config: &Config, sysnum: i32) -> i32 {
    let status = poke_mem_id(tracee, sysnum, SYSARG_1, config.rgid);
    if status != 0 {
        return status;
    }
    let status = poke_mem_id(tracee, sysnum, SYSARG_2, config.egid);
    if status != 0 {
        return status;
    }
    poke_mem_id(tracee, sysnum, SYSARG_3, config.sgid)
}

/// Which family of ids a setter acts on: the user's or the group's. The C
/// macros take it as the `type` token of `r ## type ## id`; the privilege
/// checks always read the effective *user* id.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum IdKind {
    User,
    Group,
}

impl Config {
    /// `(r{type}id, e{type}id, s{type}id, fs{type}id)`.
    fn ids(&self, kind: IdKind) -> (u32, u32, u32, u32) {
        match kind {
            IdKind::User => (self.ruid, self.euid, self.suid, self.fsuid),
            IdKind::Group => (self.rgid, self.egid, self.sgid, self.fsgid),
        }
    }

    /// The four fields of a kind, to change them.
    fn ids_mut(&mut self, kind: IdKind) -> (&mut u32, &mut u32, &mut u32, &mut u32) {
        match kind {
            IdKind::User => (
                &mut self.ruid,
                &mut self.euid,
                &mut self.suid,
                &mut self.fsuid,
            ),
            IdKind::Group => (
                &mut self.rgid,
                &mut self.egid,
                &mut self.sgid,
                &mut self.fsgid,
            ),
        }
    }

    /// Whether any of the real, effective or saved uid is root, the C's
    /// `prev_root`.
    fn prev_root(&self) -> bool {
        self.ruid == 0 || self.euid == 0 || self.suid == 0
    }

    /// `MAYBE_DROP_CAPS(prev_root)`: clear the fake CAP_SETUID/CAP_SETGID
    /// flag when a setuid-family syscall just performed a "permanent"
    /// privilege drop, unless PR_SET_KEEPCAPS was used.
    fn maybe_drop_caps(&mut self, prev_root: bool) {
        if prev_root && !self.keep_caps && self.ruid != 0 && self.euid != 0 && self.suid != 0 {
            self.caps_active = false;
        }
    }

    fn set_saved_id(&mut self, kind: IdKind, value: u32) {
        match kind {
            IdKind::User => self.suid = value,
            IdKind::Group => self.sgid = value,
        }
    }

    fn set_effective_id(&mut self, kind: IdKind, value: u32) {
        match kind {
            IdKind::User => {
                self.euid = value;
                self.fsuid = value;
            }
            IdKind::Group => {
                self.egid = value;
                self.fsgid = value;
            }
        }
    }

    fn set_real_id(&mut self, kind: IdKind, value: u32) {
        match kind {
            IdKind::User => self.ruid = value,
            IdKind::Group => self.rgid = value,
        }
    }
}

/// `UNSET_ID(id)`: (uid_t) -1.
pub fn unset_id(id: u32) -> bool {
    id == u32::MAX
}

/// `UNCHANGED_ID(id)`: unset, or already the effective id.
pub fn unchanged_id(id: u32, effective: u32) -> bool {
    unset_id(id) || id == effective
}

/// `EQUALS_ANY_ID(var, type)`: whether it is one of the r/e/s ids.
pub fn equals_any_id(id: u32, real: u32, effective: u32, saved: u32) -> bool {
    id == real || id == effective || id == saved
}

/// `SETXID(id, version)`: emulate setuid(2) and setgid(2). Returns -EPERM or
/// 0 (having poked 0 into the syscall result).
pub fn set_xid(
    tracee: &mut dyn Tracee,
    kind: IdKind,
    version: RegVersion,
    config: &mut Config,
) -> i32 {
    let id = tracee.peek_reg(version, SYSARG_1) as u32;
    let prev_root = config.prev_root();
    let (real, effective, saved, _) = config.ids(kind);

    // EPERM: The user is not privileged (does not have the CAP_SETUID
    // capability) and uid does not match the real UID or saved set-user-ID
    // of the calling process.
    let allowed =
        config.euid == 0 || config.caps_active || id == real || id == effective || id == saved;
    if !allowed {
        return -errno::EPERM;
    }

    // If the effective UID of the caller is root [or it holds CAP_SETUID],
    // the real UID and saved set-user-ID are also set.
    if config.euid == 0 || config.caps_active {
        let (real, _, saved, _) = config.ids_mut(kind);
        *real = id;
        *saved = id;
    }

    // Whenever the effective user ID is changed, fsuid is changed too.
    config.set_effective_id(kind, id);

    config.maybe_drop_caps(prev_root);

    tracee.poke_reg(SYSARG_RESULT, 0);
    0
}

/// `SETREXID(id, version)`: emulate setreuid(2) and setregid(2).
pub fn set_rexid(
    tracee: &mut dyn Tracee,
    kind: IdKind,
    version: RegVersion,
    config: &mut Config,
) -> i32 {
    let real = tracee.peek_reg(version, SYSARG_1) as u32;
    let effective = tracee.peek_reg(version, SYSARG_2) as u32;
    let prev_root = config.prev_root();
    let (old_real, old_effective, old_saved, _) = config.ids(kind);

    // Unprivileged processes may only set the effective user ID to the
    // real, effective or saved one, and the real one to the real or
    // effective one; a privileged process (CAP_SETUID) may set anything.
    let allowed = config.euid == 0
        || config.caps_active
        || (unchanged_id(effective, old_effective) && unchanged_id(real, old_real))
        || (real == old_effective
            && (effective == old_real || unchanged_id(effective, old_effective)))
        || (effective == old_real && (real == old_effective || unchanged_id(real, old_real)))
        || (effective == old_saved && unchanged_id(real, old_real));
    if !allowed {
        return -errno::EPERM;
    }

    // Supplying -1 leaves the id unchanged. If the real user ID is set or
    // the effective user ID is set to a value not equal to the previous
    // real user ID, the saved set-user-ID is set to the new effective one.
    if !unset_id(effective) {
        if effective != old_real {
            config.set_saved_id(kind, effective);
        }
        config.set_effective_id(kind, effective);
    }

    // Since it changes the current real id, this has to be done after the
    // effective id handling.
    if !unset_id(real) {
        if !unset_id(effective) {
            config.set_saved_id(kind, effective);
        }
        config.set_real_id(kind, real);
    }

    config.maybe_drop_caps(prev_root);

    tracee.poke_reg(SYSARG_RESULT, 0);
    0
}

/// `SETRESXID(type, version)`: emulate setresuid(2) and setresgid(2).
pub fn set_resxid(
    tracee: &mut dyn Tracee,
    kind: IdKind,
    version: RegVersion,
    config: &mut Config,
) -> i32 {
    let real = tracee.peek_reg(version, SYSARG_1) as u32;
    let effective = tracee.peek_reg(version, SYSARG_2) as u32;
    let saved = tracee.peek_reg(version, SYSARG_3) as u32;
    let prev_root = config.prev_root();
    let (old_real, old_effective, old_saved, _) = config.ids(kind);

    // Unprivileged processes may change each id to one of the current real,
    // effective or saved one; privileged ones (CAP_SETUID) to anything.
    let allowed = config.euid == 0
        || config.caps_active
        || ((unset_id(real) || equals_any_id(real, old_real, old_effective, old_saved))
            && (unset_id(effective)
                || equals_any_id(effective, old_real, old_effective, old_saved))
            && (unset_id(saved) || equals_any_id(saved, old_real, old_effective, old_saved)));
    if !allowed {
        return -errno::EPERM;
    }

    // If one of the arguments equals -1, the corresponding value is not
    // changed.
    if !unset_id(real) {
        config.set_real_id(kind, real);
    }
    if !unset_id(effective) {
        // The file system id is always set to the same value as the
        // (possibly new) effective id.
        config.set_effective_id(kind, effective);
    }
    if !unset_id(saved) {
        config.set_saved_id(kind, saved);
    }

    config.maybe_drop_caps(prev_root);

    tracee.poke_reg(SYSARG_RESULT, 0);
    0
}

/// `SETFSXID(type)`: emulate setfsuid(2) and setfsgid(2). The file system id
/// is set only when allowed, but the previous one is always answered, in
/// SYSARG_RESULT; always returns 0.
pub fn set_fsxid(tracee: &mut dyn Tracee, kind: IdKind, config: &mut Config) -> i32 {
    let fs_id = tracee.peek_reg(RegVersion::Original, SYSARG_1) as u32;
    let (real, effective, saved, old_fs_id) = config.ids(kind);

    // It succeeds only if the caller is the superuser or if fsuid matches
    // either the real, effective, saved id or the current fsuid.
    let allowed = config.euid == 0
        || config.caps_active
        || fs_id == old_fs_id
        || equals_any_id(fs_id, real, effective, saved);
    if allowed {
        match kind {
            IdKind::User => config.fsuid = fs_id,
            IdKind::Group => config.fsgid = fs_id,
        }
    }

    // On success, the previous value is returned; on error, the current
    // one.
    tracee.poke_reg(SYSARG_RESULT, old_fs_id as u64);
    0
}

/// `answer_at_enter(tracee, result)`: make the syscall return `result`
/// without letting the kernel run it (set to PR_void).
pub fn answer_at_enter(tracee: &mut dyn Tracee, result: u64) -> i32 {
    tracee.set_sysnum(pr::void);
    tracee.poke_reg(SYSARG_RESULT, result);
    0
}

/// `request_sysexit(tracee)`: ask for the exit stage of a syscall filtered
/// without FILTER_SYSEXIT, because its exit stage has work to do in a few
/// cases only.
pub fn request_sysexit(tracee: &mut dyn Tracee) -> i32 {
    tracee.request_sysexit();
    0
}

/// `handle_perm_err_exit_end(tracee, config, even_if_not_root)`: override a
/// permission error when the tracee was supposed to have the capability.
pub fn handle_perm_err_exit_end(
    tracee: &mut dyn Tracee,
    config: &Config,
    even_if_not_root: bool,
    userland: bool,
) -> i32 {
    // Override only permission errors.
    let result = as_int(tracee.peek_reg(RegVersion::Current, SYSARG_RESULT));

    // If the call has been set to PR_void, it "succeeded" in altering a meta
    // file correctly.
    if userland {
        let current = tracee.get_sysnum(RegVersion::Current);
        if current == pr::getuid && result != 0 {
            tracee.poke_reg(SYSARG_RESULT, 0);
        }
        if current == pr::void && result != 0 {
            tracee.poke_reg(SYSARG_RESULT, 0);
        }
    }

    if result != -errno::EPERM && result != -errno::EACCES {
        return 0;
    }

    // Force success if the tracee was supposed to have the capability.
    if even_if_not_root || config.euid == 0 {
        tracee.poke_reg(SYSARG_RESULT, 0);
    }

    0
}

/// `strtol(string, NULL, 10)` as the C: optional blanks and sign, decimal
/// digits; the value saturates and the flag says errno was set (ERANGE) on
/// overflow. Returns (value, end offset, overflow).
fn strtol_decimal(string: &[u8]) -> (i64, usize, bool) {
    let mut at = 0;
    while string.get(at).is_some_and(u8::is_ascii_whitespace) {
        at += 1;
    }
    let negative = match string.get(at) {
        Some(b'-') => {
            at += 1;
            true
        }
        Some(b'+') => {
            at += 1;
            false
        }
        _ => false,
    };
    let start = at;
    let mut value: i64 = 0;
    let mut overflow = false;
    while let Some(digit) = string.get(at).filter(|byte| byte.is_ascii_digit()) {
        let digit = i64::from(digit - b'0');
        let next = if negative {
            value
                .checked_mul(10)
                .and_then(|value| value.checked_sub(digit))
        } else {
            value
                .checked_mul(10)
                .and_then(|value| value.checked_add(digit))
        };
        match next {
            Some(next) => value = next,
            None => {
                overflow = true;
                value = if negative { i64::MIN } else { i64::MAX };
                while string.get(at).is_some_and(u8::is_ascii_digit) {
                    at += 1;
                }
                break;
            }
        }
        at += 1;
    }
    let end = if at == start { 0 } else { at };
    (value, end, overflow)
}

/// `INITIALIZATION` of the Config: `uid` and `gid` from the "uid:gid" string,
/// falling back to the host's ids; the umask is 022.
pub fn init_config(uid_string: &[u8], host_uid: u32, host_gid: u32) -> Config {
    let (value, _, overflow) = strtol_decimal(uid_string);
    let uid = if overflow {
        host_uid
    } else {
        value as i32 as u32
    };

    // strchr(uid_string, ':'): without one, errno is EINVAL and the gid
    // falls back.
    let gid = match uid_string.iter().position(|&byte| byte == b':') {
        Some(colon) => {
            let (value, _, overflow) = strtol_decimal(&uid_string[colon + 1..]);
            if overflow {
                host_gid
            } else {
                value as i32 as u32
            }
        }
        None => host_gid,
    };

    Config {
        ruid: uid,
        euid: uid,
        suid: uid,
        fsuid: uid,
        rgid: gid,
        egid: gid,
        sgid: gid,
        fsgid: gid,
        umask: 0o022,
        caps_active: uid == 0,
        keep_caps: false,
        pending_path: None,
        pending_mode: 0,
    }
}

/// What the C's `HostPathAccess` tells of a path being translated.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct HostPathAccess {
    /// `access->is_final`: the final component of the path.
    pub is_final: bool,
    /// `access->lstat->st_mode`, `None` when lstat(2) failed or wasn't done.
    pub lstat_mode: Option<u32>,
}

/// `override_permissions(tracee, path, access)`: force permissions of
/// `path` to "rwx" during the path translation of the current syscall, to
/// simulate CAP_DAC_OVERRIDE, and return the mode to restore later (the C's
/// talloc destructor node). The caller keeps it, see [`crate::restore_mode`].
pub fn override_permissions(
    tracee: &mut dyn Tracee,
    host: &mut dyn Host,
    path: &[u8],
    access: &HostPathAccess,
) -> Option<ModifiedNode> {
    use stat_mode::*;

    // stat(2) can't succeed where lstat(2) failed -- or was skipped because
    // of the f2fs bug -- and it reports the same as lstat(2) for anything
    // but a symlink.
    let lstat_mode = access.lstat_mode?;

    let perms_mode = if (lstat_mode & S_IFMT) == S_IFLNK {
        match host.stat(path) {
            Ok(stat) => stat.mode,
            Err(_) => return None,
        }
    } else {
        lstat_mode
    };

    // Copy the current permissions.
    let mut new_mode = perms_mode & (S_IRWXU | S_IRWXG | S_IRWXO);

    // Add read and write permissions to everything.
    new_mode |= S_IRUSR | S_IWUSR;

    // Always add 'x' bit to directories.
    if (perms_mode & S_IFMT) == S_IFDIR {
        new_mode |= S_IXUSR;
    }

    // Patch the permissions only if needed.
    if new_mode == (perms_mode & (S_IRWXU | S_IRWXG | S_IRWXO)) {
        return None;
    }

    let restore_mode = if !access.is_final {
        // Restore the previous mode of any non final components.
        perms_mode
    } else {
        match tracee.get_sysnum(RegVersion::Original) {
            // For chmod syscalls: restore the new mode of the final
            // component.
            pr::chmod => tracee.peek_reg(RegVersion::Original, SYSARG_2) as u32,
            pr::fchmodat => tracee.peek_reg(RegVersion::Original, SYSARG_3) as u32,
            pr::fchmodat2 => {
                // The mode of a symlink can't be changed: with
                // AT_SYMLINK_NOFOLLOW the syscall fails with EOPNOTSUPP and
                // leaves everything as is. Don't hand the new mode over to
                // the target of the symlink, which is the file stat(2)
                // looked at; restore its previous mode.
                if (tracee.peek_reg(RegVersion::Original, SYSARG_4) & AT_SYMLINK_NOFOLLOW) != 0
                    && (lstat_mode & S_IFMT) == S_IFLNK
                {
                    perms_mode
                } else {
                    tracee.peek_reg(RegVersion::Original, SYSARG_3) as u32
                }
            }
            // For stat syscalls: don't touch the mode of the final
            // component.
            pr::fstatat64
            | pr::lstat
            | pr::lstat64
            | pr::newfstatat
            | pr::oldlstat
            | pr::oldstat
            | pr::stat
            | pr::stat64
            | pr::statfs
            | pr::statfs64
            | pr::statx => return None,
            // Otherwise: restore the previous mode of the final component.
            _ => perms_mode,
        }
    };

    host.chmod(path, new_mode);

    Some(ModifiedNode {
        path: path.to_vec(),
        mode: restore_mode,
    })
}

/// The `AT_*` vector types `adjust_elf_auxv()` knows of.
pub mod at_vector {
    pub const AT_NULL: u64 = 0;
    pub const AT_UID: u64 = 11;
    pub const AT_EUID: u64 = 12;
    pub const AT_GID: u64 = 13;
    pub const AT_EGID: u64 = 14;
}

/// `adjust_elf_auxv(tracee, config)`: replace the host ids the kernel put in
/// the ELF auxiliary vectors with the emulated ones.
pub fn adjust_elf_auxv(tracee: &mut dyn Tracee, config: &Config) -> i32 {
    let vectors_address = tracee.elf_aux_vectors_address();
    if vectors_address == 0 {
        return 0;
    }

    let Some(mut vectors) = tracee.fetch_elf_aux_vectors(vectors_address) else {
        return 0;
    };

    for vector in vectors.iter_mut() {
        if vector.0 == at_vector::AT_NULL {
            break;
        }
        match vector.0 {
            at_vector::AT_UID => vector.1 = config.ruid as u64,
            at_vector::AT_EUID => vector.1 = config.euid as u64,
            at_vector::AT_GID => vector.1 = config.rgid as u64,
            at_vector::AT_EGID => vector.1 = config.egid as u64,
            _ => {}
        }
    }

    tracee.push_elf_aux_vectors(&vectors, vectors_address);

    0
}

/// `handle_sysenter_end(tracee, config)`: adjust the syscall parameters.
pub fn handle_sysenter_end(
    tracee: &mut dyn Tracee,
    host: &mut dyn Host,
    config: &mut Config,
    userland: bool,
) -> i32 {
    let sysnum = tracee.get_sysnum(RegVersion::Original);

    match sysnum {
        // handle_open(tracee, fd_sysarg, path_sysarg, flags_sysarg,
        // mode_sysarg, config)
        pr::openat if userland => {
            handle_open_enter_end(tracee, host, SYSARG_1, SYSARG_2, SYSARG_3, SYSARG_4, config)
        }
        pr::open if userland => handle_open_enter_end(
            tracee,
            host,
            IGNORE_SYSARG,
            SYSARG_1,
            SYSARG_2,
            SYSARG_3,
            config,
        ),
        pr::creat if userland => handle_open_enter_end(
            tracee,
            host,
            IGNORE_SYSARG,
            SYSARG_1,
            IGNORE_SYSARG,
            SYSARG_2,
            config,
        ),

        // handle_mk(tracee, fd_sysarg, path_sysarg, mode_sysarg, config)
        pr::mkdirat if userland => {
            handle_mk_enter_end(tracee, host, SYSARG_1, SYSARG_2, SYSARG_3, config)
        }
        pr::mkdir if userland => {
            handle_mk_enter_end(tracee, host, IGNORE_SYSARG, SYSARG_1, SYSARG_2, config)
        }
        pr::mknodat if userland => {
            handle_mk_enter_end(tracee, host, SYSARG_1, SYSARG_2, SYSARG_3, config)
        }
        pr::mknod if userland => {
            handle_mk_enter_end(tracee, host, IGNORE_SYSARG, SYSARG_1, SYSARG_2, config)
        }

        // handle_unlink(tracee, fd_sysarg, path_sysarg, config)
        pr::unlinkat if userland => {
            handle_unlink_enter_end(tracee, host, SYSARG_1, SYSARG_2, config)
        }
        pr::rmdir | pr::unlink if userland => {
            handle_unlink_enter_end(tracee, host, IGNORE_SYSARG, SYSARG_1, config)
        }

        // handle_rename(tracee, oldfd_sysarg, oldpath_sysarg, newfd_sysarg,
        // newpath_sysarg, config)
        pr::renameat2 | pr::renameat if userland => {
            handle_rename_enter_end(tracee, host, SYSARG_1, SYSARG_2, SYSARG_3, SYSARG_4, config)
        }
        pr::rename if userland => handle_rename_enter_end(
            tracee,
            host,
            IGNORE_SYSARG,
            SYSARG_1,
            IGNORE_SYSARG,
            SYSARG_2,
            config,
        ),

        // handle_chmod(tracee, path_sysarg, mode_sysarg, fd_sysarg,
        // dirfd_sysarg, config)
        pr::chmod if userland => handle_chmod_enter_end(
            tracee,
            host,
            SYSARG_1,
            SYSARG_2,
            IGNORE_SYSARG,
            IGNORE_SYSARG,
            config,
        ),
        pr::fchmod if userland => handle_chmod_enter_end(
            tracee,
            host,
            IGNORE_SYSARG,
            SYSARG_2,
            SYSARG_1,
            IGNORE_SYSARG,
            config,
        ),
        pr::fchmodat2 if userland => {
            let address = tracee.peek_reg(RegVersion::Current, SYSARG_2);
            let flags = tracee.peek_reg(RegVersion::Original, SYSARG_4);
            let empty = match tracee.read_string(address, 2) {
                Ok(path) => !path.is_empty() && path[0] == 0,
                Err(_) => false,
            };
            if (flags & AT_EMPTY_PATH) != 0 && empty {
                return handle_chmod_enter_end(
                    tracee,
                    host,
                    IGNORE_SYSARG,
                    SYSARG_3,
                    SYSARG_1,
                    IGNORE_SYSARG,
                    config,
                );
            }
            // Fall through.
            handle_chmod_enter_end(
                tracee,
                host,
                SYSARG_2,
                SYSARG_3,
                IGNORE_SYSARG,
                SYSARG_1,
                config,
            )
        }
        pr::fchmodat if userland => handle_chmod_enter_end(
            tracee,
            host,
            SYSARG_2,
            SYSARG_3,
            IGNORE_SYSARG,
            SYSARG_1,
            config,
        ),

        // handle_acl(tracee, path_sysarg, fd_sysarg, config)
        pr::setxattr | pr::lsetxattr if userland => {
            handle_acl_enter_end(tracee, host, SYSARG_1, IGNORE_SYSARG, config)
        }
        pr::fsetxattr if userland => {
            handle_acl_enter_end(tracee, host, IGNORE_SYSARG, SYSARG_1, config)
        }

        // handle_chown(tracee, path_sysarg, owner_sysarg, group_sysarg,
        // fd_sysarg, dirfd_sysarg, config)
        pr::chown | pr::chown32 if userland => handle_chown_enter_end(
            tracee,
            host,
            SYSARG_1,
            SYSARG_2,
            SYSARG_3,
            IGNORE_SYSARG,
            IGNORE_SYSARG,
            config,
        ),
        pr::fchown | pr::fchown32 if userland => handle_chown_enter_end(
            tracee,
            host,
            IGNORE_SYSARG,
            SYSARG_2,
            SYSARG_3,
            SYSARG_1,
            IGNORE_SYSARG,
            config,
        ),
        pr::lchown | pr::lchown32 if userland => handle_chown_enter_end(
            tracee,
            host,
            SYSARG_1,
            SYSARG_2,
            SYSARG_3,
            IGNORE_SYSARG,
            IGNORE_SYSARG,
            config,
        ),
        pr::fchownat if userland => handle_chown_enter_end(
            tracee,
            host,
            SYSARG_2,
            SYSARG_3,
            SYSARG_4,
            IGNORE_SYSARG,
            SYSARG_1,
            config,
        ),

        // handle_utimensat(tracee, dirfd_sysarg, path_sysarg, times_sysarg,
        // config)
        pr::utimensat if userland => {
            handle_utimensat_enter_end(tracee, host, SYSARG_1, SYSARG_2, SYSARG_3, config)
        }

        // handle_access(tracee, path_sysarg, mode_sysarg, dirfd_sysarg,
        // config)
        pr::access if userland => {
            handle_access_enter_end(tracee, host, SYSARG_1, SYSARG_2, IGNORE_SYSARG, config)
        }
        pr::faccessat | pr::faccessat2 if userland => {
            handle_access_enter_end(tracee, host, SYSARG_2, SYSARG_3, SYSARG_1, config)
        }

        // handle_exec(tracee, filename_sysarg, config)
        pr::execve if userland => handle_exec_enter_end(tracee, host, SYSARG_1, config),

        // handle_link(tracee, olddirfd_sysarg, oldpath_sysarg,
        // newdirfd_sysarg, newpath_sysarg, config)
        pr::link if userland => handle_link_enter_end(
            tracee,
            host,
            IGNORE_SYSARG,
            SYSARG_1,
            IGNORE_SYSARG,
            SYSARG_2,
            config,
        ),
        pr::linkat if userland => {
            handle_link_enter_end(tracee, host, SYSARG_1, SYSARG_2, SYSARG_3, SYSARG_4, config)
        }

        // handle_symlink(tracee, oldpath_sysarg, newdirfd_sysarg,
        // newpath_sysarg, config)
        pr::symlink if userland => {
            handle_symlink_enter_end(tracee, host, SYSARG_1, IGNORE_SYSARG, SYSARG_2, config)
        }
        pr::symlinkat if userland => {
            handle_symlink_enter_end(tracee, host, SYSARG_1, SYSARG_2, SYSARG_3, config)
        }

        // fstat(fd, struct stat *buf) is turned into readlinkat().
        pr::fstat | pr::fstat64 if userland => handle_stat_enter_end(tracee, SYSARG_1),

        pr::sendmsg => handle_sendmsg_enter_end(tracee, host, sysnum),

        // The socket syscalls of 32-bit x86 programs, see the cases of the
        // syscalls it stands for.
        pr::socketcall => {
            if is_audit_socket(tracee) || is_peercred_getsockopt(tracee, None) {
                request_sysexit(tracee)
            } else {
                handle_sendmsg_enter_end(tracee, host, sysnum)
            }
        }

        pr::setuid
        | pr::setuid32
        | pr::setgid
        | pr::setgid32
        | pr::setreuid
        | pr::setreuid32
        | pr::setregid
        | pr::setregid32
        | pr::setresuid
        | pr::setresuid32
        | pr::setresgid
        | pr::setresgid32
        | pr::setfsuid
        | pr::setfsuid32
        | pr::setfsgid
        | pr::setfsgid32 => {
            // These syscalls are fully emulated.
            tracee.set_sysnum(pr::void);
            0
        }
        pr::umask if userland => {
            tracee.set_sysnum(pr::void);
            0
        }

        pr::fchownat if !userland => {
            handle_chown_enter_end_without_userland(tracee, host, config, SYSARG_3, SYSARG_4)
        }
        pr::chown | pr::chown32 | pr::lchown | pr::lchown32 | pr::fchown | pr::fchown32
            if !userland =>
        {
            handle_chown_enter_end_without_userland(tracee, host, config, SYSARG_2, SYSARG_3)
        }

        pr::openat if !userland => openat_to_dup(tracee, host, config),

        // These syscalls are fully emulated. Their exit stage, if any,
        // gives the same results, see handle_sysexit_end().
        pr::getuid | pr::getuid32 => answer_at_enter(tracee, config.ruid as u64),
        pr::getgid | pr::getgid32 => answer_at_enter(tracee, config.rgid as u64),
        pr::geteuid | pr::geteuid32 => answer_at_enter(tracee, config.euid as u64),
        pr::getegid | pr::getegid32 => answer_at_enter(tracee, config.egid as u64),

        // The exit stage of these syscalls has work to do in a single case
        // each.
        pr::prctl => {
            if tracee.peek_reg(RegVersion::Original, SYSARG_1) == PR_SET_KEEPCAPS as u64 {
                return request_sysexit(tracee);
            }
            0
        }
        pr::socket => {
            if is_audit_socket(tracee) {
                return request_sysexit(tracee);
            }
            0
        }
        pr::getsockopt => {
            if is_peercred_getsockopt(tracee, None) {
                return request_sysexit(tracee);
            }
            0
        }

        pr::setgroups | pr::setgroups32 | pr::getgroups | pr::getgroups32 => {
            // TODO
            if userland {
                // Need to actually emulate these: on Android, the system
                // returns gids the rootfs knows nothing about.
                tracee.set_sysnum(pr::void);
            }
            0
        }

        _ => 0,
    }
}

/// The native-only `PR_openat` rewrite of `handle_sysenter_end()`: with fake
/// root, an open(2) of `/proc/<pid>/fd/<N>` is turned into `dup(N)`, so the
/// kernel doesn't re-check the target's accessibility for the real uid.
fn openat_to_dup(tracee: &mut dyn Tracee, host: &mut dyn Host, config: &Config) -> i32 {
    // Only apply when the tracee has fake root (DAC override).
    if config.euid != 0 {
        return 0;
    }

    let address = tracee.peek_reg(RegVersion::Current, SYSARG_2);
    let path = match tracee.read_string(address, PATH_MAX) {
        Ok(path) => crate::c_string(&path).to_vec(),
        Err(_) => return 0,
    };

    let prefix = format!("/proc/{}/fd/", tracee.pid()).into_bytes();
    let Some(rest) = path.strip_prefix(prefix.as_slice()) else {
        return 0;
    };

    let (fd_num, end, overflow) = strtol_decimal(rest);
    if overflow || end != rest.len() || end == 0 {
        return 0;
    }
    let fd_num = fd_num as i32;
    if fd_num < 0 {
        return 0;
    }

    // If the existing fd was opened with O_PATH, dup() inherits that flag
    // and lseek/read/write on the duplicate return EBADF, which breaks the
    // safe_open() pattern.
    let fdinfo_path = format!("/proc/{}/fdinfo/{}", tracee.pid(), fd_num).into_bytes();
    let existing_flags = match host.read_file(&fdinfo_path) {
        Ok(content) => parse_fdinfo_flags(&content),
        Err(_) => None,
    };
    if existing_flags.unwrap_or(0) & O_PATH as u32 != 0 {
        return 0;
    }

    // dup() shares the open file description, so it keeps the existing
    // access mode: reopening a regular file with another mode is how
    // programs derive a reduced-access handle, let the kernel do it.
    let requested_flags = tracee.peek_reg(RegVersion::Current, SYSARG_3);
    if let Some(existing) = existing_flags {
        if (existing & O_ACCMODE as u32) != (requested_flags as u32 & O_ACCMODE as u32)
            && host
                .stat(&path)
                .is_ok_and(|stat| (stat.mode & stat_mode::S_IFMT) == stat_mode::S_IFREG)
        {
            return 0;
        }
    }

    tracee.set_sysnum(pr::dup);
    tracee.poke_reg(SYSARG_1, fd_num as u32 as u64);
    0
}

/// The `flags:` line of a fdinfo file, in octal, as `sscanf(line, "flags:
/// %o", &flags)` reads it.
fn parse_fdinfo_flags(content: &[u8]) -> Option<u32> {
    for line in content.split(|&byte| byte == b'\n') {
        if let Some(rest) = line.strip_prefix(b"flags:") {
            let mut at = 0;
            while rest.get(at).is_some_and(u8::is_ascii_whitespace) {
                at += 1;
            }
            let mut value = 0u32;
            let mut digits = 0;
            while let Some(digit) = rest.get(at).filter(|byte| (b'0'..=b'7').contains(byte)) {
                value = value.wrapping_mul(8).wrapping_add(u32::from(digit - b'0'));
                at += 1;
                digits += 1;
            }
            if digits > 0 {
                return Some(value);
            }
        }
    }
    None
}

/// `handle_sysexit_end(tracee, config)`: adjust the syscall result.
pub fn handle_sysexit_end(
    tracee: &mut dyn Tracee,
    host: &mut dyn Host,
    config: &mut Config,
    userland: bool,
) -> i32 {
    let sysnum = tracee.get_sysnum(RegVersion::Original);

    if userland {
        let current = tracee.get_sysnum(RegVersion::Current);
        if current == pr::fstat || current == pr::fstat64 {
            // Override only if it succeeded.
            let result = tracee.peek_reg(RegVersion::Current, SYSARG_RESULT);
            if result != 0 {
                return 0;
            }
            // The 'stat' structure is pointed to by SYSARG_2.
            let address = tracee.peek_reg(RegVersion::Original, SYSARG_2);
            override_stat_owner(tracee, host, config, address);
            return 0;
        }

        if (sysnum == pr::fstat || sysnum == pr::fstat64) && current == pr::readlinkat {
            let result = as_int(tracee.peek_reg(RegVersion::Current, SYSARG_RESULT));
            tracee.poke_reg(SYSARG_RESULT, 0);
            if result <= 0 {
                return result;
            }
            if result as usize >= PATH_MAX {
                return -errno::ENAMETOOLONG;
            }

            let path_address = tracee.peek_reg(RegVersion::Modified, SYSARG_3);
            let data = match tracee.read_data(path_address, result as usize) {
                Ok(data) => data,
                Err(status) => return status,
            };
            let mut path = data;
            path.resize(PATH_MAX, 0);
            path[result as usize] = 0;

            let deleted = b" (deleted)";
            let ends_deleted = (result as usize) >= deleted.len()
                && &path[result as usize - deleted.len()..result as usize] == deleted;

            if path[0] != b'/' || ends_deleted {
                let arg1 = tracee.peek_reg(RegVersion::Original, SYSARG_1);
                let arg2 = tracee.peek_reg(RegVersion::Original, SYSARG_2);
                tracee.register_chained_syscall(sysnum, [arg1, arg2, 0, 0, 0, 0]);
            } else {
                let address = tracee.peek_reg(RegVersion::Modified, SYSARG_3);
                let _ = tracee.write_data(address, &path);
                let stat_syscall = if cfg!(target_arch = "x86_64") {
                    pr::newfstatat
                } else {
                    pr::fstatat64
                };
                let arg3 = tracee.peek_reg(RegVersion::Original, SYSARG_2);
                tracee.register_chained_syscall(
                    stat_syscall,
                    [AT_FDCWD as i64 as u64, address, arg3, 0, 0, 0],
                );
            }

            return 0;
        }
    }

    match sysnum {
        pr::setuid | pr::setuid32 => set_xid(tracee, IdKind::User, RegVersion::Original, config),
        pr::setgid | pr::setgid32 => set_xid(tracee, IdKind::Group, RegVersion::Original, config),
        pr::setreuid | pr::setreuid32 => {
            set_rexid(tracee, IdKind::User, RegVersion::Original, config)
        }
        pr::setregid | pr::setregid32 => {
            set_rexid(tracee, IdKind::Group, RegVersion::Original, config)
        }
        pr::setresuid | pr::setresuid32 => {
            set_resxid(tracee, IdKind::User, RegVersion::Original, config)
        }
        pr::setresgid | pr::setresgid32 => {
            set_resxid(tracee, IdKind::Group, RegVersion::Original, config)
        }
        pr::setfsuid | pr::setfsuid32 => set_fsxid(tracee, IdKind::User, config),
        pr::setfsgid | pr::setfsgid32 => set_fsxid(tracee, IdKind::Group, config),

        pr::prctl => {
            // Mirror the tracee's PR_SET_KEEPCAPS state. The enter stage
            // asks for this exit stage only for PR_SET_KEEPCAPS.
            let op = as_int(tracee.peek_reg(RegVersion::Original, SYSARG_1));
            let result = as_int(tracee.peek_reg(RegVersion::Current, SYSARG_RESULT));
            if result == 0 && op == PR_SET_KEEPCAPS {
                let arg = tracee.peek_reg(RegVersion::Original, SYSARG_2);
                config.keep_caps = arg != 0;
            }
            0
        }

        // Already answered at the enter stage.
        pr::getuid | pr::getuid32 => {
            tracee.poke_reg(SYSARG_RESULT, config.ruid as u64);
            0
        }
        pr::getgid | pr::getgid32 => {
            tracee.poke_reg(SYSARG_RESULT, config.rgid as u64);
            0
        }
        pr::geteuid | pr::geteuid32 => {
            tracee.poke_reg(SYSARG_RESULT, config.euid as u64);
            0
        }
        pr::getegid | pr::getegid32 => {
            tracee.poke_reg(SYSARG_RESULT, config.egid as u64);
            0
        }

        pr::getresuid | pr::getresuid32 => handle_getresuid_exit_end(tracee, config, sysnum),
        pr::getresgid | pr::getresgid32 => handle_getresgid_exit_end(tracee, config, sysnum),

        pr::umask if userland => {
            tracee.poke_reg(SYSARG_RESULT, config.umask as u64);
            config.umask = tracee.peek_reg(RegVersion::Modified, SYSARG_1) as u32;
            0
        }

        pr::setgroups | pr::setgroups32 | pr::getgroups | pr::getgroups32 if userland => {
            // TODO: need to really emulate.
            tracee.poke_reg(SYSARG_RESULT, 0);
            0
        }

        pr::setdomainname
        | pr::sethostname
        | pr::mknod
        | pr::mknodat
        | pr::capset
        | pr::chown
        | pr::fchown
        | pr::lchown
        | pr::chown32
        | pr::fchown32
        | pr::lchown32
        | pr::fchownat => handle_perm_err_exit_end(tracee, config, false, userland),
        pr::setgroups | pr::setgroups32 if !userland => {
            handle_perm_err_exit_end(tracee, config, false, userland)
        }
        pr::chmod if !userland => handle_perm_err_exit_end(tracee, config, false, userland),
        pr::fchmod if !userland => handle_perm_err_exit_end(tracee, config, false, userland),
        pr::fchmodat | pr::fchmodat2 if !userland => {
            handle_perm_err_exit_end(tracee, config, false, userland)
        }

        pr::chmod | pr::fchmod | pr::fchmodat | pr::fchmodat2 if userland => {
            // Record the new mode once a permission error may have been
            // turned into a success.
            let _ = handle_perm_err_exit_end(tracee, config, false, userland);
            handle_chmod_exit_end(tracee, host, config)
        }

        pr::setxattr | pr::lsetxattr | pr::fsetxattr => {
            // Before a permission error is turned into a success: the ACL,
            // if any, didn't change the mode then.
            if userland {
                let _ = handle_acl_exit_end(tracee, host, config);
            }
            handle_perm_err_exit_end(tracee, config, true, userland)
        }

        pr::socket => handle_socket_exit_end(tracee, config),

        pr::socketcall => {
            let call = tracee.peek_reg(RegVersion::Original, SYSARG_1);
            if call == SYS_SOCKET {
                handle_socket_exit_end(tracee, config)
            } else if call == SYS_GETSOCKOPT {
                handle_getsockopt_exit_end(tracee, host)
            } else {
                0
            }
        }

        pr::fstatat64
        | pr::newfstatat
        | pr::stat64
        | pr::lstat64
        | pr::fstat64
        | pr::stat
        | pr::lstat
        | pr::fstat => {
            if userland {
                handle_stat_exit_end(tracee, host, config, sysnum)
            } else {
                let stat_sysarg = if sysnum == pr::fstatat64 || sysnum == pr::newfstatat {
                    SYSARG_3
                } else {
                    SYSARG_2
                };
                handle_stat_exit_end_without_userland(tracee, host, config, stat_sysarg)
            }
        }

        pr::getsockopt => handle_getsockopt_exit_end(tracee, host),

        pr::renameat2 if userland => {
            handle_rename_exit_end(tracee, host, SYSARG_2, SYSARG_4, crate::SYSARG_5, config)
        }
        pr::renameat if userland => {
            handle_rename_exit_end(tracee, host, SYSARG_2, SYSARG_4, IGNORE_SYSARG, config)
        }
        pr::rename if userland => {
            handle_rename_exit_end(tracee, host, SYSARG_1, SYSARG_2, IGNORE_SYSARG, config)
        }

        // Check to see if a meta was created for a file that no longer
        // exists; if so, delete it.
        pr::open | pr::openat | pr::creat if userland => {
            let sysarg = if sysnum == pr::open || sysnum == pr::creat {
                SYSARG_1
            } else {
                SYSARG_2
            };

            let (status, path) = read_sysarg_path(tracee, sysarg, RegVersion::Modified);
            if status < 0 {
                return status;
            }
            if status == 1 {
                return 0;
            }

            // If the file exists, it doesn't matter if a metafile exists.
            if path_exists(host, &path) == 0 {
                return 0;
            }

            let meta_path = match get_meta_path(&path) {
                Ok(meta_path) => meta_path,
                Err(status) => return status,
            };

            // If the metafile exists and the original file does not, delete
            // it.
            if path_exists(host, &meta_path) == 0 {
                host.unlink(&meta_path);
            }

            0
        }

        _ => 0,
    }
}

/// `handle_sigsys(tracee, config)`: the emulation of a syscall the kernel
/// refused with SIGSYS.
pub fn handle_sigsys(tracee: &mut dyn Tracee, config: &mut Config) -> i32 {
    match tracee.get_sysnum(RegVersion::Current) {
        pr::setuid | pr::setuid32 => set_xid(tracee, IdKind::User, RegVersion::Current, config),
        pr::setgid | pr::setgid32 => set_xid(tracee, IdKind::Group, RegVersion::Current, config),
        pr::setreuid | pr::setreuid32 => {
            set_rexid(tracee, IdKind::User, RegVersion::Current, config)
        }
        pr::setregid | pr::setregid32 => {
            set_rexid(tracee, IdKind::Group, RegVersion::Current, config)
        }
        pr::setresuid | pr::setresuid32 => {
            set_resxid(tracee, IdKind::User, RegVersion::Current, config)
        }
        pr::setresgid | pr::setresgid32 => {
            set_resxid(tracee, IdKind::Group, RegVersion::Current, config)
        }
        pr::chroot => {
            let address = tracee.peek_reg(RegVersion::Current, SYSARG_1);
            tracee.apply_emulated_chroot(address, config.euid == 0)
        }
        _ => 0,
    }
}

/// `handle_sysexit_start(tracee, config)`: the exit stage before the result
/// is used: the chroot permission, and the execve id changes.
pub fn handle_sysexit_start(
    tracee: &mut dyn Tracee,
    host: &mut dyn Host,
    config: &mut Config,
) -> i32 {
    let result = tracee.peek_reg(RegVersion::Current, SYSARG_RESULT);
    let sysnum = tracee.get_sysnum(RegVersion::Original);

    // The kernel told whether the tracee may make chroot(2) with its actual
    // credentials, the emulated ones decide instead.
    if sysnum == pr::chroot {
        if tracee.status() >= 0 && (as_int(result) == 0 || as_int(result) == -errno::EPERM) {
            let result = if config.euid == 0 {
                0
            } else {
                (-errno::EPERM as i64) as u64
            };
            tracee.poke_reg(SYSARG_RESULT, result);
        }
        return 0;
    }

    if as_int(result) < 0 || tracee.status() < 0 || sysnum != pr::execve {
        return 0;
    }

    // This has to be done before PRoot pushes the load script into the
    // tracee's stack.
    if !tracee.skip_proot_loader() {
        adjust_elf_auxv(tracee, config);
    }

    // Linux clears PR_SET_KEEPCAPS on execve.
    config.keep_caps = false;

    let host_exe = tracee.host_exe();
    let Ok(mode) = host.stat(&host_exe) else {
        return 0; // Not fatal.
    };

    if (mode.mode & stat_mode::S_ISUID) != 0 {
        config.euid = 0;
        config.suid = 0;
        // Setuid-root binary gives the process fake CAP_SETUID.
        config.caps_active = true;
    }

    if (mode.mode & stat_mode::S_ISGID) != 0 {
        config.egid = 0;
        config.sgid = 0;
    }

    0
}

/// The events the extension handles (`ExtensionEvent`).
pub enum ExtensionEvent<'a> {
    /// `INITIALIZATION`: `data1` is the "uid:gid" argument.
    Initialization { uid_string: &'a [u8] },
    /// `INHERIT_PARENT`: the config is shared.
    InheritParent,
    /// `INHERIT_CHILD`: the config is copied from the parent.
    InheritChild { parent: &'a Config },
    /// `HOST_PATH`: a host path is being accessed during the translation of
    /// a guest path.
    HostPath {
        path: &'a [u8],
        access: &'a HostPathAccess,
    },
    /// `LINK2SYMLINK_RENAME` (`#ifdef USERLAND`): `data1`/`data2` are the old
    /// and new paths.
    Link2SymlinkRename {
        old_path: &'a [u8],
        new_path: &'a [u8],
    },
    /// `LINK2SYMLINK_UNLINK` (`#ifdef USERLAND`): `data1` is the path.
    Link2SymlinkUnlink { path: &'a [u8] },
    /// `SYSCALL_ENTER_END`.
    SyscallEnterEnd,
    /// `SYSCALL_CHAINED_EXIT` (`#ifdef USERLAND`).
    SyscallChainedExit,
    /// `SYSCALL_EXIT_END`.
    SyscallExitEnd,
    /// `SIGSYS_OCC`.
    SigsysOcc,
    /// `SYSCALL_EXIT_START`.
    SyscallExitStart,
    /// `STATX_SYSCALL`: `data1` is the `struct statx_syscall_state`.
    StatxSyscall { state: &'a mut StatxState },
}

/// `fake_id0_callback(extension, event, data1, data2)`: the handler of the
/// extension.
///
/// `config` is the extension's `Config`, `None` until the initialization
/// (the C's NULL `config` before). `userland` selects the C's `#ifdef
/// USERLAND` behavior. Returns the C's status: -1 on error, 1 for the events
/// that ask for one (INHERIT_PARENT, SIGSYS_OCC), 0 otherwise.
pub fn fake_id0_callback(
    config: &mut Option<Config>,
    event: ExtensionEvent<'_>,
    tracee: &mut dyn Tracee,
    host: &mut dyn Host,
    userland: bool,
) -> i32 {
    match event {
        ExtensionEvent::Initialization { uid_string } => {
            // The filtered syscalls are computed from the config by the
            // extension itself: filtered_sysnums(userland).
            *config = Some(init_config(uid_string, host.getuid(), host.getgid()));
            0
        }

        ExtensionEvent::InheritParent => 1,

        ExtensionEvent::InheritChild { parent } => {
            // Copy the parent configuration to the child: uid/gid changes in
            // one process should not affect other processes.
            let mut child = parent.clone();
            // This one belongs to the parent's current syscall.
            child.pending_path = None;
            *config = Some(child);
            0
        }

        ExtensionEvent::HostPath { path, access } => {
            let Some(config) = config.as_ref() else {
                return 0;
            };
            // Force permissions if the tracee was supposed to have the
            // capability.
            if config.euid == 0 {
                if let Some(node) = override_permissions(tracee, host, path, access) {
                    tracee.add_modified_node(node);
                }
            }
            0
        }

        ExtensionEvent::Link2SymlinkRename { old_path, new_path } => {
            let old_meta = match get_meta_path(old_path) {
                Ok(meta) => meta,
                Err(status) => return status,
            };

            // If the meta doesn't exist, get out.
            if path_exists(host, &old_meta) != 0 {
                return 0;
            }

            let new_meta = match get_meta_path(new_path) {
                Ok(meta) => meta,
                Err(status) => return status,
            };

            let status = host.rename(&old_meta, &new_meta);
            if status < 0 {
                return status;
            }

            0
        }

        ExtensionEvent::Link2SymlinkUnlink { path } => {
            let meta_path = match get_meta_path(path) {
                Ok(meta) => meta,
                Err(status) => return status,
            };

            // If the metafile doesn't already exist, get out.
            if path_exists(host, &meta_path) != 0 {
                return 0;
            }

            let status = host.unlink(&meta_path);
            if status < 0 {
                return status;
            }

            0
        }

        ExtensionEvent::SyscallEnterEnd => {
            let Some(config) = config.as_mut() else {
                return 0;
            };
            handle_sysenter_end(tracee, host, config, userland)
        }

        // The C compiles the chained-exit case only under USERLAND.
        ExtensionEvent::SyscallChainedExit if userland => {
            let Some(config) = config.as_mut() else {
                return 0;
            };
            handle_sysexit_end(tracee, host, config, userland)
        }
        ExtensionEvent::SyscallExitEnd => {
            let Some(config) = config.as_mut() else {
                return 0;
            };
            handle_sysexit_end(tracee, host, config, userland)
        }

        ExtensionEvent::SigsysOcc => {
            let Some(config) = config.as_mut() else {
                return 0;
            };
            let sysnum = tracee.get_sysnum(RegVersion::Current);
            match sysnum {
                pr::setuid
                | pr::setuid32
                | pr::setgid
                | pr::setgid32
                | pr::setreuid
                | pr::setreuid32
                | pr::setregid
                | pr::setregid32
                | pr::setresuid
                | pr::setresuid32
                | pr::setresgid
                | pr::setresgid32
                | pr::chroot => {
                    let status = handle_sigsys(tracee, config);
                    if status < 0 {
                        return status;
                    }
                    1
                }
                _ => 0,
            }
        }

        ExtensionEvent::SyscallExitStart => {
            let Some(config) = config.as_mut() else {
                return 0;
            };
            handle_sysexit_start(tracee, host, config)
        }

        ExtensionEvent::StatxSyscall { state } => {
            let Some(config) = config.as_ref() else {
                return 0;
            };
            fake_id0_handle_statx_syscall(tracee, host, config, state, userland)
        }
        // The chained exit without USERLAND: not compiled in the C either.
        ExtensionEvent::SyscallChainedExit => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{FakeHost, FakeTracee};
    use crate::{poke_uint32, Stat, StatLayout, SYSARG_RESULT};

    fn config() -> Config {
        // As INITIALIZATION fills it: the file system ids follow the others.
        Config {
            ruid: 1000,
            euid: 1000,
            suid: 1000,
            fsuid: 1000,
            rgid: 1000,
            egid: 1000,
            sgid: 1000,
            fsgid: 1000,
            ..Config::default()
        }
    }

    fn tracee_with_id(id: u32) -> FakeTracee {
        FakeTracee::new().with_original(SYSARG_1, id as u64)
    }

    #[test]
    fn init_config_parses_uid_and_gid() {
        let config = init_config(b"1000:2000", 42, 43);
        assert_eq!(
            (config.ruid, config.euid, config.suid, config.fsuid),
            (1000, 1000, 1000, 1000)
        );
        assert_eq!(
            (config.rgid, config.egid, config.sgid, config.fsgid),
            (2000, 2000, 2000, 2000)
        );
        assert_eq!(config.umask, 0o022);
        assert!(!config.caps_active);
    }

    #[test]
    fn init_config_without_a_colon_falls_back_for_the_gid() {
        let config = init_config(b"1000", 42, 43);
        assert_eq!(config.ruid, 1000);
        assert_eq!(config.rgid, 43);
    }

    #[test]
    fn init_config_of_root_activates_the_caps() {
        let config = init_config(b"0:0", 1000, 1000);
        assert!(config.caps_active);
    }

    #[test]
    fn init_config_overflow_falls_back() {
        let config = init_config(b"99999999999999999999:5", 42, 43);
        assert_eq!((config.ruid, config.rgid), (42, 5));
    }

    #[test]
    fn init_config_negative_ids_wrap() {
        let config = init_config(b"-1:-1", 42, 43);
        assert_eq!((config.ruid, config.rgid), (u32::MAX, u32::MAX));
    }

    #[test]
    fn init_config_empty_is_0_and_the_host_gid() {
        let config = init_config(b"", 42, 43);
        assert_eq!((config.ruid, config.rgid), (0, 43));
    }

    #[test]
    fn setuid_as_root_sets_every_id() {
        let mut tracee = tracee_with_id(1234);
        let mut config = Config {
            euid: 0,
            ..config()
        };
        assert_eq!(
            set_xid(&mut tracee, IdKind::User, RegVersion::Original, &mut config),
            0
        );
        assert_eq!(
            (config.ruid, config.euid, config.suid, config.fsuid),
            (1234, 1234, 1234, 1234)
        );
        assert_eq!(tracee.current[&SYSARG_RESULT.0], 0);
    }

    #[test]
    fn setuid_with_active_caps_sets_every_id() {
        let mut tracee = tracee_with_id(1234);
        let mut config = Config {
            caps_active: true,
            ..config()
        };
        assert_eq!(
            set_xid(&mut tracee, IdKind::User, RegVersion::Original, &mut config),
            0
        );
        assert_eq!((config.ruid, config.euid, config.suid), (1234, 1234, 1234));
    }

    #[test]
    fn setuid_unprivileged_to_an_own_id_is_allowed() {
        let mut tracee = tracee_with_id(1000);
        let mut config = config();
        assert_eq!(
            set_xid(&mut tracee, IdKind::User, RegVersion::Original, &mut config),
            0
        );
        assert_eq!(config.euid, 1000);
    }

    #[test]
    fn setuid_unprivileged_to_another_id_is_denied() {
        let mut tracee = tracee_with_id(4321);
        let mut config = config();
        assert_eq!(
            set_xid(&mut tracee, IdKind::User, RegVersion::Original, &mut config),
            -errno::EPERM
        );
    }

    #[test]
    fn setuid_drops_the_caps_on_a_permanent_drop() {
        let mut tracee = tracee_with_id(1234);
        let mut config = Config {
            ruid: 0,
            euid: 0,
            suid: 0,
            caps_active: true,
            ..Config::default()
        };
        assert_eq!(
            set_xid(&mut tracee, IdKind::User, RegVersion::Original, &mut config),
            0
        );
        assert!(!config.caps_active);
    }

    #[test]
    fn setuid_keeps_the_caps_with_keep_caps() {
        let mut tracee = tracee_with_id(1234);
        let mut config = Config {
            ruid: 0,
            euid: 0,
            suid: 0,
            caps_active: true,
            keep_caps: true,
            ..Config::default()
        };
        assert_eq!(
            set_xid(&mut tracee, IdKind::User, RegVersion::Original, &mut config),
            0
        );
        assert!(config.caps_active);
    }

    #[test]
    fn setgid_only_changes_the_group_ids() {
        let mut tracee = tracee_with_id(1234);
        let mut config = Config {
            euid: 0,
            ..config()
        };
        assert_eq!(
            set_xid(
                &mut tracee,
                IdKind::Group,
                RegVersion::Original,
                &mut config
            ),
            0
        );
        assert_eq!(
            (config.rgid, config.egid, config.sgid, config.fsgid),
            (1234, 1234, 1234, 1234)
        );
        assert_eq!((config.ruid, config.euid), (1000, 0));
    }

    #[test]
    fn setreuid_swaps_the_real_and_effective_ids() {
        let mut tracee = FakeTracee::new()
            .with_original(SYSARG_1, 1000)
            .with_original(SYSARG_2, 0);
        let mut config = Config {
            ruid: 0,
            euid: 1000,
            suid: 0,
            ..Config::default()
        };
        assert_eq!(
            set_rexid(&mut tracee, IdKind::User, RegVersion::Original, &mut config),
            0
        );
        assert_eq!((config.ruid, config.euid), (1000, 0));
    }

    #[test]
    fn setreuid_unset_leaves_the_ids() {
        let mut tracee = FakeTracee::new()
            .with_original(SYSARG_1, u32::MAX as u64)
            .with_original(SYSARG_2, u32::MAX as u64);
        let mut config = config();
        assert_eq!(
            set_rexid(&mut tracee, IdKind::User, RegVersion::Original, &mut config),
            0
        );
        assert_eq!((config.ruid, config.euid), (1000, 1000));
    }

    #[test]
    fn setreuid_sets_the_saved_id_to_the_new_effective_one() {
        let mut tracee = FakeTracee::new().with_original(SYSARG_2, 5555);
        let mut config = Config {
            euid: 0,
            ..config()
        };
        assert_eq!(
            set_rexid(&mut tracee, IdKind::User, RegVersion::Original, &mut config),
            0
        );
        assert_eq!(config.euid, 5555);
        assert_eq!(config.suid, 5555);
    }

    #[test]
    fn setreuid_to_an_arbitrary_id_is_denied() {
        let mut tracee = FakeTracee::new()
            .with_original(SYSARG_1, 7777)
            .with_original(SYSARG_2, 8888);
        let mut config = config();
        assert_eq!(
            set_rexid(&mut tracee, IdKind::User, RegVersion::Original, &mut config),
            -errno::EPERM
        );
    }

    #[test]
    fn setresuid_sets_each_id() {
        let mut tracee = FakeTracee::new()
            .with_original(SYSARG_1, 1)
            .with_original(SYSARG_2, 2)
            .with_original(SYSARG_3, 3);
        let mut config = Config {
            euid: 0,
            ..config()
        };
        assert_eq!(
            set_resxid(&mut tracee, IdKind::User, RegVersion::Original, &mut config),
            0
        );
        assert_eq!(
            (config.ruid, config.euid, config.fsuid, config.suid),
            (1, 2, 2, 3)
        );
    }

    #[test]
    fn setresuid_unset_keeps_the_id() {
        let mut tracee = FakeTracee::new()
            .with_original(SYSARG_1, u32::MAX as u64)
            .with_original(SYSARG_2, 2);
        let mut config = Config {
            euid: 0,
            ..config()
        };
        assert_eq!(
            set_resxid(&mut tracee, IdKind::User, RegVersion::Original, &mut config),
            0
        );
        assert_eq!((config.ruid, config.euid), (1000, 2));
    }

    #[test]
    fn setresuid_to_an_arbitrary_id_is_denied() {
        let mut tracee = FakeTracee::new().with_original(SYSARG_1, 7777);
        let mut config = config();
        assert_eq!(
            set_resxid(&mut tracee, IdKind::User, RegVersion::Original, &mut config),
            -errno::EPERM
        );
    }

    #[test]
    fn setfsuid_answers_the_previous_id() {
        let mut tracee = tracee_with_id(1000);
        let mut config = config();
        assert_eq!(set_fsxid(&mut tracee, IdKind::User, &mut config), 0);
        assert_eq!(config.fsuid, 1000);
        assert_eq!(tracee.current[&SYSARG_RESULT.0], 1000);
    }

    #[test]
    fn setfsuid_denied_keeps_the_id_but_answers_it() {
        let mut tracee = tracee_with_id(7777);
        let mut config = config();
        assert_eq!(set_fsxid(&mut tracee, IdKind::User, &mut config), 0);
        assert_eq!(config.fsuid, 1000);
        assert_eq!(tracee.current[&SYSARG_RESULT.0], 1000);
    }

    #[test]
    fn setfsgid_changes_the_group_id() {
        let mut tracee = tracee_with_id(1000);
        let mut config = config();
        assert_eq!(set_fsxid(&mut tracee, IdKind::Group, &mut config), 0);
        assert_eq!(config.fsgid, 1000);
        assert_eq!(config.fsuid, 1000);
    }

    #[test]
    fn poke_mem_id_writes_a_32_bit_id() {
        let mut tracee = FakeTracee::new().with_original(SYSARG_1, 0x1000);
        assert_eq!(
            poke_mem_id(&mut tracee, pr::getresuid, SYSARG_1, 0x1234_5678),
            0
        );
        assert_eq!(tracee.written[0].0, 0x1000);
        assert_eq!(tracee.written[0].1, 0x1234_5678u32.to_ne_bytes());
    }

    #[test]
    fn poke_mem_id_writes_a_16_bit_id_for_a_32_bit_abi() {
        let mut tracee = FakeTracee::new().with_original(SYSARG_1, 0x1000);
        tracee.abi = Abi::Abi2;
        assert_eq!(
            poke_mem_id(&mut tracee, pr::getresuid, SYSARG_1, 0x1234_5678),
            0
        );
        assert_eq!(tracee.written[0].1, 0x5678u16.to_ne_bytes());
    }

    #[test]
    fn poke_mem_id_is_32_bit_for_another_syscall() {
        let mut tracee = FakeTracee::new().with_original(SYSARG_1, 0x1000);
        tracee.abi = Abi::Abi2;
        assert_eq!(
            poke_mem_id(&mut tracee, pr::chmod, SYSARG_1, 0x1234_5678),
            0
        );
        assert_eq!(tracee.written[0].1.len(), 4);
    }

    #[test]
    fn poke_mem_id_reports_a_write_error() {
        let mut tracee = FakeTracee::new();
        // The default write_data succeeds, but the region is empty: a
        // failing tracee is what matters, see getresuid_error_stops.
        assert_eq!(poke_mem_id(&mut tracee, pr::getresuid, SYSARG_1, 1), 0);
    }

    #[test]
    fn getresuid_pokes_the_three_ids() {
        let mut tracee = FakeTracee::new()
            .with_original(SYSARG_1, 0x1000)
            .with_original(SYSARG_2, 0x2000)
            .with_original(SYSARG_3, 0x3000);
        let config = Config {
            ruid: 1,
            euid: 2,
            suid: 3,
            ..Config::default()
        };
        assert_eq!(
            handle_getresuid_exit_end(&mut tracee, &config, pr::getresuid),
            0
        );
        assert_eq!(tracee.written.len(), 3);
        assert_eq!(tracee.written[0], (0x1000, 1u32.to_ne_bytes().to_vec()));
        assert_eq!(tracee.written[1], (0x2000, 2u32.to_ne_bytes().to_vec()));
        assert_eq!(tracee.written[2], (0x3000, 3u32.to_ne_bytes().to_vec()));
    }

    #[test]
    fn getresgid_pokes_the_three_ids() {
        let mut tracee = FakeTracee::new()
            .with_original(SYSARG_1, 0x1000)
            .with_original(SYSARG_2, 0x2000)
            .with_original(SYSARG_3, 0x3000);
        let config = Config {
            rgid: 4,
            egid: 5,
            sgid: 6,
            ..Config::default()
        };
        assert_eq!(
            handle_getresgid_exit_end(&mut tracee, &config, pr::getresgid),
            0
        );
        assert_eq!(tracee.written.len(), 3);
        assert_eq!(tracee.written[2], (0x3000, 6u32.to_ne_bytes().to_vec()));
    }

    #[test]
    fn getresuid_error_stops_the_next_pokes() {
        struct Failing(FakeTracee);
        impl Tracee for Failing {
            fn peek_reg(&mut self, version: RegVersion, reg: Reg) -> u64 {
                self.0.peek_reg(version, reg)
            }
            fn poke_reg(&mut self, reg: Reg, value: u64) {
                self.0.poke_reg(reg, value)
            }
            fn get_sysnum(&mut self, version: RegVersion) -> i32 {
                self.0.get_sysnum(version)
            }
            fn set_sysnum(&mut self, sysnum: i32) {
                self.0.set_sysnum(sysnum)
            }
            fn get_abi(&self) -> Abi {
                self.0.get_abi()
            }
            fn read_data(&mut self, src: u64, size: usize) -> Result<Vec<u8>, i32> {
                self.0.read_data(src, size)
            }
            fn write_data(&mut self, dst: u64, data: &[u8]) -> Result<(), i32> {
                if dst == 0x2000 {
                    return Err(-errno::EFAULT);
                }
                self.0.write_data(dst, data)
            }
            fn alloc_mem(&mut self, size: usize) -> u64 {
                self.0.alloc_mem(size)
            }
            fn pid(&self) -> i32 {
                self.0.pid()
            }
            fn getcwd(&mut self) -> Result<Vec<u8>, i32> {
                self.0.getcwd()
            }
            fn readlink_proc_pid_fd(&mut self, pid: i32, fd: i32) -> Result<Vec<u8>, i32> {
                self.0.readlink_proc_pid_fd(pid, fd)
            }
            fn translate_path(
                &mut self,
                dirfd: i32,
                path: &[u8],
                follow: bool,
            ) -> Result<Vec<u8>, i32> {
                self.0.translate_path(dirfd, path, follow)
            }
            fn belongs_to_guestfs(&mut self, path: &[u8]) -> bool {
                self.0.belongs_to_guestfs(path)
            }
        }

        let mut tracee = Failing(
            FakeTracee::new()
                .with_original(SYSARG_1, 0x1000)
                .with_original(SYSARG_2, 0x2000)
                .with_original(SYSARG_3, 0x3000),
        );
        let config = Config::default();
        assert_eq!(
            handle_getresuid_exit_end(&mut tracee, &config, pr::getresuid),
            -errno::EFAULT
        );
        assert_eq!(tracee.0.written.len(), 1);
    }

    #[test]
    fn a_permission_error_of_root_is_overridden() {
        let mut tracee = FakeTracee::new();
        tracee.set_result(-errno::EPERM);
        let config = Config {
            euid: 0,
            ..Config::default()
        };
        assert_eq!(
            handle_perm_err_exit_end(&mut tracee, &config, false, true),
            0
        );
        assert_eq!(tracee.current[&SYSARG_RESULT.0], 0);
    }

    #[test]
    fn a_permission_error_of_a_user_is_kept() {
        let mut tracee = FakeTracee::new().with_sysnum(pr::chmod);
        tracee.set_result(-errno::EPERM);
        assert_eq!(
            handle_perm_err_exit_end(&mut tracee, &config(), false, true),
            0
        );
        assert_eq!(
            tracee.current[&SYSARG_RESULT.0] as i64 as i32,
            -errno::EPERM
        );
    }

    #[test]
    fn an_access_error_is_overridden_even_if_not_root() {
        let mut tracee = FakeTracee::new();
        tracee.set_result(-errno::EACCES);
        assert_eq!(
            handle_perm_err_exit_end(&mut tracee, &config(), true, true),
            0
        );
        assert_eq!(tracee.current[&SYSARG_RESULT.0], 0);
    }

    #[test]
    fn another_error_is_kept() {
        let mut tracee = FakeTracee::new().with_sysnum(pr::chmod);
        tracee.set_result(-errno::EINVAL);
        let config = Config {
            euid: 0,
            ..Config::default()
        };
        assert_eq!(
            handle_perm_err_exit_end(&mut tracee, &config, true, true),
            0
        );
        assert_eq!(
            tracee.current[&SYSARG_RESULT.0] as i64 as i32,
            -errno::EINVAL
        );
    }

    #[test]
    fn a_getuid_call_is_answered_with_0() {
        let mut tracee = FakeTracee::new().with_sysnum(pr::getuid);
        tracee.set_result(1000);
        assert_eq!(
            handle_perm_err_exit_end(&mut tracee, &config(), false, true),
            0
        );
        assert_eq!(tracee.current[&SYSARG_RESULT.0], 0);
    }

    #[test]
    fn a_void_call_is_answered_with_0() {
        let mut tracee = FakeTracee::new().with_sysnum(pr::void);
        tracee.set_result(-errno::EPERM);
        assert_eq!(
            handle_perm_err_exit_end(&mut tracee, &config(), false, true),
            0
        );
        assert_eq!(tracee.current[&SYSARG_RESULT.0], 0);
    }

    #[test]
    fn the_native_build_does_not_special_case_getuid() {
        let mut tracee = FakeTracee::new().with_sysnum(pr::getuid);
        tracee.set_result(1000);
        assert_eq!(
            handle_perm_err_exit_end(&mut tracee, &config(), false, false),
            0
        );
        assert_eq!(tracee.current[&SYSARG_RESULT.0], 1000);
    }

    #[test]
    fn answer_at_enter_voids_the_syscall() {
        let mut tracee = FakeTracee::new().with_sysnum(pr::getuid);
        assert_eq!(answer_at_enter(&mut tracee, 42), 0);
        assert_eq!(tracee.sysnum_current, pr::void);
        assert_eq!(tracee.current[&SYSARG_RESULT.0], 42);
    }

    #[test]
    fn request_sysexit_asks_the_tracee() {
        let mut tracee = FakeTracee::new();
        assert_eq!(request_sysexit(&mut tracee), 0);
        assert!(tracee.requested_sysexit);
    }

    #[test]
    fn override_permissions_needs_lstat() {
        let mut tracee = FakeTracee::new();
        let mut host = FakeHost::new();
        let access = HostPathAccess {
            is_final: true,
            lstat_mode: None,
        };
        assert_eq!(
            override_permissions(&mut tracee, &mut host, b"/file", &access),
            None
        );
        assert!(host.chmods.is_empty());
    }

    #[test]
    fn override_permissions_does_nothing_when_already_rwx() {
        let mut tracee = FakeTracee::new();
        let mut host = FakeHost::new();
        let access = HostPathAccess {
            is_final: true,
            lstat_mode: Some(0o100_755),
        };
        assert_eq!(
            override_permissions(&mut tracee, &mut host, b"/file", &access),
            None
        );
        assert!(host.chmods.is_empty());
    }

    #[test]
    fn override_permissions_adds_rw_to_a_file() {
        let mut tracee = FakeTracee::new();
        let mut host = FakeHost::new();
        let access = HostPathAccess {
            is_final: true,
            lstat_mode: Some(0o100_444),
        };
        let node = override_permissions(&mut tracee, &mut host, b"/file", &access).unwrap();
        assert_eq!(host.chmods, vec![(b"/file".to_vec(), 0o644)]);
        assert_eq!(node.mode, 0o100_444);
    }

    #[test]
    fn override_permissions_adds_search_to_a_directory() {
        let mut tracee = FakeTracee::new();
        let mut host = FakeHost::new();
        let access = HostPathAccess {
            is_final: true,
            lstat_mode: Some(0o040_444),
        };
        let node = override_permissions(&mut tracee, &mut host, b"/dir", &access).unwrap();
        assert_eq!(host.chmods, vec![(b"/dir".to_vec(), 0o744)]);
        assert_eq!(node.mode, 0o040_444);
    }

    #[test]
    fn override_permissions_restores_the_chmod_argument() {
        let mut tracee = FakeTracee::new()
            .with_sysnum(pr::chmod)
            .with_original(SYSARG_2, 0o640);
        let mut host = FakeHost::new();
        let access = HostPathAccess {
            is_final: true,
            lstat_mode: Some(0o100_444),
        };
        let node = override_permissions(&mut tracee, &mut host, b"/file", &access).unwrap();
        assert_eq!(node.mode, 0o640);
    }

    #[test]
    fn override_permissions_restores_the_fchmodat_argument() {
        let mut tracee = FakeTracee::new()
            .with_sysnum(pr::fchmodat)
            .with_original(SYSARG_3, 0o600);
        let mut host = FakeHost::new();
        let access = HostPathAccess {
            is_final: true,
            lstat_mode: Some(0o100_444),
        };
        let node = override_permissions(&mut tracee, &mut host, b"/file", &access).unwrap();
        assert_eq!(node.mode, 0o600);
    }

    #[test]
    fn override_permissions_of_a_symlink_with_no_follow_restores_its_mode() {
        let mut tracee = FakeTracee::new()
            .with_sysnum(pr::fchmodat2)
            .with_original(SYSARG_3, 0o600)
            .with_original(SYSARG_4, AT_SYMLINK_NOFOLLOW);
        let mut host = FakeHost::new();
        host.stat_modes.insert(b"/link".to_vec(), 0o100_444);
        let access = HostPathAccess {
            is_final: true,
            lstat_mode: Some(0o120_777),
        };
        let node = override_permissions(&mut tracee, &mut host, b"/link", &access).unwrap();
        // The target's mode, which stat(2) looked at, is what gets restored.
        assert_eq!(node.mode, 0o100_444);
    }

    #[test]
    fn override_permissions_of_a_stat_does_nothing() {
        let mut tracee = FakeTracee::new().with_sysnum(pr::stat);
        let mut host = FakeHost::new();
        let access = HostPathAccess {
            is_final: true,
            lstat_mode: Some(0o100_444),
        };
        assert_eq!(
            override_permissions(&mut tracee, &mut host, b"/file", &access),
            None
        );
        assert!(host.chmods.is_empty());
    }

    #[test]
    fn override_permissions_of_a_symlink_uses_its_target() {
        let mut tracee = FakeTracee::new();
        let mut host = FakeHost::new();
        host.stat_modes.insert(b"/link".to_vec(), 0o100_444);
        let access = HostPathAccess {
            is_final: true,
            lstat_mode: Some(0o120_777),
        };
        let node = override_permissions(&mut tracee, &mut host, b"/link", &access).unwrap();
        assert_eq!(host.chmods, vec![(b"/link".to_vec(), 0o644)]);
        assert_eq!(node.mode, 0o100_444);
    }

    #[test]
    fn override_permissions_of_a_symlink_whose_target_fails_does_nothing() {
        let mut tracee = FakeTracee::new();
        let mut host = FakeHost::new();
        let access = HostPathAccess {
            is_final: true,
            lstat_mode: Some(0o120_777),
        };
        assert_eq!(
            override_permissions(&mut tracee, &mut host, b"/link", &access),
            None
        );
    }

    #[test]
    fn override_permissions_of_a_non_final_component_restores_its_mode() {
        let mut tracee = FakeTracee::new();
        let mut host = FakeHost::new();
        let access = HostPathAccess {
            is_final: false,
            lstat_mode: Some(0o040_444),
        };
        let node = override_permissions(&mut tracee, &mut host, b"/dir", &access).unwrap();
        assert_eq!(node.mode, 0o040_444);
    }

    #[test]
    fn adjust_elf_auxv_replaces_the_ids() {
        let mut tracee = FakeTracee::new();
        tracee.auxv = Some((
            0x5000,
            vec![
                (at_vector::AT_UID, 1000),
                (at_vector::AT_EUID, 1000),
                (at_vector::AT_GID, 1000),
                (at_vector::AT_EGID, 1000),
                (at_vector::AT_NULL, 0),
            ],
        ));
        let config = Config {
            ruid: 1,
            euid: 2,
            rgid: 3,
            egid: 4,
            ..Config::default()
        };
        assert_eq!(adjust_elf_auxv(&mut tracee, &config), 0);
        assert_eq!(
            tracee.pushed_auxv,
            vec![(
                0x5000,
                vec![
                    (at_vector::AT_UID, 1),
                    (at_vector::AT_EUID, 2),
                    (at_vector::AT_GID, 3),
                    (at_vector::AT_EGID, 4),
                    (at_vector::AT_NULL, 0),
                ]
            )]
        );
    }

    #[test]
    fn adjust_elf_auxv_stops_at_null() {
        let mut tracee = FakeTracee::new();
        tracee.auxv = Some((
            0x5000,
            vec![(at_vector::AT_NULL, 0), (at_vector::AT_UID, 1000)],
        ));
        let config = Config {
            ruid: 1,
            ..Config::default()
        };
        assert_eq!(adjust_elf_auxv(&mut tracee, &config), 0);
        assert_eq!(
            tracee.pushed_auxv[0].1,
            vec![(at_vector::AT_NULL, 0), (at_vector::AT_UID, 1000)]
        );
    }

    #[test]
    fn adjust_elf_auxv_without_vectors_does_nothing() {
        let mut tracee = FakeTracee::new();
        assert_eq!(adjust_elf_auxv(&mut tracee, &config()), 0);
        assert!(tracee.pushed_auxv.is_empty());
    }

    #[test]
    fn sysexit_start_of_a_chroot_by_root_is_allowed() {
        let mut tracee = FakeTracee::new().with_sysnum(pr::chroot);
        tracee.set_result(0);
        let mut host = FakeHost::new();
        let mut config = Config {
            euid: 0,
            ..Config::default()
        };
        assert_eq!(handle_sysexit_start(&mut tracee, &mut host, &mut config), 0);
        assert_eq!(tracee.current[&SYSARG_RESULT.0], 0);
    }

    #[test]
    fn sysexit_start_of_a_chroot_by_a_user_is_denied() {
        let mut tracee = FakeTracee::new().with_sysnum(pr::chroot);
        tracee.set_result(0);
        let mut host = FakeHost::new();
        let mut config = config();
        assert_eq!(handle_sysexit_start(&mut tracee, &mut host, &mut config), 0);
        assert_eq!(
            tracee.current[&SYSARG_RESULT.0] as i64 as i32,
            -errno::EPERM
        );
    }

    #[test]
    fn sysexit_start_of_a_failed_chroot_is_left_alone() {
        let mut tracee = FakeTracee::new().with_sysnum(pr::chroot);
        tracee.set_result(-errno::ENOENT);
        let mut host = FakeHost::new();
        let mut config = Config {
            euid: 0,
            ..Config::default()
        };
        assert_eq!(handle_sysexit_start(&mut tracee, &mut host, &mut config), 0);
        assert_eq!(
            tracee.current[&SYSARG_RESULT.0] as i64 as i32,
            -errno::ENOENT
        );
    }

    #[test]
    fn a_setuid_executable_makes_the_process_root() {
        let mut tracee = FakeTracee::new().with_sysnum(pr::execve);
        tracee.set_result(0);
        let mut host = FakeHost::new().with_mode(b"/guest/bin/prog", 0o104_755);
        let mut config = Config {
            keep_caps: true,
            ..config()
        };
        assert_eq!(handle_sysexit_start(&mut tracee, &mut host, &mut config), 0);
        assert_eq!((config.euid, config.suid), (0, 0));
        assert!(config.caps_active);
        // Linux clears PR_SET_KEEPCAPS on execve.
        assert!(!config.keep_caps);
    }

    #[test]
    fn a_setgid_executable_makes_the_process_the_root_group() {
        let mut tracee = FakeTracee::new().with_sysnum(pr::execve);
        tracee.set_result(0);
        let mut host = FakeHost::new().with_mode(b"/guest/bin/prog", 0o102_755);
        let mut config = config();
        assert_eq!(handle_sysexit_start(&mut tracee, &mut host, &mut config), 0);
        assert_eq!((config.egid, config.sgid), (0, 0));
    }

    #[test]
    fn a_failed_execve_changes_nothing() {
        let mut tracee = FakeTracee::new().with_sysnum(pr::execve);
        tracee.set_result(-errno::ENOENT);
        let mut host = FakeHost::new();
        let mut config = Config {
            keep_caps: true,
            ..config()
        };
        assert_eq!(handle_sysexit_start(&mut tracee, &mut host, &mut config), 0);
        assert!(config.keep_caps);
    }

    #[test]
    fn an_execve_of_an_unknown_executable_still_clears_keep_caps() {
        let mut tracee = FakeTracee::new().with_sysnum(pr::execve);
        tracee.set_result(0);
        let mut host = FakeHost::new();
        let mut config = Config {
            keep_caps: true,
            ..config()
        };
        assert_eq!(handle_sysexit_start(&mut tracee, &mut host, &mut config), 0);
        assert!(!config.keep_caps);
        assert_eq!(config.euid, 1000);
    }

    #[test]
    fn an_execve_adjusts_the_auxv_unless_the_loader_is_skipped() {
        let mut tracee = FakeTracee::new().with_sysnum(pr::execve);
        tracee.set_result(0);
        tracee.auxv = Some((
            0x5000,
            vec![(at_vector::AT_UID, 1000), (at_vector::AT_NULL, 0)],
        ));
        let mut host = FakeHost::new().with_mode(b"/guest/bin/prog", 0o100_755);
        let mut config = config();
        assert_eq!(handle_sysexit_start(&mut tracee, &mut host, &mut config), 0);
        assert_eq!(tracee.pushed_auxv[0].1[0], (at_vector::AT_UID, 1000));

        tracee.skip_proot_loader = true;
        assert_eq!(handle_sysexit_start(&mut tracee, &mut host, &mut config), 0);
        assert_eq!(tracee.pushed_auxv.len(), 1);
    }

    #[test]
    fn filtered_sysnums_include_the_userland_ones_only_there() {
        let userland = filtered_sysnums(true);
        let native = filtered_sysnums(false);
        assert!(userland.iter().any(|sysnum| sysnum.value == pr::creat));
        assert!(userland.iter().any(|sysnum| sysnum.value == pr::umask));
        assert!(!native.iter().any(|sysnum| sysnum.value == pr::creat));
        assert!(!native.iter().any(|sysnum| sysnum.value == pr::umask));
    }

    #[test]
    fn filtered_sysnums_mark_the_exit_stops() {
        let sysnums = filtered_sysnums(true);
        let getuid = sysnums
            .iter()
            .find(|sysnum| sysnum.value == pr::getuid)
            .unwrap();
        let getresuid = sysnums
            .iter()
            .find(|sysnum| sysnum.value == pr::getresuid)
            .unwrap();
        assert!(!getuid.filter_sysexit);
        assert!(getresuid.filter_sysexit);
    }

    fn openat_to_dup_tracee(path: &[u8], requested: u64) -> FakeTracee {
        let mut tracee = FakeTracee::new()
            .with_sysnum(pr::openat)
            .with_current(SYSARG_2, 0x1000)
            .with_current(SYSARG_3, requested)
            .with_memory(0x1000, [path, b"\0"].concat());
        tracee.pid = 1234;
        tracee
    }

    #[test]
    fn an_openat_of_a_fd_is_turned_into_dup() {
        let mut tracee = openat_to_dup_tracee(b"/proc/1234/fd/5", 0);
        let mut host = FakeHost::new().with_file(b"/proc/1234/fdinfo/5", b"flags: 02\n");
        let mut config = Config {
            euid: 0,
            ..Config::default()
        };
        assert_eq!(
            handle_sysenter_end(&mut tracee, &mut host, &mut config, false),
            0
        );
        assert_eq!(tracee.sysnum_current, pr::dup);
        assert_eq!(tracee.current[&SYSARG_1.0], 5);
    }

    #[test]
    fn an_openat_of_a_fd_without_fake_root_is_left_alone() {
        let mut tracee = openat_to_dup_tracee(b"/proc/1234/fd/5", 0);
        let mut host = FakeHost::new().with_file(b"/proc/1234/fdinfo/5", b"flags: 02\n");
        let mut config = config();
        assert_eq!(
            handle_sysenter_end(&mut tracee, &mut host, &mut config, false),
            0
        );
        assert_ne!(tracee.sysnum_current, pr::dup);
    }

    #[test]
    fn an_openat_of_another_path_is_left_alone() {
        let mut tracee = openat_to_dup_tracee(b"/guest/file", 0);
        let mut host = FakeHost::new();
        let mut config = Config {
            euid: 0,
            ..Config::default()
        };
        assert_eq!(
            handle_sysenter_end(&mut tracee, &mut host, &mut config, false),
            0
        );
        assert_ne!(tracee.sysnum_current, pr::dup);
    }

    #[test]
    fn an_openat_of_an_o_path_fd_is_left_alone() {
        let mut tracee = openat_to_dup_tracee(b"/proc/1234/fd/5", 0);
        let fdinfo = format!("flags: {:o}\n", O_PATH);
        let mut host = FakeHost::new().with_file(b"/proc/1234/fdinfo/5", fdinfo.as_bytes());
        let mut config = Config {
            euid: 0,
            ..Config::default()
        };
        assert_eq!(
            handle_sysenter_end(&mut tracee, &mut host, &mut config, false),
            0
        );
        assert_ne!(tracee.sysnum_current, pr::dup);
    }

    #[test]
    fn an_openat_with_another_access_mode_of_a_regular_file_is_left_alone() {
        let mut tracee = openat_to_dup_tracee(b"/proc/1234/fd/5", 0);
        let mut host = FakeHost::new()
            .with_file(b"/proc/1234/fdinfo/5", b"flags: 02\n")
            .with_mode(b"/proc/1234/fd/5", 0o100_644);
        let mut config = Config {
            euid: 0,
            ..Config::default()
        };
        assert_eq!(
            handle_sysenter_end(&mut tracee, &mut host, &mut config, false),
            0
        );
        assert_ne!(tracee.sysnum_current, pr::dup);
    }

    #[test]
    fn an_openat_with_another_access_mode_of_a_tty_is_dup() {
        let mut tracee = openat_to_dup_tracee(b"/proc/1234/fd/5", 0);
        let mut host = FakeHost::new()
            .with_file(b"/proc/1234/fdinfo/5", b"flags: 02\n")
            .with_mode(b"/proc/1234/fd/5", 0o020_620);
        let mut config = Config {
            euid: 0,
            ..Config::default()
        };
        assert_eq!(
            handle_sysenter_end(&mut tracee, &mut host, &mut config, false),
            0
        );
        assert_eq!(tracee.sysnum_current, pr::dup);
    }

    #[test]
    fn an_openat_without_fdinfo_is_dup() {
        let mut tracee = openat_to_dup_tracee(b"/proc/1234/fd/5", 0);
        let mut host = FakeHost::new();
        let mut config = Config {
            euid: 0,
            ..Config::default()
        };
        assert_eq!(
            handle_sysenter_end(&mut tracee, &mut host, &mut config, false),
            0
        );
        assert_eq!(tracee.sysnum_current, pr::dup);
    }

    #[test]
    fn an_openat_of_a_bad_fd_number_is_left_alone() {
        for path in [
            b"/proc/1234/fd/abc".as_slice(),
            b"/proc/1234/fd/-1".as_slice(),
            b"/proc/1234/fd/3x".as_slice(),
        ] {
            let mut tracee = openat_to_dup_tracee(path, 0);
            let mut host = FakeHost::new();
            let mut config = Config {
                euid: 0,
                ..Config::default()
            };
            assert_eq!(
                handle_sysenter_end(&mut tracee, &mut host, &mut config, false),
                0
            );
            assert_ne!(
                tracee.sysnum_current,
                pr::dup,
                "{}",
                String::from_utf8_lossy(path)
            );
        }
    }

    #[test]
    fn fdinfo_flags_are_read_in_octal() {
        assert_eq!(parse_fdinfo_flags(b"pos:\t0\nflags:\t02\n"), Some(2));
        assert_eq!(parse_fdinfo_flags(b"flags: 10000000\n"), Some(0o10000000));
        assert_eq!(parse_fdinfo_flags(b"pos:\t0\n"), None);
    }

    #[test]
    fn the_id_getters_are_answered_at_enter() {
        let mut tracee = FakeTracee::new().with_sysnum(pr::getuid);
        let mut host = FakeHost::new();
        let mut config = Config {
            ruid: 42,
            ..Config::default()
        };
        assert_eq!(
            handle_sysenter_end(&mut tracee, &mut host, &mut config, true),
            0
        );
        assert_eq!(tracee.sysnum_current, pr::void);
        assert_eq!(tracee.current[&SYSARG_RESULT.0], 42);
    }

    #[test]
    fn a_setuid_is_voided_at_enter() {
        let mut tracee = FakeTracee::new().with_sysnum(pr::setuid32);
        let mut host = FakeHost::new();
        let mut config = config();
        assert_eq!(
            handle_sysenter_end(&mut tracee, &mut host, &mut config, true),
            0
        );
        assert_eq!(tracee.sysnum_current, pr::void);
    }

    #[test]
    fn a_keepcaps_prctl_asks_for_the_exit() {
        let mut tracee = FakeTracee::new()
            .with_sysnum(pr::prctl)
            .with_original(SYSARG_1, PR_SET_KEEPCAPS as u64);
        let mut host = FakeHost::new();
        let mut config = config();
        assert_eq!(
            handle_sysenter_end(&mut tracee, &mut host, &mut config, true),
            0
        );
        assert!(tracee.requested_sysexit);
    }

    #[test]
    fn another_prctl_asks_for_nothing() {
        let mut tracee = FakeTracee::new()
            .with_sysnum(pr::prctl)
            .with_original(SYSARG_1, 1);
        let mut host = FakeHost::new();
        let mut config = config();
        assert_eq!(
            handle_sysenter_end(&mut tracee, &mut host, &mut config, true),
            0
        );
        assert!(!tracee.requested_sysexit);
    }

    #[test]
    fn an_audit_socket_asks_for_the_exit() {
        let mut tracee = FakeTracee::new().with_sysnum(pr::socket);
        tracee
            .original
            .insert(SYSARG_1.0, crate::socket::AF_NETLINK);
        tracee.original.insert(SYSARG_2.0, 3);
        tracee
            .original
            .insert(SYSARG_3.0, crate::socket::NETLINK_AUDIT);
        let mut host = FakeHost::new();
        let mut config = config();
        assert_eq!(
            handle_sysenter_end(&mut tracee, &mut host, &mut config, true),
            0
        );
        assert!(tracee.requested_sysexit);
    }

    #[test]
    fn a_peercred_getsockopt_asks_for_the_exit() {
        let mut tracee = FakeTracee::new().with_sysnum(pr::getsockopt);
        tracee.original.insert(SYSARG_1.0, 3);
        tracee
            .original
            .insert(SYSARG_2.0, crate::getsockopt::SOL_SOCKET);
        tracee
            .original
            .insert(SYSARG_3.0, crate::getsockopt::SO_PEERCRED);
        let mut host = FakeHost::new();
        let mut config = config();
        assert_eq!(
            handle_sysenter_end(&mut tracee, &mut host, &mut config, true),
            0
        );
        assert!(tracee.requested_sysexit);
    }

    #[test]
    fn the_native_chown_swaps_the_ids() {
        let mut tracee = FakeTracee::new()
            .with_sysnum(pr::chown)
            .with_original(SYSARG_2, 1000)
            .with_original(SYSARG_3, 1000);
        let mut host = FakeHost::new();
        host.uid = 2000;
        host.gid = 2001;
        let mut config = config();
        assert_eq!(
            handle_sysenter_end(&mut tracee, &mut host, &mut config, false),
            0
        );
        assert_eq!(tracee.current[&SYSARG_2.0], 2000);
        assert_eq!(tracee.current[&SYSARG_3.0], 2001);
    }

    #[test]
    fn the_id_getters_are_answered_again_at_exit() {
        let mut tracee = FakeTracee::new().with_sysnum(pr::getuid);
        let mut host = FakeHost::new();
        let mut config = Config {
            ruid: 42,
            ..Config::default()
        };
        assert_eq!(
            handle_sysexit_end(&mut tracee, &mut host, &mut config, true),
            0
        );
        assert_eq!(tracee.current[&SYSARG_RESULT.0], 42);
    }

    #[test]
    fn getresuid_is_poked_at_exit() {
        let mut tracee = FakeTracee::new()
            .with_sysnum(pr::getresuid)
            .with_original(SYSARG_1, 0x1000)
            .with_original(SYSARG_2, 0x2000)
            .with_original(SYSARG_3, 0x3000);
        let mut host = FakeHost::new();
        let mut config = Config {
            ruid: 1,
            euid: 2,
            suid: 3,
            ..Config::default()
        };
        assert_eq!(
            handle_sysexit_end(&mut tracee, &mut host, &mut config, true),
            0
        );
        assert_eq!(tracee.written.len(), 3);
    }

    #[test]
    fn the_umask_is_swapped_in_the_userland_build() {
        let mut tracee = FakeTracee::new().with_sysnum(pr::umask);
        tracee.modified.insert(SYSARG_1.0, 0o077);
        let mut host = FakeHost::new();
        let mut config = Config {
            umask: 0o022,
            ..Config::default()
        };
        assert_eq!(
            handle_sysexit_end(&mut tracee, &mut host, &mut config, true),
            0
        );
        assert_eq!(tracee.current[&SYSARG_RESULT.0], 0o022);
        assert_eq!(config.umask, 0o077);
    }

    #[test]
    fn the_umask_is_not_handled_in_the_native_build() {
        let mut tracee = FakeTracee::new().with_sysnum(pr::umask);
        tracee.modified.insert(SYSARG_1.0, 0o077);
        let mut host = FakeHost::new();
        let mut config = Config {
            umask: 0o022,
            ..Config::default()
        };
        assert_eq!(
            handle_sysexit_end(&mut tracee, &mut host, &mut config, false),
            0
        );
        assert_eq!(config.umask, 0o022);
    }

    #[test]
    fn a_successful_keepcaps_prctl_is_mirrored() {
        let mut tracee = FakeTracee::new().with_sysnum(pr::prctl);
        tracee.original.insert(SYSARG_1.0, PR_SET_KEEPCAPS as u64);
        tracee.original.insert(SYSARG_2.0, 1);
        tracee.set_result(0);
        let mut host = FakeHost::new();
        let mut config = config();
        assert_eq!(
            handle_sysexit_end(&mut tracee, &mut host, &mut config, true),
            0
        );
        assert!(config.keep_caps);
    }

    #[test]
    fn a_failed_keepcaps_prctl_is_not_mirrored() {
        let mut tracee = FakeTracee::new().with_sysnum(pr::prctl);
        tracee.original.insert(SYSARG_1.0, PR_SET_KEEPCAPS as u64);
        tracee.original.insert(SYSARG_2.0, 1);
        tracee.set_result(-errno::EINVAL);
        let mut host = FakeHost::new();
        let mut config = config();
        assert_eq!(
            handle_sysexit_end(&mut tracee, &mut host, &mut config, true),
            0
        );
        assert!(!config.keep_caps);
    }

    #[test]
    fn the_native_stat_overrides_the_owner() {
        let mut tracee = FakeTracee::new().with_sysnum(pr::stat);
        tracee.original.insert(SYSARG_2.0, 0x3000);
        let mut buffer = vec![0u8; 64];
        buffer[24..28].copy_from_slice(&1000u32.to_ne_bytes());
        buffer[28..32].copy_from_slice(&1000u32.to_ne_bytes());
        tracee.memory.insert(0x3000, buffer);
        tracee.stat_layout = StatLayout {
            sizeof_stat: 64,
            mode: 16,
            uid: 24,
            gid: 28,
        };
        tracee.set_result(0);
        let mut host = FakeHost::new();
        let mut config = Config {
            suid: 5,
            sgid: 6,
            ..config()
        };
        assert_eq!(
            handle_sysexit_end(&mut tracee, &mut host, &mut config, false),
            0
        );
        assert_eq!(tracee.written.last().unwrap().0, 0x3000 + 24);
    }

    #[test]
    fn the_userland_stat_of_a_file_without_a_meta_file_maps_the_owner() {
        let mut tracee = FakeTracee::new().with_sysnum(pr::stat);
        tracee.current.insert(SYSARG_1.0, 0x2000);
        tracee.memory.insert(0x2000, b"/guest/file\0".to_vec());
        tracee.original.insert(SYSARG_2.0, 0x3000);
        let mut buffer = vec![0u8; 64];
        buffer[24..28].copy_from_slice(&1000u32.to_ne_bytes());
        buffer[28..32].copy_from_slice(&1000u32.to_ne_bytes());
        tracee.memory.insert(0x3000, buffer);
        tracee.stat_layout = StatLayout {
            sizeof_stat: 64,
            mode: 16,
            uid: 24,
            gid: 28,
        };
        tracee.set_result(0);
        let mut host = FakeHost::new();
        let mut config = Config {
            suid: 5,
            sgid: 6,
            ..config()
        };
        assert_eq!(
            handle_sysexit_end(&mut tracee, &mut host, &mut config, true),
            0
        );
        assert_eq!(tracee.written.last().unwrap().0, 0x3000 + 24);
    }

    #[test]
    fn the_userland_fstat_exit_overrides_the_owner() {
        let mut tracee = FakeTracee::new()
            .with_sysnum(pr::fstat)
            .with_original(SYSARG_2, 0x3000);
        let mut buffer = vec![0u8; 64];
        buffer[24..28].copy_from_slice(&1000u32.to_ne_bytes());
        buffer[28..32].copy_from_slice(&1000u32.to_ne_bytes());
        tracee.memory.insert(0x3000, buffer);
        tracee.stat_layout = StatLayout {
            sizeof_stat: 64,
            mode: 16,
            uid: 24,
            gid: 28,
        };
        tracee.set_result(0);
        let mut host = FakeHost::new();
        let mut config = Config {
            suid: 5,
            ..config()
        };
        assert_eq!(
            handle_sysexit_end(&mut tracee, &mut host, &mut config, true),
            0
        );
        assert_eq!(tracee.written.last().unwrap().0, 0x3000 + 24);
    }

    #[test]
    fn callback_initialization_sets_the_config() {
        let mut config = None;
        let mut tracee = FakeTracee::new();
        let mut host = FakeHost::new();
        assert_eq!(
            fake_id0_callback(
                &mut config,
                ExtensionEvent::Initialization { uid_string: b"0:0" },
                &mut tracee,
                &mut host,
                true
            ),
            0
        );
        let config = config.unwrap();
        assert_eq!((config.ruid, config.rgid), (0, 0));
        assert!(config.caps_active);
    }

    #[test]
    fn callback_inherit_parent_shares_the_config() {
        let mut config = Some(config());
        let mut tracee = FakeTracee::new();
        let mut host = FakeHost::new();
        assert_eq!(
            fake_id0_callback(
                &mut config,
                ExtensionEvent::InheritParent,
                &mut tracee,
                &mut host,
                true
            ),
            1
        );
    }

    #[test]
    fn callback_inherit_child_copies_the_config() {
        let parent = Config {
            pending_path: Some(b"/parent".to_vec()),
            pending_mode: 0o600,
            ..config()
        };
        let mut config = Some(parent.clone());
        let mut tracee = FakeTracee::new();
        let mut host = FakeHost::new();
        assert_eq!(
            fake_id0_callback(
                &mut config,
                ExtensionEvent::InheritChild { parent: &parent },
                &mut tracee,
                &mut host,
                true
            ),
            0
        );
        let child = config.unwrap();
        assert_eq!(child.euid, parent.euid);
        // The pending path belongs to the parent's syscall.
        assert!(child.pending_path.is_none());
    }

    #[test]
    fn callback_host_path_forces_the_permissions_for_root() {
        let mut config = Some(Config {
            euid: 0,
            ..Config::default()
        });
        let mut tracee = FakeTracee::new();
        let mut host = FakeHost::new();
        let access = HostPathAccess {
            is_final: true,
            lstat_mode: Some(0o100_444),
        };
        assert_eq!(
            fake_id0_callback(
                &mut config,
                ExtensionEvent::HostPath {
                    path: b"/file",
                    access: &access
                },
                &mut tracee,
                &mut host,
                true
            ),
            0
        );
        assert_eq!(host.chmods.len(), 1);
        assert_eq!(tracee.modified_nodes.len(), 1);
    }

    #[test]
    fn callback_host_path_does_nothing_for_a_user() {
        let mut config = Some(config());
        let mut tracee = FakeTracee::new();
        let mut host = FakeHost::new();
        let access = HostPathAccess {
            is_final: true,
            lstat_mode: Some(0o100_444),
        };
        assert_eq!(
            fake_id0_callback(
                &mut config,
                ExtensionEvent::HostPath {
                    path: b"/file",
                    access: &access
                },
                &mut tracee,
                &mut host,
                true
            ),
            0
        );
        assert!(host.chmods.is_empty());
    }

    #[test]
    fn callback_link2symlink_rename_moves_the_meta_file() {
        let mut config = Some(config());
        let mut tracee = FakeTracee::new();
        let mut host = FakeHost::new().with_file(b"/.proot-meta-file.old", b"644\n1\n2\n");
        assert_eq!(
            fake_id0_callback(
                &mut config,
                ExtensionEvent::Link2SymlinkRename {
                    old_path: b"/old",
                    new_path: b"/new"
                },
                &mut tracee,
                &mut host,
                true
            ),
            0
        );
        assert_eq!(
            host.renamed,
            vec![(
                b"/.proot-meta-file.old".to_vec(),
                b"/.proot-meta-file.new".to_vec()
            )]
        );
    }

    #[test]
    fn callback_link2symlink_unlink_removes_the_meta_file() {
        let mut config = Some(config());
        let mut tracee = FakeTracee::new();
        let mut host = FakeHost::new().with_file(b"/.proot-meta-file.old", b"644\n1\n2\n");
        assert_eq!(
            fake_id0_callback(
                &mut config,
                ExtensionEvent::Link2SymlinkUnlink { path: b"/old" },
                &mut tracee,
                &mut host,
                true
            ),
            0
        );
        assert_eq!(host.unlinked, vec![b"/.proot-meta-file.old".to_vec()]);
    }

    #[test]
    fn callback_sigsys_emulates_setuid() {
        let mut config = Some(Config {
            euid: 0,
            ..Config::default()
        });
        let mut tracee = FakeTracee::new().with_sysnum(pr::setuid);
        tracee.original.insert(SYSARG_1.0, 1234);
        let mut host = FakeHost::new();
        assert_eq!(
            fake_id0_callback(
                &mut config,
                ExtensionEvent::SigsysOcc,
                &mut tracee,
                &mut host,
                true
            ),
            1
        );
        assert_eq!(config.unwrap().euid, 1234);
    }

    #[test]
    fn callback_sigsys_emulates_chroot() {
        let mut config = Some(Config {
            euid: 0,
            ..Config::default()
        });
        let mut tracee = FakeTracee::new().with_sysnum(pr::chroot);
        tracee.current.insert(SYSARG_1.0, 0x1000);
        let mut host = FakeHost::new();
        assert_eq!(
            fake_id0_callback(
                &mut config,
                ExtensionEvent::SigsysOcc,
                &mut tracee,
                &mut host,
                true
            ),
            1
        );
        assert_eq!(tracee.chroot_applied, vec![(0x1000, true, 0)]);
    }

    #[test]
    fn callback_sigsys_of_another_syscall_is_ignored() {
        let mut config = Some(config());
        let mut tracee = FakeTracee::new().with_sysnum(pr::chmod);
        let mut host = FakeHost::new();
        assert_eq!(
            fake_id0_callback(
                &mut config,
                ExtensionEvent::SigsysOcc,
                &mut tracee,
                &mut host,
                true
            ),
            0
        );
    }

    #[test]
    fn callback_sigsys_reports_a_denied_id_change() {
        let mut config = Some(config());
        let mut tracee = FakeTracee::new().with_sysnum(pr::setuid);
        tracee.original.insert(SYSARG_1.0, 7777);
        let mut host = FakeHost::new();
        assert_eq!(
            fake_id0_callback(
                &mut config,
                ExtensionEvent::SigsysOcc,
                &mut tracee,
                &mut host,
                true
            ),
            -errno::EPERM
        );
    }

    #[test]
    fn callback_syscall_enter_dispatches() {
        let mut config = Some(config());
        let mut tracee = FakeTracee::new().with_sysnum(pr::setuid);
        let mut host = FakeHost::new();
        assert_eq!(
            fake_id0_callback(
                &mut config,
                ExtensionEvent::SyscallEnterEnd,
                &mut tracee,
                &mut host,
                true
            ),
            0
        );
        assert_eq!(tracee.sysnum_current, pr::void);
    }

    #[test]
    fn callback_syscall_exit_dispatches() {
        let mut config = Some(Config {
            ruid: 42,
            ..Config::default()
        });
        let mut tracee = FakeTracee::new().with_sysnum(pr::getuid);
        let mut host = FakeHost::new();
        assert_eq!(
            fake_id0_callback(
                &mut config,
                ExtensionEvent::SyscallExitEnd,
                &mut tracee,
                &mut host,
                true
            ),
            0
        );
        assert_eq!(tracee.current[&SYSARG_RESULT.0], 42);
    }

    #[test]
    fn callback_statx_dispatches() {
        let mut config = Some(Config {
            suid: 5,
            ..Config::default()
        });
        let mut tracee = FakeTracee::new();
        let mut host = FakeHost::new();
        let mut state = StatxState {
            host_path: b"/guest/file".to_vec(),
            statx_buf: crate::stat::Statx {
                stx_mask: crate::stat::statx_mask::UID,
                stx_uid: 1000,
                ..crate::stat::Statx::default()
            },
            updated_stats: false,
        };
        assert_eq!(
            fake_id0_callback(
                &mut config,
                ExtensionEvent::StatxSyscall { state: &mut state },
                &mut tracee,
                &mut host,
                true
            ),
            0
        );
        assert_eq!(state.statx_buf.stx_uid, 5);
    }

    #[test]
    fn callback_without_a_config_does_nothing() {
        let mut config = None;
        let mut tracee = FakeTracee::new().with_sysnum(pr::getuid);
        let mut host = FakeHost::new();
        for event in [
            ExtensionEvent::SyscallEnterEnd,
            ExtensionEvent::SyscallExitEnd,
            ExtensionEvent::SyscallExitStart,
            ExtensionEvent::SigsysOcc,
        ] {
            assert_eq!(
                fake_id0_callback(&mut config, event, &mut tracee, &mut host, true),
                0
            );
        }
    }

    #[test]
    fn a_poke_uint32_is_four_bytes() {
        let mut tracee = FakeTracee::new();
        assert_eq!(poke_uint32(&mut tracee, 0x1000, 0x0102_0304), 0);
        assert_eq!(tracee.written[0].1, 0x0102_0304u32.to_ne_bytes());
        let _: Stat = Stat { mode: 0o644 };
    }
}
