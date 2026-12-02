//! Port of `ptrace/ptrace.c`: the emulated `ptrace` syscall.
//!
//! The `ptrace` syscall has to be emulated since it can't be nested: PRoot
//! replaces it with a "void" syscall at enter time, and performs the requested
//! operation on the tracee's behalf at exit time.

use std::os::raw::{c_int, c_ulong, c_void};

use crate::abi::is_32on64_mode;
use crate::compat::{ptrace as do_ptrace, untag_pointer, Word};
use crate::mem::{errno, poke_word, set_errno};
use crate::note::{self, INTERNAL, WARNING};
use crate::wait::handle_ptracee_event;
use crate::reg::{peek_reg, Reg};
use crate::sysnum::{set_sysnum, PR_void};
use crate::tracee::{
    get_stopped_ptracee, get_tracee, AsPtracee, Sigstop, Tracee, WaitsIn,
};

/// `stringify_ptrace()`: the name of a ptrace request, for the notes.
// The `PTRACE_*` requests that Android's `libc` lacks, as `u32` for matches.
mod reqs {
    pub const GETREGS: u32 = crate::compat::PTRACE_GETREGS as u32;
    pub const SETREGS: u32 = crate::compat::PTRACE_SETREGS as u32;
    pub const GETFPREGS: u32 = crate::compat::PTRACE_GETFPREGS as u32;
    pub const SETFPREGS: u32 = crate::compat::PTRACE_SETFPREGS as u32;
    pub const GETFPXREGS: u32 = crate::compat::PTRACE_GETFPXREGS as u32;
    pub const SETFPXREGS: u32 = crate::compat::PTRACE_SETFPXREGS as u32;
    pub const SET_SYSCALL: u32 = crate::compat::PTRACE_SET_SYSCALL as u32;
    pub const GET_THREAD_AREA: u32 = crate::compat::PTRACE_GET_THREAD_AREA as u32;
    pub const SET_THREAD_AREA: u32 = crate::compat::PTRACE_SET_THREAD_AREA as u32;
    pub const GETVFPREGS: u32 = crate::compat::PTRACE_GETVFPREGS as u32;
    pub const SINGLEBLOCK: u32 = crate::compat::PTRACE_SINGLEBLOCK as u32;
    pub const ARCH_PRCTL: u32 = crate::compat::PTRACE_ARCH_PRCTL as u32;
    pub const GETREGSET: u32 = crate::compat::PTRACE_GETREGSET;
    pub const SETREGSET: u32 = crate::compat::PTRACE_SETREGSET;
    pub const SEIZE: u32 = crate::compat::PTRACE_SEIZE as u32;
    pub const INTERRUPT: u32 = crate::compat::PTRACE_INTERRUPT as u32;
    pub const LISTEN: u32 = crate::compat::PTRACE_LISTEN as u32;
}

pub fn stringify_ptrace(request: c_int) -> &'static str {
    match request as u32 {
        crate::compat::PTRACE_TRACEME => "PTRACE_TRACEME",
        crate::compat::PTRACE_PEEKTEXT => "PTRACE_PEEKTEXT",
        crate::compat::PTRACE_PEEKDATA => "PTRACE_PEEKDATA",
        crate::compat::PTRACE_PEEKUSER => "PTRACE_PEEKUSER",
        crate::compat::PTRACE_POKETEXT => "PTRACE_POKETEXT",
        crate::compat::PTRACE_POKEDATA => "PTRACE_POKEDATA",
        crate::compat::PTRACE_POKEUSER => "PTRACE_POKEUSER",
        crate::compat::PTRACE_CONT => "PTRACE_CONT",
        crate::compat::PTRACE_KILL => "PTRACE_KILL",
        crate::compat::PTRACE_SINGLESTEP => "PTRACE_SINGLESTEP",
        reqs::GETREGS => "PTRACE_GETREGS",
        reqs::SETREGS => "PTRACE_SETREGS",
        reqs::GETFPREGS => "PTRACE_GETFPREGS",
        reqs::SETFPREGS => "PTRACE_SETFPREGS",
        crate::compat::PTRACE_ATTACH => "PTRACE_ATTACH",
        crate::compat::PTRACE_DETACH => "PTRACE_DETACH",
        reqs::GETFPXREGS => "PTRACE_GETFPXREGS",
        reqs::SETFPXREGS => "PTRACE_SETFPXREGS",
        crate::compat::PTRACE_SYSCALL => "PTRACE_SYSCALL",
        crate::compat::PTRACE_SETOPTIONS => "PTRACE_SETOPTIONS",
        crate::compat::PTRACE_GETEVENTMSG => "PTRACE_GETEVENTMSG",
        crate::compat::PTRACE_GETSIGINFO => "PTRACE_GETSIGINFO",
        crate::compat::PTRACE_SETSIGINFO => "PTRACE_SETSIGINFO",
        reqs::GETREGSET => "PTRACE_GETREGSET",
        reqs::SETREGSET => "PTRACE_SETREGSET",
        reqs::SEIZE => "PTRACE_SEIZE",
        reqs::INTERRUPT => "PTRACE_INTERRUPT",
        reqs::LISTEN => "PTRACE_LISTEN",
        reqs::SET_SYSCALL => "PTRACE_SET_SYSCALL",
        reqs::GET_THREAD_AREA => "PTRACE_GET_THREAD_AREA",
        reqs::SET_THREAD_AREA => "PTRACE_SET_THREAD_AREA",
        reqs::GETVFPREGS => "PTRACE_GETVFPREGS",
        reqs::SINGLEBLOCK => "PTRACE_SINGLEBLOCK",
        reqs::ARCH_PRCTL => "PTRACE_ARCH_PRCTL",
        _ => "PTRACE_???",
    }
}

/// `translate_ptrace_enter()`: replace the `ptrace` syscall with a "void" one.
pub fn translate_ptrace_enter(tracee: &mut Tracee) -> c_int {
    set_sysnum(tracee, PR_void);
    0
}

/// `attach_to_ptracer()`: set `ptracee`'s tracer to `ptracer`.
pub fn attach_to_ptracer(ptracee: &mut Tracee, ptracer: &mut Tracee) {
    ptracee.as_ptracee = AsPtracee::default();
    ptracee.as_ptracee.ptracer = ptracer as *mut Tracee;
    ptracer.as_ptracer.nb_ptracees += 1;
}

/// `detach_from_ptracer()`: unset `ptracee`'s tracer.
pub fn detach_from_ptracer(ptracee: &mut Tracee) {
    let ptracer = ptracee.as_ptracee.ptracer;
    ptracee.as_ptracee.ptracer = std::ptr::null_mut();
    if ptracer.is_null() {
        return;
    }
    unsafe {
        debug_assert!((*ptracer).as_ptracer.nb_ptracees > 0);
        (*ptracer).as_ptracer.nb_ptracees -= 1;
    }
}

/// `translate_ptrace_exit()`: emulate the `ptrace` syscall made by `tracee`.
///
/// # Safety
/// `tracee` must be a live tracee allocated by the registry.
pub unsafe fn translate_ptrace_exit(tracee: &mut Tracee) -> c_int {
    let mut request = peek_reg(tracee, crate::tracee::RegVersion::Original, Reg::Sysarg1) as c_int;
    let mut pid = peek_reg(tracee, crate::tracee::RegVersion::Original, Reg::Sysarg2) as Word;
    let mut address = peek_reg(tracee, crate::tracee::RegVersion::Original, Reg::Sysarg3);
    let mut data = peek_reg(tracee, crate::tracee::RegVersion::Original, Reg::Sysarg4);
    let mut result: Word = 0;
    let mut forced_signal: c_int = -1;
    let mut signal: c_int;
    let mut status: c_int;

    if is_32on64_mode(tracee) && pid == 0xFFFF_FFFF {
        pid = Word::MAX;
    }

    let mut ptracee: *mut Tracee;
    let ptracer: *mut Tracee;

    if request as u32 == crate::compat::PTRACE_TRACEME {
        let tracer = tracee.parent;
        ptracee = tracee;
        ptracer = tracer;

        if !(*ptracee).as_ptracee.ptracer.is_null() || ptracee == ptracer {
            return -libc::EPERM;
        }

        attach_to_ptracer(&mut *ptracee, &mut *ptracer);

        if (*ptracer).as_ptracer.waits_in == WaitsIn::WaitsInKernel {
            status = libc::kill((*ptracer).pid, libc::SIGSTOP);
            if status < 0 {
                note::note(
                    Some(tracee),
                    WARNING,
                    INTERNAL,
                    &format!("can't wake ptracer {}", (*ptracer).pid),
                );
            } else {
                (*ptracer).sigstop = Sigstop::Ignored;
                (*ptracer).as_ptracer.waits_in = WaitsIn::WaitsInProot;
            }
        }

        if tracee.seccomp == crate::tracee::SeccompState::Enabled {
            tracee.seccomp = crate::tracee::SeccompState::Disabling;
        }

        return 0;
    }

    if request as u32 == crate::compat::PTRACE_ATTACH {
        ptracer = tracee;
        ptracee = get_tracee(tracee, pid as i32, false);
        if ptracee.is_null() {
            return -libc::ESRCH;
        }

        if !(*ptracee).as_ptracee.ptracer.is_null() || ptracee == ptracer {
            return -libc::EPERM;
        }

        attach_to_ptracer(&mut *ptracee, &mut *ptracer);
        libc::kill(pid as i32, libc::SIGSTOP);
        return 0;
    }

    ptracer = tracee;
    ptracee = get_stopped_ptracee(tracee, pid as i32, false, crate::compat::__WALL as Word);
    if ptracee.is_null() {
        static mut WARNED: bool = false;
        let candidate = get_tracee(tracee, pid as i32, false);
        if !candidate.is_null() && (*candidate).exe.is_empty() && !WARNED {
            WARNED = true;
            note::note(
                Some(tracee),
                WARNING,
                INTERNAL,
                "ptrace request to an unexpected ptracee",
            );
        }
        return -libc::ESRCH;
    }

    if (*ptracee).as_ptracee.is_zombie || (*ptracee).as_ptracee.ptracer != ptracer || pid == Word::MAX {
        return -libc::ESRCH;
    }

    match request as u32 {
        crate::compat::PTRACE_SYSCALL => {
            (*ptracee).as_ptracee.ignore_syscalls = false;
            forced_signal = data as c_int;
            status = 0;
        }
        crate::compat::PTRACE_CONT => {
            (*ptracee).as_ptracee.ignore_syscalls = true;
            forced_signal = data as c_int;
            status = 0;
        }
        crate::compat::PTRACE_SINGLESTEP => {
            (*ptracee).restart_how = crate::compat::PTRACE_SINGLESTEP as c_int;
            forced_signal = data as c_int;
            status = 0;
        }
        reqs::SINGLEBLOCK => {
            (*ptracee).restart_how = reqs::SINGLEBLOCK as c_int;
            forced_signal = data as c_int;
            status = 0;
        }
        crate::compat::PTRACE_DETACH => {
            detach_from_ptracer(&mut *ptracee);
            status = 0;
        }
        crate::compat::PTRACE_KILL => {
            status = do_ptrace(request as _, pid as i32, std::ptr::null_mut(), std::ptr::null_mut())
                as c_int;
        }
        crate::compat::PTRACE_SETOPTIONS => {
            (*ptracee).as_ptracee.options = data;
            return 0;
        }
        crate::compat::PTRACE_GETEVENTMSG => {
            status = do_ptrace(
                request as _,
                pid as i32,
                std::ptr::null_mut(),
                &mut result as *mut Word as *mut c_void,
            ) as c_int;
            if status < 0 {
                return -errno();
            }
            poke_word(&*ptracer, data, result);
            if errno() != 0 {
                return -errno();
            }
            return 0;
        }
        crate::compat::PTRACE_PEEKUSER => {
            if is_32on64_mode(&*ptracer) {
                address = convert_user_offset(address);
                if address == Word::MAX {
                    return -libc::EIO;
                }
            }
            status = peek_data(ptracer, pid, address, data, request);
            if status < 0 {
                return status;
            }
            return 0;
        }
        crate::compat::PTRACE_PEEKTEXT | crate::compat::PTRACE_PEEKDATA => {
            status = peek_data(ptracer, pid, address, data, request);
            if status < 0 {
                return status;
            }
            return 0;
        }
        crate::compat::PTRACE_POKEUSER => {
            if is_32on64_mode(&*ptracer) {
                address = convert_user_offset(address);
                if address == Word::MAX {
                    return -libc::EIO;
                }
            }
            status = do_ptrace(
                request as _,
                pid as i32,
                address as *mut c_void,
                data as *mut c_void,
            ) as c_int;
            if status < 0 {
                return -errno();
            }
            return 0;
        }
        crate::compat::PTRACE_POKETEXT | crate::compat::PTRACE_POKEDATA => {
            address = untag_pointer(address);
            if is_32on64_mode(&*ptracer) {
                set_errno(0);
                let tmp = do_ptrace(
                    crate::compat::PTRACE_PEEKDATA as _,
                    (*ptracee).pid,
                    address as *mut c_void,
                    std::ptr::null_mut(),
                ) as Word;
                if errno() != 0 {
                    return -errno();
                }
                data |= tmp & 0xFFFF_FFFF_0000_0000u64 as Word;
            }

            status = do_ptrace(
                request as _,
                pid as i32,
                address as *mut c_void,
                data as *mut c_void,
            ) as c_int;
            if status < 0 {
                return -errno();
            }
            return 0;
        }
        crate::compat::PTRACE_GETSIGINFO => {
            let mut siginfo: libc::siginfo_t = std::mem::zeroed();
            status = do_ptrace(
                request as _,
                pid as i32,
                std::ptr::null_mut(),
                &mut siginfo as *mut libc::siginfo_t as *mut c_void,
            ) as c_int;
            if status < 0 {
                return -errno();
            }
            status = crate::mem::write_data(
                &mut *ptracer,
                data,
                &siginfo as *const libc::siginfo_t as *const u8,
                std::mem::size_of::<libc::siginfo_t>() as Word,
            );
            if status < 0 {
                return status;
            }
            return 0;
        }
        crate::compat::PTRACE_SETSIGINFO => {
            let mut siginfo: libc::siginfo_t = std::mem::zeroed();
            status = crate::mem::read_data(
                &*ptracer,
                &mut siginfo as *mut libc::siginfo_t as *mut u8,
                data,
                std::mem::size_of::<libc::siginfo_t>() as Word,
            );
            if status < 0 {
                return status;
            }
            status = do_ptrace(
                request as _,
                pid as i32,
                std::ptr::null_mut(),
                &mut siginfo as *mut libc::siginfo_t as *mut c_void,
            ) as c_int;
            if status < 0 {
                return -errno();
            }
            return 0;
        }
        reqs::GETREGS => {
            let mut buffer: crate::tracee::UserRegs = std::mem::zeroed();
            status = do_ptrace(
                request as _,
                pid as i32,
                std::ptr::null_mut(),
                &mut buffer as *mut _ as *mut c_void,
            ) as c_int;
            if status < 0 {
                return -errno();
            }

            let size = std::mem::size_of::<crate::tracee::UserRegs>();
            status = crate::mem::write_data(
                &mut *ptracer,
                data,
                &buffer as *const _ as *const u8,
                size as Word,
            );
            if status < 0 {
                return status;
            }
            return 0;
        }
        reqs::SETREGS => {
            let mut buffer: crate::tracee::UserRegs = std::mem::zeroed();
            let size = std::mem::size_of::<crate::tracee::UserRegs>();
            status = crate::mem::read_data(
                &*ptracer,
                &mut buffer as *mut _ as *mut u8,
                data,
                size as Word,
            );
            if status < 0 {
                return status;
            }
            status = do_ptrace(
                request as _,
                pid as i32,
                std::ptr::null_mut(),
                &mut buffer as *mut _ as *mut c_void,
            ) as c_int;
            if status < 0 {
                return -errno();
            }
            return 0;
        }
        reqs::GETFPREGS => {
            let mut buffer = [0u8; 512];
            status = do_ptrace(
                request as _,
                pid as i32,
                std::ptr::null_mut(),
                buffer.as_mut_ptr() as *mut c_void,
            ) as c_int;
            if status < 0 {
                return -errno();
            }
            if is_32on64_mode(&*tracee) {
                static mut WARNED: bool = false;
                if !WARNED {
                    note::note(
                        Some(tracee),
                        WARNING,
                        INTERNAL,
                        &format!(
                            "ptrace 32-bit request '{}' not supported on 64-bit yet",
                            stringify_ptrace(request)
                        ),
                    );
                }
                WARNED = true;
                buffer = [0u8; 512];
            }
            status = crate::mem::write_data(&mut *ptracer, data, buffer.as_ptr(), buffer.len() as Word);
            if status < 0 {
                return status;
            }
            return 0;
        }
        reqs::SETFPREGS => {
            let mut buffer = [0u8; 512];
            let size = buffer.len();
            status = crate::mem::read_data(&*ptracer, buffer.as_mut_ptr(), data, size as Word);
            if status < 0 {
                return status;
            }
            if is_32on64_mode(&*ptracer) {
                static mut WARNED: bool = false;
                if !WARNED {
                    note::note(
                        Some(tracee),
                        WARNING,
                        INTERNAL,
                        &format!(
                            "ptrace 32-bit request '{}' not supported on 64-bit yet",
                            stringify_ptrace(request)
                        ),
                    );
                }
                WARNED = true;
                return -libc::ENOTSUP;
            }
            status = do_ptrace(
                request as _,
                pid as i32,
                std::ptr::null_mut(),
                buffer.as_mut_ptr() as *mut c_void,
            ) as c_int;
            if status < 0 {
                return -errno();
            }
            return 0;
        }
        reqs::GETREGSET => {
            let mut remote_iovec_base = crate::mem::peek_word(&*ptracer, data);
            if errno() != 0 {
                return -errno();
            }
            let mut remote_iovec_len =
                crate::mem::peek_word(&*ptracer, data + crate::abi::sizeof_word(&*ptracer) as Word);
            if errno() != 0 {
                return -errno();
            }

            let mut local_iovec = libc::iovec {
                iov_base: crate::talloc::talloc_zero_size((*ptracer).ctx, remote_iovec_len as usize)
                    as *mut c_void,
                iov_len: remote_iovec_len as usize,
            };
            if local_iovec.iov_base.is_null() {
                return -libc::ENOMEM;
            }

            status = do_ptrace(
                request as _,
                pid as i32,
                address as *mut c_void,
                &mut local_iovec as *mut libc::iovec as *mut c_void,
            ) as c_int;
            if status < 0 {
                return status;
            }

            remote_iovec_len = (remote_iovec_len as usize).min(local_iovec.iov_len) as Word;
            local_iovec.iov_len = remote_iovec_len as usize;

            status = crate::mem::writev_data(
                &mut *ptracer,
                remote_iovec_base,
                std::slice::from_ref(&local_iovec),
            );
            if status < 0 {
                return status;
            }

            poke_word(
                &*ptracer,
                data + crate::abi::sizeof_word(&*ptracer) as Word,
                remote_iovec_len,
            );
            if errno() != 0 {
                return -errno();
            }
            return 0;
        }
        reqs::SETREGSET => {
            let remote_iovec_base = crate::mem::peek_word(&*ptracer, data);
            if errno() != 0 {
                return -errno();
            }
            let remote_iovec_len = crate::mem::peek_word(
                &*ptracer,
                data + crate::abi::sizeof_word(&*ptracer) as Word,
            );
            if errno() != 0 {
                return -errno();
            }

            let mut local_iovec = libc::iovec {
                iov_base: crate::talloc::talloc_zero_size((*ptracer).ctx, remote_iovec_len as usize)
                    as *mut c_void,
                iov_len: remote_iovec_len as usize,
            };
            if local_iovec.iov_base.is_null() {
                return -libc::ENOMEM;
            }

            status = crate::mem::read_data(
                &*ptracer,
                local_iovec.iov_base as *mut u8,
                remote_iovec_base,
                local_iovec.iov_len as Word,
            );
            if status < 0 {
                return status;
            }

            status = do_ptrace(
                request as _,
                pid as i32,
                address as *mut c_void,
                &mut local_iovec as *mut libc::iovec as *mut c_void,
            ) as c_int;
            if status < 0 {
                return status;
            }
            return 0;
        }
        reqs::GETVFPREGS | reqs::GETFPXREGS => {
            static mut WARNED: bool = false;
            if !WARNED {
                note::note(
                    Some(tracee),
                    WARNING,
                    INTERNAL,
                    &format!("ptrace request '{}' not supported yet", stringify_ptrace(request)),
                );
            }
            WARNED = true;
            return -libc::ENOTSUP;
        }
        reqs::SET_SYSCALL => {
            status = do_ptrace(
                request as _,
                pid as i32,
                address as *mut c_void,
                data as *mut c_void,
            ) as c_int;
            if status < 0 {
                return -errno();
            }
            return 0;
        }
        _ => {
            note::note(
                Some(tracee),
                WARNING,
                INTERNAL,
                &format!("ptrace request '{}' not supported yet", stringify_ptrace(request)),
            );
            return -libc::ENOTSUP;
        }
    }

    signal = if (*ptracee).as_ptracee.event4_proot.pending {
        crate::event::handle_tracee_event(&mut *ptracee, (*ptracee).as_ptracee.event4_proot.value)
    } else {
        (*ptracee).as_ptracee.event4_proot.value
    };

    if forced_signal != -1 {
        signal = forced_signal;
    }

    crate::event::restart_tracee(&mut *ptracee, signal);

    status
}

/// The common body of the PEEKTEXT/PEEKDATA/PEEKUSER requests.
unsafe fn peek_data(
    ptracer: *mut Tracee,
    pid: Word,
    address: Word,
    data: Word,
    request: c_int,
) -> c_int {
    let address = untag_pointer(address);
    set_errno(0);
    let result = do_ptrace(
        request as _,
        pid as i32,
        address as *mut c_void,
        std::ptr::null_mut(),
    ) as Word;
    if errno() != 0 {
        return -errno();
    }

    poke_word(&*ptracer, data, result);
    if errno() != 0 {
        return -errno();
    }
    0
}

/// `convert_user_offset()` of `ptrace/user.c`, for the 32-bit-on-64-bit
/// requests. Only the i386 ABI has such offsets.
fn convert_user_offset(address: Word) -> Word {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        let offset = address as usize;
        let n = offset / std::mem::size_of::<Word>();
        let rem = offset % std::mem::size_of::<Word>();
        if n >= crate::ptrace_user::USER32_NB_REGS {
            return Word::MAX;
        }
        crate::ptrace_user::USER32_REGS_OFFSET + n * 4 + rem
    }
    #[cfg(not(any(target_arch = "x86", target_arch = "x86_64")))]
    {
        let _ = address;
        Word::MAX
    }
}

/// Force the compiler to keep the unused import on non-i386 targets.
#[allow(dead_code)]
fn _unused(_: *mut Tracee, _: c_ulong, _: c_int) {}
