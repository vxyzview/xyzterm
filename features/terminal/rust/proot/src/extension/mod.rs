//! Port of `extension/extension.c`: the extension registry and the events
//! dispatched to it.
//!
//! Extensions are talloc-allocated `Extension` nodes threaded through the
//! intrusive list `Tracee::extensions`; their `config` is a talloc context
//! owned by (or referenced from) the extension, exactly like the C code.

#![allow(dead_code)]

use std::os::raw::c_int;

use crate::compat::Word;
use crate::path::canon::HostPathAccess;
use crate::sysnum::{Sysnum, PR_void};
use crate::talloc::{self, Ctx};
use crate::tracee::Tracee;

pub mod ashmem_memfd;
pub mod sysvipc;
pub mod fake_id0;
pub mod fix_symlink_size;
pub mod hidden_files;
pub mod kompat;
pub mod link2symlink;
pub mod mountinfo;
pub mod port_switch;

/// One entry of an extension's syscall filter (`FilteredSysnum` in
/// `syscall/seccomp.h`).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct FilteredSysnum {
    pub value: Sysnum,
    pub flags: Word,
}

/// `FILTERED_SYSNUM_END`.
pub const FILTERED_SYSNUM_END: FilteredSysnum = FilteredSysnum {
    value: PR_void,
    flags: 0,
};

/// `FILTER_SYSEXIT`: handle this syscall at both stages.
pub const FILTER_SYSEXIT: Word = 1 << 0;

/// `CLONE_RECONF`: `clone_flags` value used for a configuration change.
pub const CLONE_RECONF: Word = !0;

/// The C `ExtensionEvent` values.
#[allow(dead_code)]
pub enum Event {
    GuestPath {
        base: *mut Vec<u8>,
        user_path: *const u8,
        user_path_len: usize,
    },
    HostPath {
        path: *mut Vec<u8>,
        access: *mut HostPathAccess,
    },
    SymlinkDereferenced {
        host_path: *const Vec<u8>,
        guest_path: *mut Vec<u8>,
    },
    TranslatedPath {
        path: *mut Vec<u8>,
    },
    SyscallEnterStart,
    SyscallEnterEnd(c_int),
    SyscallExitStart,
    SyscallExitEnd,
    NewStatus(c_int),
    InheritParent {
        child: *mut Tracee,
        clone_flags: Word,
    },
    InheritChild {
        parent: *mut Extension,
        clone_flags: Word,
    },
    SyscallChainedEnter,
    SyscallChainedExit,
    Initialization(Option<Vec<u8>>),
    Removed,
    PrintConfig,
    PrintUsage(bool),
    SigsysOcc,
    Link2SymlinkRename {
        original: *mut Vec<u8>,
        new: *mut Vec<u8>,
    },
    Link2SymlinkUnlink {
        path: *mut Vec<u8>,
    },
    StatxSyscall(*mut crate::syscall::statx::StatxSyscallState),
    ReadlinkProcFd(*mut ReadlinkProcFdState),
    ExecveProcExe(*mut crate::execve::ExecveProcExeState),
    Other(Word),
}

/// `struct readlink_proc_fd_state` of `path/proc.h`.
#[repr(C)]
pub struct ReadlinkProcFdState {
    pub pid: i32,
    pub fd: c_int,
    /// `PATH_MAX`-byte host path buffer owned by the caller.
    pub host_path: *mut std::os::raw::c_char,
    pub substituted: bool,
}

/// One extension node (`struct extension`).
#[repr(C)]
pub struct Extension {
    pub callback: Callback,
    pub config: Ctx,
    pub filtered_sysnums: *const FilteredSysnum,
    pub nb_filtered_sysnums: usize,
    pub tracee: *mut Tracee,
    pub list: *mut Extensions,
    pub next: *mut Extension,
    pub prev: *mut Extension,
}

/// `struct extensions`: the head of the list.
#[repr(C)]
pub struct Extensions {
    pub head: *mut Extension,
}

unsafe fn unlink(extension: *mut Extension) {
    let list = (*extension).list;
    if list.is_null() {
        return;
    }
    let prev = (*extension).prev;
    let next = (*extension).next;
    if prev.is_null() {
        (*list).head = next;
    } else {
        (*prev).next = next;
    }
    if !next.is_null() {
        (*next).prev = prev;
    }
    (*extension).next = std::ptr::null_mut();
    (*extension).prev = std::ptr::null_mut();
}

/// `remove_extension()`: unlink the extension, tell it it is removed, and
/// clear its storage. Called by talloc.
unsafe fn remove_extension(context: Ctx) -> c_int {
    let extension = context as *mut Extension;
    if extension.is_null() {
        return 0;
    }
    unlink(extension);
    let mut event = Event::Removed;
    let _ = dispatch(&mut *extension, &mut event);
    std::ptr::write_bytes(extension, 0, 1);
    0
}

/// `new_extension()`: allocate and link an extension for `tracee`.
unsafe fn new_extension(tracee: *mut Tracee, callback: Callback) -> *mut Extension {
    let tracee_ref = &mut *tracee;
    if tracee_ref.extensions.is_null() {
        let head = talloc::talloc_zero_size(tracee as Ctx, std::mem::size_of::<Extensions>())
            as *mut Extensions;
        if head.is_null() {
            return std::ptr::null_mut();
        }
        tracee_ref.extensions = head;
    }

    let extension = talloc::talloc_zero_size(
        tracee_ref.extensions as Ctx,
        std::mem::size_of::<Extension>(),
    ) as *mut Extension;
    if extension.is_null() {
        return std::ptr::null_mut();
    }

    (*extension).callback = callback;
    (*extension).config = std::ptr::null_mut();
    (*extension).filtered_sysnums = std::ptr::null();
    (*extension).nb_filtered_sysnums = 0;
    (*extension).tracee = tracee;
    (*extension).list = tracee_ref.extensions;

    let head = (*tracee_ref.extensions).head;
    (*extension).prev = std::ptr::null_mut();
    (*extension).next = head;
    if !head.is_null() {
        (*head).prev = extension;
    }
    (*tracee_ref.extensions).head = extension;

    talloc::talloc_set_destructor(extension as Ctx, remove_extension);
    extension
}

/// `get_extension()`: the extension registered for `callback`, if any.
pub fn get_extension(tracee: &Tracee, callback: Callback) -> *mut Extension {
    if tracee.extensions.is_null() {
        return std::ptr::null_mut();
    }
    let mut extension = unsafe { (*tracee.extensions).head };
    while !extension.is_null() {
        if unsafe { (*extension).callback == callback } {
            return extension;
        }
        extension = unsafe { (*extension).next };
    }
    std::ptr::null_mut()
}

/// The typed configuration of an extension.
///
/// # Safety
/// `config` must point to a live value of type `T` allocated under the
/// extension.
pub unsafe fn config<T>(extension: &Extension) -> *mut T {
    extension.config as *mut T
}

/// The tracee owning `extension`.
///
/// # Safety
/// The extension must be linked to a live tracee.
pub unsafe fn tracee<'a>(extension: &Extension) -> &'a mut Tracee {
    &mut *extension.tracee
}

/// `initialize_extension()`: register `callback` for `tracee`.
pub fn initialize_extension(
    tracee: &mut Tracee,
    callback: Callback,
    value: Option<&[u8]>,
) -> c_int {
    let extension = unsafe {
        new_extension(
            tracee as *mut Tracee,
            callback,
        )
    };
    if extension.is_null() {
        return -libc::ENOMEM;
    }

    let mut event = Event::Initialization(value.map(|value| value.to_vec()));
    let status = unsafe { dispatch(&mut *extension, &mut event) };
    if status < 0 {
        unsafe { talloc::talloc_free(extension as Ctx) };
    }
    status
}

/// `initialize_extension()` discards the value; expose it for the CLI.
pub fn initialize_extension_with_value(
    tracee: &mut Tracee,
    callback: Callback,
    value: Option<&[u8]>,
) -> c_int {
    initialize_extension(tracee, callback, value)
}

/// `notify_extensions()`: notify every extension of `tracee`.
pub fn notify_extensions(tracee: &mut Tracee, mut event: Event) -> c_int {
    if tracee.extensions.is_null() {
        return 0;
    }
    let mut extension = unsafe { (*tracee.extensions).head };
    while !extension.is_null() {
        let next = unsafe { (*extension).next };
        let status = unsafe { dispatch(&mut *extension, &mut event) };
        if status != 0 {
            return status;
        }
        extension = next;
    }
    0
}

/// `inherit_extensions()`: make `child` inherit the extensions of `parent`.
pub fn inherit_extensions(child: &mut Tracee, parent: &mut Tracee, clone_flags: Word) {
    if parent.extensions.is_null() {
        return;
    }
    let mut parent_extension = unsafe { (*parent.extensions).head };
    while !parent_extension.is_null() {
        let callback = unsafe { (*parent_extension).callback };
        let mut event = Event::InheritParent {
            child: child as *mut Tracee,
            clone_flags,
        };
        let status = unsafe {
            dispatch(
                &mut *parent_extension,
                &mut event,
            )
        };
        if status >= 0 {
            let child_extension =
                unsafe { new_extension(child as *mut Tracee, callback) };
            if !child_extension.is_null() {
                if status == 0 {
                    if !unsafe { (*parent_extension).config.is_null() } {
                        unsafe {
                            talloc::talloc_reference(
                                child_extension as Ctx,
                                (*parent_extension).config,
                            )
                        };
                    }
                } else {
                    let mut event = Event::InheritChild {
                        parent: parent_extension,
                        clone_flags,
                    };
                    let _ = unsafe {
                        dispatch(
                            &mut *child_extension,
                            &mut event,
                        )
                    };
                }
                unsafe {
                    (*child_extension).filtered_sysnums =
                        (*parent_extension).filtered_sysnums;
                    (*child_extension).nb_filtered_sysnums =
                        (*parent_extension).nb_filtered_sysnums;
                }
            }
        }
        parent_extension = unsafe { (*parent_extension).next };
    }
}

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

/// Dispatch `event` to one extension.
unsafe fn dispatch(extension: &mut Extension, event: &mut Event) -> c_int {
    match extension.callback {
        Callback::AshmemMemfd => ashmem_memfd::callback(extension, event),
        Callback::FakeId0 => fake_id0::callback(extension, event),
        Callback::Kompat => kompat::callback(extension, event),
        Callback::FixSymlinkSize => fix_symlink_size::callback(extension, event),
        Callback::HiddenFiles => hidden_files::callback(extension, event),
        Callback::Mountinfo => mountinfo::callback(extension, event),
        Callback::PortSwitch => port_switch::callback(extension, event),
        // The remaining extensions are ported in a later unit; they behave
        // as no-ops until then.
        Callback::Link2Symlink => link2symlink::callback(extension, event),
        Callback::Sysvipc => sysvipc::callback(extension, event),
    }
}
