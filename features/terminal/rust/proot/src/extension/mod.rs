//! Port of `extension/extension.c` (dispatch part).
//!
//! TASK AS OF THIS BLOCK: the extension registry and its event dispatch are not
//! ported yet; only the hooks used by the path layer and `tracee.c` exist.
//! shortcut: extensions are never inherited and no event is ever dispatched, so
//! `--link2symlink` and the other extensions do nothing yet; upgrade when
//! `extension/extension.c` and `extension/*/*.c` are ported.

use std::os::raw::c_int;

use crate::compat::Word;
use crate::path::canon::HostPathAccess;
use crate::tracee::Tracee;

/// The events `extension.c` dispatches to the extensions.
#[allow(dead_code)]
pub enum Event<'a> {
    /// `NEW_STATUS`.
    NewStatus(c_int),
    /// `HOST_PATH`.
    HostPath {
        path: &'a mut Vec<u8>,
        access: &'a mut HostPathAccess,
    },
    /// `SYMLINK_DEREFERENCED`.
    SymlinkDereferenced {
        host_path: &'a [u8],
        guest_path: &'a [u8],
    },
    /// `PRINT_USAGE` (`-h`).
    PrintUsage(bool),
    /// `PRINT_CONFIG`.
    PrintConfig,
    /// `SYSCALL_CHAINED_ENTER`.
    SyscallChainedEnter,
    /// `SYSCALL_CHAINED_EXIT`.
    SyscallChainedExit,
    /// `STATX_SYSCALL`.
    StatxSyscall(&'a mut crate::syscall::statx::StatxSyscallState),
    /// `EXECVE_PROC_EXE`.
    ExecveProcExe(&'a mut crate::execve::ExecveProcExeState),
    /// Any other event, not dispatched yet.
    Other(Word),
}

/// `notify_extensions()`: notify the extensions of `tracee` about `event`.
#[allow(unused_variables)]
pub fn notify_extensions(tracee: &mut Tracee, event: Event) -> c_int {
    0
}

/// `inherit_extensions()`: make `child` inherit the extensions of `parent`.
#[allow(unused_variables)]
pub fn inherit_extensions(child: &mut Tracee, parent: &mut Tracee, clone_flags: Word) {}

/// The callbacks an extension registers, by their C name.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Callback {
    Kompat,
    FakeId0,
    Link2Symlink,
    AshmemMemfd,
    Sysvipc,
    FixSymlinkSize,
    HiddenFiles,
    PortSwitch,
    Mountinfo,
}

/// `initialize_extension()`: register `callback` for `tracee`.
///
/// shortcut: extensions are not ported yet, so nothing is registered and
/// every extension option is accepted without effect; upgrade with
/// `extension/extension.c`.
pub fn initialize_extension(
    _tracee: &mut Tracee,
    _callback: Callback,
    _value: Option<&[u8]>,
) -> c_int {
    0
}

/// `get_extension()`: the extension registered for `callback`, if any.
pub fn get_extension(_tracee: &mut Tracee, _callback: Callback) -> *mut std::ffi::c_void {
    std::ptr::null_mut()
}

/// `initialize_extension()` discards the value; expose it for the CLI.
pub fn initialize_extension_with_value(
    tracee: &mut Tracee,
    callback: Callback,
    value: Option<&[u8]>,
) -> c_int {
    initialize_extension(tracee, callback, value)
}
