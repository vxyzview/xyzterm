//! The live event-loop glue: [`EventLoopHooks`] over the tracee registry and
//! the real `waitpid(2)`/`ptrace(2)` calls.
//!
//! The loop itself, and every decision it takes, is the ported
//! `event_rs::event_loop()`; this type only answers its hooks with the live
//! process state, the way `tracee/event.c` does with the C's globals.

use crate::event_context::{ChildRequest, EventRuntime, LiveEventContext};
use crate::{restart_tracee, wait_any_tracee, LiveRegisterIo, LiveTracee};
use event_rs::port::{
    sigstop, EventLoopHooks, PtraceeEventAction, PtraceeEventContext, PtraceeEventHooks,
};
use extension_rs::{ExtensionEvent, ExtensionRegistry};
use pipe_shadow_rs::{Clock, PipeOs, PipeShadows, Timespec};
use reg_rs::{Arch, Reg, RegVersion, RegisterIo, Tracee as RegTracee};
use seccomp_rs::FilteredFlags;
use std::collections::BTreeMap;
use tracee_child_rs::{ChildHooks, ChildLifecycle, ChildRegs};
use tracee_registry_rs::Tracees;

/// The reap timer's period (`SHADOW_TIMER_MS` of `syscall/pipe_shadow.c`).
pub const SHADOW_TIMER_MS: i32 = 50;

/// `CLOCK_MONOTONIC`, for the shadow pipes.
#[derive(Default)]
pub struct LiveClock;

impl Clock for LiveClock {
    fn now(&self) -> Option<Timespec> {
        let mut now = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: a live timespec.
        if unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut now) } < 0 {
            return None;
        }
        Some(Timespec {
            // c_long is 32-bit on 32-bit targets.
            tv_sec: now.tv_sec as _,
            tv_nsec: now.tv_nsec as _,
        })
    }
}

/// The process's descriptors, for the shadow pipes.
#[derive(Default)]
pub struct LivePipeOs;

impl PipeOs for LivePipeOs {
    fn read_link(&mut self, tracee_pid: i32, fd: i32) -> Option<String> {
        std::fs::read_link(format!("/proc/{tracee_pid}/fd/{fd}"))
            .ok()
            .map(|target| target.to_string_lossy().into_owned())
    }

    fn open_read_end(&mut self, tracee_pid: i32, fd: i32) -> Option<i32> {
        let path = std::ffi::CString::new(format!("/proc/{tracee_pid}/fd/{fd}")).ok()?;
        // SAFETY: a NUL-terminated path, opened read-only without blocking
        // concerns (the caller checked it is a pipe).
        let opened = unsafe { libc::open(path.as_ptr(), libc::O_RDONLY | libc::O_CLOEXEC) };
        (opened >= 0).then_some(opened)
    }

    fn close(&mut self, fd: i32) {
        // SAFETY: closing a descriptor this table owns.
        unsafe { libc::close(fd) };
    }

    fn poll_hup(&mut self, fd: i32) -> bool {
        let mut pollfd = libc::pollfd {
            fd,
            events: 0,
            revents: 0,
        };
        // SAFETY: one live pollfd, no timeout.
        unsafe { libc::poll(&mut pollfd, 1, 0) > 0 && (pollfd.revents & libc::POLLHUP) != 0 }
    }

    fn pipe_capacity(&mut self, fd: i32) -> i32 {
        // SAFETY: fcntl(2) with an integer request on an open descriptor.
        unsafe { libc::fcntl(fd, libc::F_GETPIPE_SZ) }
    }

    fn buffered(&mut self, fd: i32) -> Option<i32> {
        let mut buffered: libc::c_int = 0;
        // SAFETY: FIONREAD writes one int into the live variable.
        let status = unsafe { libc::ioctl(fd, libc::FIONREAD, &mut buffered) };
        (status >= 0).then_some(buffered)
    }

    fn set_timer(&mut self, enabled: bool) -> bool {
        let timer = if enabled {
            libc::itimerval {
                it_interval: libc::timeval {
                    tv_sec: 0,
                    tv_usec: 0,
                },
                it_value: libc::timeval {
                    tv_sec: 0,
                    tv_usec: (SHADOW_TIMER_MS * 1000).into(),
                },
            }
        } else {
            libc::itimerval {
                it_interval: libc::timeval {
                    tv_sec: 0,
                    tv_usec: 0,
                },
                it_value: libc::timeval {
                    tv_sec: 0,
                    tv_usec: 0,
                },
            }
        };
        // SAFETY: a live itimerval, and no old value is read.
        unsafe { libc::setitimer(ITIMER_REAL, &timer, std::ptr::null_mut()) >= 0 }
    }
}

/// `ITIMER_REAL`, which the libc crate does not define for Android; it is 0
/// on Linux (`ITIMER_VIRTUAL` 1, `ITIMER_PROF` 2).
#[cfg(target_os = "android")]
const ITIMER_REAL: libc::c_int = 0;
#[cfg(not(target_os = "android"))]
const ITIMER_REAL: libc::c_int = libc::ITIMER_REAL;

/// The parent of @pid, from `/proc/<pid>/status`: what a stopped child reports
/// before PRoot registers it.
fn read_ppid(pid: i32) -> Option<i32> {
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    status
        .lines()
        .find(|line| line.starts_with("PPid:"))
        .and_then(|line| line[5..].trim().parse().ok())
}

/// The per-tracee state the C keeps on its Tracee that the ported event
/// handler reads: the plain data of [`event_rs::port::EventTracee`] and the
/// last siginfo.
pub struct TraceeState {
    /// The C `Tracee` fields `handle_tracee_event()` reads.
    pub event: event_rs::port::EventTracee,
    /// `PTRACEE.siginfo`: the last `PTRACE_GETSIGINFO` of the tracee.
    pub siginfo: Option<Vec<u8>>,
}

impl TraceeState {
    /// The state of a new tracee, `vpid` being its virtual pid.
    pub fn new(vpid: u64) -> Self {
        TraceeState {
            event: event_rs::port::EventTracee::new(vpid),
            siginfo: None,
        }
    }
}

/// The live state [`LiveEventLoop`] runs on: the tracees, the register
/// caches the C keeps on each of them, and the app runtime.
pub struct LiveEventLoop<R: EventRuntime> {
    /// `tracees`: the list of tracees.
    pub tracees: Tracees,
    /// The architecture of the process, for the register I/O.
    pub arch: Option<Arch>,
    /// `tracee->_regs`: the register caches, by pid.
    regs: std::collections::HashMap<i32, RegTracee>,
    /// `EXEC_EVENT`'s PTRACE_GETEVENTMSG answer, by pid, when the event
    /// handler read it.
    pub exec_former_pid: std::collections::HashMap<i32, i64>,
    /// The shadow pipes of `syscall/pipe_shadow.c`.
    pub shadows: PipeShadows<LiveClock, LivePipeOs>,
    /// The extensions of each tracee (`tracee->extensions`).
    pub extensions: ExtensionRegistry,
    /// The ported event handler's per-tracee state, by pid.
    pub states: std::collections::HashMap<i32, TraceeState>,
    /// The registered children of fork-like syscalls (`tracee/tracee.c`).
    pub lifecycle: ChildLifecycle,
    /// The fork-like syscalls whose new child's pid the kernel did not
    /// report (yet), by parent pid: `(clone_flags, child stack pointer)`.
    pub pending_children: BTreeMap<i32, (u64, u64)>,
    /// `filtered_flags`: the seccomp filter's remembered syscall flags.
    pub filtered_flags: FilteredFlags,
    /// The operations on other tracees the ptrace emulation queued during a
    /// translation, run right after it (the C does them inline, on the one
    /// `Tracee` struct it has).
    pub ptrace_requests: Vec<syscall_rs::PtraceRequest>,
    /// The app runtime: the operations only the app can decide.
    pub runtime: R,
}

impl<R: EventRuntime + Default> Default for LiveEventLoop<R> {
    fn default() -> Self {
        LiveEventLoop {
            tracees: Tracees::default(),
            arch: None,
            regs: std::collections::HashMap::new(),
            exec_former_pid: std::collections::HashMap::new(),
            shadows: PipeShadows::new(LiveClock, LivePipeOs),
            extensions: ExtensionRegistry::new(),
            states: std::collections::HashMap::new(),
            lifecycle: ChildLifecycle::new(),
            pending_children: BTreeMap::new(),
            filtered_flags: FilteredFlags::default(),
            ptrace_requests: Vec::new(),
            runtime: R::default(),
        }
    }
}

impl<R: EventRuntime> LiveEventLoop<R> {
    pub fn new(arch: Arch) -> Self
    where
        R: Default,
    {
        LiveEventLoop {
            arch: Some(arch),
            ..LiveEventLoop::default()
        }
    }

    /// The event-handler state of a tracee, created on first use (its vpid
    /// comes from the registry).
    pub fn state_of(&mut self, pid: i32) -> &mut TraceeState {
        let vpid = self
            .tracees
            .get_tracee(None, pid, false)
            .map(|tracee| tracee.vpid as u64)
            .unwrap_or(0);
        self.states
            .entry(pid)
            .or_insert_with(|| TraceeState::new(vpid))
    }

    /// The register cache of a tracee, created on first use.
    pub fn regs_of(&mut self, pid: i32) -> &mut RegTracee {
        let arch = self.arch.unwrap_or(Arch::X86_64);
        // Only a new cache needs the parent's ABI; computing it reads
        // /proc/<pid>/status when the parent is not registered yet.
        let inherited = if self.regs.contains_key(&pid) {
            false
        } else {
            self.inherited_aarch32(pid)
        };
        self.regs.entry(pid).or_insert_with(|| {
            let mut regs = RegTracee::new(arch);
            regs.is_aarch32 = inherited;
            regs
        })
    }

    /// The `is_aarch32` a new register cache starts with: its parent's (the
    /// C's attach_child() copies the field, and a fork's child runs the same
    /// ABI until it execs).
    fn inherited_aarch32(&self, pid: i32) -> bool {
        self.tracees
            .get(pid)
            .and_then(|tracee| tracee.parent)
            .or_else(|| read_ppid(pid))
            .and_then(|parent| self.regs.get(&parent))
            .map(|regs| regs.is_aarch32)
            .unwrap_or(false)
    }

    /// Runs one child lifecycle operation the event handler asked for.
    ///
    /// The handler runs with the current tracee's state borrowed out of the
    /// loop; these run after it, with the whole live state (`states` for the
    /// event fields, `regs` for the register bank, the registry and the
    /// lifecycle) borrowed field by field, as the C reaches all of them
    /// through its globals.
    fn run_child_request(&mut self, request: ChildRequest) {
        let arch = self.arch.unwrap_or(Arch::X86_64);
        match request {
            ChildRequest::NewChild { pid, clone_flags } => {
                let mut notes = Vec::new();
                let mut attached = Vec::new();
                let mut attached_to_ptracer = Vec::new();
                {
                    let inherited = self.inherited_aarch32(pid);
                    let regs = self.regs.entry(pid).or_insert_with(|| {
                        let mut regs = RegTracee::new(arch);
                        regs.is_aarch32 = inherited;
                        regs
                    });
                    let mut hooks = LiveChildHooks {
                        states: &mut self.states,
                        notes: &mut notes,
                        attached: &mut attached,
                        attached_to_ptracer: &mut attached_to_ptracer,
                    };
                    let mut child_regs = LiveChildRegs {
                        pid,
                        arch,
                        regs,
                        fetched: false,
                    };
                    let _ = self.lifecycle.new_child(
                        &mut hooks,
                        &mut self.tracees,
                        &mut self.pending_children,
                        pid,
                        clone_flags,
                        &mut child_regs,
                    );
                }
                for (child, parent) in attached {
                    let flags = self.attached_clone_flags(child, clone_flags);
                    self.runtime.child_attached(child, parent, Some(flags));
                }
                self.apply_attached_to_ptracer(attached_to_ptracer);
                self.note_all(notes);
            }
            ChildRequest::AdoptHeld => {
                // Cheap check first: the held children's registers are only
                // fetched when a vfork-like parent waits for one.
                if !self
                    .pending_children
                    .values()
                    .any(|(flags, _)| flags & tracee_child_rs::CLONE_VFORK != 0)
                {
                    return;
                }
                // The parent's pending flags, before the adoption drops them.
                let pending_flags: BTreeMap<i32, u64> = self
                    .pending_children
                    .iter()
                    .map(|(pid, (flags, _))| (*pid, *flags))
                    .collect();
                let held = self.held_children();
                let mut notes = Vec::new();
                let mut attached = Vec::new();
                let mut attached_to_ptracer = Vec::new();
                {
                    let mut hooks = LiveChildHooks {
                        states: &mut self.states,
                        notes: &mut notes,
                        attached: &mut attached,
                        attached_to_ptracer: &mut attached_to_ptracer,
                    };
                    self.lifecycle.adopt_held_children(
                        &mut hooks,
                        &mut self.tracees,
                        &mut self.pending_children,
                        &held,
                    );
                }
                for (child, parent) in attached {
                    let flags = pending_flags.get(&parent).copied().unwrap_or(0);
                    let flags = self.attached_clone_flags(child, flags);
                    self.runtime.child_attached(child, parent, Some(flags));
                }
                self.apply_attached_to_ptracer(attached_to_ptracer);
                self.note_all(notes);
            }
            ChildRequest::ResolvePending { pid } => {
                // The parent's pending flags, before the resolution drops them.
                let pending_flags = self
                    .pending_children
                    .get(&pid)
                    .map(|(flags, _)| *flags)
                    .unwrap_or(0);
                let inherited = self.inherited_aarch32(pid);
                let regs = self.regs.entry(pid).or_insert_with(|| {
                    let mut regs = RegTracee::new(arch);
                    regs.is_aarch32 = inherited;
                    regs
                });
                // get_sysnum(parent, ORIGINAL) and SYSARG_RESULT.
                let original_sysnum = syscall_rs::regs::translate_bank_sysnum(
                    regs.abi() as i32,
                    regs.peek_reg(RegVersion::Original, Reg::Num),
                )
                .max(0) as u64;
                let result = regs.peek_reg(RegVersion::Current, Reg::Result) as i64;
                let mut notes = Vec::new();
                let mut attached = Vec::new();
                let mut attached_to_ptracer = Vec::new();
                {
                    let mut hooks = LiveChildHooks {
                        states: &mut self.states,
                        notes: &mut notes,
                        attached: &mut attached,
                        attached_to_ptracer: &mut attached_to_ptracer,
                    };
                    self.lifecycle.resolve_pending_child(
                        &mut hooks,
                        &mut self.tracees,
                        &mut self.pending_children,
                        pid,
                        original_sysnum,
                        result,
                    );
                }
                for (child, parent) in attached {
                    let flags = self.attached_clone_flags(child, pending_flags);
                    self.runtime.child_attached(child, parent, Some(flags));
                }
                self.apply_attached_to_ptracer(attached_to_ptracer);
                self.note_all(notes);
            }
            ChildRequest::StopTracee { pid } => {
                // sysvipc_wake_tracee(): SIGSTOP interrupts the waiting ppoll
                // and the stop itself is ignored by the tracee's event state.
                // SAFETY: tkill only signals a process; it has no memory
                // contract, and a gone pid is just ESRCH.
                unsafe {
                    libc::syscall(libc::SYS_tkill, pid, libc::SIGSTOP);
                }
                // The C sets tracee->sigstop of the woken tracee, which lives
                // in its event state here.
                self.state_of(pid).event.sigstop = sigstop::IGNORED;
            }
        }
    }

    /// The clone flags a child was attached with: the lifecycle's flags plus
    /// CLONE_THREAD when the registry recorded the child as a thread (the
    /// refined flags of a clone are not kept in the request that made it).
    fn attached_clone_flags(&mut self, child: i32, clone_flags: u64) -> u64 {
        if self
            .tracees
            .get_tracee(None, child, false)
            .is_some_and(|tracee| tracee.clone)
        {
            clone_flags | tracee_child_rs::CLONE_THREAD
        } else {
            clone_flags
        }
    }

    /// The stopped tracees PRoot doesn't know yet, with the stack pointer
    /// their first stop left untouched (`adopt_held_children()`'s loop over
    /// the tracees).
    fn held_children(&mut self) -> Vec<(i32, u64)> {
        let arch = self.arch.unwrap_or(Arch::X86_64);
        let terminated: Vec<i32> = self
            .tracees
            .iter()
            .filter(|tracee| tracee.terminated)
            .map(|tracee| tracee.pid)
            .collect();
        let held: Vec<i32> = self
            .states
            .iter()
            .filter(|(pid, state)| {
                state.event.exe_is_null
                    && state.event.sigstop == sigstop::PENDING
                    && !terminated.contains(pid)
            })
            .map(|(pid, _)| *pid)
            .collect();

        let mut children = Vec::new();
        for pid in held {
            let inherited = self.inherited_aarch32(pid);
            let regs = self.regs.entry(pid).or_insert_with(|| {
                let mut regs = RegTracee::new(arch);
                regs.is_aarch32 = inherited;
                regs
            });
            let mut io = LiveRegisterIo::new(LiveTracee { pid }, arch);
            // is_pending_child_of() gives up when the registers can't be
            // read: the child is left out then.
            if io.fetch_regs(regs).is_ok() {
                children.push((pid, regs.peek_reg(RegVersion::Current, Reg::StackPointer)));
            }
        }
        children
    }

    /// The `attach_to_ptracer()` side effects of a lifecycle operation: the
    /// child becomes a ptracee of a ptracer, with the `PTRACE_O_*` options it
    /// inherits from its parent.
    fn apply_attached_to_ptracer(&mut self, attached: Vec<(i32, i32, u64)>) {
        for (child, ptracer, inherited_options) in attached {
            self.tracees.attach_to_ptracer(child, ptracer);
            if let Some(entry) = self.tracees.get_mut(child) {
                entry.options |= inherited_options;
            }
        }
    }

    /// The notes the lifecycle collected, printed as the C's `note()` would.
    fn note_all(&mut self, notes: Vec<(i32, String)>) {
        for (pid, message) in notes {
            self.runtime.note(pid, &message);
        }
    }

    /// `restart_tracee(tracee, signal)` (`tracee/event.c`): whether the
    /// tracee was really restarted (false while it waits for a ptracee, or
    /// when `signal` is -1).
    fn restart_tracee_live(&mut self, pid: i32, signal: i32) -> bool {
        let state = self
            .states
            .entry(pid)
            .or_insert_with(|| TraceeState::new(0));
        // The registry is authoritative for the process state the C keeps on
        // the same Tracee: hand its wait_pid to the event state first.
        if let Some(tracee) = self.tracees.get(pid) {
            state.event.wait_pid = tracee.wait_pid;
        }
        // The ported restart_tracee() decides when and how; this only
        // issues the ptrace(2) call it asks for.
        let mut issue = |how: i32, signal: i32| restart_tracee(pid, how, signal);
        let restarted = event_rs::port::restart_tracee(&mut state.event, signal, &mut issue);
        let running = state.event.running;
        if let Some(tracee) = self.tracees.get_mut(pid) {
            tracee.running = running;
        }
        restarted
    }

    /// The operations on other tracees the ptrace emulation queued, in
    /// order (the C does them inline).
    fn drain_ptrace_requests(&mut self) {
        loop {
            let requests = std::mem::take(&mut self.ptrace_requests);
            if requests.is_empty() {
                return;
            }
            for request in requests {
                self.run_ptrace_request(request);
            }
        }
    }

    /// One queued instruction of the ptrace emulation.
    fn run_ptrace_request(&mut self, request: syscall_rs::PtraceRequest) {
        match request {
            syscall_rs::PtraceRequest::TraceeEvent {
                ptracee,
                event,
                signal,
                forced_signal,
                restart_how,
            } => {
                // PTRACE_SINGLESTEP/SINGLEBLOCK set it before the event is
                // handled: handle_tracee_event() must not overwrite it.
                if let Some(how) = restart_how {
                    if let Some(state) = self.states.get_mut(&ptracee) {
                        state.event.restart_how = how;
                    }
                }
                let signal = match event {
                    Some(event) => self.handle_tracee_event(ptracee, event),
                    None => signal,
                };
                // The restarting signal from the ptracer overrides the
                // restarting signal from PRoot.
                let signal = forced_signal.unwrap_or(signal);
                self.restart_tracee_live(ptracee, signal);
            }
            syscall_rs::PtraceRequest::SetSigstop { tracee, sigstop } => {
                if let Some(state) = self.states.get_mut(&tracee) {
                    state.event.sigstop = sigstop;
                }
            }
        }
    }

    /// Port of `bool handle_ptracee_event(Tracee *ptracee, int event)`: the
    /// ptracee @pid stopped with @tracee_status, and a guest ptracer traces
    /// it.
    fn handle_ptracee_event_live(&mut self, pid: i32, tracee_status: i32) -> bool {
        let Some(ptracer) = self.tracees.get(pid).and_then(|tracee| tracee.ptracer) else {
            return false;
        };

        // The PTRACEE fields are copied out of the registry: the hooks below
        // re-enter the event loop, which owns the tracee list.
        let (
            mut event4_proot,
            mut event4_ptracer,
            options,
            ignore_syscalls,
            ignore_loader_syscalls,
            mut tracing_started,
            is_clone,
        ) = match self.tracees.get(pid) {
            Some(tracee) => (
                event_rs::port::Event {
                    value: tracee.proot_event_value,
                    pending: tracee.proot_event_pending,
                },
                event_rs::port::Event {
                    value: tracee.ptracer_event_value,
                    pending: tracee.ptracer_event_pending,
                },
                tracee.options,
                tracee.ignore_syscalls,
                tracee.ignore_loader_syscalls,
                tracee.tracing_started,
                tracee.clone,
            ),
            None => (
                event_rs::port::Event::default(),
                event_rs::port::Event::default(),
                0,
                false,
                false,
                false,
                false,
            ),
        };
        let (wait_pid, wait_options) = match self.tracees.get(ptracer) {
            Some(tracee) => (tracee.wait_pid, tracee.wait_options),
            None => (0, 0),
        };
        let in_sysexit = !self.state_of(pid).event.is_in_sysenter();

        let mut context = PtraceeEventContext {
            event4_proot: &mut event4_proot,
            event4_ptracer: &mut event4_ptracer,
            options,
            ignore_syscalls,
            ignore_loader_syscalls,
            tracing_started: &mut tracing_started,
            in_sysexit,
            ptracee_pid: pid,
            is_clone,
            wait_pid,
            wait_options,
            ptracer_pid: ptracer,
        };
        let (action, proot_handled, ptracer_event_taken) = {
            let mut hooks = LivePtraceeEventHooks {
                live: self,
                ptracer,
                ptracee: pid,
                proot_handled: false,
                ptracer_event_taken: false,
            };
            let action =
                event_rs::port::handle_ptracee_event(&mut context, &mut hooks, tracee_status);
            (action, hooks.proot_handled, hooks.ptracer_event_taken)
        };

        // Write the PTRACEE state back: an event PRoot handled is not
        // pending anymore, one the ptracer was notified about is not either.
        if let Some(tracee) = self.tracees.get_mut(pid) {
            tracee.proot_event_value = event4_proot.value;
            tracee.proot_event_pending = event4_proot.pending && !proot_handled;
            if !ptracer_event_taken {
                tracee.ptracer_event_value = event4_ptracer.value;
                tracee.ptracer_event_pending = event4_ptracer.pending;
            }
            tracee.tracing_started = tracing_started;
        }

        action != PtraceeEventAction::LetThrough
    }
}

/// [`PtraceeEventHooks`] over the live event loop: the ported
/// `handle_ptracee_event()` re-enters it for the ptracee's own event handling
/// and for the ptracer's wait bookkeeping.
struct LivePtraceeEventHooks<'a, R: EventRuntime> {
    /// The whole live state: the hooks re-enter its methods.
    live: &'a mut LiveEventLoop<R>,
    /// The pid of the ptracer.
    ptracer: i32,
    /// The pid of the ptracee.
    ptracee: i32,
    /// Whether PRoot handled the ptracee's event (its event4.proot is then
    /// cleared, as `handle_tracee_event()` does in the C).
    proot_handled: bool,
    /// Whether `update_wait_status()` consumed the ptracee's event4.ptracer.
    ptracer_event_taken: bool,
}

impl<R: EventRuntime> PtraceeEventHooks for LivePtraceeEventHooks<'_, R> {
    fn handle_tracee_event(&mut self, event: i32) -> i32 {
        self.proot_handled = true;
        self.live.handle_tracee_event(self.ptracee, event)
    }

    fn seccomp_event_happens_after_enter_sigtrap(&self) -> bool {
        event_rs::port::seccomp_event_happens_after_enter_sigtrap()
    }

    fn restart_tracee(&mut self, signal: i32) -> bool {
        self.live.restart_tracee_live(self.ptracee, signal)
    }

    fn kill_ptracer_sigchld(&mut self) {
        let _ = crate::kill(self.ptracer, libc::SIGCHLD);
    }

    fn update_wait_status(&mut self) -> Result<i32, i32> {
        self.ptracer_event_taken = true;
        let live = &mut *self.live;
        let ptracer = self.ptracer;
        let ptracee = self.ptracee;
        match live.tracees.update_wait_status(ptracer, ptracee) {
            tracee_registry_rs::WaitStatusUpdate::RestartOriginal => {
                // The C's update_wait_status() restarts the ptracer's original
                // syscall before returning 0 (ptrace/wait.c); the following
                // chain_next_syscall() then restarts it instead of asserting on
                // an empty chain.
                let arch = live.arch.unwrap_or(Arch::X86_64);
                let inherited = live.inherited_aarch32(ptracer);
                let mut io = LiveRegisterIo::new(LiveTracee { pid: ptracer }, arch);
                let regs = live.regs.entry(ptracer).or_insert_with(|| {
                    let mut regs = RegTracee::new(arch);
                    regs.is_aarch32 = inherited;
                    regs
                });
                let regs = syscall_rs::regs::TraceeRegs {
                    tracee: regs,
                    io: &mut io,
                };
                live.runtime.restart_original_syscall(ptracer, regs);
                Ok(0)
            }
            tracee_registry_rs::WaitStatusUpdate::Poke { value, pid } => {
                let address = live
                    .regs
                    .get(&ptracer)
                    .map(|regs| regs.peek_reg(RegVersion::Original, Reg::Arg2))
                    .unwrap_or(0);
                if address != 0 {
                    let bytes = (value as u32).to_ne_bytes();
                    crate::write_vm(LiveTracee { pid: ptracer }, address, &bytes)
                        .map_err(|errno| -errno)?;
                }
                // PTRACEE.event4.ptracer.pending = false, and the zombie is
                // freed, once the ptracer is notified.
                live.tracees.finish_wait_status(ptracee);
                Ok(pid)
            }
        }
    }

    fn chain_next_syscall(&mut self) {
        let arch = self.live.arch.unwrap_or(Arch::X86_64);
        let ptracer = self.ptracer;
        let live = &mut *self.live;
        let inherited = live.inherited_aarch32(ptracer);
        let state = live
            .states
            .entry(ptracer)
            .or_insert_with(|| TraceeState::new(0));
        let mut io = LiveRegisterIo::new(LiveTracee { pid: ptracer }, arch);
        let regs = live.regs.entry(ptracer).or_insert_with(|| {
            let mut regs = RegTracee::new(arch);
            regs.is_aarch32 = inherited;
            regs
        });
        let mut regs = syscall_rs::regs::TraceeRegs {
            tracee: regs,
            io: &mut io,
        };
        let mut state = crate::event_context::EventState::new(
            ptracer,
            &mut state.event,
            &mut live.tracees,
            &mut live.ptrace_requests,
        );
        live.runtime
            .chain_next_syscall(ptracer, &mut state, &mut regs);
    }

    fn poke_sysarg_result(&mut self, status: i32) {
        if let Some(regs) = self.live.regs.get_mut(&self.ptracer) {
            regs.poke_reg(Reg::Result, status as i64 as u64);
        }
    }

    fn push_regs(&mut self) {
        let arch = self.live.arch.unwrap_or(Arch::X86_64);
        if let Some(regs) = self.live.regs.get_mut(&self.ptracer) {
            let mut io = LiveRegisterIo::new(LiveTracee { pid: self.ptracer }, arch);
            let _ = io.push_specific_regs(regs, true);
        }
    }

    fn clear_wait_pid(&mut self) {
        if let Some(tracee) = self.live.tracees.get_mut(self.ptracer) {
            tracee.wait_pid = 0;
        }
    }

    fn restart_ptracer(&mut self) -> bool {
        self.live.restart_tracee_live(self.ptracer, 0)
    }
}

impl<R: EventRuntime> EventLoopHooks for LiveEventLoop<R> {
    fn free_terminated_tracees(&mut self) {
        // A freed tracee takes its register cache and extensions with it.
        let terminated: Vec<i32> = self
            .tracees
            .iter()
            .filter(|tracee| tracee.terminated)
            .map(|tracee| tracee.pid)
            .collect();
        let arch = self.arch.unwrap_or(Arch::X86_64);
        for pid in &terminated {
            // TALLOC_FREE(tracee): its destructor may leave a zombie for its
            // ptracer, or wake it with -ECHILD.
            let Some(removed) = self.tracees.remove(*pid) else {
                continue;
            };
            // A freed ptracer releases its stopped ptracees: handle a pending
            // proot event, then restart each one with its signal.
            for &(pid, value, proot_event) in removed.restart_ptracees.iter() {
                let signal = if proot_event {
                    self.handle_tracee_event(pid, value)
                } else {
                    value
                };
                self.restart_tracee_live(pid, signal);
            }
            if let Some(ptracer) = removed.wake_ptracer() {
                if let Some(regs) = self.regs.get_mut(&ptracer) {
                    regs.poke_reg(Reg::Result, event_rs::port::ECHILD as i64 as u64);
                    let mut io = LiveRegisterIo::new(LiveTracee { pid: ptracer }, arch);
                    let _ = io.push_specific_regs(regs, true);
                }
                self.restart_tracee_live(ptracer, 0);
            }
        }
        let alive: Vec<i32> = self.tracees.iter().map(|tracee| tracee.pid).collect();
        self.regs.retain(|pid, _| alive.contains(pid));
        for pid in terminated {
            self.extensions.remove(pid);
            self.states.remove(&pid);
            self.lifecycle.forget(pid);
            self.pending_children.remove(&pid);
            self.runtime.tracee_freed(pid);
        }
    }

    fn shadow_pipes_reap(&mut self) {
        self.shadows.shadow_pipes_reap();
    }

    fn shadow_pipes_held(&self) -> bool {
        self.shadows.shadow_pipes_held()
    }

    fn shadow_pipes_set_timer(&mut self, value: bool) {
        self.shadows.shadow_pipes_set_timer(value);
    }

    fn wait_any_tracee(&mut self) -> Result<(i32, i32), i32> {
        wait_any_tracee()
    }

    fn get_or_create_tracee(&mut self, pid: i32) -> i32 {
        // The C: get_tracee(NULL, pid, true) - no current tracee, so an
        // unknown pid is created (a forked child first heard from here).
        self.tracees
            .get_tracee(None, pid, true)
            .map(|tracee| tracee.pid)
            .unwrap_or(pid)
    }

    fn get_execve_tracee(&mut self, leader_pid: i32) -> i32 {
        // The C reads it here: ptrace(PTRACE_GETEVENTMSG, leader->pid, ...),
        // and takes 0 when that fails.
        let former_pid = self
            .exec_former_pid
            .get(&leader_pid)
            .copied()
            .unwrap_or_else(|| {
                crate::get_event_msg(leader_pid)
                    .map(|message| message as i64)
                    .unwrap_or(0)
            });
        let pid = self.tracees.get_execve_tracee(leader_pid, former_pid);
        // The thread takes the leader's pid: move the register cache too.
        if pid != leader_pid {
            if let Some(regs) = self.regs.remove(&(former_pid as i32)) {
                self.regs.insert(pid, regs);
            }
            self.exec_former_pid.remove(&leader_pid);
            self.runtime.tracee_renamed(former_pid as i32, pid);
        }
        pid
    }

    fn set_running(&mut self, pid: i32, running: bool) {
        if let Some(tracee) = self.tracees.get_tracee(None, pid, false) {
            tracee.running = running;
        }
    }

    fn restore_child_regs_after_seccomp(&mut self, pid: i32) {
        let Some(arch) = self.arch else { return };
        let regs = self.regs_of(pid);
        // The C returns before touching the kernel unless a fork-like syscall
        // of the child was rewritten after a seccomp event (reg.c:414): this
        // runs at every stop, and the fetch below cost one PTRACE_GETREGS each.
        if !regs.restore_regs_at_first_stop && !regs.restore_original_regs_after_seccomp_event {
            return;
        }
        // The kernel side of the restore, as in `restore_child_regs_after_seccomp()`.
        let mut io = LiveRegisterIo::new(LiveTracee { pid }, arch);
        if let Err(errno) = io.fetch_regs(regs) {
            let _ = errno;
            return;
        }
        if regs.restore_original_regs_after_seccomp_event {
            let _ = io.push_specific_regs(regs, true);
        }
    }

    fn notify_extensions_new_status(&mut self, pid: i32, tracee_status: i32) -> bool {
        // The C: status = notify_extensions(tracee, NEW_STATUS, ...);
        // if (status != 0) continue; - so the hook is true when the event is
        // NOT handled and PRoot goes on (no extension list is a 0 too).
        match self.extensions.get(pid, false) {
            Some(extensions) => {
                extensions.notify(ExtensionEvent::NewStatus, tracee_status as i64, 0) == 0
            }
            None => true,
        }
    }

    fn has_ptracer(&self, pid: i32) -> bool {
        self.tracees
            .iter()
            .find(|tracee| tracee.pid == pid)
            .map(|tracee| tracee.ptracer.is_some())
            .unwrap_or(false)
    }

    fn handle_ptracee_event(&mut self, pid: i32, tracee_status: i32) -> bool {
        // The ported handle_ptracee_event() decides with the ptracee's event
        // context; the hooks below give it the live tracee tree.
        self.handle_ptracee_event_live(pid, tracee_status)
    }

    fn handle_tracee_event(&mut self, pid: i32, tracee_status: i32) -> i32 {
        let Some(arch) = self.arch else { return 0 };
        let vpid = self
            .tracees
            .get_tracee(None, pid, false)
            .map(|tracee| tracee.vpid as u64)
            .unwrap_or(0);
        // The state and the register cache are disjoint fields of self, so
        // the context can borrow them one by one (the C keeps both on its
        // single Tracee).
        // A forked child starts without an exe (its parent's is inherited
        // by attach_child()); the root tracee has the launched one.
        let new_state = !self.states.contains_key(&pid);
        if new_state {
            let parent = self
                .tracees
                .get_tracee(None, pid, false)
                .and_then(|tracee| tracee.parent)
                .or_else(|| read_ppid(pid));
            if let Some(parent) = parent {
                // The child's first stop can come before the fork event is
                // reported (a vfork child even execs before it), so give it its
                // copy of the parent's state right away; attach_child() later
                // finds it already there. The clone flags are not known here:
                // the extensions that need them inherit at the fork event.
                self.runtime.child_attached(pid, parent, None);
            }
        }
        let exe_is_null = self
            .tracees
            .get_tracee(None, pid, false)
            .map(|tracee| tracee.parent.is_some())
            .unwrap_or(false);
        // A fork copies tracee->is_aarch32 (the C's attach_child()), which the
        // ABI of the child reads until its next execve. Only a new register
        // cache needs it: this reads /proc/<pid>/status when the parent is not
        // registered yet, so it must not run on every stop.
        let inherited = if self.regs.contains_key(&pid) {
            false
        } else {
            self.inherited_aarch32(pid)
        };
        let state = self.states.entry(pid).or_insert_with(|| {
            let mut state = TraceeState::new(vpid);
            state.event.exe_is_null = exe_is_null;
            state
        });
        let regs = self.regs.entry(pid).or_insert_with(|| {
            let mut regs = RegTracee::new(arch);
            regs.is_aarch32 = inherited;
            regs
        });
        let mut child_requests = Vec::new();
        let signal = {
            let mut context = LiveEventContext {
                pid,
                arch,
                regs,
                regs_fetched_at_stop: state.event.regs_fetched_at_stop,
                siginfo: state.siginfo.take(),
                filtered_flags: &self.filtered_flags,
                extensions: &mut self.extensions,
                tracees: &mut self.tracees,
                child_requests: &mut child_requests,
                ptrace_requests: &mut self.ptrace_requests,
                runtime: &mut self.runtime,
            };
            let signal =
                event_rs::port::handle_tracee_event(&mut state.event, tracee_status, &mut context);
            state.event.regs_fetched_at_stop = context.regs_fetched_at_stop;
            state.siginfo = context.siginfo;
            signal
        };

        // The child lifecycle operations the handler asked for run now, on
        // the whole live state. The runtime's stages queue theirs in it too.
        child_requests.append(&mut self.runtime.take_child_requests());
        for request in child_requests {
            self.run_child_request(request);
        }

        // The ptrace emulation's operations on other tracees, in order.
        self.drain_ptrace_requests();

        // The C's handle_tracee_event() ends by clearing the ptracee event it
        // handled (`tracee->as_ptracee.event4.proot.pending = false`).
        if let Some(tracee) = self.tracees.get_mut(pid) {
            tracee.proot_event_pending = false;
        }

        signal
    }

    fn restart_tracee(&mut self, pid: i32, signal: i32) {
        let _ = self.restart_tracee_live(pid, signal);
    }

    fn execve_done(&mut self, pid: i32) {
        self.runtime.execve_done(pid);
    }

    fn note_waitpid_error(&mut self) {}
}

/// [`ChildHooks`] over the live per-tracee event state: the process side is
/// the real `ptrace(2)`/`waitid(2)`/`/proc`, the events are the loop's.
struct LiveChildHooks<'a> {
    states: &'a mut std::collections::HashMap<i32, TraceeState>,
    notes: &'a mut Vec<(i32, String)>,
    attached: &'a mut Vec<(i32, i32)>,
    attached_to_ptracer: &'a mut Vec<(i32, i32, u64)>,
}

impl ChildHooks for LiveChildHooks<'_> {
    fn ptrace_get_event_msg(&mut self, pid: i32) -> Result<u64, i32> {
        crate::get_event_msg(pid)
    }

    fn is_still_traced(&mut self, pid: i32) -> bool {
        crate::is_still_traced(pid)
    }

    fn read_proc_status_ids(&mut self, pid: i32) -> Result<(i32, i32, i32), i32> {
        let status = std::fs::read_to_string(format!("/proc/{pid}/status"))
            .map_err(|error| -error.raw_os_error().unwrap_or(libc::EIO))?;
        tracee_registry_rs::read_proc_status_ids(&status)
    }

    fn attach_to_ptracer(&mut self, child: i32, ptracer: i32, inherited_options: u64) {
        self.attached_to_ptracer
            .push((child, ptracer, inherited_options));
    }

    fn restart_tracee(&mut self, pid: i32, signal: i32) -> bool {
        let state = self
            .states
            .entry(pid)
            .or_insert_with(|| TraceeState::new(0));
        let mut issue = |how: i32, signal: i32| crate::restart_tracee(pid, how, signal);
        event_rs::port::restart_tracee(&mut state.event, signal, &mut issue)
    }

    fn handle_ptracee_event(&mut self, _child: i32, _status: i32) -> bool {
        // No external ptracer in the app runtime yet.
        false
    }

    fn release_stopped_child(&mut self, child: i32) -> bool {
        let state = self
            .states
            .entry(child)
            .or_insert_with(|| TraceeState::new(0));
        if state.event.sigstop != sigstop::PENDING || state.event.running {
            return false;
        }
        // SIGSTOP_ALLOWED: the parent is known from now on.
        state.event.sigstop = sigstop::ALLOWED;
        // Its ptracer, if any, would be notified of the SIGSTOP event here
        // (handle_ptracee_event(child, __W_STOPCODE(SIGSTOP))).
        let mut issue = |how: i32, signal: i32| crate::restart_tracee(child, how, signal);
        event_rs::port::restart_tracee(&mut state.event, 0, &mut issue)
    }

    fn inherit_event_state(&mut self, child: i32, parent: i32) {
        let Some(parent_state) = self.states.get(&parent) else {
            return;
        };
        let (seccomp, sysexit_pending, exe_is_null) = (
            parent_state.event.seccomp,
            parent_state.event.sysexit_pending,
            parent_state.event.exe_is_null,
        );
        let child_state = self
            .states
            .entry(child)
            .or_insert_with(|| TraceeState::new(0));
        child_state.event.seccomp = seccomp;
        child_state.event.sysexit_pending = sysexit_pending;
        child_state.event.exe_is_null = exe_is_null;
        // The app copies the state the C keeps on its Tracee (the
        // file-system name-space, the exe, ...).
        self.attached.push((child, parent));
    }

    fn note(&mut self, parent: i32, message: &str) {
        self.notes.push((parent, message.to_string()));
    }
}

/// [`ChildRegs`] over a tracee's register cache: the C's `fetch_regs()`,
/// `get_sysnum()`, `peek_reg()` and `peek_word()`.
struct LiveChildRegs<'a> {
    pid: i32,
    arch: Arch,
    regs: &'a mut RegTracee,
    fetched: bool,
}

impl ChildRegs for LiveChildRegs<'_> {
    fn fetch_regs(&mut self) -> Result<(), i32> {
        if self.fetched {
            return Ok(());
        }
        let mut io = LiveRegisterIo::new(LiveTracee { pid: self.pid }, self.arch);
        io.fetch_regs(self.regs)?;
        self.fetched = true;
        Ok(())
    }

    fn sysnum(&self) -> u64 {
        // get_sysnum(parent, CURRENT): the ABI translates the kernel's
        // number to PRoot's PR_* one.
        let raw = self.regs.peek_reg(RegVersion::Current, Reg::Num);
        syscall_rs::regs::translate_bank_sysnum(self.regs.abi() as i32, raw).max(0) as u64
    }

    fn peek_reg(&self, reg: usize) -> u64 {
        // The C's register indexes: SYSARG_1 .. SYSARG_6, STACK_POINTER.
        let reg = match reg {
            1 => Reg::Arg1,
            2 => Reg::Arg2,
            3 => Reg::Arg3,
            4 => Reg::Arg4,
            5 => Reg::Arg5,
            6 => Reg::Arg6,
            8 => Reg::StackPointer,
            _ => return 0,
        };
        self.regs.peek_reg(RegVersion::Current, reg)
    }

    fn peek_word(&mut self, address: u64) -> Result<u64, i32> {
        let word = crate::peek_word(self.pid, address)?;
        // peek_word(tracee): only the 32 least significant bits of a 32-bit
        // tracee's word are meaningful.
        Ok(if self.regs.is_32on64_mode() {
            word & 0xFFFF_FFFF
        } else {
            word
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::NoopRuntime;

    /// The event loop drives a real traced child to its exit the way
    /// `main()` does: launch, trace, restart. With the no-op runtime the
    /// syscall translation is skipped (no exe), so this checks the loop and
    /// the live context themselves.
    #[test]
    fn a_real_child_runs_through_the_event_loop() {
        let _live = crate::test_support::live_guard();
        let exe = std::ffi::CString::new("/bin/true").unwrap();
        let arg0 = std::ffi::CString::new("true").unwrap();
        let child = crate::launch_process(&exe, &[&arg0], || {}, |_| {}).expect("forked");

        let arch = if cfg!(target_arch = "aarch64") {
            Arch::Arm64
        } else {
            Arch::X86_64
        };
        let mut live = LiveEventLoop::<NoopRuntime>::new(arch);
        // main() pre-creates the first tracee before launch_process().
        live.tracees.new_tracee(child);

        // /bin/true exits 0, and the loop ends when no tracee is left.
        assert_eq!(event_rs::port::event_loop_with(&mut live), 0);
        assert!(live.tracees.is_empty());
    }

    #[test]
    fn a_terminated_tracee_is_marked_and_freed() {
        let mut live = LiveEventLoop::<NoopRuntime>::new(Arch::Arm64);
        live.tracees.new_tracee(4242);
        // A status of a killed process: not stopped.
        let killed = libc::SIGKILL;
        assert_eq!(live.handle_tracee_event(4242, killed), 0);
        assert!(live.tracees.iter().next().unwrap().terminated);

        live.free_terminated_tracees();
        assert!(live.tracees.is_empty());
    }

    #[test]
    fn the_tracee_state_is_kept_by_pid() {
        let mut live = LiveEventLoop::<NoopRuntime>::new(Arch::Arm64);
        live.tracees.new_tracee(9);
        let vpid = live.tracees.iter().next().unwrap().vpid as u64;
        assert_eq!(live.state_of(9).event.vpid, vpid);
        live.state_of(9).event.regs_fetched_at_stop = true;
        assert!(live.state_of(9).event.regs_fetched_at_stop);
        // A pid with no tracee: a fresh state.
        assert!(!live.state_of(10).event.regs_fetched_at_stop);
    }

    #[test]
    fn a_new_status_reaches_the_extensions() {
        fn callback(
            _extension: &mut extension_rs::Extension,
            event: ExtensionEvent,
            data1: i64,
            _data2: i64,
        ) -> i32 {
            // Claim the stop status 0x7f.
            (event == ExtensionEvent::NewStatus && data1 == 0x7f) as i32
        }

        let mut live = LiveEventLoop::<NoopRuntime>::new(Arch::Arm64);
        live.tracees.new_tracee(7);
        live.extensions
            .get(7, true)
            .unwrap()
            .new_extension(callback);

        // Claimed by the extension: the loop skips the tracee.
        assert!(!live.notify_extensions_new_status(7, 0x7f));
        // Not claimed (or no extension at all): PRoot handles it.
        assert!(live.notify_extensions_new_status(7, 0x1234));
        assert!(live.notify_extensions_new_status(8, 0x7f));
    }

    #[test]
    fn a_shadowed_pipe_is_released_when_its_writers_close() {
        use std::os::unix::io::AsRawFd;

        let mut live = LiveEventLoop::<NoopRuntime>::new(Arch::Arm64);
        let (reader, writer) = std::io::pipe().unwrap();

        live.shadows
            .shadow_new_pipe(std::process::id() as i32, reader.as_raw_fd());
        assert!(live.shadow_pipes_held());
        assert_eq!(live.shadows.held(), 1);

        // The writer is still there: the shadow stays.
        live.shadow_pipes_reap();
        assert!(live.shadow_pipes_held());

        // Once every write end is closed, POLLHUP releases it (the reap is
        // rate-limited to 25 ms).
        drop(writer);
        std::thread::sleep(std::time::Duration::from_millis(30));
        live.shadow_pipes_reap();
        assert!(!live.shadow_pipes_held());
        assert_eq!(live.shadows.held(), 0);
    }

    #[test]
    fn only_pipes_are_shadowed() {
        use std::os::unix::io::AsRawFd;

        let mut live = LiveEventLoop::<NoopRuntime>::new(Arch::Arm64);
        let file = std::fs::File::open("/dev/null").unwrap();
        live.shadows
            .shadow_new_pipe(std::process::id() as i32, file.as_raw_fd());
        assert!(!live.shadow_pipes_held());

        // Disarming an unarmed timer does nothing (and arms no signal).
        live.shadow_pipes_set_timer(false);
    }

    #[test]
    fn a_stopped_tracee_is_not_terminated() {
        let mut live = LiveEventLoop::<NoopRuntime>::new(Arch::Arm64);
        live.tracees.new_tracee(4243);
        // A stopped status: WIFSTOPPED, stop signal SIGSTOP.
        let stopped = (libc::SIGSTOP << 8) | 0x7f;
        // The first SIGSTOP only notifies the tracer: it is swallowed.
        assert_eq!(live.handle_tracee_event(4243, stopped), 0);
        // Once allowed, the next one is delivered.
        assert_eq!(live.handle_tracee_event(4243, stopped), libc::SIGSTOP);
        assert!(!live.tracees.iter().next().unwrap().terminated);
        // The handler queued the restart: the syscall stop comes next.
        let state = live.states.get(&4243).expect("the tracee state");
        assert_eq!(state.event.restart_how, ptrace_rs::request::SYSCALL as i32);
    }

    /// A stop of a ptracee with a ptracer is stored for that ptracer (the
    /// first signal starts the tracing) and the ptracee is kept stopped.
    #[test]
    fn a_ptracee_event_is_reported_to_its_ptracer() {
        let mut live = LiveEventLoop::<NoopRuntime>::new(Arch::Arm64);
        live.tracees.new_tracee(10);
        let ptracee = live.tracees.new_tracee(20);
        ptracee.ptracer = Some(10);

        let stopped = (libc::SIGSTOP << 8) | 0x7f;
        assert!(live.handle_ptracee_event(20, stopped));

        let ptracee = live.tracees.get(20).expect("the ptracee");
        assert!(ptracee.tracing_started);
        assert!(ptracee.proot_event_pending);
        assert_eq!(ptracee.proot_event_value, stopped);
        assert!(ptracee.ptracer_event_pending);
        assert_eq!(ptracee.ptracer_event_value, stopped);
    }

    /// When the ptracer is waiting for its ptracee, the event is consumed by
    /// its wait (the status is poked at SYSARG_2, when set) and the ptracer
    /// is asked to run again.
    #[test]
    fn a_waiting_ptracer_is_answered_its_ptracee_event() {
        let mut live = LiveEventLoop::<NoopRuntime>::new(Arch::Arm64);
        live.tracees.new_tracee(10);
        live.tracees.get_mut(10).expect("the ptracer").wait_pid = 20;
        live.tracees.get_mut(10).expect("the ptracer").wait_options = 0;
        live.states.insert(10, TraceeState::new(0));
        live.states
            .get_mut(&10)
            .expect("the ptracer state")
            .event
            .restart_how = ptrace_rs::request::SYSCALL as i32;
        let ptracee = live.tracees.new_tracee(20);
        ptracee.ptracer = Some(10);
        ptracee.tracing_started = true;

        let stopped = (libc::SIGSTOP << 8) | 0x7f;
        let keep_stopped = live.handle_ptracee_event(20, stopped);

        // The ptracer's wait is no longer blocked, and the event was handed
        // to it (no SYSARG_2 address is cached for it, so nothing is poked).
        assert_eq!(live.tracees.get(10).expect("the ptracer").wait_pid, 0);
        assert!(
            !live
                .tracees
                .get(20)
                .expect("the ptracee")
                .ptracer_event_pending
        );
        // Restarting the ptracer fails on a fake pid, so the C lets the
        // ptracee go on instead of keeping it stopped.
        assert!(!keep_stopped);
    }

    /// The operations queued by a translation run after it: the SIGSTOP
    /// disposition of a woken ptracer, and a ptracee's pending PRoot event
    /// with its restart.
    #[test]
    fn queued_ptrace_requests_run_after_the_translation() {
        let mut live = LiveEventLoop::<NoopRuntime>::new(Arch::Arm64);
        live.tracees.new_tracee(10);
        live.states.insert(10, TraceeState::new(0));

        live.run_ptrace_request(syscall_rs::PtraceRequest::SetSigstop {
            tracee: 10,
            sigstop: sigstop::PENDING,
        });
        assert_eq!(
            live.states
                .get(&10)
                .expect("the tracee state")
                .event
                .sigstop,
            sigstop::PENDING
        );

        // The ptracee's event is handled, then it is restarted: on a fake
        // pid the ptrace(2) restart fails, but the event is cleared.
        live.tracees.new_tracee(20);
        live.states.insert(20, TraceeState::new(0));
        live.tracees
            .get_mut(20)
            .expect("the ptracee")
            .proot_event_pending = true;
        live.run_ptrace_request(syscall_rs::PtraceRequest::TraceeEvent {
            ptracee: 20,
            event: Some((libc::SIGSTOP << 8) | 0x7f),
            signal: 0,
            forced_signal: None,
            restart_how: None,
        });
        assert!(
            !live
                .tracees
                .get(20)
                .expect("the ptracee")
                .proot_event_pending
        );
    }
}
