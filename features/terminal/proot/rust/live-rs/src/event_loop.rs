//! The live event-loop glue: [`EventLoopHooks`] over the tracee registry and
//! the real `waitpid(2)`/`ptrace(2)` calls.
//!
//! The loop itself, and every decision it takes, is the ported
//! `event_rs::event_loop()`; this type only answers its hooks with the live
//! process state, the way `tracee/event.c` does with the C's globals.

use crate::{restart_tracee, wait_any_tracee, LiveRegisterIo, LiveTracee};
use event_rs::port::{wifstopped, EventLoopHooks};
use reg_rs::{Arch, RegisterIo, Tracee as RegTracee};
use tracee_registry_rs::Tracees;

/// The live state [`LiveEventLoop`] runs on: the tracees, and the register
/// caches the C keeps on each of them.
#[derive(Default)]
pub struct LiveEventLoop {
    /// `tracees`: the list of tracees.
    pub tracees: Tracees,
    /// The architecture of the process, for the register I/O.
    pub arch: Option<Arch>,
    /// `tracee->_regs`: the register caches, by pid.
    regs: std::collections::HashMap<i32, RegTracee>,
    /// `EXEC_EVENT`'s PTRACE_GETEVENTMSG answer, by pid, when the event
    /// handler read it.
    pub exec_former_pid: std::collections::HashMap<i32, i64>,
    /// The tracee `waitpid()` returned in the last loop iteration, the C's
    /// `tracee` local.
    last_waited: Option<i32>,
}

impl LiveEventLoop {
    pub fn new(arch: Arch) -> Self {
        LiveEventLoop {
            arch: Some(arch),
            ..LiveEventLoop::default()
        }
    }

    /// The register cache of a tracee, created on first use.
    pub fn regs_of(&mut self, pid: i32) -> &mut RegTracee {
        let arch = self.arch.unwrap_or(Arch::X86_64);
        self.regs.entry(pid).or_insert_with(|| RegTracee::new(arch))
    }
}

impl EventLoopHooks for LiveEventLoop {
    fn free_terminated_tracees(&mut self) {
        self.tracees.free_terminated_tracees();
        let alive: Vec<i32> = self.tracees.iter().map(|tracee| tracee.pid).collect();
        self.regs.retain(|pid, _| alive.contains(pid));
    }

    fn shadow_pipes_reap(&mut self) {}

    fn shadow_pipes_held(&self) -> bool {
        true
    }

    fn shadow_pipes_set_timer(&mut self, _value: bool) {}

    fn wait_any_tracee(&mut self) -> Result<(i32, i32), i32> {
        let waited = wait_any_tracee();
        if let Ok((pid, _)) = waited {
            self.last_waited = Some(pid);
        }
        waited
    }

    fn get_or_create_tracee(&mut self, pid: i32) -> i32 {
        let current = self.last_waited;
        self.tracees
            .get_tracee(current, pid, true)
            .map(|tracee| tracee.pid)
            .unwrap_or(pid)
    }

    fn get_execve_tracee(&mut self, leader_pid: i32) -> i32 {
        let former_pid = self.exec_former_pid.get(&leader_pid).copied().unwrap_or(0);
        let pid = self.tracees.get_execve_tracee(leader_pid, former_pid);
        // The thread takes the leader's pid: move the register cache too.
        if pid != leader_pid {
            if let Some(regs) = self.regs.remove(&(former_pid as i32)) {
                self.regs.insert(pid, regs);
            }
            self.exec_former_pid.remove(&leader_pid);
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

    fn notify_extensions_new_status(&mut self, _pid: i32, _tracee_status: i32) -> bool {
        true
    }

    fn has_ptracer(&self, pid: i32) -> bool {
        self.tracees
            .iter()
            .find(|tracee| tracee.pid == pid)
            .map(|tracee| tracee.ptracer.is_some())
            .unwrap_or(false)
    }

    fn handle_ptracee_event(&mut self, _pid: i32, _tracee_status: i32) -> bool {
        // Emulating a guest ptracer needs the ptracee event context, which
        // lives with the tracee: the ported `event_rs::handle_ptracee_event()`
        // decides it, and this hook is the host's side, not yet wired.
        false
    }

    fn handle_tracee_event(&mut self, pid: i32, tracee_status: i32) -> i32 {
        let Some(arch) = self.arch else { return 0 };
        let regs = self.regs.get_mut(&pid);
        let _ = arch;
        // A terminated tracee leaves the loop, as the C's handle_tracee_event()
        // marks it: the registry part of it.
        if !wifstopped(tracee_status) {
            self.tracees.terminate_tracee(pid);
            return 0;
        }
        // Otherwise the signal is passed on as is: proot's own handling of
        // the event (syscall translation, seccomp, ptrace emulation) is the
        // ported event_rs::handle_tracee_event(), which needs the full
        // EventContext of the tracee.
        let _ = regs;
        ptrace_wait_rs::status::wstopsig(tracee_status)
    }

    fn restart_tracee(&mut self, pid: i32, signal: i32) {
        // The ported restart_tracee() decides when and how; this only
        // issues the ptrace(2) call it asks for.
        let mut issue = |how: i32, signal: i32| restart_tracee(pid, how, signal);
        let mut tracee = self
            .tracees
            .get_tracee(None, pid, false)
            .map(|tracee| event_rs::port::EventTracee {
                vpid: tracee.vpid as u64,
                restart_how: ptrace_rs::request::SYSCALL as i32,
                running: tracee.running,
                ..event_rs::port::EventTracee::new(tracee.vpid as u64)
            })
            .unwrap_or_else(|| event_rs::port::EventTracee::new(0));
        event_rs::port::restart_tracee(&mut tracee, signal, &mut issue);
        if let Some(entry) = self.tracees.get_tracee(None, pid, false) {
            entry.running = tracee.running;
        }
    }

    fn note_waitpid_error(&mut self) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_terminated_tracee_is_marked_and_freed() {
        let mut live = LiveEventLoop::new(Arch::Arm64);
        live.tracees.new_tracee(4242);
        // A status of a killed process: not stopped.
        let killed = libc::SIGKILL;
        assert_eq!(live.handle_tracee_event(4242, killed), 0);
        assert!(live.tracees.iter().next().unwrap().terminated);

        live.free_terminated_tracees();
        assert!(live.tracees.is_empty());
    }

    #[test]
    fn a_stopped_tracee_is_not_terminated() {
        let mut live = LiveEventLoop::new(Arch::Arm64);
        live.tracees.new_tracee(4243);
        // A stopped status: WIFSTOPPED, stop signal SIGTRAP.
        let stopped = (libc::SIGTRAP << 8) | 0x7f;
        assert_eq!(live.handle_tracee_event(4243, stopped), libc::SIGTRAP);
        assert!(!live.tracees.iter().next().unwrap().terminated);
    }
}
