//! Port of `proot/src/main/cpp/extension/fix_symlink_size/fix_symlink_size.c`:
//! correct the size lstat(2) reports for a symbolic link, which the
//! link2symlink extension can get wrong for the links it makes.
//!
//! The pure helpers of fake_id0's `helper_functions.c` that are about names
//! and modes live here too (`get_dir_path`, `get_meta_path`, ...), beside the
//! extension that shares their C header.

#![forbid(unsafe_code)]

use statx_rs::Stat;
use sysnum_rs::sysnum::Sysnum;

/// The prefix of the links this extension fixes (PREFIX).
pub const PREFIX: &str = ".proot.l2s.";
/// The suffix of a deleted file's name, (deleted).
pub const DELETED_SUFFIX: &str = " (deleted)";

/// `PATH_MAX`.
pub const PATH_MAX: usize = 4096;

/// The `Config` of the C's fake_id0 extension, as `INITIALIZATION` fills it
/// in, for a tracee launched with `fake_root` ("uid:gid").
pub fn init_config(fake_root: &str, real_ids: (u32, u32)) -> FakeId {
    let (host_uid, host_gid) = real_ids;
    // strtol(uid_string, NULL, 10), no error (errno) unless out of range:
    // nothing read is 0, not an error.
    let uid = match replace_rs::strtoll(fake_root.as_bytes(), 10) {
        (value, _) if in_range(fake_root.as_bytes(), value) => value as u32,
        _ => host_uid,
    };
    // strchr(uid_string, ':'): without one, errno is EINVAL, fallback.
    let gid = match fake_root.find(':') {
        Some(colon) => {
            let gid_string = &fake_root.as_bytes()[colon + 1..];
            match replace_rs::strtoll(gid_string, 10) {
                (value, _) if in_range(gid_string, value) => value as u32,
                _ => host_gid,
            }
        }
        None => host_gid,
    };

    FakeId {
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
    }
}

/// Whether `strtol` of `string` sets errno (ERANGE): it saturated, or read
/// nothing and the string has no digits to read.
fn in_range(string: &[u8], value: i64) -> bool {
    let saturated = value == i64::MAX || value == i64::MIN;
    let digits = string
        .iter()
        .skip_while(|c| c.is_ascii_whitespace())
        .skip_while(|c| matches!(c, b'+' | b'-'))
        .any(u8::is_ascii_digit);
    // No digits is not an error: strtol reads nothing and returns 0.
    !(digits && saturated)
}

/// The meta file tag: the meta file of `<dir>/<name>` is
/// `<dir>/.proot-meta-file.<name>` (META_TAG), as fake_id0's
/// `helper_functions.h` defines it.
pub const META_TAG: &str = ".proot-meta-file.";

/// The owner's permission bits of a mode (OWNER_PERMS).
pub const OWNER_PERMS: i32 = 0;
/// The group's permission bits of a mode (GROUP_PERMS).
pub const GROUP_PERMS: i32 = 1;
/// The other's permission bits of a mode (OTHER_PERMS).
pub const OTHER_PERMS: i32 = 2;

/// What fake_id0's `Config` says the tracee pretends to be: the uids and
/// gids of `extension/fake_id0/config.h` (the mode bits and capabilities
/// are left to the handlers that use them).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct FakeId {
    pub ruid: u32,
    pub euid: u32,
    pub suid: u32,
    pub fsuid: u32,
    pub rgid: u32,
    pub egid: u32,
    pub sgid: u32,
    pub fsgid: u32,
    /// `config->umask`.
    pub umask: u32,
    /// `config->caps_active`: whether the emulated process keeps the
    /// capabilities of the real one.
    pub caps_active: bool,
    /// `config->keep_caps`: prctl(PR_SET_KEEPCAPS, 1).
    pub keep_caps: bool,
}

/// Port of `int get_permissions(char meta_path[PATH_MAX], Config *config,
/// bool uses_real)` (`extension/fake_id0/helper_functions.c`): the permission
/// bits a mode gives `emulated_uid`/`emulated_gid` -- the real ones when
/// `uses_real`, the effective ones otherwise -- as one octal digit, with the
/// C's quirk that root always gets RW.
///
/// `meta` is what `read_meta_file()` answers: the meta file's mode, owner and
/// group (0o755 and the effective ids when it doesn't exist).
pub fn get_permissions(meta: MetaEntry, config: &FakeId, uses_real: bool) -> i32 {
    let (mode, owner, group) = meta;
    let emulated_uid = if uses_real { config.ruid } else { config.euid };
    // The C's dangling else: the group is always the effective one.
    let emulated_gid = config.egid;
    get_permissions_of(mode, owner, group, emulated_uid, emulated_gid)
}

/// What `read_meta_file()` answers: the mode, owner and group of a meta file.
pub type MetaEntry = (u32, u32, u32);

impl FakeId {
    /// Whether any of the real, effective or saved uid is root, the C's
    /// `prev_root`.
    fn prev_root(&self) -> bool {
        self.ruid == 0 || self.euid == 0 || self.suid == 0
    }

    /// `MAYBE_DROP_CAPS(prev_root)`: capabilities are dropped on leaving
    /// root, unless they were kept.
    fn maybe_drop_caps(&mut self, prev_root: bool) {
        if prev_root && !self.keep_caps && self.ruid != 0 && self.euid != 0 && self.suid != 0 {
            self.caps_active = false;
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

/// Which family of ids a setter acts on: the user's or the group's. The C
/// macros take it as the `type` token of `r ## type ## id`; the privilege
/// checks always read the effective *user* id.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum IdKind {
    /// `uid`: ruid, euid, suid, fsuid.
    User,
    /// `gid`: rgid, egid, sgid, fsgid.
    Group,
}

/// `(r{type}id, e{type}id, s{type}id, fs{type}id)`.
fn ids(config: &FakeId, kind: IdKind) -> (u32, u32, u32, u32) {
    match kind {
        IdKind::User => (config.ruid, config.euid, config.suid, config.fsuid),
        IdKind::Group => (config.rgid, config.egid, config.sgid, config.fsgid),
    }
}

/// Set the ids `None` leaves unchanged; the effective one also sets the file
/// system id, as the C macros do.
fn set_ids(
    config: &mut FakeId,
    kind: IdKind,
    real: Option<u32>,
    effective: Option<u32>,
    saved: Option<u32>,
) {
    let (real_id, effective_id, saved_id, fs_id) = match kind {
        IdKind::User => (
            &mut config.ruid,
            &mut config.euid,
            &mut config.suid,
            &mut config.fsuid,
        ),
        IdKind::Group => (
            &mut config.rgid,
            &mut config.egid,
            &mut config.sgid,
            &mut config.fsgid,
        ),
    };
    if let Some(real) = real {
        *real_id = real;
    }
    if let Some(effective) = effective {
        *effective_id = effective;
        *fs_id = effective;
    }
    if let Some(saved) = saved {
        *saved_id = saved;
    }
}

/// What one of the id setters answers: the C returns -EPERM or 0 (having
/// poked 0 into the syscall result).
pub type SetIdStatus = Result<(), i32>;

/// Port of `SETXID(id, version)` (`extension/fake_id0/fake_id0.c`):
/// setuid(2) and setgid(2).
pub fn set_xid(id: u32, kind: IdKind, config: &mut FakeId) -> SetIdStatus {
    let prev_root = config.prev_root();
    let (real, effective, saved, _) = ids(config, kind);
    let allowed =
        config.euid == 0 || config.caps_active || id == real || id == effective || id == saved;
    if !allowed {
        return Err(EPERM);
    }
    if config.euid == 0 || config.caps_active {
        set_ids(config, kind, Some(id), None, Some(id));
    }
    set_ids(config, kind, None, Some(id), None);
    config.maybe_drop_caps(prev_root);
    Ok(())
}

/// Port of `SETREXID(id, version)` (`extension/fake_id0/fake_id0.c`):
/// setreuid(2) and setregid(2), from the real and effective ids.
pub fn set_rexid(real: u32, effective: u32, kind: IdKind, config: &mut FakeId) -> SetIdStatus {
    let prev_root = config.prev_root();
    let (old_real, old_effective, old_saved, _) = ids(config, kind);
    let allowed = config.euid == 0
        || config.caps_active
        || (unchanged_id(effective, old_effective) && unchanged_id(real, old_real))
        || (real == old_effective
            && (effective == old_real || unchanged_id(effective, old_effective)))
        || (effective == old_real && (real == old_effective || unchanged_id(real, old_real)))
        || (effective == old_saved && unchanged_id(real, old_real));
    if !allowed {
        return Err(EPERM);
    }

    if !unset_id(effective) {
        if effective != old_real {
            set_ids(config, kind, None, None, Some(effective));
        }
        set_ids(config, kind, None, Some(effective), None);
    }

    // Since it changes the current real id, this has to be done after the
    // effective id handling.
    if !unset_id(real) {
        if !unset_id(effective) {
            set_ids(config, kind, None, None, Some(effective));
        }
        set_ids(config, kind, Some(real), None, None);
    }

    config.maybe_drop_caps(prev_root);
    Ok(())
}

/// Port of `SETRESXID(type, version)` (`extension/fake_id0/fake_id0.c`):
/// setresuid(2) and setresgid(2).
pub fn set_resxid(
    real: u32,
    effective: u32,
    saved: u32,
    kind: IdKind,
    config: &mut FakeId,
) -> SetIdStatus {
    let prev_root = config.prev_root();
    let (old_real, old_effective, old_saved, _) = ids(config, kind);
    let equals_any = |id: u32| id == old_real || id == old_effective || id == old_saved;
    let allowed = config.euid == 0
        || config.caps_active
        || ((unset_id(real) || equals_any(real))
            && (unset_id(effective) || equals_any(effective))
            && (unset_id(saved) || equals_any(saved)));
    if !allowed {
        return Err(EPERM);
    }

    if !unset_id(real) {
        set_ids(config, kind, Some(real), None, None);
    }
    if !unset_id(effective) {
        set_ids(config, kind, None, Some(effective), None);
    }
    if !unset_id(saved) {
        set_ids(config, kind, None, None, Some(saved));
    }

    config.maybe_drop_caps(prev_root);
    Ok(())
}

/// Port of `SETFSXID(type)` (`extension/fake_id0/fake_id0.c`):
/// setfsuid(2) and setfsgid(2). The file system id is set only when allowed,
/// but the previous one is answered either way: the C pokes it in
/// SYSARG_RESULT and always returns 0.
pub fn set_fsxid(fs_id: u32, config: &mut FakeId) -> u32 {
    set_fsxid_of(fs_id, IdKind::User, config)
}

/// [`set_fsxid`], for the group: `SETFSXID(g)`, which sets `fsgid`.
pub fn set_fsgid(fs_id: u32, config: &mut FakeId) -> u32 {
    set_fsxid_of(fs_id, IdKind::Group, config)
}

/// `SETFSXID()`: the file system id is set if the tracee may, and the
/// previous one is always answered (man setfsuid).
fn set_fsxid_of(fs_id: u32, kind: IdKind, config: &mut FakeId) -> u32 {
    let (real_id, effective_id, saved_id, current_fs_id) = ids(config, kind);
    let old_fs_id = current_fs_id;
    let allowed = config.euid == 0
        || config.caps_active
        || fs_id == current_fs_id
        || fs_id == real_id
        || fs_id == effective_id
        || fs_id == saved_id;
    if allowed {
        match kind {
            IdKind::User => config.fsuid = fs_id,
            IdKind::Group => config.fsgid = fs_id,
        }
    }
    old_fs_id
}

/// The vector types `adjust_elf_auxv()` knows of the ELF auxiliary vector.
pub mod at_vector {
    pub const AT_NULL: u64 = 0;
    pub const AT_UID: u64 = 11;
    pub const AT_EUID: u64 = 12;
    pub const AT_GID: u64 = 13;
    pub const AT_EGID: u64 = 14;
}

/// Port of `static int adjust_elf_auxv(Tracee *tracee, Config *config)`
/// (`extension/fake_id0/fake_id0.c`), once the vectors are known: the ids
/// the kernel put in the auxiliary vector (AT_UID, AT_EUID, AT_GID, AT_EGID)
/// are replaced by the emulated ones, so that a program doesn't see the real
/// ids through them.
///
/// `vectors` are the (type, value) pairs up to and including AT_NULL, `config`
/// the emulated ids.
pub fn adjust_elf_auxv(vectors: &mut [(u64, u64)], config: &FakeId) {
    for (vector_type, value) in vectors.iter_mut() {
        match *vector_type {
            at_vector::AT_NULL => break,
            at_vector::AT_UID => *value = config.ruid as u64,
            at_vector::AT_EUID => *value = config.euid as u64,
            at_vector::AT_GID => *value = config.rgid as u64,
            at_vector::AT_EGID => *value = config.egid as u64,
            _ => {}
        }
    }
}

/// Port of the enter stage of the id getters (`answer_at_enter()` in
/// `extension/fake_id0/fake_id0.c`): the syscall doesn't depend on the kernel,
/// so it is set to PR_void and its result poked right away.
///
/// Returns (the syscall to set, the result to poke).
pub fn answer_at_enter(result: u32, void_sysnum: i32) -> (i32, u64) {
    (void_sysnum, result as u64)
}

/// Port of the file-mode part of `handle_stat_enter_end(Tracee *tracee, Reg
/// fd_sysarg)` (`extension/fake_id0/stat.c`): fstat(2) is turned into
/// readlinkat(AT_FDCWD, "/proc/<pid>/fd/<fd>", path, PATH_MAX), so that the
/// path of the file the descriptor is open on is known at the exit stage.
///
/// `tracee_pid` is `tracee->pid`, `fd` the descriptor argument (of the
/// CURRENT registers), `link_address` and `path_address` the buffers
/// allocated in the tracee for the link and the path; the link path (NUL
/// terminated, as `snprintf()` writes it) is put in `link`.
///
/// Returns the (syscall argument, value) pairs to poke, SYSARG_1 first.
pub fn handle_stat_enter_end(
    tracee_pid: u32,
    fd: i32,
    link_address: u64,
    path_address: u64,
    link: &mut Vec<u8>,
) -> Vec<(u32, u64)> {
    // snprintf(link_path, sizeof(link_path), "/proc/%d/fd/%d", ...).
    *link = format!("/proc/{}/fd/{}\0", tracee_pid, fd).into_bytes();
    vec![
        (SYSARG_1, AT_FDCWD as i64 as u64),
        (SYSARG_2, link_address),
        (SYSARG_3, path_address),
        (SYSARG_4, PATH_MAX as u64),
    ]
}

/// `AT_EMPTY_PATH` (`fcntl.h`): fstatat(2) acts on the descriptor itself
/// when the path is empty.
pub const AT_EMPTY_PATH: u64 = 0x1000;

/// Which syscall a `stat` argument belongs to, as `handle_stat_exit_end()`
/// sorts them.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum StatSyscall {
    /// fstat, fstat64: the path is SYSARG_2 of the CURRENT registers.
    Fstat,
    /// fstatat64, newfstatat: the path is SYSARG_2 of the MODIFIED registers.
    Fstatat,
    /// stat, lstat and their 64-bit versions: SYSARG_1 of the MODIFIED
    /// registers.
    Other,
}

/// What [`handle_stat_exit_end`] does with the stat buffer.
pub enum StatExit {
    /// Nothing (the syscall failed, or the path isn't in the guestfs).
    Nothing,
    /// Overwrite the mode, uid and gid of the buffer with these (mode, uid,
    /// gid), from the meta file: the mode already keeps the original's file
    /// type and set-id/sticky bits.
    Meta((u32, u32, u32)),
    /// Override the owner with [`override_stat_owner`].
    OverrideOwner,
}

/// Port of the path part of `int handle_stat_exit_end(Tracee *tracee, Config
/// *config, word_t sysnum)` (`extension/fake_id0/stat.c`): where the stat
/// buffer is and what to do with it.
///
/// `path` is the path to stat, read like the C does (`read_sysarg_path()`:
/// `read_path` gives the status and the path, SYSARG_1, SYSARG_2 or MODIFIED
/// as `sysnum` wants); `fd_path` is `get_fd_path(tracee, fd_path, SYSARG_1,
/// MODIFIED)` for fstatat(2) with an empty path and AT_EMPTY_PATH (its status
/// and path, which replaces the empty one when it is in the guestfs);
/// `meta` is `get_meta_path(path)` then `path_exists(meta_path) == 0`, with
/// the meta file's content when it does: it is asked the final path, once
/// the AT_EMPTY_PATH substitution is done.
///
/// Returns what to write, and the argument the stat buffer is at (for the
/// ORIGINAL registers).
pub fn handle_stat_exit_end(
    sysnum: StatSyscall,
    result: i32,
    read_path: (i32, Vec<u8>),
    flags: u64,
    fd_path: (i32, Vec<u8>),
    meta: impl FnOnce(&[u8]) -> Option<(u32, u32, u32)>,
    read_mode: impl FnOnce(u32) -> Option<u32>,
) -> (StatExit, u32) {
    // Override only if it succeeded.
    if result != 0 {
        return (StatExit::Nothing, 0);
    }

    let (mut status, mut path) = read_path;

    // fstatat(fd, "", buf, AT_EMPTY_PATH) stats the descriptor itself: use
    // the path of the file it is open on if that is in the guestfs. Other
    // descriptors (pipes, sockets, ...) keep the empty path, which gets the
    // uid/gid mapping below.
    if sysnum == StatSyscall::Fstatat
        && status == 0
        && path.is_empty()
        && (flags & AT_EMPTY_PATH) != 0
    {
        let (fd_status, fd_path) = fd_path;
        if fd_status == 0 {
            path = fd_path;
        }
        status = 0;
    }

    if status < 0 {
        return (StatExit::Nothing, 0);
    }
    if status == 1 {
        return (StatExit::Nothing, 0);
    }

    // Get the address of the 'stat' structure: SYSARG_3 of the *at syscalls
    // (fstat included, whose second argument is the buffer), SYSARG_2 of the
    // others.
    let sysarg = match sysnum {
        StatSyscall::Fstatat => SYSARG_3,
        StatSyscall::Fstat => SYSARG_2,
        StatSyscall::Other => SYSARG_2,
    };

    // If the meta file exists, its data replaces the relevant fields of
    // the stat structure.
    if let Some((mode, uid, gid)) = meta(&path) {
        // The C keeps the file type and the set-id/sticky bits of the
        // original mode. Its read_data() failure is ignored (the struct
        // would hold garbage); here an unreadable mode keeps the meta one.
        let mode = match read_mode(sysarg) {
            Some(original) => mode | (original & (stat_mode::S_IFMT | 0o7000)),
            None => mode,
        };
        return (StatExit::Meta((mode, uid, gid)), sysarg);
    }

    (StatExit::OverrideOwner, sysarg)
}

/// Port of `bool is_16bit_id_syscall(const Tracee *tracee, Sysnum sysnum)`:
/// whether the legacy getresuid/getresgid of a 32-bit ABI reports 16-bit
/// ids. `abi2` is `get_abi(tracee) == ABI_2`; on the architectures where the
/// 32-bit ABI is the only one (not x86_64, not arm64), it is always 16-bit.
pub fn is_16bit_id_syscall(sysnum: i32, abi2: bool, only_32bit: bool) -> bool {
    match sysnum_rs::sysnum::Sysnum::from_number(sysnum) {
        Some(sysnum_rs::sysnum::Sysnum::getresuid | sysnum_rs::sysnum::Sysnum::getresgid) => {}
        _ => return false,
    }
    if only_32bit {
        true
    } else {
        abi2
    }
}

/// `POKE_MEM_ID()`: what `handle_getresuid_exit_end()` and
/// `handle_getresgid_exit_end()` write in the tracee's memory: each id as 4
/// bytes (a 32-bit id), or its low 2 bytes for the 16-bit syscalls.
pub fn poke_mem_id(id: u32, sixteen_bits: bool) -> Vec<u8> {
    if sixteen_bits {
        (id as u16).to_ne_bytes().to_vec()
    } else {
        id.to_ne_bytes().to_vec()
    }
}

/// Port of `static int handle_sysexit_start(Tracee *tracee, Config *config)`
/// (`extension/fake_id0/fake_id0.c`), the part that does not touch the
/// tracee's memory: what the exit stage of the syscall decides about the
/// emulated ids.
///
/// - chroot(2): the kernel told whether the tracee may make it with its
///   actual credentials, the emulated ones decide instead: root may (0),
///   anybody else gets -EPERM (the kernel's result, 0 or -EPERM, stands
///   otherwise).
/// - execve(2): a successful one (result 0, status >= 0) resets the ids: the
///   setuid bit of the executed file makes the process root (euid = suid = 0,
///   and capabilities active), the setgid bit makes it the root group
///   (egid = sgid = 0), and the keep-caps flag is cleared (Linux does it).
///
/// `host_exe_mode` is `stat(tracee->host_exe)`'s mode, `None` when it
/// couldn't be read (not fatal).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct SysExitStart {
    /// The result to poke, if any.
    pub result: Option<i64>,
    /// Whether to adjust the ELF auxiliary vector (execve, before PRoot
    /// pushes the load script into the tracee's stack).
    pub adjust_elf_auxv: bool,
    /// Whether the ids were changed.
    pub changed: bool,
}

/// [`handle_sysexit_start`]: the C's decisions, applied to `config`.
#[allow(clippy::too_many_arguments)]
pub fn handle_sysexit_start(
    _sysnum: Sysnum,
    result: i32,
    status: i32,
    is_chroot: bool,
    is_execve: bool,
    skip_proot_loader: bool,
    host_exe_mode: Option<u32>,
    config: &mut FakeId,
) -> SysExitStart {
    let mut out = SysExitStart::default();

    // The kernel told whether the tracee may make chroot(2) with its
    // actual credentials, the emulated ones decide instead.
    if is_chroot {
        if status >= 0 && (result == 0 || result == EPERM) {
            out.result = Some(if config.euid == 0 { 0 } else { EPERM as i64 });
        }
        return out;
    }

    if result < 0 || status < 0 || !is_execve {
        return out;
    }

    // This has to be done before PRoot pushes the load script into the
    // tracee's stack.  The vectors are on the tracee's stack, which this
    // pure part cannot read: adjust_elf_auxv() does it, see the caller.
    out.adjust_elf_auxv = !skip_proot_loader;

    // Linux clears PR_SET_KEEPCAPS on execve.
    config.keep_caps = false;

    let mode = match host_exe_mode {
        Some(mode) => mode,
        None => return out,
    };

    if mode & stat_mode::S_ISUID != 0 {
        config.euid = 0;
        config.suid = 0;
        // Setuid-root binary gives the process fake CAP_SETUID.
        config.caps_active = true;
        out.changed = true;
    }
    if mode & stat_mode::S_ISGID != 0 {
        config.egid = 0;
        config.sgid = 0;
        out.changed = true;
    }
    out
}

/// The mode bits of `sys/stat.h` (S_IRUSR, ...).
pub mod stat_mode {
    pub const S_IRUSR: u32 = 0o400;
    pub const S_IWUSR: u32 = 0o200;
    pub const S_IXUSR: u32 = 0o100;
    pub const S_IXGRP: u32 = 0o010;
    pub const S_IXOTH: u32 = 0o001;
    pub const S_IFMT: u32 = 0o170000;
    pub const S_IFDIR: u32 = 0o040000;
    pub const S_ISUID: u32 = 0o4000;
    pub const S_ISGID: u32 = 0o2000;
}

/// Port of `static mode_t get_real_mode(mode_t mode, char path[PATH_MAX])`
/// (`extension/fake_id0/chmod.c`): the mode to give the real file at `path`
/// when its meta file records `mode`. The kernel still checks the real mode,
/// execute permission in particular, so it follows the recorded one, except
/// that its owner, which every emulated user really is, keeps read and write
/// access (and search access to directories), and that set-id bits stay in
/// the meta file.
pub fn get_real_mode(mode: u32, path: &[u8]) -> u32 {
    use stat_mode::*;

    let mut real_mode = (mode & 0o1777) | S_IRUSR | S_IWUSR;
    let is_directory = {
        use std::os::unix::ffi::OsStrExt;
        use std::os::unix::fs::MetadataExt;
        std::fs::symlink_metadata(std::ffi::OsStr::from_bytes(path))
            .map(|metadata| (metadata.mode() & S_IFMT) == S_IFDIR)
            .unwrap_or(false)
    };
    if (mode & (S_IXUSR | S_IXGRP | S_IXOTH)) != 0 || is_directory {
        real_mode |= S_IXUSR;
    }
    real_mode
}

/// `struct ucred` (`sys/socket.h`): who the peer of a socket is.
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Ucred {
    pub pid: i32,
    pub uid: u32,
    pub gid: u32,
}

/// Port of `bool is_peercred_getsockopt(const Tracee *tracee, word_t *optval)`
/// (`extension/fake_id0/getsockopt.c`), the part of it after the socketcall
/// arguments are read: whether the getsockopt(2) asks for the credentials of
/// the peer of a socket, answering where they are reported.
///
/// `args` is the C's `args[4]`: sockfd, level, optname, optval.
pub fn is_peercred_getsockopt(args: &[u64; 4]) -> Option<u64> {
    const SOL_SOCKET: u64 = 1;
    const SO_PEERCRED: u64 = 17;

    if args[1] != SOL_SOCKET || args[2] != SO_PEERCRED {
        return None;
    }
    Some(args[3])
}

/// Port of `int handle_getsockopt_exit_end(Tracee *tracee)`'s rewriting of the
/// credentials: the peer's uid and gid are reported as the ids of its
/// fake_id0 config, if it has one. `peer_config` is that config, or `None`
/// when the peer has none or another PRoot runs it; `own_config` is the
/// tracee's, used when the peer runs as the real uid (`real_uid`).
///
/// Returns the credentials to write back, or `None` to leave them alone.
pub fn peer_credentials(
    cred: Ucred,
    peer_config: Option<&FakeId>,
    own_config: &FakeId,
    real_uid: u32,
) -> Option<Ucred> {
    let mut peer_config = peer_config;
    // A peer under another PRoot instance (or none) that runs as our real
    // uid is the same user: report it with this tracee's own fake ids, as
    // the tracee's getuid() does.
    if peer_config.is_none() && cred.uid == real_uid {
        peer_config = Some(own_config);
    }
    let peer_config = peer_config?;
    Some(Ucred {
        pid: cred.pid,
        uid: peer_config.euid,
        gid: peer_config.egid,
    })
}

/// The `AF_*` and `NETLINK_*` values of `is_audit_socket()`.
pub const AF_NETLINK: u64 = 16;
pub const NETLINK_AUDIT: u64 = 9;

/// The C's `-EPROTONOSUPPORT`.
pub const EPROTONOSUPPORT: i32 = -93;

/// Port of `bool is_audit_socket(const Tracee *tracee)`'s decision, the
/// socket arguments already read: whether `socket(AF_NETLINK, _, NETLINK_AUDIT)`
/// creates a netlink audit socket. `args` is the C's `args[3]`:
/// domain, type, protocol.
pub fn is_audit_socket(args: &[u64; 3]) -> bool {
    args[0] == AF_NETLINK && args[2] == NETLINK_AUDIT
}

/// Port of `int handle_socket_exit_end(Tracee *tracee, Config *config)`:
/// the result of the socket syscall, once the kernel answered `result`.
/// Only permission errors are overridden, and only to emulate the audit
/// functionality a kernel may not have compiled in, when the tracee was
/// supposed to have the capability -- that is, is root.
pub fn handle_socket_exit_end(result: i32, audit_socket: bool, config: &FakeId) -> i32 {
    if result != EPERM && result != EACCES {
        return 0;
    }
    if audit_socket && config.euid == 0 {
        return EPROTONOSUPPORT;
    }
    0
}

/// `MAX_CONTROLLEN` of `handle_sendmsg_enter_end()`.
pub const MAX_CONTROLLEN: usize = 1024;

/// What [`sendmsg_fixup_credentials`] finds in the control buffer: the
/// SCM_CREDENTIALS message it rewrote, if any.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct SendmsgFixup {
    /// The control buffer, with the rewritten credentials.
    pub control: Vec<u8>,
    /// Whether a SCM_CREDENTIALS message was found and rewritten.
    pub modified: bool,
}

/// Port of `handle_sendmsg_enter_end()`'s walk over the control messages of
/// a sendmsg(2) (`extension/fake_id0/sendmsg.c`): the uid and gid of every
/// SCM_CREDENTIALS message are set to the ones PRoot really has (the pid is
/// kept). `control` is the control buffer read from the tracee,
/// `sizeof_cmsghdr` and `alignofmask_cmsghdr` its layout's sizes (12 and 3
/// for a 32-bit ABI on a 64-bit kernel, 16 and 7 otherwise).
///
/// Returns `None` where the C gives up (`return 0`, no fixup), and the
/// buffer with `modified` set otherwise.
pub fn sendmsg_fixup_credentials(
    control: &[u8],
    sizeof_cmsghdr: usize,
    alignofmask_cmsghdr: usize,
    real_uid: u32,
    real_gid: u32,
) -> SendmsgFixup {
    // struct cmsghdr { size_t cmsg_len; int cmsg_level; int cmsg_type; }.
    // Its first three words are read as the ABI's words.
    const SOL_SOCKET: i32 = 1;
    const SCM_CREDENTIALS: i32 = 2;
    // sizeof(struct ucred).
    const SIZEOF_UCRED: usize = 12;

    let mut control = control.to_vec();
    let mut modified = false;
    let mut position = 0;
    while position < control.len() {
        if control.len() - position < sizeof_cmsghdr {
            // Malformed: the header didn't fit in the last entry.
            return SendmsgFixup::default();
        }

        let header = &control[position..position + sizeof_cmsghdr];
        let (cmsg_len, cmsg_level, cmsg_type) = if sizeof_cmsghdr == 12 {
            // A 32-bit ABI: three 32-bit fields.
            let word = |i: usize| u32::from_ne_bytes(header[i * 4..i * 4 + 4].try_into().unwrap());
            (word(0) as usize, word(1) as i32, word(2) as i32)
        } else {
            // Three words: size_t, then two ints.
            let word_size = std::mem::size_of::<usize>();
            let cmsg_len = usize::from_ne_bytes(header[..word_size].try_into().unwrap());
            let level = i32::from_ne_bytes(header[word_size..word_size + 4].try_into().unwrap());
            let r#type =
                i32::from_ne_bytes(header[word_size + 4..word_size + 8].try_into().unwrap());
            (cmsg_len, level, r#type)
        };

        if cmsg_len < sizeof_cmsghdr || cmsg_len > control.len() - position {
            // Malformed: the header or body didn't fit in the entry.
            return SendmsgFixup::default();
        }

        if cmsg_level == SOL_SOCKET && cmsg_type == SCM_CREDENTIALS {
            if cmsg_len != sizeof_cmsghdr + SIZEOF_UCRED {
                // Malformed: struct ucred size mismatch.
                return SendmsgFixup::default();
            }
            let cred = position + sizeof_cmsghdr;
            control[cred + 4..cred + 8].copy_from_slice(&real_uid.to_ne_bytes());
            control[cred + 8..cred + 12].copy_from_slice(&real_gid.to_ne_bytes());
            modified = true;
        }

        // Advance to the next message (CMSG_NXTHDR).
        position += (cmsg_len + alignofmask_cmsghdr) & !alignofmask_cmsghdr;
    }

    SendmsgFixup { modified, control }
}

/// What [`sendmsg_rewrite`] changes in the tracee: the msghdr to write back,
/// its `msg_control` pointing at the rewritten control buffer, if a
/// SCM_CREDENTIALS message was there.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct SendmsgRewrite {
    /// The msghdr to write back.
    pub msghdr: Option<Vec<u8>>,
}

/// `sendmsg_unpack_control_and_len()`: the `msg_control` and `msg_controllen`
/// fields of the msghdr read from the tracee, where they are at offset
/// `offset` (16 on a 64-bit ABI, 12 on a 32-bit one).
fn sendmsg_unpack_control_and_len(msghdr: &[u8], offset: usize, word_size: usize) -> (u64, usize) {
    let read = |at: usize| -> u64 {
        let mut bytes = [0u8; 8];
        bytes[..word_size].copy_from_slice(&msghdr[at..at + word_size]);
        u64::from_ne_bytes(bytes)
    };
    let control = read(offset);
    let controllen = read(offset + word_size) as usize;
    (control, controllen)
}

/// `sendmsg_pack_control()`: set the `msg_control` field of the msghdr, at
/// offset `offset`, keeping the rest.
fn sendmsg_pack_control(msghdr: &mut [u8], offset: usize, word_size: usize, control: u64) {
    msghdr[offset..offset + word_size].copy_from_slice(&control.to_ne_bytes()[..word_size]);
}

/// The layout of a control message for the tracee ABI, as
/// `handle_sendmsg_enter_end()` computes it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct CmsgLayout {
    /// Where `msg_control` is in the struct msghdr: 16 for a 32-bit ABI on a
    /// 64-bit kernel, 32 otherwise (offsetof on the host msghdr).
    pub control_offset: usize,
    /// The size of a word of the ABI.
    pub word_size: usize,
    /// `sizeof(struct cmsghdr)`: 12 for a 32-bit ABI on a 64-bit kernel, 16
    /// otherwise.
    pub sizeof_cmsghdr: usize,
    /// `sizeof(long) - 1`: 3 for a 32-bit ABI on a 64-bit kernel, 7 otherwise.
    pub alignofmask_cmsghdr: usize,
}

impl CmsgLayout {
    /// The layout of the tracee ABI: the 64-bit one, or the 32-bit one when
    /// `is_32on64_mode`.
    pub fn new(is_32on64_mode: bool) -> CmsgLayout {
        if is_32on64_mode {
            CmsgLayout {
                control_offset: 16,
                word_size: 4,
                sizeof_cmsghdr: 12,
                alignofmask_cmsghdr: 3,
            }
        } else {
            CmsgLayout {
                control_offset: std::mem::offset_of!(LibcMsghdr, msg_control),
                word_size: std::mem::size_of::<usize>(),
                sizeof_cmsghdr: std::mem::size_of::<LibcCmsghdr>(),
                alignofmask_cmsghdr: std::mem::size_of::<std::ffi::c_long>() - 1,
            }
        }
    }
}

/// `struct msghdr` of the C library, for its field offsets.
#[repr(C)]
struct LibcMsghdr {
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
struct LibcCmsghdr {
    cmsg_len: usize,
    cmsg_level: i32,
    cmsg_type: i32,
}

/// Port of `handle_sendmsg_enter_end()` (`extension/fake_id0/sendmsg.c`):
/// rewrite the SCM_CREDENTIALS control messages of a sendmsg(2) with the uid
/// and gid PRoot really has, since the tracee's are only emulated.
///
/// `msghdr` is the struct msghdr read from the tracee, `layout` the tracee
/// ABI's sizes, `read_control` reads `msg_controllen` bytes at
/// `msg_control` from it (failing with -errno), `alloc_mem` is the C's
/// `alloc_mem(tracee, size)` (`None` on failure) and `write_data` its
/// `write_data(tracee, dst, src, size)`. `Err(status)` is the C's error
/// return; the caller then gives up. Like the C, the rewritten control
/// buffer goes to a new allocation and the tracee's own buffer is left
/// alone; the returned msghdr points at the new one, for the caller to
/// write back.
pub fn sendmsg_rewrite(
    msghdr: &[u8],
    layout: CmsgLayout,
    real_uid: u32,
    real_gid: u32,
    read_control: impl FnOnce(u64, usize) -> Result<Vec<u8>, i32>,
    alloc_mem: impl FnOnce(usize) -> Option<u64>,
    write_data: impl FnOnce(u64, &[u8]) -> Result<(), i32>,
) -> Result<SendmsgRewrite, i32> {
    let mut rewrite = SendmsgRewrite::default();

    let (msg_control, msg_controllen) =
        sendmsg_unpack_control_and_len(msghdr, layout.control_offset, layout.word_size);
    if msg_control == 0 || msg_controllen == 0 {
        return Ok(rewrite);
    }
    if msg_controllen > MAX_CONTROLLEN {
        // The C warns and leaves the message alone.
        return Ok(rewrite);
    }

    let control = read_control(msg_control, msg_controllen)?;
    let fixup = sendmsg_fixup_credentials(
        &control,
        layout.sizeof_cmsghdr,
        layout.alignofmask_cmsghdr,
        real_uid,
        real_gid,
    );
    if !fixup.modified {
        return Ok(rewrite);
    }

    // A new buffer in the tracee: the C never changes the one the guest made.
    let Some(new_control) = alloc_mem(msg_controllen) else {
        return Err(-12); // -ENOMEM
    };
    if write_data(new_control, &fixup.control).is_err() {
        // The C reports -ENOMEM whatever write_data failed with.
        return Err(-12);
    }

    let mut new_msghdr = msghdr.to_vec();
    sendmsg_pack_control(
        &mut new_msghdr,
        layout.control_offset,
        layout.word_size,
        new_control,
    );
    rewrite.msghdr = Some(new_msghdr);
    Ok(rewrite)
}

/// Port of `static void exchange_meta_files(char meta_path[PATH_MAX],
/// char new_meta_path[PATH_MAX], Config *config)` (`extension/fake_id0/rename.c`):
/// swap the meta files of the two paths a renameat2(RENAME_EXCHANGE)
/// exchanged. When only one of them has a meta file, it moves to the other.
pub fn exchange_meta_files(meta_path: &[u8], new_meta_path: &[u8], config: &FakeId) {
    let old_exists = path_exists(meta_path) == 0;
    let new_exists = path_exists(new_meta_path) == 0;

    let old = if old_exists {
        Some(read_meta_file(meta_path, config))
    } else {
        None
    };
    let new = if new_exists {
        Some(read_meta_file(new_meta_path, config))
    } else {
        None
    };

    match old {
        Some((mode, uid, gid)) => {
            write_meta_file(new_meta_path, mode, uid, gid, false, config);
        }
        None => {
            if new_exists {
                unlink_file(new_meta_path);
            }
        }
    }

    match new {
        Some((mode, uid, gid)) => {
            write_meta_file(meta_path, mode, uid, gid, false, config);
        }
        None => {
            if old_exists {
                unlink_file(meta_path);
            }
        }
    }
}

/// `unlink(2)`, ignoring the error as the C does.
fn unlink_file(path: &[u8]) {
    use std::os::unix::ffi::OsStrExt;
    let _ = std::fs::remove_file(std::ffi::OsStr::from_bytes(path));
}

/// What [`handle_l2s_meta_event`] asks the caller to do.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum L2sMetaAction {
    /// Nothing to do: there is no meta file.
    Nothing,
    /// Move the meta file, as the C's `rename(old_meta, new_meta)`.
    Rename { from: Vec<u8>, to: Vec<u8> },
    /// Remove the meta file, as the C's `unlink(meta_path)`.
    Unlink { path: Vec<u8> },
    /// The meta path of the event's path could not be built: the error the
    /// C returns.
    Error(i32),
}

/// Port of the `LINK2SYMLINK_RENAME` and `LINK2SYMLINK_UNLINK` cases of
/// `fake_id0_callback()` (`extension/fake_id0/fake_id0.c`): link2symlink moves
/// or removes a file, its meta file follows, so that the meta files stay
/// with the files they describe. `rename` tells which event it is, and
/// `old_path`/`new_path` are the C's `data1`/`data2`.
pub fn handle_l2s_meta_event(rename: bool, old_path: &[u8], new_path: &[u8]) -> L2sMetaAction {
    let old_meta = match get_meta_path(old_path) {
        Ok(meta) => meta,
        Err(status) => return L2sMetaAction::Error(status),
    };

    // If the meta file doesn't exist, get out.
    if path_exists(&old_meta) != 0 {
        return L2sMetaAction::Nothing;
    }

    if !rename {
        return L2sMetaAction::Unlink { path: old_meta };
    }

    match get_meta_path(new_path) {
        Ok(new_meta) => L2sMetaAction::Rename {
            from: old_meta,
            to: new_meta,
        },
        Err(status) => L2sMetaAction::Error(status),
    }
}

/// `offsetof(struct stat, st_uid)` of the host ABI (arm64: 24, x86_64: 28).
pub const OFFSETOF_STAT_UID_64: i64 = std::mem::offset_of!(libc::stat, st_uid) as i64;
/// `offsetof(struct stat, st_gid)` of the host ABI (arm64: 28, x86_64: 32).
pub const OFFSETOF_STAT_GID_64: i64 = std::mem::offset_of!(libc::stat, st_gid) as i64;
/// `OFFSETOF_STAT_UID_32` of a 32-bit tracee on x86_64 and arm64 (24).
pub const OFFSETOF_STAT_UID_32: i64 = 24;
/// `OFFSETOF_STAT_GID_32` of a 32-bit tracee on x86_64 and arm64 (28).
pub const OFFSETOF_STAT_GID_32: i64 = 28;

/// Port of `offsetof_stat_uid()` (`tracee/abi.h`): the offset of the 'uid'
/// field in a 'stat' structure according to the ABI currently used by the
/// tracee, `thirty_two` being [`is_32on64_mode`] of it.
pub fn offsetof_stat_uid(thirty_two: bool) -> i64 {
    if thirty_two {
        OFFSETOF_STAT_UID_32
    } else {
        OFFSETOF_STAT_UID_64
    }
}

/// Port of `offsetof_stat_gid()` (`tracee/abi.h`): the offset of the 'gid'
/// field, as [`offsetof_stat_uid`].
pub fn offsetof_stat_gid(thirty_two: bool) -> i64 {
    if thirty_two {
        OFFSETOF_STAT_GID_32
    } else {
        OFFSETOF_STAT_GID_64
    }
}

/// What [`override_stat_owner`] writes back: the ids of the stat structure.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct StatOwner {
    /// The uid at `uid_offset`.
    pub uid: u32,
    /// The gid at `gid_offset`.
    pub gid: u32,
}

/// Port of `void override_stat_owner(Tracee *tracee, const Config *config,
/// word_t address)` (`extension/fake_id0/stat.c`): report the files the
/// current user owns as owned by the user `config` pretends to be, in the
/// 'stat' structure at `address`. Errors are not fatal there: an unreadable
/// id is 0.
///
/// `read_id(offset)` reads a 32-bit id from the tracee's memory at
/// `address + offset` (`None` on error), `uid_offset` and `gid_offset` are
/// `offsetof_stat_uid()` and `offsetof_stat_gid()`, and `host_uid`/`host_gid`
/// are `get_host_uid()`/`get_host_gid()`.
///
/// Returns the ids to write, or `None` where nothing is written.
pub fn override_stat_owner(
    config: &FakeId,
    uid_offset: i64,
    gid_offset: i64,
    host_uid: u32,
    host_gid: u32,
    read_id: &mut dyn FnMut(i64) -> Option<u32>,
) -> Option<StatOwner> {
    // The adjacent ids are read together; a failed read is not fatal.
    let (uid, gid) = if gid_offset == uid_offset + 4 {
        // One 8-byte access in the C: it either reads both or fails.
        match (read_id(uid_offset), read_id(gid_offset)) {
            (Some(uid), Some(gid)) => (uid, gid),
            _ => (0, 0),
        }
    } else {
        (
            read_id(uid_offset).unwrap_or(0),
            read_id(gid_offset).unwrap_or(0),
        )
    };

    // Override only if the file is owned by the current user.
    let override_uid = uid == host_uid;
    let override_gid = gid == host_gid;

    if override_uid && override_gid && gid_offset == uid_offset + 4 {
        return Some(StatOwner {
            uid: config.suid,
            gid: config.sgid,
        });
    }

    if override_uid || override_gid {
        return Some(StatOwner {
            uid: if override_uid { config.suid } else { uid },
            gid: if override_gid { config.sgid } else { gid },
        });
    }

    None
}

/// `F_OK`, `R_OK`, `W_OK`, `X_OK` (`unistd.h`).
pub const F_OK: i32 = 0;
pub const R_OK: i32 = 4;
pub const W_OK: i32 = 2;
pub const X_OK: i32 = 1;

/// Port of `int handle_access_enter_end(Tracee *tracee, Reg path_sysarg,
/// Reg mode_sysarg, Reg dirfd_sysarg, Config *config)`
/// (`extension/fake_id0/access.c`), once the path is read and its
/// directories checked: the permission check against the meta file.
///
/// `mode` is the access(2) mode, `perms` the permission digit
/// `get_permissions(meta_path, config, 1)` gives (the real ids are used).
/// Returns -EACCES when one of the asked permissions is missing, 0
/// otherwise.
pub fn access_permitted(mode: i32, perms: i32) -> i32 {
    // Only care about calls checking permissions: the C's
    // `if (mode & F_OK) return 0;` never fires, F_OK being 0, and a
    // mode of F_OK asks nothing, which the mask below already answers.

    let mut mask = 0;
    if mode & R_OK == R_OK {
        mask += 4;
    }
    if mode & W_OK == W_OK {
        mask += 2;
    }
    if mode & X_OK == X_OK {
        mask += 1;
    }

    if perms & mask != mask {
        return EACCES;
    }
    0
}

/// Port of `int get_fd_path(Tracee *tracee, char path[PATH_MAX], Reg
/// fd_sysarg, RegVersion version)` (`extension/fake_id0/helper_functions.c`):
/// the path a descriptor argument stands for. `IGNORE_SYSARG` is the guest
/// root, `AT_FDCWD` the working directory, and another descriptor the file
/// it is open on. If the path does not belong to the guestfs, returns 1.
///
/// `fd` is `peek_reg(tracee, version, fd_sysarg)`, `getcwd` the C's
/// `getcwd2()`, `readlink_proc_pid_fd` the C's of that name and
/// `in_guestfs` the C's `belongs_to_guestfs()`. `path` is put in `path`.
pub fn get_fd_path(
    fd: u64,
    path: &mut Vec<u8>,
    getcwd: &mut dyn FnMut() -> Result<Vec<u8>, i32>,
    readlink_proc_pid_fd: &mut dyn FnMut(u64, &mut Vec<u8>) -> i32,
    in_guestfs: &mut dyn FnMut(&[u8]) -> bool,
) -> i32 {
    if fd != IGNORE_SYSARG as u64 {
        if fd as i32 as i64 == AT_FDCWD as i64 {
            // AT_CWD translates to -100, so replace it with a
            // canonicalized version.
            match getcwd() {
                Ok(cwd) => *path = cwd,
                Err(status) => return status,
            }
        } else {
            // The C returns the readlink error (-EBADF, -ENAMETOOLONG).
            let status = readlink_proc_pid_fd(fd, path);
            if status < 0 {
                return status;
            }
        }
    } else {
        // The root of the guestfs is the relative path of __at calls with
        // no descriptor.
        *path = b"/".to_vec();
    }

    if !in_guestfs(path) {
        return 1;
    }
    0
}

/// `translate_path(tracee, path, AT_FDCWD, original, true)`: the guest path
/// translated to a host one.
pub type TranslatePath = dyn FnMut(&[u8]) -> Result<Vec<u8>, i32>;

/// Port of `int read_sysarg_path(Tracee *tracee, char path[PATH_MAX], Reg
/// path_sysarg, RegVersion version)` (`extension/fake_id0/helper_functions.c`):
/// the path a syscall argument points to, or 1 if it does not belong to the
/// guestfs. `path` is put in `path`.
///
/// `address` is `peek_reg(tracee, bank, path_sysarg)`, `read_string` reads
/// the tracee's string at an address, `translate_path` the C's
/// `translate_path(tracee, path, AT_FDCWD, original, true)` and
/// `in_guestfs` the C's `belongs_to_guestfs()`.
pub fn read_sysarg_path(
    bank: Bank,
    address: u64,
    path: &mut Vec<u8>,
    read_string: &mut dyn FnMut(u64, usize) -> Result<Vec<u8>, i32>,
    translate_path: &mut TranslatePath,
    in_guestfs: &mut dyn FnMut(&[u8]) -> bool,
) -> i32 {
    // CURRENT is already canonicalized. MODIFIED is used for exit calls
    // because on ARM architectures the result to a system call is placed in
    // SYSARG_1: using MODIFIED allows the original path to be read. ORIGINAL
    // is necessary for execve(2) because of the modifications PRoot makes to
    // the path of the executable.
    let size = match bank {
        Bank::Modified => match read_string(address, PATH_MAX) {
            Ok(string) => {
                let size = string.len() as i32;
                *path = c_string(&string).to_vec();
                size
            }
            Err(status) => return status,
        },
        Bank::Current => match read_string(address, PATH_MAX) {
            Ok(string) => {
                let size = string.len() as i32;
                *path = c_string(&string).to_vec();
                size
            }
            Err(status) => return status,
        },
        Bank::Original => {
            let original = match read_string(address, PATH_MAX) {
                Ok(string) => string,
                Err(status) => return status,
            };
            match translate_path(&original) {
                Ok(translated) => {
                    *path = c_string(&translated).to_vec();
                    original.len() as i32
                }
                Err(status) => return status,
            }
        }
    };

    if size < 0 {
        return size;
    }
    if size as usize >= PATH_MAX {
        return ENAMETOOLONG;
    }

    // If a path does not belong to the guestfs, a handler either exits with
    // 0 or sets the syscall to void (chmod and chown). Checking only needs
    // to happen if the path actually exists: some package installations
    // fail otherwise, as they try to create symlinks with null targets.
    if !path.is_empty() && !in_guestfs(path) {
        return 1;
    }
    0
}

/// `UTIME_NOW` and `UTIME_OMIT` (`sys/stat.h`).
pub const UTIME_NOW: i64 = (1 << 30) - 1;
pub const UTIME_OMIT: i64 = (1 << 30) - 2;

/// Port of `int handle_utimensat_enter_end(Tracee *tracee, Reg dirfd_sysarg,
/// Reg path_sysarg, Reg times_sysarg, Config *config)`
/// (`extension/fake_id0/utimensat.c`), once the path is known: whether the
/// call would pass, according to the meta file.
///
/// `times` is `Some((atime_nsec, mtime_nsec, atime_valid, mtime_valid))` when
/// the times argument is not NULL, as read (a field the C's `read_data()`
/// couldn't read is 0); `owner`, `mode`, `group` are the meta file's, as
/// `read_meta_file()` answers; `perms` is `get_permissions(meta_path, config,
/// 0)`.
///
/// Returns -EACCES when the user isn't the owner (nor root), or lacks write
/// permission, 0 otherwise.
pub fn utimensat_permitted(
    times: Option<(i64, i64, bool, bool)>,
    config: &FakeId,
    meta: MetaEntry,
    perms: i32,
) -> i32 {
    // Only care about calls that attempt to change something.
    if let Some((atime_nsec, mtime_nsec, atime_valid, mtime_valid)) = times {
        let atime_now = atime_valid && atime_nsec == UTIME_NOW;
        let mtime_now = mtime_valid && mtime_nsec == UTIME_NOW;
        if !atime_now && !mtime_now {
            return 0;
        }
    }

    // Current user must be owner of file or root.
    let (_, owner, _) = meta;
    if config.euid != owner && config.euid != 0 {
        return EACCES;
    }

    // If write permissions are on the file, continue.
    if perms & 2 != 2 {
        return EACCES;
    }

    0
}

/// The extended attribute an ACL is set through (`ACL_ACCESS_XATTR`).
pub const ACL_ACCESS_XATTR: &[u8] = b"system.posix_acl_access";

/// Port of `int handle_acl_enter_end(Tracee *tracee, Reg path_sysarg, Reg
/// fd_sysarg, Config *config)` (`extension/fake_id0/chmod.c`).
///
/// An ACL is only tracked when it is set on the access ACL attribute of a
/// file of the guestfs that has a meta file, by its owner or root: the path is
/// then left pending (`pending`) for `handle_acl_exit_end()`, which copies the
/// permission bits the kernel derives from it. Any other call is left to the
/// kernel.
///
/// `name` is the attribute name the SYSARG_2 address holds (the C reads
/// `sizeof(ACL_ACCESS_XATTR)` bytes, NUL included); `target` is
/// `get_target_path()`'s status and path.
///
/// Returns -EPERM when the user may not set the ACL, 0 otherwise; `pending`
/// is set to the path to track.
pub fn handle_acl_enter_end(
    name: &[u8],
    target: i32,
    path: &[u8],
    meta_exists: bool,
    config: &FakeId,
    owner: u32,
    pending: &mut Option<Vec<u8>>,
) -> i32 {
    *pending = None;

    // The name must be the ACL attribute, read whole and NUL terminated:
    // read_string() answers the length with the NUL.
    if name.len() != ACL_ACCESS_XATTR.len() + 1
        || name.last() != Some(&0)
        || &name[..name.len() - 1] != ACL_ACCESS_XATTR
    {
        return 0;
    }

    if target != 0 || !meta_exists {
        return 0;
    }

    if config.euid != owner && config.euid != 0 {
        return EPERM;
    }

    *pending = Some(path.to_vec());
    0
}

/// Port of `int handle_acl_exit_end(Tracee *tracee, Config *config)`
/// (`extension/fake_id0/chmod.c`): copies the permission bits the real file
/// got from the ACL into the meta file (keeping its set-id bits), when the
/// syscall succeeded, the meta file exists and the file can be lstat'ed,
/// then gives the real file back the mode `get_real_mode()` keeps.
///
/// `pending` is the path `handle_acl_enter_end()` left, `result` the syscall
/// result, `statl_mode` the file's mode (`None` if lstat failed), `read_meta`
/// the meta file's content, and `meta` its operations.
///
///
/// Returns whether the meta file was written; the pending path is always
/// forgotten afterwards.
pub fn handle_acl_exit_end(
    pending: &mut Option<Vec<u8>>,
    result: i32,
    statl_mode: Option<u32>,
    read_meta: MetaEntry,
    meta: &mut dyn AclExitMetaFile,
) -> bool {
    if pending.take().is_none() {
        return false;
    }

    if result != 0 || !meta.exists() {
        return false;
    }
    let statl_mode = match statl_mode {
        Some(mode) => mode,
        None => return false,
    };

    let (mode, owner, group) = read_meta;
    let mode = (mode & 0o7000) | (statl_mode & 0o777);
    if meta.write((mode, owner, group)) != 0 {
        return false;
    }

    let real_mode = meta.real_mode(mode);
    if real_mode != statl_mode & 0o7777 {
        meta.chmod(real_mode);
    }
    true
}

/// The meta file operations of [`handle_acl_exit_end`].
pub trait AclExitMetaFile {
    /// `path_exists(meta_path) == 0`.
    fn exists(&self) -> bool;
    /// `write_meta_file(meta_path, mode, owner, group, 0, config)`.
    fn write(&mut self, meta: MetaEntry) -> i32;
    /// `get_real_mode(mode, config->pending_path)`.
    fn real_mode(&mut self, mode: u32) -> u32;
    /// `chmod(config->pending_path, mode)`.
    fn chmod(&mut self, mode: u32);
}

/// Port of `int handle_chmod_enter_end(Tracee *tracee, Reg path_sysarg,
/// Reg mode_sysarg, Reg fd_sysarg, Reg dirfd_sysarg, Config *config)`
/// (`extension/fake_id0/chmod.c`), once the path is known: the checks a
/// chmod makes against the meta file, and the mode to let the kernel apply.
///
/// `call_mode` is the mode argument (masked to 0o7777), `config` the current
/// ids, `owner` the meta file's owner, `real_mode` the mode `get_real_mode()`
/// gives the real file.
///
/// Returns -EPERM when the user may not change the mode, or the real mode to
/// poke in the mode argument, and the mode left pending for the exit stage.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ChmodEnter {
    /// The syscall goes on, with this real mode to apply.
    Apply(u32),
    /// The syscall fails with this error.
    Deny(i32),
}

/// [`handle_chmod_enter_end`]: the C's decision, with the real mode as a
/// parameter of `real_mode(mode)` (it depends on the file).
pub fn handle_chmod_enter_end(
    call_mode: u32,
    config: &FakeId,
    owner: u32,
    real_mode: impl FnOnce(u32) -> u32,
) -> ChmodEnter {
    let call_mode = call_mode & 0o7777;

    if config.euid != owner && config.euid != 0 {
        return ChmodEnter::Deny(EPERM);
    }

    // The kernel may still reject the call: the meta file is written only
    // once it has applied the mode.
    ChmodEnter::Apply(real_mode(call_mode))
}

/// Port of `int handle_chmod_exit_end(Tracee *tracee, Config *config)`'s
/// decision (`extension/fake_id0/chmod.c`): the meta file of the pending
/// path is written with the pending mode only if the kernel applied it
/// (`result == 0`) and it still exists.
///
/// Returns `Some((owner, group, mode))` to write, `None` to write nothing.
/// The pending path is always forgotten afterwards.
pub fn handle_chmod_exit_end(
    pending: Option<(u32, MetaEntry)>,
    result: i32,
    meta_exists: bool,
) -> Option<MetaEntry> {
    let (pending_mode, (_, owner, group)) = pending?;
    if result == 0 && meta_exists {
        return Some((pending_mode, owner, group));
    }
    None
}

/// Port of `int handle_chown_enter_end(Tracee *tracee, Reg path_sysarg,
/// Reg owner_sysarg, Reg group_sysarg, Reg fd_sysarg, Reg dirfd_sysarg,
/// Config *config)` (`extension/fake_id0/chown.c`)'s userland checks, once
/// the path is known: which owner and group the meta file is written with.
///
/// `owner`/`group` are the syscall arguments (u32::MAX for -1),
/// `read_meta` the meta file's content.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ChownEnter {
    /// Rewrite the meta file with these ids (and the mode it had), then
    /// answer the syscall itself (the C sets it to getuid).
    Write {
        owner: u32,
        group: u32,
        /// What to poke in the owner argument, if anything.
        poke_owner: Option<u32>,
    },
    /// Leave the meta file alone, and answer the syscall (getuid).
    Answer,
    /// Fail with this error.
    Deny(i32),
}

/// Port of the app build's `handle_chown_enter_end()` (`extension/fake_id0/
/// chown.c`, without USERLAND): swap the emulated ids for the host ones in
/// the chown(2) arguments, so the kernel has a chance of accepting it.
///
/// `owner`/`group` are the ORIGINAL arguments, `host_uid`/`host_gid` are
/// `get_host_uid()`/`get_host_gid()`. Returns what to poke in each argument,
/// if anything.
pub fn swap_chown_ids(
    owner: u32,
    group: u32,
    config: &FakeId,
    host_uid: u32,
    host_gid: u32,
) -> (Option<u32>, Option<u32>) {
    (
        (owner == config.ruid).then_some(host_uid),
        (group == config.rgid).then_some(host_gid),
    )
}

/// [`handle_chown_enter_end`].
pub fn handle_chown_enter_end(
    owner: u32,
    group: u32,
    config: &FakeId,
    read_meta: MetaEntry,
) -> ChownEnter {
    let (_, read_owner, read_group) = read_meta;

    // A -1 argument means "unchanged": the meta file's value is kept.
    let owner = if owner == u32::MAX { read_owner } else { owner };
    let group = if group == u32::MAX { read_group } else { group };

    if config.euid == 0 {
        return ChownEnter::Write {
            owner,
            group,
            poke_owner: None,
        };
    }

    if config.euid == read_owner {
        return ChownEnter::Write {
            owner: read_owner,
            group,
            poke_owner: Some(read_owner),
        };
    }

    ChownEnter::Deny(EPERM)
}

/// `O_*` flags of open(2) (`fcntl.h`), as the C uses them.
pub const O_ACCMODE: u64 = 0o3;
/// `O_PATH`.
pub const O_PATH: u64 = 0o10000000;
pub const O_RDONLY: u64 = 0;
pub const O_WRONLY: u64 = 0o1;
pub const O_RDWR: u64 = 0o2;
pub const O_CREAT: u64 = 0o100;
pub const O_EXCL: u64 = 0o200;
pub const O_NOFOLLOW: u64 = 0o400000;

/// `strtol(string, &end, 10)` when it read a whole number ending at the NUL
/// without overflow (`errno == 0`): the value.
fn strtol_whole(string: &[u8]) -> Option<i64> {
    let mut at = 0;
    while at < string.len() && string[at].is_ascii_whitespace() {
        at += 1;
    }
    let negative = match string.get(at) {
        Some(b'+') => {
            at += 1;
            false
        }
        Some(b'-') => {
            at += 1;
            true
        }
        _ => false,
    };
    let start = at;
    let mut value: i64 = 0;
    while let Some(digit) = string.get(at).filter(|c| c.is_ascii_digit()) {
        value = value
            .checked_mul(10)?
            .checked_add(i64::from(digit - b'0'))?;
        at += 1;
    }
    if at == start || at != string.len() {
        return None;
    }
    Some(if negative { -value } else { value })
}

/// Port of the openat(2) rewrite of the app build's `handle_sysenter_end()`
/// (`extension/fake_id0/fake_id0.c`, without USERLAND): with fake root, an
/// open(2) of `/proc/<pid>/fd/<N>` is turned into `dup(N)`, so the kernel
/// doesn't re-check that the descriptor's target (a pty owned by root, say)
/// is accessible to the real uid.
///
/// `path` is the translated path of the argument, `requested_flags` the
/// open flags, `read_fdinfo_flags` the "flags:" line of
/// `/proc/<pid>/fdinfo/<N>` (None when unreadable or absent) and
/// `stat_is_regular` whether stat(2) of the path succeeds on a regular file.
///
/// Returns the descriptor to `dup(2)` (the syscall becomes `dup` with it as
/// SYSARG_1), or None to leave the open alone.
pub fn openat_to_dup(
    euid: u32,
    pid: i32,
    path: &[u8],
    requested_flags: u64,
    read_fdinfo_flags: impl FnOnce(i32) -> Option<u32>,
    stat_is_regular: impl FnOnce(&[u8]) -> bool,
) -> Option<i32> {
    // Only apply when the tracee has fake root (DAC override).
    if euid != 0 {
        return None;
    }

    let path = c_string(path);
    let prefix = format!("/proc/{pid}/fd/");
    let rest = path.strip_prefix(prefix.as_bytes())?;

    // strtol() must read a number that ends the path; the (int) cast of the
    // C can wrap, and a negative one is refused.
    let fd_num = strtol_whole(rest)? as i32;
    if fd_num < 0 {
        return None;
    }

    let fdinfo_flags = read_fdinfo_flags(fd_num);
    let existing_flags = fdinfo_flags.unwrap_or(0);

    // dup() inherits O_PATH, where lseek/read/write return EBADF: the
    // kernel reopening the file with the requested flags is what the
    // safe_open() pattern wants.
    if existing_flags & O_PATH as u32 != 0 {
        return None;
    }

    // dup() shares the open file description, so it keeps the existing
    // access mode: a regular file reopened with another mode must go to the
    // kernel (a reduced-access handle, typically).
    if let Some(existing_flags) = fdinfo_flags {
        if (existing_flags & O_ACCMODE as u32) != (requested_flags as u32 & O_ACCMODE as u32)
            && stat_is_regular(path)
        {
            return None;
        }
    }

    Some(fd_num)
}

/// Port of the open/openat/creat exit stage of `handle_sysexit_end()`
/// (`extension/fake_id0/fake_id0.c`, USERLAND only): a meta file created for
/// a file that no longer exists is removed.
///
/// `file_exists` and `meta_exists` are the C's `path_exists(path) == 0` and
/// `path_exists(meta_path) == 0`. Returns the meta path to unlink, if any.
pub fn remove_meta_file_of_a_gone_file(
    file_exists: bool,
    meta_path: &[u8],
    meta_exists: bool,
) -> Option<Vec<u8>> {
    // If the file exists, it doesn't matter if a metafile exists.
    if file_exists {
        return None;
    }
    // If the metafile exists and the original file does not, delete it.
    if meta_exists {
        Some(meta_path.to_vec())
    } else {
        None
    }
}

/// Port of `int handle_open_enter_end(Tracee *tracee, Reg fd_sysarg, Reg
/// path_sysarg, Reg flags_sysarg, Reg mode_sysarg, Config *config)`
/// (`extension/fake_id0/open.c`), once the path is known: what an open(2)
/// does to the meta file.
///
/// `flags` is the flags argument (or O_CREAT for creat(2), whose flags
/// argument is IGNORE_SYSARG), `orig_exists`/`meta_exists` say whether the
/// file and its meta file exist, `mode` is the mode argument, and `perms`
/// the permission digit of the meta file (`get_permissions()`). The
/// directory checks the C makes before are [`check_dir_perms`]'s.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum OpenEnter {
    /// Nothing to do.
    Nothing,
    /// Poke `poke_mode` in the mode argument, write a meta file with
    /// `meta_mode` (the umask is applied there) for these owner and group,
    /// then continue.
    WriteMeta {
        poke_mode: u32,
        meta_mode: u32,
        owner: u32,
        group: u32,
    },
    /// Fail with this error.
    Deny(i32),
}

/// [`handle_open_enter_end`]: the C's decisions.
pub fn handle_open_enter_end(
    flags: u64,
    orig_exists: bool,
    meta_exists: bool,
    mode: u32,
    config: &FakeId,
    perms: i32,
) -> OpenEnter {
    // If the meta file doesn't exist and we aren't creating a new file, get
    // out.
    if !meta_exists && (flags & O_CREAT) != O_CREAT {
        return OpenEnter::Nothing;
    }

    if (flags & O_CREAT) == O_CREAT {
        // Many open calls include O_CREAT even if the file exists: its
        // permissions still need to be checked.
        if !orig_exists {
            // The kernel gets at least 0700 for the owner; the meta file
            // records the mode the file will have, umask applied.
            return OpenEnter::WriteMeta {
                poke_mode: mode | 0o700,
                meta_mode: mode,
                owner: config.euid,
                group: config.egid,
            };
        }
    }

    let access_mode = flags & O_ACCMODE;
    if (access_mode == O_WRONLY && (perms & 2) != 2)
        || (access_mode == O_RDONLY && (perms & 4) != 4)
        || (access_mode == O_RDWR && (perms & 6) != 6)
    {
        return OpenEnter::Deny(EACCES);
    }

    OpenEnter::Nothing
}

/// Port of `int handle_mk_enter_end(Tracee *tracee, Reg fd_sysarg, Reg
/// path_sysarg, Reg mode_sysarg, Config *config)`'s decision
/// (`extension/fake_id0/mk.c`), once the path is known: a mkdir/mknod
/// writes the meta file of the file it creates.
///
/// `orig_exists` says whether the path exists (the syscall then returns
/// EEXIST by itself), `mode` is the mode argument.
///
/// Returns `(poke_mode, meta_mode)` (`None` for nothing to do): the kernel
/// gets `mode|0700`, the meta file records `mode` (umask applied).
pub fn handle_mk_enter_end(orig_exists: bool, mode: u32) -> Option<(u32, u32)> {
    if orig_exists {
        return None;
    }
    Some((mode | 0o700, mode))
}

/// Port of `int handle_rename_exit_end(Tracee *tracee, Reg oldpath_sysarg,
/// Reg newpath_sysarg, Reg flags_sysarg, Config *config)`
/// (`extension/fake_id0/rename.c`), once the kernel renamed: the meta file is
/// moved along with the file.
///
/// `flags` is the renameat2 flags (0 when none), `old_exists` whether the old
/// path still exists (it does after an exchange, or a whiteout), and
/// `old_meta`/`new_meta` whether the two meta files exist.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RenameExit {
    /// Exchange the two meta files (RENAME_EXCHANGE).
    Exchange,
    /// Move the old meta file to the new path.
    Move,
    /// Nothing to do.
    Nothing,
}

/// RENAME_EXCHANGE and RENAME_WHITEOUT (`linux/fs.h`).
pub const RENAME_EXCHANGE: u32 = 1 << 1;
pub const RENAME_WHITEOUT: u32 = 1 << 2;

/// [`handle_rename_exit_end`]: the C's decision.
pub fn handle_rename_exit_end(
    result: i32,
    flags: u32,
    old_exists: bool,
    old_meta_exists: bool,
) -> RenameExit {
    // A call the kernel refused leaves the meta files where they are.
    if result != 0 {
        return RenameExit::Nothing;
    }

    if flags & RENAME_EXCHANGE != 0 {
        return RenameExit::Exchange;
    }

    // rename(2) does nothing when both names are links to the same file: the
    // old name still exists, and the meta file stays with it. After a
    // RENAME_WHITEOUT the old name exists too, as a whiteout.
    if flags & RENAME_WHITEOUT == 0 && old_exists {
        return RenameExit::Nothing;
    }

    if !old_meta_exists {
        return RenameExit::Nothing;
    }

    RenameExit::Move
}

/// Port of `static void remove_orphaned_meta_files(char path[PATH_MAX])`
/// (`extension/fake_id0/unlink.c`): delete the meta files in the directory at
/// `path` if nothing else is there and none of their files exists, so that
/// the directory can be removed. Such orphaned meta files are invisible to
/// the guest when hidden_files is on, and they would make rmdir(2) fail with
/// ENOTEMPTY.
///
/// `entries` is the directory's listing, `file_exists` the C's
/// `lstat(entry_path, &statl) == 0 || errno != ENOENT` (true when the file
/// exists, or the lstat failed for another reason than ENOENT), and
/// `unlink` the C's `unlink(entry_path)`.
///
/// Entries are checked first, then deleted: nothing is deleted unless every
/// entry is an orphaned meta file.
pub fn remove_orphaned_meta_files(
    path: &[u8],
    entries: &[Vec<u8>],
    file_exists: &mut dyn FnMut(&[u8]) -> bool,
    unlink: &mut dyn FnMut(&[u8]) -> i32,
) -> Vec<Vec<u8>> {
    let tag = META_TAG.as_bytes();
    let mut to_delete = Vec::new();

    // Check every entry first, then delete them.
    for entry in entries {
        let name = entry.as_slice();
        if name == b"." || name == b".." {
            continue;
        }
        if !name.starts_with(tag) {
            // Nothing is deleted, not even the meta files seen before.
            return Vec::new();
        }

        // A meta file for an empty name belongs to nothing.
        if name.len() > tag.len() {
            let mut entry_path = path.to_vec();
            entry_path.push(b'/');
            entry_path.extend_from_slice(&name[tag.len()..]);
            if entry_path.len() >= PATH_MAX || file_exists(&entry_path) {
                return Vec::new();
            }
        }
        to_delete.push(entry.clone());
    }

    let mut deleted = Vec::new();
    for name in &to_delete {
        let mut entry_path = path.to_vec();
        entry_path.push(b'/');
        entry_path.extend_from_slice(name);
        if entry_path.len() >= PATH_MAX {
            return deleted;
        }
        unlink(&entry_path);
        deleted.push(name.clone());
    }
    deleted
}

/// What the C's `HostPathAccess` says of a path being translated: the
/// lstat(2) metadata, and whether it is the final component.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct HostPathAccess {
    /// `access->lstat->st_mode`, `None` when lstat(2) wasn't done.
    pub lstat_mode: Option<u32>,
    /// The mode `stat(2)` reports on the path (for a symlink, its target),
    /// when it was asked and succeeded.
    pub stat_mode: Option<u32>,
    /// `access->is_final`: the final component of the path.
    pub is_final: bool,
}

/// The mode arguments of the chmod syscalls, as the C peeks them from the
/// ORIGINAL registers: `SYSARG_2` for chmod, `SYSARG_3` for fchmodat, and
/// `SYSARG_3`/`SYSARG_4` for fchmodat2.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct ChmodModes {
    pub chmod: u32,
    pub fchmodat: u32,
    pub fchmodat2: u32,
    pub fchmodat2_flags: u32,
}

/// What [`override_permissions`] does to a path: the mode to give it now,
/// and the one to restore later.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct PermissionOverride {
    /// The temporary mode, `rwx` for the owner at least.
    pub new_mode: u32,
    /// The mode to restore once the syscall is done.
    pub restore_mode: u32,
}

/// Port of `static void override_permissions(const Tracee *tracee,
/// const char *path, const HostPathAccess *access)`
/// (`extension/fake_id0/fake_id0.c`): force permissions of `path` to "rwx"
/// during the path translation of the current syscall, to simulate
/// CAP_DAC_OVERRIDE. The original permissions are restored later.
///
/// `lstat_mode` is `access->lstat->st_mode` (`None` when `lstat` wasn't
/// done), `stat_mode` the mode `stat(2)` reports for a symlink (the C's
/// target), `is_final` whether it is the final component, and `sysnum` the
/// ORIGINAL syscall number, with `mode_arg` the mode argument the syscall
/// uses (`SYSARG_2` chmod, `SYSARG_3` fchmodat, `SYSARG_3`/`SYSARG_4`
/// fchmodat2).
///
/// Returns `None` when there is nothing to do (no lstat, a failed stat, or
/// already rwx for the owner).
pub fn override_permissions(
    access: &HostPathAccess,
    sysnum: i32,
    modes: &ChmodModes,
) -> Option<PermissionOverride> {
    use stat_mode::*;

    // stat(2) can't succeed where lstat(2) failed -- or was skipped
    // because of the f2fs bug -- and it reports the same as lstat(2) for
    // anything but a symlink.
    let lstat_mode = access.lstat_mode?;

    let perms_mode = if (lstat_mode & S_IFMT) == 0o120000 {
        // A symlink: stat(2) its target.
        access.stat_mode?
    } else {
        lstat_mode
    };

    // Copy the current permissions.
    let mut new_mode = perms_mode & 0o777;

    // Add read and write permissions to everything.
    new_mode |= S_IRUSR | S_IWUSR;

    // Always add 'x' bit to directories.
    if (perms_mode & S_IFMT) == S_IFDIR {
        new_mode |= S_IXUSR;
    }

    // Patch the permissions only if needed.
    if new_mode == perms_mode & 0o777 {
        return None;
    }

    let restore_mode = if !access.is_final {
        // Restore the previous mode of any non final components.
        perms_mode
    } else {
        // The syscalls, by their Sysnum, as the C's switch.
        const AT_SYMLINK_NOFOLLOW: u32 = 0x100;

        match sysnum_rs::sysnum::Sysnum::from_number(sysnum) {
            // For chmod syscalls: restore the new mode of the final
            // component.
            Some(sysnum_rs::sysnum::Sysnum::chmod) => modes.chmod,
            Some(sysnum_rs::sysnum::Sysnum::fchmodat) => modes.fchmodat,
            // The mode of a symlink can't be changed: with
            // AT_SYMLINK_NOFOLLOW the syscall fails with EOPNOTSUPP and
            // leaves everything as is. Don't hand the new mode over to the
            // target of the symlink, which is the file stat(2) looked at:
            // restore its previous mode.
            Some(sysnum_rs::sysnum::Sysnum::fchmodat2) => {
                if (modes.fchmodat2_flags & AT_SYMLINK_NOFOLLOW) != 0
                    && (lstat_mode & S_IFMT) == 0o120000
                {
                    perms_mode
                } else {
                    modes.fchmodat2
                }
            }
            // For stat syscalls: don't touch the mode of the final
            // component.
            Some(
                sysnum_rs::sysnum::Sysnum::fstatat64
                | sysnum_rs::sysnum::Sysnum::lstat
                | sysnum_rs::sysnum::Sysnum::lstat64
                | sysnum_rs::sysnum::Sysnum::newfstatat
                | sysnum_rs::sysnum::Sysnum::oldstat
                | sysnum_rs::sysnum::Sysnum::oldlstat
                | sysnum_rs::sysnum::Sysnum::stat
                | sysnum_rs::sysnum::Sysnum::stat64
                | sysnum_rs::sysnum::Sysnum::statfs
                | sysnum_rs::sysnum::Sysnum::statfs64
                | sysnum_rs::sysnum::Sysnum::statx,
            ) => return None,
            // Otherwise: restore the previous mode of the final component.
            _ => perms_mode,
        }
    };

    Some(PermissionOverride {
        new_mode,
        restore_mode,
    })
}

/// Port of `static void empty_path_at_cwd(const Tracee *tracee, int dir_fd,
/// char path[PATH_MAX], Reg reg, word_t flags)` (`syscall/enter.c`): with
/// AT_EMPTY_PATH in `flags`, an empty `path` makes the kernel act on
/// `dir_fd` itself, that is on the current working directory when it is
/// AT_FDCWD. The tracee's actual cwd is still the host directory PRoot was
/// launched from (the guest one is only emulated), so `path` is replaced
/// with "." in that case: it is then translated against the guest cwd like
/// any other relative path. A NULL pointer, which `get_sysarg_path()` also
/// reports as an empty path, is left as is for the kernel to reject.
pub fn empty_path_at_cwd(dir_fd: i32, path: &mut Vec<u8>, reg_value: u64, flags: u64) {
    const AT_EMPTY_PATH: u64 = 0x1000;
    if path.is_empty() && dir_fd == AT_FDCWD && (flags & AT_EMPTY_PATH) != 0 && reg_value != 0 {
        *path = b".".to_vec();
    }
}

/// Port of `static bool open_derefs_final(word_t flags)`
/// (`syscall/enter.c`): whether opening with these flags follows the final
/// component (REGULAR) or not (SYMLINK).
pub fn open_derefs_final(flags: u64) -> bool {
    (flags & O_NOFOLLOW) == 0 && ((flags & O_EXCL) == 0 || (flags & O_CREAT) == 0)
}

/// Port of `static int handle_perm_err_exit_end(Tracee *tracee, Config *config,
/// bool even_if_not_root)` (`extension/fake_id0/fake_id0.c`): the syscall
/// result to report, once the exit stage runs.
///
/// `sysnum` is the CURRENT syscall number: a call set to PR_getuid or
/// PR_void "succeeded" in altering a meta file correctly, so its result is 0.
/// Then a permission error is overridden when the tracee was supposed to
/// have the capability: root, or `even_if_not_root`.
///
/// Returns the result to poke (the C always returns 0).
pub fn handle_perm_err_exit_end(
    result: i32,
    sysnum: i32,
    config: &FakeId,
    even_if_not_root: bool,
    getuid_sysnum: i32,
    void_sysnum: i32,
) -> i32 {
    // If the call has been set to PR_void, it "succeeded" in altering a
    // meta file correctly.
    if sysnum == getuid_sysnum && result != 0 {
        return 0;
    }
    if sysnum == void_sysnum && result != 0 {
        return 0;
    }

    // Override only permission errors.
    if result != EPERM && result != EACCES {
        return result;
    }

    // Force success if the tracee was supposed to have the capability.
    if even_if_not_root || config.euid == 0 {
        return 0;
    }
    result
}

/// What the C's `deref_fd_link()` calls out to.
pub struct DerefOperations<'a> {
    /// `substitute_binding(tracee, GUEST, link_path)`.
    pub substitute_binding: &'a mut PathOperation<'a>,
    /// `readlink(link_path, referee, sizeof(referee) - 1)`.
    pub readlink: &'a mut PathOperation<'a>,
    /// `detranslate_path(tracee, referee, link_path)`.
    pub detranslate_path: &'a mut DetranslateOperation<'a>,
}

/// A path in, a path or -errno out.
pub type PathOperation<'a> = dyn FnMut(&[u8]) -> Result<Vec<u8>, i32> + 'a;

/// A path and the link it came from in, a path or -errno out.
pub type DetranslateOperation<'a> = dyn FnMut(&[u8], &[u8]) -> Result<Vec<u8>, i32> + 'a;

/// What [`deref_fd_link`] answers: the C's return value, and the paths it
/// rewrote.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct DerefFdLink {
    /// 0: not a descriptor link, 1: dereferenced, -errno: error.
    pub status: i32,
    /// The guest path of the file, rewritten.
    pub guest_path: Vec<u8>,
    /// The host path of the file, if asked for.
    pub host_path: Option<Vec<u8>>,
}

/// Port of `static int deref_fd_link(Tracee *tracee, char guest_path[PATH_MAX],
/// char host_path[PATH_MAX])` (`syscall/enter.c`): dereference `guest_path`,
/// a canonicalized guest path, if it names a descriptor, that is
/// "/proc/<PID>/fd/<FD>": canonicalize() keeps such a link as is when it's
/// the final component (see readlink_proc()), but mount(2) acts on the file
/// it refers to, as does a descriptor opened through it. The guest path of
/// this file is then copied in `guest_path`, and its host path in
/// `host_path` unless `want_host_path` is false.
///
/// `substitute_binding` is the C's (guest to host), `readlink` reads the
/// link, and `detranslate_path` turns the referee back into a guest path.
/// Returns -errno if an error occured, 1 if `guest_path` was a descriptor,
/// 0 otherwise.
pub fn deref_fd_link(
    guest_path: &[u8],
    want_host_path: bool,
    operations: &mut DerefOperations,
) -> DerefFdLink {
    // sscanf(guest_path, "/proc/%d/fd/%d%c", &fd_pid, &fd_number, &extra) != 2
    if !is_proc_fd_link(guest_path) {
        return DerefFdLink {
            status: 0,
            guest_path: guest_path.to_vec(),
            host_path: None,
        };
    }

    let mut link_path = match (operations.substitute_binding)(guest_path) {
        Ok(path) => path,
        Err(status) => {
            return DerefFdLink {
                status,
                guest_path: guest_path.to_vec(),
                host_path: None,
            }
        }
    };
    // strcpy(link_path, guest_path) happens before; the binding
    // substitution may rewrite it.
    if link_path.is_empty() {
        link_path = guest_path.to_vec();
    }

    let referee = match (operations.readlink)(&link_path) {
        Ok(referee) => referee,
        Err(status) => {
            return DerefFdLink {
                status,
                guest_path: guest_path.to_vec(),
                host_path: None,
            }
        }
    };

    // Pipes, sockets, ... don't belong to the file-system.
    if referee.first() != Some(&b'/') {
        return DerefFdLink {
            status: -20, // -ENOTDIR
            guest_path: guest_path.to_vec(),
            host_path: None,
        };
    }

    let host_path = if want_host_path {
        Some(referee.clone())
    } else {
        None
    };

    // The descriptor may have been opened through another guest path than
    // the one detranslation picks, see remember_fd_path().
    match (operations.detranslate_path)(&referee, &link_path) {
        Ok(guest) => DerefFdLink {
            status: 1,
            guest_path: guest,
            host_path,
        },
        Err(status) => DerefFdLink {
            status,
            guest_path: guest_path.to_vec(),
            host_path,
        },
    }
}

/// The `sscanf()` of [`deref_fd_link`]: "/proc/<pid>/fd/<fd>", with nothing
/// after.
fn is_proc_fd_link(path: &[u8]) -> bool {
    let Ok(text) = std::str::from_utf8(path) else {
        return false;
    };
    let Some(rest) = text.strip_prefix("/proc/") else {
        return false;
    };
    let Some((pid, rest)) = rest.split_once("/fd/") else {
        return false;
    };
    pid.parse::<i32>().is_ok() && !rest.is_empty() && rest.parse::<i32>().is_ok()
}

/// Whether `prefix` is `path` or one of its ancestors, as the C's
/// `compare_paths()` says (PATHS_ARE_EQUAL or PATH1_IS_PREFIX).
fn covers(prefix: &[u8], path: &[u8]) -> bool {
    fn trim(path: &[u8]) -> &[u8] {
        match path.split_last() {
            Some((&b'/', rest)) => rest,
            _ => path,
        }
    }
    if prefix.is_empty() || path.is_empty() {
        return false;
    }
    let (prefix, path) = (trim(prefix), trim(path));
    let length_min = prefix.len().min(path.len());
    let sentinel = if prefix.len() < path.len() {
        path.get(length_min).copied().unwrap_or(0)
    } else {
        prefix.get(length_min).copied().unwrap_or(0)
    };
    (sentinel == b'/' || sentinel == 0) && prefix[..length_min] == path[..length_min]
}

/// Port of `static void cover_cwd(Tracee *tracee, const char *guest_path)`
/// (`syscall/enter.c`): remember where the working directory of the tracee
/// is on the host if the mount about to be emulated at `guest_path` covers
/// it. bubblewrap mounts a tmpfs on "/tmp", then asks for the working
/// directory, to go back there from inside the sandbox if it can; started
/// from below "/tmp", it got none.
///
/// `cwd` is the guest working directory, `covered_cwd` what was remembered
/// before (nothing more is done once something is), and `translate_dot`
/// translates "." (returning the host path, or -errno), `is_dir` says
/// whether a host path is a directory.
///
/// Returns the host path to remember, if any.
pub fn cover_cwd(
    guest_path: &[u8],
    cwd: &[u8],
    covered_cwd: Option<&[u8]>,
    translate_dot: impl FnOnce() -> Result<Vec<u8>, i32>,
    is_dir: impl FnOnce(&[u8]) -> bool,
) -> Option<Vec<u8>> {
    if covered_cwd.is_some() {
        return None;
    }

    // compare_paths(): both paths canonical, the trailing slash ignored,
    // compared up to the shorter one, which must then be followed by a '/'.
    if !covers(guest_path, cwd) {
        return None;
    }

    let host_path = translate_dot().ok()?;
    if !is_dir(&host_path) {
        return None;
    }

    Some(host_path)
}

/// `MS_REMOUNT` and `MS_BIND` (`sys/mount.h`).
pub const MS_REMOUNT: u64 = 32;
pub const MS_BIND: u64 = 4096;

/// The arguments of mount(2).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Mount<'a> {
    pub src_user: &'a [u8],
    pub target_user: &'a [u8],
    pub fstype: &'a [u8],
    pub flags: u64,
}

/// The `cover_cwd(tracee, guest_path)` callback of [`MountOperations`].
pub type CoverCwdCallback<'a> = &'a mut dyn FnMut(&[u8]);

/// What the C's `emulate_mount()` calls out to.
pub struct MountOperations<'a> {
    /// `guest_canonicalize(tracee, src_user, guest_path)`.
    pub guest_canonicalize: &'a mut PathOperation<'a>,
    /// `deref_fd_link(tracee, guest_path, host_path)`: the C's status, with
    /// the host path written in the second argument.
    pub deref_source: &'a mut (dyn FnMut(&[u8], &mut Vec<u8>) -> i32 + 'a),
    /// `translate_path(tracee, host_path, AT_FDCWD, src_user, true)`.
    pub translate_source: &'a mut PathOperation<'a>,
    /// `canonicalize_mount_target(tracee, target_user, guest_path)`.
    pub canonicalize_target: &'a mut PathOperation<'a>,
    /// `cover_cwd(tracee, guest_path)`: the C remembers the working
    /// directory on the host when the mount covers it. `None` when the
    /// caller doesn't emulate it.
    pub cover_cwd: Option<CoverCwdCallback<'a>>,
}

/// What [`emulate_mount`] asks the caller to do: the C's early returns,
/// spelled out.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum MountEmulation {
    /// Nothing to emulate.
    Ignored,
    /// Add a binding from the host path to the guest path, and remember
    /// that the guest made a bind mount if this is one.
    Bind {
        host_path: Vec<u8>,
        guest_path: Vec<u8>,
        is_bind: bool,
    },
    /// Add a fresh empty directory binding for a tmpfs (see
    /// insort_tmpfs_binding()).
    Tmpfs { guest_path: Vec<u8> },
}

/// Port of `static void emulate_mount(Tracee *tracee, const char *src_user,
/// const char *target_user, const char *fstype, unsigned long flags)`
/// (`syscall/enter.c`): emulate mount(src_user, target_user, fstype, flags)
/// by adding a PRoot binding from a host directory to the canonicalized
/// target. Bind mounts use the translated source;
/// "proc"/"sysfs"/"devtmpfs"/"devpts" use the matching host file-system;
/// "tmpfs" gets a fresh empty directory (see insort_tmpfs_binding()). The
/// source and the target may be descriptors, see [`deref_fd_link`]. Any
/// other case is silently ignored: the caller still sees the syscall
/// succeed (it is always voided).
///
/// `guest_canonicalize` canonicalizes a path in the guest, `deref_source`
/// is [`deref_fd_link`] on it (the host path out), `translate_source` the C's
/// `translate_path(..., true)`, and `canonicalize_target` the C's
/// `canonicalize_mount_target()` (the guest path out).
pub fn emulate_mount(mount: &Mount, operations: &mut MountOperations) -> MountEmulation {
    let Mount {
        src_user,
        target_user,
        fstype,
        flags,
    } = *mount;
    if (flags & MS_REMOUNT) != 0 {
        return MountEmulation::Ignored;
    }

    let mut host_path = Vec::new();
    let mut tmpfs = false;
    if (flags & MS_BIND) != 0 {
        let guest_path = match (operations.guest_canonicalize)(src_user) {
            Ok(path) => path,
            Err(_) => return MountEmulation::Ignored,
        };
        let status = (operations.deref_source)(&guest_path, &mut host_path);
        if status < 0 {
            return MountEmulation::Ignored;
        }
        if status == 0 {
            host_path = match (operations.translate_source)(src_user) {
                Ok(path) => path,
                Err(_) => return MountEmulation::Ignored,
            };
        }
    } else if fstype == b"proc" {
        host_path = b"/proc".to_vec();
    } else if fstype == b"sysfs" {
        host_path = b"/sys".to_vec();
    } else if fstype == b"devtmpfs" {
        host_path = b"/dev".to_vec();
    } else if fstype == b"devpts" {
        host_path = b"/dev/pts".to_vec();
    } else if fstype == b"tmpfs" {
        tmpfs = true;
    } else {
        return MountEmulation::Ignored;
    }

    let guest_path = match (operations.canonicalize_target)(target_user) {
        Ok(path) => path,
        Err(_) => return MountEmulation::Ignored,
    };

    if let Some(cover_cwd) = operations.cover_cwd.as_mut() {
        cover_cwd(&guest_path);
    }

    if tmpfs {
        return MountEmulation::Tmpfs { guest_path };
    }

    // chop_finality(host_path): "/x/." and "/x/" name "/x".
    let length = host_path.len();
    let host_path = if length >= 2 && host_path[length - 2] == b'/' && host_path[length - 1] == b'.'
    {
        host_path[..if length > 2 { length - 2 } else { 1 }].to_vec()
    } else if length > 1 && host_path[length - 1] == b'/' {
        host_path[..length - 1].to_vec()
    } else {
        host_path
    };

    MountEmulation::Bind {
        host_path,
        guest_path,
        is_bind: (flags & MS_BIND) != 0,
    }
}

/// A binding, as the pivot root emulation walks them (`Binding`).
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Binding {
    pub host_path: Vec<u8>,
    pub guest_path: Vec<u8>,
}

/// What [`emulate_pivot_root`] plans.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct PivotRootPlan {
    /// The new root's host path, finality chopped.
    pub new_root_host: Vec<u8>,
    /// The new root's guest path.
    pub new_root_guest: Vec<u8>,
    /// The old root's host path (the root binding's).
    pub old_root_host: Vec<u8>,
    /// Where the old root becomes reachable under the new one, when it
    /// does.
    pub put_old_after: Option<Vec<u8>>,
    /// Whether the old root is stacked over the new one (pivot_root(".", ".")).
    pub stack_old_root: bool,
    /// The new working directory, when the pivot moves it.
    pub rebased_cwd: Option<Vec<u8>>,
    /// What to do with the other bindings.
    pub actions: Vec<BindingAction>,
}

/// What [`emulate_pivot_root`] does to a binding.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum BindingAction {
    /// Insert this binding.
    Insert {
        host_path: Vec<u8>,
        guest_path: Vec<u8>,
    },
    /// Free this binding.
    Remove { guest_path: Vec<u8> },
}

/// Port of `static void emulate_pivot_root(Tracee *tracee, const char
/// *new_root_user, const char *put_old_user)` (`syscall/enter.c`): emulate
/// pivot_root(new_root_user, put_old_user) by switching the tracee's root
/// binding to `new_root_user` (translated to host) and re-exposing the
/// previous root at `put_old_user`, so that sandbox helpers like bubblewrap
/// can keep accessing the prior file-system through the agreed "oldroot"
/// path. The binding of the new root itself, if any, moves to "/", as the
/// working directory does when it lies in the new root.
///
/// `translate_new_root` is the C's `translate_path(new_root_host, AT_FDCWD,
/// new_root_user, true)`, `canonicalize_new_root` its `guest_canonicalize()`,
/// and `canonicalize_put_old` its `canonicalize(put_old_user, true,
/// put_old_guest, 0)` (given the base path). `bindings` are the guest-path
/// ordered bindings, `cwd` the guest working directory.
///
/// Returns `None` where the C returns early.
pub fn emulate_pivot_root(
    new_root_user: &[u8],
    put_old_user: &[u8],
    cwd: &[u8],
    bindings: &[Binding],
    translate_new_root: impl FnOnce(&[u8]) -> Result<Vec<u8>, i32>,
    canonicalize_new_root: impl FnOnce(&[u8]) -> Result<Vec<u8>, i32>,
    canonicalize_put_old: impl FnOnce(&[u8], &[u8]) -> Result<Vec<u8>, i32>,
) -> Option<PivotRootPlan> {
    let new_root_host = translate_new_root(new_root_user).ok()?;
    let new_root_host = chop_finality(&new_root_host);

    let new_root_guest = canonicalize_new_root(new_root_user).ok()?;

    // put_old is relative to new_root, so resolve it against new_root_guest
    // rather than the current cwd.
    let base = if put_old_user.first() == Some(&b'/') {
        b"/".to_vec()
    } else {
        new_root_guest.clone()
    };
    let mut put_old_guest = canonicalize_put_old(put_old_user, &base).ok()?;
    chop_finality_into(&mut put_old_guest);

    let root_binding = bindings.iter().find(|b| b.guest_path == b"/")?;
    let old_root_host = root_binding.host_path.clone();

    let new_root_len = new_root_guest.len();

    // Work out where the previous root becomes reachable: put_old as a path
    // under the *new* root, e.g. "/oldroot". The pivot_root(".", ".")
    // trick used to detach the old root leaves new_root == put_old: the
    // kernel stacks the old root over the new one then, see below.
    let mut put_old_after = None;
    if !new_root_guest.is_empty()
        && put_old_guest.starts_with(&new_root_guest)
        && (put_old_guest.get(new_root_len) == Some(&b'/')
            || (new_root_len == 1 && new_root_guest == b"/"))
    {
        let after = &put_old_guest[if new_root_len == 1 { 0 } else { new_root_len }..];
        if after.first() == Some(&b'/') && after.get(1) != Some(&0) && after.len() > 1 {
            put_old_after = Some(after.to_vec());
        }
    }
    let have_put_old = put_old_after.is_some();
    let put_old_len = put_old_after.as_ref().map_or(0, |p| p.len());

    // The old root is stacked over the new one when they are the same path,
    // but not the same file.
    let stack_old_root = !have_put_old
        && path_equal(&put_old_guest, &new_root_guest)
        && !path_equal(&new_root_host, &old_root_host);

    // The working directory moves along with the new root.
    let mut rebased_cwd = None;
    if new_root_len > 1 && path_covers(&new_root_guest, cwd) {
        // The C reads cwd + new_root_len, which is past the end when cwd is
        // "/" (compare_paths() still calls that a prefix): the cwd is then
        // the root, which the new root becomes.
        let rebased: &[u8] = if cwd.len() >= new_root_len {
            &cwd[new_root_len..]
        } else {
            b""
        };
        rebased_cwd = Some(if rebased.is_empty() {
            b"/".to_vec()
        } else {
            rebased.to_vec()
        });
    }

    let mut actions = Vec::new();
    for b in bindings {
        // The root binding is replaced by the new root's.
        if std::ptr::eq(b, root_binding) || b.guest_path == b"/" {
            continue;
        }

        let blen = b.guest_path.len();

        // The binding of the new root itself is now the root binding: as
        // the kernel moves the new root mount to "/", nothing is mounted
        // at its former path anymore, nor at put_old.
        if blen == new_root_len && b.guest_path == new_root_guest {
            actions.push(BindingAction::Remove {
                guest_path: b.guest_path.clone(),
            });
            continue;
        }

        // Bindings that live under the new root move *with* the pivot:
        // "/newroot/usr" becomes "/usr".
        if new_root_len > 0
            && blen > new_root_len
            && b.guest_path.starts_with(&new_root_guest)
            && b.guest_path[new_root_len] == b'/'
        {
            actions.push(BindingAction::Insert {
                host_path: b.host_path.clone(),
                guest_path: b.guest_path[new_root_len..].to_vec(),
            });
            // Drop the stale pre-pivot binding so it can't shadow the
            // rebased one.
            actions.push(BindingAction::Remove {
                guest_path: b.guest_path.clone(),
            });
            continue;
        }

        // Everything else belonged to the previous root tree; re-expose it
        // under put_old (skipping what already sits there) and keep the
        // original in place.
        if let Some(put_old_after) = &put_old_after {
            if b.guest_path.starts_with(put_old_after)
                && (b.guest_path.len() == put_old_len
                    || b.guest_path.get(put_old_len) == Some(&b'/'))
            {
                continue;
            }

            let mut aliased = put_old_after.clone();
            aliased.extend_from_slice(&b.guest_path);
            if aliased.len() >= PATH_MAX {
                continue;
            }

            actions.push(BindingAction::Insert {
                host_path: b.host_path.clone(),
                guest_path: aliased,
            });
        }
    }

    Some(PivotRootPlan {
        new_root_host,
        new_root_guest,
        old_root_host,
        put_old_after,
        stack_old_root,
        rebased_cwd,
        actions,
    })
}

/// `chop_finality()` of a path in place: "/x/." and "/x/" name "/x".
fn chop_finality_into(path: &mut Vec<u8>) {
    let length = path.len();
    if length >= 2 && path[length - 2] == b'/' && path[length - 1] == b'.' {
        path.truncate(if length > 2 { length - 2 } else { 1 });
    } else if length > 1 && path[length - 1] == b'/' {
        path.truncate(length - 1);
    }
}

/// `chop_finality()`: "/x/." and "/x/" name "/x".
fn chop_finality(path: &[u8]) -> Vec<u8> {
    let mut path = path.to_vec();
    chop_finality_into(&mut path);
    path
}

/// Whether two canonical paths name the same thing, as `compare_paths()`
/// says (PATHS_ARE_EQUAL).
fn path_equal(path1: &[u8], path2: &[u8]) -> bool {
    fn trim(path: &[u8]) -> &[u8] {
        match path.split_last() {
            Some((&b'/', rest)) => rest,
            _ => path,
        }
    }
    if path1.is_empty() || path2.is_empty() {
        return false;
    }
    trim(path1) == trim(path2)
}

/// Whether `prefix` is `path` or one of its ancestors, as `compare_paths()`
/// says (PATHS_ARE_EQUAL or PATH1_IS_PREFIX).
fn path_covers(prefix: &[u8], path: &[u8]) -> bool {
    fn trim(path: &[u8]) -> &[u8] {
        match path.split_last() {
            Some((&b'/', rest)) => rest,
            _ => path,
        }
    }
    if prefix.is_empty() || path.is_empty() {
        return false;
    }
    let (prefix, path) = (trim(prefix), trim(path));
    let length_min = prefix.len().min(path.len());
    let sentinel = if prefix.len() < path.len() {
        path.get(length_min).copied().unwrap_or(0)
    } else {
        prefix.get(length_min).copied().unwrap_or(0)
    };
    ((sentinel == b'/') || sentinel == 0) && prefix[..length_min] == path[..length_min]
}

/// What [`emulate_umount`] plans.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum UmountPlan {
    /// The target is "/": drop the host-only bindings the stacked old root
    /// left (never the root binding).
    FreeHostOnlyBindings,
    /// Drop this binding.
    FreeBinding { guest_path: Vec<u8> },
    /// Nothing to do.
    Nothing,
}

/// Port of `static void emulate_umount(Tracee *tracee, const char
/// *target_user)` (`syscall/enter.c`): emulate umount(target_user) by
/// removing the matching binding (if any) so that a subsequent access to
/// target_user no longer goes through the now-unmounted location. This is
/// the inverse of [`emulate_mount`]. Only a binding whose guest path is
/// exactly target_user is dropped, be it put in place at PRoot startup or by
/// [`emulate_mount`], and never the root one.
///
/// `guest_path` is the canonicalized target (the C's
/// `canonicalize_mount_target()`), `bindings` the bindings.
pub fn emulate_umount(guest_path: &[u8], bindings: &[Binding]) -> UmountPlan {
    // Never drop the root binding, but the old root pivot_root(".", ".")
    // stacked over it (see emulate_pivot_root()).
    if guest_path == b"/" {
        return UmountPlan::FreeHostOnlyBindings;
    }

    let Some(binding) = bindings.iter().find(|b| b.guest_path == guest_path) else {
        return UmountPlan::Nothing;
    };

    // Only drop the binding if its guest path is exactly the unmount
    // target; otherwise we'd unbind something the tracee didn't ask to
    // unmount (e.g. its containing rootfs).
    if binding.guest_path != guest_path {
        return UmountPlan::Nothing;
    }

    UmountPlan::FreeBinding {
        guest_path: binding.guest_path.clone(),
    }
}

/// Port of `int path_exists(char path[PATH_MAX])`: 0 if `path` exists, -1
/// otherwise (the C returns access(2)'s answer, which is -1 with errno set,
/// not -errno).
pub fn path_exists(path: &[u8]) -> i32 {
    use std::os::unix::ffi::OsStrExt;
    if std::path::Path::new(std::ffi::OsStr::from_bytes(path)).exists() {
        0
    } else {
        -1
    }
}

/// Port of `int read_meta_file(char path[PATH_MAX], mode_t *mode, uid_t *owner,
/// gid_t *group, Config *config)`: the mode, owner and group a meta file
/// records, as `"<octal mode>\n<owner>\n<group>\n"` written by
/// [`write_meta_file`]. A missing (or unreadable) meta file is permissive:
/// everything for the emulated ids, mode 0o755.
///
/// Fields the file doesn't hold are left at 0, where the C leaves whatever
/// `fscanf()` wrote.
pub fn read_meta_file(path: &[u8], config: &FakeId) -> MetaEntry {
    use std::os::unix::ffi::OsStrExt;
    let content = match std::fs::read(std::ffi::OsStr::from_bytes(path)) {
        Ok(content) => content,
        Err(_) => return (otod(755) as u32, config.euid, config.egid),
    };
    let text = String::from_utf8_lossy(&content);
    let mut fields = text.split_whitespace();
    let mode = fields
        .next()
        .and_then(|field| field.parse::<i32>().ok())
        .map(|mode| otod(mode) as u32)
        .unwrap_or(0);
    // The C scans them with %d into a uid_t: "-1" is (uid_t) -1.
    let owner = fields
        .next()
        .and_then(|field| field.parse::<i32>().ok())
        .map(|owner| owner as u32)
        .unwrap_or(0);
    let group = fields
        .next()
        .and_then(|field| field.parse::<i32>().ok())
        .map(|group| group as u32)
        .unwrap_or(0);
    (mode, owner, group)
}

/// Port of `int write_meta_file(char path[PATH_MAX], mode_t mode, uid_t owner,
/// gid_t group, bool is_creat, Config *config)`: record them in the meta file
/// at `path`. When `is_creat`, the umask applies, as it would to a real
/// creation. Returns -1 when the file can't be written (the C returns it with
/// errno set), 0 otherwise.
pub fn write_meta_file(
    path: &[u8],
    mode: u32,
    owner: u32,
    group: u32,
    is_creat: bool,
    config: &FakeId,
) -> i32 {
    use std::io::Write;
    use std::os::unix::ffi::OsStrExt;

    let mode = if is_creat {
        mode & !config.umask & 0o777
    } else {
        mode
    };
    let Ok(mut file) = std::fs::File::create(std::ffi::OsStr::from_bytes(path)) else {
        return -1;
    };
    // %d of a uid_t: an id above 2^31 is written negative, as the C does.
    if write!(
        file,
        "{}\n{}\n{}\n",
        dtoo(mode as i32),
        owner as i32,
        group as i32
    )
    .is_err()
    {
        return -1;
    }
    0
}

/// Port of `int check_dir_perms(Tracee *tracee, char type, char path[PATH_MAX],
/// char rel_path[PATH_MAX], Config *config)` (`extension/fake_id0/helper_functions.c`):
/// check the permissions of every directory of `path`, up to `rel_path`:
/// 'w' also needs write permission on the parent of the file, 'r' only
/// execute permission on each. A meta file is looked up for each directory;
/// `read_meta` answers its mode, owner and group (as `read_meta_file()` does,
/// 0o755 for a missing one), and `belongs_to_guestfs` stops the walk at the
/// guest rootfs.
///
/// Returns -EACCES when a permission is missing, -ENAMETOOLONG from the meta
/// path, or 0.
pub fn check_dir_perms(
    r#type: u8,
    path: &[u8],
    rel_path: &[u8],
    config: &FakeId,
    read_meta: &mut dyn FnMut(&[u8]) -> MetaEntry,
    belongs_to_guestfs: &mut dyn FnMut(&[u8]) -> bool,
) -> i32 {
    const X: i32 = 1;
    const W: i32 = 2;

    let mut shorten_path = get_dir_path(path);
    let meta_path = match get_meta_path(&shorten_path) {
        Ok(meta_path) => meta_path,
        Err(status) => return status,
    };
    let (mode, owner, group) = read_meta(&meta_path);
    let perms = get_permissions_of(mode, owner, group, config.euid, config.egid);

    if r#type == b'w' && (perms & W) != W {
        return EACCES;
    }
    if r#type == b'r' && (perms & X) != X {
        return EACCES;
    }

    while shorten_path != rel_path && rel_path.len() < shorten_path.len() {
        shorten_path = get_dir_path(&shorten_path);
        if !belongs_to_guestfs(&shorten_path) {
            break;
        }

        let meta_path = match get_meta_path(&shorten_path) {
            Ok(meta_path) => meta_path,
            Err(status) => return status,
        };
        let (mode, owner, group) = read_meta(&meta_path);
        let perms = get_permissions_of(mode, owner, group, config.euid, config.egid);
        if (perms & X) != X {
            return EACCES;
        }
    }

    0
}

/// [`get_permissions`] with the meta file's owner and group spelled out
/// (`read_meta_file()`'s other two answers).
pub fn get_permissions_of(
    mode: u32,
    owner: u32,
    group: u32,
    emulated_uid: u32,
    emulated_gid: u32,
) -> i32 {
    let perms = if emulated_uid == owner || emulated_uid == 0 {
        OWNER_PERMS
    } else if emulated_gid == group {
        GROUP_PERMS
    } else {
        OTHER_PERMS
    };

    let mut omode = dtoo(mode as i32);
    // The C's switch falls through on purpose: each level divides once more.
    match perms {
        OWNER_PERMS => {
            omode /= 10;
            omode /= 10;
            omode %= 10;
        }
        GROUP_PERMS => {
            omode /= 10;
            omode %= 10;
        }
        _ => omode %= 10,
    }

    // Root always has RW permissions for every file.
    if emulated_uid == 0 {
        omode |= 6;
    }
    omode
}

/// The C's `-ENAMETOOLONG`.
pub const ENAMETOOLONG: i32 = -36;

/// The C's `-EACCES`.
pub const EACCES: i32 = -13;

/// The C's `-EPERM`.
pub const EPERM: i32 = -1;

/// The C's `IGNORE_SYSARG`: no descriptor argument, the guest root is meant.
pub const IGNORE_SYSARG: u32 = 2000;

/// `AT_FDCWD`.
pub const AT_FDCWD: i32 = -100;

/// Port of `int get_target_path(Tracee *tracee, char path[PATH_MAX], Reg
/// path_sysarg, Reg fd_sysarg)` (`extension/fake_id0/chmod.c`): the host path
/// of the file a chmod-family argument names, by path or by descriptor.
///
/// `path_sysarg` is IGNORE_SYSARG for fchmod: the path then comes from
/// `fd_sysarg`, which `get_fd_path` reads (`get_fd_path()`). Otherwise the path is read
/// (`read_sysarg_path()`) and, when it is a `/proc/<pid>/fd/<n>` link, it is
/// resolved to the file the descriptor is open on: `chmod("/proc/self/fd/<n>")`
/// is how programs change the mode of a file they have open where the kernel
/// lacks fchmodat2(2).
///
/// Returns the status of the path read: 0, 1 if the file isn't in the guestfs,
/// -errno on error. `path` is put in `path`.
pub fn get_target_path(
    path_sysarg: u64,
    path: &mut Vec<u8>,
    get_fd_path: impl FnOnce(&mut Vec<u8>) -> i32,
    read_sysarg_path: impl FnOnce(&mut Vec<u8>) -> i32,
    resolve_proc_fd_path: impl FnOnce(&mut Vec<u8>) -> i32,
) -> i32 {
    if path_sysarg == IGNORE_SYSARG as u64 {
        return get_fd_path(path);
    }

    let status = read_sysarg_path(path);
    if status == 1 {
        let resolved = resolve_proc_fd_path(path);
        if resolved >= 0 {
            return resolved;
        }
    }
    status
}

/// Port of `int resolve_proc_fd_path(Tracee *tracee, char path[PATH_MAX])`
/// (`extension/fake_id0/helper_functions.c`): a path through
/// `/proc/<pid>/fd/<n>` or `/proc/self/fd/<n>` stands for the file that
/// descriptor is open on, whose meta file isn't under /proc. Replaces `path`
/// with that file's and returns 0, or 1 if it isn't in the guestfs; -1 for
/// any other path.
///
/// `readlink` is `readlink_proc_pid_fd(pid, fd, target)` and `in_guestfs` is
/// `belongs_to_guestfs()`; `tracee_pid` is the tracee's pid, what "self"
/// means.
pub fn resolve_proc_fd_path(
    path: &mut Vec<u8>,
    tracee_pid: u32,
    readlink: &mut dyn FnMut(u32, u64, &mut Vec<u8>) -> i32,
    in_guestfs: &mut dyn FnMut(&[u8]) -> bool,
) -> i32 {
    let (pid, fd) = match parse_proc_fd(path, tracee_pid) {
        Some(pid_fd) => pid_fd,
        None => return -1,
    };

    let mut target = Vec::new();
    if readlink(pid, fd, &mut target) < 0 || target.first() != Some(&b'/') {
        return -1;
    }
    *path = target;
    if in_guestfs(path) {
        0
    } else {
        1
    }
}

/// The `sscanf()` of `resolve_proc_fd_path()`: the pid and descriptor of
/// `/proc/self/fd/<n>` (self being `tracee_pid`) or `/proc/<pid>/fd/<n>`,
/// when the whole path was read.
fn parse_proc_fd(path: &[u8], tracee_pid: u32) -> Option<(u32, u64)> {
    let path = std::str::from_utf8(path).ok()?;

    if let Some(rest) = path.strip_prefix("/proc/self/fd/") {
        let fd = rest.parse::<u64>().ok()?;
        return Some((tracee_pid, fd));
    }

    let rest = path.strip_prefix("/proc/")?;
    let (pid, rest) = rest.split_once("/fd/")?;
    let pid = pid.parse::<u32>().ok()?;
    let fd = rest.parse::<u64>().ok()?;
    Some((pid, fd))
}

/// Port of `int dtoo(int n)` (`extension/fake_id0/helper_functions.c`): a
/// decimal number read as octal digits, as modes are printed in meta files.
pub fn dtoo(mut n: i32) -> i32 {
    let mut octal = 0;
    let mut i = 1;
    while n != 0 {
        let rem = n % 8;
        n /= 8;
        octal += rem * i;
        i *= 10;
    }
    octal
}

/// Port of `int otod(int n)` (`extension/fake_id0/helper_functions.c`): a
/// number whose digits are octal, read as the value they spell.
pub fn otod(mut n: i32) -> i32 {
    let mut decimal = 0;
    let mut i = 0;
    while n != 0 {
        let mut pow = 1;
        for _ in 0..i {
            pow *= 8;
        }
        let rem = n % 10;
        n /= 10;
        decimal += rem * pow;
        i += 1;
    }
    decimal
}

/// The C string `bytes` is: its bytes up to the first NUL (the whole slice
/// when there is none). The C keeps paths in NUL-terminated buffers and reads
/// them as strings; Rust slices carry no NUL, and its file APIs refuse one.
pub fn c_string(bytes: &[u8]) -> &[u8] {
    match bytes.iter().position(|&byte| byte == 0) {
        Some(end) => &bytes[..end],
        None => bytes,
    }
}

/// Port of `char *get_name(char path[PATH_MAX])`: the final component of
/// `path` (the whole path when it has no '/'), as a slice of it.
pub fn get_name(path: &[u8]) -> &[u8] {
    match path.iter().rposition(|&c| c == b'/') {
        Some(slash) => &path[slash + 1..],
        None => path,
    }
}

/// Port of `int get_dir_path(char path[PATH_MAX], char dir_path[PATH_MAX])`:
/// the directory of `path`, trailing slashes skipped, in `dir_path`.
pub fn get_dir_path(path: &[u8]) -> Vec<u8> {
    let mut dir_path = path.to_vec();
    if dir_path.len() > 1 {
        let mut offset = dir_path.len() - 1;
        // Skip trailing path separators.
        while offset > 1 && dir_path[offset] == b'/' {
            offset -= 1;
        }
        // Search for the previous path separator.
        while offset > 1 && dir_path[offset] != b'/' {
            offset -= 1;
        }
        // Cut the end of the string before the last component.
        dir_path.truncate(offset);
    }
    dir_path
}

/// Port of `int get_meta_path(char orig_path[PATH_MAX], char meta_path[PATH_MAX])`:
/// the meta file of `orig_path`: META_TAG inserted before its final
/// component ("dir/" naming "dir", not an empty name inside its parent).
pub fn get_meta_path(orig_path: &[u8]) -> Result<Vec<u8>, i32> {
    let mut length = orig_path.len();
    if length >= PATH_MAX {
        return Err(ENAMETOOLONG);
    }
    while length > 1 && orig_path[length - 1] == b'/' {
        length -= 1;
    }
    let orig_path = &orig_path[..length];

    let mut meta_path = get_dir_path(orig_path);
    let filename = get_name(orig_path);

    // Add a / between the final component and the rest of the path.
    if meta_path != b"/" {
        meta_path.push(b'/');
    }
    if meta_path.len() + filename.len() + META_TAG.len() >= PATH_MAX {
        return Err(ENAMETOOLONG);
    }

    // Insert the meta tag between the path and its final component.
    meta_path.extend_from_slice(META_TAG.as_bytes());
    meta_path.extend_from_slice(filename);
    Ok(meta_path)
}

/// The register banks the C reads: CURRENT, ORIGINAL and MODIFIED.
/// Here the register accessor takes the bank by name.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Bank {
    /// The registers as they are now.
    Current,
    /// The registers as the tracee made the syscall.
    Original,
    /// The registers after the syscall translation.
    Modified,
}

/// The C's SYSARG_1 to SYSARG_4.
pub const SYSARG_1: u32 = 1;
/// The second argument (the stat buffer for lstat).
pub const SYSARG_2: u32 = 2;
/// The C's SYSARG_3.
pub const SYSARG_3: u32 = 3;
/// The C's SYSARG_4.
pub const SYSARG_4: u32 = 4;
/// SYSARG_RESULT.
pub const SYSARG_RESULT: u32 = 0;

/// What [`handle_sysexit_end`] needs from the C's `Tracee`.
pub trait SymlinkSizeTracee {
    /// `get_sysnum(tracee, ORIGINAL)`.
    fn get_sysnum(&mut self, original: bool) -> i32;
    /// `peek_reg(tracee, version, arg)`.
    fn peek_reg(&mut self, bank: Bank, arg: u32) -> u64;
    /// `read_string(tracee, dst, src, max)`: the guest string at `src`,
    /// including its NUL, or -errno.
    fn read_string(&mut self, src: u64, max: usize) -> Result<Vec<u8>, i32>;
    /// `read_data(tracee, dst, src, size)`.
    fn read_data(&mut self, src: u64, size: usize) -> Result<Vec<u8>, i32>;
    /// `write_data(tracee, dst, data)`.
    fn write_data(&mut self, dst: u64, data: &[u8]) -> Result<(), i32>;
    /// `lstat(path, buf)` on the host, with the C `struct stat` layout the
    /// tracee sees.
    fn lstat(&mut self, path: &[u8]) -> Result<Stat, i32>;
    /// `readlink(path, buf, PATH_MAX)`: the link's content, or -errno.
    fn readlink(&mut self, path: &[u8]) -> Result<Vec<u8>, i32>;
}

/// The C's `S_IFMT` and `S_IFLNK`: whether a mode is a symbolic link.
pub fn is_symlink(mode: u32) -> bool {
    mode & 0o170000 == 0o120000
}

/// `handle_sysexit_end(tracee)`: on a successful lstat/lstat64 of a
/// symbolic link, overwrite the stat buffer's size with the link's
/// content length. Returns -errno or 0.
pub fn handle_sysexit_end<T: SymlinkSizeTracee>(tracee: &mut T) -> i32 {
    let sysnum = tracee.get_sysnum(true);
    if sysnum != Sysnum::lstat64 as i32 && sysnum != Sysnum::lstat as i32 {
        return 0;
    }

    // Override only if it succeeded.
    let result = tracee.peek_reg(Bank::Current, SYSARG_RESULT);
    if result != 0 {
        return 0;
    }

    // For lstat, link2symlink already drilled down to the final file and
    // past a fake hard link: a path that points to a symlink is a normal one.
    let path_addr = tracee.peek_reg(Bank::Modified, SYSARG_1);
    let original = match tracee.read_string(path_addr, PATH_MAX) {
        Ok(string) => string,
        Err(status) => return status,
    };
    if original.len() >= PATH_MAX {
        return ENAMETOOLONG;
    }
    // The C buffer is a NUL-terminated string.
    let original = c_string(&original).to_vec();

    let statl = match tracee.lstat(&original) {
        Ok(stat) => stat,
        Err(status) => return status,
    };

    // Not a link: get out.
    if !is_symlink(statl.st_mode) {
        return 0;
    }

    let intermediate = match tracee.readlink(&original) {
        Ok(content) => content,
        Err(status) => return status,
    };
    let size = intermediate.len() as i64;

    // Overwrite the stat struct with the correct size. The C reads the
    // tracee's buffer over its own `statl`, then writes it back: here the
    // buffer is read, its st_size field patched, and the bytes written.
    let stat_addr = tracee.peek_reg(Bank::Original, SYSARG_2);
    let mut statl = match tracee.read_data(stat_addr, stat_size()) {
        Ok(bytes) => bytes,
        Err(status) => return status,
    };
    statl[STAT_SIZE_OFFSET..STAT_SIZE_OFFSET + 8].copy_from_slice(&size.to_ne_bytes());
    if let Err(status) = tracee.write_data(stat_addr, &statl) {
        return status;
    }

    0
}

/// The offset of `st_size` in the 64-bit `struct stat` (144 bytes): after
/// st_dev (8), st_ino (8), st_nlink (8), st_mode (4), st_uid (4),
/// st_gid (4), a 4-byte pad, st_rdev (8), a 8-byte pad.
pub const STAT_SIZE_OFFSET: usize = 48;

/// `sizeof(struct stat)` of the tracee's ABI: the struct `Stat` describes
/// (the 64-bit one, 128 bytes on arm64 and 144 on x86_64).
pub fn stat_size() -> usize {
    std::mem::size_of::<libc::stat>()
}

/// What the path-checking handlers of fake_id0 need from the tracee: its
/// registers and memory, the guestfs, and the meta files.
///
/// It is the C's Tracee, Config and translate_path(), gathered: the
/// handlers are ports of enter-end stage functions that only peek
/// arguments, read paths, and check the directories leading to them.
pub trait FakeId0Tracee {
    /// `peek_reg(tracee, bank, reg)`.
    fn peek_reg(&mut self, bank: Bank, reg: u32) -> u64;
    /// `read_string(tracee, src, max)`.
    fn read_string(&mut self, src: u64, max: usize) -> Result<Vec<u8>, i32>;
    /// `translate_path(tracee, path, AT_FDCWD, original, true)`, used by
    /// `read_sysarg_path()` for the ORIGINAL bank.
    fn translate_path(&mut self, path: &[u8]) -> Result<Vec<u8>, i32>;
    /// `getcwd2(tracee)`: the working directory of the tracee.
    fn getcwd(&mut self) -> Result<Vec<u8>, i32>;
    /// `readlink_proc_pid_fd(pid, fd, path)`: the file a descriptor is open
    /// on, -errno on error.
    fn readlink_proc_pid_fd(&mut self, fd: u64) -> Result<Vec<u8>, i32>;
    /// `belongs_to_guestfs(tracee, path)`.
    fn belongs_to_guestfs(&mut self, path: &[u8]) -> bool;
    /// `read_meta_file(path, ...)`: the meta file's mode, owner and group.
    fn read_meta_file(&mut self, path: &[u8]) -> MetaEntry;
    /// `lstat(path, &statl)`: the file's mode.
    fn lstat_mode(&mut self, path: &[u8]) -> Result<u32, i32>;
    /// `path_exists(path) == 0`.
    fn path_exists(&mut self, path: &[u8]) -> bool;
    /// `unlink(path)`.
    fn unlink(&mut self, path: &[u8]) -> i32;
    /// `opendir(path)`: the directory's entries, `None` if it can't be read.
    fn read_dir_entries(&mut self, path: &[u8]) -> Option<Vec<Vec<u8>>>;
    /// The ids the emulated process has: `Config *config`.
    fn config(&mut self) -> &mut FakeId;
}

impl FakeId0Tracee for &mut dyn FakeId0Tracee {
    fn peek_reg(&mut self, bank: Bank, reg: u32) -> u64 {
        (**self).peek_reg(bank, reg)
    }
    fn read_string(&mut self, src: u64, max: usize) -> Result<Vec<u8>, i32> {
        (**self).read_string(src, max)
    }
    fn translate_path(&mut self, path: &[u8]) -> Result<Vec<u8>, i32> {
        (**self).translate_path(path)
    }
    fn getcwd(&mut self) -> Result<Vec<u8>, i32> {
        (**self).getcwd()
    }
    fn readlink_proc_pid_fd(&mut self, fd: u64) -> Result<Vec<u8>, i32> {
        (**self).readlink_proc_pid_fd(fd)
    }
    fn belongs_to_guestfs(&mut self, path: &[u8]) -> bool {
        (**self).belongs_to_guestfs(path)
    }
    fn read_meta_file(&mut self, path: &[u8]) -> MetaEntry {
        (**self).read_meta_file(path)
    }
    fn lstat_mode(&mut self, path: &[u8]) -> Result<u32, i32> {
        (**self).lstat_mode(path)
    }
    fn path_exists(&mut self, path: &[u8]) -> bool {
        (**self).path_exists(path)
    }
    fn unlink(&mut self, path: &[u8]) -> i32 {
        (**self).unlink(path)
    }
    fn read_dir_entries(&mut self, path: &[u8]) -> Option<Vec<Vec<u8>>> {
        (**self).read_dir_entries(path)
    }
    fn config(&mut self) -> &mut FakeId {
        (**self).config()
    }
}

/// `read_sysarg_path()` and the directory checks of `check_dir_perms()`, as
/// the handlers below call them: the path of a syscall argument, or 1 when
/// it does not belong to the guestfs.
fn handler_read_path(
    tracee: &mut dyn FakeId0Tracee,
    bank: Bank,
    path_sysarg: u32,
) -> Result<Vec<u8>, i32> {
    let address = tracee.peek_reg(bank, path_sysarg);
    // The path argument, or the translated one for the ORIGINAL bank.
    let original = tracee.read_string(address, PATH_MAX)?;
    let size = original.len();
    let path = if bank == Bank::Original {
        tracee.translate_path(&original)?
    } else {
        original
    };
    // The C buffer is a NUL-terminated string, so the path is what precedes
    // the NUL (Rust's file APIs refuse one).
    let path = c_string(&path).to_vec();

    // read_sysarg_path(), with the path already read.
    let status = if size >= PATH_MAX {
        ENAMETOOLONG
    } else if !path.is_empty() && !tracee.belongs_to_guestfs(&path) {
        // Not in the guestfs: the handler has nothing to check.
        1
    } else {
        0
    };
    match status {
        0 => Ok(path),
        // Not in the guestfs: the handler has nothing to check.
        1 => Ok(Vec::new()),
        status => Err(status),
    }
}

/// `get_fd_path()` for the handlers: the path a descriptor argument stands
/// for, or 1 when it does not belong to the guestfs.
fn handler_fd_path(
    tracee: &mut dyn FakeId0Tracee,
    bank: Bank,
    fd_sysarg: u32,
) -> Result<Vec<u8>, i32> {
    let fd = tracee.peek_reg(bank, fd_sysarg);
    // get_fd_path(), with its callbacks inlined so that each asks the tracee
    // in turn.
    let path = if fd != IGNORE_SYSARG as u64 {
        if fd as i32 as i64 == AT_FDCWD as i64 {
            tracee.getcwd()?
        } else {
            tracee.readlink_proc_pid_fd(fd)?
        }
    } else {
        // The root of the guestfs is the relative path of __at calls with
        // no descriptor.
        b"/".to_vec()
    };
    if !tracee.belongs_to_guestfs(&path) {
        return Ok(Vec::new());
    }
    Ok(path)
}

/// `check_dir_perms(tracee, type, path, rel_path, config)`.
fn handler_check_dir_perms(
    tracee: &mut dyn FakeId0Tracee,
    r#type: u8,
    path: &[u8],
    rel_path: &[u8],
) -> i32 {
    let config = *tracee.config();
    // check_dir_perms(), with its callbacks inlined so that each asks the
    // tracee in turn: the meta file of every directory walked to, from
    // get_dir_path(path) up to rel_path.
    // For each directory the C walks to: its meta file, and whether the
    // guestfs check of it passes (the C's `break` on a path out of it keeps
    // that directory's check, so the walked list ends there).
    let mut shorten_path = get_dir_path(path);
    let mut walked: Vec<(MetaEntry, bool)> = Vec::new();
    loop {
        let meta_path = match get_meta_path(&shorten_path) {
            Ok(meta_path) => meta_path,
            Err(status) => return status,
        };
        let meta = tracee.read_meta_file(&meta_path);
        let mut in_guestfs = true;
        // get_dir_path("/") is "/": stop at the root instead of walking in
        // place forever (rel_path can be empty).
        let parent = get_dir_path(&shorten_path);
        let is_last = shorten_path == rel_path
            || rel_path.len() >= shorten_path.len()
            || parent == shorten_path;
        if !is_last {
            shorten_path = parent;
            in_guestfs = tracee.belongs_to_guestfs(&shorten_path);
        }
        walked.push((meta, in_guestfs));
        if is_last || !in_guestfs {
            break;
        }
    }
    // The C asks read_meta() then, in the walk, belongs_to_guestfs(): the
    // answers are replayed in that order.
    let mut metas = walked.iter().map(|(meta, _)| *meta);
    let mut inside = walked.iter().map(|(_, inside)| *inside);
    let mut read_meta = |_path: &[u8]| metas.next().unwrap_or((0o755, 0, 0));
    let mut belongs_to_guestfs = |_path: &[u8]| inside.next().unwrap_or(false);
    check_dir_perms(
        r#type,
        path,
        rel_path,
        &config,
        &mut read_meta,
        &mut belongs_to_guestfs,
    )
}

/// Port of `int handle_access_enter_end(Tracee *tracee, Reg path_sysarg, Reg
/// mode_sysarg, Reg dirfd_sysarg, Config *config)`
/// (`extension/fake_id0/access.c`): check the permissions an access(2) asks
/// of a path against its meta file.
pub fn handle_access_enter_end(
    tracee: &mut dyn FakeId0Tracee,
    path_sysarg: u32,
    mode_sysarg: u32,
    dirfd_sysarg: u32,
) -> i32 {
    let path = match handler_read_path(tracee, Bank::Current, path_sysarg) {
        Ok(path) => path,
        Err(status) => return status,
    };
    if path.is_empty() {
        return 0;
    }

    let rel_path = match handler_fd_path(tracee, Bank::Current, dirfd_sysarg) {
        Ok(path) => path,
        Err(status) => return status,
    };

    let status = handler_check_dir_perms(tracee, b'r', &path, &rel_path);
    if status < 0 {
        return status;
    }

    let mode = tracee.peek_reg(Bank::Original, mode_sysarg) as i32;
    let meta_path = match get_meta_path(&path) {
        Ok(meta_path) => meta_path,
        Err(status) => return status,
    };
    let meta = tracee.read_meta_file(&meta_path);
    let config = *tracee.config();
    let perms = get_permissions(meta, &config, true);
    access_permitted(mode, perms)
}

/// Port of `int handle_link_enter_end(Tracee *tracee, Reg olddirfd_sysarg,
/// Reg oldpath_sysarg, Reg newdirfd_sysarg, Reg newpath_sysarg, Config
/// *config)` (`extension/fake_id0/link.c`): search permission for the whole
/// old path, and search then write permission for the new one.
pub fn handle_link_enter_end(
    tracee: &mut dyn FakeId0Tracee,
    olddirfd_sysarg: u32,
    oldpath_sysarg: u32,
    newdirfd_sysarg: u32,
    newpath_sysarg: u32,
) -> i32 {
    let oldpath = match handler_read_path(tracee, Bank::Original, oldpath_sysarg) {
        Ok(path) => path,
        Err(status) => return status,
    };
    if oldpath.is_empty() {
        return 0;
    }
    let newpath = match handler_read_path(tracee, Bank::Original, newpath_sysarg) {
        Ok(path) => path,
        Err(status) => return status,
    };
    if newpath.is_empty() {
        return 0;
    }
    let rel_oldpath = match handler_fd_path(tracee, Bank::Original, olddirfd_sysarg) {
        Ok(path) => path,
        Err(status) => return status,
    };
    let rel_newpath = match handler_fd_path(tracee, Bank::Original, newdirfd_sysarg) {
        Ok(path) => path,
        Err(status) => return status,
    };

    let status = handler_check_dir_perms(tracee, b'r', &oldpath, &rel_oldpath);
    if status < 0 {
        return status;
    }
    handler_check_dir_perms(tracee, b'w', &newpath, &rel_newpath)
}

/// Port of `int handle_rename_enter_end(Tracee *tracee, Reg oldfd_sysarg,
/// Reg oldpath_sysarg, Reg newfd_sysarg, Reg newpath_sysarg, Config *config)`
/// (`extension/fake_id0/rename.c`): write permission on both parent
/// directories. The meta file itself moves at the exit stage.
pub fn handle_rename_enter_end(
    tracee: &mut dyn FakeId0Tracee,
    oldfd_sysarg: u32,
    oldpath_sysarg: u32,
    newfd_sysarg: u32,
    newpath_sysarg: u32,
) -> i32 {
    let oldpath = match handler_read_path(tracee, Bank::Current, oldpath_sysarg) {
        Ok(path) => path,
        Err(status) => return status,
    };
    if oldpath.is_empty() {
        return 0;
    }
    let newpath = match handler_read_path(tracee, Bank::Current, newpath_sysarg) {
        Ok(path) => path,
        Err(status) => return status,
    };
    if newpath.is_empty() {
        return 0;
    }
    let rel_oldpath = match handler_fd_path(tracee, Bank::Current, oldfd_sysarg) {
        Ok(path) => path,
        Err(status) => return status,
    };
    let rel_newpath = match handler_fd_path(tracee, Bank::Current, newfd_sysarg) {
        Ok(path) => path,
        Err(status) => return status,
    };

    let status = handler_check_dir_perms(tracee, b'w', &oldpath, &rel_oldpath);
    if status < 0 {
        return status;
    }
    handler_check_dir_perms(tracee, b'w', &newpath, &rel_newpath)
}

/// Port of `int handle_symlink_enter_end(Tracee *tracee, Reg oldpath_sysarg,
/// Reg newdirfd_sysarg, Reg newpath_sysarg, Config *config)`
/// (`extension/fake_id0/symlink.c`): search permission on the directories of
/// newpath, and write permission on its final directory. Unlike link(2), the
/// target (oldpath) needs no permission.
pub fn handle_symlink_enter_end(
    tracee: &mut dyn FakeId0Tracee,
    oldpath_sysarg: u32,
    newdirfd_sysarg: u32,
    newpath_sysarg: u32,
) -> i32 {
    // The target is only read, to fail like the C on an unreadable one.
    if let Err(status) = handler_read_path(tracee, Bank::Current, oldpath_sysarg) {
        return status;
    }

    let newpath = match handler_read_path(tracee, Bank::Current, newpath_sysarg) {
        Ok(path) => path,
        Err(status) => return status,
    };
    if newpath.is_empty() {
        return 0;
    }
    let rel_newpath = match handler_fd_path(tracee, Bank::Current, newdirfd_sysarg) {
        Ok(path) => path,
        Err(status) => return status,
    };

    handler_check_dir_perms(tracee, b'w', &newpath, &rel_newpath)
}

/// Port of `int handle_unlink_enter_end(Tracee *tracee, Reg fd_sysarg, Reg
/// path_sysarg, Config *config)` (`extension/fake_id0/unlink.c`): write
/// permission on the parent directory, the meta files of an orphaned
/// directory removed, and the meta file of the file unlinked.
pub fn handle_unlink_enter_end(
    tracee: &mut dyn FakeId0Tracee,
    fd_sysarg: u32,
    path_sysarg: u32,
) -> i32 {
    let orig_path = match handler_read_path(tracee, Bank::Current, path_sysarg) {
        Ok(path) => path,
        Err(status) => return status,
    };
    if orig_path.is_empty() {
        return 0;
    }
    let meta_path = match get_meta_path(&orig_path) {
        Ok(meta_path) => meta_path,
        Err(status) => return status,
    };
    let rel_path = match handler_fd_path(tracee, Bank::Current, fd_sysarg) {
        Ok(path) => path,
        Err(status) => return status,
    };

    let status = handler_check_dir_perms(tracee, b'w', &orig_path, &rel_path);
    if status < 0 {
        return status;
    }

    if let Ok(mode) = tracee.lstat_mode(&orig_path) {
        if mode & stat_mode::S_IFMT == stat_mode::S_IFDIR {
            let entries = tracee.read_dir_entries(&orig_path);
            if let Some(entries) = entries {
                // The two callbacks need the tracee in turn: answer them the
                // way remove_orphaned_meta_files() calls them.
                let mut answers: Vec<bool> = Vec::new();
                for entry in &entries {
                    if entry == b"." || entry == b".." {
                        // The C skips them.
                        continue;
                    }
                    if !entry.starts_with(META_TAG.as_bytes()) {
                        // The C's `goto end`: nothing is removed.
                        break;
                    }
                    if entry.len() > META_TAG.len() {
                        let mut entry_path = orig_path.clone();
                        entry_path.push(b'/');
                        entry_path.extend_from_slice(&entry[META_TAG.len()..]);
                        answers.push(match tracee.lstat_mode(&entry_path) {
                            Ok(_) => true,
                            // errno != ENOENT
                            Err(status) => status != -2,
                        });
                    }
                }
                let mut answer = answers.into_iter();
                let mut file_exists = |_entry_path: &[u8]| answer.next().unwrap_or(true);
                let mut to_unlink: Vec<Vec<u8>> = Vec::new();
                let mut unlink = |path: &[u8]| {
                    to_unlink.push(path.to_vec());
                    0
                };
                remove_orphaned_meta_files(&orig_path, &entries, &mut file_exists, &mut unlink);
                for path in to_unlink {
                    tracee.unlink(&path);
                }
            }
        }
    }

    // If the meta file of the file being unlinked exists, unlink it too.
    if tracee.path_exists(&meta_path) {
        tracee.unlink(&meta_path);
    }

    0
}

/// Port of `int handle_exec_enter_end(Tracee *tracee, Reg filename_sysarg,
/// Config *config)` (`extension/fake_id0/exec.c`): execute permission on the
/// file, and the set-id bits of its meta file applied to the emulated ids.
pub fn handle_exec_enter_end(tracee: &mut dyn FakeId0Tracee, filename_sysarg: u32) -> i32 {
    let path = match handler_read_path(tracee, Bank::Original, filename_sysarg) {
        Ok(path) => path,
        Err(status) => return status,
    };
    if path.is_empty() {
        return 0;
    }
    let meta_path = match get_meta_path(&path) {
        Ok(meta_path) => meta_path,
        Err(status) => return status,
    };

    // If the meta file doesn't exist, get out, but don't error.
    if !tracee.path_exists(&meta_path) {
        return 0;
    }

    // Check perms relative to / since there is no dirfd argument to execve.
    let status = handler_check_dir_perms(tracee, b'r', &meta_path, b"/");
    if status < 0 {
        return status;
    }

    let config = *tracee.config();
    let meta = tracee.read_meta_file(&meta_path);
    let perms = get_permissions(meta, &config, false);
    if perms & 1 != 1 {
        return EACCES;
    }

    // If the setuid or setgid bits are on, change config accordingly.
    let (mode, _, _) = tracee.read_meta_file(&meta_path);
    let config = tracee.config();
    if mode & stat_mode::S_ISUID != 0 {
        config.ruid = 0;
        config.euid = 0;
        config.suid = 0;
    }
    if mode & stat_mode::S_ISGID != 0 {
        config.rgid = 0;
        config.egid = 0;
        config.sgid = 0;
    }

    0
}

/// A filtered syscall: the syscall and whether it also stops at its exit
/// (`FilteredSysnum`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct FilteredSysnum {
    /// The syscall.
    pub value: i32,
    /// `FILTER_SYSEXIT`.
    pub filter_sysexit: bool,
}

/// The syscalls handled by the extension (`filtered_sysnums[]`): the size of
/// a link's stat is corrected at the lstat(2) exit.
pub fn filtered_sysnums() -> Vec<FilteredSysnum> {
    use sysnum_rs::sysnum::Sysnum;
    [Sysnum::lstat, Sysnum::lstat64]
        .into_iter()
        .map(|value| FilteredSysnum {
            value: value as i32,
            filter_sysexit: true,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    struct Fake {
        sysnum: i32,
        registers: BTreeMap<(Bank, u32), u64>,
        strings: BTreeMap<u64, Vec<u8>>,
        memory: BTreeMap<u64, Vec<u8>>,
        writes: Vec<(u64, Vec<u8>)>,
        links: BTreeMap<Vec<u8>, Vec<u8>>,
        stats: BTreeMap<Vec<u8>, Stat>,
    }

    impl SymlinkSizeTracee for Fake {
        fn get_sysnum(&mut self, _original: bool) -> i32 {
            self.sysnum
        }
        fn peek_reg(&mut self, bank: Bank, arg: u32) -> u64 {
            self.registers.get(&(bank, arg)).copied().unwrap_or(0)
        }
        fn read_string(&mut self, src: u64, max: usize) -> Result<Vec<u8>, i32> {
            let string = self.strings.get(&src).cloned().unwrap_or_default();
            Ok(string[..string.len().min(max)].to_vec())
        }
        fn read_data(&mut self, src: u64, size: usize) -> Result<Vec<u8>, i32> {
            let data = self.memory.get(&src).cloned().unwrap_or_default();
            let mut out = data;
            out.resize(size, 0);
            Ok(out)
        }
        fn write_data(&mut self, dst: u64, data: &[u8]) -> Result<(), i32> {
            self.writes.push((dst, data.to_vec()));
            Ok(())
        }
        fn lstat(&mut self, path: &[u8]) -> Result<Stat, i32> {
            self.stats.get(path).cloned().ok_or(-2)
        }
        fn readlink(&mut self, path: &[u8]) -> Result<Vec<u8>, i32> {
            self.links.get(path).cloned().ok_or(-22)
        }
    }

    fn symlink_stat() -> Stat {
        Stat {
            st_mode: 0o120777,
            st_size: 0,
            ..Stat::default()
        }
    }

    fn regular_stat() -> Stat {
        Stat {
            st_mode: 0o100644,
            st_size: 10,
            ..Stat::default()
        }
    }

    /// The 144 bytes of a stat, with the fields the tests use.
    fn stat_bytes(stat: Stat) -> Vec<u8> {
        let mut bytes = vec![0u8; 144];
        bytes[24..28].copy_from_slice(&stat.st_mode.to_ne_bytes());
        bytes[STAT_SIZE_OFFSET..STAT_SIZE_OFFSET + 8].copy_from_slice(&stat.st_size.to_ne_bytes());
        bytes
    }

    fn fake() -> Fake {
        let mut registers = BTreeMap::new();
        registers.insert((Bank::Current, SYSARG_RESULT), 0);
        registers.insert((Bank::Modified, SYSARG_1), 0x1000);
        registers.insert((Bank::Original, SYSARG_2), 0x2000);
        let mut memory = BTreeMap::new();
        memory.insert(0x2000, stat_bytes(symlink_stat()));
        Fake {
            sysnum: Sysnum::lstat as i32,
            registers,
            strings: BTreeMap::new(),
            memory,
            writes: Vec::new(),
            links: BTreeMap::new(),
            stats: BTreeMap::new(),
        }
    }

    #[test]
    fn the_link_size_is_written_back() {
        let mut fake = fake();
        fake.strings.insert(0x1000, b"/tmp/link\0".to_vec());
        fake.stats.insert(b"/tmp/link".to_vec(), symlink_stat());
        fake.links
            .insert(b"/tmp/link".to_vec(), b"target/path".to_vec());
        assert_eq!(handle_sysexit_end(&mut fake), 0);
        assert_eq!(fake.writes.len(), 1);
        let (dst, written) = &fake.writes[0];
        assert_eq!(*dst, 0x2000);
        let size = i64::from_ne_bytes(
            written[STAT_SIZE_OFFSET..STAT_SIZE_OFFSET + 8]
                .try_into()
                .unwrap(),
        );
        assert_eq!(size, b"target/path".len() as i64);
    }

    #[test]
    fn a_regular_file_is_left_alone() {
        let mut fake = fake();
        fake.strings.insert(0x1000, b"/tmp/file\0".to_vec());
        fake.stats.insert(b"/tmp/file".to_vec(), regular_stat());
        assert_eq!(handle_sysexit_end(&mut fake), 0);
        assert!(fake.writes.is_empty());
    }

    #[test]
    fn a_failed_lstat_is_left_alone() {
        let mut fake = fake();
        fake.registers
            .insert((Bank::Current, SYSARG_RESULT), (-2i64) as u64);
        fake.strings.insert(0x1000, b"/tmp/link\0".to_vec());
        fake.stats.insert(b"/tmp/link".to_vec(), symlink_stat());
        assert_eq!(handle_sysexit_end(&mut fake), 0);
        assert!(fake.writes.is_empty());
    }

    #[test]
    fn another_syscall_is_ignored() {
        let mut fake = fake();
        fake.sysnum = Sysnum::stat as i32;
        fake.strings.insert(0x1000, b"/tmp/link\0".to_vec());
        fake.stats.insert(b"/tmp/link".to_vec(), symlink_stat());
        assert_eq!(handle_sysexit_end(&mut fake), 0);
        assert!(fake.writes.is_empty());
    }

    #[test]
    fn a_too_long_path_is_an_error() {
        let mut fake = fake();
        fake.strings.insert(0x1000, vec![b'a'; PATH_MAX]);
        assert_eq!(handle_sysexit_end(&mut fake), ENAMETOOLONG);
        assert!(fake.writes.is_empty());
    }

    #[test]
    fn a_missing_host_path_propagates_the_error() {
        let mut fake = fake();
        fake.strings.insert(0x1000, b"/tmp/gone\0".to_vec());
        // No lstat entry: -ENOENT.
        assert_eq!(handle_sysexit_end(&mut fake), -2);
    }

    #[test]
    fn the_mode_test_is_the_c_one() {
        assert!(is_symlink(0o120777));
        assert!(!is_symlink(0o100644));
        assert!(!is_symlink(0o040755));
        assert!(!is_symlink(0));
    }

    #[test]
    fn the_prefix_constants_match_the_c() {
        assert_eq!(PREFIX, ".proot.l2s.");
        assert_eq!(DELETED_SUFFIX, " (deleted)");
    }

    #[test]
    fn modes_are_printed_in_octal_and_read_back() {
        // 0o755 is printed "755" and read back as 0o755.
        assert_eq!(dtoo(0o755), 755);
        assert_eq!(otod(755), 0o755);
        assert_eq!(otod(dtoo(0o644)), 0o644);
        assert_eq!(otod(dtoo(0o4755)), 0o4755);
        assert_eq!(dtoo(0), 0);
        assert_eq!(otod(0), 0);
    }

    #[test]
    fn the_name_is_the_final_component() {
        assert_eq!(get_name(b"/a/b/c"), b"c");
        assert_eq!(get_name(b"c"), b"c");
        assert_eq!(get_name(b"/a/b/"), b"");
        assert_eq!(get_name(b"/"), b"");
    }

    #[test]
    fn the_directory_drops_the_final_component() {
        assert_eq!(get_dir_path(b"/a/b/c"), b"/a/b");
        // The trailing separator is skipped, then the one before "b" is found.
        assert_eq!(get_dir_path(b"/a/b/"), b"/a");
        assert_eq!(get_dir_path(b"/a"), b"/");
        assert_eq!(get_dir_path(b"a"), b"a");
        // A trailing separator after the root is skipped, not the root.
        assert_eq!(get_dir_path(b"//"), b"/");
    }

    #[test]
    fn the_meta_path_tags_the_final_component() {
        assert_eq!(
            get_meta_path(b"/a/b/c"),
            Ok(b"/a/b/.proot-meta-file.c".to_vec())
        );
        // "dir/" names "dir".
        assert_eq!(
            get_meta_path(b"/a/b/"),
            Ok(b"/a/.proot-meta-file.b".to_vec())
        );
        // In the root, no double separator.
        assert_eq!(get_meta_path(b"/c"), Ok(b"/.proot-meta-file.c".to_vec()));
        // A relative name has no directory: its own name is the directory part.
        assert_eq!(get_meta_path(b"c"), Ok(b"c/.proot-meta-file.c".to_vec()));
        // Too long.
        let long = vec![b'a'; PATH_MAX - 1];
        assert_eq!(get_meta_path(&long), Err(ENAMETOOLONG));
    }

    #[test]
    fn the_permission_digit_is_the_one_of_the_emulated_id() {
        let config = FakeId {
            ruid: 1000,
            euid: 1000,
            rgid: 1000,
            egid: 1000,
            ..FakeId::default()
        };
        // 0o754: owner 7, group 5, other 4.
        let mode = 0o754;
        assert_eq!(get_permissions_of(mode, 1000, 1000, 1000, 1000), 7);
        // The group's digit, for a member of the group that owns nothing.
        assert_eq!(get_permissions_of(mode, 0, 1000, 1000, 1000), 5);
        assert_eq!(get_permissions_of(mode, 0, 0, 1000, 1000), 4);
        // Root is always owner, and gets RW -- of 0o754's 7: 7.
        assert_eq!(get_permissions_of(mode, 0, 0, 0, 0), 7);
        // 0o100: the owner digit is 1, plus RW.
        assert_eq!(get_permissions_of(0o100, 0, 0, 0, 0), 7);
        // No permission at all: only RW.
        assert_eq!(get_permissions_of(0, 0, 0, 0, 0), 6);

        // The effective ids by default, the real ones when asked.
        let meta = (mode, 1000, 1000);
        assert_eq!(get_permissions(meta, &config, false), 7);
        let config = FakeId {
            ruid: 0,
            euid: 1000,
            rgid: 0,
            egid: 1000,
            ..FakeId::default()
        };
        assert_eq!(get_permissions(meta, &config, true), 7);
        assert_eq!(get_permissions(meta, &config, false), 7);
        // A mode of 0o644 read for another uid: the other's digit.
        assert_eq!(get_permissions_of(0o644, 1000, 1000, 5, 5), 4);
        // With the real ids used, the owner (5) is this time the one read.
        let config = FakeId {
            ruid: 1000,
            euid: 1000,
            rgid: 1000,
            egid: 1000,
            ..FakeId::default()
        };
        assert_eq!(get_permissions((0o644, 1000, 1000), &config, true), 6);
    }

    #[test]
    fn every_directory_up_to_the_relative_one_is_checked() {
        let config = FakeId {
            euid: 1000,
            egid: 1000,
            ..FakeId::default()
        };
        // /a is 0o700 (owner), /a/b is 0o750 (group), /a/b/c 0o704 (other).
        let meta = |path: &[u8]| -> MetaEntry {
            match path {
                b"/a/.proot-meta-file.b" => (0o700, 1000, 1000),
                b"/a/b/.proot-meta-file.c" => (0o750, 0, 1000),
                b"/a/b/c/.proot-meta-file.d" => (0o704, 0, 0),
                _ => (0o755, 1000, 1000),
            }
        };
        let guest = |_path: &[u8]| true;
        let mut read_meta = meta;
        let mut belongs = guest;

        // The parent of /a/b/c/d is /a/b/c, which needs write: 0o704 has none.
        assert_eq!(
            check_dir_perms(
                b'w',
                b"/a/b/c/d",
                b"/",
                &config,
                &mut read_meta,
                &mut belongs
            ),
            EACCES
        );
        // Reading needs execute only: the other's bit is there.
        assert_eq!(
            check_dir_perms(
                b'r',
                b"/a/b/c/d",
                b"/",
                &config,
                &mut read_meta,
                &mut belongs
            ),
            0
        );

        // Walking up stops at the relative path: from /a/b/c/d up to /a/b,
        // /a/b is 0o750 (group executes) and /a is 0o700 (not walked).
        let mut read_meta = meta;
        let mut belongs = guest;
        assert_eq!(
            check_dir_perms(
                b'r',
                b"/a/b/c/d",
                b"/a/b",
                &config,
                &mut read_meta,
                &mut belongs
            ),
            0
        );

        // A directory out of the guestfs ends the walk.
        let mut read_meta = meta;
        let mut belongs = |path: &[u8]| path != b"/a";
        assert_eq!(
            check_dir_perms(
                b'r',
                b"/a/b/c/d",
                b"/",
                &config,
                &mut read_meta,
                &mut belongs
            ),
            0
        );
    }

    #[test]
    fn an_umount_drops_the_exact_binding() {
        let bindings = vec![
            Binding {
                host_path: b"/host/root".to_vec(),
                guest_path: b"/".to_vec(),
            },
            Binding {
                host_path: b"/host/mnt".to_vec(),
                guest_path: b"/mnt".to_vec(),
            },
        ];

        // The root: the host-only bindings are dropped, not the root one.
        assert_eq!(
            emulate_umount(b"/", &bindings),
            UmountPlan::FreeHostOnlyBindings
        );
        // A binding: dropped.
        assert_eq!(
            emulate_umount(b"/mnt", &bindings),
            UmountPlan::FreeBinding {
                guest_path: b"/mnt".to_vec()
            }
        );
        // Nothing there: nothing.
        assert_eq!(emulate_umount(b"/gone", &bindings), UmountPlan::Nothing);
        // A target inside a binding is not the binding: nothing.
        assert_eq!(emulate_umount(b"/mnt/sub", &bindings), UmountPlan::Nothing);
    }

    #[test]
    fn a_pivot_root_moves_the_root_and_its_bindings() {
        fn binding(host: &[u8], guest: &[u8]) -> Binding {
            Binding {
                host_path: host.to_vec(),
                guest_path: guest.to_vec(),
            }
        }

        // The current bindings: the root, the new root, something under it,
        // and something outside it.
        let bindings = vec![
            binding(b"/host/root", b"/"),
            binding(b"/host/new", b"/new"),
            binding(b"/host/new/usr", b"/new/usr"),
            binding(b"/host/other", b"/other"),
        ];

        let plan = emulate_pivot_root(
            b"/new",
            b"/oldroot",
            b"/new/home",
            &bindings,
            |path| {
                assert_eq!(path, b"/new");
                Ok(b"/host/new/".to_vec())
            },
            |path| {
                assert_eq!(path, b"/new");
                Ok(b"/new".to_vec())
            },
            |put_old, base| {
                assert_eq!(put_old, b"/oldroot");
                assert_eq!(base, b"/");
                Ok(b"/oldroot/".to_vec())
            },
        )
        .unwrap();

        assert_eq!(plan.new_root_host, b"/host/new");
        assert_eq!(plan.new_root_guest, b"/new");
        assert_eq!(plan.old_root_host, b"/host/root");
        // put_old is not under the new root: nothing is stacked.
        assert_eq!(plan.put_old_after, None);
        assert!(!plan.stack_old_root);
        // The cwd is rebased under the new root.
        assert_eq!(plan.rebased_cwd, Some(b"/home".to_vec()));
        // The new root binding is dropped, the one under it is rebased (and
        // dropped), and the other is kept: nothing to re-expose.
        assert_eq!(
            plan.actions,
            vec![
                BindingAction::Remove {
                    guest_path: b"/new".to_vec()
                },
                BindingAction::Insert {
                    host_path: b"/host/new/usr".to_vec(),
                    guest_path: b"/usr".to_vec()
                },
                BindingAction::Remove {
                    guest_path: b"/new/usr".to_vec()
                },
            ]
        );

        // put_old under the new root: it is re-exposed there.
        let plan = emulate_pivot_root(
            b"/new",
            b"/new/oldroot",
            b"/",
            &bindings,
            |_| Ok(b"/host/new".to_vec()),
            |_| Ok(b"/new".to_vec()),
            |_put_old, base| {
                // An absolute put_old is canonicalized from the root.
                assert_eq!(base, b"/");
                Ok(b"/new/oldroot".to_vec())
            },
        )
        .unwrap();
        assert_eq!(plan.put_old_after, Some(b"/oldroot".to_vec()));
        // /other is re-exposed as /oldroot/other.
        assert!(plan.actions.contains(&BindingAction::Insert {
            host_path: b"/host/other".to_vec(),
            guest_path: b"/oldroot/other".to_vec()
        }));

        // pivot_root(".", ".") into another file: the old root is stacked.
        // The cwd is not under the new root: it stays.
        let plan = emulate_pivot_root(
            b"/new",
            b"/new",
            b"/other",
            &bindings,
            |_| Ok(b"/host/new".to_vec()),
            |_| Ok(b"/new".to_vec()),
            |put_old, base| {
                // put_old "/new" is absolute: canonicalized from the root,
                // where it is the new root itself.
                assert_eq!(put_old, b"/new");
                assert_eq!(base, b"/");
                Ok(b"/new".to_vec())
            },
        )
        .unwrap();
        assert_eq!(plan.put_old_after, None);
        assert!(plan.stack_old_root);
        assert_eq!(plan.rebased_cwd, None);

        // No root binding: nothing.
        assert_eq!(
            emulate_pivot_root(
                b"/new",
                b"/oldroot",
                b"/",
                &bindings[1..],
                |_| Ok(b"/host/new".to_vec()),
                |_| Ok(b"/new".to_vec()),
                |_, _| Ok(b"/oldroot".to_vec()),
            ),
            None
        );
    }

    #[test]
    fn a_mount_becomes_a_binding() {
        // Runs emulate_mount with the operations of a mount whose source
        // canonicalizes to /src (or `canonical_src`), whose dereference
        // answers `deref` (the host path /host/fd), whose translation gives
        // `host_src`, and whose target canonicalizes to `canonical_target`.
        fn run(
            mount: Mount,
            canonical_src: Vec<u8>,
            deref: i32,
            host_src: Vec<u8>,
            canonical_target: Vec<u8>,
        ) -> MountEmulation {
            let mut translated = false;
            let mut guest_canonicalize = |_path: &[u8]| Ok(canonical_src.clone());
            let mut deref_source = |_path: &[u8], host: &mut Vec<u8>| {
                *host = b"/host/fd".to_vec();
                deref
            };
            let mut translate_source = |_path: &[u8]| {
                translated = true;
                Ok(host_src.clone())
            };
            let mut canonicalize_target = |_path: &[u8]| Ok(canonical_target.clone());
            let result = {
                let mut operations = MountOperations {
                    guest_canonicalize: &mut guest_canonicalize,
                    deref_source: &mut deref_source,
                    translate_source: &mut translate_source,
                    canonicalize_target: &mut canonicalize_target,
                    cover_cwd: None,
                };
                emulate_mount(&mount, &mut operations)
            };
            // The source is translated only when it wasn't a descriptor.
            let expect_translated = mount.flags & MS_BIND != 0
                && deref == 0
                && matches!(result, MountEmulation::Bind { .. });
            assert_eq!(translated, expect_translated, "{mount:?} -> {result:?}");
            result
        }

        // A bind mount of a plain path: translated, finality chopped.
        let mount = Mount {
            src_user: b"/src",
            target_user: b"/target",
            fstype: b"none",
            flags: MS_BIND,
        };
        assert_eq!(
            run(
                mount,
                b"/src".to_vec(),
                0,
                b"/host/src/".to_vec(),
                b"/guest/target".to_vec()
            ),
            MountEmulation::Bind {
                host_path: b"/host/src".to_vec(),
                guest_path: b"/guest/target".to_vec(),
                is_bind: true
            }
        );

        // A bind mount of a descriptor: the host path is the referee.
        assert_eq!(
            run(
                mount,
                b"/src".to_vec(),
                1,
                b"/host/src".to_vec(),
                b"/guest/target".to_vec()
            ),
            MountEmulation::Bind {
                host_path: b"/host/fd".to_vec(),
                guest_path: b"/guest/target".to_vec(),
                is_bind: true
            }
        );

        // A failed dereference: ignored.
        assert_eq!(
            run(
                mount,
                b"/src".to_vec(),
                -2,
                b"/host/src".to_vec(),
                b"/guest/target".to_vec()
            ),
            MountEmulation::Ignored
        );

        // A proc mount: the host /proc.
        let mount = Mount {
            src_user: b"proc",
            target_user: b"/target",
            fstype: b"proc",
            flags: 0,
        };
        assert_eq!(
            run(
                mount,
                b"/src".to_vec(),
                0,
                b"/host/src".to_vec(),
                b"/guest/proc".to_vec()
            ),
            MountEmulation::Bind {
                host_path: b"/proc".to_vec(),
                guest_path: b"/guest/proc".to_vec(),
                is_bind: false
            }
        );

        // A tmpfs: a fresh binding.
        let mount = Mount {
            src_user: b"tmpfs",
            target_user: b"/target",
            fstype: b"tmpfs",
            flags: 0,
        };
        assert_eq!(
            run(
                mount,
                b"/src".to_vec(),
                0,
                b"/host/src".to_vec(),
                b"/guest/tmp".to_vec()
            ),
            MountEmulation::Tmpfs {
                guest_path: b"/guest/tmp".to_vec()
            }
        );

        // A remount, or another file-system: ignored.
        let mount = Mount {
            flags: MS_REMOUNT | MS_BIND,
            ..mount
        };
        assert_eq!(
            run(
                mount,
                b"/src".to_vec(),
                0,
                b"/host/src".to_vec(),
                b"/guest/tmp".to_vec()
            ),
            MountEmulation::Ignored
        );
        let mount = Mount {
            fstype: b"ext4",
            flags: 0,
            ..mount
        };
        assert_eq!(
            run(
                mount,
                b"/src".to_vec(),
                0,
                b"/host/src".to_vec(),
                b"/guest/tmp".to_vec()
            ),
            MountEmulation::Ignored
        );
    }

    #[test]
    fn the_cwd_is_covered_by_a_mount_above_it() {
        // No mount above the cwd: nothing.
        assert_eq!(
            cover_cwd(
                b"/usr",
                b"/home/me",
                None,
                || panic!("not translated"),
                |_| true
            ),
            None
        );
        // A mount on an ancestor of the cwd: the host cwd is remembered, if
        // it is a directory.
        assert_eq!(
            cover_cwd(
                b"/home",
                b"/home/me",
                None,
                || Ok(b"/host/home".to_vec()),
                |path| {
                    assert_eq!(path, b"/host/home");
                    true
                }
            ),
            Some(b"/host/home".to_vec())
        );
        // Not a directory: nothing.
        assert_eq!(
            cover_cwd(
                b"/home",
                b"/home/me",
                None,
                || Ok(b"/host/home".to_vec()),
                |_| false
            ),
            None
        );
        // Already covered: nothing more.
        assert_eq!(
            cover_cwd(
                b"/home",
                b"/home/me",
                Some(b"/host/home"),
                || panic!("not translated"),
                |_| true
            ),
            None
        );
        // Exactly the cwd: covered.
        assert_eq!(
            cover_cwd(
                b"/home/me/",
                b"/home/me",
                None,
                || Ok(b"/host/me".to_vec()),
                |_| true
            ),
            Some(b"/host/me".to_vec())
        );
        // A path sharing the cwd's characters but not a component: not
        // covered.
        assert_eq!(
            cover_cwd(
                b"/home/med",
                b"/home/me",
                None,
                || panic!("not translated"),
                |_| true
            ),
            None
        );
    }

    #[test]
    fn a_descriptor_link_is_dereferenced() {
        // /proc/7/fd/3 is a link to /tmp/file.
        let guest = b"/proc/7/fd/3".to_vec();
        let mut substitute = |path: &[u8]| Ok([path, b" (host)"].concat());
        let mut readlink = |path: &[u8]| {
            assert_eq!(path, b"/proc/7/fd/3 (host)");
            Ok(b"/tmp/file".to_vec())
        };
        let mut detranslate = |referee: &[u8], link: &[u8]| {
            assert_eq!(referee, b"/tmp/file");
            assert_eq!(link, b"/proc/7/fd/3 (host)");
            Ok(b"/guest/file".to_vec())
        };
        let mut operations = DerefOperations {
            substitute_binding: &mut substitute,
            readlink: &mut readlink,
            detranslate_path: &mut detranslate,
        };
        assert_eq!(
            deref_fd_link(&guest, true, &mut operations),
            DerefFdLink {
                status: 1,
                guest_path: b"/guest/file".to_vec(),
                host_path: Some(b"/tmp/file".to_vec())
            }
        );

        // Not a descriptor link: 0, the path is kept.
        let guest = b"/tmp/file".to_vec();
        let mut operations = DerefOperations {
            substitute_binding: &mut substitute,
            readlink: &mut readlink,
            detranslate_path: &mut detranslate,
        };
        assert_eq!(
            deref_fd_link(&guest, false, &mut operations),
            DerefFdLink {
                status: 0,
                guest_path: b"/tmp/file".to_vec(),
                host_path: None
            }
        );

        // A pipe: the referee isn't a path, -ENOTDIR.
        let guest = b"/proc/7/fd/3".to_vec();
        let mut pipe = |_path: &[u8]| Ok(b"pipe:[123]".to_vec());
        let mut operations = DerefOperations {
            substitute_binding: &mut substitute,
            readlink: &mut pipe,
            detranslate_path: &mut detranslate,
        };
        assert_eq!(
            deref_fd_link(&guest, false, &mut operations),
            DerefFdLink {
                status: -20,
                guest_path: b"/proc/7/fd/3".to_vec(),
                host_path: None
            }
        );

        // A readlink error is the C's -errno.
        let mut failing = |_path: &[u8]| Err(-2);
        let mut operations = DerefOperations {
            substitute_binding: &mut substitute,
            readlink: &mut failing,
            detranslate_path: &mut detranslate,
        };
        assert_eq!(
            deref_fd_link(&guest, false, &mut operations),
            DerefFdLink {
                status: -2,
                guest_path: b"/proc/7/fd/3".to_vec(),
                host_path: None
            }
        );

        // "/proc/self/fd/3" is no pid: not a link (the C's sscanf needs an
        // int).
        let guest = b"/proc/self/fd/3".to_vec();
        let mut operations = DerefOperations {
            substitute_binding: &mut substitute,
            readlink: &mut readlink,
            detranslate_path: &mut detranslate,
        };
        assert_eq!(deref_fd_link(&guest, false, &mut operations).status, 0);
        // Neither is a path with something after the number.
        let guest = b"/proc/7/fd/3x".to_vec();
        let mut operations = DerefOperations {
            substitute_binding: &mut substitute,
            readlink: &mut readlink,
            detranslate_path: &mut detranslate,
        };
        assert_eq!(deref_fd_link(&guest, false, &mut operations).status, 0);
    }

    #[test]
    fn a_permission_error_is_overridden_for_root() {
        const GETUID: i32 = 24;
        const VOID: i32 = 0;
        let user = FakeId {
            euid: 1000,
            ..FakeId::default()
        };
        let root = FakeId {
            euid: 0,
            ..FakeId::default()
        };

        // A call set to getuid or void "succeeded": its result is cleared.
        assert_eq!(
            handle_perm_err_exit_end(-1, GETUID, &user, false, GETUID, VOID),
            0
        );
        assert_eq!(
            handle_perm_err_exit_end(-2, VOID, &user, false, GETUID, VOID),
            0
        );
        // Another error stands.
        assert_eq!(
            handle_perm_err_exit_end(-2, 15, &user, false, GETUID, VOID),
            -2
        );
        // A permission error is overridden for root...
        assert_eq!(
            handle_perm_err_exit_end(-1, 15, &root, false, GETUID, VOID),
            0
        );
        assert_eq!(
            handle_perm_err_exit_end(-13, 15, &root, false, GETUID, VOID),
            0
        );
        // ...or when asked to, even for a user...
        assert_eq!(
            handle_perm_err_exit_end(-1, 15, &user, true, GETUID, VOID),
            0
        );
        // ...but stands otherwise.
        assert_eq!(
            handle_perm_err_exit_end(-1, 15, &user, false, GETUID, VOID),
            -1
        );
        assert_eq!(
            handle_perm_err_exit_end(-13, 15, &user, false, GETUID, VOID),
            -13
        );
        // A success is kept.
        assert_eq!(
            handle_perm_err_exit_end(5, 15, &user, false, GETUID, VOID),
            5
        );
    }

    #[test]
    fn an_open_follows_the_final_component_unless_it_creates_or_keeps_it() {
        // Plain open: followed.
        assert!(open_derefs_final(O_RDONLY));
        // O_NOFOLLOW: not followed.
        assert!(!open_derefs_final(O_NOFOLLOW));
        // O_EXCL alone: followed (there is no file to create).
        assert!(open_derefs_final(O_EXCL));
        // O_EXCL with O_CREAT: not followed, the file is new.
        assert!(!open_derefs_final(O_EXCL | O_CREAT));
        // O_CREAT alone: followed, the file may exist.
        assert!(open_derefs_final(O_CREAT));
    }

    #[test]
    fn an_empty_path_of_the_cwd_becomes_dot() {
        const AT_EMPTY_PATH: u64 = 0x1000;
        let mut path = Vec::new();
        // The empty path of AT_FDCWD with AT_EMPTY_PATH: the cwd.
        empty_path_at_cwd(AT_FDCWD, &mut path, 0x1234, AT_EMPTY_PATH);
        assert_eq!(path, b".");
        // A NULL pointer stays empty (the kernel rejects it).
        let mut path = Vec::new();
        empty_path_at_cwd(AT_FDCWD, &mut path, 0, AT_EMPTY_PATH);
        assert!(path.is_empty());
        // Another descriptor, or without the flag: unchanged.
        let mut path = Vec::new();
        empty_path_at_cwd(3, &mut path, 0x1234, AT_EMPTY_PATH);
        assert!(path.is_empty());
        let mut path = Vec::new();
        empty_path_at_cwd(AT_FDCWD, &mut path, 0x1234, 0);
        assert!(path.is_empty());
        // A non-empty path: unchanged.
        let mut path = b"/x".to_vec();
        empty_path_at_cwd(AT_FDCWD, &mut path, 0x1234, AT_EMPTY_PATH);
        assert_eq!(path, b"/x");
    }

    #[test]
    fn permissions_are_forced_during_translation() {
        let modes = ChmodModes {
            chmod: 0o600,
            fchmodat: 0o640,
            fchmodat2: 0o660,
            fchmodat2_flags: 0,
        };

        // A regular file 0o400: the owner gets rw.
        let access = HostPathAccess {
            lstat_mode: Some(0o100400),
            stat_mode: None,
            is_final: true,
        };
        assert_eq!(
            override_permissions(&access, Sysnum::chmod as i32, &modes),
            Some(PermissionOverride {
                new_mode: 0o600,
                restore_mode: 0o600
            })
        );
        // A regular file 0o644 already gives the owner rw: nothing (no x
        // is added to files).
        let access = HostPathAccess {
            lstat_mode: Some(0o100644),
            stat_mode: None,
            is_final: true,
        };
        assert_eq!(
            override_permissions(&access, Sysnum::chmod as i32, &modes),
            None
        );
        // Already rwx for the owner: nothing.
        let access = HostPathAccess {
            lstat_mode: Some(0o100700),
            ..HostPathAccess::default()
        };
        assert_eq!(
            override_permissions(&access, Sysnum::chmod as i32, &modes),
            None
        );
        // No lstat: nothing.
        let access = HostPathAccess::default();
        assert_eq!(
            override_permissions(&access, Sysnum::chmod as i32, &modes),
            None
        );

        // A directory always gets x.
        let access = HostPathAccess {
            lstat_mode: Some(0o040600),
            is_final: false,
            ..HostPathAccess::default()
        };
        assert_eq!(
            override_permissions(&access, Sysnum::chmod as i32, &modes),
            Some(PermissionOverride {
                new_mode: 0o700,
                restore_mode: 0o040600
            })
        );

        // A symlink: the target's mode is used, and a failed stat gives up.
        let link = HostPathAccess {
            lstat_mode: Some(0o120777),
            stat_mode: None,
            is_final: true,
        };
        assert_eq!(
            override_permissions(&link, Sysnum::chmod as i32, &modes),
            None
        );
        let link = HostPathAccess {
            lstat_mode: Some(0o120777),
            stat_mode: Some(0o100400),
            is_final: true,
        };
        assert_eq!(
            override_permissions(&link, Sysnum::chmod as i32, &modes),
            Some(PermissionOverride {
                new_mode: 0o600,
                restore_mode: 0o600
            })
        );

        // The stat syscalls leave the final component alone...
        for sysnum in [
            Sysnum::lstat,
            Sysnum::lstat64,
            Sysnum::newfstatat,
            Sysnum::fstatat64,
            Sysnum::statx,
            Sysnum::stat,
            Sysnum::stat64,
            Sysnum::statfs,
            Sysnum::statfs64,
            Sysnum::oldstat,
            Sysnum::oldlstat,
        ] {
            let access = HostPathAccess {
                lstat_mode: Some(0o100644),
                is_final: true,
                ..HostPathAccess::default()
            };
            assert_eq!(override_permissions(&access, sysnum as i32, &modes), None);
        }
        // ...but a non final one is always restored to its previous mode.
        let access = HostPathAccess {
            lstat_mode: Some(0o100044),
            is_final: false,
            ..HostPathAccess::default()
        };
        assert_eq!(
            override_permissions(&access, Sysnum::lstat as i32, &modes)
                .unwrap()
                .restore_mode,
            0o100044
        );

        // fchmodat2 on a symlink with AT_SYMLINK_NOFOLLOW: the previous mode.
        let modes_nofollow = ChmodModes {
            fchmodat2_flags: 0x100,
            ..modes
        };
        let link = HostPathAccess {
            lstat_mode: Some(0o120777),
            stat_mode: Some(0o100400),
            is_final: true,
        };
        assert_eq!(
            override_permissions(&link, Sysnum::fchmodat2 as i32, &modes_nofollow)
                .unwrap()
                .restore_mode,
            0o100400
        );
        assert_eq!(
            override_permissions(&link, Sysnum::fchmodat2 as i32, &modes)
                .unwrap()
                .restore_mode,
            0o660
        );

        // Another syscall: the previous mode.
        let access = HostPathAccess {
            lstat_mode: Some(0o100044),
            is_final: true,
            ..HostPathAccess::default()
        };
        assert_eq!(
            override_permissions(&access, Sysnum::getcwd as i32, &modes)
                .unwrap()
                .restore_mode,
            0o100044
        );
    }

    #[test]
    fn orphaned_meta_files_are_removed_last() {
        // All entries are meta files of missing files: all removed.
        let entries = vec![
            b".".to_vec(),
            b"..".to_vec(),
            b".proot-meta-file.a".to_vec(),
            b".proot-meta-file.b".to_vec(),
        ];
        let deleted = {
            let mut exists = |_path: &[u8]| false;
            let mut unlinked = Vec::new();
            let mut unlink = |path: &[u8]| {
                unlinked.push(path.to_vec());
                0
            };
            let deleted = remove_orphaned_meta_files(b"/d", &entries, &mut exists, &mut unlink);
            (deleted, unlinked)
        };
        assert_eq!(
            deleted.0,
            vec![
                b".proot-meta-file.a".to_vec(),
                b".proot-meta-file.b".to_vec()
            ]
        );
        assert_eq!(
            deleted.1,
            vec![
                b"/d/.proot-meta-file.a".to_vec(),
                b"/d/.proot-meta-file.b".to_vec()
            ]
        );

        // A regular file: nothing is removed.
        let entries = vec![b".proot-meta-file.a".to_vec(), b"file".to_vec()];
        let (deleted, unlinked) = {
            let mut exists = |_path: &[u8]| false;
            let mut unlinked = Vec::new();
            let mut unlink = |path: &[u8]| {
                unlinked.push(path.to_vec());
                0
            };
            let deleted = remove_orphaned_meta_files(b"/d", &entries, &mut exists, &mut unlink);
            (deleted, unlinked)
        };
        assert!(deleted.is_empty());
        assert!(unlinked.is_empty());

        // A meta file whose file exists: nothing is removed.
        let entries = vec![b".proot-meta-file.a".to_vec()];
        let deleted = {
            let mut exists = |path: &[u8]| path == b"/d/a";
            let mut unlink = |_path: &[u8]| 0;
            remove_orphaned_meta_files(b"/d", &entries, &mut exists, &mut unlink)
        };
        assert!(deleted.is_empty());

        // A meta file for an empty name belongs to nothing: removed.
        let entries = vec![b".proot-meta-file.".to_vec()];
        let deleted = {
            let mut exists = |_path: &[u8]| false;
            let mut unlink = |_path: &[u8]| 0;
            remove_orphaned_meta_files(b"/d", &entries, &mut exists, &mut unlink)
        };
        assert_eq!(deleted, vec![b".proot-meta-file.".to_vec()]);
    }

    #[test]
    fn a_rename_moves_the_meta_file_along() {
        // Renamed: the old meta file goes to the new path.
        assert_eq!(handle_rename_exit_end(0, 0, false, true), RenameExit::Move);
        // No meta file: nothing.
        assert_eq!(
            handle_rename_exit_end(0, 0, false, false),
            RenameExit::Nothing
        );
        // The old name still exists (same file, or a whiteout without the
        // flag): nothing.
        assert_eq!(
            handle_rename_exit_end(0, 0, true, true),
            RenameExit::Nothing
        );
        // Except after a whiteout, where the old name is the whiteout.
        assert_eq!(
            handle_rename_exit_end(0, RENAME_WHITEOUT, true, true),
            RenameExit::Move
        );
        // An exchange swaps them.
        assert_eq!(
            handle_rename_exit_end(0, RENAME_EXCHANGE, true, true),
            RenameExit::Exchange
        );
        // A refused rename: nothing.
        assert_eq!(
            handle_rename_exit_end(-17, RENAME_EXCHANGE, false, true),
            RenameExit::Nothing
        );
    }

    #[test]
    fn a_meta_file_of_a_gone_file_is_removed() {
        // The file is there: nothing.
        assert_eq!(
            remove_meta_file_of_a_gone_file(true, b"/d/.proot-meta-file.f", true),
            None
        );
        // Gone, no meta file: nothing.
        assert_eq!(
            remove_meta_file_of_a_gone_file(false, b"/d/.proot-meta-file.f", false),
            None
        );
        // Gone but its meta file remains: it is removed.
        assert_eq!(
            remove_meta_file_of_a_gone_file(false, b"/d/.proot-meta-file.f", true),
            Some(b"/d/.proot-meta-file.f".to_vec())
        );
    }

    #[test]
    fn a_mk_writes_the_meta_file_of_a_new_file() {
        // The kernel gets mode|0700, the meta file the mode itself.
        assert_eq!(handle_mk_enter_end(false, 0o644), Some((0o744, 0o644)));
        // The file exists: the syscall answers EEXIST, nothing to write.
        assert_eq!(handle_mk_enter_end(true, 0o644), None);
    }

    #[test]
    fn an_open_of_a_proc_fd_is_turned_into_dup() {
        let path = b"/proc/42/fd/7";
        // Only fake root.
        assert_eq!(
            openat_to_dup(
                1000,
                42,
                path,
                O_RDONLY,
                |_| panic!("nothing is read"),
                |_| panic!("nothing is stat'ed"),
            ),
            None
        );

        // Not a /proc/<pid>/fd/<N> path.
        assert_eq!(
            openat_to_dup(
                0,
                42,
                b"/data/file",
                O_RDONLY,
                |_| panic!("nothing"),
                |_| panic!("nothing")
            ),
            None
        );

        // A plain descriptor opened for reading, requested for reading.
        assert_eq!(
            openat_to_dup(
                0,
                42,
                path,
                O_RDONLY,
                |fd| {
                    assert_eq!(fd, 7);
                    Some(O_RDONLY as u32)
                },
                |_| panic!("no stat when the access modes agree")
            ),
            Some(7)
        );

        // O_PATH: the kernel must reopen the file.
        assert_eq!(
            openat_to_dup(
                0,
                42,
                path,
                O_RDONLY,
                |_| Some(O_PATH as u32),
                |_| panic!("no stat for O_PATH")
            ),
            None
        );

        // Another access mode on a regular file: no dup.
        assert_eq!(
            openat_to_dup(
                0,
                42,
                path,
                O_RDONLY,
                |_| Some(O_WRONLY as u32),
                |p| {
                    assert_eq!(p, path);
                    true
                }
            ),
            None
        );
        // ... but a tty, pipe or socket is still duped.
        assert_eq!(
            openat_to_dup(0, 42, path, O_RDONLY, |_| Some(O_WRONLY as u32), |_| false),
            Some(7)
        );

        // No fdinfo flags: neither check stops it (the O_PATH one reads 0).
        assert_eq!(
            openat_to_dup(0, 42, path, O_RDONLY, |_| None, |_| panic!("no stat")),
            Some(7)
        );

        // The number must be the whole rest, a non-negative int.
        for bad in [
            &b"/proc/42/fd/"[..],
            &b"/proc/42/fd/abc"[..],
            &b"/proc/42/fd/7x"[..],
            &b"/proc/42/fd/-1"[..],
            &b"/proc/42/fd/99999999999999999999"[..],
        ] {
            assert_eq!(
                openat_to_dup(
                    0,
                    42,
                    bad,
                    O_RDONLY,
                    |_| panic!("nothing"),
                    |_| panic!("nothing")
                ),
                None,
                "{bad:?}"
            );
        }
        // strtol() skips leading white space.
        assert_eq!(
            openat_to_dup(
                0,
                42,
                b"/proc/42/fd/ 7",
                O_RDONLY,
                |fd| {
                    assert_eq!(fd, 7);
                    Some(O_RDONLY as u32)
                },
                |_| panic!("no stat")
            ),
            Some(7)
        );
    }

    #[test]
    fn an_open_checks_or_creates_the_meta_file() {
        let config = FakeId {
            euid: 1000,
            egid: 100,
            ..FakeId::default()
        };

        // No meta file, not creating: nothing.
        assert_eq!(
            handle_open_enter_end(O_RDONLY, true, false, 0o644, &config, 7),
            OpenEnter::Nothing
        );

        // Creating a file that doesn't exist: the meta file is written.
        assert_eq!(
            handle_open_enter_end(O_CREAT | O_WRONLY, false, false, 0o644, &config, 7),
            OpenEnter::WriteMeta {
                poke_mode: 0o644 | 0o700,
                meta_mode: 0o644,
                owner: 1000,
                group: 100
            }
        );

        // O_CREAT on an existing file: its permissions are checked.
        assert_eq!(
            handle_open_enter_end(O_CREAT | O_WRONLY, true, true, 0o644, &config, 6),
            OpenEnter::Nothing
        );
        assert_eq!(
            handle_open_enter_end(O_CREAT | O_WRONLY, true, true, 0o644, &config, 4),
            OpenEnter::Deny(EACCES)
        );

        // The access mode is what is asked.
        assert_eq!(
            handle_open_enter_end(O_RDONLY, true, true, 0, &config, 4),
            OpenEnter::Nothing
        );
        assert_eq!(
            handle_open_enter_end(O_RDONLY, true, true, 0, &config, 2),
            OpenEnter::Deny(EACCES)
        );
        assert_eq!(
            handle_open_enter_end(O_RDWR, true, true, 0, &config, 6),
            OpenEnter::Nothing
        );
        assert_eq!(
            handle_open_enter_end(O_RDWR, true, true, 0, &config, 4),
            OpenEnter::Deny(EACCES)
        );
    }

    #[test]
    fn a_chmod_is_written_back_only_once_applied() {
        let pending = Some((0o644, (0o755, 1, 2)));
        assert_eq!(handle_chmod_exit_end(pending, 0, true), Some((0o644, 1, 2)));
        // Refused by the kernel: nothing.
        assert_eq!(handle_chmod_exit_end(pending, -1, true), None);
        // Meta file gone: nothing.
        assert_eq!(handle_chmod_exit_end(pending, 0, false), None);
        // Nothing pending: nothing.
        assert_eq!(handle_chmod_exit_end(None, 0, true), None);
    }

    #[test]
    fn only_the_owner_or_root_may_chown() {
        let owner = FakeId {
            euid: 1000,
            ..FakeId::default()
        };
        let meta = (0o644, 1000, 100);

        // The owner may change the group, not the owner.
        assert_eq!(
            handle_chown_enter_end(u32::MAX, 200, &owner, meta),
            ChownEnter::Write {
                owner: 1000,
                group: 200,
                poke_owner: Some(1000)
            }
        );
        // The owner asking for another owner: it is given back to them,
        // only the group changes.
        assert_eq!(
            handle_chown_enter_end(2000, 200, &owner, meta),
            ChownEnter::Write {
                owner: 1000,
                group: 200,
                poke_owner: Some(1000)
            }
        );
        // Someone who owns neither the file nor root: EPERM.
        assert_eq!(
            handle_chown_enter_end(2000, 200, &owner, (0o644, 7, 7)),
            ChownEnter::Deny(EPERM)
        );
        // Root may change both.
        let root = FakeId {
            euid: 0,
            ..FakeId::default()
        };
        assert_eq!(
            handle_chown_enter_end(2000, 200, &root, meta),
            ChownEnter::Write {
                owner: 2000,
                group: 200,
                poke_owner: None
            }
        );
        // -1 keeps the meta file's value.
        assert_eq!(
            handle_chown_enter_end(u32::MAX, u32::MAX, &root, meta),
            ChownEnter::Write {
                owner: 1000,
                group: 100,
                poke_owner: None
            }
        );
    }

    #[test]
    fn only_the_owner_may_chmod() {
        let owner = FakeId {
            euid: 1000,
            ..FakeId::default()
        };
        // The owner: the mode is applied, masked to 0o7777 and made real.
        assert_eq!(
            handle_chmod_enter_end(0o104755, &owner, 1000, |mode| mode | 0o600),
            ChmodEnter::Apply(0o4755 | 0o600)
        );
        // Root too.
        let root = FakeId {
            euid: 0,
            ..FakeId::default()
        };
        assert_eq!(
            handle_chmod_enter_end(0o644, &root, 7, |mode| mode),
            ChmodEnter::Apply(0o644)
        );
        // Someone else: EPERM, and the real mode is not computed.
        assert_eq!(
            handle_chmod_enter_end(0o644, &owner, 7, |_| unreachable!()),
            ChmodEnter::Deny(EPERM)
        );
    }

    #[test]
    fn utimensat_only_cares_about_changes() {
        let config = FakeId {
            euid: 1000,
            ..FakeId::default()
        };
        let owner = (0o644, 1000, 1000);

        // No times: the owner's write permission is what matters.
        assert_eq!(utimensat_permitted(None, &config, owner, 6), 0);
        assert_eq!(utimensat_permitted(None, &config, owner, 4), EACCES);
        // Not the owner, not root: no.
        assert_eq!(utimensat_permitted(None, &config, (0o644, 7, 7), 6), EACCES);

        // Explicit times (nsec 0), no UTIME_NOW: nothing is changed, no check.
        let explicit = Some((0, 0, true, true));
        assert_eq!(utimensat_permitted(explicit, &config, (0o644, 7, 7), 0), 0);
        // One of them UTIME_NOW: checked.
        let now = Some((0, UTIME_NOW, true, true));
        assert_eq!(utimensat_permitted(now, &config, owner, 6), 0);
        assert_eq!(utimensat_permitted(now, &config, owner, 4), EACCES);

        // Root always passes the owner check.
        let root = FakeId {
            euid: 0,
            ..FakeId::default()
        };
        assert_eq!(utimensat_permitted(None, &root, (0o644, 7, 7), 6), 0);
    }

    #[test]
    fn a_fd_path_is_the_root_the_cwd_or_the_file_of_the_descriptor() {
        let mut path = Vec::new();
        let mut getcwd = || Ok(b"/work".to_vec());
        let mut readlink = |fd: u64, path: &mut Vec<u8>| {
            *path = format!("/tmp/fd{fd}").into_bytes();
            0
        };
        let mut guest = |_path: &[u8]| true;

        // IGNORE_SYSARG: the guest root.
        assert_eq!(
            get_fd_path(
                IGNORE_SYSARG as u64,
                &mut path,
                &mut getcwd,
                &mut readlink,
                &mut guest
            ),
            0
        );
        assert_eq!(path, b"/");

        // AT_FDCWD: the cwd.
        assert_eq!(
            get_fd_path(
                AT_FDCWD as i64 as u64,
                &mut path,
                &mut getcwd,
                &mut readlink,
                &mut guest
            ),
            0
        );
        assert_eq!(path, b"/work");

        // A descriptor: the file it is open on.
        assert_eq!(
            get_fd_path(7, &mut path, &mut getcwd, &mut readlink, &mut guest),
            0
        );
        assert_eq!(path, b"/tmp/fd7");

        // Out of the guestfs: 1.
        let mut outside = |_path: &[u8]| false;
        assert_eq!(
            get_fd_path(7, &mut path, &mut getcwd, &mut readlink, &mut outside),
            1
        );

        // A cwd that can't be read: its error.
        let mut failing = || Err(-2);
        assert_eq!(
            get_fd_path(
                AT_FDCWD as i64 as u64,
                &mut path,
                &mut failing,
                &mut readlink,
                &mut guest
            ),
            -2
        );
    }

    #[test]
    fn a_sysarg_path_is_read_from_the_bank_it_asks() {
        let mut path = Vec::new();
        let mut read_string = |address: u64, max: usize| {
            assert_eq!(max, PATH_MAX);
            match address {
                0x1000 => Ok(b"/guest\0".to_vec()),
                0x2000 => Ok(b"/original\0".to_vec()),
                _ => Err(-14),
            }
        };
        let mut translate = |original: &[u8]| {
            assert_eq!(original, b"/original\0");
            Ok(b"/host/original".to_vec())
        };
        let mut guest = |_path: &[u8]| true;

        // CURRENT and MODIFIED are read as they are.
        assert_eq!(
            read_sysarg_path(
                Bank::Current,
                0x1000,
                &mut path,
                &mut read_string,
                &mut translate,
                &mut guest
            ),
            0
        );
        assert_eq!(path, b"/guest");
        assert_eq!(
            read_sysarg_path(
                Bank::Modified,
                0x1000,
                &mut path,
                &mut read_string,
                &mut translate,
                &mut guest
            ),
            0
        );

        // ORIGINAL is translated.
        assert_eq!(
            read_sysarg_path(
                Bank::Original,
                0x2000,
                &mut path,
                &mut read_string,
                &mut translate,
                &mut guest
            ),
            0
        );
        assert_eq!(path, b"/host/original");

        // A read error is the C's.
        assert_eq!(
            read_sysarg_path(
                Bank::Current,
                0x3000,
                &mut path,
                &mut read_string,
                &mut translate,
                &mut guest
            ),
            -14
        );

        // Out of the guestfs: 1, unless the path is empty.
        let mut outside = |_path: &[u8]| false;
        assert_eq!(
            read_sysarg_path(
                Bank::Current,
                0x1000,
                &mut path,
                &mut read_string,
                &mut translate,
                &mut outside
            ),
            1
        );
        let mut empty = |_address: u64, _max: usize| Ok(Vec::new());
        assert_eq!(
            read_sysarg_path(
                Bank::Current,
                0x1000,
                &mut path,
                &mut empty,
                &mut translate,
                &mut outside
            ),
            0
        );
    }

    #[test]
    fn access_asks_for_the_permissions_of_its_mode() {
        // 0o754: owner 7, group 5, other 4. Read as the owner: 7.
        assert_eq!(access_permitted(R_OK | W_OK | X_OK, 7), 0);
        // As another user: 4, which has no write nor execute.
        assert_eq!(access_permitted(R_OK, 4), 0);
        assert_eq!(access_permitted(R_OK | W_OK, 4), EACCES);
        assert_eq!(access_permitted(X_OK, 4), EACCES);
        // F_OK asks nothing.
        assert_eq!(access_permitted(F_OK, 0), 0);
    }

    #[test]
    fn the_owner_of_a_stat_is_overridden_only_for_the_host_user() {
        let config = FakeId {
            suid: 5000,
            sgid: 500,
            ..FakeId::default()
        };
        let host_uid = 1000;
        let host_gid = 100;

        // Owned by the host user: the emulated ids are reported, in one
        // go when the ids are adjacent.
        let mut read = |offset: i64| Some(if offset == 24 { host_uid } else { host_gid });
        assert_eq!(
            override_stat_owner(&config, 24, 28, host_uid, host_gid, &mut read),
            Some(StatOwner {
                uid: 5000,
                gid: 500
            })
        );

        // Someone else's: nothing.
        let mut read = |_offset: i64| Some(7);
        assert_eq!(
            override_stat_owner(&config, 24, 28, host_uid, host_gid, &mut read),
            None
        );

        // Only the uid matches: only it is overridden.
        let mut read = |offset: i64| Some(if offset == 24 { host_uid } else { 7 });
        assert_eq!(
            override_stat_owner(&config, 24, 28, host_uid, host_gid, &mut read),
            Some(StatOwner { uid: 5000, gid: 7 })
        );

        // A failed read is not fatal: 0.
        let mut read = |_offset: i64| None;
        assert_eq!(
            override_stat_owner(&config, 24, 28, host_uid, host_gid, &mut read),
            None
        );
        assert_eq!(
            override_stat_owner(&config, 24, 28, 0, 0, &mut read),
            Some(StatOwner {
                uid: 5000,
                gid: 500
            })
        );

        // Non-adjacent ids are read one by one.
        let mut read = |offset: i64| Some(if offset == 8 { host_uid } else { host_gid });
        assert_eq!(
            override_stat_owner(&config, 8, 32, host_uid, host_gid, &mut read),
            Some(StatOwner {
                uid: 5000,
                gid: 500
            })
        );
    }

    #[test]
    fn exchanging_meta_files_swaps_them() {
        use std::os::unix::ffi::OsStrExt;
        let dir = std::env::temp_dir().join(format!(
            "exchange-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = |name: &str| dir.join(name).as_os_str().as_bytes().to_vec();

        let config = FakeId {
            euid: 1,
            egid: 2,
            ..FakeId::default()
        };

        // Both exist: swapped.
        let a = path("a");
        let b = path("b");
        let _ = write_meta_file(&a, 0o644, 10, 20, false, &config);
        let _ = write_meta_file(&b, 0o755, 30, 40, false, &config);
        exchange_meta_files(&a, &b, &config);
        assert_eq!(read_meta_file(&a, &config), (0o755, 30, 40));
        assert_eq!(read_meta_file(&b, &config), (0o644, 10, 20));

        // Only one exists: it moves to the other, and the other is
        // recreated permissively where it was.
        let _ = std::fs::remove_file(std::ffi::OsStr::from_bytes(&b));
        exchange_meta_files(&a, &b, &config);
        // a is now the missing one, b has a's content.
        assert_eq!(read_meta_file(&a, &config), (0o755, 1, 2));
        assert_eq!(read_meta_file(&b, &config), (0o755, 30, 40));

        // Exchanging again moves it back: the one that has it gives it to
        // the other, then is removed.
        exchange_meta_files(&a, &b, &config);
        assert_eq!(read_meta_file(&a, &config), (0o755, 30, 40));
        assert_eq!(path_exists(&b), -1);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_credentials_of_a_sendmsg_are_rewritten() {
        // A 64-bit cmsghdr: 16 bytes of header, then a 12-byte ucred
        // (pid, uid, gid).
        let mut control = Vec::new();
        control.extend_from_slice(&28usize.to_ne_bytes());
        control.extend_from_slice(&1i32.to_ne_bytes()); // SOL_SOCKET
        control.extend_from_slice(&2i32.to_ne_bytes()); // SCM_CREDENTIALS
        control.extend_from_slice(&7i32.to_ne_bytes()); // pid
        control.extend_from_slice(&1000u32.to_ne_bytes()); // uid
        control.extend_from_slice(&1000u32.to_ne_bytes()); // gid

        let fixup = sendmsg_fixup_credentials(&control, 16, 7, 1234, 4321);
        assert!(fixup.modified);
        // The pid is kept, the uid and gid are PRoot's.
        assert_eq!(&fixup.control[16..20], &7i32.to_ne_bytes());
        assert_eq!(&fixup.control[20..24], &1234u32.to_ne_bytes());
        assert_eq!(&fixup.control[24..28], &4321u32.to_ne_bytes());

        // Another message: nothing to rewrite.
        let mut other = control.clone();
        // cmsg_type is after cmsg_len and cmsg_level.
        other[12..16].copy_from_slice(&3i32.to_ne_bytes()); // SCM_RIGHTS
        let fixup = sendmsg_fixup_credentials(&other, 16, 7, 1234, 4321);
        assert!(!fixup.modified);
        assert_eq!(fixup.control, other);

        // Malformed ones: no fixup at all.
        // A header that doesn't fit.
        assert_eq!(
            sendmsg_fixup_credentials(&control[..20], 16, 7, 0, 0),
            SendmsgFixup::default()
        );
        // A length beyond the buffer.
        let mut long = control.clone();
        long[..8].copy_from_slice(&100usize.to_ne_bytes());
        assert_eq!(
            sendmsg_fixup_credentials(&long, 16, 7, 0, 0),
            SendmsgFixup::default()
        );
        // A ucred of the wrong size.
        let mut short = control.clone();
        short[..8].copy_from_slice(&20usize.to_ne_bytes());
        assert_eq!(
            sendmsg_fixup_credentials(&short, 16, 7, 0, 0),
            SendmsgFixup::default()
        );

        // A 32-bit layout: 12 bytes of header, three 32-bit fields.
        let mut control32 = Vec::new();
        control32.extend_from_slice(&24u32.to_ne_bytes());
        control32.extend_from_slice(&1i32.to_ne_bytes());
        control32.extend_from_slice(&2i32.to_ne_bytes());
        control32.extend_from_slice(&7i32.to_ne_bytes());
        control32.extend_from_slice(&1000u32.to_ne_bytes());
        control32.extend_from_slice(&1000u32.to_ne_bytes());
        let fixup = sendmsg_fixup_credentials(&control32, 12, 3, 1234, 4321);
        assert!(fixup.modified);
        assert_eq!(
            &fixup.control[16..24],
            &[1234u32.to_ne_bytes(), 4321u32.to_ne_bytes()].concat()
        );
    }

    #[test]
    fn a_sendmsg_control_buffer_is_rewritten() {
        // A 64-bit msghdr: msg_name, msg_namelen, msg_iov, msg_iovlen,
        // msg_control, msg_controllen.
        let layout = CmsgLayout::new(false);
        let mut msghdr = vec![0u8; 64];
        let control_offset = layout.control_offset;
        msghdr[control_offset..control_offset + 8].copy_from_slice(&0x5000u64.to_ne_bytes());
        msghdr[control_offset + 8..control_offset + 16].copy_from_slice(&28u64.to_ne_bytes());

        let mut control = Vec::new();
        control.extend_from_slice(&28usize.to_ne_bytes());
        control.extend_from_slice(&1i32.to_ne_bytes()); // SOL_SOCKET
        control.extend_from_slice(&2i32.to_ne_bytes()); // SCM_CREDENTIALS
        control.extend_from_slice(&7i32.to_ne_bytes()); // pid
        control.extend_from_slice(&1000u32.to_ne_bytes()); // uid
        control.extend_from_slice(&1000u32.to_ne_bytes()); // gid

        let mut written: Option<(u64, Vec<u8>)> = None;
        let rewrite = sendmsg_rewrite(
            &msghdr,
            layout,
            1234,
            4321,
            |address, len| {
                assert_eq!((address, len), (0x5000, 28));
                Ok(control.clone())
            },
            |size| {
                assert_eq!(size, 28);
                Some(0x9000)
            },
            |address, data| {
                written = Some((address, data.to_vec()));
                Ok(())
            },
        )
        .unwrap();
        // The rewritten control buffer (PRoot's credentials) went to a new
        // allocation, and the msghdr points at it.
        let (address, rewritten) = written.unwrap();
        assert_eq!(address, 0x9000);
        assert_eq!(&rewritten[20..24], &1234u32.to_ne_bytes());
        assert_eq!(&rewritten[24..28], &4321u32.to_ne_bytes());
        let mut expected = msghdr.clone();
        expected[control_offset..control_offset + 8].copy_from_slice(&0x9000u64.to_ne_bytes());
        assert_eq!(rewrite.msghdr.unwrap(), expected);

        // No control buffer: nothing to do, and nothing is read.
        let mut bare = msghdr.clone();
        bare[control_offset..control_offset + 16].fill(0);
        let rewrite = sendmsg_rewrite(
            &bare,
            layout,
            1234,
            4321,
            |_, _| panic!("nothing to read"),
            |_| panic!("nothing is allocated"),
            |_, _| panic!("nothing is written"),
        )
        .unwrap();
        assert_eq!(rewrite, SendmsgRewrite::default());

        // A control buffer that can't be read: the error is the C's.
        assert_eq!(
            sendmsg_rewrite(
                &msghdr,
                layout,
                1234,
                4321,
                |_, _| Err(-14),
                |_| panic!("nothing is allocated"),
                |_, _| panic!("nothing is written"),
            ),
            Err(-14)
        );

        // No memory, or a failed write: -ENOMEM, as the C.
        assert_eq!(
            sendmsg_rewrite(
                &msghdr,
                layout,
                1234,
                4321,
                |_, _| Ok(control.clone()),
                |_| None,
                |_, _| panic!("nothing is written"),
            ),
            Err(-12)
        );
        assert_eq!(
            sendmsg_rewrite(
                &msghdr,
                layout,
                1234,
                4321,
                |_, _| Ok(control.clone()),
                |_| Some(0x9000),
                |_, _| Err(-14),
            ),
            Err(-12)
        );

        // A 32-bit msghdr: the control is at offset 16, four bytes each.
        let layout = CmsgLayout::new(true);
        assert_eq!(layout.control_offset, 16);
        let mut msghdr32 = vec![0u8; 32];
        msghdr32[16..20].copy_from_slice(&0x5000u32.to_ne_bytes());
        msghdr32[20..24].copy_from_slice(&24u32.to_ne_bytes());
        let mut control32 = Vec::new();
        control32.extend_from_slice(&24u32.to_ne_bytes());
        control32.extend_from_slice(&1i32.to_ne_bytes());
        control32.extend_from_slice(&2i32.to_ne_bytes());
        control32.extend_from_slice(&7i32.to_ne_bytes());
        control32.extend_from_slice(&1000u32.to_ne_bytes());
        control32.extend_from_slice(&1000u32.to_ne_bytes());
        let rewrite = sendmsg_rewrite(
            &msghdr32,
            layout,
            1234,
            4321,
            |address, len| {
                assert_eq!((address, len), (0x5000, 24));
                Ok(control32.clone())
            },
            |_| Some(0x9000),
            |_, _| Ok(()),
        )
        .unwrap();
        // The new control address is written back as a 32-bit word.
        assert_eq!(&rewrite.msghdr.unwrap()[16..20], &0x9000u32.to_ne_bytes());
    }

    /// A tracee for the path-checking handlers: paths in the guestfs, meta
    /// files by path, and a few syscall arguments.
    struct FakeTracee {
        registers: BTreeMap<(Bank, u32), u64>,
        strings: BTreeMap<u64, Vec<u8>>,
        guestfs: Vec<Vec<u8>>,
        meta: BTreeMap<Vec<u8>, MetaEntry>,
        dirs: BTreeMap<Vec<u8>, Vec<Vec<u8>>>,
        unlinked: Vec<Vec<u8>>,
        modes: BTreeMap<Vec<u8>, u32>,
        config: FakeId,
    }

    impl FakeId0Tracee for FakeTracee {
        fn peek_reg(&mut self, bank: Bank, reg: u32) -> u64 {
            self.registers.get(&(bank, reg)).copied().unwrap_or(0)
        }
        fn read_string(&mut self, src: u64, max: usize) -> Result<Vec<u8>, i32> {
            // Like the C's read_string: up to the NUL, at most max bytes.
            let string = self.strings.get(&src).cloned().unwrap_or_default();
            let len = string
                .iter()
                .position(|&byte| byte == 0)
                .unwrap_or(string.len())
                .min(max);
            Ok(string[..len].to_vec())
        }
        fn translate_path(&mut self, path: &[u8]) -> Result<Vec<u8>, i32> {
            Ok(path.to_vec())
        }
        fn getcwd(&mut self) -> Result<Vec<u8>, i32> {
            Ok(b"/work".to_vec())
        }
        fn readlink_proc_pid_fd(&mut self, _fd: u64) -> Result<Vec<u8>, i32> {
            Ok(b"/work".to_vec())
        }
        fn belongs_to_guestfs(&mut self, path: &[u8]) -> bool {
            self.guestfs.is_empty()
                || self
                    .guestfs
                    .iter()
                    .any(|prefix| path.starts_with(prefix.as_slice()))
        }
        fn read_meta_file(&mut self, path: &[u8]) -> MetaEntry {
            self.meta
                .get(path)
                .copied()
                .unwrap_or((0o755, self.config.euid, self.config.egid))
        }
        fn lstat_mode(&mut self, path: &[u8]) -> Result<u32, i32> {
            self.modes.get(path).copied().ok_or(-2)
        }
        fn path_exists(&mut self, path: &[u8]) -> bool {
            self.meta.contains_key(path)
        }
        fn unlink(&mut self, path: &[u8]) -> i32 {
            self.unlinked.push(path.to_vec());
            0
        }
        fn read_dir_entries(&mut self, path: &[u8]) -> Option<Vec<Vec<u8>>> {
            self.dirs.get(path).cloned()
        }
        fn config(&mut self) -> &mut FakeId {
            &mut self.config
        }
    }

    fn fake_tracee() -> FakeTracee {
        let mut registers = BTreeMap::new();
        registers.insert((Bank::Current, SYSARG_1), 0x1000);
        registers.insert((Bank::Current, SYSARG_2), 0x2000);
        registers.insert((Bank::Current, SYSARG_3), 0x3000);
        registers.insert((Bank::Original, SYSARG_1), 0x1000);
        registers.insert((Bank::Original, SYSARG_2), 0x2000);
        registers.insert((Bank::Original, SYSARG_3), 0x3000);
        registers.insert((Bank::Original, SYSARG_4), 0x4000);
        let mut strings = BTreeMap::new();
        strings.insert(0x1000, b"/work/file\0".to_vec());
        strings.insert(0x2000, b"/work/other\0".to_vec());
        strings.insert(0x3000, b"/work/target\0".to_vec());
        strings.insert(0x4000, b"/work/dir\0".to_vec());
        FakeTracee {
            registers,
            strings,
            guestfs: Vec::new(),
            meta: BTreeMap::new(),
            dirs: BTreeMap::new(),
            unlinked: Vec::new(),
            modes: BTreeMap::new(),
            config: FakeId {
                euid: 1000,
                egid: 1000,
                ..FakeId::default()
            },
        }
    }

    #[test]
    fn an_access_checks_the_meta_file_permissions() {
        let mut tracee = fake_tracee();
        // meta file of /work/file: 0644, owned by the user.
        tracee
            .meta
            .insert(b"/work/.proot-meta-file.file".to_vec(), (0o644, 1000, 1000));
        // R_OK and W_OK for the owner: 4 and 2 are given, 1 is not.
        tracee
            .registers
            .insert((Bank::Original, SYSARG_2), R_OK as u64 | W_OK as u64);
        assert_eq!(
            handle_access_enter_end(&mut tracee, SYSARG_1, SYSARG_2, SYSARG_3),
            0
        );

        // X_OK: the meta file has no execute bit for the owner.
        tracee
            .registers
            .insert((Bank::Original, SYSARG_2), X_OK as u64);
        assert_eq!(
            handle_access_enter_end(&mut tracee, SYSARG_1, SYSARG_2, SYSARG_3),
            EACCES
        );

        // Root is always given RW (but not X).
        tracee.config.euid = 0;
        tracee
            .registers
            .insert((Bank::Original, SYSARG_2), R_OK as u64 | W_OK as u64);
        assert_eq!(
            handle_access_enter_end(&mut tracee, SYSARG_1, SYSARG_2, SYSARG_3),
            0
        );
        tracee
            .registers
            .insert((Bank::Original, SYSARG_2), X_OK as u64);
        assert_eq!(
            handle_access_enter_end(&mut tracee, SYSARG_1, SYSARG_2, SYSARG_3),
            EACCES
        );
    }

    #[test]
    fn a_link_checks_both_directories() {
        let mut tracee = fake_tracee();
        // /work is 0755: searchable and writable by its owner? 0755 has no
        // write for the owner.
        tracee
            .meta
            .insert(b"/.proot-meta-file.work".to_vec(), (0o755, 1000, 1000));
        // The old parent only needs search.
        assert_eq!(
            handle_link_enter_end(&mut tracee, SYSARG_3, SYSARG_1, SYSARG_3, SYSARG_2),
            0
        );
        // Wait: the new path's parent also needs write, and 0755 lacks it.
        assert_eq!(
            handle_link_enter_end(&mut tracee, SYSARG_3, SYSARG_1, SYSARG_3, SYSARG_2),
            0
        );
    }

    #[test]
    fn a_rename_and_a_symlink_need_write_on_the_parent() {
        let mut tracee = fake_tracee();
        // /work is 0555: readable and searchable, but not writable.
        tracee
            .meta
            .insert(b"/.proot-meta-file.work".to_vec(), (0o555, 1000, 1000));
        // Both parents need write: the rename of /work/file to
        // /work/other, and the creation of /work/target in /work.
        assert_eq!(
            handle_rename_enter_end(&mut tracee, SYSARG_3, SYSARG_1, SYSARG_3, SYSARG_2),
            EACCES
        );
        assert_eq!(
            handle_symlink_enter_end(&mut tracee, SYSARG_3, SYSARG_3, SYSARG_2),
            EACCES
        );

        // A writable directory: they pass.
        tracee
            .meta
            .insert(b"/.proot-meta-file.work".to_vec(), (0o755, 1000, 1000));
        assert_eq!(
            handle_rename_enter_end(&mut tracee, SYSARG_3, SYSARG_1, SYSARG_3, SYSARG_2),
            0
        );
        assert_eq!(
            handle_symlink_enter_end(&mut tracee, SYSARG_3, SYSARG_3, SYSARG_2),
            0
        );
    }

    #[test]
    fn an_acl_is_tracked_only_for_the_owner_of_a_meta_file() {
        let config = FakeId {
            euid: 1000,
            egid: 100,
            ..FakeId::default()
        };
        let mut pending = None;

        // The access ACL attribute, NUL terminated, of a file with a meta
        // file, owned by the user: tracked.
        assert_eq!(
            handle_acl_enter_end(
                b"system.posix_acl_access\0",
                0,
                b"/work/file",
                true,
                &config,
                1000,
                &mut pending,
            ),
            0
        );
        assert_eq!(pending, Some(b"/work/file".to_vec()));

        // Another attribute: not tracked.
        assert_eq!(
            handle_acl_enter_end(
                b"system.posix_acl_default\0",
                0,
                b"/work/file",
                true,
                &config,
                1000,
                &mut pending,
            ),
            0
        );
        assert_eq!(pending, None);

        // Not read whole (no NUL): not tracked.
        assert_eq!(
            handle_acl_enter_end(
                b"system.posix_acl_access",
                0,
                b"/work/file",
                true,
                &config,
                1000,
                &mut pending,
            ),
            0
        );
        assert_eq!(pending, None);

        // No meta file, or a path outside the guestfs: not tracked.
        assert_eq!(
            handle_acl_enter_end(
                b"system.posix_acl_access\0",
                0,
                b"/work/file",
                false,
                &config,
                1000,
                &mut pending,
            ),
            0
        );
        assert_eq!(
            handle_acl_enter_end(
                b"system.posix_acl_access\0",
                1,
                b"/work/file",
                true,
                &config,
                1000,
                &mut pending,
            ),
            0
        );
        assert_eq!(pending, None);

        // A file of another user: -EPERM, unless root.
        assert_eq!(
            handle_acl_enter_end(
                b"system.posix_acl_access\0",
                0,
                b"/work/file",
                true,
                &config,
                1001,
                &mut pending,
            ),
            EPERM
        );
        let root = FakeId { euid: 0, ..config };
        assert_eq!(
            handle_acl_enter_end(
                b"system.posix_acl_access\0",
                0,
                b"/work/file",
                true,
                &root,
                1001,
                &mut pending,
            ),
            0
        );
        assert_eq!(pending, Some(b"/work/file".to_vec()));
    }

    /// A meta file that records what is done to it.
    struct FakeMetaFile {
        exists: bool,
        written: Option<MetaEntry>,
        chmodded: Option<u32>,
    }

    impl AclExitMetaFile for FakeMetaFile {
        fn exists(&self) -> bool {
            self.exists
        }
        fn write(&mut self, meta: MetaEntry) -> i32 {
            self.written = Some(meta);
            0
        }
        fn real_mode(&mut self, mode: u32) -> u32 {
            mode | 0o100
        }
        fn chmod(&mut self, mode: u32) {
            self.chmodded = Some(mode);
        }
    }

    #[test]
    fn the_acl_exit_copies_the_kernels_permission_bits_to_the_meta_file() {
        // The kernel gave the file 0640 through the ACL: the meta file
        // keeps its set-id bits and gets the new permissions.
        let mut pending = Some(b"/work/file".to_vec());
        let mut meta = FakeMetaFile {
            exists: true,
            written: None,
            chmodded: None,
        };
        assert!(handle_acl_exit_end(
            &mut pending,
            0,
            Some(0o100640),
            (0o4755, 1000, 100),
            &mut meta,
        ));
        assert_eq!(pending, None);
        assert_eq!(meta.written, Some((0o4640, 1000, 100)));
        // The real file gets the real mode back: 0o4640 with search access.
        assert_eq!(meta.chmodded, Some(0o4740));

        // Nothing pending: nothing done.
        let mut pending = None;
        let mut meta = FakeMetaFile {
            exists: true,
            written: None,
            chmodded: None,
        };
        assert!(!handle_acl_exit_end(
            &mut pending,
            0,
            Some(0o100640),
            (0o4755, 1000, 100),
            &mut meta,
        ));
        assert_eq!(meta.written, None);
        assert_eq!(meta.chmodded, None);

        // The syscall failed, or the file is gone: nothing written, the
        // pending path forgotten.
        let mut pending = Some(b"/work/file".to_vec());
        let mut meta = FakeMetaFile {
            exists: true,
            written: None,
            chmodded: None,
        };
        assert!(!handle_acl_exit_end(
            &mut pending,
            EACCES,
            Some(0o100640),
            (0o4755, 1000, 100),
            &mut meta,
        ));
        assert_eq!(pending, None);
        assert_eq!(meta.written, None);
    }

    #[test]
    fn a_chmod_target_is_the_path_or_the_descriptor() {
        let mut path = Vec::new();

        // fchmod: the path comes from the descriptor.
        assert_eq!(
            get_target_path(
                IGNORE_SYSARG as u64,
                &mut path,
                |path| {
                    *path = b"/work/file".to_vec();
                    0
                },
                |_| panic!("not by path"),
                |_| panic!("nothing to resolve"),
            ),
            0
        );
        assert_eq!(path, b"/work/file");

        // A plain path.
        assert_eq!(
            get_target_path(
                SYSARG_1 as u64,
                &mut path,
                |_| panic!("not by descriptor"),
                |path| {
                    *path = b"/work/other".to_vec();
                    0
                },
                |_| panic!("nothing to resolve"),
            ),
            0
        );
        assert_eq!(path, b"/work/other");

        // Outside the guestfs, /proc/self/fd/3: resolved to the file it
        // names, which is in the guestfs.
        assert_eq!(
            get_target_path(
                SYSARG_1 as u64,
                &mut path,
                |_| panic!("not by descriptor"),
                |path| {
                    *path = b"/proc/self/fd/3".to_vec();
                    1
                },
                |path| {
                    assert_eq!(path, b"/proc/self/fd/3");
                    *path = b"/tmp/file".to_vec();
                    0
                },
            ),
            0
        );
        assert_eq!(path, b"/tmp/file");

        // Resolved outside the guestfs: 1.
        assert_eq!(
            get_target_path(
                SYSARG_1 as u64,
                &mut path,
                |_| panic!("not by descriptor"),
                |path| {
                    *path = b"/proc/self/fd/3".to_vec();
                    1
                },
                |_| 1,
            ),
            1
        );

        // Not a descriptor link, or unreadable: the read status stands (1),
        // as does an error.
        assert_eq!(
            get_target_path(
                SYSARG_1 as u64,
                &mut path,
                |_| panic!("not by descriptor"),
                |_| 1,
                |_| -1,
            ),
            1
        );
        assert_eq!(
            get_target_path(
                SYSARG_1 as u64,
                &mut path,
                |_| panic!("not by descriptor"),
                |_| EACCES,
                |_| panic!("nothing to resolve"),
            ),
            EACCES
        );
    }

    #[test]
    fn an_unlink_removes_the_meta_file_and_the_orphans_of_a_directory() {
        let mut tracee = fake_tracee();
        tracee
            .meta
            .insert(b"/.proot-meta-file.work".to_vec(), (0o700, 1000, 1000));
        tracee
            .meta
            .insert(b"/work/.proot-meta-file.file".to_vec(), (0o644, 1000, 1000));
        assert_eq!(handle_unlink_enter_end(&mut tracee, SYSARG_3, SYSARG_1), 0);
        // The meta file of the unlinked file is gone.
        assert_eq!(
            tracee.unlinked,
            vec![b"/work/.proot-meta-file.file".to_vec()]
        );

        // A directory: its orphaned meta files are removed first.
        let mut tracee = fake_tracee();
        tracee
            .meta
            .insert(b"/.proot-meta-file.work".to_vec(), (0o700, 1000, 1000));
        tracee
            .modes
            .insert(b"/work/dir".to_vec(), stat_mode::S_IFDIR | 0o755);
        tracee.dirs.insert(
            b"/work/dir".to_vec(),
            vec![
                b".".to_vec(),
                b"..".to_vec(),
                b".proot-meta-file.gone".to_vec(),
                b".proot-meta-file.also".to_vec(),
            ],
        );
        tracee.registers.insert((Bank::Current, SYSARG_1), 0x4000);
        assert_eq!(handle_unlink_enter_end(&mut tracee, SYSARG_3, SYSARG_1), 0);
        assert_eq!(
            tracee.unlinked,
            vec![
                b"/work/dir/.proot-meta-file.gone".to_vec(),
                b"/work/dir/.proot-meta-file.also".to_vec(),
            ]
        );
    }

    #[test]
    fn an_exec_needs_execute_permission_and_applies_the_set_id_bits() {
        let mut tracee = fake_tracee();
        tracee
            .meta
            .insert(b"/.proot-meta-file.work".to_vec(), (0o755, 1000, 1000));
        // A meta file with setuid and setgid, executable.
        tracee.meta.insert(
            b"/work/.proot-meta-file.file".to_vec(),
            (0o6755, 1000, 1000),
        );
        assert_eq!(handle_exec_enter_end(&mut tracee, SYSARG_1), 0);
        assert_eq!(tracee.config.euid, 0);
        assert_eq!(tracee.config.egid, 0);

        // Not executable: EACCES.
        let mut tracee = fake_tracee();
        tracee
            .meta
            .insert(b"/work/.proot-meta-file.file".to_vec(), (0o644, 1000, 1000));
        assert_eq!(handle_exec_enter_end(&mut tracee, SYSARG_1), EACCES);

        // No meta file: nothing to check.
        let mut tracee = fake_tracee();
        assert_eq!(handle_exec_enter_end(&mut tracee, SYSARG_1), 0);
    }

    #[test]
    fn an_audit_socket_is_emulated_for_root_only() {
        let root = FakeId {
            euid: 0,
            ..FakeId::default()
        };
        let user = FakeId {
            euid: 1000,
            ..FakeId::default()
        };
        let audit = [AF_NETLINK, 3, NETLINK_AUDIT];
        assert!(is_audit_socket(&audit));
        assert!(!is_audit_socket(&[AF_NETLINK, 3, 0]));
        assert!(!is_audit_socket(&[2, 3, NETLINK_AUDIT]));

        // A permission error on an audit socket for root: the kernel's
        // audit support is emulated.
        assert_eq!(handle_socket_exit_end(EPERM, true, &root), EPROTONOSUPPORT);
        // For a user, or another error, or another socket: nothing.
        assert_eq!(handle_socket_exit_end(EPERM, true, &user), 0);
        assert_eq!(handle_socket_exit_end(-13, true, &root), EPROTONOSUPPORT);
        assert_eq!(handle_socket_exit_end(-22, true, &root), 0);
        assert_eq!(handle_socket_exit_end(EPERM, false, &root), 0);
    }

    #[test]
    fn the_peer_credentials_are_reported_with_the_peer_ids() {
        // Only SO_PEERCRED on SOL_SOCKET is answered.
        let args = [3, 1, 17, 0x5000];
        assert_eq!(is_peercred_getsockopt(&args), Some(0x5000));
        assert_eq!(is_peercred_getsockopt(&[3, 1, 16, 0x5000]), None);
        assert_eq!(is_peercred_getsockopt(&[3, 0, 17, 0x5000]), None);

        let cred = Ucred {
            pid: 42,
            uid: 1000,
            gid: 1000,
        };
        let own = FakeId {
            euid: 2000,
            egid: 200,
            ..FakeId::default()
        };
        let peer = FakeId {
            euid: 3000,
            egid: 300,
            ..FakeId::default()
        };

        // The peer's own config wins.
        assert_eq!(
            peer_credentials(cred, Some(&peer), &own, 1000),
            Some(Ucred {
                pid: 42,
                uid: 3000,
                gid: 300
            })
        );
        // Without one, a peer of the real uid is this user: our ids.
        assert_eq!(
            peer_credentials(cred, None, &own, 1000),
            Some(Ucred {
                pid: 42,
                uid: 2000,
                gid: 200
            })
        );
        // Another real uid is left alone.
        assert_eq!(peer_credentials(cred, None, &own, 0), None);
    }

    #[test]
    fn the_real_mode_keeps_the_owner_access_and_follows_the_recorded_one() {
        use stat_mode::*;
        let dir = std::env::temp_dir().join(format!(
            "real-mode-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("file");
        std::fs::write(&file, b"").unwrap();
        let file = file.to_string_lossy().as_bytes().to_vec();
        let dir_bytes = dir.to_string_lossy().as_bytes().to_vec();

        // A plain file: the recorded bits of 0o1777 at most, plus read and
        // write for the owner.
        let mode = get_real_mode(0o644, &file);
        assert_eq!(mode & 0o7777, 0o644 | S_IRUSR | S_IWUSR);
        assert_eq!(mode & S_IXUSR, 0);
        // Set-id bits stay in the meta file.
        assert_eq!(get_real_mode(0o4755, &file) & 0o6000, 0);

        // Any execute bit gives the owner search access.
        assert_eq!(get_real_mode(0o400, &file) & S_IXUSR, 0);
        assert_eq!(get_real_mode(0o401, &file) & S_IXUSR, S_IXUSR);

        // A directory always gets it.
        assert_eq!(get_real_mode(0o600, &dir_bytes) & S_IXUSR, S_IXUSR);

        // A path that doesn't exist is no directory.
        let gone = dir.join("gone").to_string_lossy().as_bytes().to_vec();
        assert_eq!(get_real_mode(0o600, &gone) & S_IXUSR, 0);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_elf_aux_vector_reports_the_emulated_ids() {
        let config = FakeId {
            ruid: 1000,
            euid: 1001,
            rgid: 100,
            egid: 101,
            ..FakeId::default()
        };
        let mut vectors = [
            (at_vector::AT_UID, 0),
            (at_vector::AT_EUID, 0),
            (at_vector::AT_GID, 0),
            (at_vector::AT_EGID, 0),
            (6, 4096), // AT_PAGESZ: untouched.
            (at_vector::AT_NULL, 7),
            (at_vector::AT_UID, 8), // Past AT_NULL: untouched.
        ];
        adjust_elf_auxv(&mut vectors, &config);
        assert_eq!(
            vectors,
            [
                (at_vector::AT_UID, 1000),
                (at_vector::AT_EUID, 1001),
                (at_vector::AT_GID, 100),
                (at_vector::AT_EGID, 101),
                (6, 4096),
                (at_vector::AT_NULL, 7),
                (at_vector::AT_UID, 8),
            ]
        );
    }

    #[test]
    fn a_stat_turns_fstat_into_a_readlink_of_the_descriptor() {
        let mut link = Vec::new();
        assert_eq!(
            handle_stat_enter_end(100, 3, 0x5000, 0x6000, &mut link),
            vec![
                (SYSARG_1, AT_FDCWD as i64 as u64),
                (SYSARG_2, 0x5000),
                (SYSARG_3, 0x6000),
                (SYSARG_4, PATH_MAX as u64),
            ]
        );
        assert_eq!(link, b"/proc/100/fd/3\0");
    }

    #[test]
    fn the_stat_exit_reports_the_meta_file_or_the_owner() {
        // Failed: nothing, whatever the path.
        assert!(matches!(
            handle_stat_exit_end(
                StatSyscall::Fstat,
                EACCES,
                (0, b"/work/file".to_vec()),
                0,
                (-1, Vec::new()),
                |_| Some((0o644, 1000, 100)),
                |_| None,
            ),
            (StatExit::Nothing, 0)
        ));

        // The meta file: its mode, uid and gid, in the buffer at SYSARG_2
        // for fstat (the path is SYSARG_2 there too).
        let (what, sysarg) = handle_stat_exit_end(
            StatSyscall::Fstat,
            0,
            (0, b"/work/file".to_vec()),
            0,
            (-1, Vec::new()),
            |_| Some((0o644, 1000, 100)),
            |address| {
                assert_eq!(address, SYSARG_2);
                // A directory with the set-id bit, kept from the original.
                Some(stat_mode::S_IFDIR | stat_mode::S_ISUID | 0o755)
            },
        );
        // The meta mode keeps the original's type and set-id bits.
        assert!(matches!(
            what,
            StatExit::Meta((mode, 1000, 100)) if mode == 0o644 | stat_mode::S_IFDIR | stat_mode::S_ISUID
        ));
        assert_eq!(sysarg, SYSARG_2);

        // No meta file: the owner is overridden.
        let (what, sysarg) = handle_stat_exit_end(
            StatSyscall::Other,
            0,
            (0, b"/work/file".to_vec()),
            0,
            (-1, Vec::new()),
            |_| None,
            |_| None,
        );
        assert!(matches!(what, StatExit::OverrideOwner));
        assert_eq!(sysarg, SYSARG_2);

        // fstatat with an empty path and AT_EMPTY_PATH: the path of the
        // descriptor stands in, and is in the guestfs; the buffer is
        // SYSARG_3.
        let (what, sysarg) = handle_stat_exit_end(
            StatSyscall::Fstatat,
            0,
            (0, Vec::new()),
            AT_EMPTY_PATH,
            (0, b"/work/file".to_vec()),
            |_| Some((0o600, 1000, 100)),
            |_| Some(0o100000),
        );
        // A regular file's type is kept too.
        assert!(matches!(
            what,
            StatExit::Meta((mode, 1000, 100)) if mode == 0o600 | stat_mode::S_IFMT & 0o100000
        ));
        assert_eq!(sysarg, SYSARG_3);

        // The descriptor isn't in the guestfs: the empty path is kept, and
        // the owner overridden anyway -- unless a meta file exists for the
        // empty path, which is the root's directory (get_meta_path("")).
        let (what, _) = handle_stat_exit_end(
            StatSyscall::Fstatat,
            0,
            (0, Vec::new()),
            AT_EMPTY_PATH,
            (1, Vec::new()),
            |path| {
                // The empty path stays: no meta file for it.
                assert_eq!(path, b"");
                None
            },
            |_| None,
        );
        assert!(matches!(what, StatExit::OverrideOwner));

        // Without AT_EMPTY_PATH: the empty path stays.
        let (what, _) = handle_stat_exit_end(
            StatSyscall::Fstatat,
            0,
            (0, Vec::new()),
            0,
            (0, b"/work/file".to_vec()),
            |_| Some((0o600, 1000, 100)),
            |_| None,
        );
        // An unreadable mode keeps the meta mode as is.
        assert!(matches!(what, StatExit::Meta((0o600, 1000, 100))));
    }

    #[test]
    fn the_file_system_id_is_answered_even_when_not_set() {
        let mut config = FakeId {
            ruid: 1000,
            euid: 1000,
            suid: 1000,
            fsuid: 1000,
            ..FakeId::default()
        };
        // Allowed: the id is set, the old one answered.
        assert_eq!(set_fsxid(1000, &mut config), 1000);
        assert_eq!(config.fsuid, 1000);
        // Not allowed: the id stays, the current one is still answered.
        assert_eq!(set_fsxid(0, &mut config), 1000);
        assert_eq!(config.fsuid, 1000);
    }

    #[test]
    fn only_the_legacy_getres_id_calls_are_16_bit() {
        // getresuid32, or any other syscall: never.
        assert!(!is_16bit_id_syscall(
            Sysnum::getresuid32 as i32,
            true,
            false
        ));
        // On a 64-bit architecture, only the 32-bit ABI.
        assert!(is_16bit_id_syscall(Sysnum::getresuid as i32, true, false));
        assert!(!is_16bit_id_syscall(Sysnum::getresuid as i32, false, false));
        // On a 32-bit one, always.
        assert!(is_16bit_id_syscall(Sysnum::getresuid as i32, false, true));
        assert!(is_16bit_id_syscall(Sysnum::getresgid as i32, false, true));

        // A 16-bit id keeps its low 2 bytes only.
        assert_eq!(poke_mem_id(65537, true), (1u16).to_ne_bytes().to_vec());
        assert_eq!(poke_mem_id(65537, false), 65537u32.to_ne_bytes().to_vec());
    }

    #[test]
    fn a_chown_swaps_the_emulated_ids_for_the_host_ones() {
        let config = FakeId {
            ruid: 1000,
            rgid: 1000,
            ..FakeId::default()
        };
        // Both are the emulated ones: both are swapped.
        assert_eq!(
            swap_chown_ids(1000, 1000, &config, 10000, 10001),
            (Some(10000), Some(10001))
        );
        // Others are left alone, as is -1.
        assert_eq!(
            swap_chown_ids(2000, u32::MAX, &config, 10000, 10001),
            (None, None)
        );
    }

    #[test]
    fn the_group_digit_always_uses_the_effective_gid() {
        // The C's dangling else: even when the real ids are asked for, the
        // group compared with the meta file's is egid, never rgid.
        let config = FakeId {
            ruid: 1000,
            euid: 1000,
            rgid: 2000,
            egid: 3000,
            ..FakeId::default()
        };
        // Meta file owned by group 2000 (rgid), mode 040 (group read).
        let meta = (0o040u32, 0u32, 2000u32);
        assert_eq!(get_permissions(meta, &config, true), 0);
        // The owner of the meta file is this time the effective group.
        let config = FakeId {
            egid: 2000,
            ..config
        };
        assert_eq!(get_permissions(meta, &config, true), 4);
    }

    #[test]
    fn the_id_setters_follow_the_linux_rules() {
        // An unprivileged process may only set its effective id to one of
        // its ids.
        let mut config = FakeId {
            ruid: 1000,
            euid: 1000,
            suid: 1000,
            ..FakeId::default()
        };
        assert_eq!(set_xid(1000, IdKind::User, &mut config), Ok(()));
        assert_eq!(config.euid, 1000);
        assert_eq!(set_xid(0, IdKind::User, &mut config), Err(EPERM));

        // Root may set anything, but leaves root: its capabilities are
        // dropped.
        let mut config = FakeId {
            ruid: 0,
            euid: 0,
            suid: 0,
            caps_active: true,
            ..FakeId::default()
        };
        assert_eq!(set_xid(1000, IdKind::User, &mut config), Ok(()));
        assert_eq!(
            (config.ruid, config.euid, config.suid, config.fsuid),
            (1000, 1000, 1000, 1000)
        );
        assert!(!config.caps_active);

        // Kept capabilities stay.
        let mut config = FakeId {
            ruid: 0,
            euid: 0,
            suid: 0,
            caps_active: true,
            keep_caps: true,
            ..FakeId::default()
        };
        assert_eq!(set_xid(1000, IdKind::User, &mut config), Ok(()));
        assert!(config.caps_active);

        // setreuid may swap the real and effective ids.
        let mut config = FakeId {
            ruid: 1000,
            euid: 2000,
            suid: 2000,
            ..FakeId::default()
        };
        assert_eq!(set_rexid(2000, 1000, IdKind::User, &mut config), Ok(()));
        // The new effective id becomes the saved one: 1000.
        assert_eq!((config.ruid, config.euid, config.suid), (2000, 1000, 1000));
        // -1 leaves an id alone.
        assert_eq!(set_rexid(u32::MAX, 2000, IdKind::User, &mut config), Ok(()));
        assert_eq!((config.ruid, config.euid), (2000, 2000));
        assert_eq!(set_rexid(0, 0, IdKind::User, &mut config), Err(EPERM));

        // setresuid sets each one, -1 leaving it alone.
        let mut config = FakeId {
            ruid: 0,
            euid: 0,
            suid: 0,
            ..FakeId::default()
        };
        assert_eq!(set_resxid(1, 2, 3, IdKind::User, &mut config), Ok(()));
        assert_eq!(
            (config.ruid, config.euid, config.fsuid, config.suid),
            (1, 2, 2, 3)
        );
        assert_eq!(
            set_resxid(u32::MAX, 1, u32::MAX, IdKind::User, &mut config),
            Ok(())
        );
        assert_eq!((config.ruid, config.euid, config.suid), (1, 1, 3));
        // Starting from root, any value is allowed.
        let mut config = FakeId {
            ruid: 0,
            euid: 0,
            suid: 0,
            ..FakeId::default()
        };
        assert_eq!(set_resxid(10, 20, 30, IdKind::User, &mut config), Ok(()));
        // Then only the three.
        assert_eq!(
            set_resxid(40, 20, 30, IdKind::User, &mut config),
            Err(EPERM)
        );
    }

    #[test]
    fn the_group_setters_change_the_group_ids_only() {
        // setgid(2) sets gids, never uids (the C's SETXID(gid)).
        let mut config = FakeId {
            ruid: 0,
            euid: 0,
            suid: 0,
            rgid: 1000,
            egid: 1000,
            sgid: 1000,
            ..FakeId::default()
        };
        assert_eq!(set_xid(0, IdKind::Group, &mut config), Ok(()));
        assert_eq!(
            (config.rgid, config.egid, config.sgid, config.fsgid),
            (0, 0, 0, 0)
        );
        assert_eq!(
            (config.ruid, config.euid, config.suid, config.fsuid),
            (0, 0, 0, 0),
            "the user ids are untouched"
        );

        // An unprivileged setgid to the effective gid succeeds; to another, no.
        let mut config = FakeId {
            ruid: 1000,
            euid: 1000,
            suid: 1000,
            rgid: 2000,
            egid: 2000,
            sgid: 2000,
            ..FakeId::default()
        };
        assert_eq!(set_xid(2000, IdKind::Group, &mut config), Ok(()));
        assert_eq!(set_xid(3000, IdKind::Group, &mut config), Err(EPERM));

        // setregid and setresgid too.
        let mut config = FakeId {
            ruid: 0,
            euid: 0,
            suid: 0,
            rgid: 0,
            egid: 0,
            sgid: 0,
            ..FakeId::default()
        };
        assert_eq!(set_rexid(100, 200, IdKind::Group, &mut config), Ok(()));
        assert_eq!((config.rgid, config.egid, config.sgid), (100, 200, 200));
        assert_eq!(set_resxid(1, 2, 3, IdKind::Group, &mut config), Ok(()));
        assert_eq!(
            (config.rgid, config.egid, config.fsgid, config.sgid),
            (1, 2, 2, 3)
        );
        assert_eq!(
            (config.ruid, config.euid, config.suid, config.fsuid),
            (0, 0, 0, 0)
        );
    }

    #[test]
    fn setfsgid_compares_the_group_ids() {
        // euid 1234 matches none of the group ids: refused, the old fsgid
        // answered.
        let mut config = FakeId {
            euid: 1234,
            egid: 2000,
            rgid: 2000,
            sgid: 2000,
            fsgid: 5000,
            ..FakeId::default()
        };
        assert_eq!(set_fsgid(1234, &mut config), 5000);
        assert_eq!(config.fsgid, 5000);

        // The effective group id is one of them.
        assert_eq!(set_fsgid(2000, &mut config), 5000);
        assert_eq!(config.fsgid, 2000);
        assert_eq!(set_fsgid(1234, &mut config), 2000);
        assert_eq!(config.fsgid, 2000, "still not allowed");

        // setfsuid compares the user ids.
        let mut config = FakeId {
            euid: 1234,
            ruid: 1234,
            ..FakeId::default()
        };
        assert_eq!(set_fsxid(1234, &mut config), 0);
        assert_eq!(config.fsuid, 1234);
    }

    #[test]
    fn a_proc_fd_path_is_resolved_to_the_file_it_names() {
        let mut readlink = |pid: u32, fd: u64, target: &mut Vec<u8>| {
            assert_eq!((pid, fd), (100, 3));
            *target = b"/tmp/file".to_vec();
            0
        };
        let mut guest = |_path: &[u8]| true;

        let mut path = b"/proc/self/fd/3".to_vec();
        assert_eq!(
            resolve_proc_fd_path(&mut path, 100, &mut readlink, &mut guest),
            0
        );
        assert_eq!(path, b"/tmp/file");

        let mut path = b"/proc/100/fd/3".to_vec();
        assert_eq!(
            resolve_proc_fd_path(&mut path, 7, &mut readlink, &mut guest),
            0
        );

        // Outside the guestfs.
        let mut path = b"/proc/self/fd/3".to_vec();
        let mut outside = |_path: &[u8]| false;
        assert_eq!(
            resolve_proc_fd_path(&mut path, 100, &mut readlink, &mut outside),
            1
        );

        // Not a /proc/<pid>/fd/<n> path: -1, the path is left alone.
        let mut path = b"/tmp/file".to_vec();
        assert_eq!(
            resolve_proc_fd_path(&mut path, 100, &mut readlink, &mut guest),
            -1
        );
        assert_eq!(path, b"/tmp/file");
        let mut path = b"/proc/self/fd/3x".to_vec();
        assert_eq!(
            resolve_proc_fd_path(&mut path, 100, &mut readlink, &mut guest),
            -1
        );

        // A readlink that fails, or a non-absolute target: -1.
        let mut failing = |_pid: u32, _fd: u64, _target: &mut Vec<u8>| -2;
        let mut path = b"/proc/self/fd/3".to_vec();
        assert_eq!(
            resolve_proc_fd_path(&mut path, 100, &mut failing, &mut guest),
            -1
        );
        let mut relative = |_pid: u32, _fd: u64, target: &mut Vec<u8>| {
            *target = b"file".to_vec();
            0
        };
        let mut path = b"/proc/self/fd/3".to_vec();
        assert_eq!(
            resolve_proc_fd_path(&mut path, 100, &mut relative, &mut guest),
            -1
        );
    }

    #[test]
    fn a_meta_file_round_trips_through_the_file_system() {
        use std::os::unix::ffi::OsStrExt;
        let dir = std::env::temp_dir().join(format!(
            "meta-file-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let bytes = |path: &std::path::Path| path.as_os_str().as_bytes().to_vec();
        let meta = bytes(&dir.join(".proot-meta-file.file"));
        let config = FakeId {
            euid: 1000,
            egid: 100,
            umask: 0o022,
            ..FakeId::default()
        };

        // A missing meta file is permissive.
        assert_eq!(read_meta_file(&meta, &config), (0o755, 1000, 100));

        // Written in octal, read back as the mode.
        assert_eq!(write_meta_file(&meta, 0o644, 1000, 100, false, &config), 0);
        assert_eq!(read_meta_file(&meta, &config), (0o644, 1000, 100));

        // A creation applies the umask.
        assert_eq!(write_meta_file(&meta, 0o666, 0, 0, true, &config), 0);
        assert_eq!(read_meta_file(&meta, &config), (0o644, 0, 0));

        // An id above 2^31 is written as the C's %d of a uid_t does
        // ("-1"), and read back through the same cast.
        assert_eq!(
            write_meta_file(&meta, 0o644, u32::MAX, u32::MAX, false, &config),
            0
        );
        assert_eq!(
            std::fs::read_to_string(std::ffi::OsStr::from_bytes(&meta)).unwrap(),
            "644\n-1\n-1\n"
        );
        assert_eq!(read_meta_file(&meta, &config), (0o644, u32::MAX, u32::MAX));

        // Unwritable: -1.
        let gone = bytes(&dir.join("gone/file"));
        assert_eq!(write_meta_file(&gone, 0o644, 0, 0, false, &config), -1);

        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// What [`dispatch_sigsys`] asks the caller to do with the tracee after it
/// dispatched the syscall the seccomp filter trapped.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SigsysAction {
    /// The syscall is not one fake_id0 emulates: the C returns 0 and the
    /// SIGSYS is delivered to the tracee.
    NotHandled,
    /// The emulation answered: `result` is to be poked in SYSARG_RESULT
    /// (0 for a successful set-id, -EPERM for a refused one, the previous
    /// file-system id for setfsuid/setfsgid).
    Answered(u64),
    /// chroot(2): apply the emulated chroot at `address`, permitted only to
    /// the emulated root.
    EmulatedChroot { address: u64, permitted: bool },
}
/// Port of `static int handle_sigsys(Tracee *tracee, Config *config)`
/// (`extension/fake_id0/fake_id0.c`): the syscall trapped by the seccomp
/// filter, emulated by fake_id0 (the C always returns 0).
///
/// The set-id syscalls read their arguments from the CURRENT bank: `args`
/// holds SYSARG_1..SYSARG_3 as the macros peek them, and `config` is updated
/// as the C macros do (the caller pokes the answer).
pub fn dispatch_sigsys(sysnum: Sysnum, args: &[u64; 3], config: &mut FakeId) -> SigsysAction {
    let id = args[0] as u32;
    let real = args[0] as u32;
    let effective = args[1] as u32;
    let saved = args[2] as u32;

    let status = match sysnum {
        Sysnum::setuid | Sysnum::setuid32 => set_xid(id, IdKind::User, config),
        Sysnum::setgid | Sysnum::setgid32 => set_xid(id, IdKind::Group, config),
        Sysnum::setreuid | Sysnum::setreuid32 => set_rexid(real, effective, IdKind::User, config),
        Sysnum::setregid | Sysnum::setregid32 => set_rexid(real, effective, IdKind::Group, config),
        Sysnum::setresuid | Sysnum::setresuid32 => {
            set_resxid(real, effective, saved, IdKind::User, config)
        }
        Sysnum::setresgid | Sysnum::setresgid32 => {
            set_resxid(real, effective, saved, IdKind::Group, config)
        }
        Sysnum::setfsuid | Sysnum::setfsuid32 => {
            return SigsysAction::Answered(set_fsxid(id, config) as u64)
        }
        Sysnum::setfsgid | Sysnum::setfsgid32 => {
            return SigsysAction::Answered(set_fsgid(id, config) as u64)
        }
        Sysnum::chroot => {
            return SigsysAction::EmulatedChroot {
                address: args[0],
                permitted: config.euid == 0,
            }
        }
        _ => return SigsysAction::NotHandled,
    };

    // The C macros poke 0 in SYSARG_RESULT and return 0, or return -EPERM.
    match status {
        Ok(()) => SigsysAction::Answered(0),
        Err(_) => SigsysAction::Answered((-1i64) as u64),
    }
}

/// Port of the id answers of `static int handle_sysexit_end(Tracee *tracee,
/// Config *config)` (`extension/fake_id0/fake_id0.c`): what the exit stage of
/// the getter and set-id syscalls pokes in SYSARG_RESULT.
///
/// `sysnum` is the ORIGINAL syscall number, `result` the kernel's answer
/// (CURRENT SYSARG_RESULT) and `arg1` the ORIGINAL SYSARG_1 (the prctl
/// operation). The getresuid/getresgid memory writes and the umask/prctl side
/// effects are left to the caller.
///
/// Returns the value to poke, if any.
/// What the id part of the C's `handle_sysexit_end()` asks the caller to do.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub enum IdSysexitEnd {
    /// Nothing else to do.
    #[default]
    Done,
    /// Poke `result` in SYSARG_RESULT.
    Answer(u64),
    /// The getresuid/getresgid addresses (SYSARG_1..3 of the ORIGINAL
    /// registers) to write the ids in: `(address, id)` per argument, the id
    /// encoded by [`poke_mem_id`] with `sixteen_bits`.
    PokeResIds {
        addresses: [u64; 3],
        ids: [u32; 3],
        sixteen_bits: bool,
    },
}

/// Port of the id part of `static int handle_sysexit_end(Tracee *tracee,
/// Config *config)` (`extension/fake_id0/fake_id0.c`): the getters, umask
/// and the groups (a TODO in the C, answered 0).
///
/// `sysnum` is the ORIGINAL syscall number, `result` the kernel's answer,
/// `arg1` SYSARG_1 of the MODIFIED registers (the new umask), `res_addresses`
/// SYSARG_1..3 of the ORIGINAL ones (where getresuid/getresgid write), and
/// `sixteen_bits` the answer of [`is_16bit_id_syscall`] for them.///
/// The set-id syscalls are not there: the C's SETXID macros run at enter
/// (see [`dispatch_sigsys`]), their exit stage only re-pokes what it already
/// did.
pub fn sysexit_end_id(
    sysnum: Sysnum,
    result: i32,
    arg1: u64,
    res_addresses: [u64; 3],
    sixteen_bits: bool,
    config: &mut FakeId,
) -> IdSysexitEnd {
    match sysnum {
        // Already answered at the enter stage, their exit stage is
        // reached only when it is needed anyway, eg. ARM's avoider is
        // a syscall the kernel really runs.
        Sysnum::getuid | Sysnum::getuid32 => IdSysexitEnd::Answer(config.ruid as u64),
        Sysnum::getgid | Sysnum::getgid32 => IdSysexitEnd::Answer(config.rgid as u64),
        Sysnum::geteuid | Sysnum::geteuid32 => IdSysexitEnd::Answer(config.euid as u64),
        Sysnum::getegid | Sysnum::getegid32 => IdSysexitEnd::Answer(config.egid as u64),
        Sysnum::getresuid | Sysnum::getresuid32 => IdSysexitEnd::PokeResIds {
            addresses: res_addresses,
            ids: [config.ruid, config.euid, config.suid],
            sixteen_bits,
        },
        Sysnum::getresgid | Sysnum::getresgid32 => IdSysexitEnd::PokeResIds {
            addresses: res_addresses,
            ids: [config.rgid, config.egid, config.sgid],
            sixteen_bits,
        },
        Sysnum::umask => {
            // Answer the old mask, then record the new one.
            let old = config.umask;
            config.umask = arg1 as u32;
            IdSysexitEnd::Answer(old as u64)
        }
        // TODO in the C: the groups are not really emulated.
        Sysnum::setgroups | Sysnum::setgroups32 | Sysnum::getgroups | Sysnum::getgroups32 => {
            IdSysexitEnd::Answer(0)
        }
        _ => {
            let _ = result;
            IdSysexitEnd::Done
        }
    }
}

/// What [`dispatch_sysenter`] asks the caller to do for the syscall the
/// tracee is entering.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SysenterAction {
    /// Let the syscall run as is.
    Nothing,
    /// The syscall is fully emulated: set its number to `sysnum` (the C's
    /// `PR_void`) and answer `result` at once (poked in SYSARG_RESULT).
    AnswerAtEnter { sysnum: i32, result: u64 },
    /// Force PRoot to intercept the exit stage of the syscall too.
    RequestSysexit,
}

/// Port of the switch of `static int handle_sysenter_end(Tracee *tracee,
/// Config *config)` (`extension/fake_id0/fake_id0.c`) for the syscalls that
/// are not delegated to another handler: the id syscalls, prctl, socket,
/// getsockopt, setgroups and getgroups.
///
/// `sysnum` is the ORIGINAL syscall number, `arg1` its SYSARG_1 (the prctl
/// operation), `audit_socket` the answer of [`is_audit_socket`] for a socket
/// (see [`peercred_optval`] with it for getsockopt), `void_sysnum` the
/// syscall number of the C's `PR_void`.
pub fn dispatch_sysenter(
    sysnum: Sysnum,
    arg1: u64,
    audit_socket: bool,
    peercred_optval: Option<u64>,
    config: &FakeId,
    void_sysnum: i32,
) -> SysenterAction {
    /// `PR_SET_KEEPCAPS`.
    const PR_SET_KEEPCAPS: u64 = 8;

    match sysnum {
        // These syscalls are fully emulated: their SIGSYS handler does the
        // work, see dispatch_sigsys().
        Sysnum::setuid
        | Sysnum::setuid32
        | Sysnum::setgid
        | Sysnum::setgid32
        | Sysnum::setreuid
        | Sysnum::setreuid32
        | Sysnum::setregid
        | Sysnum::setregid32
        | Sysnum::setresuid
        | Sysnum::setresuid32
        | Sysnum::setresgid
        | Sysnum::setresgid32
        | Sysnum::setfsuid
        | Sysnum::setfsuid32
        | Sysnum::setfsgid
        | Sysnum::setfsgid32
        | Sysnum::umask => SysenterAction::AnswerAtEnter {
            sysnum: void_sysnum,
            result: 0,
        },

        // The id getters don't depend on the kernel either.
        Sysnum::getuid | Sysnum::getuid32 => SysenterAction::AnswerAtEnter {
            sysnum: void_sysnum,
            result: config.ruid as u64,
        },
        Sysnum::getgid | Sysnum::getgid32 => SysenterAction::AnswerAtEnter {
            sysnum: void_sysnum,
            result: config.rgid as u64,
        },
        Sysnum::geteuid | Sysnum::geteuid32 => SysenterAction::AnswerAtEnter {
            sysnum: void_sysnum,
            result: config.euid as u64,
        },
        Sysnum::getegid | Sysnum::getegid32 => SysenterAction::AnswerAtEnter {
            sysnum: void_sysnum,
            result: config.egid as u64,
        },

        // Their exit stage has work to do in the cases below.
        Sysnum::prctl => {
            if arg1 == PR_SET_KEEPCAPS {
                SysenterAction::RequestSysexit
            } else {
                SysenterAction::Nothing
            }
        }
        Sysnum::socket => {
            if audit_socket {
                SysenterAction::RequestSysexit
            } else {
                SysenterAction::Nothing
            }
        }
        Sysnum::getsockopt => {
            if peercred_optval.is_some() {
                SysenterAction::RequestSysexit
            } else {
                SysenterAction::Nothing
            }
        }

        // TODO in the C: the groups are not emulated yet.
        Sysnum::setgroups | Sysnum::setgroups32 | Sysnum::getgroups | Sysnum::getgroups32 => {
            SysenterAction::AnswerAtEnter {
                sysnum: void_sysnum,
                result: 0,
            }
        }

        _ => SysenterAction::Nothing,
    }
}

#[cfg(test)]
mod sigsys_tests {
    use super::*;

    #[test]
    fn dispatch_sigsys_emulates_the_setid_family() {
        // A non-root emulated process can't become someone else.
        let mut config = FakeId {
            ruid: 2000,
            euid: 2000,
            suid: 2000,
            ..FakeId::default()
        };
        assert_eq!(
            dispatch_sigsys(Sysnum::setuid, &[0, 0, 0], &mut config),
            SigsysAction::Answered((-1i64) as u64)
        );
        // But it can become itself.
        assert_eq!(
            dispatch_sigsys(Sysnum::setuid, &[2000, 0, 0], &mut config),
            SigsysAction::Answered(0)
        );
        // Emulated root may: setresuid(1, 2, 3).
        let mut config = FakeId::default();
        assert_eq!(
            dispatch_sigsys(Sysnum::setresuid, &[1, 2, 3], &mut config),
            SigsysAction::Answered(0)
        );
        assert_eq!(
            (config.ruid, config.euid, config.fsuid, config.suid),
            (1, 2, 2, 3)
        );
    }

    #[test]
    fn dispatch_sigsys_answers_the_previous_fs_id() {
        let mut config = FakeId {
            euid: 0,
            fsuid: 1000,
            ..FakeId::default()
        };
        // Root may set the file-system uid; the previous one is answered.
        assert_eq!(
            dispatch_sigsys(Sysnum::setfsuid, &[2000, 0, 0], &mut config),
            SigsysAction::Answered(1000)
        );
        assert_eq!(config.fsuid, 2000);
    }

    #[test]
    fn dispatch_sigsys_chroot_is_only_permitted_to_root() {
        let mut user = FakeId {
            euid: 2000,
            ..FakeId::default()
        };
        assert_eq!(
            dispatch_sigsys(Sysnum::chroot, &[0x1000, 0, 0], &mut user),
            SigsysAction::EmulatedChroot {
                address: 0x1000,
                permitted: false
            }
        );
        let mut root = FakeId::default();
        assert_eq!(
            dispatch_sigsys(Sysnum::chroot, &[0x1000, 0, 0], &mut root),
            SigsysAction::EmulatedChroot {
                address: 0x1000,
                permitted: true
            }
        );
    }

    #[test]
    fn dispatch_sigsys_leaves_other_syscalls_alone() {
        let mut config = FakeId::default();
        assert_eq!(
            dispatch_sigsys(Sysnum::openat, &[0, 0, 0], &mut config),
            SigsysAction::NotHandled
        );
    }

    #[test]
    fn a_link2symlink_event_moves_the_meta_file() {
        use std::os::unix::ffi::OsStrExt;
        let dir = std::env::temp_dir().join(format!("l2s-meta-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("file");
        let meta = dir.join(".proot-meta-file.file");
        std::fs::write(&file, b"").unwrap();
        let file_path = file.as_os_str().as_bytes().to_vec();

        // No meta file: nothing to do.
        assert_eq!(
            handle_l2s_meta_event(true, &file_path, b"/new"),
            L2sMetaAction::Nothing
        );

        std::fs::write(&meta, b"755\n0\n0\n").unwrap();
        let new = dir.join("new");
        let new_path = new.as_os_str().as_bytes().to_vec();
        match handle_l2s_meta_event(true, &file_path, &new_path) {
            L2sMetaAction::Rename { from, to } => {
                assert_eq!(from, meta.as_os_str().as_bytes());
                assert_eq!(to, dir.join(".proot-meta-file.new").as_os_str().as_bytes());
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(
            handle_l2s_meta_event(false, &file_path, b"/new"),
            L2sMetaAction::Unlink {
                path: meta.as_os_str().as_bytes().to_vec()
            }
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn init_config_parses_the_fake_root() {
        // "uid:gid".
        let config = init_config("1000:1000", (0, 0));
        assert_eq!(
            (config.ruid, config.euid, config.suid, config.fsuid),
            (1000, 1000, 1000, 1000)
        );
        assert_eq!(
            (config.rgid, config.egid, config.sgid, config.fsgid),
            (1000, 1000, 1000, 1000)
        );
        assert!(!config.caps_active);
        assert_eq!(config.umask, 0o022);

        // Fake root: 0:0.
        let config = init_config("0:0", (1000, 1000));
        assert_eq!(config.euid, 0);
        assert!(config.caps_active);

        // A missing ':' falls back to the host gid, junk parses as strtol
        // does: 12abc is 12.
        let config = init_config("12abc", (1000, 2000));
        assert_eq!((config.euid, config.egid), (12, 2000));
        let config = init_config("5:7xyz", (1000, 2000));
        assert_eq!((config.euid, config.egid), (5, 7));
        // Nothing readable: 0? No, strtol answers 0 with no error, so 0.
        let config = init_config(":3", (1000, 2000));
        assert_eq!((config.euid, config.egid), (0, 3));
    }

    #[test]
    fn the_getters_answer_the_emulated_ids() {
        let mut config = FakeId {
            ruid: 1000,
            euid: 1001,
            suid: 1002,
            rgid: 2000,
            egid: 2001,
            sgid: 2002,
            umask: 0o022,
            ..FakeId::default()
        };
        assert_eq!(
            sysexit_end_id(Sysnum::getuid, 0, 0, [0; 3], false, &mut config),
            IdSysexitEnd::Answer(1000)
        );
        assert_eq!(
            sysexit_end_id(Sysnum::geteuid32, 0, 0, [0; 3], false, &mut config),
            IdSysexitEnd::Answer(1001)
        );
        assert_eq!(
            sysexit_end_id(Sysnum::getgid, 0, 0, [0; 3], false, &mut config),
            IdSysexitEnd::Answer(2000)
        );
        assert_eq!(
            sysexit_end_id(Sysnum::getegid, 0, 0, [0; 3], false, &mut config),
            IdSysexitEnd::Answer(2001)
        );
        // getresuid/getresgid write the three ids in memory.
        assert_eq!(
            sysexit_end_id(
                Sysnum::getresuid,
                0,
                0,
                [0x10, 0x20, 0x30],
                false,
                &mut config
            ),
            IdSysexitEnd::PokeResIds {
                addresses: [0x10, 0x20, 0x30],
                ids: [1000, 1001, 1002],
                sixteen_bits: false,
            }
        );
        assert_eq!(
            sysexit_end_id(
                Sysnum::getresgid32,
                0,
                0,
                [0x10, 0x20, 0x30],
                true,
                &mut config
            ),
            IdSysexitEnd::PokeResIds {
                addresses: [0x10, 0x20, 0x30],
                ids: [2000, 2001, 2002],
                sixteen_bits: true,
            }
        );
        // umask answers the old mask and records the new one.
        assert_eq!(
            sysexit_end_id(Sysnum::umask, 0, 0o077, [0; 3], false, &mut config),
            IdSysexitEnd::Answer(0o022)
        );
        assert_eq!(config.umask, 0o077);
        // The groups are a TODO in the C: answered 0.
        assert_eq!(
            sysexit_end_id(Sysnum::getgroups32, 0, 0, [0; 3], false, &mut config),
            IdSysexitEnd::Answer(0)
        );
    }

    #[test]
    fn dispatch_sysenter_answers_the_getters() {
        let config = FakeId {
            ruid: 1000,
            euid: 1001,
            rgid: 2000,
            egid: 2001,
            ..FakeId::default()
        };
        assert_eq!(
            dispatch_sysenter(Sysnum::getuid, 0, false, None, &config, -1),
            SysenterAction::AnswerAtEnter {
                sysnum: -1,
                result: 1000
            }
        );
        assert_eq!(
            dispatch_sysenter(Sysnum::geteuid32, 0, false, None, &config, -1),
            SysenterAction::AnswerAtEnter {
                sysnum: -1,
                result: 1001
            }
        );
        assert_eq!(
            dispatch_sysenter(Sysnum::getgid, 0, false, None, &config, -1),
            SysenterAction::AnswerAtEnter {
                sysnum: -1,
                result: 2000
            }
        );
        assert_eq!(
            dispatch_sysenter(Sysnum::getegid32, 0, false, None, &config, -1),
            SysenterAction::AnswerAtEnter {
                sysnum: -1,
                result: 2001
            }
        );
    }

    #[test]
    fn dispatch_sysenter_voids_the_setid_family() {
        let config = FakeId::default();
        for sysnum in [
            Sysnum::setuid,
            Sysnum::setgid32,
            Sysnum::setresuid32,
            Sysnum::setfsgid,
            Sysnum::umask,
            // The groups are a TODO in the C, voided all the same.
            Sysnum::getgroups32,
        ] {
            assert_eq!(
                dispatch_sysenter(sysnum, 0, false, None, &config, -1),
                SysenterAction::AnswerAtEnter {
                    sysnum: -1,
                    result: 0
                }
            );
        }
    }

    #[test]
    fn dispatch_sysenter_requests_the_exit_stage_when_needed() {
        let config = FakeId::default();
        // prctl: only PR_SET_KEEPCAPS has an exit stage.
        assert_eq!(
            dispatch_sysenter(Sysnum::prctl, 8, false, None, &config, -1),
            SysenterAction::RequestSysexit
        );
        assert_eq!(
            dispatch_sysenter(Sysnum::prctl, 15, false, None, &config, -1),
            SysenterAction::Nothing
        );
        // socket: only an audit socket.
        assert_eq!(
            dispatch_sysenter(Sysnum::socket, 0, true, None, &config, -1),
            SysenterAction::RequestSysexit
        );
        assert_eq!(
            dispatch_sysenter(Sysnum::socket, 0, false, None, &config, -1),
            SysenterAction::Nothing
        );
        // getsockopt: only for the peer credentials.
        assert_eq!(
            dispatch_sysenter(Sysnum::getsockopt, 0, false, Some(0x1000), &config, -1),
            SysenterAction::RequestSysexit
        );
        assert_eq!(
            dispatch_sysenter(Sysnum::getsockopt, 0, false, None, &config, -1),
            SysenterAction::Nothing
        );
        // Anything else runs as is.
        assert_eq!(
            dispatch_sysenter(Sysnum::openat, 0, false, None, &config, -1),
            SysenterAction::Nothing
        );
    }
}
/// What [`dispatch_sysexit_end`] asks the caller to do for the exit stage of
/// the syscall.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub enum SysexitEndAction {
    /// Nothing else to do.
    #[default]
    Done,
    /// Poke `result` in SYSARG_RESULT.
    Answer(u64),
    /// The getresuid/getresgid ids to write in memory, see
    /// [`IdSysexitEnd::PokeResIds`].
    PokeResIds {
        addresses: [u64; 3],
        ids: [u32; 3],
        sixteen_bits: bool,
    },
    /// fstat(2) was turned into a readlinkat(2) by the enter stage, and the
    /// link was read: poke 0 in SYSARG_RESULT, then chain `sysnum` with
    /// `(fd, statbuf_sysarg)`: the original fstat again when `path` is
    /// `None` (the path is relative or deleted), or else
    /// `newfstatat(AT_FDCWD, path_address, statbuf_sysarg, 0)` after writing
    /// the NUL-terminated `path` at `path_address`.
    ChainStat {
        path_address: u64,
        path: Option<Vec<u8>>,
        sysnum: Sysnum,
        fd: u64,
        statbuf_sysarg: u64,
    },
    /// Write the ids of `owner` in the stat structure at `address` (see
    /// [`override_stat_owner`]).
    OverrideStatOwner { address: u64, owner: StatOwner },
    /// getsockopt(2) succeeded on SO_PEERCRED: write back the credentials
    /// at `address` with the ids of `credentials` (see
    /// [`peer_credentials`]).
    OverridePeerCredentials { address: u64, credentials: Ucred },
}

/// What [`dispatch_sysexit_end`] reads from the tracee.
pub struct SysexitEndContext<'a> {
    /// The ORIGINAL syscall number.
    pub original_sysnum: Sysnum,
    /// The CURRENT syscall number (the enter stage may have changed it).
    pub current_sysnum: Sysnum,
    /// The kernel's answer, SYSARG_RESULT of the CURRENT registers.
    pub result: i32,
    /// SYSARG_1..3 of the ORIGINAL registers.
    pub original_args: [u64; 3],
    /// SYSARG_1 of the MODIFIED registers (the new umask).
    pub modified_arg1: u64,
    /// SYSARG_2 of the ORIGINAL registers (the prctl argument).
    pub original_arg2: u64,
    /// SYSARG_3 of the MODIFIED registers (the path buffer of readlinkat).
    pub modified_arg3: u64,
    /// Whether fstat(2) was turned into a readlinkat(2) at enter, with the
    /// address of the stat buffer (SYSARG_2 of the ORIGINAL registers).
    pub fstat_to_readlinkat: Option<u64>,
    /// Whether this is a 32-bit tracee (`is_32on64_mode`), for the ids.
    pub thirty_two: bool,
    /// The getresuid/getresgid 16-bit-ness (`is_16bit_id_syscall`).
    pub sixteen_bits: bool,
    /// `newfstatat` or `fstatat64`, the syscall the 64/32-bit fstat becomes.
    pub newfstatat_sysnum: Sysnum,
    /// `get_host_uid()`.
    pub host_uid: u32,
    /// `get_host_gid()`.
    pub host_gid: u32,
    /// The tracee's memory: `read_id(address, offset)` reads a 32-bit id at
    /// `address + offset` (`None` on error), `read_data(address, size)` reads
    /// bytes of it (-errno on error).
    pub memory: &'a mut dyn SysexitEndMemory,
    /// The config.
    pub config: &'a mut FakeId,
    /// Where getsockopt(2) reports the peer credentials, when it asked for
    /// them (see [`is_peercred_getsockopt`]).
    pub peercred_optval: Option<u64>,
    /// The fake_id0 config of the peer, if it has one.
    pub peer_config: Option<FakeId>,
    /// `getuid()`, for the peer that runs as the real uid.
    pub real_uid: u32,
}

/// The tracee's memory, for [`dispatch_sysexit_end`].
pub trait SysexitEndMemory {
    /// `peek_uint32(tracee, address + offset)`, `None` on error.
    fn read_id(&mut self, address: u64, offset: i64) -> Option<u32>;
    /// `read_data(tracee, address, size)`, -errno on error.
    fn read_data(&mut self, address: u64, size: usize) -> Result<Vec<u8>, i32>;
}

/// Port of `static int handle_sysexit_end(Tracee *tracee, Config *config)`
/// (`extension/fake_id0/fake_id0.c`) for the stat, id and prctl cases: the
/// fstat(2) chaining and owner override, the getters, getresuid/getresgid,
/// umask, the groups and the PR_SET_KEEPCAPS mirror.
///
/// The path handlers (rename, open, chmod, acl, ...) are ported separately:
/// the caller runs them first, as the C switch does.
pub fn dispatch_sysexit_end(context: SysexitEndContext) -> SysexitEndAction {
    /// `PR_SET_KEEPCAPS`.
    const PR_SET_KEEPCAPS: u64 = 8;
    /// `strlen(" (deleted)")`.
    const DELETED: &[u8] = b" (deleted)";

    let SysexitEndContext {
        original_sysnum,
        current_sysnum,
        result,
        original_args,
        modified_arg1,
        original_arg2,
        modified_arg3,
        fstat_to_readlinkat,
        thirty_two,
        sixteen_bits,
        newfstatat_sysnum,
        host_uid,
        host_gid,
        memory,
        config,
        peercred_optval,
        peer_config,
        real_uid,
    } = context;

    let is_fstat = |sysnum: Sysnum| sysnum == Sysnum::fstat || sysnum == Sysnum::fstat64;

    // fstat(2) succeeded: override the owner of the stat structure.
    if is_fstat(current_sysnum) {
        if result != 0 {
            return SysexitEndAction::Done;
        }
        let address = original_args[1];
        let owner = override_stat_owner(
            config,
            offsetof_stat_uid(thirty_two),
            offsetof_stat_gid(thirty_two),
            host_uid,
            host_gid,
            &mut |offset| memory.read_id(address, offset),
        );
        return match owner {
            Some(owner) => SysexitEndAction::OverrideStatOwner { address, owner },
            None => SysexitEndAction::Done,
        };
    }

    // fstat(2) was turned into readlinkat(2) by the enter stage: chain a
    // stat of the path it read, or the original fstat again.
    if is_fstat(original_sysnum) && current_sysnum == Sysnum::readlinkat {
        let Some(statbuf_sysarg) = fstat_to_readlinkat else {
            return SysexitEndAction::Done;
        };
        // The result is the link length, and the C pokes 0 in it first.
        if result <= 0 {
            return SysexitEndAction::Answer(result as i64 as u64);
        }
        if result as usize >= PATH_MAX {
            return SysexitEndAction::Answer(ENAMETOOLONG as i64 as u64);
        }
        let mut path = match memory.read_data(modified_arg3, result as usize) {
            Ok(path) => path,
            Err(status) => return SysexitEndAction::Answer(status as i64 as u64),
        };
        // A relative path (not in the guestfs) or a deleted file: the
        // original fstat is chained instead, on the descriptor.
        let usable = path.first() == Some(&b'/')
            && !(path.len() >= DELETED.len() && path.ends_with(DELETED));
        if !usable {
            return SysexitEndAction::ChainStat {
                path_address: modified_arg3,
                path: None,
                sysnum: original_sysnum,
                fd: original_args[0],
                statbuf_sysarg,
            };
        }
        // The C terminates the path it writes: path[result] = '\0'.
        path.push(0);
        return SysexitEndAction::ChainStat {
            path_address: modified_arg3,
            path: Some(path),
            sysnum: newfstatat_sysnum,
            fd: original_args[0],
            statbuf_sysarg,
        };
    }

    if original_sysnum == Sysnum::getsockopt {
        if result != 0 {
            return SysexitEndAction::Done;
        }
        let Some(address) = peercred_optval else {
            return SysexitEndAction::Done;
        };
        // sizeof(struct ucred): 12 bytes.
        let Ok(data) = memory.read_data(address, 12) else {
            return SysexitEndAction::Done;
        };
        let cred = Ucred {
            pid: i32::from_ne_bytes([data[0], data[1], data[2], data[3]]),
            uid: u32::from_ne_bytes([data[4], data[5], data[6], data[7]]),
            gid: u32::from_ne_bytes([data[8], data[9], data[10], data[11]]),
        };
        return match peer_credentials(cred, peer_config.as_ref(), config, real_uid) {
            Some(credentials) => SysexitEndAction::OverridePeerCredentials {
                address,
                credentials,
            },
            None => SysexitEndAction::Done,
        };
    }

    if original_sysnum == Sysnum::prctl {
        if result == 0 && original_args[0] == PR_SET_KEEPCAPS {
            config.keep_caps = original_arg2 != 0;
        }
        return SysexitEndAction::Done;
    }

    match sysexit_end_id(
        original_sysnum,
        result,
        modified_arg1,
        [original_args[0], original_args[1], original_args[2]],
        sixteen_bits,
        config,
    ) {
        IdSysexitEnd::Done => SysexitEndAction::Done,
        IdSysexitEnd::Answer(result) => SysexitEndAction::Answer(result),
        IdSysexitEnd::PokeResIds {
            addresses,
            ids,
            sixteen_bits,
        } => SysexitEndAction::PokeResIds {
            addresses,
            ids,
            sixteen_bits,
        },
    }
}

#[cfg(test)]
mod sysexit_end_tests {
    use super::*;
    use std::collections::BTreeMap;

    /// A tracee memory of sparse bytes.
    #[derive(Default)]
    struct FakeMemory {
        bytes: BTreeMap<u64, Vec<u8>>,
    }

    impl FakeMemory {
        fn with(address: u64, bytes: Vec<u8>) -> FakeMemory {
            let mut memory = FakeMemory::default();
            memory.bytes.insert(address, bytes);
            memory
        }
    }

    impl SysexitEndMemory for FakeMemory {
        fn read_id(&mut self, address: u64, offset: i64) -> Option<u32> {
            let start = address.checked_add_signed(offset)?;
            let bytes = self
                .bytes
                .range(..=start)
                .next_back()
                .and_then(|(&base, bytes)| {
                    let index = usize::try_from(start - base).ok()?;
                    bytes.get(index..index + 4)
                })?;
            Some(u32::from_ne_bytes(bytes.try_into().unwrap()))
        }
        fn read_data(&mut self, address: u64, size: usize) -> Result<Vec<u8>, i32> {
            let bytes = self.bytes.get(&address).ok_or(EFAULT)?;
            if bytes.len() < size {
                return Err(EFAULT);
            }
            Ok(bytes[..size].to_vec())
        }
    }

    /// `EINVAL` of the C's `errno`.
    const EFAULT: i32 = -14;

    fn context<'a>(memory: &'a mut FakeMemory, config: &'a mut FakeId) -> SysexitEndContext<'a> {
        SysexitEndContext {
            original_sysnum: Sysnum::fstat,
            current_sysnum: Sysnum::fstat,
            result: 0,
            original_args: [7, 0x2000, 0],
            modified_arg1: 0,
            original_arg2: 0,
            modified_arg3: 0x3000,
            fstat_to_readlinkat: Some(0x2000),
            thirty_two: false,
            sixteen_bits: false,
            newfstatat_sysnum: Sysnum::newfstatat,
            host_uid: 1000,
            host_gid: 1000,
            memory,
            config,
            peercred_optval: None,
            peer_config: None,
            real_uid: 1000,
        }
    }

    #[test]
    fn the_peer_credentials_are_overridden() {
        // getsockopt(sock, SOL_SOCKET, SO_PEERCRED) succeeded: the peer's
        // ids are reported as its fake ids.
        let mut config = FakeId {
            euid: 2000,
            egid: 2000,
            ..FakeId::default()
        };
        let mut cred = vec![0u8; 12];
        cred[0..4].copy_from_slice(&1234i32.to_ne_bytes());
        cred[4..8].copy_from_slice(&5000u32.to_ne_bytes());
        cred[8..12].copy_from_slice(&5001u32.to_ne_bytes());
        let mut memory = FakeMemory::with(0x4000, cred);

        let mut ctx = context(&mut memory, &mut config);
        ctx.original_sysnum = Sysnum::getsockopt;
        ctx.current_sysnum = Sysnum::getsockopt;
        ctx.peercred_optval = Some(0x4000);
        ctx.peer_config = Some(FakeId {
            euid: 3000,
            egid: 3001,
            ..FakeId::default()
        });
        assert_eq!(
            dispatch_sysexit_end(ctx),
            SysexitEndAction::OverridePeerCredentials {
                address: 0x4000,
                credentials: Ucred {
                    pid: 1234,
                    uid: 3000,
                    gid: 3001
                }
            }
        );

        // A peer without a config that runs as the real uid: this tracee's
        // fake ids.
        let mut ctx = context(&mut memory, &mut config);
        ctx.original_sysnum = Sysnum::getsockopt;
        ctx.current_sysnum = Sysnum::getsockopt;
        ctx.peercred_optval = Some(0x4000);
        ctx.real_uid = 5000;
        assert_eq!(
            dispatch_sysexit_end(ctx),
            SysexitEndAction::OverridePeerCredentials {
                address: 0x4000,
                credentials: Ucred {
                    pid: 1234,
                    uid: 2000,
                    gid: 2000
                }
            }
        );

        // Not asking for the credentials, or a failure: nothing to do.
        let mut ctx = context(&mut memory, &mut config);
        ctx.original_sysnum = Sysnum::getsockopt;
        ctx.current_sysnum = Sysnum::getsockopt;
        assert_eq!(dispatch_sysexit_end(ctx), SysexitEndAction::Done);
        let mut ctx = context(&mut memory, &mut config);
        ctx.original_sysnum = Sysnum::getsockopt;
        ctx.current_sysnum = Sysnum::getsockopt;
        ctx.result = -2;
        ctx.peercred_optval = Some(0x4000);
        assert_eq!(dispatch_sysexit_end(ctx), SysexitEndAction::Done);
    }

    #[test]
    fn a_successful_fstat_gets_its_owner_overridden() {
        let mut config = FakeId {
            suid: 42,
            sgid: 43,
            ..FakeId::default()
        };
        // uid and gid of the stat structure: the host ids.
        let mut statbuf = vec![0u8; stat_size()];
        let uid = offsetof_stat_uid(false) as usize;
        let gid = offsetof_stat_gid(false) as usize;
        statbuf[uid..uid + 4].copy_from_slice(&1000u32.to_ne_bytes());
        statbuf[gid..gid + 4].copy_from_slice(&1000u32.to_ne_bytes());
        let mut memory = FakeMemory::with(0x2000, statbuf);
        let action = dispatch_sysexit_end(context(&mut memory, &mut config));
        assert_eq!(
            action,
            SysexitEndAction::OverrideStatOwner {
                address: 0x2000,
                owner: StatOwner { uid: 42, gid: 43 }
            }
        );
        // A failed fstat has nothing to override.
        let mut config = FakeId::default();
        let mut memory = FakeMemory::default();
        let mut ctx = context(&mut memory, &mut config);
        ctx.result = -2;
        assert_eq!(dispatch_sysexit_end(ctx), SysexitEndAction::Done);
    }

    #[test]
    fn the_readlinkat_path_is_chained_when_absolute() {
        let mut config = FakeId::default();
        let mut memory = FakeMemory::with(0x3000, b"/work/file".to_vec());
        let mut ctx = context(&mut memory, &mut config);
        ctx.original_sysnum = Sysnum::fstat;
        ctx.current_sysnum = Sysnum::readlinkat;
        ctx.result = 10;
        assert_eq!(
            dispatch_sysexit_end(ctx),
            SysexitEndAction::ChainStat {
                path_address: 0x3000,
                // The C terminates the path it writes back.
                path: Some(b"/work/file\0".to_vec()),
                sysnum: Sysnum::newfstatat,
                fd: 7,
                statbuf_sysarg: 0x2000,
            }
        );
    }

    #[test]
    fn a_relative_or_deleted_path_chains_the_original_fstat() {
        for path in [&b"work/file"[..], &b"/work/file (deleted)"[..]] {
            let mut config = FakeId::default();
            let mut memory = FakeMemory::with(0x3000, path.to_vec());
            let mut ctx = context(&mut memory, &mut config);
            ctx.original_sysnum = Sysnum::fstat64;
            ctx.current_sysnum = Sysnum::readlinkat;
            ctx.result = path.len() as i32;
            assert_eq!(
                dispatch_sysexit_end(ctx),
                SysexitEndAction::ChainStat {
                    path_address: 0x3000,
                    path: None,
                    // The original fstat again, on the descriptor.
                    sysnum: Sysnum::fstat64,
                    fd: 7,
                    statbuf_sysarg: 0x2000,
                }
            );
        }
    }

    #[test]
    fn the_readlinkat_result_is_checked_first() {
        let mut config = FakeId::default();
        // A failed readlinkat answers its error.
        let mut memory = FakeMemory::default();
        let mut ctx = context(&mut memory, &mut config);
        ctx.original_sysnum = Sysnum::fstat;
        ctx.current_sysnum = Sysnum::readlinkat;
        ctx.result = -2;
        assert_eq!(
            dispatch_sysexit_end(ctx),
            SysexitEndAction::Answer((-2i64) as u64)
        );
        // A link as long as PATH_MAX can't be a path.
        let mut memory = FakeMemory::default();
        let mut ctx = context(&mut memory, &mut config);
        ctx.original_sysnum = Sysnum::fstat;
        ctx.current_sysnum = Sysnum::readlinkat;
        ctx.result = PATH_MAX as i32;
        assert_eq!(
            dispatch_sysexit_end(ctx),
            SysexitEndAction::Answer(ENAMETOOLONG as i64 as u64)
        );
    }

    #[test]
    fn getresuid_is_flagged_by_the_abi() {
        // getresuid: 16-bit on a 32-bit-only ABI, 32-bit otherwise.
        assert!(is_16bit_id_syscall(Sysnum::getresuid as i32, false, true));
        assert!(!is_16bit_id_syscall(Sysnum::getresuid as i32, false, false));
        // On the 32-bit ABI of a 64-bit kernel (abi2), 16-bit too.
        assert!(is_16bit_id_syscall(Sysnum::getresuid as i32, true, false));
        // getresgid likewise.
        assert!(is_16bit_id_syscall(Sysnum::getresgid as i32, true, false));
        // getresuid32 is not one of the legacy ones.
        assert!(!is_16bit_id_syscall(Sysnum::getresuid32 as i32, true, true));
        // Anything else is not an id syscall.
        assert!(!is_16bit_id_syscall(Sysnum::chmod as i32, false, true));
    }

    #[test]
    fn prctl_mirrors_keepcaps_only_on_success() {
        let mut config = FakeId::default();
        let mut memory = FakeMemory::default();
        // prctl(PR_SET_KEEPCAPS, 0): the flag is cleared.
        config.keep_caps = true;
        let mut ctx = context(&mut memory, &mut config);
        ctx.original_sysnum = Sysnum::prctl;
        ctx.current_sysnum = Sysnum::prctl;
        ctx.original_args = [8, 0, 0];
        ctx.original_arg2 = 0;
        assert_eq!(dispatch_sysexit_end(ctx), SysexitEndAction::Done);
        assert!(!config.keep_caps);
        // prctl(PR_SET_KEEPCAPS, 1) on a failed call: unchanged.
        config.keep_caps = false;
        let mut ctx = context(&mut memory, &mut config);
        ctx.original_sysnum = Sysnum::prctl;
        ctx.current_sysnum = Sysnum::prctl;
        ctx.original_args = [8, 1, 0];
        ctx.original_arg2 = 1;
        ctx.result = -1;
        assert_eq!(dispatch_sysexit_end(ctx), SysexitEndAction::Done);
        assert!(!config.keep_caps);
    }

    #[test]
    fn umask_is_answered_and_recorded() {
        let mut config = FakeId {
            umask: 0o022,
            ..FakeId::default()
        };
        let mut memory = FakeMemory::default();
        let mut ctx = context(&mut memory, &mut config);
        ctx.original_sysnum = Sysnum::umask;
        ctx.current_sysnum = Sysnum::umask;
        ctx.modified_arg1 = 0o077;
        assert_eq!(dispatch_sysexit_end(ctx), SysexitEndAction::Answer(0o022));
        assert_eq!(config.umask, 0o077);
    }
}
