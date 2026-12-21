//! The live [`EventContext`]: the state and host calls of the ported
//! `handle_tracee_event()` (`event_rs`), glued to the real `ptrace(2)` calls,
//! the tracee registry, the extension registry and the app runtime.
//!
//! The C keeps everything on one `Tracee`; the port splits it: the event state
//! is [`crate::event_loop::TraceeState`], the process registry is
//! `tracee_registry_rs`, the register cache is `reg_rs`, and the operations
//! that need the app's ownership decisions are [`EventRuntime`].

use std::ffi::c_void;

use event_rs::port::{EventContext, EventTracee};
use extension_rs::{ExtensionEvent, ExtensionRegistry};
use reg_rs::{Arch, Reg, RegVersion, RegisterIo, Tracee as RegTracee};
use seccomp_rs::{FILTER_SYSEXIT, FilteredFlags, PR_VOID};
use syscall_rs::regs::translate_syscall_regs;
use syscall_rs::{SYSCALL_AVOIDER, SyscallHost};
use tracee_registry_rs::Tracees;

use crate::{LiveRegisterIo, LiveTracee, kernel_supports_ptrace_event_seccomp, ptrace_setoptions};

/// `SYS_SECCOMP` (`signal.h`): the `si_code` of a `SIGSYS` raised by a
/// seccomp filter.
pub const SYS_SECCOMP: i32 = 1;

/// The app-level operations the event handler needs but that live-rs cannot
/// decide: tracee ownership, architecture checks and the seccomp rewrite live
/// in the app runtime.
///
/// [`SyscallHost`] is the seam of the syscall translation, reused as is: the
/// app provides the enter/exit stages, so the live context never stubs one.
pub trait EventRuntime: SyscallHost {
    /// `check_architecture(tracee)`.
    fn check_architecture(&mut self, tracees: &mut Tracees, pid: i32);
    /// The child lifecycle registered @child as a child of @parent: the
    /// state a fork copies (the file-system name-space, its exe, ...).
    /// `clone_flags` is `None` when the clone flags are not known yet (the
    /// child's first stop may come before its fork event); it carries the
    /// `CLONE_THREAD` bit once they are.
    fn child_attached(&mut self, child: i32, parent: i32, clone_flags: Option<u64>);
    /// The tracee @pid has executed its new program (the PTRACE_EVENT_EXEC
    /// stop): the state an execve(2) commits.
    fn execve_done(&mut self, pid: i32);
    /// The tracee @pid was freed with its registry entry.
    fn tracee_freed(&mut self, pid: i32);
    /// `get_execve_tracee()`: the thread @from became the process @to
    /// (its pid), so the state keyed by the thread moves to the leader.
    fn tracee_renamed(&mut self, from: i32, to: i32);
    /// `handle_seccomp_event(tracee)`: the signal to deliver.
    fn handle_seccomp_event(
        &mut self,
        extensions: &mut ExtensionRegistry,
        pid: i32,
        tracee: &mut dyn syscall_rs::TraceeState,
        regs: syscall_rs::regs::TraceeRegs<'_>,
    ) -> i32;
    /// The C's `note(tracee, level, kind, message)`, formatted by the app.
    fn note(&mut self, pid: i32, message: &str);
    /// `VERBOSE(tracee, level, message)`: informational, gated on the verbosity level.
    fn note_verbose(&mut self, _pid: i32, _level: i32, _message: &str) {}
    /// A short "(last syscall: ...)" suffix for the death report of @pid.
    fn describe_last_syscall(&mut self, _pid: i32) -> String {
        String::new()
    }
    /// The tracee is at its `PTRACE_EVENT_EXIT` stop: @pc is its program
    /// counter, @sysnum the syscall it was in and @exit_status what it is
    /// about to exit with (a wait status).
    fn report_tracee_exit(
        &mut self,
        _pid: i32,
        _vpid: u64,
        _pc: u64,
        _sysnum: i32,
        _exit_status: i32,
    ) {
    }
    /// `restart_original_syscall(ptracer)`: append the ptracer's original
    /// syscall to its chain, so the `chain_next_syscall()` that follows
    /// restarts it (the C's `ptrace/wait.c` `update_wait_status()`).
    fn restart_original_syscall(&mut self, pid: i32, regs: syscall_rs::regs::TraceeRegs<'_>);
    /// The child lifecycle operations the runtime's syscall stages asked
    /// for (they run after the event handler, on the whole live state).
    fn take_child_requests(&mut self) -> Vec<ChildRequest> {
        Vec::new()
    }
}

/// The kernel's `siginfo_t` fields the event handler reads, laid out as the
/// C's struct: `#[repr(C)]` inserts the same padding as the kernel's
/// definition, so the offsets below are the C's `offsetof` values.
#[repr(C)]
struct SiginfoFields {
    si_signo: i32,
    si_errno: i32,
    si_code: i32,
    // The union of siginfo_t, represented by its `_sigsys` member.
    si_call_addr: *mut c_void,
    si_syscall: i32,
    si_arch: u32,
}

/// `offsetof(siginfo_t, si_code)`.
const SI_CODE_OFFSET: usize = std::mem::offset_of!(SiginfoFields, si_code);
/// `offsetof(siginfo_t, _sigsys.si_syscall)`.
const SI_SYSCALL_OFFSET: usize = std::mem::offset_of!(SiginfoFields, si_syscall);

/// Read one `int` of a siginfo buffer at `offset`.
fn siginfo_int(bytes: &[u8], offset: usize) -> i32 {
    // INFALLIBLE: the buffer is SIGINFO_SIZE bytes and every field offset of
    // the kernel's struct is far below that.
    let mut word = [0u8; 4];
    word.copy_from_slice(&bytes[offset..offset + 4]);
    i32::from_ne_bytes(word)
}

/// A child lifecycle operation the event handler asked for.
///
/// The handler runs while the loop has the current tracee's state borrowed,
/// so the operation itself runs after it returns: the loop then borrows the
/// live state (`states`, `regs`), the `ChildLifecycle` and the pending-child
/// bookkeeping together.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChildRequest {
    /// `new_child(tracee, clone_flags)`.
    NewChild {
        /// The tracee that called the fork-like syscall.
        pid: i32,
        /// The event's guess of the clone flags.
        clone_flags: u64,
    },
    /// `adopt_held_children()`.
    AdoptHeld,
    /// `resolve_pending_child(tracee)`.
    ResolvePending {
        /// The tracee at the exit stage of its fork-like syscall.
        pid: i32,
    },
    /// `sysvipc_wake_tracee()`: signal @pid with SIGSTOP and ignore that stop,
    /// so its interrupted ppoll returns and the extension resumes it.
    StopTracee {
        /// The tracee to wake.
        pid: i32,
    },
}

/// The live [`EventContext`] of one tracee: everything `handle_tracee_event()`
/// needs besides the [`event_rs::port::EventTracee`] it is passed.
///
/// The event state's fields the handler and the context both read
/// (`regs_fetched_at_stop`, `siginfo`) are mirrored here: the caller syncs
/// them back after the call (see [`crate::event_loop`]). The C shares them
/// because it has one `Tracee`; the mirror is exact because the C clears
/// `regs_fetched_at_stop` inside `translate_syscall()` and the handler is the
/// only other writer.
pub struct LiveEventContext<'a, R: EventRuntime> {
    /// The pid of the tracee (the C's `tracee->pid`).
    pub pid: i32,
    /// The architecture of the tracee, for the register I/O.
    pub arch: Arch,
    /// `tracee->_regs`: the register cache.
    pub regs: &'a mut RegTracee,
    /// `tracee->regs_fetched_at_stop`.
    pub regs_fetched_at_stop: bool,
    /// `tracee->siginfo`, as the bytes `PTRACE_GETSIGINFO` returned.
    pub siginfo: Option<Vec<u8>>,
    /// `filtered_flags`: the seccomp filter's remembered flags.
    pub filtered_flags: &'a FilteredFlags,
    /// `tracee->extensions`.
    pub extensions: &'a mut ExtensionRegistry,
    /// The tracee registry.
    pub tracees: &'a mut Tracees,
    /// The child lifecycle operations the handler asked for.
    pub child_requests: &'a mut Vec<ChildRequest>,
    /// The operations on other tracees the ptrace emulation queued.
    pub ptrace_requests: &'a mut Vec<syscall_rs::PtraceRequest>,
    /// The app runtime: the operations only the app can decide.
    pub runtime: &'a mut R,
}

/// The [`syscall_rs::TraceeState`] of one translation: the event state of the
/// tracee (the C keeps these fields on the same `Tracee` the syscall stages
/// get) and the tracee list, where the ptrace emulation reads and writes the
/// fields of the other tracees.  A local wrapper, since both traits and types
/// are foreign here.
pub(crate) struct EventState<'a> {
    /// The pid of the tracee this translation runs for.
    pid: i32,
    /// Its event state.
    event: &'a mut EventTracee,
    /// The tracee list (`tracees` in the C).
    tracees: &'a mut Tracees,
    /// The operations on other tracees, queued for the event loop.
    requests: &'a mut Vec<syscall_rs::PtraceRequest>,
}

impl<'a> EventState<'a> {
    /// The state of the translation of @pid.
    pub(crate) fn new(
        pid: i32,
        event: &'a mut EventTracee,
        tracees: &'a mut Tracees,
        requests: &'a mut Vec<syscall_rs::PtraceRequest>,
    ) -> Self {
        EventState {
            pid,
            event,
            tracees,
            requests,
        }
    }
}

impl syscall_rs::TraceeState for EventState<'_> {
    fn has_exe(&self) -> bool {
        !self.event.exe_is_null
    }
    fn is_enter_stage(&self) -> bool {
        self.event.is_in_sysenter()
    }
    fn restart_how(&self) -> i32 {
        self.event.restart_how
    }
    fn set_restart_how(&mut self, how: i32) {
        self.event.restart_how = how;
    }
    fn status(&self) -> i32 {
        self.event.status as i32
    }
    fn set_status(&mut self, status: i32) {
        self.event.status = status as u64;
    }
    fn set_sysexit_pending(&mut self, pending: bool) {
        self.event.sysexit_pending = pending;
    }
    fn set_restore_original_regs(&mut self, restore: bool) {
        self.event.restore_original_regs = restore;
    }
    fn restore_original_regs(&self) -> bool {
        self.event.restore_original_regs
    }
    fn restore_original_regs_after_seccomp_event(&self) -> bool {
        self.event.restore_original_regs_after_seccomp_event
    }
    fn set_restore_original_regs_after_seccomp_event(&mut self, restore: bool) {
        self.event.restore_original_regs_after_seccomp_event = restore;
    }
    fn set_voided_syscall_cancelled(&mut self, cancelled: bool) {
        self.event.voided_syscall_cancelled = cancelled;
    }
    fn restore_sysarg1_after_sigsys(&self) -> bool {
        self.event.restore_sysarg1_after_sigsys
    }
    fn set_restore_sysarg1_after_sigsys(&mut self, restore: bool) {
        self.event.restore_sysarg1_after_sigsys = restore;
    }

    // The ptrace emulation: the C fields live on the tracee itself.

    fn waits_in(&self, pid: i32) -> i32 {
        self.tracees
            .get(pid)
            .map(|tracee| tracee.waits_in)
            .unwrap_or(0)
    }
    fn set_waits_in(&mut self, pid: i32, waits_in: i32) {
        if let Some(tracee) = self.tracees.get_mut(pid) {
            tracee.waits_in = waits_in;
        }
    }
    fn nb_ptracees(&self, pid: i32) -> usize {
        self.tracees
            .get(pid)
            .map(|tracee| tracee.nb_ptracees)
            .unwrap_or(0)
    }
    fn wait_pid(&self, pid: i32) -> i32 {
        self.tracees
            .get(pid)
            .map(|tracee| tracee.wait_pid)
            .unwrap_or(0)
    }
    fn set_wait_pid(&mut self, pid: i32, wait_pid: i32) {
        if let Some(tracee) = self.tracees.get_mut(pid) {
            tracee.wait_pid = wait_pid;
        }
    }
    fn wait_options(&self, pid: i32) -> u64 {
        self.tracees
            .get(pid)
            .map(|tracee| tracee.wait_options)
            .unwrap_or(0)
    }
    fn set_wait_options(&mut self, pid: i32, wait_options: u64) {
        if let Some(tracee) = self.tracees.get_mut(pid) {
            tracee.wait_options = wait_options;
        }
    }
    fn ptracer_of(&self, pid: i32) -> Option<i32> {
        self.tracees.get(pid).and_then(|tracee| tracee.ptracer)
    }
    fn options_of(&self, pid: i32) -> u64 {
        self.tracees
            .get(pid)
            .map(|tracee| tracee.options)
            .unwrap_or(0)
    }
    fn set_options_of(&mut self, pid: i32, options: u64) {
        if let Some(tracee) = self.tracees.get_mut(pid) {
            tracee.options = options;
        }
    }
    fn ignore_syscalls_of(&self, pid: i32) -> bool {
        self.tracees
            .get(pid)
            .map(|tracee| tracee.ignore_syscalls)
            .unwrap_or(false)
    }
    fn set_ignore_syscalls_of(&mut self, pid: i32, ignore: bool) {
        if let Some(tracee) = self.tracees.get_mut(pid) {
            tracee.ignore_syscalls = ignore;
        }
    }
    fn ignore_loader_syscalls_of(&self, pid: i32) -> bool {
        self.tracees
            .get(pid)
            .map(|tracee| tracee.ignore_loader_syscalls)
            .unwrap_or(false)
    }
    fn set_ignore_loader_syscalls_of(&mut self, pid: i32, ignore: bool) {
        if let Some(tracee) = self.tracees.get_mut(pid) {
            tracee.ignore_loader_syscalls = ignore;
        }
    }
    fn proot_event_of(&self, pid: i32) -> (i32, bool) {
        self.tracees
            .get(pid)
            .map(|tracee| (tracee.proot_event_value, tracee.proot_event_pending))
            .unwrap_or((0, false))
    }
    fn set_proot_event_of(&mut self, pid: i32, value: i32, pending: bool) {
        if let Some(tracee) = self.tracees.get_mut(pid) {
            tracee.proot_event_value = value;
            tracee.proot_event_pending = pending;
        }
    }
    fn ptracer_event_of(&self, pid: i32) -> (i32, bool) {
        self.tracees
            .get(pid)
            .map(|tracee| (tracee.ptracer_event_value, tracee.ptracer_event_pending))
            .unwrap_or((0, false))
    }
    fn set_ptracer_event_of(&mut self, pid: i32, value: i32, pending: bool) {
        if let Some(tracee) = self.tracees.get_mut(pid) {
            tracee.ptracer_event_value = value;
            tracee.ptracer_event_pending = pending;
        }
    }
    fn is_zombie_of(&self, pid: i32) -> bool {
        self.tracees
            .get(pid)
            .map(|tracee| tracee.is_zombie)
            .unwrap_or(false)
    }
    fn disable_seccomp(&mut self, _pid: i32) {
        // The seccomp state of a tracee is its event state's, not its
        // registry entry's: the translation runs for this tracee, whose
        // event state is right here.
        if self.event.seccomp == event_rs::port::SeccompState::Enabled {
            self.event.seccomp = event_rs::port::SeccompState::Disabling;
        }
    }
    fn tracee(&self, pid: i32) -> Option<i32> {
        self.tracees.get(pid).map(|tracee| tracee.pid)
    }
    fn tracee_has_no_exe(&self, _pid: i32) -> bool {
        // The C's `tracee->exe` is PRoot's own notion of a program loaded
        // for the tracee; the live layer keeps it as a GuestFs state the
        // tracee list does not carry.  The check only decides a warning, so
        // assume it has one.
        false
    }
    fn stopped_ptracee(&self, pid: i32, only_with_pevent: bool, wait_options: u64) -> Option<i32> {
        self.tracees
            .get_stopped_ptracee(self.pid, pid, only_with_pevent, wait_options)
            .map(|tracee| tracee.pid)
    }
    fn has_ptracees(&self, pid: i32, wait_options: u64) -> bool {
        self.tracees.has_ptracees(self.pid, pid, wait_options)
    }
    fn attach_to_ptracer(&mut self, ptracee: i32, ptracer: i32) {
        self.tracees.attach_to_ptracer(ptracee, ptracer);
    }
    fn detach_from_ptracer(&mut self, ptracee: i32) {
        self.tracees.detach_from_ptracer(ptracee);
    }
    fn free_zombie(&mut self, pid: i32) {
        self.tracees.free_zombie(pid);
    }
    fn parent_of(&self, pid: i32) -> Option<i32> {
        self.tracees.get(pid).and_then(|tracee| tracee.parent)
    }
    fn is_clone(&self, pid: i32) -> bool {
        self.tracees
            .get(pid)
            .map(|tracee| tracee.clone)
            .unwrap_or(false)
    }
    fn kill_stop(&mut self, pid: i32) -> i32 {
        crate::kill(pid, libc::SIGSTOP)
    }
    fn update_wait_status(
        &mut self,
        ptracer: i32,
        ptracee: i32,
    ) -> Option<tracee_registry_rs::WaitStatusUpdate> {
        Some(self.tracees.update_wait_status(ptracer, ptracee))
    }
    fn finish_wait_status(&mut self, ptracee: i32) {
        if let Some(tracee) = self.tracees.get_mut(ptracee) {
            tracee.ptracer_event_pending = false;
        }
        if self
            .tracees
            .get(ptracee)
            .map(|tracee| tracee.is_zombie)
            .unwrap_or(false)
        {
            self.tracees.free_zombie(ptracee);
        }
    }
    fn queue_ptrace_request(&mut self, request: syscall_rs::PtraceRequest) {
        self.requests.push(request);
    }
}

/// The [`SyscallHost`] of one translation: the app's runtime (the C's world
/// besides the tracee's own fields).
struct ContextHost<'a, R: EventRuntime> {
    runtime: &'a mut R,
    pid: i32,
}

impl<R: EventRuntime> SyscallHost for ContextHost<'_, R> {
    fn pid(&self) -> i32 {
        self.pid
    }

    fn fetch_regs_if_needed(&mut self) -> Result<(), i32> {
        // The caller fetched the registers: translate_syscall_regs() runs on
        // the register cache this host has no access to.
        Ok(())
    }

    fn chain(&mut self, pid: i32) -> &mut chain_rs::Chain {
        self.runtime.chain(pid)
    }

    fn notify_extensions(
        &mut self,
        pid: i32,
        event: syscall_rs::ExtensionEvent,
        tracee: &mut dyn syscall_rs::TraceeState,
        regs: &mut dyn syscall_rs::SyscallRegs,
    ) -> i32 {
        self.runtime.notify_extensions(pid, event, tracee, regs)
    }

    fn translate_syscall_enter(
        &mut self,
        pid: i32,
        tracee: &mut dyn syscall_rs::TraceeState,
        regs: &mut dyn syscall_rs::SyscallRegs,
    ) -> i32 {
        self.runtime.translate_syscall_enter(pid, tracee, regs)
    }

    fn translate_syscall_exit(
        &mut self,
        pid: i32,
        tracee: &mut dyn syscall_rs::TraceeState,
        regs: &mut dyn syscall_rs::SyscallRegs,
    ) {
        self.runtime.translate_syscall_exit(pid, tracee, regs)
    }

    fn chain_next_syscall(
        &mut self,
        pid: i32,
        tracee: &mut dyn syscall_rs::TraceeState,
        regs: &mut dyn syscall_rs::SyscallRegs,
    ) {
        self.runtime.chain_next_syscall(pid, tracee, regs)
    }

    fn restart_current_syscall_as_chained(
        &mut self,
        pid: i32,
        tracee: &mut dyn syscall_rs::TraceeState,
        regs: &mut dyn syscall_rs::SyscallRegs,
    ) -> i32 {
        self.runtime
            .restart_current_syscall_as_chained(pid, tracee, regs)
    }

    fn print_current_regs(&mut self, verbose_level: i32, message: &str) {
        self.runtime.print_current_regs(verbose_level, message)
    }

    fn kernel_cancels_voided_syscall(&self) -> bool {
        self.runtime.kernel_cancels_voided_syscall()
    }
}

impl<R: EventRuntime> EventContext for LiveEventContext<'_, R> {
    fn current_sysnum(&self) -> i32 {
        // get_sysnum(tracee, CURRENT): the kernel's number translated to
        // PRoot's, with the tracee's ABI.
        syscall_rs::regs::translate_bank_sysnum(
            self.regs.abi() as i32,
            self.regs.peek_reg(RegVersion::Current, Reg::Num),
        )
    }

    fn pr_void(&self) -> i32 {
        PR_VOID
    }

    fn syscall_avoider(&self) -> i32 {
        // (int) SYSCALL_AVOIDER, as the C compares siginfo.si_syscall.
        SYSCALL_AVOIDER as i32
    }

    fn filtered_sysnum_flags(&self, sysnum: i32) -> u64 {
        seccomp_rs::filtered_sysnum_flags(self.filtered_flags, sysnum)
    }

    fn filter_sysexit(&self) -> u64 {
        FILTER_SYSEXIT
    }

    fn fetch_regs(&mut self) -> i32 {
        let mut io = LiveRegisterIo::new(LiveTracee { pid: self.pid }, self.arch);
        match io.fetch_regs(self.regs) {
            Ok(()) => {
                // The event loop sets tracee->regs_fetched_at_stop right after
                // a successful fetch; the mirror takes it here so the next
                // translate_syscall() skips the redundant fetch, as the C does.
                self.regs_fetched_at_stop = true;
                0
            }
            Err(errno) => -errno,
        }
    }

    fn translate_syscall(&mut self, tracee: &mut EventTracee) {
        let mut io = LiveRegisterIo::new(LiveTracee { pid: self.pid }, self.arch);
        // reg.c: fetch the registers once per stop.
        if !tracee.regs_fetched_at_stop && io.fetch_regs(self.regs).is_err() {
            return;
        }
        tracee.regs_fetched_at_stop = false;
        // The registers are in the cache now: the wrapper's fetch is a no-op.
        let mut fetched = true;
        let mut host = ContextHost {
            runtime: self.runtime,
            pid: self.pid,
        };
        let mut state = EventState {
            pid: self.pid,
            event: tracee,
            tracees: self.tracees,
            requests: self.ptrace_requests,
        };
        translate_syscall_regs(self.regs, &mut io, &mut fetched, &mut state, &mut host);
    }

    fn resolve_pending_child(&mut self) {
        self.child_requests
            .push(ChildRequest::ResolvePending { pid: self.pid });
    }

    fn new_child(&mut self, clone_flags: u64) {
        self.child_requests.push(ChildRequest::NewChild {
            pid: self.pid,
            clone_flags,
        });
    }

    fn adopt_held_children(&mut self) {
        self.child_requests.push(ChildRequest::AdoptHeld);
    }

    fn check_architecture(&mut self) {
        self.runtime.check_architecture(self.tracees, self.pid);
    }

    fn terminate_tracee(&mut self) {
        self.tracees.terminate_tracee(self.pid);
    }

    fn were_all_tracees_killed(&self) -> bool {
        self.tracees.were_all_tracees_killed()
    }

    fn handle_ptracee_event(&mut self, _tracee_status: i32) -> bool {
        // The live loop handles the events of a ptracee in
        // `LiveEventLoop::handle_ptracee_event()`: it needs the registers and
        // restart state of the ptracee, which this context does not carry.
        false
    }

    fn notify_extensions_new_status(&mut self, tracee_status: i32) -> bool {
        // notify_extensions(tracee, NEW_STATUS, status, 0) == 0: no
        // extension handled it (no extension list is a 0 too).
        match self.extensions.get(self.pid, false) {
            Some(extensions) => {
                extensions.notify(ExtensionEvent::NewStatus, tracee_status as i64, 0) == 0
            }
            None => true,
        }
    }

    fn ptrace_setoptions(&mut self, options: u64) -> i32 {
        ptrace_setoptions(self.pid, options)
    }

    fn kernel_supports_ptrace_event_seccomp(&self) -> bool {
        kernel_supports_ptrace_event_seccomp()
    }

    fn ptrace_getsiginfo(&mut self) -> i32 {
        let mut siginfo = [0u8; ptrace_rs::SIGINFO_SIZE];
        let result = crate::ptrace(
            ptrace_rs::request::GETSIGINFO as u32,
            self.pid,
            std::ptr::null_mut(),
            siginfo.as_mut_ptr() as *mut c_void,
        );
        if result < 0 {
            return -crate::libc_errno();
        }
        self.siginfo = Some(siginfo.to_vec());
        0
    }

    fn siginfo_si_code(&self) -> i32 {
        self.siginfo
            .as_deref()
            .map(|bytes| siginfo_int(bytes, SI_CODE_OFFSET))
            .unwrap_or(0)
    }

    fn siginfo_si_syscall(&self) -> i32 {
        self.siginfo
            .as_deref()
            .map(|bytes| siginfo_int(bytes, SI_SYSCALL_OFFSET))
            .unwrap_or(0)
    }

    fn has_chained_syscalls(&mut self, _tracee: &EventTracee) -> bool {
        // The chain lives in the runtime here (`tracee->chain` in the C): the
        // C tests the list pointer, which is set even when it is empty.
        self.runtime.chain(self.pid).syscalls.is_some()
    }

    fn handle_seccomp_event(&mut self, tracee: &mut EventTracee) -> i32 {
        let mut io = LiveRegisterIo::new(LiveTracee { pid: self.pid }, self.arch);
        let mut fetched = tracee.regs_fetched_at_stop;
        if syscall_rs::regs::fetch_regs_if_needed(self.regs, &mut io, &mut fetched).is_err() {
            return libc::SIGSYS;
        }
        tracee.regs_fetched_at_stop = false;
        let regs = syscall_rs::regs::TraceeRegs {
            tracee: self.regs,
            io: &mut io,
        };
        let mut state = EventState {
            pid: self.pid,
            event: tracee,
            tracees: self.tracees,
            requests: self.ptrace_requests,
        };
        self.runtime
            .handle_seccomp_event(self.extensions, self.pid, &mut state, regs)
    }

    fn sys_seccomp(&self) -> i32 {
        SYS_SECCOMP
    }

    fn note(&mut self, message: &str) {
        self.runtime.note(self.pid, message);
    }

    fn note_verbose(&mut self, level: i32, message: &str) {
        self.runtime.note_verbose(self.pid, level, message);
    }

    fn describe_last_syscall(&mut self) -> String {
        self.runtime.describe_last_syscall(self.pid)
    }

    fn report_tracee_exit(&mut self, tracee: &mut EventTracee) {
        let mut io = LiveRegisterIo::new(LiveTracee { pid: self.pid }, self.arch);
        let mut fetched = tracee.regs_fetched_at_stop;
        if syscall_rs::regs::fetch_regs_if_needed(self.regs, &mut io, &mut fetched).is_err() {
            return;
        }
        tracee.regs_fetched_at_stop = false;
        let pc = self.regs.peek_reg(RegVersion::Current, Reg::InstrPointer);
        let sysnum = syscall_rs::regs::translate_bank_sysnum(
            self.regs.abi() as i32,
            self.regs.peek_reg(RegVersion::Current, Reg::Num),
        );
        // PTRACE_GETEVENTMSG at the exit event carries the wait status.
        let exit_status = crate::get_event_msg(self.pid)
            .map(|message| message as i32)
            .unwrap_or(0);
        self.runtime
            .report_tracee_exit(self.pid, tracee.vpid, pc, sysnum, exit_status);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::NoopRuntime;

    #[derive(Default)]
    struct RecordingRuntime {
        inner: NoopRuntime,
        notes: Vec<(i32, String)>,
        checked: Vec<i32>,
        seccomp_events: Vec<i32>,
    }

    impl SyscallHost for RecordingRuntime {
        fn pid(&self) -> i32 {
            self.inner.pid()
        }
        fn fetch_regs_if_needed(&mut self) -> Result<(), i32> {
            self.inner.fetch_regs_if_needed()
        }
        fn chain(&mut self, pid: i32) -> &mut chain_rs::Chain {
            self.inner.chain(pid)
        }
        fn notify_extensions(
            &mut self,
            pid: i32,
            event: syscall_rs::ExtensionEvent,
            tracee: &mut dyn syscall_rs::TraceeState,
            regs: &mut dyn syscall_rs::SyscallRegs,
        ) -> i32 {
            self.inner.notify_extensions(pid, event, tracee, regs)
        }
        fn translate_syscall_enter(
            &mut self,
            pid: i32,
            tracee: &mut dyn syscall_rs::TraceeState,
            regs: &mut dyn syscall_rs::SyscallRegs,
        ) -> i32 {
            self.inner.translate_syscall_enter(pid, tracee, regs)
        }
        fn translate_syscall_exit(
            &mut self,
            pid: i32,
            tracee: &mut dyn syscall_rs::TraceeState,
            regs: &mut dyn syscall_rs::SyscallRegs,
        ) {
            self.inner.translate_syscall_exit(pid, tracee, regs)
        }
        fn chain_next_syscall(
            &mut self,
            pid: i32,
            tracee: &mut dyn syscall_rs::TraceeState,
            regs: &mut dyn syscall_rs::SyscallRegs,
        ) {
            self.inner.chain_next_syscall(pid, tracee, regs)
        }
        fn restart_current_syscall_as_chained(
            &mut self,
            pid: i32,
            tracee: &mut dyn syscall_rs::TraceeState,
            regs: &mut dyn syscall_rs::SyscallRegs,
        ) -> i32 {
            self.inner
                .restart_current_syscall_as_chained(pid, tracee, regs)
        }
        fn print_current_regs(&mut self, verbose_level: i32, message: &str) {
            self.inner.print_current_regs(verbose_level, message)
        }
        fn kernel_cancels_voided_syscall(&self) -> bool {
            self.inner.kernel_cancels_voided_syscall()
        }
    }

    impl EventRuntime for RecordingRuntime {
        fn check_architecture(&mut self, _tracees: &mut Tracees, pid: i32) {
            self.checked.push(pid);
        }
        fn restart_original_syscall(&mut self, _pid: i32, _regs: syscall_rs::regs::TraceeRegs<'_>) {
        }
        fn child_attached(&mut self, _child: i32, _parent: i32, _clone_flags: Option<u64>) {}
        fn execve_done(&mut self, _pid: i32) {}
        fn tracee_freed(&mut self, _pid: i32) {}
        fn tracee_renamed(&mut self, _from: i32, _to: i32) {}
        fn handle_seccomp_event(
            &mut self,
            _extensions: &mut ExtensionRegistry,
            pid: i32,
            _tracee: &mut dyn syscall_rs::TraceeState,
            _regs: syscall_rs::regs::TraceeRegs<'_>,
        ) -> i32 {
            self.seccomp_events.push(pid);
            0
        }
        fn note(&mut self, pid: i32, message: &str) {
            self.notes.push((pid, message.to_string()));
        }
    }

    fn context<'a>(
        runtime: &'a mut RecordingRuntime,
        regs: &'a mut RegTracee,
        extensions: &'a mut ExtensionRegistry,
        tracees: &'a mut Tracees,
        filtered_flags: &'a FilteredFlags,
        child_requests: &'a mut Vec<ChildRequest>,
        ptrace_requests: &'a mut Vec<syscall_rs::PtraceRequest>,
    ) -> LiveEventContext<'a, RecordingRuntime> {
        LiveEventContext {
            pid: 21,
            arch: Arch::Arm64,
            regs,
            regs_fetched_at_stop: false,
            siginfo: None,
            filtered_flags,
            extensions,
            tracees,
            child_requests,
            ptrace_requests,
            runtime,
        }
    }

    #[test]
    fn a_chained_syscall_is_seen_by_the_event_logic() {
        use syscall_rs::SyscallHost;

        let mut runtime = RecordingRuntime::default();
        let mut regs = RegTracee::new(Arch::Arm64);
        let mut extensions = ExtensionRegistry::new();
        let mut tracees = Tracees::default();
        let filtered = FilteredFlags::new();
        let mut child_requests = Vec::new();
        let mut ptrace_requests = Vec::new();
        let mut ctx = context(
            &mut runtime,
            &mut regs,
            &mut extensions,
            &mut tracees,
            &filtered,
            &mut child_requests,
            &mut ptrace_requests,
        );
        let event_tracee = EventTracee::new(1);
        // The event tracee's own flag is stale (the chain lives in the
        // runtime): the runtime's chain is what the C's pointer test reads.
        assert!(!ctx.has_chained_syscalls(&event_tracee));
        ctx.runtime.chain(21).syscalls = Some(std::collections::VecDeque::new());
        assert!(ctx.has_chained_syscalls(&event_tracee));
    }

    #[test]
    fn the_context_reads_the_register_bank_and_the_defaults() {
        let mut runtime = RecordingRuntime::default();
        let mut regs = RegTracee::new(Arch::Arm64);
        let mut extensions = ExtensionRegistry::new();
        let mut tracees = Tracees::default();
        let filtered = FilteredFlags::new();
        let mut child_requests = Vec::new();
        let mut ptrace_requests = Vec::new();
        let ctx = context(
            &mut runtime,
            &mut regs,
            &mut extensions,
            &mut tracees,
            &filtered,
            &mut child_requests,
            &mut ptrace_requests,
        );

        // The empty bank holds the kernel number 0, which the ABI maps to
        // its PRoot number (io_setup on arm64, ...).
        assert_eq!(
            ctx.current_sysnum(),
            syscall_rs::regs::translate_bank_sysnum(0, 0)
        );
        assert_eq!(ctx.pr_void(), 0);
        assert_eq!(ctx.syscall_avoider(), SYSCALL_AVOIDER as i32);
        assert_eq!(ctx.filter_sysexit(), FILTER_SYSEXIT);
        assert_eq!(ctx.sys_seccomp(), SYS_SECCOMP);
        // No siginfo yet: the C's zeroed struct reads 0.
        assert_eq!(ctx.siginfo_si_code(), 0);
        assert_eq!(ctx.siginfo_si_syscall(), 0);
        assert_eq!(ctx.filtered_sysnum_flags(0), 0);
    }

    #[test]
    fn the_context_routes_the_app_operations_to_the_runtime() {
        let mut runtime = RecordingRuntime::default();
        let mut regs = RegTracee::new(Arch::Arm64);
        let mut extensions = ExtensionRegistry::new();
        let mut tracees = Tracees::default();
        let filtered = FilteredFlags::new();
        let mut child_requests = Vec::new();
        let mut ptrace_requests = Vec::new();
        {
            let mut ctx = context(
                &mut runtime,
                &mut regs,
                &mut extensions,
                &mut tracees,
                &filtered,
                &mut child_requests,
                &mut ptrace_requests,
            );
            ctx.resolve_pending_child();
            ctx.new_child(0x4000);
            ctx.adopt_held_children();
            ctx.check_architecture();
            assert!(!ctx.handle_ptracee_event(0x7f));
            let mut event_tracee = EventTracee::new(1);
            // The registers are in the cache already (no live ptrace here).
            event_tracee.regs_fetched_at_stop = true;
            assert_eq!(ctx.handle_seccomp_event(&mut event_tracee), 0);
            ctx.note("hello");
        }
        assert_eq!(
            child_requests,
            vec![
                ChildRequest::ResolvePending { pid: 21 },
                ChildRequest::NewChild {
                    pid: 21,
                    clone_flags: 0x4000
                },
                ChildRequest::AdoptHeld,
            ]
        );
        assert_eq!(runtime.checked, vec![21]);
        assert_eq!(runtime.seccomp_events, vec![21]);
        assert_eq!(runtime.notes, vec![(21, "hello".to_string())]);
    }

    #[test]
    fn a_new_status_reaches_the_extensions_and_termination_the_registry() {
        fn callback(
            _extension: &mut extension_rs::Extension,
            event: ExtensionEvent,
            data1: i64,
            _data2: i64,
        ) -> i32 {
            (event == ExtensionEvent::NewStatus && data1 == 0x7f) as i32
        }

        let mut runtime = RecordingRuntime::default();
        let mut regs = RegTracee::new(Arch::Arm64);
        let mut extensions = ExtensionRegistry::new();
        extensions.get(21, true).unwrap().new_extension(callback);
        let mut tracees = Tracees::default();
        tracees.new_tracee(21);
        let filtered = FilteredFlags::new();
        let mut child_requests = Vec::new();
        let mut ptrace_requests = Vec::new();
        {
            let mut ctx = context(
                &mut runtime,
                &mut regs,
                &mut extensions,
                &mut tracees,
                &filtered,
                &mut child_requests,
                &mut ptrace_requests,
            );
            // The callback claims 0x7f: notify_extensions returned nonzero.
            assert!(!ctx.notify_extensions_new_status(0x7f));
            assert!(ctx.notify_extensions_new_status(0x1234));
            assert!(!ctx.were_all_tracees_killed());
            ctx.terminate_tracee();
            assert!(ctx.were_all_tracees_killed());
        }
    }

    #[test]
    fn the_siginfo_layout_matches_the_kernel_struct() {
        // What the kernel writes for a SIGSYS stop of syscall 44.
        let mut bytes = vec![0u8; ptrace_rs::SIGINFO_SIZE];
        bytes[0..4].copy_from_slice(&(11i32).to_ne_bytes()); // si_signo = SIGSEGV
        bytes[SI_CODE_OFFSET..SI_CODE_OFFSET + 4].copy_from_slice(&SYS_SECCOMP.to_ne_bytes());
        bytes[SI_SYSCALL_OFFSET..SI_SYSCALL_OFFSET + 4].copy_from_slice(&44i32.to_ne_bytes());

        assert_eq!(siginfo_int(&bytes, SI_CODE_OFFSET), SYS_SECCOMP);
        assert_eq!(siginfo_int(&bytes, SI_SYSCALL_OFFSET), 44);

        // The union starts right after the three ints, padded to its
        // alignment: 16 bytes in on 64-bit, 12 on 32-bit.
        let expected = if std::mem::size_of::<usize>() == 8 {
            24
        } else {
            16
        };
        assert_eq!(SI_SYSCALL_OFFSET, expected);
    }
}
