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
    fn has_exe(&self) -> bool {
        false
    }
    fn is_enter_stage(&self) -> bool {
        true
    }
    fn fetch_regs_if_needed(&mut self) -> Result<(), i32> {
        Ok(())
    }
    fn chain(&mut self) -> &mut Chain {
        &mut self.chain
    }
    fn notify_extensions(&mut self, _event: ExtensionEvent) -> i32 {
        0
    }
    fn translate_syscall_enter(&mut self) -> i32 {
        0
    }
    fn translate_syscall_exit(&mut self) {}
    fn chain_next_syscall(&mut self) {}
    fn restart_current_syscall_as_chained(&mut self) -> i32 {
        0
    }
    fn restart_how(&self) -> i32 {
        0
    }
    fn set_restart_how(&mut self, _how: i32) {}
    fn status(&self) -> i32 {
        0
    }
    fn set_status(&mut self, _status: i32) {}
    fn set_sysexit_pending(&mut self, _pending: bool) {}
    fn set_restore_original_regs(&mut self, _restore: bool) {}
    fn set_voided_syscall_cancelled(&mut self, _cancelled: bool) {}
    fn print_current_regs(&mut self, _verbose_level: i32, _message: &str) {}
    fn is_32on64_mode(&self) -> bool {
        false
    }
    fn kernel_cancels_voided_syscall(&self) -> bool {
        false
    }
}

impl EventRuntime for NoopRuntime {
    fn resolve_pending_child(&mut self, _tracees: &mut Tracees, _pid: i32) {}
    fn new_child(
        &mut self,
        _tracees: &mut Tracees,
        _extensions: &mut ExtensionRegistry,
        _pid: i32,
        _clone_flags: u64,
    ) {
    }
    fn adopt_held_children(&mut self, _tracees: &mut Tracees) {}
    fn check_architecture(&mut self, _tracees: &mut Tracees, _pid: i32) {}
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
    ) -> i32 {
        0
    }
    fn note(&mut self, _pid: i32, _message: &str) {}
}
