//! Port of `ptrace/ptrace.c`: emulating the ptrace mechanism inside PRoot, so
//! a ptracer in the guest (a debugger, strace, ...) can trace its ptracees
//! even though PRoot is the only real tracer.
//!
//! Ported: [`translate_ptrace_enter`], the attachment bookkeeping
//! ([`attach_to_ptracer`], [`detach_from_ptracer`]) and the whole request
//! switch of [`translate_ptrace_exit`] ([`request`]) including its
//! architecture specific cases ([`convert_user_offset`],
//! [`convert_user_regs_struct`], [`UserRegs`]).
//!
//! Not ported: the calls into the rest of PRoot (`get_stopped_ptracee`,
//! `handle_tracee_event`, `restart_tracee`, `kill`, `ptrace(2)`, the tracee
//! memory accessors).  They are behind [`PtraceHooks`], so the request logic
//! is complete and testable while the live tracee tree is not ported yet.

#![forbid(unsafe_code)]

use std::ffi::c_int;

pub use ptrace_user_rs::{
    ConvertedOffset, USER32_NB_FPREGS, USER32_NB_REGS, convert_user_offset,
    convert_user_regs_struct, user_area_layout,
};

/// `PTRACE_*` request numbers, the `enum __ptrace_request` of `ptrace(2)`.
pub mod request {
    pub const TRACEME: u64 = 0;
    pub const PEEKTEXT: u64 = 1;
    pub const PEEKDATA: u64 = 2;
    pub const PEEKUSER: u64 = 3;
    pub const POKETEXT: u64 = 4;
    pub const POKEDATA: u64 = 5;
    pub const POKEUSER: u64 = 6;
    pub const CONT: u64 = 7;
    pub const KILL: u64 = 8;
    pub const SINGLESTEP: u64 = 9;
    pub const GETREGS: u64 = 12;
    pub const SETREGS: u64 = 13;
    pub const GETFPREGS: u64 = 14;
    pub const SETFPREGS: u64 = 15;
    pub const ATTACH: u64 = 16;
    pub const DETACH: u64 = 17;
    pub const GETFPXREGS: u64 = 18;
    pub const SETFPXREGS: u64 = 19;
    pub const SYSCALL: u64 = 24;
    pub const SETOPTIONS: u64 = 0x4200;
    pub const GETEVENTMSG: u64 = 0x4201;
    pub const GETSIGINFO: u64 = 0x4202;
    pub const SETSIGINFO: u64 = 0x4203;
    pub const GETREGSET: u64 = 0x4204;
    pub const SETREGSET: u64 = 0x4205;
    pub const SEIZE: u64 = 0x4206;
    pub const INTERRUPT: u64 = 0x4207;
    pub const LISTEN: u64 = 0x4208;
    pub const SET_SYSCALL: u64 = 0x420e;
    pub const GET_THREAD_AREA: u64 = 25;
    pub const SET_THREAD_AREA: u64 = 26;
    pub const GETVFPREGS: u64 = 0x400d;
    pub const SINGLEBLOCK: u64 = 33;
    pub const ARCH_PRCTL: u64 = 0x420f;
}

/// `stringify_ptrace()`: the name the C prints for a request.
pub fn stringify_ptrace(request: u64) -> &'static str {
    use request::*;
    match request {
        TRACEME => "PTRACE_TRACEME",
        PEEKTEXT => "PTRACE_PEEKTEXT",
        PEEKDATA => "PTRACE_PEEKDATA",
        PEEKUSER => "PTRACE_PEEKUSER",
        POKETEXT => "PTRACE_POKETEXT",
        POKEDATA => "PTRACE_POKEDATA",
        POKEUSER => "PTRACE_POKEUSER",
        CONT => "PTRACE_CONT",
        KILL => "PTRACE_KILL",
        SINGLESTEP => "PTRACE_SINGLESTEP",
        GETREGS => "PTRACE_GETREGS",
        SETREGS => "PTRACE_SETREGS",
        GETFPREGS => "PTRACE_GETFPREGS",
        SETFPREGS => "PTRACE_SETFPREGS",
        ATTACH => "PTRACE_ATTACH",
        DETACH => "PTRACE_DETACH",
        GETFPXREGS => "PTRACE_GETFPXREGS",
        SETFPXREGS => "PTRACE_SETFPXREGS",
        SYSCALL => "PTRACE_SYSCALL",
        SETOPTIONS => "PTRACE_SETOPTIONS",
        GETEVENTMSG => "PTRACE_GETEVENTMSG",
        GETSIGINFO => "PTRACE_GETSIGINFO",
        SETSIGINFO => "PTRACE_SETSIGINFO",
        GETREGSET => "PTRACE_GETREGSET",
        SETREGSET => "PTRACE_SETREGSET",
        SEIZE => "PTRACE_SEIZE",
        INTERRUPT => "PTRACE_INTERRUPT",
        LISTEN => "PTRACE_LISTEN",
        SET_SYSCALL => "PTRACE_SET_SYSCALL",
        GET_THREAD_AREA => "PTRACE_GET_THREAD_AREA",
        SET_THREAD_AREA => "PTRACE_SET_THREAD_AREA",
        GETVFPREGS => "PTRACE_GETVFPREGS",
        SINGLEBLOCK => "PTRACE_SINGLEBLOCK",
        ARCH_PRCTL => "PTRACE_ARCH_PRCTL",
        _ => "PTRACE_???",
    }
}

/// `PTRACE_EVENT_*` of `handle_ptracee_event()` uses `restart_tracee()`.
/// The ptracee-side state of the C's `PTRACEE`: `as_ptracee.event4`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Event {
    pub value: i32,
    pub pending: bool,
}

/// The ptracee-side state of a tracee: the C's `as_ptracee`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Ptracee {
    /// The pid of the tracer, if any (`PTRACEE.ptracer`).
    pub ptracer: Option<i32>,
    /// The events PRoot and the ptracer still have to report.
    pub event4_proot: Event,
    pub event4_ptracer: Event,
    pub tracing_started: bool,
    pub ignore_loader_syscalls: bool,
    pub ignore_syscalls: bool,
    pub options: u64,
    pub is_zombie: bool,
}

/// The ptracer-side state of a tracee: the C's `as_ptracer`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Ptracer {
    pub nb_ptracees: usize,
    pub wait_pid: i64,
    pub wait_options: u64,
    pub waits_in: WaitsIn,
}

/// The `WAITS_IN_*` enum of the C.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WaitsIn {
    #[default]
    DoesntWait,
    InKernel,
    InProot,
}

/// `SIGTRAP | PTRACE_EVENT_SECCOMP << 8`: the value `handle_ptracee_event()`
/// gives back to a restarted ptracee.
pub const SIGTRAP: c_int = 5;

/// The `ptrace(2)` request argument, after sign extension.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Request {
    /// `SYSARG_1`.
    pub request: u64,
    /// `SYSARG_2`, sign-extended from 32 bits in 32-on-64 mode.
    pub pid: i64,
    /// `SYSARG_3`.
    pub address: u64,
    /// `SYSARG_4`.
    pub data: u64,
}

impl Request {
    /// The C's argument reading, including the signedness propagation:
    /// `if (is_32on64_mode(tracee) && pid == 0xFFFFFFFF) pid = (word_t) -1;`.
    pub fn from_args(request: u64, pid: u64, address: u64, data: u64, is_32on64: bool) -> Request {
        let pid = if is_32on64 && pid == 0xFFFF_FFFF {
            -1
        } else {
            pid as i64
        };
        Request {
            request,
            pid,
            address,
            data,
        }
    }
}

/// The result of a ported request: the C's `return` value and what it did
/// to the ptracee.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RequestOutcome {
    /// The value the C returns, or the syscall result.
    pub status: i32,
    /// The error the C returns as `-errno`, if any.
    pub error: Option<i32>,
    /// `PTRACEE.ignore_syscalls = false` (PTRACE_SYSCALL) or `true`
    /// (PTRACE_CONT), if changed.
    pub ignore_syscalls: Option<bool>,
    /// `restart_how`, if changed.
    pub restart_how: Option<u64>,
    /// `forced_signal`, if the ptracer passed one: `data` unless it is -1.
    pub forced_signal: Option<i32>,
    /// The C restarts the ptracee (`break` out of the switch).
    pub restart: bool,
    /// `keep_stopped` after the restart: false when `restart_tracee()`
    /// failed, so the ptracee is not kept stopped.
    pub keep_stopped: bool,
    /// The C calls `handle_tracee_event()` and `restart_tracee()`.
    pub restart_with_event: bool,
    /// `PTRACEE.options = data`.
    pub set_options: Option<u64>,
}

/// `-EPERM`, `-ESRCH`, `-EIO`, `-ENOMEM`, `-ENOTSUP` as the platform defines them.
pub const EPERM: i32 = 1;
pub const ESRCH: i32 = 3;
pub const EIO: i32 = 5;
pub const EINVAL: i32 = 22;
pub const ENOMEM: i32 = 12;
pub const ENOTSUP: i32 = 95;

/// What the request switch needs from the rest of PRoot.
pub trait PtraceHooks {
    /// `get_tracee(ptracer, pid, false)`: the pid of a tracee, if known.
    fn get_tracee(&self, pid: i64) -> Option<i32>;

    /// The `exe == NULL` warning check: `ptracee->exe == NULL`.
    fn has_no_exe(&self, pid: i32) -> bool;

    /// `get_stopped_ptracee(ptracer, pid, false, __WALL)`: the pid of the
    /// stopped ptracee with a pending event.
    fn get_stopped_ptracee(&self, pid: i64) -> Option<i32>;

    /// Whether @pid is @ptracer itself: the C's `ptracee == ptracer`.
    fn is_self(&self, pid: i64) -> bool;

    /// `PTRACEE.ptracer != NULL`: the ptracee is already traced.
    fn is_already_traced(&self, pid: i64) -> bool;

    /// `kill(pid, SIGSTOP)`.
    fn kill_stop(&mut self, pid: i64) -> bool;

    /// `note(ptracer, WARNING, INTERNAL, msg)`.
    fn warn(&mut self, message: &str);

    /// `set_sysnum(tracee, PR_void)`.
    fn set_sysnum_void(&mut self);

    /// `ptrace(request, pid, address, data)`: the real ptrace, with the C's
    /// per-request argument use; returns 0 or -errno.
    fn raw_ptrace(&mut self, request: u64, pid: i64, address: u64, data: u64) -> i32;

    /// `ptrace(request, pid, NULL, &result)` for PTRACE_GETEVENTMSG.
    fn ptrace_get_event_msg(&mut self, pid: i64) -> Result<u64, i32>;

    /// `poke_word(ptracer, data, value)`: returns 0 or -errno.
    fn poke_word(&mut self, address: u64, value: u64) -> Result<(), i32>;

    /// `peek_word(ptracer, address)`: returns the word or -errno.
    fn peek_word(&mut self, address: u64) -> Result<u64, i32>;

    /// `write_data(ptracer, address, data)`: returns 0 or -errno.
    fn write_data(&mut self, address: u64, data: &[u8]) -> Result<(), i32>;

    /// `read_data(ptracer, address, data)`: returns 0 or -errno.
    fn read_data(&mut self, address: u64, data: &mut [u8]) -> Result<(), i32>;

    /// `writev_data(ptracer, address, data)`: returns 0 or -errno.
    fn writev_data(&mut self, address: u64, data: &[u8]) -> Result<(), i32>;

    /// `ptrace(request, pid, address, NULL)` for a PEEK request: the word,
    /// or -errno.
    fn raw_ptrace_peek(&mut self, request: u64, pid: i64, address: u64) -> Result<u64, i32>;

    /// `ptrace(PTRACE_GETSIGINFO, pid, NULL, &siginfo)`: the bytes of the
    /// `siginfo_t`.
    fn ptrace_getsiginfo(&mut self, pid: i64) -> Result<[u8; SIGINFO_SIZE], i32>;

    /// `ptrace(PTRACE_SETSIGINFO, pid, NULL, &siginfo)`.
    fn ptrace_setsiginfo(&mut self, pid: i64, siginfo: &[u8]) -> Result<(), i32>;

    /// `ptrace(PTRACE_GETREGS, pid, NULL, &regs)`: the register file and
    /// its size.
    fn ptrace_getregs(&mut self, pid: i64) -> Result<(UserRegs, usize), i32>;

    /// `ptrace(PTRACE_SETREGS, pid, NULL, &regs)`.
    fn ptrace_setregs(&mut self, pid: i64, regs: &UserRegs) -> Result<(), i32>;

    /// `ptrace(PTRACE_GETFPREGS, pid, NULL, &fpregs)`: the floating point
    /// register file and its size.
    fn ptrace_getfpregs(&mut self, pid: i64) -> Result<(Vec<u64>, usize), i32>;

    /// `ptrace(PTRACE_SETFPREGS, pid, NULL, &fpregs)`.
    fn ptrace_setfpregs(&mut self, pid: i64, fpregs: &[u64]) -> Result<(), i32>;

    /// `ptrace(PTRACE_GET_THREAD_AREA, pid, address, &desc)`.
    fn ptrace_get_thread_area(
        &mut self,
        pid: i64,
        address: u64,
    ) -> Result<[u8; USER_DESC_SIZE], i32>;

    /// `ptrace(PTRACE_SET_THREAD_AREA, pid, address, &desc)`.
    fn ptrace_set_thread_area(&mut self, pid: i64, address: u64, desc: &[u8]) -> Result<(), i32>;

    /// `ptrace(PTRACE_GETREGSET, pid, address, &iovec)`: fills @buffer and
    /// returns its new length.
    fn ptrace_getregset(&mut self, pid: i64, address: u64, buffer: &mut [u8])
    -> Result<usize, i32>;

    /// `ptrace(PTRACE_SETREGSET, pid, address, &iovec)`.
    fn ptrace_setregset(&mut self, pid: i64, address: u64, buffer: &[u8]) -> Result<(), i32>;

    /// `ptrace(PTRACE_ARCH_PRCTL, pid, &result, code)`: the result.
    fn ptrace_arch_prctl(&mut self, pid: i64, code: u64) -> Result<u64, i32>;

    /// `sizeof(struct user_regs_struct)` (or of its 32-bit compat file when
    /// in 32-on-64 mode).
    fn regs_size(&self) -> usize;

    /// `sizeof(struct user_fpregs_struct)` (or of its 32-bit compat file).
    fn fpregs_size(&self) -> usize;

    /// `#if defined(ARCH_X86_64) || defined(ARCH_X86)`.
    fn is_x86(&self) -> bool;

    /// `#if defined(ARCH_X86_64)`.
    fn is_x86_64(&self) -> bool;

    /// `is_32on64_mode(tracee)`.
    fn is_32on64_mode(&self) -> bool;

    /// `sizeof_word(tracee)`.
    fn word_size(&self) -> usize;

    /// `handle_tracee_event(ptracee, event)`.
    fn handle_tracee_event(&mut self, ptracee: i32, event: i32) -> i32;

    /// `restart_tracee(ptracee, signal)`: returns whether the ptracee was
    /// really restarted.
    fn restart_tracee(&mut self, ptracee: i32, signal: i32) -> bool;
}

/// Port of `translate_ptrace_enter()`: the ptrace syscall is emulated since
/// it cannot be nested.
///
/// Returns 0 always.
pub fn translate_ptrace_enter(hooks: &mut dyn PtraceHooks) -> i32 {
    hooks.set_sysnum_void();
    0
}

/// Port of `attach_to_ptracer()`: the ptracee side is reset and its tracer
/// is @ptracer, whose ptracees counter is incremented.
pub fn attach_to_ptracer(ptracee: &mut Ptracee, ptracer: &mut Ptracer, ptracer_pid: i32) {
    *ptracee = Ptracee::default();
    ptracee.ptracer = Some(ptracer_pid);
    ptracer.nb_ptracees += 1;
}

/// Port of `detach_from_ptracer()`: the ptracee's tracer is unset and the
/// tracer's ptracees counter is decremented.
pub fn detach_from_ptracer(ptracee: &mut Ptracee, ptracer: &mut Ptracer) {
    ptracee.ptracer = None;
    debug_assert!(ptracer.nb_ptracees > 0);
    ptracer.nb_ptracees = ptracer.nb_ptracees.saturating_sub(1);
}

/// What the port of the request switch needs from the tracee pair.
pub struct TraceePair<'a> {
    /// The tracee that made the ptrace request (the C's `tracee`): the
    /// ptracer in most cases.
    pub tracee: i32,
    /// Its parent (for PTRACE_TRACEME): `tracee->parent->pid`.
    pub parent: i32,
    /// The ptracer-side state of @tracee.
    pub ptracer: &'a mut Ptracer,
    /// The ptracee-side state of @tracee.
    pub ptracee_state: &'a mut Ptracee,
    /// The ptracee's pid, once known.
    pub ptracee: Option<i32>,
}

/// Port of the beginning of `translate_ptrace_exit()`: the TRACEME, ATTACH
/// and SEIZE requests, which set up the emulation.  Returns the C's early
/// return value, or `None` when the request switch has to run.
pub fn translate_ptrace_exit_setup(
    hooks: &mut dyn PtraceHooks,
    tracee: i32,
    parent: i32,
    request: &Request,
    ptracer: &mut Ptracer,
    ptracee_state: &mut Ptracee,
) -> Option<Result<(), i32>> {
    // The TRACEME request is the only one used by a tracee.
    if request.request == request::TRACEME {
        let ptracer_pid = parent;
        let ptracee = tracee;

        // Only one tracer per process, and no self tracing.
        if ptracee_state.ptracer.is_some() || ptracee == ptracer_pid {
            return Some(Err(EPERM));
        }

        // The ptracer's state is this tracee's as_ptracer.
        attach_to_ptracer(ptracee_state, ptracer, ptracer_pid);

        // Detect when the ptracer has gone to wait before the ptracee did
        // the ptrace(TRACEME) request.
        if ptracer.waits_in == WaitsIn::InKernel {
            if hooks.kill_stop(ptracer_pid as i64) {
                // SIGSTOP_IGNORED is a field of the tracee: not modeled here.
                ptracer.waits_in = WaitsIn::InProot;
            } else {
                hooks.warn(&format!("can't wake ptracer {ptracer_pid}"));
            }
        }

        // Disabling seccomp is a tracee field: translate_ptrace_exit() has
        // no hook for it here, the caller does it from the outcome.

        return Some(Ok(()));
    }

    // The ATTACH, SEIZE, and INTERRUPT requests are the only ones where
    // the ptracee is in an unknown state.
    if request.request == request::ATTACH {
        let ptracer_pid = tracee;
        let Some(ptracee) = hooks.get_tracee(request.pid) else {
            return Some(Err(ESRCH));
        };

        if hooks.is_already_traced(ptracee as i64) || ptracee == ptracer_pid {
            return Some(Err(EPERM));
        }

        attach_to_ptracer(ptracee_state, ptracer, ptracer_pid);

        // The tracee is sent a SIGSTOP, but will not necessarily have
        // stopped by the completion of this call.
        hooks.kill_stop(ptracee as i64);

        return Some(Ok(()));
    }

    None
}

/// The part of the request switch that runs after the ptracee is known:
/// returns the C's outcome.
pub fn translate_ptrace_exit_request(
    hooks: &mut dyn PtraceHooks,
    request: &Request,
    ptracer_pid: i32,
    ptracee: i32,
    ptracer: &mut Ptracer,
    ptracee_state: &mut Ptracee,
) -> RequestOutcome {
    use request::*;

    let mut outcome = RequestOutcome::default();
    let pid = ptracee as i64;

    match request.request {
        SYSCALL => {
            ptracee_state.ignore_syscalls = false;
            outcome.forced_signal = forced_signal(request.data);
            outcome.status = 0;
            outcome.restart = true;
        }
        CONT => {
            ptracee_state.ignore_syscalls = true;
            outcome.forced_signal = forced_signal(request.data);
            outcome.status = 0;
            outcome.restart = true;
        }
        SINGLESTEP => {
            outcome.restart_how = Some(SINGLESTEP);
            outcome.forced_signal = forced_signal(request.data);
            outcome.status = 0;
            outcome.restart = true;
        }
        SINGLEBLOCK => {
            outcome.restart_how = Some(SINGLEBLOCK);
            outcome.forced_signal = forced_signal(request.data);
            outcome.status = 0;
            outcome.restart = true;
        }
        DETACH => {
            detach_from_ptracer(ptracee_state, ptracer);
            outcome.status = 0;
            outcome.restart = true;
        }
        KILL => {
            outcome.status = hooks.raw_ptrace(request.request, pid, 0, 0);
            outcome.restart = true;
        }
        SETOPTIONS => {
            ptracee_state.options = request.data;
            outcome.status = 0;
        }
        GETEVENTMSG => match hooks.ptrace_get_event_msg(pid) {
            Err(errno) => outcome.error = Some(errno),
            Ok(result) => {
                if let Err(errno) = hooks.poke_word(request.data, result) {
                    outcome.error = Some(errno);
                } else {
                    outcome.status = 0;
                }
            }
        },
        PEEKUSER | PEEKTEXT | PEEKDATA => {
            let mut address = request.address;
            if request.request == PEEKUSER && hooks.is_32on64_mode() {
                match convert_user_offset(address) {
                    ConvertedOffset::Offset(converted) => address = converted,
                    ConvertedOffset::Unsupported(area) => {
                        hooks.warn(&format!("ptrace user area '{area}' not supported yet"));
                        outcome.error = Some(-EIO);
                        return outcome;
                    }
                }
            }
            address = untag_pointer(address);
            match hooks.raw_ptrace_peek(request.request, pid, address) {
                Err(errno) => outcome.error = Some(errno),
                Ok(result) => {
                    if let Err(errno) = hooks.poke_word(request.data, result) {
                        outcome.error = Some(errno);
                    } else {
                        outcome.status = 0;
                    }
                }
            }
        }
        POKEUSER => {
            let mut address = request.address;
            if hooks.is_32on64_mode() {
                match convert_user_offset(address) {
                    ConvertedOffset::Offset(converted) => address = converted,
                    ConvertedOffset::Unsupported(area) => {
                        hooks.warn(&format!("ptrace user area '{area}' not supported yet"));
                        outcome.error = Some(-EIO);
                        return outcome;
                    }
                }
            }
            match hooks.raw_ptrace(request.request, pid, address, request.data) {
                status if status < 0 => outcome.error = Some(status),
                status => outcome.status = status,
            }
        }
        POKETEXT | POKEDATA => {
            let address = untag_pointer(request.address);
            let mut data = request.data;
            if hooks.is_32on64_mode() {
                match hooks.raw_ptrace_peek(PEEKDATA, pid, address) {
                    Err(errno) => {
                        outcome.error = Some(errno);
                        return outcome;
                    }
                    Ok(tmp) => data |= tmp & 0xFFFF_FFFF_0000_0000,
                }
            }
            match hooks.raw_ptrace(request.request, pid, address, data) {
                status if status < 0 => outcome.error = Some(status),
                status => outcome.status = status,
            }
        }
        GETSIGINFO => match hooks.ptrace_getsiginfo(pid) {
            Err(errno) => outcome.error = Some(errno),
            Ok(siginfo) => match hooks.write_data(request.data, &siginfo) {
                Err(errno) => outcome.error = Some(errno),
                Ok(()) => outcome.status = 0,
            },
        },
        SETSIGINFO => {
            let mut siginfo = [0u8; SIGINFO_SIZE];
            match hooks.read_data(request.data, &mut siginfo) {
                Err(errno) => outcome.error = Some(errno),
                Ok(()) => match hooks.ptrace_setsiginfo(pid, &siginfo) {
                    Err(errno) => outcome.error = Some(errno),
                    Ok(()) => outcome.status = 0,
                },
            }
        }
        GETREGS => {
            let (regs, _) = match hooks.ptrace_getregs(pid) {
                Err(errno) => {
                    outcome.error = Some(errno);
                    return outcome;
                }
                Ok(regs) => regs,
            };
            let buffer = if hooks.is_32on64_mode() {
                let mut regs32 = [0u32; USER32_NB_REGS];
                let mut regs64 = regs;
                convert_user_regs_struct(false, &mut regs64, &mut regs32);
                let mut buffer = Vec::new();
                for reg in regs32 {
                    buffer.extend_from_slice(&reg.to_ne_bytes());
                }
                buffer
            } else {
                let mut buffer = Vec::new();
                for reg in regs {
                    buffer.extend_from_slice(&reg.to_ne_bytes());
                }
                buffer
            };
            match hooks.write_data(request.data, &buffer) {
                Err(errno) => outcome.error = Some(errno),
                Ok(()) => outcome.status = 0,
            }
        }
        SETREGS => {
            let mut buffer = vec![0u8; hooks.regs_size()];
            match hooks.read_data(request.data, &mut buffer) {
                Err(errno) => outcome.error = Some(errno),
                Ok(()) => {
                    let regs = if hooks.is_32on64_mode() {
                        let mut regs: UserRegs = [0; USER64_NB_REGS];
                        let mut regs32 = [0u32; USER32_NB_REGS];
                        for (index, reg) in regs32.iter_mut().enumerate() {
                            let start = index * 4;
                            *reg = u32::from_ne_bytes(buffer[start..start + 4].try_into().unwrap());
                        }
                        convert_user_regs_struct(true, &mut regs, &mut regs32);
                        regs
                    } else {
                        // The buffer is hooks.regs_size(): a shorter one cannot
                        // hold the x86_64 user_regs_struct, and indexing past its
                        // end would abort proot.
                        if buffer.len() < USER64_NB_REGS * 8 {
                            outcome.error = Some(-EINVAL);
                            return outcome;
                        }
                        let mut regs: UserRegs = [0; USER64_NB_REGS];
                        for (index, reg) in regs.iter_mut().enumerate() {
                            let start = index * 8;
                            *reg = u64::from_ne_bytes(buffer[start..start + 8].try_into().unwrap());
                        }
                        regs
                    };
                    match hooks.ptrace_setregs(pid, &regs) {
                        Err(errno) => outcome.error = Some(errno),
                        Ok(()) => outcome.status = 0,
                    }
                }
            }
        }
        GETFPREGS => {
            let (fpregs, _) = match hooks.ptrace_getfpregs(pid) {
                Err(errno) => {
                    outcome.error = Some(errno);
                    return outcome;
                }
                Ok(fpregs) => fpregs,
            };
            let buffer = if hooks.is_32on64_mode() {
                // TODO in the C: convert_user_fpregs_struct() is not
                // implemented, the buffer is zeroed and a warning is printed.
                hooks.warn(&format!(
                    "ptrace 32-bit request '{}' not supported on 64-bit yet",
                    stringify_ptrace(request.request)
                ));
                vec![0u8; USER32_NB_FPREGS * 4]
            } else {
                let mut buffer = Vec::new();
                for reg in fpregs {
                    buffer.extend_from_slice(&reg.to_ne_bytes());
                }
                buffer
            };
            match hooks.write_data(request.data, &buffer) {
                Err(errno) => outcome.error = Some(errno),
                Ok(()) => outcome.status = 0,
            }
        }
        SETFPREGS => {
            let mut buffer = vec![0u8; hooks.fpregs_size()];
            match hooks.read_data(request.data, &mut buffer) {
                Err(errno) => outcome.error = Some(errno),
                Ok(()) => {
                    if hooks.is_32on64_mode() {
                        // TODO in the C: same as above, but it gives up.
                        hooks.warn(&format!(
                            "ptrace 32-bit request '{}' not supported on 64-bit yet",
                            stringify_ptrace(request.request)
                        ));
                        outcome.error = Some(-ENOTSUP);
                        return outcome;
                    }
                    let mut fpregs = vec![0u64; buffer.len() / 8];
                    for (index, reg) in fpregs.iter_mut().enumerate() {
                        let start = index * 8;
                        *reg = u64::from_ne_bytes(buffer[start..start + 8].try_into().unwrap());
                    }
                    match hooks.ptrace_setfpregs(pid, &fpregs) {
                        Err(errno) => outcome.error = Some(errno),
                        Ok(()) => outcome.status = 0,
                    }
                }
            }
        }
        GET_THREAD_AREA if hooks.is_x86() => {
            match hooks.ptrace_get_thread_area(pid, request.address) {
                Err(errno) => outcome.error = Some(errno),
                Ok(desc) => match hooks.write_data(request.data, &desc) {
                    Err(errno) => outcome.error = Some(errno),
                    Ok(()) => outcome.status = 0,
                },
            }
        }
        SET_THREAD_AREA if hooks.is_x86() => {
            let mut desc = [0u8; USER_DESC_SIZE];
            match hooks.read_data(request.data, &mut desc) {
                Err(errno) => outcome.error = Some(errno),
                Ok(()) => match hooks.ptrace_set_thread_area(pid, request.address, &desc) {
                    Err(errno) => outcome.error = Some(errno),
                    Ok(()) => outcome.status = 0,
                },
            }
        }
        GETREGSET => {
            let word_size = hooks.word_size() as u64;
            let remote_iovec_base = match hooks.peek_word(request.data) {
                Err(errno) => {
                    outcome.error = Some(errno);
                    return outcome;
                }
                Ok(word) => word,
            };
            let mut remote_iovec_len = match hooks.peek_word(request.data + word_size) {
                Err(errno) => {
                    outcome.error = Some(errno);
                    return outcome;
                }
                Ok(word) => word,
            };
            let mut local = Vec::new();
            if local.try_reserve_exact(remote_iovec_len as usize).is_err() {
                outcome.error = Some(-ENOMEM);
                return outcome;
            }
            local.resize(remote_iovec_len as usize, 0);
            match hooks.ptrace_getregset(pid, request.address, &mut local) {
                Err(errno) => {
                    outcome.error = Some(errno);
                    return outcome;
                }
                Ok(len) => {
                    remote_iovec_len = remote_iovec_len.min(len as u64);
                    local.truncate(remote_iovec_len as usize);
                }
            }
            if let Err(errno) = hooks.writev_data(remote_iovec_base, &local) {
                outcome.error = Some(errno);
                return outcome;
            }
            match hooks.poke_word(request.data + word_size, remote_iovec_len) {
                Err(errno) => outcome.error = Some(errno),
                Ok(()) => outcome.status = 0,
            }
        }
        SETREGSET => {
            let word_size = hooks.word_size() as u64;
            let remote_iovec_base = match hooks.peek_word(request.data) {
                Err(errno) => {
                    outcome.error = Some(errno);
                    return outcome;
                }
                Ok(word) => word,
            };
            let remote_iovec_len = match hooks.peek_word(request.data + word_size) {
                Err(errno) => {
                    outcome.error = Some(errno);
                    return outcome;
                }
                Ok(word) => word,
            };
            let mut local = Vec::new();
            if local.try_reserve_exact(remote_iovec_len as usize).is_err() {
                outcome.error = Some(-ENOMEM);
                return outcome;
            }
            local.resize(remote_iovec_len as usize, 0);
            if let Err(errno) = hooks.read_data(remote_iovec_base, &mut local) {
                outcome.error = Some(errno);
                return outcome;
            }
            match hooks.ptrace_setregset(pid, request.address, &local) {
                Err(errno) => outcome.error = Some(errno),
                Ok(()) => outcome.status = 0,
            }
        }
        GETVFPREGS | GETFPXREGS => {
            hooks.warn(&format!(
                "ptrace request '{}' not supported yet",
                stringify_ptrace(request.request)
            ));
            outcome.error = Some(-ENOTSUP);
        }
        ARCH_PRCTL if hooks.is_x86_64() => match request.data {
            ARCH_GET_GS | ARCH_GET_FS => match hooks.ptrace_arch_prctl(pid, request.data) {
                Err(errno) => outcome.error = Some(errno),
                Ok(result) => match hooks.poke_word(request.address, result) {
                    Err(errno) => outcome.error = Some(errno),
                    Ok(()) => outcome.status = 0,
                },
            },
            ARCH_SET_GS | ARCH_SET_FS => {
                hooks.warn(&format!(
                    "ptrace request '{}' ARCH_SET{{G,F}}S not supported yet",
                    stringify_ptrace(request.request)
                ));
                outcome.error = Some(-ENOTSUP);
            }
            _ => outcome.error = Some(-ENOTSUP),
        },
        SET_SYSCALL => {
            match hooks.raw_ptrace(request.request, pid, request.address, request.data) {
                status if status < 0 => outcome.error = Some(status),
                status => outcome.status = status,
            }
        }
        _ => {
            hooks.warn(&format!(
                "ptrace request '{}' not supported yet",
                stringify_ptrace(request.request)
            ));
            outcome.error = Some(-ENOTSUP);
        }
    }

    // Now, the initial tracee's event can be handled.
    if outcome.restart {
        let signal = if ptracee_state.event4_proot.pending {
            hooks.handle_tracee_event(ptracee, ptracee_state.event4_proot.value)
        } else {
            ptracee_state.event4_proot.value
        };

        // The restarting signal from the ptracer overrides the restarting
        // signal from PRoot.
        let signal = outcome.forced_signal.unwrap_or(signal);
        // `restarted = restart_tracee(...); if (!restarted) keep_stopped = false;`
        outcome.keep_stopped = hooks.restart_tracee(ptracee, signal);
    }

    let _ = ptracer;
    let _ = ptracer_pid;
    outcome
}

/// The C's `forced_signal = (int) data` with `-1` meaning "none": the C
/// initializes `forced_signal = -1` and sets it from `data` in the restart
/// cases.
fn forced_signal(data: u64) -> Option<i32> {
    let signal = data as i32;
    if signal == -1 { None } else { Some(signal) }
}

/// `untag_pointer(address)`: clears the top byte tag on AArch64
/// (top-byte-ignore), a no-op elsewhere.
pub fn untag_pointer(address: u64) -> u64 {
    address & 0x00FF_FFFF_FFFF_FFFF
}

/// `ARCH_GET_GS`, `ARCH_GET_FS`, `ARCH_SET_GS`, `ARCH_SET_FS`.
pub const ARCH_GET_GS: u64 = 0x1001;
pub const ARCH_GET_FS: u64 = 0x1002;
pub const ARCH_SET_GS: u64 = 0x1001 | 0x2000;
pub const ARCH_SET_FS: u64 = 0x1002 | 0x2000;

/// `sizeof(siginfo_t)` (x86_64) and `sizeof(struct user_desc)`.
pub const SIGINFO_SIZE: usize = 128;
pub const USER_DESC_SIZE: usize = 16;

/// A 64-bit register file, as `struct user_regs_struct` indexed.
pub type UserRegs = [u64; USER64_NB_REGS];

/// `USER64_NB_REGS`: the number of `unsigned long long` of `struct
/// user_regs_struct` (x86_64).
pub const USER64_NB_REGS: usize = 27;

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct FakeHooks {
        tracee: Option<i32>,
        stopped: Option<i32>,
        traced: bool,
        no_exe: bool,
        is_32on64: bool,
        warnings: Vec<String>,
        poked: Vec<(u64, u64)>,
        written: Vec<(u64, Vec<u8>)>,
        read: Vec<u8>,
        ptrace_result: i32,
        event_msg: u64,
        restarted: Vec<(i32, i32)>,
        handled: Vec<(i32, i32)>,
        event: i32,
        void_sysnum: bool,
        killed: Vec<i64>,
        last_poke_data: Option<u64>,
        restart_succeeds: bool,
        regs_size: usize,
    }

    impl PtraceHooks for FakeHooks {
        fn get_tracee(&self, _pid: i64) -> Option<i32> {
            self.tracee
        }
        fn has_no_exe(&self, _pid: i32) -> bool {
            self.no_exe
        }
        fn get_stopped_ptracee(&self, _pid: i64) -> Option<i32> {
            self.stopped
        }
        fn is_self(&self, pid: i64) -> bool {
            Some(pid as i32) == self.tracee
        }
        fn is_already_traced(&self, _pid: i64) -> bool {
            self.traced
        }
        fn kill_stop(&mut self, pid: i64) -> bool {
            self.killed.push(pid);
            true
        }
        fn warn(&mut self, message: &str) {
            self.warnings.push(message.to_string());
        }
        fn set_sysnum_void(&mut self) {
            self.void_sysnum = true;
        }
        fn raw_ptrace(&mut self, _request: u64, _pid: i64, _address: u64, data: u64) -> i32 {
            self.last_poke_data = Some(data);
            self.ptrace_result
        }
        fn raw_ptrace_peek(&mut self, _request: u64, _pid: i64, _address: u64) -> Result<u64, i32> {
            if self.ptrace_result < 0 {
                Err(-self.ptrace_result)
            } else {
                Ok(0xdead_beef_0000_0001)
            }
        }
        fn ptrace_get_event_msg(&mut self, _pid: i64) -> Result<u64, i32> {
            Ok(self.event_msg)
        }
        fn poke_word(&mut self, address: u64, value: u64) -> Result<(), i32> {
            self.poked.push((address, value));
            Ok(())
        }
        fn peek_word(&mut self, _address: u64) -> Result<u64, i32> {
            Ok(0x1000)
        }
        fn write_data(&mut self, address: u64, data: &[u8]) -> Result<(), i32> {
            self.written.push((address, data.to_vec()));
            Ok(())
        }
        fn read_data(&mut self, _address: u64, data: &mut [u8]) -> Result<(), i32> {
            for (slot, byte) in data.iter_mut().zip(self.read.iter()) {
                *slot = *byte;
            }
            Ok(())
        }
        fn writev_data(&mut self, address: u64, data: &[u8]) -> Result<(), i32> {
            self.written.push((address, data.to_vec()));
            Ok(())
        }
        fn is_32on64_mode(&self) -> bool {
            self.is_32on64
        }
        fn word_size(&self) -> usize {
            8
        }
        fn handle_tracee_event(&mut self, ptracee: i32, event: i32) -> i32 {
            self.handled.push((ptracee, event));
            self.event
        }
        fn restart_tracee(&mut self, ptracee: i32, signal: i32) -> bool {
            self.restarted.push((ptracee, signal));
            self.restart_succeeds
        }
        fn regs_size(&self) -> usize {
            self.regs_size
        }
        fn fpregs_size(&self) -> usize {
            27 * 8
        }
        fn is_x86(&self) -> bool {
            true
        }
        fn is_x86_64(&self) -> bool {
            true
        }
        fn ptrace_getsiginfo(&mut self, _pid: i64) -> Result<[u8; SIGINFO_SIZE], i32> {
            Ok([0x42; SIGINFO_SIZE])
        }
        fn ptrace_setsiginfo(&mut self, _pid: i64, _siginfo: &[u8]) -> Result<(), i32> {
            Ok(())
        }
        fn ptrace_getregs(&mut self, _pid: i64) -> Result<(UserRegs, usize), i32> {
            let mut regs = [0u64; USER64_NB_REGS];
            regs[16] = 0x40_0000; // rip
            regs[19] = 0x7fff_0000; // rsp
            Ok((regs, USER64_NB_REGS * 8))
        }
        fn ptrace_setregs(&mut self, _pid: i64, _regs: &UserRegs) -> Result<(), i32> {
            Ok(())
        }
        fn ptrace_getfpregs(&mut self, _pid: i64) -> Result<(Vec<u64>, usize), i32> {
            Ok((vec![0; 27], 27 * 8))
        }
        fn ptrace_setfpregs(&mut self, _pid: i64, _fpregs: &[u64]) -> Result<(), i32> {
            Ok(())
        }
        fn ptrace_get_thread_area(
            &mut self,
            _pid: i64,
            _address: u64,
        ) -> Result<[u8; USER_DESC_SIZE], i32> {
            Ok([0x11; USER_DESC_SIZE])
        }
        fn ptrace_set_thread_area(
            &mut self,
            _pid: i64,
            _address: u64,
            _desc: &[u8],
        ) -> Result<(), i32> {
            Ok(())
        }
        fn ptrace_getregset(
            &mut self,
            _pid: i64,
            _address: u64,
            buffer: &mut [u8],
        ) -> Result<usize, i32> {
            Ok(buffer.len().min(8))
        }
        fn ptrace_setregset(
            &mut self,
            _pid: i64,
            _address: u64,
            _buffer: &[u8],
        ) -> Result<(), i32> {
            Ok(())
        }
        fn ptrace_arch_prctl(&mut self, _pid: i64, _code: u64) -> Result<u64, i32> {
            Ok(0x1234)
        }
    }

    #[test]
    fn enter_cancels_the_ptrace_syscall() {
        let mut hooks = FakeHooks::default();
        assert_eq!(translate_ptrace_enter(&mut hooks), 0);
        assert!(hooks.void_sysnum);
    }

    #[test]
    fn attach_and_detach_bookkeeping() {
        let mut ptracee = Ptracee::default();
        let mut ptracer = Ptracer::default();
        attach_to_ptracer(&mut ptracee, &mut ptracer, 10);
        assert_eq!(ptracee.ptracer, Some(10));
        assert_eq!(ptracer.nb_ptracees, 1);
        detach_from_ptracer(&mut ptracee, &mut ptracer);
        assert_eq!(ptracee.ptracer, None);
        assert_eq!(ptracer.nb_ptracees, 0);
    }

    #[test]
    fn attach_resets_the_ptracee_state() {
        let mut ptracee = Ptracee {
            options: 0xff,
            is_zombie: true,
            ..Ptracee::default()
        };
        let mut ptracer = Ptracer::default();
        attach_to_ptracer(&mut ptracee, &mut ptracer, 10);
        assert_eq!(ptracee.options, 0);
        assert!(!ptracee.is_zombie);
    }

    #[test]
    fn tracme_attaches_to_the_parent() {
        let mut hooks = FakeHooks::default();
        let mut ptracer = Ptracer::default();
        let mut ptracee = Ptracee::default();
        let request = Request::from_args(request::TRACEME, 0, 0, 0, false);
        let result =
            translate_ptrace_exit_setup(&mut hooks, 5, 5, &request, &mut ptracer, &mut ptracee);
        // A tracee cannot trace itself.
        assert_eq!(result, Some(Err(EPERM)));

        let result =
            translate_ptrace_exit_setup(&mut hooks, 5, 9, &request, &mut ptracer, &mut ptracee);
        assert_eq!(result, Some(Ok(())));
        assert_eq!(ptracee.ptracer, Some(9));
        assert_eq!(ptracer.nb_ptracees, 1);
    }

    #[test]
    fn tracme_wakes_a_ptracer_waiting_in_the_kernel() {
        let mut hooks = FakeHooks::default();
        let mut ptracer = Ptracer {
            waits_in: WaitsIn::InKernel,
            ..Ptracer::default()
        };
        let mut ptracee = Ptracee::default();
        let request = Request::from_args(request::TRACEME, 0, 0, 0, false);
        assert_eq!(
            translate_ptrace_exit_setup(&mut hooks, 5, 9, &request, &mut ptracer, &mut ptracee),
            Some(Ok(()))
        );
        assert_eq!(ptracer.waits_in, WaitsIn::InProot);
        assert_eq!(hooks.killed, vec![9]);
    }

    #[test]
    fn attach_requires_a_known_tracee() {
        let mut hooks = FakeHooks::default();
        let mut ptracer = Ptracer::default();
        let mut ptracee = Ptracee::default();
        let request = Request::from_args(request::ATTACH, 42, 0, 0, false);
        assert_eq!(
            translate_ptrace_exit_setup(&mut hooks, 5, 0, &request, &mut ptracer, &mut ptracee),
            Some(Err(ESRCH))
        );

        hooks.tracee = Some(42);
        hooks.traced = true;
        assert_eq!(
            translate_ptrace_exit_setup(&mut hooks, 5, 0, &request, &mut ptracer, &mut ptracee),
            Some(Err(EPERM))
        );
    }

    #[test]
    fn setregs_with_a_short_buffer_is_rejected() {
        // The hooks can report a buffer shorter than the 27 u64 of the x86_64
        // user_regs_struct (arm64 reports 68 bytes today): parsing must not
        // index past its end.
        let mut hooks = FakeHooks {
            regs_size: 17 * 4,
            read: vec![0u8; 17 * 4],
            ..FakeHooks::default()
        };
        let request = Request::from_args(request::SETREGS, 42, 0x100, 0x200, false);
        let mut ptracer = Ptracer::default();
        let mut ptracee = Ptracee::default();
        let outcome =
            translate_ptrace_exit_request(&mut hooks, &request, 5, 42, &mut ptracer, &mut ptracee);
        assert_eq!(outcome.error, Some(-EINVAL));
    }

    #[test]
    fn syscall_restart_clears_ignore_syscalls() {
        let mut hooks = FakeHooks {
            restart_succeeds: true,
            ..FakeHooks::default()
        };
        let mut ptracer = Ptracer::default();
        let mut ptracee = Ptracee {
            ignore_syscalls: true,
            event4_proot: Event {
                value: 7,
                pending: true,
            },
            ..Ptracee::default()
        };
        hooks.event = 9;
        let request = Request::from_args(request::SYSCALL, 42, 0, 0x1234, false);
        let outcome =
            translate_ptrace_exit_request(&mut hooks, &request, 5, 42, &mut ptracer, &mut ptracee);
        assert_eq!(outcome.status, 0);
        assert!(!ptracee.ignore_syscalls);
        // The ptracer's signal overrides PRoot's.
        assert_eq!(hooks.restarted, vec![(42, 0x1234)]);
        assert_eq!(hooks.handled, vec![(42, 7)]);
        assert!(outcome.keep_stopped);
    }

    #[test]
    fn a_failed_restart_does_not_keep_the_ptracee_stopped() {
        let mut hooks = FakeHooks {
            restart_succeeds: false,
            ..FakeHooks::default()
        };
        let mut ptracer = Ptracer::default();
        let mut ptracee = Ptracee::default();
        let request = Request::from_args(request::CONT, 42, 0, 0, false);
        let outcome =
            translate_ptrace_exit_request(&mut hooks, &request, 5, 42, &mut ptracer, &mut ptracee);
        // The C: `restarted = restart_tracee(...); if (!restarted)
        // keep_stopped = false;`
        assert!(!outcome.keep_stopped);
    }

    #[test]
    fn cont_sets_ignore_syscalls() {
        let mut hooks = FakeHooks::default();
        let mut ptracer = Ptracer::default();
        let mut ptracee = Ptracee::default();
        let request = Request::from_args(request::CONT, 42, 0, 0, false);
        translate_ptrace_exit_request(&mut hooks, &request, 5, 42, &mut ptracer, &mut ptracee);
        assert!(ptracee.ignore_syscalls);
        // data == 0 is a signal to deliver (SIG_0), not "none".
        assert_eq!(hooks.restarted, vec![(42, 0)]);
    }

    #[test]
    fn detach_stops_tracing() {
        let mut hooks = FakeHooks::default();
        let mut ptracer = Ptracer {
            nb_ptracees: 1,
            ..Ptracer::default()
        };
        let mut ptracee = Ptracee {
            ptracer: Some(5),
            ..Ptracee::default()
        };
        let request = Request::from_args(request::DETACH, 42, 0, 0, false);
        translate_ptrace_exit_request(&mut hooks, &request, 5, 42, &mut ptracer, &mut ptracee);
        assert_eq!(ptracee.ptracer, None);
        assert_eq!(ptracer.nb_ptracees, 0);
        assert_eq!(hooks.restarted.len(), 1);
    }

    #[test]
    fn setoptions_is_stored_and_not_restarted() {
        let mut hooks = FakeHooks::default();
        let mut ptracer = Ptracer::default();
        let mut ptracee = Ptracee::default();
        let request = Request::from_args(request::SETOPTIONS, 42, 0, 0xff, false);
        let outcome =
            translate_ptrace_exit_request(&mut hooks, &request, 5, 42, &mut ptracer, &mut ptracee);
        assert_eq!(outcome.status, 0);
        assert_eq!(ptracee.options, 0xff);
        assert!(hooks.restarted.is_empty());
    }

    #[test]
    fn geteventmsg_pokes_the_message() {
        let mut hooks = FakeHooks {
            event_msg: 0xabcd,
            ..FakeHooks::default()
        };
        let mut ptracer = Ptracer::default();
        let mut ptracee = Ptracee::default();
        let request = Request::from_args(request::GETEVENTMSG, 42, 0, 0x100, false);
        translate_ptrace_exit_request(&mut hooks, &request, 5, 42, &mut ptracer, &mut ptracee);
        assert_eq!(hooks.poked, vec![(0x100, 0xabcd)]);
    }

    #[test]
    fn peek_pokes_the_word() {
        let mut hooks = FakeHooks::default();
        let mut ptracer = Ptracer::default();
        let mut ptracee = Ptracee::default();
        let request =
            Request::from_args(request::PEEKDATA, 42, 0xdead_beef_0000_1234, 0x100, false);
        translate_ptrace_exit_request(&mut hooks, &request, 5, 42, &mut ptracer, &mut ptracee);
        // The address is untagged before the real ptrace.
        assert_eq!(hooks.poked, vec![(0x100, 0xdead_beef_0000_0001)]);
    }

    #[test]
    fn peekuser_converts_the_32_bit_offset() {
        let mut hooks = FakeHooks {
            is_32on64: true,
            ..FakeHooks::default()
        };
        let mut ptracer = Ptracer::default();
        let mut ptracee = Ptracee::default();
        // Offset 0 is ebx: the 64-bit offset is 5 * 8.
        let request = Request::from_args(request::PEEKUSER, 42, 0, 0x100, false);
        translate_ptrace_exit_request(&mut hooks, &request, 5, 42, &mut ptracer, &mut ptracee);
        assert_eq!(hooks.poked.len(), 1);

        // An unknown offset is -EIO.
        let request = Request::from_args(request::PEEKUSER, 42, 0x1000, 0x100, false);
        let outcome =
            translate_ptrace_exit_request(&mut hooks, &request, 5, 42, &mut ptracer, &mut ptracee);
        assert_eq!(outcome.error, Some(-EIO));
    }

    #[test]
    fn a_failed_poke_keeps_the_c_negative_errno() {
        // The C returns -errno from a failed ptrace request, and the caller
        // pokes that value into the result register: it must not be flipped
        // to +errno (which the guest would read as success).
        let mut hooks = FakeHooks {
            ptrace_result: -EIO,
            ..FakeHooks::default()
        };
        let request = Request::from_args(request::POKEUSER, 42, 0, 0, false);
        let mut ptracer = Ptracer::default();
        let mut ptracee = Ptracee::default();
        let outcome =
            translate_ptrace_exit_request(&mut hooks, &request, 5, 42, &mut ptracer, &mut ptracee);
        assert_eq!(outcome.error, Some(-EIO));
    }

    #[test]
    fn poketext_merges_the_upper_word_in_32_on_64_mode() {
        let mut hooks = FakeHooks {
            is_32on64: true,
            ..FakeHooks::default()
        };
        let mut ptracer = Ptracer::default();
        let mut ptracee = Ptracee::default();
        let request = Request::from_args(request::POKEDATA, 42, 0x1000, 0x1, false);
        translate_ptrace_exit_request(&mut hooks, &request, 5, 42, &mut ptracer, &mut ptracee);
        assert_eq!(hooks.last_poke_data, Some(0xdead_beef_0000_0001));
    }

    #[test]
    fn getsiginfo_writes_the_siginfo() {
        let mut hooks = FakeHooks::default();
        let mut ptracer = Ptracer::default();
        let mut ptracee = Ptracee::default();
        let request = Request::from_args(request::GETSIGINFO, 42, 0, 0x200, false);
        translate_ptrace_exit_request(&mut hooks, &request, 5, 42, &mut ptracer, &mut ptracee);
        assert_eq!(hooks.written, vec![(0x200, vec![0x42; SIGINFO_SIZE])]);
    }

    #[test]
    fn getregs_writes_the_64_bit_file() {
        let mut hooks = FakeHooks::default();
        let mut ptracer = Ptracer::default();
        let mut ptracee = Ptracee::default();
        let request = Request::from_args(request::GETREGS, 42, 0, 0x300, false);
        translate_ptrace_exit_request(&mut hooks, &request, 5, 42, &mut ptracer, &mut ptracee);
        let (address, data) = &hooks.written[0];
        assert_eq!(*address, 0x300);
        assert_eq!(data.len(), USER64_NB_REGS * 8);
        let rip = u64::from_ne_bytes(data[16 * 8..][..8].try_into().unwrap());
        assert_eq!(rip, 0x40_0000);
    }

    #[test]
    fn getregs_in_32_on_64_mode_writes_only_the_32_bit_file() {
        let mut hooks = FakeHooks {
            is_32on64: true,
            ..FakeHooks::default()
        };
        let mut ptracer = Ptracer::default();
        let mut ptracee = Ptracee::default();
        let request = Request::from_args(request::GETREGS, 42, 0, 0x300, false);
        translate_ptrace_exit_request(&mut hooks, &request, 5, 42, &mut ptracer, &mut ptracee);
        assert_eq!(hooks.written[0].1.len(), USER32_NB_REGS * 4);
    }

    #[test]
    fn unsupported_requests_are_enotsup() {
        let mut hooks = FakeHooks::default();
        let mut ptracer = Ptracer::default();
        let mut ptracee = Ptracee::default();
        let request = Request::from_args(request::GETVFPREGS, 42, 0, 0, false);
        let outcome =
            translate_ptrace_exit_request(&mut hooks, &request, 5, 42, &mut ptracer, &mut ptracee);
        assert_eq!(outcome.error, Some(-ENOTSUP));
        assert_eq!(hooks.warnings.len(), 1);

        let request = Request::from_args(0x9999, 42, 0, 0, false);
        let outcome =
            translate_ptrace_exit_request(&mut hooks, &request, 5, 42, &mut ptracer, &mut ptracee);
        assert_eq!(outcome.error, Some(-ENOTSUP));
    }

    #[test]
    fn arch_prctl_get_fs_pokes_the_value() {
        let mut hooks = FakeHooks::default();
        let mut ptracer = Ptracer::default();
        let mut ptracee = Ptracee::default();
        let request = Request::from_args(request::ARCH_PRCTL, 42, 0x400, ARCH_GET_FS, false);
        translate_ptrace_exit_request(&mut hooks, &request, 5, 42, &mut ptracer, &mut ptracee);
        assert_eq!(hooks.poked, vec![(0x400, 0x1234)]);

        let request = Request::from_args(request::ARCH_PRCTL, 42, 0x400, ARCH_SET_FS, false);
        let outcome =
            translate_ptrace_exit_request(&mut hooks, &request, 5, 42, &mut ptracer, &mut ptracee);
        assert_eq!(outcome.error, Some(-ENOTSUP));
    }

    #[test]
    fn getregset_updates_the_vector_and_its_length() {
        let mut hooks = FakeHooks::default();
        let mut ptracer = Ptracer::default();
        let mut ptracee = Ptracee::default();
        let request = Request::from_args(request::GETREGSET, 42, 2, 0x500, false);
        translate_ptrace_exit_request(&mut hooks, &request, 5, 42, &mut ptracer, &mut ptracee);
        // The remote iovec base (0x1000) got the content, truncated to 8.
        assert_eq!(hooks.written, vec![(0x1000, vec![0; 8])]);
        // And its length (0x1000) was shortened to 8 at data + word size.
        assert_eq!(hooks.poked, vec![(0x508, 8)]);
    }

    #[test]
    fn request_pid_sign_extension() {
        let request = Request::from_args(0, 0xFFFF_FFFF, 0, 0, true);
        assert_eq!(request.pid, -1);
        let request = Request::from_args(0, 0xFFFF_FFFF, 0, 0, false);
        assert_eq!(request.pid, 0xFFFF_FFFF);
    }

    #[test]
    fn request_names() {
        assert_eq!(stringify_ptrace(request::TRACEME), "PTRACE_TRACEME");
        assert_eq!(stringify_ptrace(request::GETREGSET), "PTRACE_GETREGSET");
        assert_eq!(stringify_ptrace(0x9999), "PTRACE_???");
    }

    #[test]
    fn pointer_tagging() {
        assert_eq!(untag_pointer(0xde00_0000_0000_1234), 0x0000_0000_0000_1234);
        assert_eq!(untag_pointer(0x7fff_0000), 0x7fff_0000);
    }
}
