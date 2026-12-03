//! Port of `extension/ashmem_memfd/ashmem_memfd.c`: create an ashmem device
//! when `memfd_create(2)` is unavailable, and report the ashmem size through
//! `fstat(2)`.

#![allow(dead_code)]

use std::os::raw::{c_char, c_int};

use crate::chain::register_chained_syscall;
use crate::compat::{PTRACE_SYSCALL, Word};
use crate::extension::{config, tracee, Event, Extension, FilteredSysnum, FILTERED_SYSNUM_END};
use crate::mem::{peek_word, poke_word};
use crate::path::readlink_proc_pid_fd;
use crate::reg::{peek_reg, poke_reg, RegVersion, SYSARG_1, SYSARG_2, SYSARG_3, SYSARG_4, SYSARG_RESULT};
use crate::syscall::syscall::set_sysarg_data;
use crate::sysnum::{get_sysnum, set_sysnum, PR_fstat, PR_fstatat64, PR_ftruncate, PR_ftruncate64, PR_ioctl, PR_memfd_create, PR_openat};
use crate::tracee::Tracee;

#[repr(i32)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ChainState {
    Idle = 0,
    StatEntered,
    StatChainedIoctl,
}

#[repr(C)]
pub struct AshmemMemfdState {
    pub memfd_supported: bool,
    pub chain_state: ChainState,
    pub fd: c_int,
    pub addr: Word,
}

/// `ASHMEM_SET_SIZE` and `ASHMEM_GET_SIZE` from `linux/ashmem.h`.
const ASHMEM_SET_SIZE: Word = if cfg!(target_pointer_width = "64") {
    0x4008_7703
} else {
    0x4004_7703
};
const ASHMEM_GET_SIZE: Word = 0x7704;
const MFD_CLOEXEC: u32 = 1;

/// The syscalls this extension filters.
pub static FILTERED_SYSNUMS: [FilteredSysnum; 4] = [
    FilteredSysnum { value: PR_memfd_create, flags: 0 },
    FilteredSysnum { value: PR_ftruncate, flags: 0 },
    FilteredSysnum { value: PR_fstat, flags: 0 },
    FILTERED_SYSNUM_END,
];

/// `detect_memfd_support()`.
fn detect_memfd_support() -> bool {
    if let Some(value) = std::env::var_os("PROOT_ASSUME_MEMFD_UNSUPPORTED") {
        if value == "1" {
            return false;
        }
        if value == "0" {
            return true;
        }
    }

    let mut pipe = [0; 2];
    if unsafe { libc::pipe(pipe.as_mut_ptr()) } < 0 {
        return false;
    }

    let pid = unsafe { libc::fork() };
    if pid < 0 {
        unsafe {
            libc::close(pipe[0]);
            libc::close(pipe[1]);
        }
        return false;
    }

    if pid == 0 {
        // Child: close the readable end and attempt creating a memfd.
        unsafe {
            libc::close(pipe[0]);
            libc::signal(libc::SIGSYS, libc::SIG_DFL);
            let name = b"support_probe\0";
            let memfd = libc::syscall(
                libc::SYS_memfd_create,
                name.as_ptr() as *const c_char,
                0,
            ) as c_int;
            if memfd >= 0 {
                let byte = [1u8];
                libc::write(pipe[1], byte.as_ptr() as *const libc::c_void, 1);
                libc::close(memfd);
            }
            libc::close(pipe[1]);
            libc::_exit(0);
        }
    }

    // Parent.
    unsafe {
        libc::close(pipe[1]);
        let mut reply = [0u8; 1];
        libc::read(pipe[0], reply.as_mut_ptr() as *mut libc::c_void, 1);
        libc::close(pipe[0]);
        reply[0] == 1
    }
}

/// `is_ashmem_fd()`.
fn is_ashmem_fd(tracee: &Tracee, fd: c_int) -> bool {
    let mut path = Vec::with_capacity(crate::compat::PATH_MAX);
    if readlink_proc_pid_fd(tracee.pid, fd, &mut path) < 0 {
        return false;
    }
    path == b"/dev/ashmem"
}

/// `ashmem_memfd_handle_stat()`.
unsafe fn handle_stat(extension: &Extension, tracee: &mut Tracee, fd: c_int, stat_reg: crate::reg::Reg) {
    if is_ashmem_fd(tracee, fd) {
        let state = &mut *config::<AshmemMemfdState>(extension);
        state.chain_state = ChainState::StatEntered;
        state.fd = fd;
        state.addr = peek_reg(tracee, RegVersion::Current, stat_reg)
            + std::mem::offset_of!(libc::stat, st_size) as Word;
        tracee.restart_how = PTRACE_SYSCALL as c_int;
    }
}

/// `ashmem_memfd_handle_memfd_create()`.
unsafe fn handle_memfd_create(
    extension: &Extension,
    tracee: &mut Tracee,
    from_sigsys: bool,
) -> c_int {
    let state = &mut *config::<AshmemMemfdState>(extension);
    if !state.memfd_supported {
        let flags = peek_reg(tracee, RegVersion::Current, SYSARG_2);
        set_sysnum(tracee, PR_openat);
        let _ = set_sysarg_data(tracee, b"/dev/ashmem\0", SYSARG_2);
        poke_reg(tracee, SYSARG_1, crate::path::AT_FDCWD as Word);
        poke_reg(
            tracee,
            SYSARG_3,
            (libc::O_RDWR | if flags & MFD_CLOEXEC as Word != 0 { libc::O_CLOEXEC } else { 0 })
                as Word,
        );
        poke_reg(tracee, SYSARG_4, 0);
        if from_sigsys {
            crate::seccomp::restart_syscall_after_seccomp(tracee);
            // Skip further processing from the SIGSYS handler.
            return 2;
        }
    }
    0
}

/// `ashmem_memfd_handle_syscall()`.
unsafe fn handle_syscall(extension: &Extension, tracee: &mut Tracee) {
    match get_sysnum(tracee, RegVersion::Current) {
        PR_memfd_create => {
            let _ = handle_memfd_create(extension, tracee, false);
        }
        PR_ftruncate | PR_ftruncate64 => {
            let fd = peek_reg(tracee, RegVersion::Current, SYSARG_1) as c_int;
            if is_ashmem_fd(tracee, fd) {
                set_sysnum(tracee, PR_ioctl);
                poke_reg(
                    tracee,
                    SYSARG_3,
                    peek_reg(tracee, RegVersion::Current, SYSARG_2),
                );
                poke_reg(tracee, SYSARG_2, ASHMEM_SET_SIZE);
            }
            // Fall through to PR_fstat, as in the C code.
            handle_stat(
                extension,
                tracee,
                peek_reg(tracee, RegVersion::Current, SYSARG_1) as c_int,
                SYSARG_2,
            );
        }
        PR_fstat => {
            handle_stat(
                extension,
                tracee,
                peek_reg(tracee, RegVersion::Current, SYSARG_1) as c_int,
                SYSARG_2,
            );
        }
        PR_fstatat64 => {
            let fd = peek_reg(tracee, RegVersion::Current, SYSARG_1) as c_int;
            if fd >= 0 {
                let path_address = peek_reg(tracee, RegVersion::Current, SYSARG_2);
                if peek_word(tracee, path_address) & 0xFF == 0 {
                    handle_stat(extension, tracee, fd, SYSARG_3);
                }
            }
        }
        _ => {}
    }
}

/// `ashmem_memfd_handle_stat_exit()`.
unsafe fn handle_stat_exit(tracee: &mut Tracee, state: &mut AshmemMemfdState) {
    if peek_reg(tracee, RegVersion::Current, SYSARG_RESULT) != 0
        || peek_word(tracee, state.addr) != 0
    {
        state.chain_state = ChainState::Idle;
        return;
    }

    register_chained_syscall(
        tracee,
        PR_ioctl,
        state.fd as Word,
        ASHMEM_GET_SIZE,
        0,
        0,
        0,
        0,
    );
    state.chain_state = ChainState::StatChainedIoctl;
}

/// `ashmem_memfd_callback()`.
pub unsafe fn callback(extension: &mut Extension, event: &mut Event) -> c_int {
    match event {
        Event::Initialization(_) => {
            let state = crate::talloc::talloc_zero_size(
                extension as *mut Extension as crate::talloc::Ctx,
                std::mem::size_of::<AshmemMemfdState>(),
            ) as *mut AshmemMemfdState;
            if state.is_null() {
                return -libc::ENOMEM;
            }
            extension.config = state as crate::talloc::Ctx;
            (*state).memfd_supported = detect_memfd_support();
            extension.filtered_sysnums = FILTERED_SYSNUMS.as_ptr();
            extension.nb_filtered_sysnums = FILTERED_SYSNUMS.len();
            0
        }
        Event::InheritParent { .. } => 1,
        Event::InheritChild { parent, .. } => {
            let state = crate::talloc::talloc_zero_size(
                extension as *mut Extension as crate::talloc::Ctx,
                std::mem::size_of::<AshmemMemfdState>(),
            ) as *mut AshmemMemfdState;
            if state.is_null() {
                return -libc::ENOMEM;
            }
            let old_state = &*config::<AshmemMemfdState>(&**parent);
            (*state).memfd_supported = old_state.memfd_supported;
            extension.config = state as crate::talloc::Ctx;
            0
        }
        Event::SyscallEnterEnd(_) => {
            let tracee = tracee(extension);
            handle_syscall(extension, tracee);
            0
        }
        Event::SyscallExitStart => {
            let tracee = tracee(extension);
            let state = &mut *config::<AshmemMemfdState>(extension);
            if state.chain_state == ChainState::StatEntered {
                handle_stat_exit(tracee, state);
            }
            0
        }
        Event::SyscallChainedExit => {
            let tracee = tracee(extension);
            let state = &mut *config::<AshmemMemfdState>(extension);
            if state.chain_state == ChainState::StatChainedIoctl {
                state.chain_state = ChainState::Idle;
                let result = peek_reg(tracee, RegVersion::Current, SYSARG_RESULT);
                poke_word(tracee, state.addr, result);
                poke_reg(tracee, SYSARG_RESULT, 0);
            }
            0
        }
        Event::SigsysOcc => {
            let tracee = tracee(extension);
            if get_sysnum(tracee, RegVersion::Current) == PR_memfd_create {
                return handle_memfd_create(extension, tracee, true);
            }
            0
        }
        _ => 0,
    }
}
