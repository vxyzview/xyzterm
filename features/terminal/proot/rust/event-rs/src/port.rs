//! The Rust port of `tracee/event.c`: safe Rust; `lib.rs` exports each function under its C name.
//!
//! Replace each `unimplemented!` with the port of the C function. C has no error channel:
//! return what the C code returns, and never panic (a panic aborts at the C boundary).

#![forbid(unsafe_code)]

use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};

// File-scope state of tracee/event.c. The C code keeps one copy per process;
// a whole-app port owns one copy per app, so these are process-wide atomics.
static SECCOMP_AFTER_PTRACE_ENTER: AtomicBool = AtomicBool::new(false);
static SECCOMP_PTRACE_EVENT_SUPPORTED: AtomicBool = AtomicBool::new(false);
static SECCOMP_DETECTED: AtomicBool = AtomicBool::new(false);
static DELIVER_SIGTRAP: AtomicBool = AtomicBool::new(false);
static SECCOMP_AFTER_PTRACE_ENTER_CHECKED: AtomicBool = AtomicBool::new(false);
static LAST_EXIT_STATUS: AtomicI32 = AtomicI32::new(-1);

/// What [`event_loop_with`] needs from the rest of PRoot: the tracee list, the
/// ptrace calls and the shadow pipes.
pub trait EventLoopHooks {
    /// `free_terminated_tracees()`.
    fn free_terminated_tracees(&mut self);
    /// `shadow_pipes_reap()`.
    fn shadow_pipes_reap(&mut self);
    /// `shadow_pipes_held()`.
    fn shadow_pipes_held(&self) -> bool;
    /// `shadow_pipes_set_timer(value)`.
    fn shadow_pipes_set_timer(&mut self, value: bool);
    /// `waitpid(-1, &status, __WALL)`:
    /// `Ok((pid, status))`, `Err(EINTR)` or `Err(ECHILD)` (positive errno;
    /// the other errors are noted and fatal).  The timer is disarmed right
    /// after.
    fn wait_any_tracee(&mut self) -> Result<(i32, i32), i32>;
    /// `get_tracee(NULL, pid, true)`: the pid of the tracee, always there.
    fn get_or_create_tracee(&mut self, pid: i32) -> i32;
    /// `get_execve_tracee(leader)`: the pid to use from now on.
    fn get_execve_tracee(&mut self, leader_pid: i32) -> i32;
    /// `tracee->running = false`.
    fn set_running(&mut self, pid: i32, running: bool);
    /// `restore_child_regs_after_seccomp(tracee)`.
    fn restore_child_regs_after_seccomp(&mut self, pid: i32);
    /// `notify_extensions(tracee, NEW_STATUS, tracee_status, 0)`: whether it
    /// returned 0.
    fn notify_extensions_new_status(&mut self, pid: i32, tracee_status: i32) -> bool;
    /// `tracee->as_ptracee.ptracer != NULL`.
    fn has_ptracer(&self, pid: i32) -> bool;
    /// `handle_ptracee_event(tracee, tracee_status)`: whether to keep it
    /// stopped.
    fn handle_ptracee_event(&mut self, pid: i32, tracee_status: i32) -> bool;
    /// `handle_tracee_event(tracee, tracee_status)`: the signal to restart
    /// with.
    fn handle_tracee_event(&mut self, pid: i32, tracee_status: i32) -> i32;
    /// `restart_tracee(tracee, signal)`.
    fn restart_tracee(&mut self, pid: i32, signal: i32);
    /// `note(NULL, ERROR, SYSTEM, "waitpid()")`.
    fn note_waitpid_error(&mut self);
    /// The tracee @pid has executed its new program (the PTRACE_EVENT_EXEC
    /// stop), after `get_execve_tracee()`: the app commits the new state.
    fn execve_done(&mut self, _pid: i32) {}
}

/// `EINTR`, as the positive errno the C compares.
pub const EINTR: i32 = 4;
/// `EXIT_FAILURE`.
pub const EXIT_FAILURE: i32 = 1;
/// `SIGTRAP | PTRACE_EVENT_EXEC << 8`, the value `waitpid` reports for an
/// execve(2) (with a `0x7f` stop status).
pub const EXEC_EVENT: i32 = signal::SIGTRAP | ptrace::EVENT_EXEC << 8;

/// Port of `int event_loop()` (`tracee/event.c:305`): the main loop.
///
/// The signal handlers (atexit, the sigaction table, SIGALRM) are the
/// caller's: they belong to the process setup, see the C body.  The loop
/// itself is:
///
/// - free the terminated tracees, reap the shadow pipes and arm their timer;
/// - wait for the next tracee stop (disarming the timer);
/// - EINTR: go on; ECHILD: return [`last_exit_status`]; any other error is
///   noted and returns [`EXIT_FAILURE`];
/// - get the tracee, follow an execve(2) of one of its threads, mark it not
///   running, restore the registers of a new child;
/// - let the extensions see the new status, then the ptracer (which may keep
///   it stopped), then PRoot: handle the event and restart the tracee.
///
/// Returns the exit status of the last tracee.
pub fn event_loop_with(hooks: &mut dyn EventLoopHooks) -> i32 {
    // The C runs one event loop per process, so what it keeps in function
    // statics lasts as long as its loop.  This app can run a loop per
    // launch (its tests do), so the per-launch ones start fresh here: the
    // first bare SIGTRAP of the new tracee must install its ptrace options
    // again, and its exit status must not be the previous launch's.
    reset_per_launch_state();

    loop {
        // This is the only safe place to free tracees.
        hooks.free_terminated_tracees();

        // Release shadow pipe read ends that are of no use anymore.
        hooks.shadow_pipes_reap();

        // The timer is disarmed as soon as waitpid() returns, so SIGALRM
        // cannot interfere with the ptrace helpers that wait themselves.
        let held = hooks.shadow_pipes_held();
        hooks.shadow_pipes_set_timer(held);

        let waited = hooks.wait_any_tracee();
        hooks.shadow_pipes_set_timer(false);

        let (pid, tracee_status) = match waited {
            Ok(stopped) => stopped,
            Err(EINTR) => continue,
            Err(ECHILD) => break,
            Err(_) => {
                hooks.note_waitpid_error();
                return EXIT_FAILURE;
            }
        };

        // Get information about this tracee.
        let mut tracee = hooks.get_or_create_tracee(pid);

        // The execve(2) of a thread other than the leader of its process is
        // reported with the PID of the leader.
        if wifstopped(tracee_status) && (tracee_status & 0xfff00) >> 8 == EXEC_EVENT {
            tracee = hooks.get_execve_tracee(tracee);
            hooks.execve_done(tracee);
        }

        hooks.set_running(tracee, false);

        // Fix up the registers of a new child at its first stop, before
        // anything looks at them, its ptracer included.
        if wifstopped(tracee_status) {
            hooks.restore_child_regs_after_seccomp(tracee);
        }

        if !hooks.notify_extensions_new_status(tracee, tracee_status) {
            continue;
        }

        if hooks.has_ptracer(tracee) && hooks.handle_ptracee_event(tracee, tracee_status) {
            continue;
        }

        let signal = hooks.handle_tracee_event(tracee, tracee_status);
        hooks.restart_tracee(tracee, signal);
    }

    last_exit_status()
}

/// Records that `PROOT_ASSUME_NEW_SECCOMP` was set, as `handle_tracee_event()`
/// does once (`tracee/event.c:472`).
pub fn set_seccomp_after_ptrace_enter(assume_new_seccomp: bool) {
    SECCOMP_AFTER_PTRACE_ENTER.store(assume_new_seccomp, Ordering::Relaxed);
}

/// Port of `bool seccomp_event_happens_after_enter_sigtrap()` (`tracee/event.c:914`).
pub fn seccomp_event_happens_after_enter_sigtrap() -> bool {
    !SECCOMP_AFTER_PTRACE_ENTER.load(Ordering::Relaxed)
}

thread_local! {
    /// The hooks of the C ABI [`event_loop`]: the whole-app runtime installs
    /// them before entering the loop (the C reaches the same things through
    /// globals).  The event loop is single-threaded, like the C's.
    static EVENT_LOOP_HOOKS: std::cell::RefCell<Option<Box<dyn EventLoopHooks>>> =
        const { std::cell::RefCell::new(None) };
}

/// Installs the hooks the C ABI [`event_loop`] drives, returning the ones it
/// replaced.
pub fn set_event_loop_hooks(
    hooks: Option<Box<dyn EventLoopHooks>>,
) -> Option<Box<dyn EventLoopHooks>> {
    EVENT_LOOP_HOOKS.with(|cell| std::mem::replace(&mut *cell.borrow_mut(), hooks))
}

/// The hooks of a process with no tracee: wait(2) answers ECHILD and the
/// loop returns the initial exit status, as the C does when it has nothing
/// to trace.  Nothing else is ever reached.
struct NoTracees;

impl EventLoopHooks for NoTracees {
    fn free_terminated_tracees(&mut self) {}
    fn shadow_pipes_reap(&mut self) {}
    fn shadow_pipes_held(&self) -> bool {
        false
    }
    fn shadow_pipes_set_timer(&mut self, _value: bool) {}
    fn wait_any_tracee(&mut self) -> Result<(i32, i32), i32> {
        Err(ECHILD)
    }
    fn get_or_create_tracee(&mut self, pid: i32) -> i32 {
        pid
    }
    fn get_execve_tracee(&mut self, leader_pid: i32) -> i32 {
        leader_pid
    }
    fn set_running(&mut self, _pid: i32, _running: bool) {}
    fn restore_child_regs_after_seccomp(&mut self, _pid: i32) {}
    fn notify_extensions_new_status(&mut self, _pid: i32, _tracee_status: i32) -> bool {
        true
    }
    fn has_ptracer(&self, _pid: i32) -> bool {
        false
    }
    fn handle_ptracee_event(&mut self, _pid: i32, _tracee_status: i32) -> bool {
        false
    }
    fn handle_tracee_event(&mut self, _pid: i32, _tracee_status: i32) -> i32 {
        0
    }
    fn restart_tracee(&mut self, _pid: i32, _signal: i32) {}
    fn note_waitpid_error(&mut self) {}
}

/// Port of `int event_loop()` (`tracee/event.c:305`), the C ABI entry: the
/// loop over the hooks installed with [`set_event_loop_hooks`], or over no
/// tracee at all when there is none.
pub fn event_loop() -> i32 {
    EVENT_LOOP_HOOKS.with(|cell| match cell.borrow_mut().as_mut() {
        Some(hooks) => event_loop_with(hooks.as_mut()),
        None => event_loop_with(&mut NoTracees),
    })
}

/// Port of `kernel_supports_ptrace_event_seccomp()` (`tracee/event.c:74`):
/// whether the kernel is new enough for `PTRACE_EVENT_SECCOMP` stops
/// (Linux >= 3.5), from a `uname()` release such as "3.1.10-android".
///
/// Old Android kernels backported `SECCOMP_MODE_FILTER` but silently accept
/// the `PTRACE_O_TRACESECCOMP` option without implementing the event, so the
/// version is checked too.  An unparsable release is assumed supported.
pub fn kernel_supports_ptrace_event_seccomp(release: &str) -> bool {
    let mut numbers = release
        .split(|c: char| !c.is_ascii_digit())
        .filter(|part| !part.is_empty())
        .map(|part| part.parse::<u32>().unwrap_or(0));
    let major = numbers.next().unwrap_or(0);
    let minor = numbers.next().unwrap_or(0);
    major > 3 || (major == 3 && minor >= 5)
}

/// Records whether the kernel supports `PTRACE_O_TRACESECCOMP`, as
/// `handle_tracee_event()` finds it (`tracee/event.c:577`, `:584`).
pub fn set_seccomp_ptrace_event_supported(supported: bool) {
    SECCOMP_PTRACE_EVENT_SUPPORTED.store(supported, Ordering::Relaxed);
}

/// Port of `bool seccomp_ptrace_event_is_supported()` (`tracee/event.c:927`).
pub fn seccomp_ptrace_event_is_supported() -> bool {
    SECCOMP_PTRACE_EVENT_SUPPORTED.load(Ordering::Relaxed)
}

/// `WIFEXITED(status)`.
pub fn wifexited(status: i32) -> bool {
    (status & 0x7f) == 0
}

/// `WEXITSTATUS(status)`.
pub fn wexitstatus(status: i32) -> i32 {
    (status & 0xff00) >> 8
}

/// `WIFSIGNALED(status)`.
pub fn wifsignaled(status: i32) -> bool {
    let term = status & 0x7f;
    term != 0 && term != 0x7f
}

/// `WTERMSIG(status)`.
pub fn wtermsig(status: i32) -> i32 {
    status & 0x7f
}

/// `WIFSTOPPED(status)`.
pub fn wifstopped(status: i32) -> bool {
    (status & 0xff) == 0x7f
}

/// `WIFCONTINUED(status)`.
pub fn wifcontinued(status: i32) -> bool {
    status == 0xffff
}

/// The `PTRACE_*` requests and options event.c uses (`linux/ptrace.h`).
pub mod ptrace {
    pub const PTRACE_CONT: i32 = 7;
    pub const PTRACE_SYSCALL: i32 = 24;
    pub const PTRACE_SETOPTIONS: u64 = 0x4200;
    pub const PTRACE_GETSIGINFO: u64 = 0x4202;

    pub const O_TRACESYSGOOD: u64 = 0x1;
    pub const O_TRACEFORK: u64 = 0x2;
    pub const O_TRACEVFORK: u64 = 0x4;
    pub const O_TRACECLONE: u64 = 0x8;
    pub const O_TRACEEXEC: u64 = 0x10;
    pub const O_TRACEVFORKDONE: u64 = 0x20;
    pub const O_TRACEEXIT: u64 = 0x40;
    pub const O_TRACESECCOMP: u64 = 0x80;

    pub const EVENT_FORK: i32 = 1;
    pub const EVENT_VFORK: i32 = 2;
    pub const EVENT_CLONE: i32 = 3;
    pub const EVENT_EXEC: i32 = 4;
    pub const EVENT_VFORK_DONE: i32 = 5;
    pub const EVENT_EXIT: i32 = 6;
    pub const EVENT_SECCOMP: i32 = 7;
    pub const EVENT_SECCOMP2: i32 = 8;
}

/// The signal numbers event.c switches on.
pub mod signal {
    pub const SIGTRAP: i32 = 5;
    pub const SIGSTOP: i32 = 19;
    pub const SIGSYS: i32 = 31;
}
/// The default ptrace options event.c sets.
pub const DEFAULT_PTRACE_OPTIONS: u64 = ptrace::O_TRACESYSGOOD
    | ptrace::O_TRACEFORK
    | ptrace::O_TRACEVFORK
    | ptrace::O_TRACEVFORKDONE
    | ptrace::O_TRACEEXEC
    | ptrace::O_TRACECLONE
    | ptrace::O_TRACEEXIT;

/// The C's `deliver_sigtrap`: true once a bare SIGTRAP was seen, so the
/// next ones are delivered as-is (they carry tracing information).
pub fn take_deliver_sigtrap() -> bool {
    DELIVER_SIGTRAP.load(Ordering::Relaxed)
}

/// `deliver_sigtrap = true`.
pub fn set_deliver_sigtrap() {
    DELIVER_SIGTRAP.store(true, Ordering::Relaxed);
}

/// The C `seccomp` state of a tracee.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum SeccompState {
    /// Not enabled.
    #[default]
    Disabled,
    /// Enabled: seccomp events accelerate the trace.
    Enabled,
    /// Disabled by the current syscall, still in the common flow.
    Disabling,
}

/// The `struct Tracee` fields `handle_tracee_event()` touches, as plain data.
#[derive(Clone, Debug)]
pub struct EventTracee {
    /// `vpid`.
    pub vpid: u64,
    /// `status`: 0 in sysenter, otherwise in sysexit.
    pub status: u64,
    /// `seccomp`.
    pub seccomp: SeccompState,
    /// `restart_how`.
    pub restart_how: i32,
    /// `last_restart_how`.
    pub last_restart_how: i32,
    /// `sysexit_pending`.
    pub sysexit_pending: bool,
    /// `chain.syscalls` is not NULL.
    pub chained_syscalls: bool,
    /// `chain.suppressed_signal`.
    pub suppressed_signal: i32,
    /// `restore_original_regs`.
    pub restore_original_regs: bool,
    /// `restore_original_regs_after_seccomp_event`.
    pub restore_original_regs_after_seccomp_event: bool,
    /// `seccomp_already_handled_enter`.
    pub seccomp_already_handled_enter: bool,
    /// `skip_next_seccomp_signal`.
    pub skip_next_seccomp_signal: bool,
    /// `restore_sysarg1_after_sigsys`.
    pub restore_sysarg1_after_sigsys: bool,
    /// `voided_syscall_cancelled`.
    pub voided_syscall_cancelled: bool,
    /// `pending_child`.
    pub pending_child: bool,
    /// `sigstop`: 0 none, 1 pending, 2 ignored, 3 allowed.
    pub sigstop: i32,
    /// `exe` is NULL.
    pub exe_is_null: bool,
    /// `regs_fetched_at_stop`.
    pub regs_fetched_at_stop: bool,
    /// `running`.
    pub running: bool,
    /// `as_ptracer.wait_pid`: 0 when this tracee is not waiting for a
    /// ptracee.
    pub wait_pid: i32,
}

impl EventTracee {
    /// A fresh tracee, as `new_tracee()` leaves it.
    pub fn new(vpid: u64) -> Self {
        Self {
            vpid,
            status: 0,
            seccomp: SeccompState::Disabled,
            restart_how: 0,
            last_restart_how: 0,
            sysexit_pending: false,
            chained_syscalls: false,
            suppressed_signal: 0,
            restore_original_regs: false,
            restore_original_regs_after_seccomp_event: false,
            seccomp_already_handled_enter: false,
            skip_next_seccomp_signal: false,
            restore_sysarg1_after_sigsys: false,
            voided_syscall_cancelled: false,
            pending_child: false,
            sigstop: sigstop::IGNORED,
            exe_is_null: false,
            regs_fetched_at_stop: false,
            running: false,
            wait_pid: 0,
        }
    }

    /// `IS_IN_SYSENTER(tracee)` (`tracee/tracee.h`).
    pub fn is_in_sysenter(&self) -> bool {
        self.status == 0
    }
}

/// The `SIGSTOP` states of `tracee->sigstop`, in the C enum's order and
/// with its values (`tracee/tracee.h`).
pub mod sigstop {
    pub const IGNORED: i32 = 0;
    pub const ALLOWED: i32 = 1;
    pub const PENDING: i32 = 2;
}

/// What `handle_tracee_event()` needs from the rest of the C code.
pub trait EventContext {
    /// `get_sysnum(tracee, CURRENT)`.
    fn current_sysnum(&self) -> i32;
    /// `PR_void`.
    fn pr_void(&self) -> i32;
    /// `SYSCALL_AVOIDER`.
    fn syscall_avoider(&self) -> i32;
    /// `filtered_sysnum_flags(sysnum)`.
    fn filtered_sysnum_flags(&self, sysnum: i32) -> u64;
    /// `FILTER_SYSEXIT`.
    fn filter_sysexit(&self) -> u64;
    /// `fetch_regs(tracee)`: -errno on error.
    fn fetch_regs(&mut self) -> i32;
    /// `translate_syscall(tracee)`; the tracee is passed because the syscall
    /// stages read and write its state (status, restart_how, ...).
    fn translate_syscall(&mut self, tracee: &mut EventTracee);
    /// `resolve_pending_child(tracee)`.
    fn resolve_pending_child(&mut self);
    /// `new_child(tracee, clone_flags)`.
    fn new_child(&mut self, clone_flags: u64);
    /// `adopt_held_children()`.
    fn adopt_held_children(&mut self);
    /// `check_architecture(tracee)`.
    fn check_architecture(&mut self);
    /// `terminate_tracee(tracee)`.
    fn terminate_tracee(&mut self);
    /// `were_all_tracees_killed()`.
    fn were_all_tracees_killed(&self) -> bool;
    /// `handle_ptracee_event(tracee, tracee_status)`: true to keep stopped.
    fn handle_ptracee_event(&mut self, tracee_status: i32) -> bool;
    /// `notify_extensions(tracee, NEW_STATUS, tracee_status, 0)`: true when
    /// it returned 0.
    fn notify_extensions_new_status(&mut self, tracee_status: i32) -> bool;
    /// `ptrace(PTRACE_SETOPTIONS, pid, NULL, options)`: 0 or -errno.
    fn ptrace_setoptions(&mut self, options: u64) -> i32;
    /// `kernel_supports_ptrace_event_seccomp()`.
    fn kernel_supports_ptrace_event_seccomp(&self) -> bool;
    /// `ptrace(PTRACE_GETSIGINFO, pid, NULL, &siginfo)`: 0 or -errno.
    fn ptrace_getsiginfo(&mut self) -> i32;
    /// `siginfo.si_code`.
    fn siginfo_si_code(&self) -> i32;
    /// `siginfo.si_syscall`.
    fn siginfo_si_syscall(&self) -> i32;
    /// `handle_seccomp_event(tracee)`: the signal to deliver.
    fn handle_seccomp_event(&mut self, tracee: &mut EventTracee) -> i32;
    /// `tracee->chain.syscalls != NULL`: whether a chained syscall is
    /// pending. The live loop answers from the chain the runtime keeps (the
    /// C field); the event tracee's own flag is the default for the
    /// recorded tests.
    fn has_chained_syscalls(&mut self, tracee: &EventTracee) -> bool {
        tracee.chained_syscalls
    }
    /// `SYS_SECCOMP`.
    fn sys_seccomp(&self) -> i32;
    /// Note a message (the C's `note`), for the recorded tests.
    fn note(&mut self, message: &str);
    /// `VERBOSE(tracee, level, message)`: the C prints an INFO note only when
    /// `tracee->verbose >= level`.
    fn note_verbose(&mut self, level: i32, message: &str);
    /// A short "(last syscall: ...)" suffix for the death report of the
    /// tracee being handled, empty when nothing is known.
    fn describe_last_syscall(&mut self) -> String {
        String::new()
    }
    /// The tracee is at its `PTRACE_EVENT_EXIT` stop: it still exists, so its
    /// registers and exit status can be read and reported.
    fn report_tracee_exit(&mut self, _tracee: &mut EventTracee) {}
}

/// `seccomp_after_ptrace_enter = getenv("PROOT_ASSUME_NEW_SECCOMP") != NULL`,
/// once.
pub fn init_seccomp_after_ptrace_enter(assume_new_seccomp: bool) {
    if !SECCOMP_AFTER_PTRACE_ENTER_CHECKED.swap(true, Ordering::Relaxed) {
        SECCOMP_AFTER_PTRACE_ENTER.store(assume_new_seccomp, Ordering::Relaxed);
    }
}

/// Port of `handle_tracee_event()`: handle the current event
/// (`tracee_status`) of `tracee` and return the signal to restart it with.
///
/// The seccomp detection flags are file statics in the C, shared by every
/// tracee: they are the module's process-wide atomics here.
pub fn handle_tracee_event(
    tracee: &mut EventTracee,
    tracee_status: i32,
    context: &mut dyn EventContext,
) -> i32 {
    let sysexit_necessary = tracee.sysexit_pending
        || context.has_chained_syscalls(tracee)
        || tracee.restore_original_regs_after_seccomp_event;
    if tracee.restart_how == 0 {
        if tracee.seccomp == SeccompState::Enabled && !sysexit_necessary {
            tracee.restart_how = ptrace::PTRACE_CONT;
        } else {
            tracee.restart_how = ptrace::PTRACE_SYSCALL;
        }
    }

    let mut signal = 0;

    if wifexited(tracee_status) {
        let last_exit_status = wexitstatus(tracee_status);
        LAST_EXIT_STATUS.store(last_exit_status, Ordering::Relaxed);
        context.terminate_tracee();
    } else if wifsignaled(tracee_status) {
        context.check_architecture();
        if tracee.vpid == 1 && !context.were_all_tracees_killed() {
            LAST_EXIT_STATUS.store(128 + wtermsig(tracee_status), Ordering::Relaxed);
        }
        // The exit code is 128+signal: name the signal on stderr (the app
        // captures it), so it is told apart from PRoot itself crashing,
        // which the app's crash handler reports instead. The last syscall
        // the runtime handled for it narrows down where it died.
        if tracee.vpid == 1 {
            let last = context.describe_last_syscall();
            context.note_verbose(
                0,
                &format!(
                    "vpid {}: terminated by signal {}{}",
                    tracee.vpid,
                    wtermsig(tracee_status),
                    last
                ),
            );
        }
        context.terminate_tracee();
    } else if wifstopped(tracee_status) {
        signal = (tracee_status & 0xfff00) >> 8;

        match signal {
            // SIGTRAP (falling through into SIGTRAP | 0x80).
            s if s == signal::SIGTRAP => {
                // Only the first bare SIGTRAP is the tracing loop's: the
                // others carry TRACE*FORK/CLONE/EXEC information and are
                // delivered as-is (the C breaks out of the switch).
                if !take_deliver_sigtrap() {
                    set_deliver_sigtrap();
                    // Try to enable seccomp mode 2...
                    let status =
                        context.ptrace_setoptions(DEFAULT_PTRACE_OPTIONS | ptrace::O_TRACESECCOMP);
                    if status < 0 {
                        // ... otherwise use default options only.
                        let status = context.ptrace_setoptions(DEFAULT_PTRACE_OPTIONS);
                        if status < 0 {
                            context.note("ptrace(PTRACE_SETOPTIONS)");
                        }
                        SECCOMP_PTRACE_EVENT_SUPPORTED.store(false, Ordering::Relaxed);
                    } else {
                        // Old Android kernels accept unknown option bits
                        // without implementing them: cross-check the
                        // version, PTRACE_EVENT_SECCOMP is Linux >= 3.5.
                        let supported = context.kernel_supports_ptrace_event_seccomp();
                        SECCOMP_PTRACE_EVENT_SUPPORTED.store(supported, Ordering::Relaxed);
                    }
                    signal = 0;
                    // This tracee got signaled then freed during the sysenter
                    // stage but the kernel reports the sysexit stage: discard
                    // this spurious event.
                    if tracee.exe_is_null {
                        tracee.restart_how = ptrace::PTRACE_CONT;
                        return 0;
                    }
                    match tracee.seccomp {
                        SeccompState::Enabled => {
                            if tracee.is_in_sysenter() {
                                // Ensure the sysexit stage will be hit.
                                tracee.restart_how = ptrace::PTRACE_SYSCALL;
                                tracee.sysexit_pending = true;
                            } else {
                                // The next sysenter is notified by seccomp.
                                tracee.restart_how = ptrace::PTRACE_CONT;
                                tracee.sysexit_pending = false;
                            }
                            handle_syscall_stop(tracee, context, &mut signal);
                        }
                        SeccompState::Disabled => {
                            handle_syscall_stop(tracee, context, &mut signal);
                        }
                        SeccompState::Disabling => {
                            // Seccomp was disabled by the previous syscall, but
                            // its sysenter stage was already handled.
                            tracee.seccomp = SeccompState::Disabled;
                            if tracee.is_in_sysenter() {
                                tracee.status = 1;
                            }
                        }
                    }
                }
            }
            // SIGTRAP | 0x80: a syscall stop.
            s if s == signal::SIGTRAP + 0x80 => {
                signal = 0;
                if tracee.exe_is_null {
                    tracee.restart_how = ptrace::PTRACE_CONT;
                    return 0;
                }
                match tracee.seccomp {
                    SeccompState::Enabled => {
                        if tracee.is_in_sysenter() {
                            tracee.restart_how = ptrace::PTRACE_SYSCALL;
                            tracee.sysexit_pending = true;
                        } else {
                            tracee.restart_how = ptrace::PTRACE_CONT;
                            tracee.sysexit_pending = false;
                        }
                        handle_syscall_stop(tracee, context, &mut signal);
                    }
                    SeccompState::Disabled => {
                        handle_syscall_stop(tracee, context, &mut signal);
                    }
                    SeccompState::Disabling => {
                        tracee.seccomp = SeccompState::Disabled;
                        if tracee.is_in_sysenter() {
                            tracee.status = 1;
                        }
                    }
                }
            }
            // PTRACE_EVENT_SECCOMP (the second number is a kernel quirk).
            s if s == signal::SIGTRAP + (ptrace::EVENT_SECCOMP2 << 8)
                || s == signal::SIGTRAP + (ptrace::EVENT_SECCOMP << 8) =>
            {
                signal = 0;

                if !SECCOMP_DETECTED.swap(true, Ordering::Relaxed) {
                    tracee.seccomp = SeccompState::Enabled;
                    let after_ptrace_enter = !tracee.is_in_sysenter();
                    SECCOMP_AFTER_PTRACE_ENTER.store(after_ptrace_enter, Ordering::Relaxed);
                    context.note_verbose(
                        1,
                        if after_ptrace_enter {
                            "ptrace acceleration (seccomp mode 2, new syscall order) enabled"
                        } else {
                            "ptrace acceleration (seccomp mode 2, old syscall order) enabled"
                        },
                    );
                }

                tracee.skip_next_seccomp_signal = false;

                // If the kernel triggered the seccomp event after we handled
                // the syscall enter, skip it.
                if !seccomp_event_happens_after_enter_sigtrap() && !tracee.is_in_sysenter() {
                    tracee.restart_how = tracee.last_restart_how;
                    context.note_verbose(
                        6,
                        "skipping PTRACE_EVENT_SECCOMP for already handled sysenter",
                    );
                    return signal;
                }

                // Use the common ptrace flow if seccomp was explicitly
                // disabled for this tracee.
                if tracee.seccomp != SeccompState::Enabled {
                    return signal;
                }

                let status = context.fetch_regs();
                if status < 0 {
                    return signal;
                }
                tracee.regs_fetched_at_stop = true;

                // PRoot knows the filter's flags already.
                let flags = context.filtered_sysnum_flags(context.current_sysnum());

                if (flags & context.filter_sysexit()) != 0 || sysexit_necessary {
                    if !seccomp_event_happens_after_enter_sigtrap() {
                        tracee.restart_how = ptrace::PTRACE_SYSCALL;
                        context.translate_syscall(tracee);
                    }
                    tracee.restart_how = ptrace::PTRACE_SYSCALL;
                    return signal;
                }

                // Handle the sysenter stage right now.
                tracee.restart_how = ptrace::PTRACE_CONT;
                context.translate_syscall(tracee);

                if tracee.sysexit_pending {
                    tracee.restart_how = ptrace::PTRACE_SYSCALL;
                }
                if tracee.seccomp == SeccompState::Disabling {
                    tracee.restart_how = ptrace::PTRACE_SYSCALL;
                }

                // On kernels evaluating seccomp before the ptrace sysenter
                // stop, that stop is still to come for this syscall: ignore
                // it since its work was done here, unless the enter stage
                // voided the syscall (then the kernel skips it and the next
                // stop is the sysexit one).
                if seccomp_event_happens_after_enter_sigtrap()
                    && tracee.restart_how == ptrace::PTRACE_SYSCALL
                    && !tracee.voided_syscall_cancelled
                {
                    tracee.seccomp_already_handled_enter = true;
                }
            }
            s if s == signal::SIGTRAP + (ptrace::EVENT_VFORK << 8) => {
                signal = 0;
                context.new_child(0x4000 /* CLONE_VFORK */);
            }
            s if s == signal::SIGTRAP + (ptrace::EVENT_FORK << 8)
                || s == signal::SIGTRAP + (ptrace::EVENT_CLONE << 8) =>
            {
                signal = 0;
                context.new_child(0);
            }
            s if s == signal::SIGTRAP + (ptrace::EVENT_VFORK_DONE << 8)
                || s == signal::SIGTRAP + (ptrace::EVENT_EXEC << 8) =>
            {
                signal = 0;
                if tracee.last_restart_how != 0 {
                    tracee.restart_how = tracee.last_restart_how;
                }
            }
            s if s == signal::SIGTRAP + (ptrace::EVENT_EXIT << 8) => {
                signal = 0;
                if tracee.last_restart_how != 0 {
                    tracee.restart_how = tracee.last_restart_how;
                }
                // The tracee still exists here: its registers and the reason
                // it exits can still be read (a phone has no other record).
                context.report_tracee_exit(tracee);
            }
            s if s == signal::SIGSTOP => {
                // Stop this tracee until the fork/clone notification.
                if tracee.exe_is_null {
                    tracee.sigstop = sigstop::PENDING;
                    signal = -1;
                    context.adopt_held_children();
                }
                // The first SIGSTOP only notifies the tracer.
                if tracee.sigstop == sigstop::IGNORED {
                    tracee.sigstop = sigstop::ALLOWED;
                    signal = 0;
                }
            }
            s if s == signal::SIGSYS => {
                let _ = context.ptrace_getsiginfo();
                if context.siginfo_si_code() == context.sys_seccomp() {
                    // A filter raising SIGSYS cancels the syscall: the
                    // sysenter stop following a seccomp event is never
                    // reported.
                    tracee.seccomp_already_handled_enter = false;

                    if !tracee.is_in_sysenter() {
                        context.note_verbose(1, "Handling syscall exit from SIGSYS");
                        context.translate_syscall(tracee);
                        // The synthesized sysexit handlers may poke
                        // SYSARG_RESULT, which is SYSARG_1 on ARM: restore
                        // it from the entry snapshot.
                        tracee.restore_sysarg1_after_sigsys = true;
                    }

                    if tracee.skip_next_seccomp_signal
                        || context.siginfo_si_syscall() == context.syscall_avoider()
                    {
                        context.note_verbose(4, "suppressed SIGSYS after void syscall");
                        tracee.skip_next_seccomp_signal = false;
                        tracee.restore_sysarg1_after_sigsys = false;
                        signal = 0;
                    } else {
                        signal = context.handle_seccomp_event(tracee);
                    }
                } else {
                    context.note_verbose(1, "non-seccomp SIGSYS");
                }
            }
            _ => {
                // Deliver as-is, unless chaining syscalls.
                if context.has_chained_syscalls(tracee)
                    || tracee.restore_original_regs_after_seccomp_event
                {
                    tracee.suppressed_signal = signal;
                    signal = 0;
                }
            }
        }
    }

    signal
}

/// What [`check_architecture`] needs from the tracee and its namespace.
pub trait ArchitectureTracee {
    /// `tracee->exe`, `None` when NULL.
    fn exe(&self) -> Option<Vec<u8>>;
    /// `translate_path(tracee, path, AT_FDCWD, tracee->exe, false)`.
    fn translate_exe(&mut self, exe: &[u8]) -> Result<Vec<u8>, i32>;
    /// `tracee->tool_name`.
    fn tool_name(&self) -> String;
    /// `note(tracee, ERROR, USER, message)`.
    fn note(&mut self, message: &str);
}

/// Port of `check_architecture()`: warn when a 64-bit program is run by a
/// 32-bit-only PRoot.
///
/// `word_size` is `sizeof(word_t)`, `open_elf` is `open_elf(path,
/// &elf_header)`, returning the header.
pub fn check_architecture<T, F>(
    tracee: &mut T,
    word_size: usize,
    mut open_elf: F,
) -> Option<Vec<u8>>
where
    T: ArchitectureTracee,
    F: FnMut(&[u8]) -> Option<elf_rs::elf::ElfHeader>,
{
    let exe = tracee.exe()?;

    let path = tracee.translate_exe(&exe).ok()?;

    let elf_header = open_elf(&path)?;

    if !elf_header.is_class64() || word_size == 8 {
        return None;
    }

    tracee.note(&format!(
        "'{}' is a 64-bit program whereas this version of {} handles 32-bit programs only",
        String::from_utf8_lossy(&path),
        tracee.tool_name()
    ));

    // The C then calls uname(2) and returns whatever it says, both when the
    // machine is x86_64 and when it is not: nothing else to decide.
    Some(path)
}

/// Port of `stringify_event(event)` (`ptrace/wait.c`): a name for a wait(2)
/// status, for the debug messages.
pub fn stringify_event(event: i32) -> &'static str {
    if wifexited(event) {
        "exited"
    } else if wifsignaled(event) {
        "signaled"
    } else if wifcontinued(event) {
        "continued"
    } else if wifstopped(event) {
        match (event & 0xfff00) >> 8 {
            s if s == signal::SIGTRAP => "stopped: SIGTRAP",
            s if s == signal::SIGTRAP | 0x80 => "stopped: SIGTRAP: 0x80",
            s if s == signal::SIGTRAP | ptrace::EVENT_VFORK << 8 => {
                "stopped: SIGTRAP: PTRACE_EVENT_VFORK"
            }
            s if s == signal::SIGTRAP | ptrace::EVENT_FORK << 8 => {
                "stopped: SIGTRAP: PTRACE_EVENT_FORK"
            }
            s if s == signal::SIGTRAP | ptrace::EVENT_VFORK_DONE << 8 => {
                "stopped: SIGTRAP: PTRACE_EVENT_VFORK_DONE"
            }
            s if s == signal::SIGTRAP | ptrace::EVENT_CLONE << 8 => {
                "stopped: SIGTRAP: PTRACE_EVENT_CLONE"
            }
            s if s == signal::SIGTRAP | ptrace::EVENT_EXEC << 8 => {
                "stopped: SIGTRAP: PTRACE_EVENT_EXEC"
            }
            s if s == signal::SIGTRAP | ptrace::EVENT_EXIT << 8 => {
                "stopped: SIGTRAP: PTRACE_EVENT_EXIT"
            }
            s if s == signal::SIGTRAP | ptrace::EVENT_SECCOMP2 << 8 => {
                "stopped: SIGTRAP: PTRACE_EVENT_SECCOMP2"
            }
            s if s == signal::SIGTRAP | ptrace::EVENT_SECCOMP << 8 => {
                "stopped: SIGTRAP: PTRACE_EVENT_SECCOMP"
            }
            s if s == signal::SIGSTOP => "stopped: SIGSTOP",
            _ => "stopped: unknown",
        }
    } else {
        "unknown"
    }
}

/// The `waits_in` states of a ptracer (`PTRACER.waits_in`).
pub mod waits_in {
    /// `WAITS_IN_KERNEL`.
    pub const KERNEL: i32 = 1;
    /// `WAITS_IN_PROOT`.
    pub const PROOT: i32 = 2;
    /// `DOESNT_WAIT`.
    pub const DOESNT_WAIT: i32 = 0;
}

/// What [`translate_wait_enter()`] needs from the ptracer.
pub trait WaitEnterPtracer {
    /// `PTRACER.waits_in = value`.
    fn set_waits_in(&mut self, value: i32);
    /// `PTRACER.nb_ptracees`.
    fn nb_ptracees(&self) -> i32;
    /// `peek_reg(ptracer, ORIGINAL, SYSARG_1)`, the waited pid.
    fn peek_sysarg1(&mut self) -> i32;
    /// `get_tracee(ptracer, pid, false)` is a ptracee of this ptracer.
    fn is_ptracee_of_this_ptracer(&self, pid: i32) -> bool;
    /// `set_sysnum(ptracer, PR_void)`.
    fn set_sysnum_void(&mut self);
}

/// Port of `translate_wait_enter(Tracee *ptracer)`: translate the wait
/// syscall made by `ptracer` into a "void" syscall if the expected pid is
/// one of its ptracees, in order to emulate the ptrace mechanism within
/// PRoot.
pub fn translate_wait_enter(ptracer: &mut dyn WaitEnterPtracer) -> Result<(), i32> {
    ptracer.set_waits_in(waits_in::KERNEL);

    // Don't emulate the ptrace mechanism if it's not a ptracer.
    if ptracer.nb_ptracees() == 0 {
        return Ok(());
    }

    // Don't emulate it if the requested pid is not a ptracee (-1 waits for
    // any child).
    let pid = ptracer.peek_sysarg1();
    if pid != -1 && !ptracer.is_ptracee_of_this_ptracer(pid) {
        return Ok(());
    }

    // This syscall is canceled at the enter stage in order to be handled at
    // the exit stage.
    ptracer.set_sysnum_void();
    ptracer.set_waits_in(waits_in::PROOT);

    Ok(())
}

/// What [`update_wait_status()`] needs from the ptracer and the ptracee.
pub trait WaitStatusContext {
    /// `restart_original_syscall(ptracer)`.
    fn restart_original_syscall(&mut self) -> Result<(), i32>;
    /// `detach_from_ptracer(ptracee)`.
    fn detach_from_ptracer(&mut self);
    /// Free the ptracee if it is a zombie (`TALLOC_FREE`): whether it was.
    fn free_if_zombie(&mut self) -> bool;

    /// `PTRACEE.ptracer == ptracee->parent`.
    fn ptracer_is_parent(&self) -> bool;
    /// `PTRACEE.event4.ptracer.value`, the status the kernel reported.
    fn ptracer_event_value(&self) -> i32;
    /// `peek_reg(ptracer, ORIGINAL, SYSARG_2)`, the status address.
    fn peek_sysarg2(&mut self) -> u64;
    /// `poke_int32(ptracer, address, value)`: -errno on error.
    fn poke_int32(&mut self, address: u64, value: i32) -> Result<(), i32>;
    /// `PTRACEE.event4.ptracer.pending = false`.
    fn clear_ptracer_event_pending(&mut self);
    /// `ptracee->pid`.
    fn ptracee_pid(&self) -> i32;
}

/// Port of `update_wait_status(Tracee *ptracer, Tracee *ptracee)`: update
/// the pid and wait status of the ptracer's wait(2). Returns -errno on
/// error, 0 if the wait syscall will be restarted (the event is discarded),
/// otherwise the ptracee's pid.
pub fn update_wait_status(context: &mut dyn WaitStatusContext) -> Result<i32, i32> {
    // Special case: the kernel reports the terminating event issued by a
    // process to both its parent and its tracer, except when they are the
    // same: hide this terminating event (toward its tracer, ie. PRoot) and
    // make the second one appear (toward its parent, ie. the ptracer).
    if context.ptracer_is_parent() {
        let value = context.ptracer_event_value();
        if wifexited(value) || wifsignaled(value) {
            context.restart_original_syscall()?;

            // PRoot doesn't have anything else to emulate.
            context.detach_from_ptracer();

            // Zombies can rest in peace once the ptracer is notified.
            context.free_if_zombie();

            return Ok(0);
        }
    }

    let address = context.peek_sysarg2();
    if address != 0 {
        let value = context.ptracer_event_value();
        context.poke_int32(address, value)?;
    }

    context.clear_ptracer_event_pending();

    // Be careful: the ptracee might get freed before its pid is returned.
    let result = context.ptracee_pid();

    // Zombies can rest in peace once the ptracer is notified.
    if context.free_if_zombie() {
        context.detach_from_ptracer();
    }

    Ok(result)
}

/// What [`translate_wait_exit()`] needs from the ptracer.
pub trait WaitExitPtracer {
    /// `PTRACER.waits_in`, asserted to be `WAITS_IN_PROOT`.
    fn waits_in(&self) -> i32;
    /// `PTRACER.waits_in = value`.
    fn set_waits_in(&mut self, value: i32);
    /// `peek_reg(ptracer, ORIGINAL, SYSARG_1)`, the waited pid.
    fn peek_sysarg1(&mut self) -> i32;
    /// `peek_reg(ptracer, ORIGINAL, SYSARG_3)`, the wait options.
    fn peek_sysarg3(&mut self) -> u64;
    /// `get_stopped_ptracee(ptracer, pid, true, options)` is not NULL.
    fn has_stopped_ptracee(&mut self, pid: i32, options: u64) -> bool;
    /// `PTRACER.nb_ptracees`.
    fn nb_ptracees(&self) -> i32;
    /// `PTRACER.wait_pid = pid`.
    fn set_wait_pid(&mut self, pid: i32);
    /// `PTRACER.wait_options = options`.
    fn set_wait_options(&mut self, options: u64);
    /// `has_ptracees(ptracer, pid, options)`.
    fn has_ptracees(&self, pid: i32, options: u64) -> bool;
    /// `update_wait_status(ptracer)`.
    fn update_wait_status(&mut self) -> Result<i32, i32>;
}

/// `WNOHANG` (`linux/wait.h`).
pub const WNOHANG: u64 = 1;
/// `ECHILD`.
pub const ECHILD: i32 = 10;

/// Port of `translate_wait_exit(Tracee *ptracer)`: emulate the wait*
/// syscall made by `ptracer` if it was in the context of the ptrace
/// mechanism. Returns -errno on error, otherwise the pid of the expected
/// tracee.
///
/// # Panics
/// When the enter stage didn't run first (the C `assert()`s too).
pub fn translate_wait_exit(ptracer: &mut dyn WaitExitPtracer) -> Result<i32, i32> {
    assert_eq!(ptracer.waits_in(), waits_in::PROOT);
    ptracer.set_waits_in(waits_in::DOESNT_WAIT);

    let pid = ptracer.peek_sysarg1();
    let options = ptracer.peek_sysarg3();

    // Is there such a stopped ptracee with an event not yet passed to its
    // ptracer?
    if !ptracer.has_stopped_ptracee(pid, options) {
        // Is there still living ptracees?
        if ptracer.nb_ptracees() == 0 {
            return Err(-ECHILD);
        }

        // Non blocking wait(2)? If WNOHANG was specified and one or more
        // child(ren) specified by pid exist, but have not yet changed
        // state, then 0 is returned. On error, -1 is returned.
        if (options & WNOHANG) != 0 {
            return if ptracer.has_ptracees(pid, options) {
                Ok(0)
            } else {
                Err(-ECHILD)
            };
        }

        // Otherwise put this ptracer in the "waiting for ptracee" state: it
        // will be woken up in handle_ptracee_event() later.
        ptracer.set_wait_pid(pid);
        ptracer.set_wait_options(options);

        return Ok(0);
    }

    ptracer.update_wait_status()
}

/// The `PTRACE_*` requests `translate_ptrace_exit()` handles (the numbers
/// of `linux/ptrace.h` on x86 / generic Linux).
pub mod ptrace_request {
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
    pub const SYSCALL: u64 = 24;
    pub const SETOPTIONS: u64 = 0x4200;
    pub const GETEVENTMSG: u64 = 0x4201;
    pub const GETSIGINFO: u64 = 0x4202;
    pub const SETSIGINFO: u64 = 0x4203;
    pub const GETREGSET: u64 = 0x4204;
    pub const SETREGSET: u64 = 0x4205;
    pub const SINGLEBLOCK: u64 = 33;
    pub const GET_THREAD_AREA: u64 = 25;
    pub const SET_THREAD_AREA: u64 = 26;
    pub const ARCH_PRCTL: u64 = 30;
    pub const GETVFPREGS: u64 = 27;
    pub const GETFPXREGS: u64 = 18;
}

/// Port of `stringify_ptrace(request)` (`ptrace/ptrace.c`): the name of a
/// ptrace request, "PTRACE_???" when unknown.
pub fn stringify_ptrace(request: u64) -> &'static str {
    use ptrace_request::*;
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
        SYSCALL => "PTRACE_SYSCALL",
        SETOPTIONS => "PTRACE_SETOPTIONS",
        GETEVENTMSG => "PTRACE_GETEVENTMSG",
        GETSIGINFO => "PTRACE_GETSIGINFO",
        SETSIGINFO => "PTRACE_SETSIGINFO",
        GETREGSET => "PTRACE_GETREGSET",
        SETREGSET => "PTRACE_SETREGSET",
        SINGLEBLOCK => "PTRACE_SINGLEBLOCK",
        GET_THREAD_AREA => "PTRACE_GET_THREAD_AREA",
        SET_THREAD_AREA => "PTRACE_SET_THREAD_AREA",
        GETVFPREGS => "PTRACE_GETVFPREGS",
        ARCH_PRCTL => "PTRACE_ARCH_PRCTL",
        _ => "PTRACE_???",
    }
}

/// Port of `translate_ptrace_enter(Tracee *tracee)`: the ptrace syscall has
/// to be emulated since it can't be nested, so it becomes a "void" one.
pub fn translate_ptrace_enter(tracee: &mut dyn FnMut()) {
    tracee();
}

/// The state `ptracee` shares with its `ptracer` (`PTRACER` / `PTRACEE`).
pub trait PtracePair {
    /// `PTRACEE.ptracer != NULL`.
    fn has_ptracer(&self) -> bool;
    /// `PTRACEE.ptracer == ptracee` (the ptracer is the ptracee itself).
    fn ptracer_is_self(&self) -> bool;
    /// `attach_to_ptracer(ptracee, ptracer)`: bzero PTRACEE, set the ptracer,
    /// `PTRACER.nb_ptracees++`.
    fn attach_to_ptracer(&mut self);
    /// `detach_from_ptracer(ptracee)`: PTRACEE.ptracer = NULL,
    /// `PTRACER.nb_ptracees--` (asserted > 0).
    fn detach_from_ptracer(&mut self);
    /// `PTRACER.waits_in`.
    fn waits_in(&self) -> i32;
    /// `PTRACER.waits_in = value`.
    fn set_waits_in(&mut self, value: i32);
    /// `ptracer->pid`.
    fn ptracer_pid(&self) -> i32;
    /// `kill(pid, SIGSTOP)`: -errno on error.
    fn kill_sigstop(&mut self, pid: i32) -> Result<(), i32>;
    /// `ptracer->sigstop = SIGSTOP_IGNORED`.
    fn set_sigstop_ignored(&mut self);
    /// `tracee->seccomp`.
    fn seccomp(&self) -> SeccompState;
    /// `tracee->seccomp = DISABLING`.
    fn set_seccomp_disabling(&mut self);
    /// `note(tracee, WARNING, INTERNAL, message)`.
    fn note(&mut self, message: &str);
}

/// Port of `translate_ptrace_exit()`'s TRACEME request: the only one used by
/// a tracee. Returns -errno on error, 0 otherwise.
pub fn ptrace_exit_traceme(pair: &mut dyn PtracePair) -> Result<(), i32> {
    // The emulated ptrace in PRoot has the same limitation as the real
    // ptrace in the Linux kernel: only one tracer per process.
    if pair.has_ptracer() || pair.ptracer_is_self() {
        return Err(-1); // -EPERM
    }

    pair.attach_to_ptracer();

    // Detect when the ptracer has gone to wait before the ptracee did the
    // ptrace(ATTACHME) request.
    if pair.waits_in() == waits_in::KERNEL {
        let pid = pair.ptracer_pid();
        match pair.kill_sigstop(pid) {
            Ok(()) => {
                pair.set_sigstop_ignored();
                pair.set_waits_in(waits_in::PROOT);
            }
            Err(_) => pair.note(&format!("can't wake ptracer {pid}")),
        }
    }

    // Disable seccomp acceleration for this tracee and all its children
    // since we can't assume what are the syscalls its tracer is interested
    // with.
    if pair.seccomp() == SeccompState::Enabled {
        pair.set_seccomp_disabling();
    }

    Ok(())
}

/// Port of `translate_ptrace_exit()`'s ATTACH request. Returns -errno on
/// error, 0 otherwise.
pub fn ptrace_exit_attach(
    pair: &mut dyn PtracePair,
    ptracee_found: bool,
    ptracee_pid: i32,
) -> Result<(), i32> {
    if !ptracee_found {
        return Err(-3); // -ESRCH
    }

    // Same limitation as the kernel: only one tracer per process.
    if pair.has_ptracer() || pair.ptracer_is_self() {
        return Err(-1); // -EPERM
    }

    pair.attach_to_ptracer();

    // The tracee is sent a SIGSTOP, but will not necessarily have stopped
    // by the completion of this call -- man 2 ptrace.
    let _ = pair.kill_sigstop(ptracee_pid);

    Ok(())
}

/// What a `PTRACE_*` request does to the ptracee, as the switch of
/// `translate_ptrace_exit()` decides it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PtraceRequestAction {
    /// The ptracee is restarted (after its state was updated).
    Restart,
    /// The request is answered by PRoot: the ptracee is not restarted.
    Done,
}

/// The restart-related state of the ptracee.
pub trait PtraceeRestart {
    /// `PTRACEE.ignore_syscalls = value`.
    fn set_ignore_syscalls(&mut self, value: bool);
    /// `ptracee->restart_how = value`.
    fn set_restart_how(&mut self, value: i32);
    /// `PTRACEE.options = data`.
    fn set_options(&mut self, options: u64);
}

/// Port of the early part of `translate_ptrace_exit()`'s request switch:
/// what the C does before the requests that need data buffers. Returns the
/// action and the forced signal (`forced_signal`, -1 when none).
pub fn ptrace_exit_restart_request(
    request: u64,
    data: u64,
    ptracee: &mut dyn PtraceeRestart,
    pair: &mut dyn PtracePair,
) -> (PtraceRequestAction, i32) {
    use ptrace_request::*;
    let mut forced_signal = -1;
    match request {
        SYSCALL => {
            ptracee.set_ignore_syscalls(false);
            forced_signal = data as i32;
        }
        CONT => {
            ptracee.set_ignore_syscalls(true);
            forced_signal = data as i32;
        }
        SINGLESTEP => {
            ptracee.set_restart_how(SINGLESTEP as i32);
            forced_signal = data as i32;
        }
        SINGLEBLOCK => {
            ptracee.set_restart_how(SINGLEBLOCK as i32);
            forced_signal = data as i32;
        }
        DETACH => {
            pair.detach_from_ptracer();
        }
        SETOPTIONS => {
            ptracee.set_options(data);
            return (PtraceRequestAction::Done, -1);
        }
        _ => {
            return (PtraceRequestAction::Done, -1);
        }
    }
    (PtraceRequestAction::Restart, forced_signal)
}

/// The syscall stop half of the SIGTRAP cases, shared by them as the C's
/// fall-through.
fn handle_syscall_stop(tracee: &mut EventTracee, context: &mut dyn EventContext, signal: &mut i32) {
    if tracee.seccomp_already_handled_enter {
        tracee.seccomp_already_handled_enter = false;
        tracee.restart_how = ptrace::PTRACE_SYSCALL;
        return;
    }

    let was_sysenter = tracee.is_in_sysenter();

    context.translate_syscall(tracee);

    if !was_sysenter && tracee.pending_child {
        context.resolve_pending_child();
    }

    // The outer seccomp policy may trap the avoider syscall PRoot voided at
    // sysenter: swallow that SIGSYS instead of replaying the syscall.
    if was_sysenter {
        tracee.skip_next_seccomp_signal = context.current_sysnum() == context.pr_void();
    } else {
        tracee.skip_next_seccomp_signal = false;
    }

    // Redeliver the signal suppressed during a syscall chain.
    if tracee.suppressed_signal != 0
        && !context.has_chained_syscalls(tracee)
        && !tracee.restore_original_regs_after_seccomp_event
    {
        *signal = tracee.suppressed_signal;
        tracee.suppressed_signal = 0;
    }

    // This syscall has disabled seccomp.
    if tracee.seccomp == SeccompState::Disabling {
        tracee.restart_how = ptrace::PTRACE_SYSCALL;
        tracee.seccomp = SeccompState::Disabled;
    }
}

/// The `last_exit_status` the event loop returns.
pub fn last_exit_status() -> i32 {
    LAST_EXIT_STATUS.load(Ordering::Relaxed)
}

/// Resets what `event_loop_with()` keeps across its iterations but not
/// across loops: the C's function statics of `handle_tracee_event()` that
/// describe the *launch*, not the kernel.
///
/// `deliver_sigtrap` is per tracee: it makes the first bare SIGTRAP install
/// the tracee's ptrace options (`PTRACE_O_TRACEEXEC`, ...).  The seccomp
/// detection statics are kept: they describe the kernel, not the launch.
fn reset_per_launch_state() {
    DELIVER_SIGTRAP.store(false, Ordering::Relaxed);
    LAST_EXIT_STATUS.store(-1, Ordering::Relaxed);
}

#[cfg(test)]
mod per_launch_state_tests {
    use super::*;

    /// The C keeps `deliver_sigtrap` for the process lifetime; the app runs
    /// one event loop per launch, so the next launch's tracee gets its
    /// ptrace options installed again.
    #[test]
    fn a_new_loop_starts_without_a_delivered_sigtrap() {
        set_deliver_sigtrap();
        assert!(take_deliver_sigtrap());
        reset_per_launch_state();
        assert!(!take_deliver_sigtrap());
    }

    /// A loop that runs no tracee must not report the previous one's exit
    /// status.
    #[test]
    fn a_new_loop_has_no_exit_status() {
        LAST_EXIT_STATUS.store(42, Ordering::Relaxed);
        reset_per_launch_state();
        assert_eq!(last_exit_status(), -1);
    }
}

/// Port of `restart_tracee()`: issue the restart, then forget the request.
///
/// Nothing is issued when the tracee is waiting for a ptracee
/// (`wait_pid != 0`) or when `signal` is `-1`; a failed `ptrace()` leaves the
/// state untouched ("the process likely died in a syscall"). Returns whether
/// the tracee was really restarted.
pub fn restart_tracee(
    tracee: &mut EventTracee,
    signal: i32,
    issue: &mut dyn FnMut(i32, i32) -> bool,
) -> bool {
    if tracee.wait_pid != 0 || signal == -1 {
        return false;
    }

    let how = tracee.restart_how;
    debug_assert!(how != 0, "restart_tracee() without a restart request");
    if !issue(how, signal) {
        return false;
    }

    tracee.last_restart_how = how;
    tracee.restart_how = 0;
    tracee.running = true;
    tracee.regs_fetched_at_stop = false;
    true
}

/// `__WALL`: wait for all the children, whatever their clone flags.
pub const WALL: u64 = 0x4000_0000;
/// `__WCLONE`: wait for the cloned children only.
pub const WCLONE: u64 = 0x8000_0000;

/// `EXPECTED_WAIT_CLONE(wait_options, tracee)` (`ptrace/wait.h`): the
/// ptracer's wait options accept this ptracee's event.
pub fn expected_wait_clone(wait_options: u64, is_clone: bool) -> bool {
    (wait_options & WALL) != 0
        || ((wait_options & WCLONE) != 0 && is_clone)
        || ((wait_options & WCLONE) == 0 && !is_clone)
}

/// `PTRACEE.event4.*`: an event the ptracee has pending for someone.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Event {
    pub value: i32,
    pub pending: bool,
}

/// What [`handle_ptracee_event`] asks the caller to do next.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum PtraceeEventAction {
    /// The ptracee is kept stopped until its ptracer restarts it.
    #[default]
    KeepStopped,
    /// The ptracee is let through: PRoot handles it as usual.
    LetThrough,
    /// The event was fully emulated: the ptracee was restarted, stop the loop
    /// iteration on it.
    Restarted,
}

/// The state [`handle_ptracee_event`] works on: one tracee that a guest
/// ptracer traces.
pub struct PtraceeEventContext<'a> {
    /// `PTRACEE.event4.proot`.
    pub event4_proot: &'a mut Event,
    /// `PTRACEE.event4.ptracer`.
    pub event4_ptracer: &'a mut Event,
    /// `PTRACEE.options`.
    pub options: u64,
    /// `PTRACEE.ignore_syscalls`.
    pub ignore_syscalls: bool,
    /// `PTRACEE.ignore_loader_syscalls`.
    pub ignore_loader_syscalls: bool,
    /// `PTRACEE.tracing_started`.
    pub tracing_started: &'a mut bool,
    /// Whether the ptracee is in its sysexit stage (`IS_IN_SYSEXIT`).
    pub in_sysexit: bool,
    /// `ptracee->pid`.
    pub ptracee_pid: i32,
    /// `PTRACEE.clone` (from `ptracee->clone`).
    pub is_clone: bool,
    /// `PTRACER.wait_pid`.
    pub wait_pid: i32,
    /// `PTRACER.wait_options`.
    pub wait_options: u64,
    /// `ptracer->pid`.
    pub ptracer_pid: i32,
}

/// What [`handle_ptracee_event`] needs from the rest of PRoot.
pub trait PtraceeEventHooks {
    /// `handle_tracee_event(ptracee, event)`: the computed signal.
    fn handle_tracee_event(&mut self, event: i32) -> i32;
    /// `seccomp_event_happens_after_enter_sigtrap()`.
    fn seccomp_event_happens_after_enter_sigtrap(&self) -> bool;
    /// `restart_tracee(ptracee, signal)`: whether it was restarted.
    fn restart_tracee(&mut self, signal: i32) -> bool;
    /// `kill(ptracer->pid, SIGCHLD)`.
    fn kill_ptracer_sigchld(&mut self);
    /// `update_wait_status(ptracer, ptracee)`: -errno on error, 0 when the
    /// wait is restarted, otherwise the ptracee's pid.
    fn update_wait_status(&mut self) -> Result<i32, i32>;
    /// `chain_next_syscall(ptracer)`.
    fn chain_next_syscall(&mut self);
    /// `poke_reg(ptracer, SYSARG_RESULT, status)`.
    fn poke_sysarg_result(&mut self, status: i32);
    /// `push_regs(ptracer)`.
    fn push_regs(&mut self);
    /// `PTRACER.wait_pid = 0`.
    fn clear_wait_pid(&mut self);
    /// `restart_tracee(ptracer, 0)`: whether it was restarted.
    fn restart_ptracer(&mut self) -> bool;
}

/// Port of `bool handle_ptracee_event(Tracee *ptracee, int event)`
/// (`ptrace/wait.c`): the event of a ptracee a guest ptracer is tracing.
///
/// Returns what the event loop does next: keep the ptracee stopped, hand it
/// over to PRoot's own event handling, or stop here (it was restarted).
pub fn handle_ptracee_event(
    context: &mut PtraceeEventContext,
    hooks: &mut dyn PtraceeEventHooks,
    event: i32,
) -> PtraceeEventAction {
    let mut event = event;
    let mut handled_by_proot_first = false;
    let mut handled_by_proot_first_may_suppress = false;

    // Remember what the event initially was, PRoot handles it later.
    context.event4_proot.value = event;
    context.event4_proot.pending = true;

    // By default, the ptracee is kept stopped until its ptracer restarts it.
    let mut keep_stopped = true;

    if wifstopped(event) {
        match (event & 0xfff00) >> 8 {
            s if s == signal::SIGTRAP + 0x80 => {
                if context.ignore_syscalls || context.ignore_loader_syscalls {
                    return PtraceeEventAction::LetThrough;
                }
                if (context.options & ptrace::O_TRACESYSGOOD) == 0 {
                    event &= !(0x80 << 8);
                }
                handled_by_proot_first = context.in_sysexit;
            }
            s if s == (signal::SIGTRAP | ptrace::EVENT_FORK << 8)
                || s == (signal::SIGTRAP | ptrace::EVENT_VFORK << 8)
                || s == (signal::SIGTRAP | ptrace::EVENT_VFORK_DONE << 8)
                || s == (signal::SIGTRAP | ptrace::EVENT_CLONE << 8)
                || s == (signal::SIGTRAP | ptrace::EVENT_EXIT << 8)
                || s == (signal::SIGTRAP | ptrace::EVENT_EXEC << 8) =>
            {
                let option = match s {
                    s if s == (signal::SIGTRAP | ptrace::EVENT_FORK << 8) => ptrace::O_TRACEFORK,
                    s if s == (signal::SIGTRAP | ptrace::EVENT_VFORK << 8) => ptrace::O_TRACEVFORK,
                    s if s == (signal::SIGTRAP | ptrace::EVENT_VFORK_DONE << 8) => {
                        ptrace::O_TRACEVFORKDONE
                    }
                    s if s == (signal::SIGTRAP | ptrace::EVENT_CLONE << 8) => ptrace::O_TRACECLONE,
                    s if s == (signal::SIGTRAP | ptrace::EVENT_EXIT << 8) => ptrace::O_TRACEEXIT,
                    _ => ptrace::O_TRACEEXEC,
                };
                if (context.options & option) == 0 {
                    return PtraceeEventAction::LetThrough;
                }
                *context.tracing_started = true;
                handled_by_proot_first = true;
            }
            s if s == (signal::SIGTRAP | ptrace::EVENT_SECCOMP2 << 8)
                || s == (signal::SIGTRAP | ptrace::EVENT_SECCOMP << 8) =>
            {
                // Not supported [yet?] under ptrace emulation.
                return PtraceeEventAction::LetThrough;
            }
            s if s == signal::SIGSYS => {
                handled_by_proot_first = true;
                handled_by_proot_first_may_suppress = true;
            }
            _ => {
                *context.tracing_started = true;
            }
        }
    }
    // Not really alive anymore: restart it whether its ptracer waits for it
    // or not, so it isn't left in limbo.
    else if wifexited(event) || wifsignaled(event) {
        *context.tracing_started = true;
        keep_stopped = false;
    }

    // A process is traced from the first received signal, not from
    // TRACEME.
    if !*context.tracing_started {
        return PtraceeEventAction::LetThrough;
    }

    // Under some circumstances, PRoot handles the event first.
    if handled_by_proot_first {
        let signal = hooks.handle_tracee_event(context.event4_proot.value);
        context.event4_proot.value = signal;

        if handled_by_proot_first_may_suppress {
            // The seccomp policy blocked a syscall PRoot emulates: don't
            // notify the ptracer and resume the ptracee.
            if signal == 0 {
                if hooks.seccomp_event_happens_after_enter_sigtrap() {
                    if context.ignore_syscalls {
                        hooks.restart_tracee(0);
                        return PtraceeEventAction::Restarted;
                    }
                    // The ptracer was already notified about the entry
                    // before it was known to be blocked: notify the exit.
                    context.event4_proot.value = 0;
                    event = if (context.options & ptrace::O_TRACESYSGOOD) != 0 {
                        (signal::SIGTRAP | 0x80) << 8 | 0x7f
                    } else {
                        signal::SIGTRAP << 8 | 0x7f
                    };
                } else {
                    hooks.restart_tracee(0);
                    return PtraceeEventAction::Restarted;
                }
            }
        }
    }

    // Remember the new event, the ptracer's translate_ptrace_exit()
    // restarts the ptracee from it.
    context.event4_ptracer.value = event;
    context.event4_ptracer.pending = true;

    // Notify the ptracer asynchronously, as the kernel does.
    hooks.kill_ptracer_sigchld();

    // wait_pid is set by translate_wait_exit() when no ptracee event was
    // pending when the ptracer started to wait.
    if (context.wait_pid == -1 || context.wait_pid == context.ptracee_pid)
        && expected_wait_clone(context.wait_options, context.is_clone)
    {
        let status = hooks.update_wait_status();
        match status {
            Ok(0) => hooks.chain_next_syscall(),
            Ok(status) => hooks.poke_sysarg_result(status),
            Err(error) => hooks.poke_sysarg_result(error),
        }

        // Write the ptracer's register cache back.
        hooks.push_regs();

        // Restart the ptracer.
        hooks.clear_wait_pid();
        if !hooks.restart_ptracer() {
            keep_stopped = false;
        }

        return if keep_stopped {
            PtraceeEventAction::KeepStopped
        } else {
            PtraceeEventAction::LetThrough
        };
    }

    if keep_stopped {
        PtraceeEventAction::KeepStopped
    } else {
        PtraceeEventAction::LetThrough
    }
}

#[cfg(test)]
mod ptracee_event_tests {
    use super::*;

    struct Hooks {
        handled: Vec<i32>,
        computed: i32,
        restarts: Vec<i32>,
        kills: u32,
        wait_status: Result<i32, i32>,
        chained: u32,
        poked: Vec<i32>,
        pushes: u32,
        wait_pid: i32,
        restart_ptracer: bool,
    }

    impl Default for Hooks {
        fn default() -> Self {
            Self {
                handled: Vec::new(),
                computed: 0,
                restarts: Vec::new(),
                kills: 0,
                wait_status: Ok(0),
                chained: 0,
                poked: Vec::new(),
                pushes: 0,
                wait_pid: 0,
                restart_ptracer: false,
            }
        }
    }

    impl PtraceeEventHooks for Hooks {
        fn handle_tracee_event(&mut self, event: i32) -> i32 {
            self.handled.push(event);
            self.computed
        }
        fn seccomp_event_happens_after_enter_sigtrap(&self) -> bool {
            true
        }
        fn restart_tracee(&mut self, signal: i32) -> bool {
            self.restarts.push(signal);
            true
        }
        fn kill_ptracer_sigchld(&mut self) {
            self.kills += 1;
        }
        fn update_wait_status(&mut self) -> Result<i32, i32> {
            self.wait_status
        }
        fn chain_next_syscall(&mut self) {
            self.chained += 1;
        }
        fn poke_sysarg_result(&mut self, status: i32) {
            self.poked.push(status);
        }
        fn push_regs(&mut self) {
            self.pushes += 1;
        }
        fn clear_wait_pid(&mut self) {
            self.wait_pid = 0;
        }
        fn restart_ptracer(&mut self) -> bool {
            self.restart_ptracer
        }
    }

    fn setup<'a>(
        event4_proot: &'a mut Event,
        event4_ptracer: &'a mut Event,
        tracing_started: &'a mut bool,
    ) -> PtraceeEventContext<'a> {
        PtraceeEventContext {
            event4_proot,
            event4_ptracer,
            options: ptrace::O_TRACESYSGOOD | ptrace::O_TRACEFORK,
            ignore_syscalls: false,
            ignore_loader_syscalls: false,
            tracing_started,
            in_sysexit: false,
            ptracee_pid: 20,
            is_clone: false,
            wait_pid: -1,
            wait_options: 0,
            ptracer_pid: 10,
        }
    }

    #[test]
    fn syscall_stops_are_handled_by_proot_first() {
        let mut event4_proot = Event::default();
        let mut event4_ptracer = Event::default();
        let mut tracing_started = true;
        let mut context = setup(&mut event4_proot, &mut event4_ptracer, &mut tracing_started);
        context.in_sysexit = true;
        let mut hooks = Hooks {
            wait_status: Ok(0),
            restart_ptracer: true,
            ..Hooks::default()
        };
        let action = handle_ptracee_event(
            &mut context,
            &mut hooks,
            (signal::SIGTRAP | 0x80) << 8 | 0x7f,
        );
        assert_eq!(action, PtraceeEventAction::KeepStopped);
        assert_eq!(hooks.handled, vec![(signal::SIGTRAP | 0x80) << 8 | 0x7f]);
        assert_eq!(event4_ptracer.value, (signal::SIGTRAP | 0x80) << 8 | 0x7f);
        assert!(event4_ptracer.pending);
        assert_eq!(hooks.kills, 1);
        assert_eq!(hooks.chained, 1);
        assert_eq!(hooks.pushes, 1);
        assert_eq!(hooks.wait_pid, 0);
    }

    #[test]
    fn ignored_syscalls_are_let_through() {
        let mut event4_proot = Event::default();
        let mut event4_ptracer = Event::default();
        let mut tracing_started = true;
        let mut context = setup(&mut event4_proot, &mut event4_ptracer, &mut tracing_started);
        context.ignore_syscalls = true;
        let mut hooks = Hooks::default();
        assert_eq!(
            handle_ptracee_event(
                &mut context,
                &mut hooks,
                (signal::SIGTRAP | 0x80) << 8 | 0x7f
            ),
            PtraceeEventAction::LetThrough
        );
        assert!(hooks.handled.is_empty());
    }

    #[test]
    fn untraced_events_are_let_through() {
        let mut event4_proot = Event::default();
        let mut event4_ptracer = Event::default();
        let mut tracing_started = true;
        let mut context = setup(&mut event4_proot, &mut event4_ptracer, &mut tracing_started);
        // PTRACE_O_TRACEVFORK is not set.
        let mut hooks = Hooks::default();
        assert_eq!(
            handle_ptracee_event(
                &mut context,
                &mut hooks,
                ((signal::SIGTRAP | ptrace::EVENT_VFORK << 8) << 8) | 0x7f
            ),
            PtraceeEventAction::LetThrough
        );
    }

    #[test]
    fn trace_events_mark_tracing_started() {
        let mut event4_proot = Event::default();
        let mut event4_ptracer = Event::default();
        let mut tracing_started = false;
        let mut context = setup(&mut event4_proot, &mut event4_ptracer, &mut tracing_started);
        let mut hooks = Hooks {
            wait_status: Ok(20),
            restart_ptracer: true,
            ..Hooks::default()
        };
        // A stop status: (SIGTRAP | EVENT << 8) << 8 | 0x7f.
        let event = ((signal::SIGTRAP | ptrace::EVENT_FORK << 8) << 8) | 0x7f;
        assert_eq!(
            handle_ptracee_event(&mut context, &mut hooks, event),
            PtraceeEventAction::KeepStopped
        );
        assert!(tracing_started);
        assert_eq!(hooks.handled, vec![event]);
    }

    #[test]
    fn a_first_signal_starts_tracing() {
        let mut event4_proot = Event::default();
        let mut event4_ptracer = Event::default();
        let mut tracing_started = false;
        let mut context = setup(&mut event4_proot, &mut event4_ptracer, &mut tracing_started);
        let mut hooks = Hooks {
            wait_status: Ok(20),
            restart_ptracer: true,
            ..Hooks::default()
        };
        // SIGSTOP: the default case.
        assert_eq!(
            handle_ptracee_event(&mut context, &mut hooks, 19 | 0x7f),
            PtraceeEventAction::KeepStopped
        );
        assert!(tracing_started);
        assert!(hooks.handled.is_empty());
        assert_eq!(event4_ptracer.value, 19 | 0x7f);
    }

    #[test]
    fn an_unwaited_ptracee_keeps_the_ptracer_stopped() {
        let mut event4_proot = Event::default();
        let mut event4_ptracer = Event::default();
        let mut tracing_started = true;
        let mut context = setup(&mut event4_proot, &mut event4_ptracer, &mut tracing_started);
        // The ptracer waits for another pid.
        context.wait_pid = 21;
        let mut hooks = Hooks::default();
        assert_eq!(
            handle_ptracee_event(&mut context, &mut hooks, 19 | 0x7f),
            PtraceeEventAction::KeepStopped
        );
        assert_eq!(hooks.kills, 1);
        assert_eq!(hooks.pushes, 0);
    }

    #[test]
    fn a_failed_ptracer_restart_lets_it_through() {
        let mut event4_proot = Event::default();
        let mut event4_ptracer = Event::default();
        let mut tracing_started = true;
        let mut context = setup(&mut event4_proot, &mut event4_ptracer, &mut tracing_started);
        let mut hooks = Hooks {
            wait_status: Ok(20),
            restart_ptracer: false,
            ..Hooks::default()
        };
        assert_eq!(
            handle_ptracee_event(&mut context, &mut hooks, 19 | 0x7f),
            PtraceeEventAction::LetThrough
        );
    }

    #[test]
    fn seccomp_events_are_let_through() {
        let mut event4_proot = Event::default();
        let mut event4_ptracer = Event::default();
        let mut tracing_started = true;
        let mut context = setup(&mut event4_proot, &mut event4_ptracer, &mut tracing_started);
        let mut hooks = Hooks::default();
        assert_eq!(
            handle_ptracee_event(
                &mut context,
                &mut hooks,
                ((signal::SIGTRAP | ptrace::EVENT_SECCOMP << 8) << 8) | 0x7f
            ),
            PtraceeEventAction::LetThrough
        );
    }

    #[test]
    fn expected_wait_clone_follows_the_c_macro() {
        // A plain child is waited for without options, a clone only with
        // __WALL or __WCLONE.
        assert!(expected_wait_clone(0, false));
        assert!(!expected_wait_clone(0, true));
        assert!(expected_wait_clone(WALL, true));
        assert!(expected_wait_clone(WCLONE, true));
        assert!(!expected_wait_clone(WCLONE, false));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct FakeArchTracee {
        exe: Option<Vec<u8>>,
        notes: Vec<String>,
        tool_name: String,
    }

    impl ArchitectureTracee for FakeArchTracee {
        fn exe(&self) -> Option<Vec<u8>> {
            self.exe.clone()
        }

        fn translate_exe(&mut self, exe: &[u8]) -> Result<Vec<u8>, i32> {
            Ok([b"/root".as_slice(), exe].concat())
        }

        fn tool_name(&self) -> String {
            self.tool_name.clone()
        }

        fn note(&mut self, message: &str) {
            self.notes.push(message.to_string());
        }
    }

    fn elf_header(class: u8) -> elf_rs::elf::ElfHeader {
        let mut header = elf_rs::elf::ElfHeader::default();
        header.e_ident[elf_rs::elf::EI_CLASS] = class;
        header
    }

    #[test]
    fn only_a_64_bit_program_on_a_32_bit_p_root_warns() {
        let mut tracee = FakeArchTracee {
            exe: Some(b"/bin/ls".to_vec()),
            notes: Vec::new(),
            tool_name: "proot".to_string(),
        };

        // A 32-bit program, or a 64-bit word: nothing.
        assert_eq!(
            check_architecture(&mut tracee, 8, |_| Some(elf_header(
                elf_rs::elf::ELFCLASS64
            ))),
            None
        );
        assert_eq!(
            check_architecture(&mut tracee, 4, |_| Some(elf_header(
                elf_rs::elf::ELFCLASS32
            ))),
            None
        );
        assert!(tracee.notes.is_empty());

        // A 64-bit program on 32-bit words: the warning.
        let _ = check_architecture(&mut tracee, 4, |_| {
            Some(elf_header(elf_rs::elf::ELFCLASS64))
        });
        assert_eq!(tracee.notes.len(), 1);
        assert!(tracee.notes[0].contains("'/root/bin/ls' is a 64-bit program"));
        assert!(tracee.notes[0].contains("this version of proot"));

        // A tracee without exe, or an unreadable one: nothing.
        tracee.exe = None;
        tracee.notes.clear();
        assert_eq!(
            check_architecture(&mut tracee, 4, |_| Some(elf_header(
                elf_rs::elf::ELFCLASS64
            ))),
            None
        );
        assert!(tracee.notes.is_empty());
        tracee.exe = Some(b"/bin/ls".to_vec());
        assert_eq!(check_architecture(&mut tracee, 4, |_| None), None);
        assert!(tracee.notes.is_empty());
    }

    #[test]
    fn wait_events_are_named() {
        assert_eq!(stringify_event(0), "exited");
        assert_eq!(stringify_event(9), "signaled");
        assert_eq!(stringify_event(0xffff), "continued");
        assert_eq!(stringify_event(0x7f), "stopped: unknown");
        assert_eq!(
            stringify_event(0x7f | signal::SIGTRAP << 8),
            "stopped: SIGTRAP"
        );
        assert_eq!(
            stringify_event(0x7f | (signal::SIGTRAP | 0x80) << 8),
            "stopped: SIGTRAP: 0x80"
        );
        // The C's switch is on (event & 0xfff00) >> 8.
        let fork_event = 0x7f | ((signal::SIGTRAP | ptrace::EVENT_FORK << 8) << 8);
        assert_eq!(
            stringify_event(fork_event),
            "stopped: SIGTRAP: PTRACE_EVENT_FORK"
        );
        let stop = 0x7f | (signal::SIGSTOP << 8);
        assert_eq!(stringify_event(stop), "stopped: SIGSTOP");
        assert_eq!(stringify_event(0x7f | (9 << 8)), "stopped: unknown");
    }

    #[test]
    fn ptrace_requests_are_named() {
        assert_eq!(stringify_ptrace(ptrace_request::TRACEME), "PTRACE_TRACEME");
        assert_eq!(stringify_ptrace(ptrace_request::CONT), "PTRACE_CONT");
        assert_eq!(
            stringify_ptrace(ptrace_request::SETOPTIONS),
            "PTRACE_SETOPTIONS"
        );
        assert_eq!(stringify_ptrace(1234), "PTRACE_???");
    }

    #[derive(Default)]
    struct FakePair {
        has_ptracer: bool,
        self_tracer: bool,
        attached: bool,
        detached: bool,
        waits_in: i32,
        killed: Vec<i32>,
        sigstop_ignored: bool,
        seccomp: SeccompState,
        seccomp_disabling: bool,
        notes: Vec<String>,
    }

    impl PtracePair for FakePair {
        fn has_ptracer(&self) -> bool {
            self.has_ptracer
        }

        fn ptracer_is_self(&self) -> bool {
            self.self_tracer
        }

        fn attach_to_ptracer(&mut self) {
            self.attached = true;
            self.has_ptracer = true;
        }

        fn detach_from_ptracer(&mut self) {
            self.detached = true;
            self.has_ptracer = false;
        }

        fn waits_in(&self) -> i32 {
            self.waits_in
        }

        fn set_waits_in(&mut self, value: i32) {
            self.waits_in = value;
        }

        fn ptracer_pid(&self) -> i32 {
            7
        }

        fn kill_sigstop(&mut self, pid: i32) -> Result<(), i32> {
            self.killed.push(pid);
            Ok(())
        }

        fn set_sigstop_ignored(&mut self) {
            self.sigstop_ignored = true;
        }

        fn seccomp(&self) -> SeccompState {
            self.seccomp
        }

        fn set_seccomp_disabling(&mut self) {
            self.seccomp_disabling = true;
        }

        fn note(&mut self, message: &str) {
            self.notes.push(message.to_string());
        }
    }

    #[test]
    fn traceme_attaches_the_parent_and_wakes_it() {
        let mut pair = FakePair {
            waits_in: waits_in::KERNEL,
            seccomp: SeccompState::Enabled,
            ..FakePair::default()
        };
        assert_eq!(ptrace_exit_traceme(&mut pair), Ok(()));
        assert!(pair.attached);
        assert_eq!(pair.killed, [7]);
        assert!(pair.sigstop_ignored);
        assert_eq!(pair.waits_in, waits_in::PROOT);
        assert!(pair.seccomp_disabling);

        // A second tracer: EPERM.
        assert_eq!(ptrace_exit_traceme(&mut pair), Err(-1));

        // A ptracer already waiting in PRoot: not woken again.
        let mut pair = FakePair {
            waits_in: waits_in::PROOT,
            ..FakePair::default()
        };
        assert_eq!(ptrace_exit_traceme(&mut pair), Ok(()));
        assert!(pair.killed.is_empty());

        // A process tracing itself: EPERM.
        let mut pair = FakePair {
            self_tracer: true,
            ..FakePair::default()
        };
        assert_eq!(ptrace_exit_traceme(&mut pair), Err(-1));
    }

    #[test]
    fn attach_requires_the_ptracee() {
        let mut pair = FakePair::default();
        assert_eq!(ptrace_exit_attach(&mut pair, false, 9), Err(-3));
        assert_eq!(ptrace_exit_attach(&mut pair, true, 9), Ok(()));
        assert_eq!(pair.killed, [9]);
        assert!(pair.attached);
    }

    #[derive(Default)]
    struct FakeRestart {
        ignore_syscalls: Option<bool>,
        restart_how: i32,
        options: u64,
    }

    impl PtraceeRestart for FakeRestart {
        fn set_ignore_syscalls(&mut self, value: bool) {
            self.ignore_syscalls = Some(value);
        }

        fn set_restart_how(&mut self, value: i32) {
            self.restart_how = value;
        }

        fn set_options(&mut self, options: u64) {
            self.options = options;
        }
    }

    #[test]
    fn restart_requests_update_the_ptracee() {
        let mut pair = FakePair::default();
        let mut ptracee = FakeRestart::default();

        let (action, signal) =
            ptrace_exit_restart_request(ptrace_request::SYSCALL, 11, &mut ptracee, &mut pair);
        assert_eq!((action, signal), (PtraceRequestAction::Restart, 11));
        assert_eq!(ptracee.ignore_syscalls, Some(false));

        let (_, signal) =
            ptrace_exit_restart_request(ptrace_request::CONT, 0, &mut ptracee, &mut pair);
        assert_eq!(signal, 0);
        assert_eq!(ptracee.ignore_syscalls, Some(true));

        let (_, signal) =
            ptrace_exit_restart_request(ptrace_request::SINGLESTEP, 0, &mut ptracee, &mut pair);
        assert_eq!(signal, 0);
        assert_eq!(ptracee.restart_how, 9);

        let (_, _) =
            ptrace_exit_restart_request(ptrace_request::SINGLEBLOCK, 0, &mut ptracee, &mut pair);
        assert_eq!(ptracee.restart_how, 33);

        let (action, _) =
            ptrace_exit_restart_request(ptrace_request::SETOPTIONS, 0x11, &mut ptracee, &mut pair);
        assert_eq!(action, PtraceRequestAction::Done);
        assert_eq!(ptracee.options, 0x11);

        let (action, _) =
            ptrace_exit_restart_request(ptrace_request::DETACH, 0, &mut ptracee, &mut pair);
        assert_eq!(action, PtraceRequestAction::Restart);
        assert!(pair.detached);
    }

    // The two flags are process-wide, so this one test owns them.
    #[test]
    fn seccomp_flags() {
        // Their initial values: the C statics start false.
        set_seccomp_after_ptrace_enter(false);
        set_seccomp_ptrace_event_supported(false);
        assert!(seccomp_event_happens_after_enter_sigtrap());
        assert!(!seccomp_ptrace_event_is_supported());

        set_seccomp_after_ptrace_enter(true);
        assert!(!seccomp_event_happens_after_enter_sigtrap());
        set_seccomp_after_ptrace_enter(false);
        assert!(seccomp_event_happens_after_enter_sigtrap());

        set_seccomp_ptrace_event_supported(true);
        assert!(seccomp_ptrace_event_is_supported());
        set_seccomp_ptrace_event_supported(false);
        assert!(!seccomp_ptrace_event_is_supported());
    }

    #[test]
    fn seccomp_support_follows_the_kernel_version() {
        // Android 3.1: the option bit is accepted but the event never fires.
        assert!(!kernel_supports_ptrace_event_seccomp("3.1.10-android7"));
        assert!(!kernel_supports_ptrace_event_seccomp("2.6.32-754"));
        assert!(kernel_supports_ptrace_event_seccomp("3.5.0"));
        assert!(kernel_supports_ptrace_event_seccomp("6.8.0-45-generic"));
        assert!(kernel_supports_ptrace_event_seccomp("4.4.223"));
        // sscanf() would read nothing: major = minor = 0, unsupported.
        assert!(!kernel_supports_ptrace_event_seccomp("unknown"));
    }

    #[test]
    fn the_sigstop_states_are_the_c_enum() {
        // tracee/tracee.h: SIGSTOP_IGNORED = 0, SIGSTOP_ALLOWED, SIGSTOP_PENDING.
        assert_eq!(sigstop::IGNORED, 0);
        assert_eq!(sigstop::ALLOWED, 1);
        assert_eq!(sigstop::PENDING, 2);
        // A new tracee starts ignored, as the C's zeroed struct does.
        assert_eq!(EventTracee::new(1).sigstop, sigstop::IGNORED);
    }

    #[test]
    fn the_ptrace_requests_are_the_kernel_ones() {
        // linux/ptrace.h: restart_tracee() hands these straight to ptrace(2).
        assert_eq!(ptrace::PTRACE_CONT, 7);
        assert_eq!(ptrace::PTRACE_SYSCALL, 24);
    }

    #[test]
    fn restart_tracee_matches_the_c_guards() {
        let mut tracee = EventTracee::new(42);
        tracee.restart_how = ptrace::PTRACE_SYSCALL;
        let mut issued = Vec::new();

        // signal == -1: nothing is issued.
        {
            let mut issue = |how: i32, signal: i32| {
                issued.push((how, signal));
                true
            };
            assert!(!restart_tracee(&mut tracee, -1, &mut issue));
            // Waiting for a ptracee: nothing is issued either.
            tracee.wait_pid = 7;
            assert!(!restart_tracee(&mut tracee, 0, &mut issue));
        }
        assert!(issued.is_empty());
        assert_eq!(tracee.restart_how, ptrace::PTRACE_SYSCALL);
        tracee.wait_pid = 0;

        // A failed ptrace() leaves the request in place.
        let mut failing = |_how: i32, _signal: i32| false;
        assert!(!restart_tracee(&mut tracee, 0, &mut failing));
        assert_eq!(tracee.restart_how, ptrace::PTRACE_SYSCALL);
        assert!(!tracee.running);

        // Success: the request is issued and forgotten.
        {
            let mut issue = |how: i32, signal: i32| {
                issued.push((how, signal));
                true
            };
            assert!(restart_tracee(&mut tracee, 9, &mut issue));
        }
        assert_eq!(issued, vec![(ptrace::PTRACE_SYSCALL, 9)]);
        assert_eq!(tracee.last_restart_how, ptrace::PTRACE_SYSCALL);
        assert_eq!(tracee.restart_how, 0);
        assert!(tracee.running);
    }

    #[derive(Default)]
    struct FakeLoop {
        waits: Vec<Result<(i32, i32), i32>>,
        timer: Vec<bool>,
        execve: Option<i32>,
        tell: Vec<String>,
        ptracer: bool,
        keep_stopped: bool,
        signal: i32,
        waitpid_error: bool,
        freed: u32,
    }

    impl EventLoopHooks for FakeLoop {
        fn free_terminated_tracees(&mut self) {
            self.freed += 1;
        }
        fn shadow_pipes_reap(&mut self) {}
        fn shadow_pipes_held(&self) -> bool {
            true
        }
        fn shadow_pipes_set_timer(&mut self, value: bool) {
            self.timer.push(value);
        }
        fn wait_any_tracee(&mut self) -> Result<(i32, i32), i32> {
            if self.waits.is_empty() {
                return Err(ECHILD);
            }
            self.waits.remove(0)
        }
        fn get_or_create_tracee(&mut self, pid: i32) -> i32 {
            pid
        }
        fn get_execve_tracee(&mut self, leader_pid: i32) -> i32 {
            self.execve.unwrap_or(leader_pid)
        }
        fn set_running(&mut self, _pid: i32, running: bool) {
            self.tell.push(format!("running={running}"));
        }
        fn restore_child_regs_after_seccomp(&mut self, _pid: i32) {
            self.tell.push("restore".to_string());
        }
        fn notify_extensions_new_status(&mut self, _pid: i32, _status: i32) -> bool {
            true
        }
        fn has_ptracer(&self, _pid: i32) -> bool {
            self.ptracer
        }
        fn handle_ptracee_event(&mut self, _pid: i32, _status: i32) -> bool {
            self.tell.push("ptracee".to_string());
            self.keep_stopped
        }
        fn handle_tracee_event(&mut self, _pid: i32, _status: i32) -> i32 {
            self.tell.push("event".to_string());
            self.signal
        }
        fn restart_tracee(&mut self, _pid: i32, signal: i32) {
            self.tell.push(format!("restart {signal}"));
        }
        fn note_waitpid_error(&mut self) {
            self.waitpid_error = true;
        }
    }

    #[test]
    fn the_event_loop_handles_one_stop() {
        let mut hooks = FakeLoop {
            // A stopped tracee (0x7f), then ECHILD ends the loop.
            waits: vec![Ok((20, (19 << 8) | 0x7f))],
            signal: 9,
            ..FakeLoop::default()
        };
        // The last exit status is a process-wide leftover of other tests:
        // only the loop's own effects are checked.
        event_loop_with(&mut hooks);
        // Two iterations: the stop, then the ECHILD that breaks out before
        // the timer is armed.
        assert_eq!(hooks.freed, 2);
        assert_eq!(hooks.timer, vec![true, false, true, false]);
        assert_eq!(
            hooks.tell,
            vec![
                "running=false".to_string(),
                "restore".to_string(),
                "event".to_string(),
                "restart 9".to_string()
            ]
        );
        assert!(!hooks.waitpid_error);
    }

    #[test]
    fn the_event_loop_follows_an_execve_and_the_ptracer() {
        let exec_status = (EXEC_EVENT << 8) | 0x7f;
        let mut hooks = FakeLoop {
            waits: vec![Ok((20, exec_status))],
            execve: Some(21),
            ptracer: true,
            keep_stopped: true,
            ..FakeLoop::default()
        };
        event_loop_with(&mut hooks);
        // The leader was replaced by the thread, and the ptracer kept it
        // stopped: PRoot's own event handling is skipped.
        assert_eq!(
            hooks.tell,
            vec![
                "running=false".to_string(),
                "restore".to_string(),
                "ptracee".to_string()
            ]
        );
    }

    #[test]
    fn the_event_loop_retries_on_eintr_and_gives_up_on_errors() {
        let mut hooks = FakeLoop {
            waits: vec![Err(EINTR), Err(5)],
            ..FakeLoop::default()
        };
        assert_eq!(event_loop_with(&mut hooks), EXIT_FAILURE);
        assert!(hooks.waitpid_error);
        assert_eq!(hooks.freed, 2);
    }
}
