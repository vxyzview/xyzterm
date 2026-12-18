//! Port of `ptrace/wait.c`: emulating the ptrace mechanism inside PRoot, so a
//! ptracer in the guest (a debugger, strace, ...) sees its ptracees as the
//! kernel would show them, even though PRoot is the real tracer.
//!
//! Ported: [`waits_in`] (the `WAITS_IN_KERNEL`/`WAITS_IN_PROOT`/
//! `DOESNT_WAIT` state machine of [`translate_wait_enter`] and
//! [`translate_wait_exit`]), [`stringify_event`] and the event classification
//! of [`handle_ptracee_event`] ([`classify_event`]).
//!
//! Not ported: the parts that need a live `Tracee` tree (`get_tracee`,
//! `restart_original_syscall`, `handle_tracee_event`, `restart_tracee`, the
//! kernel `kill`/`poke_int32`): [`PtracerHooks`] stands in for them.

use std::ffi::c_int;

/// The `wait(2)` status macros of `sys/wait.h`, on the packed status word.
pub mod status {
    /// `WIFEXITED(status)`: `((status & 0x7f) == 0)`.
    pub fn wifexited(status: i32) -> bool {
        (status & 0x7f) == 0
    }

    /// `WEXITSTATUS(status)`: `((status & 0xff00) >> 8)`.
    pub fn wexitstatus(status: i32) -> i32 {
        (status & 0xff00) >> 8
    }

    /// `WIFSIGNALED(status)`: `(((signed char) (((status) & 0x7f) + 1)) >> 1) > 0`.
    pub fn wifsignaled(status: i32) -> bool {
        (((status & 0x7f) as i8).wrapping_add(1) >> 1) > 0
    }

    /// `WTERMSIG(status)`: `((status) & 0x7f)`.
    pub fn wtermsig(status: i32) -> i32 {
        status & 0x7f
    }

    /// `WIFSTOPPED(status)`: `(((status) & 0xff) == 0x7f)`.
    pub fn wifstopped(status: i32) -> bool {
        (status & 0xff) == 0x7f
    }

    /// `WSTOPSIG(status)`: `WEXITSTATUS(status)`.
    pub fn wstopsig(status: i32) -> i32 {
        wexitstatus(status)
    }

    /// `WIFCONTINUED(status)`: `((status) == 0xffff)`.
    pub fn wifcontinued(status: i32) -> bool {
        status == 0xffff
    }
}

/// `SIGTRAP`.
pub const SIGTRAP: c_int = 5;
/// `SIGCHLD`.
pub const SIGCHLD: c_int = 17;
/// `SIGSYS`.
pub const SIGSYS: c_int = 31;
/// `SIGSTOP`.
pub const SIGSTOP: c_int = 19;

/// The `PTRACE_EVENT_*` values (`sys/ptrace.h`, Linux).
pub mod ptrace_event {
    pub const FORK: i32 = 1;
    pub const VFORK: i32 = 2;
    pub const CLONE: i32 = 3;
    pub const EXEC: i32 = 4;
    pub const VFORK_DONE: i32 = 5;
    pub const EXIT: i32 = 6;
    pub const SECCOMP: i32 = 7;
    /// proot's `PTRACE_EVENT_SECCOMP2`: the old value of `PTRACE_EVENT_SECCOMP`.
    pub const SECCOMP2: i32 = 8;
}

/// `PTRACE_O_TRACE*` options (`sys/ptrace.h`).
pub mod ptrace_option {
    pub const TRACEFORK: u64 = 0x0000_0002;
    pub const TRACEVFORK: u64 = 0x0000_0004;
    pub const TRACECLONE: u64 = 0x0000_0008;
    pub const TRACEEXEC: u64 = 0x0000_0010;
    pub const TRACEVFORK_DONE: u64 = 0x0000_0020;
    pub const TRACEEXIT: u64 = 0x0000_0040;
    pub const TRACESYSGOOD: u64 = 0x0000_0001;
}

/// `WNOHANG`.
pub const WNOHANG: u64 = 1;

/// The `WAITS_IN_*` states of the C's `PTRACER.waits_in`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum WaitsIn {
    /// No wait is pending.
    DoesntWait,
    /// The ptracer's wait went to the kernel.
    InKernel,
    /// PRoot emulates the wait.
    InProot,
}

impl WaitsIn {
    /// The C enum value (`DOESNT_WAIT` 0, `WAITS_IN_KERNEL` 1,
    /// `WAITS_IN_PROOT` 2).
    pub fn to_c(self) -> i32 {
        match self {
            WaitsIn::DoesntWait => 0,
            WaitsIn::InKernel => 1,
            WaitsIn::InProot => 2,
        }
    }

    /// From the C enum value, as `tracee->as_ptracer.waits_in` holds it.
    pub fn from_c(value: i32) -> WaitsIn {
        match value {
            1 => WaitsIn::InKernel,
            2 => WaitsIn::InProot,
            _ => WaitsIn::DoesntWait,
        }
    }
}

/// The C's `EXPECTED_WAIT_CLONE(wait_options, tracee)` macro: whether the
/// wait options accept the event of this ptracee.
///
/// The C reads `wait_options` for `__WALL` and `__WCLONE`, and the ptracee's
/// clone flags: `(__WALL == (wait_options & __WALL)) || ((wait_options &
/// __WCLONE) && (tracee->clone_flags & CLONE_THREAD) != 0) || ...
pub fn expected_wait_clone(wait_options: u64, is_thread: bool) -> bool {
    const __WALL: u64 = 0x4000_0000;
    const __WCLONE: u64 = 0x8000_0000;

    // ((((wait_options) & __WALL) != 0)
    //  || ((((wait_options) & __WCLONE) != 0) && (tracee)->clone)
    //  || ((((wait_options) & __WCLONE) == 0) && !(tracee)->clone))
    (wait_options & __WALL) != 0
        || ((wait_options & __WCLONE) != 0 && is_thread)
        || ((wait_options & __WCLONE) == 0 && !is_thread)
}

/// `PTRACE_EVENT_*` from a wait status: `(status & 0xfff00) >> 8`, as the C
/// switch reads it.
pub fn event_code(event: i32) -> i32 {
    (event & 0xfff00) >> 8
}

/// `stringify_event()`: the name the C prints for a wait status.
pub fn stringify_event(event: i32) -> &'static str {
    use status::*;

    if wifexited(event) {
        return "exited";
    }
    if wifsignaled(event) {
        return "signaled";
    }
    if wifcontinued(event) {
        return "continued";
    }
    if wifstopped(event) {
        return match event_code(event) {
            code if code == SIGTRAP => "stopped: SIGTRAP",
            code if code == SIGTRAP | 0x80 => "stopped: SIGTRAP: 0x80",
            code if code == SIGTRAP | ptrace_event::VFORK << 8 => {
                "stopped: SIGTRAP: PTRACE_EVENT_VFORK"
            }
            code if code == SIGTRAP | ptrace_event::FORK << 8 => {
                "stopped: SIGTRAP: PTRACE_EVENT_FORK"
            }
            code if code == SIGTRAP | ptrace_event::VFORK_DONE << 8 => {
                "stopped: SIGTRAP: PTRACE_EVENT_VFORK_DONE"
            }
            code if code == SIGTRAP | ptrace_event::CLONE << 8 => {
                "stopped: SIGTRAP: PTRACE_EVENT_CLONE"
            }
            code if code == SIGTRAP | ptrace_event::EXEC << 8 => {
                "stopped: SIGTRAP: PTRACE_EVENT_EXEC"
            }
            code if code == SIGTRAP | ptrace_event::EXIT << 8 => {
                "stopped: SIGTRAP: PTRACE_EVENT_EXIT"
            }
            code if code == SIGTRAP | ptrace_event::SECCOMP2 << 8 => {
                "stopped: SIGTRAP: PTRACE_EVENT_SECCOMP2"
            }
            code if code == SIGTRAP | ptrace_event::SECCOMP << 8 => {
                "stopped: SIGTRAP: PTRACE_EVENT_SECCOMP"
            }
            code if code == SIGSTOP => "stopped: SIGSTOP",
            _ => "stopped: unknown",
        };
    }
    "unknown"
}

/// What the ptracer's wait(2) arguments say: `translate_wait_enter()` reads
/// `SYSARG_1` (the pid).
#[derive(Clone, Copy, Debug)]
pub struct WaitArgs {
    /// The requested pid; -1 is any child (the C's `(pid_t) -1`).
    pub pid: i64,
    /// `SYSARG_3`: the wait options.
    pub options: u64,
}

/// The ptracer's state the ported functions update: the C's `PTRACER` fields.
#[derive(Clone, Debug, Default)]
pub struct PtracerState {
    pub waits_in: Option<WaitsIn>,
    pub nb_ptracees: usize,
    pub wait_pid: i64,
    pub wait_options: u64,
}

/// What the ported code needs from the rest of PRoot.
pub trait PtracerHooks {
    /// `get_tracee(ptracer, pid, false)` is one of the ptracer's ptracees:
    /// whether the requested pid belongs to `ptracer`.
    fn is_ptracee(&self, pid: i64) -> bool;

    /// `get_stopped_ptracee(ptracer, pid, true, options)`: the pid of such a
    /// stopped ptracee with an event not yet passed to its ptracer.
    fn stopped_ptracee(&self, pid: i64, options: u64) -> Option<i64>;

    /// `has_ptracees(ptracer, pid, options)`: whether some ptracee matches.
    fn has_ptracees(&self, pid: i64, options: u64) -> bool;

    /// `update_wait_status(ptracer, ptracee)`: -errno, 0 if the wait will be
    /// restarted, otherwise the ptracee's pid.
    fn update_wait_status(&mut self, ptracee: i64) -> i32;
}

/// Port of `translate_wait_enter()`: translate the wait syscall made by
/// `ptracer` into a "void" syscall if the expected pid is one of its
/// ptracees, in order to emulate ptrace within PRoot.
///
/// Returns -errno on error (unsupported request), otherwise 0.
pub fn translate_wait_enter(
    state: &mut PtracerState,
    hooks: &dyn PtracerHooks,
    args: WaitArgs,
) -> i32 {
    state.waits_in = Some(WaitsIn::InKernel);

    // Don't emulate the ptrace mechanism if it's not a ptracer.
    if state.nb_ptracees == 0 {
        return 0;
    }

    // Don't emulate the ptrace mechanism if the requested pid is not a
    // ptracee.
    if args.pid != -1 && !hooks.is_ptracee(args.pid) {
        return 0;
    }

    // This syscall is canceled at the enter stage in order to be handled
    // at the exit stage.
    state.waits_in = Some(WaitsIn::InProot);
    0
}

/// `-ECHILD` (`errno.h`).
pub const ECHILD: i32 = 10;

/// Port of `translate_wait_exit()`: emulate the wait* syscall made by
/// `ptracer` if it was in the context of the ptrace mechanism.
///
/// Returns -errno on error, otherwise the pid of the expected tracee.
pub fn translate_wait_exit(
    state: &mut PtracerState,
    hooks: &mut dyn PtracerHooks,
    args: WaitArgs,
) -> i32 {
    debug_assert_eq!(state.waits_in, Some(WaitsIn::InProot));
    state.waits_in = Some(WaitsIn::DoesntWait);

    // Is there such a stopped ptracee with an event not yet passed to its
    // ptracer?
    let ptracee = hooks.stopped_ptracee(args.pid, args.options);
    let Some(ptracee) = ptracee else {
        // Is there still living ptracees?
        if state.nb_ptracees == 0 {
            return -ECHILD;
        }

        // Non blocking wait(2)?
        if args.options & WNOHANG != 0 {
            // If WNOHANG was specified and one or more child(ren)
            // specified by pid exist, but have not yet changed state,
            // then 0 is returned.  On error, -1 is returned. (man 2
            // waitpid)
            return if hooks.has_ptracees(args.pid, args.options) {
                0
            } else {
                -ECHILD
            };
        }

        // Otherwise put this ptracer in the "waiting for ptracee" state,
        // it will be woken up in handle_ptracee_event() later.
        state.wait_pid = args.pid;
        state.wait_options = args.options;

        return 0;
    };

    hooks.update_wait_status(ptracee)
}

/// What a ptracee event is, as `handle_ptracee_event()` decides.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EventClassification {
    /// The ptrace mechanism starts being traced from this event on
    /// (`PTRACEE.tracing_started = true`).
    pub tracing_started: bool,
    /// The event is handled by PRoot first.
    pub handled_by_proot_first: bool,
    /// PRoot may suppress it (a seccomp SIGSYS).
    pub handled_by_proot_first_may_suppress: bool,
    /// The event is discarded (`return false`).
    pub discard: bool,
}

/// Port of the classification part of `handle_ptracee_event()`: what the
/// event is, before PRoot or the ptracer handles it.
pub fn classify_event(
    event: i32,
    ptracee_options: u64,
    ignore_syscalls: bool,
    ignore_loader_syscalls: bool,
    is_in_sysexit: bool,
) -> EventClassification {
    use status::*;

    let mut classification = EventClassification {
        tracing_started: false,
        handled_by_proot_first: false,
        handled_by_proot_first_may_suppress: false,
        discard: false,
    };

    // Not all events are expected for this ptracee.
    if wifstopped(event) {
        match event_code(event) {
            code if code == SIGTRAP | 0x80 => {
                if ignore_syscalls || ignore_loader_syscalls {
                    classification.discard = true;
                    return classification;
                }
                classification.handled_by_proot_first = is_in_sysexit;
            }
            code if code == SIGTRAP | ptrace_event::FORK << 8
                || code == SIGTRAP | ptrace_event::VFORK << 8
                || code == SIGTRAP | ptrace_event::VFORK_DONE << 8
                || code == SIGTRAP | ptrace_event::CLONE << 8
                || code == SIGTRAP | ptrace_event::EXIT << 8
                || code == SIGTRAP | ptrace_event::EXEC << 8 =>
            {
                let option = match code >> 8 {
                    c if c == ptrace_event::FORK => ptrace_option::TRACEFORK,
                    c if c == ptrace_event::VFORK => ptrace_option::TRACEVFORK,
                    c if c == ptrace_event::VFORK_DONE => ptrace_option::TRACEVFORK_DONE,
                    c if c == ptrace_event::CLONE => ptrace_option::TRACECLONE,
                    c if c == ptrace_event::EXIT => ptrace_option::TRACEEXIT,
                    _ => ptrace_option::TRACEEXEC,
                };
                if ptracee_options & option == 0 {
                    classification.discard = true;
                    return classification;
                }
                classification.tracing_started = true;
                classification.handled_by_proot_first = true;
            }
            code if code == SIGTRAP | ptrace_event::SECCOMP2 << 8
                || code == SIGTRAP | ptrace_event::SECCOMP << 8 =>
            {
                // These events are not supported [yet?] under ptrace
                // emulation.
                classification.discard = true;
                return classification;
            }
            code if code == SIGSYS => {
                classification.handled_by_proot_first = true;
                classification.handled_by_proot_first_may_suppress = true;
            }
            _ => classification.tracing_started = true,
        }
    } else if wifexited(event) || wifsignaled(event) {
        // In these cases, the ptracee isn't really alive anymore.
        classification.tracing_started = true;
    }

    classification
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct FakeHooks {
        ptracee: bool,
        stopped: Option<i64>,
        has_ptracees: bool,
        wait_status: i32,
        updated: Vec<i64>,
    }

    impl PtracerHooks for FakeHooks {
        fn is_ptracee(&self, _pid: i64) -> bool {
            self.ptracee
        }

        fn stopped_ptracee(&self, _pid: i64, _options: u64) -> Option<i64> {
            self.stopped
        }

        fn has_ptracees(&self, _pid: i64, _options: u64) -> bool {
            self.has_ptracees
        }

        fn update_wait_status(&mut self, ptracee: i64) -> i32 {
            self.updated.push(ptracee);
            self.wait_status
        }
    }

    fn args(pid: i64) -> WaitArgs {
        WaitArgs { pid, options: 0 }
    }

    #[test]
    fn not_a_ptracer_waits_in_kernel() {
        let mut state = PtracerState::default();
        let hooks = FakeHooks::default();
        assert_eq!(translate_wait_enter(&mut state, &hooks, args(-1)), 0);
        assert_eq!(state.waits_in, Some(WaitsIn::InKernel));
    }

    #[test]
    fn a_ptracee_wait_is_emulated() {
        let mut state = PtracerState {
            nb_ptracees: 1,
            ..PtracerState::default()
        };
        let hooks = FakeHooks {
            ptracee: true,
            ..FakeHooks::default()
        };
        assert_eq!(translate_wait_enter(&mut state, &hooks, args(42)), 0);
        assert_eq!(state.waits_in, Some(WaitsIn::InProot));
    }

    #[test]
    fn an_unrelated_pid_waits_in_kernel() {
        let mut state = PtracerState {
            nb_ptracees: 1,
            ..PtracerState::default()
        };
        let hooks = FakeHooks::default();
        assert_eq!(translate_wait_enter(&mut state, &hooks, args(42)), 0);
        assert_eq!(state.waits_in, Some(WaitsIn::InKernel));
    }

    #[test]
    fn wait_exit_reports_the_stopped_ptracee() {
        let mut state = PtracerState {
            waits_in: Some(WaitsIn::InProot),
            nb_ptracees: 1,
            ..PtracerState::default()
        };
        let mut hooks = FakeHooks {
            stopped: Some(42),
            wait_status: 42,
            ..FakeHooks::default()
        };
        assert_eq!(translate_wait_exit(&mut state, &mut hooks, args(-1)), 42);
        assert_eq!(hooks.updated, vec![42]);
        assert_eq!(state.waits_in, Some(WaitsIn::DoesntWait));
    }

    #[test]
    fn wait_exit_wnohang_without_event_is_zero() {
        let mut state = PtracerState {
            waits_in: Some(WaitsIn::InProot),
            nb_ptracees: 1,
            ..PtracerState::default()
        };
        let mut hooks = FakeHooks {
            has_ptracees: true,
            ..FakeHooks::default()
        };
        let args = WaitArgs {
            pid: -1,
            options: WNOHANG,
        };
        assert_eq!(translate_wait_exit(&mut state, &mut hooks, args), 0);
    }

    #[test]
    fn wait_exit_without_ptracees_is_echild() {
        let mut state = PtracerState {
            waits_in: Some(WaitsIn::InProot),
            nb_ptracees: 0,
            ..PtracerState::default()
        };
        let mut hooks = FakeHooks::default();
        assert_eq!(
            translate_wait_exit(&mut state, &mut hooks, args(-1)),
            -ECHILD
        );
    }

    #[test]
    fn wait_exit_blocks_for_the_next_event() {
        let mut state = PtracerState {
            waits_in: Some(WaitsIn::InProot),
            nb_ptracees: 1,
            ..PtracerState::default()
        };
        let mut hooks = FakeHooks::default();
        assert_eq!(translate_wait_exit(&mut state, &mut hooks, args(7)), 0);
        assert_eq!(state.wait_pid, 7);
    }

    #[test]
    fn event_names() {
        assert_eq!(stringify_event(0), "exited");
        assert_eq!(stringify_event(9), "signaled");
        assert_eq!(stringify_event(0xffff), "continued");
        assert_eq!(
            stringify_event((SIGTRAP | 0x80) << 8 | 0x7f),
            "stopped: SIGTRAP: 0x80"
        );
        assert_eq!(stringify_event(SIGTRAP << 8 | 0x7f), "stopped: SIGTRAP");
        assert_eq!(stringify_event(SIGSTOP << 8 | 0x7f), "stopped: SIGSTOP");
        assert_eq!(stringify_event(3 << 8 | 0x7f), "stopped: unknown");
    }

    #[test]
    fn syscall_stop_is_classified() {
        let event = (SIGTRAP | 0x80) << 8 | 0x7f;
        let classification = classify_event(event, 0, false, false, true);
        assert!(classification.handled_by_proot_first);
        assert!(!classification.discard);

        let classification = classify_event(event, 0, true, false, true);
        assert!(classification.discard);
    }

    #[test]
    fn fork_event_needs_its_option() {
        let event = ((SIGTRAP | ptrace_event::FORK << 8) << 8) | 0x7f;
        let classification = classify_event(event, 0, false, false, false);
        assert!(classification.discard);

        let classification = classify_event(event, ptrace_option::TRACEFORK, false, false, false);
        assert!(classification.tracing_started);
        assert!(classification.handled_by_proot_first);
    }

    #[test]
    fn sigsys_may_be_suppressed() {
        let event = (SIGSYS << 8) | 0x7f;
        let classification = classify_event(event, 0, false, false, false);
        assert!(classification.handled_by_proot_first);
        assert!(classification.handled_by_proot_first_may_suppress);
    }

    #[test]
    fn exit_event_keeps_running() {
        let classification = classify_event(0, 0, false, false, false);
        assert!(classification.tracing_started);
    }

    #[test]
    fn wait_clone_expectations() {
        assert!(expected_wait_clone(0x4000_0000, true));
        assert!(expected_wait_clone(0x8000_0000, true));
        // __WCLONE asks for clone children only: a non-clone one is not
        // expected (the third clause of the C macro requires __WCLONE == 0).
        assert!(!expected_wait_clone(0x8000_0000, false));
        assert!(expected_wait_clone(0, false));
        assert!(!expected_wait_clone(0, true));
    }
}
