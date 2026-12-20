//! The live [`PtraceHooks`]: the real `ptrace(2)` calls behind the ported
//! ptrace emulation of `syscall/ptrace.c`.
//!
//! Only the transport lives here; every decision is the ported
//! `ptrace_rs::translate_ptrace_exit*()`.

use crate::{kill, ptrace, read_vm, write_vm, LiveTracee};
use ptrace_rs::{PtraceHooks, UserRegs, SIGINFO_SIZE, USER_DESC_SIZE};
use std::ffi::c_void;

/// The live ptrace hooks of one tracee (the C's `ptracer`).
pub struct LivePtraceHooks {
    /// The tracee making the ptrace request.
    pub tracee: LiveTracee,
    /// The `exe == NULL` warning check: whether the tracee has an exe.
    pub has_exe: bool,
    /// The ptracee the C's `get_tracee()` would find, if any.
    pub tracee_lookup: Option<i32>,
    /// The stopped ptracee with a pending event, if any.
    pub stopped_ptracee: Option<i32>,
    /// Whether the requested pid is the tracer itself.
    pub is_self: bool,
    /// Whether the requested pid is already traced.
    pub already_traced: bool,
    /// `kill(pid, SIGSTOP)` results, by pid.
    pub kill_stop_results: std::collections::HashMap<i64, bool>,
    /// The messages noted by `warn()`, in order.
    pub warnings: Vec<String>,
    /// `set_sysnum(tracee, PR_void)`: the ported syscall code records it
    /// through this flag.
    pub sysnum_void: bool,
    /// The architecture of the tracee, for the sizes.
    pub arch: abi_rs::Arch,
    /// `is_32on64_mode(tracee)`.
    pub is_32on64: bool,
}

impl LivePtraceHooks {
    pub fn new(tracee: LiveTracee, arch: abi_rs::Arch) -> Self {
        LivePtraceHooks {
            tracee,
            has_exe: true,
            tracee_lookup: None,
            stopped_ptracee: None,
            is_self: false,
            already_traced: false,
            kill_stop_results: std::collections::HashMap::new(),
            warnings: Vec::new(),
            sysnum_void: false,
            arch,
            is_32on64: false,
        }
    }
}

fn errno() -> i32 {
    std::io::Error::last_os_error().raw_os_error().unwrap_or(0)
}

/// `ptrace(request, pid, addr, data)`, returning 0 or -errno like the C's
/// ptrace wrapper (which keeps the raw -1: the port returns the error).
fn raw(request: u64, pid: i64, address: u64, data: u64) -> i32 {
    let result = ptrace(
        request as u32,
        pid as i32,
        address as usize as *mut c_void,
        data as usize as *mut c_void,
    );
    if result < 0 {
        -errno()
    } else {
        0
    }
}

impl PtraceHooks for LivePtraceHooks {
    fn get_tracee(&self, _pid: i64) -> Option<i32> {
        self.tracee_lookup
    }

    fn has_no_exe(&self, _pid: i32) -> bool {
        !self.has_exe
    }

    fn get_stopped_ptracee(&self, _pid: i64) -> Option<i32> {
        self.stopped_ptracee
    }

    fn is_self(&self, _pid: i64) -> bool {
        self.is_self
    }

    fn is_already_traced(&self, _pid: i64) -> bool {
        self.already_traced
    }

    fn kill_stop(&mut self, pid: i64) -> bool {
        if let Some(result) = self.kill_stop_results.get(&pid) {
            return *result;
        }
        kill(pid as i32, libc::SIGSTOP) == 0
    }

    fn warn(&mut self, message: &str) {
        self.warnings.push(message.to_string());
    }

    fn set_sysnum_void(&mut self) {
        self.sysnum_void = true;
    }

    fn raw_ptrace(&mut self, request: u64, pid: i64, address: u64, data: u64) -> i32 {
        raw(request, pid, address, data)
    }

    fn ptrace_get_event_msg(&mut self, pid: i64) -> Result<u64, i32> {
        let mut result: u64 = 0;
        let status = raw(
            ptrace_rs::request::GETEVENTMSG,
            pid,
            0,
            &mut result as *mut u64 as u64,
        );
        if status < 0 {
            Err(status)
        } else {
            Ok(result)
        }
    }

    fn poke_word(&mut self, address: u64, value: u64) -> Result<(), i32> {
        // PTRACE_POKEDATA of one word, as the C's poke_word().
        let status = raw(
            ptrace_rs::request::POKEDATA,
            self.tracee.pid as i64,
            address,
            value,
        );
        if status < 0 {
            Err(status)
        } else {
            Ok(())
        }
    }

    fn peek_word(&mut self, address: u64) -> Result<u64, i32> {
        // errno is cleared first, as the C's peek_word(): a legit -1 word
        // must not be taken for a failure because of a stale errno.
        crate::clear_errno();
        let result = ptrace(
            ptrace_rs::request::PEEKDATA as u32,
            self.tracee.pid,
            address as usize as *mut c_void,
            std::ptr::null_mut(),
        );
        if result == -1 && errno() != 0 {
            return Err(-errno());
        }
        Ok(result as u64)
    }

    fn write_data(&mut self, address: u64, data: &[u8]) -> Result<(), i32> {
        write_vm(self.tracee, address, data).map_err(|errno| -errno)
    }

    fn read_data(&mut self, address: u64, data: &mut [u8]) -> Result<(), i32> {
        read_vm(self.tracee, address, data).map_err(|errno| -errno)
    }

    fn writev_data(&mut self, address: u64, data: &[u8]) -> Result<(), i32> {
        // The C's writev_data() writes through the gathered iovecs; for one
        // contiguous buffer it is the same write.
        write_vm(self.tracee, address, data).map_err(|errno| -errno)
    }

    fn raw_ptrace_peek(&mut self, request: u64, pid: i64, address: u64) -> Result<u64, i32> {
        // Same errno discipline as peek_word(): clear it before the call.
        crate::clear_errno();
        let result = ptrace(
            request as u32,
            pid as i32,
            address as usize as *mut c_void,
            std::ptr::null_mut(),
        );
        if result == -1 && errno() != 0 {
            return Err(-errno());
        }
        Ok(result as u64)
    }

    fn ptrace_getsiginfo(&mut self, pid: i64) -> Result<[u8; SIGINFO_SIZE], i32> {
        let mut siginfo = [0u8; SIGINFO_SIZE];
        let status = raw(
            ptrace_rs::request::GETSIGINFO,
            pid,
            0,
            siginfo.as_mut_ptr() as u64,
        );
        if status < 0 {
            Err(status)
        } else {
            Ok(siginfo)
        }
    }

    fn ptrace_setsiginfo(&mut self, pid: i64, siginfo: &[u8]) -> Result<(), i32> {
        let status = raw(
            ptrace_rs::request::SETSIGINFO,
            pid,
            0,
            siginfo.as_ptr() as u64,
        );
        if status < 0 {
            Err(status)
        } else {
            Ok(())
        }
    }

    fn ptrace_getregs(&mut self, pid: i64) -> Result<(UserRegs, usize), i32> {
        let mut regs = [0u64; ptrace_rs::USER64_NB_REGS];
        let size = self.regs_size();
        let status = raw(
            ptrace_rs::request::GETREGS,
            pid,
            0,
            regs.as_mut_ptr() as u64,
        );
        if status < 0 {
            return Err(status);
        }
        Ok((regs, size))
    }

    fn ptrace_setregs(&mut self, pid: i64, regs: &UserRegs) -> Result<(), i32> {
        let mut copy = *regs;
        let status = raw(
            ptrace_rs::request::SETREGS,
            pid,
            0,
            copy.as_mut_ptr() as u64,
        );
        if status < 0 {
            Err(status)
        } else {
            Ok(())
        }
    }

    fn ptrace_getfpregs(&mut self, pid: i64) -> Result<(Vec<u64>, usize), i32> {
        let size = self.fpregs_size();
        let words = size.div_ceil(std::mem::size_of::<u64>());
        let mut fpregs = vec![0u64; words];
        let status = raw(
            ptrace_rs::request::GETFPREGS,
            pid,
            0,
            fpregs.as_mut_ptr() as u64,
        );
        if status < 0 {
            return Err(status);
        }
        Ok((fpregs, size))
    }

    fn ptrace_setfpregs(&mut self, pid: i64, fpregs: &[u64]) -> Result<(), i32> {
        let mut copy = fpregs.to_vec();
        let status = raw(
            ptrace_rs::request::SETFPREGS,
            pid,
            0,
            copy.as_mut_ptr() as u64,
        );
        if status < 0 {
            Err(status)
        } else {
            Ok(())
        }
    }

    fn ptrace_get_thread_area(
        &mut self,
        pid: i64,
        address: u64,
    ) -> Result<[u8; USER_DESC_SIZE], i32> {
        let mut desc = [0u8; USER_DESC_SIZE];
        let status = raw(
            ptrace_rs::request::GET_THREAD_AREA,
            pid,
            address,
            desc.as_mut_ptr() as u64,
        );
        if status < 0 {
            Err(status)
        } else {
            Ok(desc)
        }
    }

    fn ptrace_set_thread_area(&mut self, pid: i64, address: u64, desc: &[u8]) -> Result<(), i32> {
        let status = raw(
            ptrace_rs::request::SET_THREAD_AREA,
            pid,
            address,
            desc.as_ptr() as u64,
        );
        if status < 0 {
            Err(status)
        } else {
            Ok(())
        }
    }

    fn ptrace_getregset(
        &mut self,
        pid: i64,
        address: u64,
        buffer: &mut [u8],
    ) -> Result<usize, i32> {
        let mut iov = libc::iovec {
            iov_base: buffer.as_mut_ptr() as *mut c_void,
            iov_len: buffer.len(),
        };
        let status = raw(
            ptrace_rs::request::GETREGSET,
            pid,
            address,
            &mut iov as *mut libc::iovec as u64,
        );
        if status < 0 {
            Err(status)
        } else {
            Ok(iov.iov_len)
        }
    }

    fn ptrace_setregset(&mut self, pid: i64, address: u64, buffer: &[u8]) -> Result<(), i32> {
        let mut iov = libc::iovec {
            iov_base: buffer.as_ptr() as *mut c_void,
            iov_len: buffer.len(),
        };
        let status = raw(
            ptrace_rs::request::SETREGSET,
            pid,
            address,
            &mut iov as *mut libc::iovec as u64,
        );
        if status < 0 {
            Err(status)
        } else {
            Ok(())
        }
    }

    fn ptrace_arch_prctl(&mut self, pid: i64, code: u64) -> Result<u64, i32> {
        let mut result: u64 = 0;
        let status = raw(
            ptrace_rs::request::ARCH_PRCTL,
            pid,
            &mut result as *mut u64 as u64,
            code,
        );
        if status < 0 {
            Err(status)
        } else {
            Ok(result)
        }
    }

    fn regs_size(&self) -> usize {
        if self.arch == abi_rs::Arch::X86_64 && !self.is_32on64 {
            std::mem::size_of::<UserRegs>()
        } else {
            // struct user_regs_struct32
            17 * 4
        }
    }

    fn fpregs_size(&self) -> usize {
        if self.arch == abi_rs::Arch::X86_64 && !self.is_32on64 {
            // sizeof(struct user_fpregs_struct) on x86_64: 512 bytes.
            512
        } else {
            // struct user_fpregs_struct32
            108
        }
    }

    fn is_x86(&self) -> bool {
        // abi-rs models only the architectures the port runs on: x86_64 is
        // the one with the x86 register sets, the others have none.
        self.arch == abi_rs::Arch::X86_64
    }

    fn is_x86_64(&self) -> bool {
        self.arch == abi_rs::Arch::X86_64
    }

    fn is_32on64_mode(&self) -> bool {
        self.is_32on64
    }

    fn word_size(&self) -> usize {
        if self.is_32on64 {
            4
        } else {
            8
        }
    }

    fn handle_tracee_event(&mut self, _ptracee: i32, _event: i32) -> i32 {
        // The ported handle_tracee_event() of event_rs decides the signal:
        // this hook is the host side, and it is driven from LiveEventLoop.
        0
    }

    fn restart_tracee(&mut self, ptracee: i32, signal: i32) -> bool {
        crate::restart_tracee(ptracee, ptrace_rs::request::SYSCALL as i32, signal)
    }
}

/// Port of `ptrace_getregset()`'s default in the C when the architecture
/// has no special register set: the general purpose registers.
pub fn default_regset_is_prstatus() -> i32 {
    // NT_PRSTATUS
    1
}
