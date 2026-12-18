//! Test doubles shared by the live layer's tests: a runtime that decides
//! nothing, so each test overrides only what it observes.

use chain_rs::Chain;
use extension_rs::ExtensionRegistry;
use syscall_rs::{ExtensionEvent, SyscallHost};
use tracee_registry_rs::Tracees;

/// The live tests share the process's children: they run one at a time, so
/// `waitpid(-1)` never reaps another one's child.
pub fn live_guard() -> std::sync::MutexGuard<'static, ()> {
    static LIVE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    LIVE.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

use crate::event_context::EventRuntime;

/// A runtime whose every answer is the C's "nothing happened": no exe, no
/// chained syscalls, no app-level operation.
#[derive(Default)]
pub struct NoopRuntime {
    chain: Chain,
}

impl SyscallHost for NoopRuntime {
    fn pid(&self) -> i32 {
        0
    }
    fn fetch_regs_if_needed(&mut self) -> Result<(), i32> {
        Ok(())
    }
    fn chain(&mut self) -> &mut Chain {
        &mut self.chain
    }
    fn notify_extensions(
        &mut self,
        _pid: i32,
        _event: ExtensionEvent,
        _tracee: &mut dyn syscall_rs::TraceeState,
        _regs: &mut dyn syscall_rs::SyscallRegs,
    ) -> i32 {
        0
    }
    fn translate_syscall_enter(
        &mut self,
        _pid: i32,
        _tracee: &mut dyn syscall_rs::TraceeState,
        _regs: &mut dyn syscall_rs::SyscallRegs,
    ) -> i32 {
        0
    }
    fn translate_syscall_exit(
        &mut self,
        _pid: i32,
        _tracee: &mut dyn syscall_rs::TraceeState,
        _regs: &mut dyn syscall_rs::SyscallRegs,
    ) {
    }
    fn chain_next_syscall(
        &mut self,
        _tracee: &mut dyn syscall_rs::TraceeState,
        _regs: &mut dyn syscall_rs::SyscallRegs,
    ) {
    }
    fn restart_current_syscall_as_chained(
        &mut self,
        _tracee: &mut dyn syscall_rs::TraceeState,
        _regs: &mut dyn syscall_rs::SyscallRegs,
    ) -> i32 {
        0
    }
    fn print_current_regs(&mut self, _verbose_level: i32, _message: &str) {}
    fn is_32on64_mode(&self) -> bool {
        false
    }
    fn kernel_cancels_voided_syscall(&self) -> bool {
        false
    }
}

impl EventRuntime for NoopRuntime {
    fn check_architecture(&mut self, _tracees: &mut Tracees, _pid: i32) {}
    fn child_attached(&mut self, _child: i32, _parent: i32, _clone_flags: Option<u64>) {}
    fn execve_done(&mut self, _pid: i32) {}
    fn tracee_freed(&mut self, _pid: i32) {}
    fn tracee_renamed(&mut self, _from: i32, _to: i32) {}
    fn handle_ptracee_event(
        &mut self,
        _tracees: &mut Tracees,
        _pid: i32,
        _tracee_status: i32,
    ) -> bool {
        false
    }
    fn handle_seccomp_event(
        &mut self,
        _tracees: &mut Tracees,
        _extensions: &mut ExtensionRegistry,
        _pid: i32,
        _tracee: &mut dyn syscall_rs::TraceeState,
        _regs: syscall_rs::regs::TraceeRegs<'_>,
    ) -> i32 {
        0
    }
    fn note(&mut self, _pid: i32, _message: &str) {}
}
