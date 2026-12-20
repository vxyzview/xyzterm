//! Port of the enter stage of `translate_syscall()` (`syscall/enter.c`).
//!
//! [`translate_syscall_enter()`] is the C function's skeleton: the
//! `SYSCALL_ENTER_START` notification, `forget_closed_fd_paths()` before an
//! open(2)-like call, the switch over the syscall number, and the
//! `SYSCALL_ENTER_END` notification (plus the `keep_bound_file()` of an
//! unlinked file). What each case does is behind [`EnterHost`], so this
//! state machine can be read and tested on its own: the cases that only
//! translate a path argument are handled here, the ones that need the
//! tracee's memory or its namespace are left to the host implementation.

#![forbid(unsafe_code)]

use syscall_rs::{Reg, SyscallRegs};
use sysnum_rs::sysnum::Sysnum;

/// `AT_FDCWD`.
pub const AT_FDCWD: i32 = -100;
/// `AT_SYMLINK_NOFOLLOW`.
pub const AT_SYMLINK_NOFOLLOW: u64 = 0x100;
/// `AT_SYMLINK_FOLLOW`.
pub const AT_SYMLINK_FOLLOW: u64 = 0x400;
/// `AT_REMOVEDIR`.
pub const AT_REMOVEDIR: u64 = 0x200;
/// `AT_EMPTY_PATH`.
pub const AT_EMPTY_PATH: u64 = 0x1000;
/// `PR_SET_DUMPABLE`.
pub const PR_SET_DUMPABLE: u64 = 4;
/// `PR_SET_SECCOMP`.
pub const PR_SET_SECCOMP: u64 = 22;
/// `PR_GET_NO_NEW_PRIVS`.
pub const PR_GET_NO_NEW_PRIVS: u64 = 39;
/// `PR_SET_NO_NEW_PRIVS`.
pub const PR_SET_NO_NEW_PRIVS: u64 = 38;
/// `PR_GET_AUXV`.
pub const PR_GET_AUXV: u64 = 0x4155_5856;
/// `SECCOMP_MODE_FILTER`.
pub const SECCOMP_MODE_FILTER: u64 = 2;
/// `RLIMIT_STACK`.
pub const RLIMIT_STACK: u64 = 3;
/// `CLONE_NEWNS`.
pub const CLONE_FS: u64 = 0x0000_0200;
pub const CLONE_NEWNS: u64 = 0x0002_0000;
/// `CLONE_NEWNET`.
pub const CLONE_NEWNET: u64 = 0x4000_0000;
/// `CLONE_NEWUTS`.
pub const CLONE_NEWUTS: u64 = 0x0400_0000;
/// `CLONE_NEWIPC`.
pub const CLONE_NEWIPC: u64 = 0x0800_0000;
/// `CLONE_NEWUSER`.
pub const CLONE_NEWUSER: u64 = 0x1000_0000;
/// `CLONE_NEWPID`.
pub const CLONE_NEWPID: u64 = 0x2000_0000;
/// `CLONE_NEWCGROUP`.
pub const CLONE_NEWCGROUP: u64 = 0x0200_0000;
/// `CLONE_NEWTIME`.
pub const CLONE_NEWTIME: u64 = 0x0000_0080;
/// `CLONE_NS_MASK`: every namespace flag, stripped from clone(2) so it
/// doesn't fail with EPERM where unprivileged namespaces are refused.
pub const CLONE_NS_MASK: u64 = CLONE_NEWNS
    | CLONE_NEWUTS
    | CLONE_NEWIPC
    | CLONE_NEWUSER
    | CLONE_NEWPID
    | CLONE_NEWNET
    | CLONE_NEWCGROUP
    | CLONE_NEWTIME;
/// `OPEN_TREE_CLONE`.
pub const OPEN_TREE_CLONE: u64 = 0x0000_0001;
/// The name of the memfd Qt/QML uses for executable code.
pub const JIT_CODE_PREFIX: &[u8] = b"JITCode:";
/// The name of the memfd php uses as a lock.
pub const OPCACHE_LOCK: &[u8] = b"opcache_lock";
/// The prefix of the memfd names apk-tools v3 executes.
pub const APK_EXEC_PREFIX: &[u8] = b"lib/apk/exec/";

/// The host and guest paths of an unlinked file, as `translate_unlinked_path()`
/// returns them.
pub type UnlinkedPaths = (Vec<u8>, Vec<u8>);

/// What `simple_case()` returns: the C's status, and the host/guest paths of
/// an unlinked file to keep, if any.
type SimpleCaseResult = Option<(i32, Option<UnlinkedPaths>)>;

/// The size of the C `PATH_MAX` buffers.
const PATH_MAX: usize = 4096;

/// The C's `ENAMETOOLONG`, negated when returned as an error.
const ENAMETOOLONG: i32 = 36;

/// The type of a path argument, as `translate_path()` sees it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Type {
    /// `REGULAR`: the final component is followed.
    Regular,
    /// `SYMLINK`: the final component is not followed.
    Symlink,
}

/// What [`translate_syscall_enter()`] needs from the tracee and its
/// namespace. Each method is one C function it calls.
///
/// The host is the tracee: it carries its registers too ([`SyscallRegs`]),
/// as the C's single `Tracee` does. That is what lets a host method read a
/// register argument while the driver reads and writes the same bank.
pub trait EnterHost: SyscallRegs {
    /// `get_sysnum(tracee, ORIGINAL)`.
    fn syscall_number(&self) -> i32;
    /// `tracee->pid`.
    fn pid(&self) -> i32;
    /// `forget_closed_fd_paths(tracee->pid)`.
    fn forget_closed_fd_paths(&mut self, pid: i32);
    /// `forget_fd_path(tracee->pid, fd)` and `forget_netlink_fd(tracee, fd)`
    /// of the close(2) case.
    fn forget_closed_fd_paths_for_fd(&mut self, fd: i32) {
        let _ = fd;
    }
    /// `notify_extensions(tracee, event, ...)`: the C's status.
    fn notify_extensions(&mut self, event: EnterEvent, status: i32) -> i32;
    /// `get_sysarg_path(tracee, path, reg)`: the path argument, or -errno.
    fn get_sysarg_path(&mut self, reg: Reg) -> Result<Vec<u8>, i32>;
    /// `set_sysarg_path(tracee, path, reg)`: write it back.
    fn set_sysarg_path(&mut self, path: &[u8], reg: Reg) -> Result<(), i32>;
    /// `translate_path(tracee, dest, dir_fd, path, deref_final)`: the
    /// translated path, or -errno.
    fn translate_path(
        &mut self,
        dir_fd: i32,
        path: &[u8],
        deref_final: bool,
    ) -> Result<Vec<u8>, i32>;
    /// `keep_bound_file(tracee, unlinked_host, unlinked_guest)`: the C's
    /// status.
    fn keep_bound_file(&mut self, host_path: &[u8], guest_path: &[u8]) -> i32;
    /// `translate_path_guest(tracee, host_path, guest_path, dir_fd, path,
    /// deref_final)`: both paths, or -errno.
    fn translate_path_guest(
        &mut self,
        dir_fd: i32,
        path: &[u8],
        deref_final: bool,
    ) -> Result<(Vec<u8>, Vec<u8>), i32>;
    /// `tracee->bind_mount_emulated`: whether the guest made a bind mount
    /// (see `translate_unlinked_path()`).
    fn bind_mount_emulated(&self) -> bool;
    /// The C's `case` for this syscall number, when it is one the host
    /// implements rather than the generic ones handled here: the C's status,
    /// or `None` for the `default:` case ("nothing to do").
    fn handle_specific(&mut self, sysnum: i32) -> Option<i32>;
    /// `poke_reg(tracee, SYSARG_RESULT, 0)` and `set_sysnum(tracee,
    /// PR_void)`: PRoot answers the syscall itself.
    fn void_syscall(&mut self) {
        self.poke(Reg::Result, 0);
        self.set_sysnum(syscall_rs::PR_VOID);
    }
    /// `request_sysexit(tracee)`: the exit stage is needed.
    fn request_sysexit(&mut self);
    /// `read_string(tracee, buffer, address, size)`: the string at
    /// `address`, at most `size - 1` bytes, or -errno.
    fn read_string(&mut self, address: u64, size: usize) -> Result<Vec<u8>, i32> {
        let _ = (address, size);
        Err(-38)
    }
    /// `read_data(tracee, buffer, address, size)`: `size` bytes of the
    /// tracee's memory, or -errno.
    fn read_data(&mut self, address: u64, size: usize) -> Result<Vec<u8>, i32> {
        let _ = (address, size);
        Err(-38)
    }
    /// `poke_word(tracee, address, value)`: the C's errno through `Err`.
    fn poke_word(&mut self, address: u64, value: u64) -> Result<(), i32> {
        let _ = (address, value);
        Err(-38)
    }
    /// `peek_word(tracee, address)`: the C's errno through `Err`.
    fn peek_word(&mut self, address: u64) -> Result<u64, i32> {
        let _ = address;
        Err(-38)
    }
    /// `translate_open_path(tracee, dirfd, path, reg, flags, remember)`: the
    /// C's status.
    fn translate_open_path(
        &mut self,
        dirfd: i32,
        path: &[u8],
        reg: Reg,
        flags: u64,
        remember: bool,
    ) -> i32 {
        let _ = (dirfd, path, reg, flags, remember);
        -38
    }
    /// `is_open_path(flags)`.
    fn is_open_path(&self, _flags: u64) -> bool {
        false
    }
    /// `is_opening_with_openat2(flags, opening_with_openat2)`, then
    /// `tracee->opening_with_openat2 = false`.
    fn take_opening_with_openat2(&mut self, _flags: u64) -> bool {
        false
    }
    /// `maybe_redirect_userns_file(tracee, reg, flags)`.
    fn maybe_redirect_userns_file(&mut self, reg: Reg, flags: u64) {
        let _ = (reg, flags);
    }
    /// `tracee->execfn_addr != 0`, then `tracee->sysexit_pending = true` and
    /// `tracee->restart_how = PTRACE_SYSCALL` when `auxv` is set.
    fn note_auxv_open(&mut self, path: &[u8]) {
        let _ = path;
    }
    /// `maybe_fake_siocgifindex(tracee, cmd, arg)`: whether the interface
    /// index of a SIOCGIFINDEX ioctl(2) was resolved in the tracer.
    fn maybe_fake_siocgifindex(&mut self, _cmd: u64, _arg: u64) -> bool {
        false
    }
    /// `tracee->clone_stripped_newns` and `clone_stripped_newnet`: the
    /// namespace flags stripped from clone(2)/clone3(2), so the child gets the
    /// isolated bindings and the rtnetlink answers it expects.
    fn note_clone_namespaces(&mut self, newns: bool, newnet: bool);
    /// `if (tracee->auxv_fd >= 0 && closed_fd == tracee->auxv_fd)
    /// tracee->auxv_fd = -1`: the closed descriptor is no longer the auxv one.
    fn forget_auxv_fd(&mut self, fd: i32);
    /// `resolve_openat2_in_root(tracee, flags, resolve)`: the C's status.
    fn resolve_openat2_in_root(&mut self, _flags: u64, _resolve: u64) -> i32 {
        0
    }
    /// `translate_execve_enter(tracee)`: the C's status.
    fn execve_enter(&mut self) -> i32 {
        0
    }
    /// `note(tracee, ERROR, SYSTEM, message)`.
    fn note_error(&mut self, _message: &str) {}
    /// `translate_ptrace_enter(tracee)`: the C's status.
    fn ptrace_enter(&mut self) -> i32 {
        0
    }
    /// `translate_wait_enter(tracee)`: the C's status.
    fn wait_enter(&mut self) -> i32 {
        0
    }
    /// `translate_brk_enter(tracee)`.
    fn brk_enter(&mut self) {}
    /// `translate_socketcall_enter(tracee, &address, size, is_bind)`: the
    /// C's status, and the new address and size when positive.
    fn socketcall_enter(&mut self, address: u64, size: u64, is_bind: bool) -> (i32, u64, u64) {
        let _ = (address, size, is_bind);
        (0, address, size)
    }
    /// `fake_netlink_socket(tracee, fd)`: the `port_id` of the AF_UNIX
    /// socket substituted for `fd`, when it was.
    fn fake_netlink_socket(&mut self, _fd: i32) -> Option<u32> {
        None
    }
    /// `write_fake_netlink_sockname(tracee, addr_ptr, size_ptr, nl_pid)`: the
    /// result the C pokes, or -errno (0 once the synthetic sockaddr_nl and
    /// its size are written).
    fn write_fake_netlink_sockname(
        &mut self,
        _address: u64,
        _size_address: u64,
        _port_id: u32,
    ) -> i32 {
        -38
    }
    /// `connect_fake_netlink_socket(tracee, sock, fd, socketcall)`.
    fn connect_fake_netlink_socket(&mut self, _fd: i32, _socketcall: bool) {}
    /// `prepare_long_bind()`, then `sysexit_pending` and `restart_how`.
    fn note_long_bind(&mut self) {}
    /// `detranslate_path(tracee, path, NULL)`: the guest path, or -errno.
    fn detranslate_path(&mut self, path: &[u8]) -> Result<Vec<u8>, i32> {
        Ok(path.to_vec())
    }
    /// `lstat(path, &statl)`: the mode, or -errno.
    fn lstat_mode(&mut self, path: &[u8]) -> Result<u32, i32> {
        let _ = path;
        Err(-2)
    }
    /// Sets `tracee->fs->cwd` (and forgets the covered one).
    fn set_cwd(&mut self, path: &[u8]) {
        let _ = path;
    }
    /// `set_sysarg_data(tracee, data, size, reg)`: the C's status.
    fn set_sysarg_data(&mut self, data: &[u8], reg: Reg) -> i32 {
        let _ = (data, reg);
        -38
    }
    /// `apply_emulated_unshare(tracee)`: the C's status.
    fn apply_emulated_unshare(&mut self) -> i32 {
        0
    }
    /// `apply_emulated_umount(tracee)`.
    fn apply_emulated_umount(&mut self) {}
    /// `apply_emulated_mount(tracee)`.
    fn apply_emulated_mount(&mut self) {}
    /// `apply_emulated_pivot_root(tracee)`.
    fn apply_emulated_pivot_root(&mut self) {}
    /// `force_fork_sysexit(tracee)`: the exit stage is needed.
    fn force_fork_sysexit(&mut self) {
        self.request_sysexit();
    }
    /// `seccomp_ptrace_event_is_supported()`.
    fn seccomp_ptrace_event_is_supported(&self) -> bool {
        true
    }
    /// `tracee->no_new_privs`.
    fn no_new_privs(&self) -> bool {
        false
    }
    /// Sets `tracee->no_new_privs` at the exit of PR_SET_NO_NEW_PRIVS.
    fn set_no_new_privs_pending(&mut self, _value: bool) {}
}

/// `SYSCALL_ENTER_START` and `SYSCALL_ENTER_END`, the events around the
/// enter translation (see [`EnterHost::notify_extensions`]).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum EnterEvent {
    /// `SYSCALL_ENTER_START`.
    Start,
    /// `SYSCALL_ENTER_END`.
    End,
}

/// Whether `sysnum` is one of the open(2)-like calls that forget the closed
/// descriptors' paths first: `PR_creat`, `PR_open`, `PR_open_tree`,
/// `PR_open_tree_attr`, `PR_openat`, `PR_openat2`.
pub fn forgets_closed_fd_paths(sysnum: i32) -> bool {
    matches!(
        Sysnum::from_number(sysnum),
        Some(
            Sysnum::creat
                | Sysnum::open
                | Sysnum::open_tree
                | Sysnum::open_tree_attr
                | Sysnum::openat
                | Sysnum::openat2
        )
    )
}

/// Port of `translate_syscall_enter(Tracee *tracee)`: translate the input
/// arguments of the current syscall. Returns the C's status: -errno on
/// error, 0 otherwise.
pub fn translate_syscall_enter<H: EnterHost>(host: &mut H) -> i32 {
    let status = host.notify_extensions(EnterEvent::Start, 0);
    if status < 0 {
        return finish(host, status, None);
    }
    if status > 0 {
        return 0;
    }

    let sysnum = host.syscall_number();

    // The descriptor about to be opened may get the number of one whose
    // guest path is remembered, see remember_fd_path().
    if forgets_closed_fd_paths(sysnum) {
        let pid = host.pid();
        host.forget_closed_fd_paths(pid);
    }

    // The cases that only translate a path argument are handled here, the
    // others by the host.
    let (status, unlinked) = match simple_case(host, sysnum) {
        Some(result) => result,
        None => (host.handle_specific(sysnum).unwrap_or(0), None),
    };

    finish(host, status, unlinked)
}

/// The `end:` of the C, plus the `keep_bound_file()` of an unlinked file.
fn finish<H: EnterHost>(host: &mut H, status: i32, unlinked: Option<(Vec<u8>, Vec<u8>)>) -> i32 {
    let mut status = status;
    let status2 = host.notify_extensions(EnterEvent::End, status);
    if status2 < 0 {
        status = status2;
    }

    // Only once the extensions let the guest remove the file, fake_id0
    // checks the permissions for instance.
    if let Some((host_path, guest_path)) = unlinked {
        // The C also asks that the guest path is not empty and that no
        // extension changed the syscall number at the enter-end stage.
        if status >= 0
            && !guest_path.is_empty()
            && host.current_sysnum() == host.original_sysnum()
            && host.keep_bound_file(&host_path, &guest_path) > 0
        {
            // poke_reg(tracee, SYSARG_RESULT, 0); set_sysnum(tracee,
            // PR_void);
            host.void_syscall();
        }
    }

    status
}

/// The cases of the C's switch that `syscall-enter-rs` handles itself:
/// returns the C's status, and the host/guest paths of an unlinked file to
/// keep, if any.
fn simple_case<H: EnterHost>(host: &mut H, sysnum: i32) -> SimpleCaseResult {
    // The C switches on the syscall number. Look it up once and match on
    // the variant: comparing names one at a time costs ~100 string compares
    // on every syscall no list contains (read, write, mmap...).
    let sysnum = Sysnum::from_number(sysnum)?;

    // PR_getcwd: poke_reg(tracee, SYSARG_RESULT, 0); set_sysnum(tracee,
    // PR_void);
    if matches!(sysnum, Sysnum::getcwd) {
        host.void_syscall();
        return Some((0, None));
    }

    // The "special" cases of the C: accept(2) falls through to the
    // getsockname(2) handling, with -EINVAL for a bad size pointer.
    if matches!(sysnum, Sysnum::accept | Sysnum::accept4) {
        // Nothing special to do if no sockaddr was specified.
        if host.peek(true, Reg::Arg2) == 0 {
            return Some((0, None));
        }
        return Some((remember_sockaddr_size(host, -22), None));
    }
    if matches!(sysnum, Sysnum::getsockname | Sysnum::getpeername) {
        // A socket substituted for AF_NETLINK hands back a synthetic
        // sockaddr_nl, so callers like iproute2 don't reject the AF_UNIX
        // address with "Wrong address length 2".
        let fd = host.peek(false, Reg::Arg1) as i32;
        if let Some(port_id) = host.fake_netlink_socket(fd) {
            let address = host.peek(false, Reg::Arg2);
            let size_address = host.peek(false, Reg::Arg3);
            let result = host.write_fake_netlink_sockname(address, size_address, port_id);
            host.poke(Reg::Result, result as i64 as u64);
            host.set_sysnum(syscall_rs::PR_VOID);
            return Some((0, None));
        }
        return Some((remember_sockaddr_size(host, 0), None));
    }

    // The syscalls whose only path argument is translated.
    if matches!(
        sysnum,
        Sysnum::access
            | Sysnum::acct
            | Sysnum::chmod
            | Sysnum::chown
            | Sysnum::chown32
            | Sysnum::getxattr
            | Sysnum::listxattr
            | Sysnum::mknod
            | Sysnum::oldstat
            | Sysnum::creat
            | Sysnum::removexattr
            | Sysnum::setxattr
            | Sysnum::stat
            | Sysnum::stat64
            | Sysnum::statfs
            | Sysnum::statfs64
            | Sysnum::swapoff
            | Sysnum::swapon
            | Sysnum::truncate
            | Sysnum::truncate64
            | Sysnum::uselib
            | Sysnum::utime
            | Sysnum::utimes
    ) {
        return Some((translate_sysarg(host, Reg::Arg1, Type::Regular), None));
    }

    if matches!(
        sysnum,
        Sysnum::readlink
            | Sysnum::lchown
            | Sysnum::lchown32
            | Sysnum::lgetxattr
            | Sysnum::llistxattr
            | Sysnum::lremovexattr
            | Sysnum::lsetxattr
            | Sysnum::lstat
            | Sysnum::lstat64
            | Sysnum::oldlstat
            | Sysnum::rmdir
    ) {
        return Some((translate_sysarg(host, Reg::Arg1, Type::Symlink), None));
    }

    // The dir_fd-based syscalls whose path argument is followed.
    if matches!(
        sysnum,
        Sysnum::fchmodat | Sysnum::faccessat | Sysnum::futimesat | Sysnum::mknodat
    ) {
        return Some((translate_dir_fd_path(host, None), None));
    }
    if matches!(sysnum, Sysnum::faccessat2) {
        // The C handles AT_EMPTY_PATH for it, then translates the final
        // component (REGULAR) whatever its flags say.
        let dir_fd = host.peek(false, Reg::Arg1) as i32;
        let mut path = match host.get_sysarg_path(Reg::Arg2) {
            Ok(path) => path,
            Err(status) => return Some((status, None)),
        };
        empty_path_at_cwd(
            host,
            dir_fd,
            &mut path,
            Reg::Arg2,
            host.peek(false, Reg::Arg4),
        );
        return Some((
            translate_path2(host, dir_fd, &path, Reg::Arg2, Type::Regular),
            None,
        ));
    }

    // The dir_fd-based syscalls with a flags argument: the final component
    // is not followed with AT_SYMLINK_NOFOLLOW.
    if matches!(
        sysnum,
        Sysnum::fchownat
            | Sysnum::fchmodat2
            | Sysnum::fstatat64
            | Sysnum::newfstatat
            | Sysnum::utimensat
            | Sysnum::name_to_handle_at
    ) {
        // fchownat(2) and name_to_handle_at(2) have theirs in the 5th.
        let flags = if matches!(sysnum, Sysnum::fchownat | Sysnum::name_to_handle_at) {
            Reg::Arg5
        } else {
            Reg::Arg4
        };
        return Some((translate_dir_fd_path(host, Some(flags)), None));
    }

    // PR_inotify_add_watch: translate_sysarg(tracee, SYSARG_2, ...),
    // relative to the cwd: SYSARG_1 is the inotify instance, not a dirfd.
    // IN_DONT_FOLLOW keeps the final component (SYMLINK).
    if matches!(sysnum, Sysnum::inotify_add_watch) {
        const IN_DONT_FOLLOW: u64 = 0x0200_0000;
        let flags = host.peek(false, Reg::Arg3);
        let r#type = if flags & IN_DONT_FOLLOW != 0 {
            Type::Symlink
        } else {
            Type::Regular
        };
        let path = match host.get_sysarg_path(Reg::Arg2) {
            Ok(path) => path,
            Err(status) => return Some((status, None)),
        };
        return Some((
            translate_path2(host, AT_FDCWD, &path, Reg::Arg2, r#type),
            None,
        ));
    }

    // PR_unlink: translate_unlinked_path(tracee, AT_FDCWD, SYSARG_1,
    // true, ...)
    if matches!(sysnum, Sysnum::unlink) {
        return Some(translate_unlinked(host, AT_FDCWD, Reg::Arg1, true));
    }

    // PR_mkdir: the final component is created by the kernel, translate
    // the parent only.
    if matches!(sysnum, Sysnum::mkdir) {
        return Some((translate_parent(host, AT_FDCWD, Reg::Arg1), None));
    }

    // PR_linkat: the old path (followed with AT_SYMLINK_FOLLOW), then the
    // parent of the new one.
    if matches!(sysnum, Sysnum::linkat) {
        let olddirfd = host.peek(false, Reg::Arg1) as i32;
        let newdirfd = host.peek(false, Reg::Arg3) as i32;
        let flags = host.peek(false, Reg::Arg5);

        let mut oldpath = match host.get_sysarg_path(Reg::Arg2) {
            Ok(path) => path,
            Err(status) => return Some((status, None)),
        };
        let newpath = match host.get_sysarg_path(Reg::Arg4) {
            Ok(path) => path,
            Err(status) => return Some((status, None)),
        };

        empty_path_at_cwd(host, olddirfd, &mut oldpath, Reg::Arg2, flags);

        let r#type = if flags & AT_SYMLINK_FOLLOW != 0 {
            Type::Regular
        } else {
            Type::Symlink
        };
        let status = translate_path2(host, olddirfd, &oldpath, Reg::Arg2, r#type);
        if status < 0 {
            return Some((status, None));
        }

        return Some((
            translate_path2_parent(host, newdirfd, &newpath, Reg::Arg4),
            None,
        ));
    }

    // PR_readlinkat: translate_path2(tracee, dirfd, path, SYSARG_2,
    // SYMLINK)
    if matches!(sysnum, Sysnum::readlinkat) {
        let dir_fd = host.peek(false, Reg::Arg1) as i32;
        let path = match host.get_sysarg_path(Reg::Arg2) {
            Ok(path) => path,
            Err(status) => return Some((status, None)),
        };
        return Some((
            translate_path2(host, dir_fd, &path, Reg::Arg2, Type::Symlink),
            None,
        ));
    }

    // PR_unlinkat: a directory isn't kept.
    if matches!(sysnum, Sysnum::unlinkat) {
        let dir_fd = host.peek(false, Reg::Arg1) as i32;
        let flags = host.peek(false, Reg::Arg3);
        return Some(translate_unlinked(
            host,
            dir_fd,
            Reg::Arg2,
            (flags & AT_REMOVEDIR) == 0,
        ));
    }

    // PR_mkdirat: translate the parent only.
    if matches!(sysnum, Sysnum::mkdirat) {
        let dir_fd = host.peek(false, Reg::Arg1) as i32;
        return Some((translate_parent(host, dir_fd, Reg::Arg2), None));
    }

    // PR_link and PR_rename: the first path is not followed, the second
    // one is the parent of the (new) name, or the path itself.
    if matches!(sysnum, Sysnum::link) || matches!(sysnum, Sysnum::rename) {
        let status = translate_sysarg(host, Reg::Arg1, Type::Symlink);
        if status < 0 {
            return Some((status, None));
        }
        if matches!(sysnum, Sysnum::link) {
            return Some((translate_parent(host, AT_FDCWD, Reg::Arg2), None));
        }
        return Some((translate_sysarg(host, Reg::Arg2, Type::Symlink), None));
    }

    // PR_renameat and PR_renameat2: both paths, relative to their
    // directory, are not followed.
    if matches!(sysnum, Sysnum::renameat) || matches!(sysnum, Sysnum::renameat2) {
        let olddirfd = host.peek(false, Reg::Arg1) as i32;
        let newdirfd = host.peek(false, Reg::Arg3) as i32;

        let oldpath = match host.get_sysarg_path(Reg::Arg2) {
            Ok(path) => path,
            Err(status) => return Some((status, None)),
        };
        let newpath = match host.get_sysarg_path(Reg::Arg4) {
            Ok(path) => path,
            Err(status) => return Some((status, None)),
        };

        let status = translate_path2(host, olddirfd, &oldpath, Reg::Arg2, Type::Symlink);
        if status < 0 {
            return Some((status, None));
        }
        return Some((
            translate_path2(host, newdirfd, &newpath, Reg::Arg4, Type::Symlink),
            None,
        ));
    }

    // PR_symlink: SYSARG_1 is the symlink's contents (not a path); only
    // the linkpath in SYSARG_2 is created, so translate its parent only.
    if matches!(sysnum, Sysnum::symlink) {
        return Some((translate_parent(host, AT_FDCWD, Reg::Arg2), None));
    }

    // PR_symlinkat: the same, the directory is in SYSARG_2.
    if matches!(sysnum, Sysnum::symlinkat) {
        let newdirfd = host.peek(false, Reg::Arg2) as i32;
        return Some((translate_parent(host, newdirfd, Reg::Arg3), None));
    }

    // PR_statx: the path is followed unless AT_SYMLINK_NOFOLLOW.
    if matches!(sysnum, Sysnum::statx) {
        let dir_fd = host.peek(false, Reg::Arg1) as i32;
        let flags = host.peek(false, Reg::Arg3);
        let mut path = match host.get_sysarg_path(Reg::Arg2) {
            Ok(path) => path,
            Err(status) => return Some((status, None)),
        };
        empty_path_at_cwd(host, dir_fd, &mut path, Reg::Arg2, flags);
        let r#type = if flags & AT_SYMLINK_NOFOLLOW != 0 {
            Type::Symlink
        } else {
            Type::Regular
        };
        return Some((
            translate_path2(host, dir_fd, &path, Reg::Arg2, r#type),
            None,
        ));
    }

    // PR_execve and PR_execveat: the execveat(2) of AT_FDCWD is turned
    // into execve(2), the others are not supported.
    if matches!(sysnum, Sysnum::execve) {
        return Some((host.execve_enter(), None));
    }
    if matches!(sysnum, Sysnum::execveat) {
        if host.peek(true, Reg::Arg1) as i32 != AT_FDCWD {
            host.note_error("execveat() with non-AT_FDCWD fd is not currently supported");
            return Some((-38, None));
        }
        host.set_sysnum(sysnum_rs::sysnum::Sysnum::execve as i32);
        let arg2 = host.peek(false, Reg::Arg2);
        let arg3 = host.peek(false, Reg::Arg3);
        let arg4 = host.peek(false, Reg::Arg4);
        host.poke(Reg::Arg1, arg2);
        host.poke(Reg::Arg2, arg3);
        host.poke(Reg::Arg3, arg4);
        return Some((host.execve_enter(), None));
    }

    if matches!(sysnum, Sysnum::ptrace) {
        return Some((host.ptrace_enter(), None));
    }
    if matches!(sysnum, Sysnum::wait4) || matches!(sysnum, Sysnum::waitpid) {
        return Some((host.wait_enter(), None));
    }
    if matches!(sysnum, Sysnum::brk) {
        host.brk_enter();
        return Some((0, None));
    }

    // PR_chdir and PR_fchdir: the path is translated with a trailing "."
    // so a missing or non-directory path is an error, checked with lstat,
    // then the guest directory becomes the remembered cwd.
    if matches!(sysnum, Sysnum::chdir) || matches!(sysnum, Sysnum::fchdir) {
        let (oldpath, dirfd): (Vec<u8>, i32) = if matches!(sysnum, Sysnum::chdir) {
            if host.peek(false, Reg::Arg1) == 0 {
                return Some((-14, None));
            }
            let mut path = match host.get_sysarg_path(Reg::Arg1) {
                Ok(path) => path,
                Err(status) => return Some((status, None)),
            };
            if path.is_empty() {
                return Some((-2, None));
            }
            // join_paths(2, oldpath, path, "."): the ending "." makes the
            // kernel report an error when it is not a directory.
            if path.last() != Some(&b'/') {
                path.push(b'/');
            }
            path.push(b'.');
            (path, AT_FDCWD)
        } else {
            (b".".to_vec(), host.peek(false, Reg::Arg1) as i32)
        };

        let path = match host.translate_path(dirfd, &oldpath, true) {
            Ok(path) => path,
            Err(status) => return Some((status, None)),
        };
        let mode = match host.lstat_mode(&path) {
            Ok(mode) => mode,
            Err(status) => return Some((status, None)),
        };
        // Check this directory is accessible.
        if mode & 0o100 == 0 {
            return Some((-13, None));
        }

        let mut guest_path = match host.detranslate_path(&path) {
            Ok(path) => path,
            Err(status) => return Some((status, None)),
        };
        chop_finality(&mut guest_path);
        host.set_cwd(&guest_path);
        host.void_syscall();
        return Some((0, None));
    }

    // The netlink socket emulation of bind(2) and connect(2).
    if matches!(sysnum, Sysnum::bind) || matches!(sysnum, Sysnum::connect) {
        let fd = host.peek(false, Reg::Arg1);
        if host.fake_netlink_socket(fd as i32).is_some() {
            host.connect_fake_netlink_socket(fd as i32, false);
            return Some((0, None));
        }
        let address = host.peek(false, Reg::Arg2);
        let size = host.peek(false, Reg::Arg3);
        let (status, new_address, new_size) =
            host.socketcall_enter(address, size, matches!(sysnum, Sysnum::bind));
        if status <= 0 {
            return Some((status, None));
        }
        host.poke(Reg::Arg2, new_address);
        host.poke(Reg::Arg3, new_size);
        host.note_long_bind();
        return Some((0, None));
    }

    // PR_chroot: the kernel never changes the root of a tracee, it is
    // emulated at the exit stage; chroot("/") changes nothing and only
    // tells whether the tracee may make it.
    if matches!(sysnum, Sysnum::chroot) {
        return Some((host.set_sysarg_data(b"/\0", Reg::Arg1), None));
    }

    // The namespace syscalls are pretended to succeed.
    if matches!(sysnum, Sysnum::unshare) {
        let status = host.apply_emulated_unshare();
        if status < 0 {
            return Some((status, None));
        }
        host.void_syscall();
        return Some((0, None));
    }
    if matches!(sysnum, Sysnum::setns)
        || matches!(sysnum, Sysnum::umount)
        || matches!(sysnum, Sysnum::umount2)
    {
        if matches!(sysnum, Sysnum::umount) || matches!(sysnum, Sysnum::umount2) {
            host.apply_emulated_umount();
        }
        host.void_syscall();
        return Some((0, None));
    }

    // clone(2)/clone3(2)/fork(2)/vfork(2): the namespace flags are
    // stripped (remembering CLONE_NEWNS and CLONE_NEWNET), the exit stage
    // is always needed.
    if matches!(sysnum, Sysnum::clone) {
        let flags = host.peek(false, Reg::Arg1);
        if flags & CLONE_NS_MASK != 0 {
            host.note_clone_namespaces(flags & CLONE_NEWNS != 0, flags & CLONE_NEWNET != 0);
            host.poke(Reg::Arg1, flags & !CLONE_NS_MASK);
        }
        host.force_fork_sysexit();
        return Some((0, None));
    }
    if matches!(sysnum, Sysnum::clone3) {
        let args_addr = host.peek(false, Reg::Arg1);
        if args_addr != 0 {
            if let Ok(flags) = host.peek_word(args_addr) {
                if flags & CLONE_NS_MASK != 0 {
                    host.note_clone_namespaces(flags & CLONE_NEWNS != 0, flags & CLONE_NEWNET != 0);
                    let _ = host.poke_word(args_addr, flags & !CLONE_NS_MASK);
                }
            }
        }
        host.force_fork_sysexit();
        return Some((0, None));
    }
    if matches!(sysnum, Sysnum::fork) || matches!(sysnum, Sysnum::vfork) {
        host.force_fork_sysexit();
        return Some((0, None));
    }

    if matches!(sysnum, Sysnum::mount) {
        host.apply_emulated_mount();
        host.void_syscall();
        return Some((0, None));
    }
    if matches!(sysnum, Sysnum::pivot_root) {
        host.apply_emulated_pivot_root();
        host.void_syscall();
        return Some((0, None));
    }

    // The file-descriptor based mount API has no emulation: report it as
    // missing like old kernels do.
    if matches!(
        sysnum,
        Sysnum::fsopen
            | Sysnum::fsconfig
            | Sysnum::fsmount
            | Sysnum::fspick
            | Sysnum::move_mount
            | Sysnum::mount_setattr
            | Sysnum::open_tree_attr
    ) {
        return Some((-38, None));
    }

    // PR_open_tree: a cloned tree is only good for move_mount(2), which is
    // missing too; without OPEN_TREE_CLONE the path is translated like an
    // O_PATH open.
    if matches!(sysnum, Sysnum::open_tree) {
        let dirfd = host.peek(false, Reg::Arg1) as i32;
        let flags = host.peek(false, Reg::Arg3);
        if flags & OPEN_TREE_CLONE != 0 {
            return Some((-38, None));
        }
        let mut path = match host.get_sysarg_path(Reg::Arg2) {
            Ok(path) => path,
            Err(status) => return Some((status, None)),
        };
        empty_path_at_cwd(host, dirfd, &mut path, Reg::Arg2, flags);
        let r#type = if flags & AT_SYMLINK_NOFOLLOW != 0 {
            Type::Symlink
        } else {
            Type::Regular
        };
        return Some((translate_path2(host, dirfd, &path, Reg::Arg2, r#type), None));
    }

    // PR_open: the path is translated with the open flags, and an auxv
    // open of the tracee's own program asks the exit stage.
    if matches!(sysnum, Sysnum::open) {
        let flags = host.peek(false, Reg::Arg2);
        let path = match host.get_sysarg_path(Reg::Arg1) {
            Ok(path) => path,
            Err(status) => return Some((status, None)),
        };
        host.note_auxv_open(&path);
        let remember = host.is_open_path(flags);
        let status = host.translate_open_path(AT_FDCWD, &path, Reg::Arg1, flags, remember);
        if status >= 0 {
            host.maybe_redirect_userns_file(Reg::Arg1, flags);
        }
        return Some((status, None));
    }

    // PR_openat2 is rewritten into openat(2): the open flags live in the
    // open_how struct, moved into SYSARG_3, and the resolve flags are
    // dropped (RESOLVE_IN_ROOT is applied right here).
    if matches!(sysnum, Sysnum::openat2) {
        let how_size = host.peek(false, Reg::Arg4).min(24) as usize;
        let how_addr = host.peek(false, Reg::Arg3);
        let how = match host.read_data(how_addr, how_size) {
            Ok(how) => how,
            Err(status) => return Some((status, None)),
        };
        let read_word = |offset: usize| -> u64 {
            let mut word = [0u8; 8];
            let end = (offset + 8).min(how.len());
            if offset < end {
                word[..end - offset].copy_from_slice(&how[offset..end]);
            }
            u64::from_le_bytes(word)
        };
        let flags = read_word(0);
        let mode = read_word(8);
        let resolve = read_word(16);
        host.set_sysnum(sysnum_rs::sysnum::Sysnum::openat as i32);
        host.poke(Reg::Arg3, flags);
        host.poke(Reg::Arg4, mode);
        let status = host.resolve_openat2_in_root(flags, resolve);
        if status < 0 {
            return Some((status, None));
        }
        // Fall through to the openat handling, remembering that it is
        // opening with openat2.
        let dirfd = host.peek(false, Reg::Arg1) as i32;
        let path = match host.get_sysarg_path(Reg::Arg2) {
            Ok(path) => path,
            Err(status) => return Some((status, None)),
        };
        host.note_auxv_open(&path);
        let status = host.translate_open_path(dirfd, &path, Reg::Arg2, flags, true);
        if status >= 0 {
            host.maybe_redirect_userns_file(Reg::Arg2, flags);
        }
        return Some((status, None));
    }

    if matches!(sysnum, Sysnum::openat) {
        let dirfd = host.peek(false, Reg::Arg1) as i32;
        let flags = host.peek(false, Reg::Arg3);
        let remember = host.take_opening_with_openat2(flags);
        let path = match host.get_sysarg_path(Reg::Arg2) {
            Ok(path) => path,
            Err(status) => return Some((status, None)),
        };
        host.note_auxv_open(&path);
        let status = host.translate_open_path(dirfd, &path, Reg::Arg2, flags, remember);
        if status >= 0 {
            host.maybe_redirect_userns_file(Reg::Arg2, flags);
        }
        return Some((status, None));
    }

    // PR_prctl: the dumpable flag is hidden, a seccomp filter is refused
    // when the kernel lacks the ptrace event, no_new_privs is answered by
    // PRoot, and the auxv and no_new_privs exits are observed.
    if matches!(sysnum, Sysnum::prctl) {
        let option = host.peek(false, Reg::Arg1);
        if option == PR_SET_DUMPABLE {
            host.void_syscall();
        }
        if option == PR_SET_SECCOMP
            && host.peek(false, Reg::Arg2) == SECCOMP_MODE_FILTER
            && !host.seccomp_ptrace_event_is_supported()
        {
            host.poke(Reg::Result, (-1i64) as u64);
            host.set_sysnum(syscall_rs::PR_VOID);
        }
        if option == PR_GET_NO_NEW_PRIVS {
            host.poke(Reg::Result, host.no_new_privs() as u64);
            host.set_sysnum(syscall_rs::PR_VOID);
        }
        if option == PR_GET_AUXV {
            host.request_sysexit();
        }
        if option == PR_SET_NO_NEW_PRIVS {
            host.set_no_new_privs_pending(true);
            host.request_sysexit();
        }
        return Some((0, None));
    }

    // PR_ioctl: a rewritten request is given its original value back at
    // the exit stage, and the EACCES of FICLONE is remapped there.
    if matches!(sysnum, Sysnum::ioctl) {
        let cmd = host.peek(false, Reg::Arg2);
        let arg = host.peek(false, Reg::Arg3);
        let before = cmd;

        // SIOCGIFINDEX: Android often denies it with EACCES for real
        // interfaces, so the index is resolved in the tracer instead.
        const SIOCGIFINDEX: u64 = 0x8933;
        if cmd == SIOCGIFINDEX && host.maybe_fake_siocgifindex(cmd, arg) {
            host.poke(Reg::Result, 0);
            host.set_sysnum(syscall_rs::PR_VOID);
            return Some((0, None));
        }

        // Using literal values because the Termux build system patches
        // TCSAFLUSH: the requests the Android kernel doesn't take.
        #[cfg(target_os = "android")]
        {
            let request = android_termios_request(cmd);
            if request != cmd {
                host.poke(Reg::Arg2, request);
            }
        }

        if cmd == _IOW(0x94, 9, 4) {
            host.request_sysexit();
        }
        if host.peek(false, Reg::Arg2) != before {
            host.request_sysexit();
        }
        return Some((0, None));
    }

    // PR_setrlimit and PR_prlimit64: only a new stack limit needs the
    // exit stage.
    if matches!(sysnum, Sysnum::setrlimit) || matches!(sysnum, Sysnum::prlimit64) {
        let sysarg = if matches!(sysnum, Sysnum::prlimit64) {
            Reg::Arg2
        } else {
            Reg::Arg1
        };
        let limit = host.peek(false, sysarg);
        let value_reg = match sysarg {
            Reg::Arg1 => Reg::Arg2,
            _ => Reg::Arg3,
        };
        if limit == RLIMIT_STACK && host.peek(false, value_reg) != 0 {
            host.request_sysexit();
        }
        return Some((0, None));
    }

    // PR_memfd_create: the memfds of JIT code, of php's lock and of
    // apk-tools' executables are denied, the program falls back.
    if matches!(sysnum, Sysnum::memfd_create) {
        let address = host.peek(false, Reg::Arg1);
        let mut status = 0;
        if let Ok(name) = host.read_string(address, 20) {
            if name.starts_with(JIT_CODE_PREFIX) {
                status = -13;
            }
            if name == OPCACHE_LOCK {
                status = -13;
            }
            if name.starts_with(APK_EXEC_PREFIX) {
                status = -13;
            }
        }
        return Some((status, None));
    }

    // PR_close: stop tracking the descriptor's path, netlink socket and
    // auxv file.
    if matches!(sysnum, Sysnum::close) {
        let fd = host.peek(false, Reg::Arg1) as i32;
        host.forget_closed_fd_paths_for_fd(fd);
        host.forget_auxv_fd(fd);
        return Some((0, None));
    }

    // The host handles the others.
    None
}

/// Port of `translate_path2_parent()`: translate `path` without touching
/// its final component, then write it back at `reg`.
fn translate_path2_parent<H: EnterHost>(host: &mut H, dir_fd: i32, path: &[u8], reg: Reg) -> i32 {
    // Special case where the argument was NULL.
    if path.is_empty() {
        return 0;
    }

    if path.ends_with(b"/") {
        return translate_path2(host, dir_fd, path, reg, Type::Symlink);
    }

    let last_slash = path.iter().rposition(|&byte| byte == b'/');
    let (parent, leaf): (&[u8], &[u8]) = match last_slash {
        None => (b".", path),
        Some(0) => (b"/", &path[1..]),
        Some(index) => {
            if index >= PATH_MAX {
                return -ENAMETOOLONG;
            }
            (&path[..index], &path[index + 1..])
        }
    };

    if leaf.is_empty() || leaf == b"." || leaf == b".." {
        return translate_path2(host, dir_fd, path, reg, Type::Symlink);
    }

    let translated_parent = match host.translate_path(dir_fd, parent, true) {
        Ok(translated_parent) => translated_parent,
        Err(status) => return status,
    };

    let mut translated_path = translated_parent;
    if !translated_path.ends_with(b"/") {
        translated_path.push(b'/');
    }
    translated_path.extend_from_slice(leaf);

    match host.set_sysarg_path(&translated_path, reg) {
        Ok(()) => 0,
        Err(status) => status,
    }
}

/// The `PR_mkdir`/`PR_mkdirat`/`PR_link`/`PR_symlink`/`PR_symlinkat` case:
/// read the path and translate its parent.
fn translate_parent<H: EnterHost>(host: &mut H, dir_fd: i32, reg: Reg) -> i32 {
    let path = match host.get_sysarg_path(reg) {
        Ok(path) => path,
        Err(status) => return status,
    };
    translate_path2_parent(host, dir_fd, &path, reg)
}

/// Port of `translate_unlinked_path()`: translate the path of unlink(2) or
/// unlinkat(2), and when `keep` allows it, the host and guest paths of the
/// file to keep for `keep_bound_file()`.
fn translate_unlinked<H: EnterHost>(
    host: &mut H,
    dir_fd: i32,
    reg: Reg,
    keep: bool,
) -> (i32, Option<UnlinkedPaths>) {
    let user_path = match host.get_sysarg_path(reg) {
        Ok(path) => path,
        Err(status) => return (status, None),
    };

    // Bind mounts are rare, unlinks are not: look for a binding to the
    // file only once the guest made one. The bindings of the command
    // line are left out until then.
    if !keep || !host.bind_mount_emulated() || user_path.is_empty() {
        return (
            translate_path2(host, dir_fd, &user_path, reg, Type::Symlink),
            None,
        );
    }

    let (host_path, guest_path) = match host.translate_path_guest(dir_fd, &user_path, false) {
        Ok(paths) => paths,
        Err(status) => return (status, None),
    };

    match host.set_sysarg_path(&host_path, reg) {
        Ok(()) => (0, Some((host_path, guest_path))),
        Err(status) => (status, None),
    }
}

/// Port of `translate_sysarg(Tracee *tracee, Reg reg, Type type)`: translate
/// the path argument `reg` relative to the current working directory.
fn translate_sysarg<H: EnterHost>(host: &mut H, reg: Reg, r#type: Type) -> i32 {
    let path = match host.get_sysarg_path(reg) {
        Ok(path) => path,
        Err(status) => return status,
    };

    translate_path2(host, AT_FDCWD, &path, reg, r#type)
}

/// Port of `translate_path2(Tracee *tracee, int dir_fd, char path[PATH_MAX],
/// Reg reg, Type type)`: translate `path`, relative to `dir_fd`, and write
/// the result back at `reg`.
fn translate_path2<H: EnterHost>(
    host: &mut H,
    dir_fd: i32,
    path: &[u8],
    reg: Reg,
    r#type: Type,
) -> i32 {
    // Special case where the argument was NULL.
    if path.is_empty() {
        return 0;
    }

    let new_path = match host.translate_path(dir_fd, path, r#type != Type::Symlink) {
        Ok(new_path) => new_path,
        Err(status) => return status,
    };

    match host.set_sysarg_path(&new_path, reg) {
        Ok(()) => 0,
        Err(status) => status,
    }
}

/// Port of `empty_path_at_cwd()`: with AT_EMPTY_PATH in `flags`, an empty
/// path makes the kernel act on `dir_fd` itself, that is on the current
/// working directory when `dir_fd` is AT_FDCWD. The tracee's actual cwd is
/// still the host directory PRoot was launched from (the guest one is only
/// emulated), so `path` is replaced with "." in that case. A NULL pointer,
/// which get_sysarg_path() also reports as an empty path, is left as is for
/// the kernel to reject.
fn empty_path_at_cwd(
    regs: &dyn SyscallRegs,
    dir_fd: i32,
    path: &mut Vec<u8>,
    reg: Reg,
    flags: u64,
) {
    let flags = flags as u32 as u64;
    if path.is_empty()
        && dir_fd == AT_FDCWD
        && (flags & AT_EMPTY_PATH) != 0
        && regs.peek(false, reg) != 0
    {
        *path = b".".to_vec();
    }
}

/// Port of the `PR_fchmodat` ... `PR_mknodat` and `PR_fchownat` ...
/// `PR_name_to_handle_at` cases: translate the path argument 2, relative to
/// the directory of argument 1. `flags_reg` is where the flags are, when the
/// syscall has some.
fn translate_dir_fd_path<H: EnterHost>(host: &mut H, flags_reg: Option<Reg>) -> i32 {
    let dir_fd = host.peek(false, Reg::Arg1) as i32;

    let mut path = match host.get_sysarg_path(Reg::Arg2) {
        Ok(path) => path,
        Err(status) => return status,
    };

    let mut r#type = Type::Regular;
    if let Some(flags_reg) = flags_reg {
        let flags = host.peek(false, flags_reg);
        empty_path_at_cwd(host, dir_fd, &mut path, Reg::Arg2, flags);
        if flags & AT_SYMLINK_NOFOLLOW != 0 {
            r#type = Type::Symlink;
        }
    }

    translate_path2(host, dir_fd, &path, Reg::Arg2, r#type)
}

/// The common tail of `accept(2)`/`accept4(2)`/`getsockname(2)`/
/// `getpeername(2)`: the size argument is both an input (the maximum) and an
/// output (the actual size), so the exit stage is given the maximum in the
/// 6th argument, which the kernel leaves alone.
fn remember_sockaddr_size<H: EnterHost>(host: &mut H, forced_errno: i32) -> i32 {
    // PEEK_WORD(peek_reg(ORIGINAL, SYSARG_3), special ? -EINVAL : 0): the
    // size is at the address of the 3rd argument, not the address itself.
    let address = host.peek(true, Reg::Arg3);
    match host.peek_word(address) {
        Ok(size) => {
            host.poke(Reg::Arg6, size);
            0
        }
        Err(status) => {
            if forced_errno != 0 {
                forced_errno
            } else {
                status
            }
        }
    }
}

/// `chop_finality(path)`: remove the trailing "/" or "/.", "/" and "/."
/// becoming "/" (a name that merely ends with a dot is left as is).
fn chop_finality(path: &mut Vec<u8>) {
    let length = path.len();
    if length >= 2 && path[length - 2] == b'/' && path[length - 1] == b'.' {
        path.truncate(if length > 2 { length - 2 } else { 1 });
    } else if length > 1 && path[length - 1] == b'/' {
        path.pop();
    }
}

/// The C `_IOW(type, nr, size)`.
#[allow(non_snake_case)]
const fn _IOW(r#type: u64, nr: u64, size: u64) -> u64 {
    (1 << 30) | (r#type << 8) | nr | (size << 16)
}

/// `TCGETS` (`asm-generic/termbits.h`).
pub const TCGETS: u64 = 0x5401;
/// `TCSETS`.
pub const TCSETS: u64 = 0x5402;
/// `TCSETSW`.
pub const TCSETSW: u64 = 0x5403;
/// `TCGETS2` (`_IOR('T', 0x2A, struct termios2)`).
pub const TCGETS2: u64 = 0x802C_542A;
/// `TCSETS2` (`_IOW('T', 0x2B, struct termios2)`).
pub const TCSETS2: u64 = 0x402C_542B;
/// `TCSETSW2`.
pub const TCSETSW2: u64 = 0x402C_542C;
/// `TCSETSF2`.
pub const TCSETSF2: u64 = 0x402C_542D;
/// `TCSANOW`.
pub const TCSANOW: u64 = 0;
/// `TCSAFLUSH`.
pub const TCSAFLUSH: u64 = 2;

/// The termios request the Android kernel takes, from the one the guest
/// asked for (the C's `#ifdef __ANDROID__` block of the ioctl case): the
/// newer `termios2` requests become their legacy form, and `TCSETS` with
/// `TCSAFLUSH` is flushed by the kernel anyway, so it becomes `TCSANOW`.
pub fn android_termios_request(request: u64) -> u64 {
    if request == TCSETS + TCSAFLUSH {
        return TCSETS + TCSANOW;
    }
    match request {
        TCGETS2 => TCGETS,
        TCSETS2 => TCSETS,
        TCSETSW2 => TCSETSW,
        TCSETSF2 => TCSETS,
        request => request,
    }
}

/// The index of a register in the C's `regs[]`, for the hosts that peek
/// registers by index: `SYSARG_NUM` is 0, `SYSARG_1` to `SYSARG_6` follow,
/// then `SYSARG_RESULT`, the stack pointer and the instruction pointer.
pub const fn reg_index(reg: Reg) -> usize {
    match reg {
        Reg::Num => 0,
        Reg::Arg1 => 1,
        Reg::Arg2 => 2,
        Reg::Arg3 => 3,
        Reg::Arg4 => 4,
        Reg::Arg5 => 5,
        Reg::Arg6 => 6,
        Reg::Result => 7,
        Reg::StackPointer => 8,
        Reg::InstructionPointer => 9,
    }
}
