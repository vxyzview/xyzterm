//! The app's adapter for the ptrace emulation (`ptrace/ptrace.c`,
//! `ptrace/wait.c`): the hooks of `ptrace-rs` and `ptrace-wait-rs` over the
//! syscall stage's registers, its tracee state (which reaches the tracee
//! registry and the event state) and the chained syscalls.
//!
//! The C works on one `Tracee` struct; here the ptracer's registers and
//! memory belong to the stage, the ptracee's to the real `ptrace(2)` calls of
//! `live-rs`, and the bookkeeping to the registry.  The operations that need
//! another tracee's restart state are queued for the event loop
//! ([`syscall_rs::PtraceRequest`]).

use chain_rs::Chain;
use live_rs::LiveTracee;
use live_rs::ptrace_hooks::LivePtraceHooks;
use ptrace_rs::PtraceHooks;
use ptrace_wait_rs::PtracerHooks;
use reg_rs::Arch;
use syscall_rs::{PtraceRequest, Reg, SyscallRegs, TraceeState};
use tracee_registry_rs::{WALL, WaitStatusUpdate};

/// The hooks of one ptrace or wait translation.
pub struct StagePtraceHooks<'a> {
    /// The tracee's registers: the ptracer's in the exit stage.
    pub regs: &'a mut dyn SyscallRegs,
    /// The tracee state of the translation.
    pub tracee: &'a mut dyn TraceeState,
    /// `tracee->pid`.
    pub pid: i32,
    /// The architecture of the process.
    pub arch: Arch,
    /// `tracee->chain`, for the chained restarts.
    pub chain: &'a mut Chain,
    /// The PRoot event `handle_tracee_event()` was asked to handle, until
    /// the restart is queued.
    pending_event: Option<i32>,
    /// The ptracee restart to queue once the request is translated:
    /// `(ptracee, signal, pending event)`.
    pending_restart: Option<(i32, i32, Option<i32>)>,
}

impl<'a> StagePtraceHooks<'a> {
    pub fn new(
        regs: &'a mut dyn SyscallRegs,
        tracee: &'a mut dyn TraceeState,
        pid: i32,
        arch: Arch,
        chain: &'a mut Chain,
    ) -> Self {
        StagePtraceHooks {
            regs,
            tracee,
            pid,
            arch,
            chain,
            pending_event: None,
            pending_restart: None,
        }
    }

    /// The real `ptrace(2)` transport of @pid.
    fn ptracee_hooks(&self, pid: i32) -> LivePtraceHooks {
        let arch = if self.arch == Arch::X86_64 {
            abi_rs::Arch::X86_64
        } else {
            abi_rs::Arch::Arm64
        };
        let mut hooks = LivePtraceHooks::new(LiveTracee { pid }, arch);
        // The C passes the ptracer's own registers to the hooks.
        hooks.is_32on64 = self.regs.is_32on64_mode();
        hooks
    }

    /// `note(tracee, WARNING, INTERNAL, message)`.
    fn note_warning(&self, message: &str) {
        let note = cli_rs::Note {
            severity: cli_rs::Severity::Warning,
            origin: cli_rs::Origin::Internal,
            message: message.to_string(),
            errno: None,
        };
        eprintln!("{}", note.line("proot"));
    }

    /// `restart_original_syscall(ptracer)`: chain the ptracer's original
    /// syscall so the kernel runs it again.
    fn restart_original_syscall(&mut self) {
        let sysnum = self.regs.original_sysnum();
        let args = [
            self.regs.peek(true, Reg::Arg1),
            self.regs.peek(true, Reg::Arg2),
            self.regs.peek(true, Reg::Arg3),
            self.regs.peek(true, Reg::Arg4),
            self.regs.peek(true, Reg::Arg5),
            self.regs.peek(true, Reg::Arg6),
        ];
        crate::chain_bridge::register_chained_syscall(self.chain, sysnum, args);
    }
}

/// The memory of the ptracer, where the memory hooks of the ptrace emulation
/// read and write (the C passes the ptracer to `read_data()`/`poke_word()`).
fn ptracer_memory(pid: i32, is_32on64: bool) -> crate::tracee_mem::LiveMemory {
    crate::tracee_mem::LiveMemory::new(pid, is_32on64)
}

impl PtraceHooks for StagePtraceHooks<'_> {
    fn get_tracee(&self, pid: i64) -> Option<i32> {
        self.tracee.tracee(pid as i32)
    }

    fn has_no_exe(&self, pid: i32) -> bool {
        self.tracee.tracee_has_no_exe(pid)
    }

    fn get_stopped_ptracee(&self, pid: i64) -> Option<i32> {
        // get_stopped_ptracee(ptracer, pid, false, __WALL)
        self.tracee.stopped_ptracee(pid as i32, false, WALL)
    }

    fn is_self(&self, pid: i64) -> bool {
        pid == self.pid as i64
    }

    fn is_already_traced(&self, pid: i64) -> bool {
        self.tracee.ptracer_of(pid as i32).is_some()
    }

    fn kill_stop(&mut self, pid: i64) -> bool {
        self.tracee.kill_stop(pid as i32) == 0
    }

    fn warn(&mut self, message: &str) {
        self.note_warning(message);
    }

    fn set_sysnum_void(&mut self) {
        self.regs.set_sysnum(syscall_rs::PR_VOID);
    }

    fn raw_ptrace(&mut self, request: u64, pid: i64, address: u64, data: u64) -> i32 {
        self.ptracee_hooks(pid as i32)
            .raw_ptrace(request, pid, address, data)
    }

    fn ptrace_get_event_msg(&mut self, pid: i64) -> Result<u64, i32> {
        self.ptracee_hooks(pid as i32).ptrace_get_event_msg(pid)
    }

    fn poke_word(&mut self, address: u64, value: u64) -> Result<(), i32> {
        mem_rs::poke_word(
            &ptracer_memory(self.pid, self.regs.is_32on64_mode()),
            address,
            value,
        )
    }

    fn peek_word(&mut self, address: u64) -> Result<u64, i32> {
        mem_rs::peek_word(
            &ptracer_memory(self.pid, self.regs.is_32on64_mode()),
            address,
        )
    }

    fn write_data(&mut self, address: u64, data: &[u8]) -> Result<(), i32> {
        mem_rs::write_data(
            &ptracer_memory(self.pid, self.regs.is_32on64_mode()),
            address,
            data,
        )
    }

    fn read_data(&mut self, address: u64, data: &mut [u8]) -> Result<(), i32> {
        mem_rs::read_data(
            &ptracer_memory(self.pid, self.regs.is_32on64_mode()),
            address,
            data,
        )
    }

    fn writev_data(&mut self, address: u64, data: &[u8]) -> Result<(), i32> {
        mem_rs::writev_data(
            &ptracer_memory(self.pid, self.regs.is_32on64_mode()),
            address,
            &[data],
        )
    }

    fn raw_ptrace_peek(&mut self, request: u64, pid: i64, address: u64) -> Result<u64, i32> {
        self.ptracee_hooks(pid as i32)
            .raw_ptrace_peek(request, pid, address)
    }

    fn ptrace_getsiginfo(&mut self, pid: i64) -> Result<[u8; ptrace_rs::SIGINFO_SIZE], i32> {
        self.ptracee_hooks(pid as i32).ptrace_getsiginfo(pid)
    }

    fn ptrace_setsiginfo(&mut self, pid: i64, siginfo: &[u8]) -> Result<(), i32> {
        self.ptracee_hooks(pid as i32)
            .ptrace_setsiginfo(pid, siginfo)
    }

    fn ptrace_getregs(&mut self, pid: i64) -> Result<(ptrace_rs::UserRegs, usize), i32> {
        self.ptracee_hooks(pid as i32).ptrace_getregs(pid)
    }

    fn ptrace_setregs(&mut self, pid: i64, regs: &ptrace_rs::UserRegs) -> Result<(), i32> {
        self.ptracee_hooks(pid as i32).ptrace_setregs(pid, regs)
    }

    fn ptrace_getfpregs(&mut self, pid: i64) -> Result<(Vec<u64>, usize), i32> {
        self.ptracee_hooks(pid as i32).ptrace_getfpregs(pid)
    }

    fn ptrace_setfpregs(&mut self, pid: i64, fpregs: &[u64]) -> Result<(), i32> {
        self.ptracee_hooks(pid as i32).ptrace_setfpregs(pid, fpregs)
    }

    fn ptrace_get_thread_area(
        &mut self,
        pid: i64,
        address: u64,
    ) -> Result<[u8; ptrace_rs::USER_DESC_SIZE], i32> {
        self.ptracee_hooks(pid as i32)
            .ptrace_get_thread_area(pid, address)
    }

    fn ptrace_set_thread_area(&mut self, pid: i64, address: u64, desc: &[u8]) -> Result<(), i32> {
        self.ptracee_hooks(pid as i32)
            .ptrace_set_thread_area(pid, address, desc)
    }

    fn ptrace_getregset(
        &mut self,
        pid: i64,
        address: u64,
        buffer: &mut [u8],
    ) -> Result<usize, i32> {
        self.ptracee_hooks(pid as i32)
            .ptrace_getregset(pid, address, buffer)
    }

    fn ptrace_setregset(&mut self, pid: i64, address: u64, buffer: &[u8]) -> Result<(), i32> {
        self.ptracee_hooks(pid as i32)
            .ptrace_setregset(pid, address, buffer)
    }

    fn ptrace_arch_prctl(&mut self, pid: i64, code: u64) -> Result<u64, i32> {
        self.ptracee_hooks(pid as i32).ptrace_arch_prctl(pid, code)
    }

    fn regs_size(&self) -> usize {
        self.ptracee_hooks(self.pid).regs_size()
    }

    fn fpregs_size(&self) -> usize {
        self.ptracee_hooks(self.pid).fpregs_size()
    }

    fn is_x86(&self) -> bool {
        self.ptracee_hooks(self.pid).is_x86()
    }

    fn is_x86_64(&self) -> bool {
        self.ptracee_hooks(self.pid).is_x86_64()
    }

    fn is_32on64_mode(&self) -> bool {
        self.regs.is_32on64_mode()
    }

    fn word_size(&self) -> usize {
        self.ptracee_hooks(self.pid).word_size()
    }

    fn handle_tracee_event(&mut self, _ptracee: i32, event: i32) -> i32 {
        // The event is handled once the translation is over (it re-enters
        // the event loop): the app has no synchronous signal to give here.
        self.pending_event = Some(event);
        0
    }

    fn restart_tracee(&mut self, ptracee: i32, signal: i32) -> bool {
        self.pending_restart = Some((ptracee, signal, self.pending_event.take()));
        true
    }
}

impl PtracerHooks for StagePtraceHooks<'_> {
    fn is_ptracee(&self, pid: i64) -> bool {
        let pid = pid as i32;
        self.tracee.tracee(pid).is_some() && self.tracee.ptracer_of(pid) == Some(self.pid)
    }

    fn stopped_ptracee(&self, pid: i64, options: u64) -> Option<i64> {
        // get_stopped_ptracee(ptracer, pid, true, options)
        self.tracee
            .stopped_ptracee(pid as i32, true, options)
            .map(|pid| pid as i64)
    }

    fn has_ptracees(&self, pid: i64, options: u64) -> bool {
        self.tracee.has_ptracees(pid as i32, options)
    }

    fn update_wait_status(&mut self, ptracee: i64) -> i32 {
        let ptracee = ptracee as i32;
        let update = match self.tracee.update_wait_status(self.pid, ptracee) {
            Some(update) => update,
            // No tracee registry: the wait emulation never runs (waits_in
            // stays 0 without one).
            None => return 0,
        };
        match update {
            WaitStatusUpdate::RestartOriginal => {
                self.restart_original_syscall();
                0
            }
            WaitStatusUpdate::Poke { value, pid } => {
                let address = self.regs.peek(true, Reg::Arg2);
                if address != 0 {
                    let bytes = (value as u32).to_ne_bytes();
                    if let Err(errno) = mem_rs::write_data(
                        &ptracer_memory(self.pid, self.regs.is_32on64_mode()),
                        address,
                        &bytes,
                    ) {
                        return errno;
                    }
                }
                self.tracee.finish_wait_status(ptracee);
                pid
            }
        }
    }
}

/// `SIGSTOP_IGNORED` (`tracee/tracee.h`): the first SIGSTOP is swallowed.
const SIGSTOP_IGNORED: i32 = 0;

/// `read_ppid(pid)`: the parent of a tracee the registry has none for, from
/// `/proc/<pid>/status`.
fn read_ppid(pid: i32) -> Option<i32> {
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    tracee_registry_rs::read_proc_status_ids(&status)
        .ok()
        .map(|(_, ppid, _)| ppid)
}

/// Whether the "ptrace request to an unexpected ptracee" warning was printed
/// (the C's `static bool warned`).
static UNEXPECTED_PTRACEE_WARNED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// `attach_to_ptracer()` on the registry, for the setup requests that
/// succeeded: the ptracee's state is reset, its tracer counts it.
fn apply_attach(tracee: &mut dyn TraceeState, ptracee: i32, ptracer: i32) {
    tracee.attach_to_ptracer(ptracee, ptracer);
}

/// Port of `translate_ptrace_enter()`: the ptrace syscall is emulated since
/// it cannot be nested.
pub fn translate_ptrace_enter(
    regs: &mut dyn SyscallRegs,
    tracee: &mut dyn TraceeState,
    pid: i32,
    arch: Arch,
    chain: &mut Chain,
) -> i32 {
    let mut hooks = StagePtraceHooks::new(regs, tracee, pid, arch, chain);
    ptrace_rs::translate_ptrace_enter(&mut hooks)
}

/// Port of `translate_ptrace_exit()`: the ptrace syscall made by the ptracer.
pub fn translate_ptrace_exit(
    regs: &mut dyn SyscallRegs,
    tracee: &mut dyn TraceeState,
    pid: i32,
    arch: Arch,
    chain: &mut Chain,
) -> i32 {
    let request = ptrace_rs::Request::from_args(
        regs.peek(true, Reg::Arg1),
        regs.peek(true, Reg::Arg2),
        regs.peek(true, Reg::Arg3),
        regs.peek(true, Reg::Arg4),
        regs.is_32on64_mode(),
    );

    let parent = tracee.parent_of(pid).or_else(|| read_ppid(pid));
    // The C's PTRACER is the tracee's own for every request but TRACEME,
    // where the ptracee is the tracee and the ptracer its parent.
    let ptracer_pid = if request.request == ptrace_rs::request::TRACEME {
        parent.unwrap_or(pid)
    } else {
        pid
    };
    // The C's PTRACER is the tracee's own as_ptracer; its PTRACEE is the
    // ptracee's as_ptracee, reached by pid.
    let mut ptracer = ptrace_rs::Ptracer {
        nb_ptracees: tracee.nb_ptracees(ptracer_pid),
        wait_pid: tracee.wait_pid(ptracer_pid) as i64,
        wait_options: tracee.wait_options(ptracer_pid),
        waits_in: waits_in_from_c(tracee.waits_in(ptracer_pid)),
    };
    let mut ptracee_state = ptrace_rs::Ptracee {
        ptracer: tracee.ptracer_of(pid),
        event4_proot: event_from(tracee.proot_event_of(pid)),
        event4_ptracer: event_from(tracee.ptracer_event_of(pid)),
        // Not read by the request switch.
        tracing_started: false,
        ignore_loader_syscalls: tracee.ignore_loader_syscalls_of(pid),
        ignore_syscalls: tracee.ignore_syscalls_of(pid),
        options: tracee.options_of(pid),
        is_zombie: tracee.is_zombie_of(pid),
    };

    let waits_in_before = ptracer.waits_in;

    let status = {
        let mut hooks = StagePtraceHooks::new(regs, tracee, pid, arch, chain);
        match ptrace_rs::translate_ptrace_exit_setup(
            &mut hooks,
            pid,
            parent.unwrap_or(pid),
            &request,
            &mut ptracer,
            &mut ptracee_state,
        ) {
            Some(Ok(())) => 0,
            Some(Err(error)) => -error,
            None => translate_ptrace_exit_request(&mut hooks, &request, pid, &mut ptracer),
        }
    };

    // The PTRACER/PTRACEE fields changed by the ported code.
    tracee.set_waits_in(ptracer_pid, waits_in_to_c(ptracer.waits_in));
    tracee.set_wait_pid(ptracer_pid, ptracer.wait_pid as i32);
    tracee.set_wait_options(ptracer_pid, ptracer.wait_options);
    tracee.set_ignore_syscalls_of(pid, ptracee_state.ignore_syscalls);
    tracee.set_options_of(pid, ptracee_state.options);

    // The setup attached the ptracee (TRACEME: the tracee to its parent,
    // ATTACH: the requested tracee to this one).
    if status == 0
        && (request.request == ptrace_rs::request::TRACEME
            || request.request == ptrace_rs::request::ATTACH)
    {
        let (attached_ptracee, attached_ptracer) = if request.request == ptrace_rs::request::TRACEME
        {
            (pid, parent.unwrap_or(pid))
        } else {
            (tracee_of(tracee, request.pid), pid)
        };
        apply_attach(tracee, attached_ptracee, attached_ptracer);
        if request.request == ptrace_rs::request::TRACEME {
            // The tracee's own seccomp acceleration is disabled: its ptracer
            // can't be assumed to want the same filtered syscalls.
            tracee.disable_seccomp(pid);
            // A ptracer woken from the kernel ignores the SIGSTOP.
            if waits_in_before == ptrace_rs::WaitsIn::InKernel
                && ptracer.waits_in == ptrace_rs::WaitsIn::InProot
            {
                tracee.queue_ptrace_request(PtraceRequest::SetSigstop {
                    tracee: attached_ptracer,
                    sigstop: SIGSTOP_IGNORED,
                });
            }
        }
    }

    status
}

/// The ptracee of an ATTACH request, once the setup accepted it.
fn tracee_of(tracee: &mut dyn TraceeState, pid: i64) -> i32 {
    tracee.tracee(pid as i32).unwrap_or(pid as i32)
}

/// The rest of `translate_ptrace_exit()` after the setup: the request switch.
//
// The ptracee is known: the C looks for the stopped ptracee of @pid.
fn translate_ptrace_exit_request(
    hooks: &mut StagePtraceHooks<'_>,
    request: &ptrace_rs::Request,
    ptracer_pid: i32,
    ptracer: &mut ptrace_rs::Ptracer,
) -> i32 {
    let pid_arg = request.pid as i32;
    let Some(ptracee) = hooks.tracee.stopped_ptracee(pid_arg, false, WALL) else {
        // Ensure the inheritance mechanism did not miss this one.
        if hooks.tracee.tracee(pid_arg).is_some()
            && hooks.tracee.tracee_has_no_exe(pid_arg)
            && !UNEXPECTED_PTRACEE_WARNED.swap(true, std::sync::atomic::Ordering::Relaxed)
        {
            hooks.warn("ptrace request to an unexpected ptracee");
        }
        return -ptrace_rs::ESRCH;
    };

    // Sanity checks.
    if hooks.tracee.is_zombie_of(ptracee)
        || hooks.tracee.ptracer_of(ptracee) != Some(ptracer_pid)
        || request.pid == -1
    {
        return -ptrace_rs::ESRCH;
    }

    let mut ptracee_state = ptrace_rs::Ptracee {
        ptracer: hooks.tracee.ptracer_of(ptracee),
        event4_proot: event_from(hooks.tracee.proot_event_of(ptracee)),
        event4_ptracer: event_from(hooks.tracee.ptracer_event_of(ptracee)),
        tracing_started: false,
        ignore_loader_syscalls: hooks.tracee.ignore_loader_syscalls_of(ptracee),
        ignore_syscalls: hooks.tracee.ignore_syscalls_of(ptracee),
        options: hooks.tracee.options_of(ptracee),
        is_zombie: hooks.tracee.is_zombie_of(ptracee),
    };

    let outcome = ptrace_rs::translate_ptrace_exit_request(
        hooks,
        request,
        ptracer_pid,
        ptracee,
        ptracer,
        &mut ptracee_state,
    );

    hooks
        .tracee
        .set_ignore_syscalls_of(ptracee, ptracee_state.ignore_syscalls);
    hooks.tracee.set_options_of(ptracee, ptracee_state.options);

    // The ptracee is restarted after this translation (the event loop owns
    // its restart state): with the event PRoot still has to handle, the
    // ptracer's signal, and the single-step restart mode.
    if let Some((ptracee, signal, event)) = hooks.pending_restart.take() {
        hooks
            .tracee
            .queue_ptrace_request(PtraceRequest::TraceeEvent {
                ptracee,
                event,
                signal,
                forced_signal: Some(signal),
                restart_how: outcome.restart_how.map(|how| how as i32),
            });
    }

    outcome.error.unwrap_or(outcome.status)
}

/// Port of `translate_wait_enter()`.
pub fn translate_wait_enter(
    regs: &mut dyn SyscallRegs,
    tracee: &mut dyn TraceeState,
    pid: i32,
    arch: Arch,
    chain: &mut Chain,
) -> i32 {
    let args = ptrace_wait_rs::WaitArgs {
        // (pid_t) peek_reg(...): pids are 32-bit even on 64-bit kernels.
        pid: regs.peek(true, Reg::Arg1) as i32 as i64,
        options: regs.peek(true, Reg::Arg3),
    };
    let mut state = ptracer_state(tracee, pid);
    let status = {
        let hooks = StagePtraceHooks::new(regs, tracee, pid, arch, chain);
        ptrace_wait_rs::translate_wait_enter(&mut state, &hooks, args)
    };
    tracee.set_waits_in(
        pid,
        state
            .waits_in
            .map(ptrace_wait_rs::WaitsIn::to_c)
            .unwrap_or(0),
    );
    // The C sets the syscall number to PR_void inside translate_wait_enter.
    if state.waits_in == Some(ptrace_wait_rs::WaitsIn::InProot) {
        regs.set_sysnum(syscall_rs::PR_VOID);
    }
    status
}

/// Port of `translate_wait_exit()`.
pub fn translate_wait_exit(
    regs: &mut dyn SyscallRegs,
    tracee: &mut dyn TraceeState,
    pid: i32,
    arch: Arch,
    chain: &mut Chain,
) -> i32 {
    let args = ptrace_wait_rs::WaitArgs {
        // (pid_t) peek_reg(...): pids are 32-bit even on 64-bit kernels.
        pid: regs.peek(true, Reg::Arg1) as i32 as i64,
        options: regs.peek(true, Reg::Arg3),
    };
    let mut state = ptracer_state(tracee, pid);
    let status = {
        let mut hooks = StagePtraceHooks::new(regs, tracee, pid, arch, chain);
        ptrace_wait_rs::translate_wait_exit(&mut state, &mut hooks, args)
    };
    tracee.set_waits_in(
        pid,
        state
            .waits_in
            .map(ptrace_wait_rs::WaitsIn::to_c)
            .unwrap_or(0),
    );
    tracee.set_wait_pid(pid, state.wait_pid as i32);
    tracee.set_wait_options(pid, state.wait_options);
    status
}

/// The C's `PTRACER` fields of @pid as `ptrace-wait-rs` wants them.
fn ptracer_state(tracee: &dyn TraceeState, pid: i32) -> ptrace_wait_rs::PtracerState {
    ptrace_wait_rs::PtracerState {
        waits_in: Some(ptrace_wait_rs::WaitsIn::from_c(tracee.waits_in(pid))),
        nb_ptracees: tracee.nb_ptracees(pid),
        wait_pid: tracee.wait_pid(pid) as i64,
        wait_options: tracee.wait_options(pid),
    }
}

fn event_from((value, pending): (i32, bool)) -> ptrace_rs::Event {
    ptrace_rs::Event { value, pending }
}

fn waits_in_from_c(value: i32) -> ptrace_rs::WaitsIn {
    match value {
        tracee_registry_rs::WAITS_IN_KERNEL => ptrace_rs::WaitsIn::InKernel,
        tracee_registry_rs::WAITS_IN_PROOT => ptrace_rs::WaitsIn::InProot,
        _ => ptrace_rs::WaitsIn::DoesntWait,
    }
}

fn waits_in_to_c(waits_in: ptrace_rs::WaitsIn) -> i32 {
    match waits_in {
        ptrace_rs::WaitsIn::DoesntWait => tracee_registry_rs::DOESNT_WAIT,
        ptrace_rs::WaitsIn::InKernel => tracee_registry_rs::WAITS_IN_KERNEL,
        ptrace_rs::WaitsIn::InProot => tracee_registry_rs::WAITS_IN_PROOT,
    }
}

/// `IS_NOTIFICATION_PTRACED_LOAD_DONE(tracee)` (`execve/execve.h`): the
/// magic execve arguments of the load-done notification.
pub fn is_notification_ptraced_load_done(
    tracee: &dyn TraceeState,
    regs: &dyn SyscallRegs,
    pid: i32,
) -> bool {
    tracee.ptracer_of(pid).is_some()
        && regs.peek(true, Reg::Arg1) == 1
        && regs.peek(true, Reg::Arg4) == 2
        && regs.peek(true, Reg::Arg5) == 3
        && regs.peek(true, Reg::Arg6) == 4
}

/// `(tracee->as_ptracee.options & PTRACE_O_TRACEEXEC) != 0`.
pub fn ptracer_has_trace_exec(tracee: &dyn TraceeState, pid: i32) -> bool {
    tracee.options_of(pid) & ptrace_wait_rs::ptrace_option::TRACEEXEC != 0
}
