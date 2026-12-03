//! Port of `tracee/event.c`: the event loop and the handling of the stops.

use std::os::raw::{c_int, c_void};

use crate::chain::has_chained_syscalls;
use crate::compat::{ptrace as do_ptrace, Word};
use crate::mem::{errno, set_errno};
use crate::note::{self, ERROR, INTERNAL, SYSTEM, USER, WARNING};
use crate::reg::{fetch_regs, peek_reg, restore_child_regs_after_seccomp, Reg};
use crate::tracee::{RegVersion, Sigstop, Tracee};
use crate::wait::{handle_ptracee_event, wifexited, wifsignaled, wifstopped};

static mut SECCOMP_AFTER_PTRACE_ENTER: bool = false;
static mut SECCOMP_PTRACE_EVENT_SUPPORTED: bool = false;
static mut LAST_EXIT_STATUS: c_int = -1;

/// `kernel_supports_ptrace_event_seccomp()`.
fn kernel_supports_ptrace_event_seccomp() -> bool {
    let mut uts: libc::utsname = unsafe { std::mem::zeroed() };
    if unsafe { libc::uname(&mut uts) } < 0 {
        return true;
    }
    let release = unsafe { std::ffi::CStr::from_ptr(uts.release.as_ptr()) }
        .to_string_lossy()
        .to_string();
    let mut parts = release.split('.');
    let major: i32 = parts.next().and_then(|part| part.parse().ok()).unwrap_or(0);
    let minor: i32 = parts.next().and_then(|part| part.parse().ok()).unwrap_or(0);
    major > 3 || (major == 3 && minor >= 5)
}

/// `launch_process()`: start `tracee.exe` with the given `argv`.
pub fn launch_process(tracee: &mut Tracee, argv: &[Option<&std::ffi::CStr>]) -> c_int {
    crate::mem::mem_prepare_before_first_execve(tracee);

    if tracee.verbose > 0 {
        crate::path::list_open_fd(tracee);
    }

    crate::seccomp::remember_filtered_sysnums(tracee);

    let pid = unsafe { libc::fork() };
    match pid {
        -1 => {
            note::note(
                Some(tracee),
                ERROR,
                SYSTEM,
                &format!("fork(): {}", std::io::Error::last_os_error()),
            );
            -errno()
        }
        0 => unsafe {
            libc::signal(libc::SIGPIPE, libc::SIG_DFL);

            let status = do_ptrace(
                crate::compat::PTRACE_TRACEME as _,
                0,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            );
            if status < 0 {
                note::note(
                    Some(tracee),
                    ERROR,
                    SYSTEM,
                    &format!("ptrace(TRACEME): {}", std::io::Error::last_os_error()),
                );
                return -errno();
            }

            libc::kill(libc::getpid(), libc::SIGSTOP);

            if std::env::var_os("PROOT_NO_SECCOMP").is_none() {
                crate::seccomp::enable_syscall_filtering(tracee);
            }

            let mut pointer_argv: Vec<*const libc::c_char> =
                argv.iter().map(|arg| arg.map_or(std::ptr::null(), |arg| arg.as_ptr())).collect();
            pointer_argv.push(std::ptr::null());
            libc::execvp(
                std::ffi::CString::new(tracee.exe.clone()).unwrap_or_default().as_ptr(),
                pointer_argv.as_ptr(),
            );
            -errno()
        },
        _ => {
            tracee.pid = pid;
            0
        }
    }
}

/// `check_architecture()`: check that this PRoot can handle `tracee`.
fn check_architecture(tracee: &mut Tracee) {
    if tracee.exe.is_empty() {
        return;
    }

    let exe = tracee.exe.clone();
    let host_path = match crate::path::translate_path(tracee, crate::path::AT_FDCWD, &exe, false)
    {
        Ok(path) => path,
        Err(_) => return,
    };

    let (fd, header) = match crate::elf::open_elf(&host_path) {
        Ok(result) => result,
        Err(_) => return,
    };
    unsafe { libc::close(fd) };

    if !crate::elf::is_class64(&header) || std::mem::size_of::<Word>() == std::mem::size_of::<u64>() {
        return;
    }

    note::note(
        Some(tracee),
        ERROR,
        USER,
        &format!(
            "'{}' is a 64-bit program whereas this version of {} handles 32-bit programs only",
            String::from_utf8_lossy(&host_path),
            String::from_utf8_lossy(
                &unsafe { std::ffi::CStr::from_ptr(tracee.tool_name) }.to_bytes().to_vec()
            )
        ),
    );
}

/// `event_loop()`: wait then handle any event from any tracee.
pub fn event_loop() -> c_int {
    unsafe {
        libc::atexit(kill_all_tracees_atexit);

        crate::seccomp::install_filter_signal_handlers();

        loop {
            crate::tracee::free_terminated_tracees();
            crate::pipe_shadow::shadow_pipes_reap();
            crate::pipe_shadow::set_timer(crate::pipe_shadow::held());

            let mut tracee_status: c_int = 0;
            let pid = libc::waitpid(-1, &mut tracee_status, crate::compat::__WALL);
            let saved_errno = errno();
            crate::pipe_shadow::set_timer(false);
            set_errno(saved_errno);

            if pid < 0 {
                if errno() == libc::EINTR {
                    continue;
                }
                if errno() != libc::ECHILD {
                    note::note_global(ERROR, SYSTEM, "waitpid()");
                    return libc::EXIT_FAILURE;
                }
                break;
            }

            let mut tracee = crate::tracee::get_tracee(std::ptr::null(), pid, true);
            debug_assert!(!tracee.is_null());

            if wifstopped(tracee_status)
                && ((tracee_status & 0xfff00) >> 8)
                    == (libc::SIGTRAP | (crate::compat::PTRACE_EVENT_EXEC << 8))
            {
                tracee = crate::tracee::get_execve_tracee(tracee);
            }

            (*tracee).running = false;

            if wifstopped(tracee_status) {
                restore_child_regs_after_seccomp(&mut *tracee);
            }

            let status = crate::extension::notify_extensions(
                &mut *tracee,
                crate::extension::Event::NewStatus(tracee_status),
            );
            if status != 0 {
                continue;
            }

            if !(*tracee).as_ptracee.ptracer.is_null() {
                let keep_stopped = handle_ptracee_event(&mut *tracee, tracee_status);
                if keep_stopped {
                    continue;
                }
            }

            let signal = handle_tracee_event(&mut *tracee, tracee_status);
            restart_tracee(&mut *tracee, signal);
        }

        LAST_EXIT_STATUS
    }
}

extern "C" fn kill_all_tracees_atexit() {
    unsafe { crate::tracee::kill_all_tracees() };
}

/// `handle_tracee_event()`: handle the current event of `tracee`, returning the
/// "computed" signal used to restart it.
pub unsafe fn handle_tracee_event(tracee: &mut Tracee, tracee_status: c_int) -> c_int {
    static mut SECCOMP_DETECTED: bool = false;
    static mut SECCOMP_AFTER_PTRACE_ENTER_CHECKED: bool = false;
    static mut DELIVER_SIGTRAP: bool = false;

    if !SECCOMP_AFTER_PTRACE_ENTER_CHECKED {
        unsafe {
            SECCOMP_AFTER_PTRACE_ENTER = std::env::var_os("PROOT_ASSUME_NEW_SECCOMP").is_some();
            SECCOMP_AFTER_PTRACE_ENTER_CHECKED = true;
        }
    }

    let sysexit_necessary = tracee.sysexit_pending
        || has_chained_syscalls(tracee)
        || tracee.restore_original_regs_after_seccomp_event;

    if tracee.restart_how == 0 {
        tracee.restart_how = if tracee.seccomp == crate::tracee::SeccompState::Enabled
            && !sysexit_necessary
        {
            crate::compat::PTRACE_CONT as c_int
        } else {
            crate::compat::PTRACE_SYSCALL as c_int
        };
    }

    let mut signal: c_int = 0;

    if wifexited(tracee_status) {
        let exit_status = (tracee_status >> 8) & 0xff;
        LAST_EXIT_STATUS = exit_status;
        note::verbose(
            tracee,
            1,
            &format!("vpid {}: exited with status {}", tracee.vpid, exit_status),
        );
        crate::tracee::terminate_tracee(tracee);
    } else if wifsignaled(tracee_status) {
        check_architecture(tracee);
        note::verbose(
            tracee,
            if tracee.vpid != 1 { 1 } else { 0 },
            &format!(
                "vpid {}: terminated with signal {}",
                tracee.vpid,
                tracee_status & 0x7f
            ),
        );

        if tracee.vpid == 1 && !crate::tracee::were_all_tracees_killed() {
            LAST_EXIT_STATUS = 128 + (tracee_status & 0x7f);
        }

        crate::tracee::terminate_tracee(tracee);
    } else if wifstopped(tracee_status) {
        signal = (tracee_status & 0xfff00) >> 8;

        match signal {
            libc::SIGTRAP => {
                const DEFAULT_PTRACE_OPTIONS: u32 = (libc::PTRACE_O_TRACESYSGOOD
                    | libc::PTRACE_O_TRACEFORK
                    | libc::PTRACE_O_TRACEVFORK
                    | libc::PTRACE_O_TRACEVFORKDONE
                    | libc::PTRACE_O_TRACEEXEC
                    | libc::PTRACE_O_TRACECLONE
                    | libc::PTRACE_O_TRACEEXIT)
                    as u32;

                if !DELIVER_SIGTRAP {
                    DELIVER_SIGTRAP = true;

                    let mut status = unsafe {
                        do_ptrace(
                            crate::compat::PTRACE_SETOPTIONS as _,
                            tracee.pid,
                            std::ptr::null_mut(),
                            (DEFAULT_PTRACE_OPTIONS | libc::PTRACE_O_TRACESECCOMP as u32)
                                as *mut c_void,
                        )
                    } as c_int;

                    if status < 0 {
                        status = unsafe {
                            do_ptrace(
                                crate::compat::PTRACE_SETOPTIONS as _,
                                tracee.pid,
                                std::ptr::null_mut(),
                                DEFAULT_PTRACE_OPTIONS as *mut c_void,
                            )
                        } as c_int;
                        if status < 0 {
                            note::note(
                                Some(tracee),
                                ERROR,
                                SYSTEM,
                                &format!("ptrace(PTRACE_SETOPTIONS): {}", std::io::Error::last_os_error()),
                            );
                            unsafe { libc::exit(libc::EXIT_FAILURE) };
                        }
                        SECCOMP_PTRACE_EVENT_SUPPORTED = false;
                    } else {
                        SECCOMP_PTRACE_EVENT_SUPPORTED = kernel_supports_ptrace_event_seccomp();
                    }
                }

                signal = 0;
                if tracee.exe.is_empty() {
                    tracee.restart_how = crate::compat::PTRACE_CONT as c_int;
                    return 0;
                }
                handle_syscall_stop(tracee, &mut signal, sysexit_necessary);
            }
            x if x == libc::SIGTRAP | 0x80 => {
                signal = 0;
                if tracee.exe.is_empty() {
                    tracee.restart_how = crate::compat::PTRACE_CONT as c_int;
                    return 0;
                }
                handle_syscall_stop(tracee, &mut signal, sysexit_necessary);
            }
            x if x == libc::SIGTRAP | (crate::compat::PTRACE_EVENT_SECCOMP2 << 8)
                || x == libc::SIGTRAP | (crate::compat::PTRACE_EVENT_SECCOMP << 8) =>
            {
                #[allow(unused_assignments)]
                { signal = 0; }
                if !SECCOMP_DETECTED {
                    tracee.seccomp = crate::tracee::SeccompState::Enabled;
                    SECCOMP_DETECTED = true;
                    SECCOMP_AFTER_PTRACE_ENTER = tracee.status != 0;
                    note::verbose(
                        tracee,
                        1,
                        &format!(
                            "ptrace acceleration (seccomp mode 2, {} syscall order) enabled",
                            if SECCOMP_AFTER_PTRACE_ENTER { "new" } else { "old" }
                        ),
                    );
                }

                tracee.skip_next_seccomp_signal = false;

                if SECCOMP_AFTER_PTRACE_ENTER && tracee.status != 0 {
                    tracee.restart_how = tracee.last_restart_how;
                    note::verbose(tracee, 6, "skipping PTRACE_EVENT_SECCOMP for already handled sysenter");
                    return 0;
                }

                debug_assert_eq!(tracee.status, 0);

                if tracee.seccomp != crate::tracee::SeccompState::Enabled {
                    return 0;
                }

                let status = fetch_regs(tracee);
                if status < 0 {
                    return 0;
                }
                tracee.regs_fetched_at_stop = true;

                let sysnum = crate::sysnum::get_sysnum(tracee, RegVersion::Current);
                let flags = crate::seccomp::filtered_sysnum_flags(sysnum);

                if (flags & crate::seccomp::FILTER_SYSEXIT) != 0 || sysexit_necessary {
                    if SECCOMP_AFTER_PTRACE_ENTER {
                        tracee.restart_how = crate::compat::PTRACE_SYSCALL as c_int;
                        crate::syscall::translate_syscall(tracee);
                    }
                    tracee.restart_how = crate::compat::PTRACE_SYSCALL as c_int;
                    return 0;
                }

                tracee.restart_how = crate::compat::PTRACE_CONT as c_int;
                crate::syscall::translate_syscall(tracee);

                if tracee.sysexit_pending {
                    tracee.restart_how = crate::compat::PTRACE_SYSCALL as c_int;
                }
                if tracee.seccomp == crate::tracee::SeccompState::Disabling {
                    tracee.restart_how = crate::compat::PTRACE_SYSCALL as c_int;
                }
                if !SECCOMP_AFTER_PTRACE_ENTER
                    && tracee.restart_how == crate::compat::PTRACE_SYSCALL as c_int
                    && !tracee.voided_syscall_cancelled
                {
                    tracee.seccomp_already_handled_enter = true;
                }
                return 0;
            }
            x if x == libc::SIGTRAP | (crate::compat::PTRACE_EVENT_VFORK << 8) => {
                signal = 0;
                let _ = unsafe { crate::tracee::new_child(tracee, crate::compat::CLONE_VFORK as Word) };
            }
            x if x == libc::SIGTRAP | (crate::compat::PTRACE_EVENT_FORK << 8)
                || x == libc::SIGTRAP | (crate::compat::PTRACE_EVENT_CLONE << 8) =>
            {
                signal = 0;
                let _ = unsafe { crate::tracee::new_child(tracee, 0) };
            }
            x if x == libc::SIGTRAP | (crate::compat::PTRACE_EVENT_VFORK_DONE << 8)
                || x == libc::SIGTRAP | (crate::compat::PTRACE_EVENT_EXEC << 8)
                || x == libc::SIGTRAP | (crate::compat::PTRACE_EVENT_EXIT << 8) =>
            {
                signal = 0;
                if tracee.last_restart_how != 0 {
                    tracee.restart_how = tracee.last_restart_how;
                }
            }
            libc::SIGSTOP => {
                if tracee.exe.is_empty() {
                    tracee.sigstop = Sigstop::Pending;
                    signal = -1;
                    unsafe { crate::tracee::adopt_held_children() };
                }

                if tracee.sigstop == Sigstop::Ignored {
                    tracee.sigstop = Sigstop::Allowed;
                    signal = 0;
                }
            }
            libc::SIGSYS => {
                let mut siginfo: libc::siginfo_t = unsafe { std::mem::zeroed() };
                unsafe {
                    do_ptrace(
                        crate::compat::PTRACE_GETSIGINFO as _,
                        tracee.pid,
                        std::ptr::null_mut(),
                        &mut siginfo as *mut libc::siginfo_t as *mut c_void,
                    )
                };

                let syscall_ref = siginfo_syscall(&siginfo);
                if { siginfo.si_code } == crate::compat::SYS_SECCOMP {
                    tracee.seccomp_already_handled_enter = false;

                    if tracee.status != 0 {
                        note::verbose(tracee, 1, "Handling syscall exit from SIGSYS");
                        crate::syscall::translate_syscall(tracee);
                        tracee.restore_sysarg1_after_sigsys = true;
                    }

                    if tracee.skip_next_seccomp_signal
                        || syscall_ref == crate::compat::SYSCALL_AVOIDER as c_int
                    {
                        note::verbose(tracee, 4, "suppressed SIGSYS after void syscall");
                        tracee.skip_next_seccomp_signal = false;
                        tracee.restore_sysarg1_after_sigsys = false;
                        signal = 0;
                    } else {
                        signal = crate::seccomp::handle_seccomp_event(tracee);
                    }
                } else {
                    note::verbose(tracee, 1, "non-seccomp SIGSYS");
                }
            }
            _ => {
                if !tracee.chain.syscalls.is_null()
                    || tracee.restore_original_regs_after_seccomp_event
                {
                    note::verbose(
                        tracee,
                        5,
                        &format!(
                            "vpid {}: suppressing signal during chain signal={}, prev suppressed_signal={}",
                            tracee.vpid, signal, tracee.chain.suppressed_signal
                        ),
                    );
                    tracee.chain.suppressed_signal = signal;
                    signal = 0;
                }
            }
        }
    }

    tracee.as_ptracee.event4_proot.pending = false;
    signal
}

fn handle_syscall_stop(tracee: &mut Tracee, signal: &mut c_int, sysexit_necessary: bool) {
    let _ = sysexit_necessary;
    match tracee.seccomp {
        crate::tracee::SeccompState::Enabled => {
            if tracee.status == 0 {
                tracee.restart_how = crate::compat::PTRACE_SYSCALL as c_int;
                tracee.sysexit_pending = true;
            } else {
                tracee.restart_how = crate::compat::PTRACE_CONT as c_int;
                tracee.sysexit_pending = false;
            }
            handle_syscall_translation(tracee, signal);
        }
        crate::tracee::SeccompState::Disabled => {
            handle_syscall_translation(tracee, signal);
        }
        crate::tracee::SeccompState::Disabling => {
            tracee.seccomp = crate::tracee::SeccompState::Disabled;
            if tracee.status == 0 {
                tracee.status = 1;
            }
        }
    }
}

fn handle_syscall_translation(tracee: &mut Tracee, signal: &mut c_int) {
    if tracee.seccomp_already_handled_enter {
        note::verbose(tracee, 6, "skipping SIGTRAP for already handled sysenter");
        debug_assert_ne!(tracee.status, 0);
        debug_assert!(!unsafe { SECCOMP_AFTER_PTRACE_ENTER });
        tracee.seccomp_already_handled_enter = false;
        tracee.restart_how = crate::compat::PTRACE_SYSCALL as c_int;
        return;
    }

    let was_sysenter = tracee.status == 0;
    crate::syscall::translate_syscall(tracee);

    if !was_sysenter && tracee.pending_child {
        unsafe { crate::tracee::resolve_pending_child(tracee) };
    }

    if was_sysenter {
        tracee.skip_next_seccomp_signal =
            crate::sysnum::get_sysnum(tracee, RegVersion::Current) == crate::sysnum::PR_void;
    } else {
        tracee.skip_next_seccomp_signal = false;
    }

    if tracee.chain.suppressed_signal != 0
        && tracee.chain.syscalls.is_null()
        && !tracee.restore_original_regs_after_seccomp_event
    {
        *signal = tracee.chain.suppressed_signal;
        tracee.chain.suppressed_signal = 0;
        note::verbose(
            tracee,
            6,
            &format!("vpid {}: redelivering suppressed signal {}", tracee.vpid, *signal),
        );
    }

    if tracee.seccomp == crate::tracee::SeccompState::Disabling {
        tracee.restart_how = crate::compat::PTRACE_SYSCALL as c_int;
        tracee.seccomp = crate::tracee::SeccompState::Disabled;
    }
}

/// `seccomp_event_happens_after_enter_sigtrap()`.
pub fn seccomp_event_happens_after_enter_sigtrap() -> bool {
    !unsafe { SECCOMP_AFTER_PTRACE_ENTER }
}

/// `seccomp_ptrace_event_is_supported()`.
pub fn seccomp_ptrace_event_is_supported() -> bool {
    unsafe { SECCOMP_PTRACE_EVENT_SUPPORTED }
}

/// `restart_tracee()`: restart `tracee` with the specified `signal`.
pub fn restart_tracee(tracee: &mut Tracee, signal: c_int) -> bool {
    if tracee.as_ptracer.wait_pid != 0 || signal == -1 {
        return false;
    }

    debug_assert!(tracee.restart_how != 0);
    let status = unsafe {
        do_ptrace(
            tracee.restart_how as _,
            tracee.pid,
            std::ptr::null_mut(),
            signal as *mut c_void,
        )
    } as c_int;
    if status < 0 {
        return false;
    }

    tracee.last_restart_how = tracee.restart_how;
    tracee.restart_how = 0;
    tracee.running = true;
    tracee.regs_fetched_at_stop = false;
    true
}

#[allow(dead_code)]
fn keep_unused(_: &mut Tracee) {
    let _ = (peek_reg as fn(&Tracee, RegVersion, Reg) -> Word, Reg::Sysarg1, INTERNAL, WARNING);
}

/// The syscall number of a `SIGSYS` `siginfo_t`, read from the `_sifields._sigsys`
/// union: Android's `siginfo_t` only exposes a padding array for it.
fn siginfo_syscall(siginfo: &libc::siginfo_t) -> c_int {
    // `_sifields._sigsys._syscall`: 8 bytes into the union, after `_call_addr`.
    #[cfg(target_pointer_width = "64")]
    let offset = 24;
    #[cfg(target_pointer_width = "32")]
    let offset = 16;
    unsafe {
        *((siginfo as *const libc::siginfo_t as *const u8).add(offset) as *const c_int)
    }
}
