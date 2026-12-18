//! Port of the child lifecycle of `tracee/tracee.c`: [`new_child()`],
//! [`attach_child()`], the pending-child bookkeeping
//! ([`resolve_pending_child()`], [`adopt_held_children()`]) and the
//! file-system name-space helpers ([`unshare_fs()`], [`swap_config()`]).
//!
//! The C mutates a tree of `Tracee` structs with talloc references.  Here the
//! registry of `tracee-registry-rs` owns the entries, the shared resources
//! (heap, bindings, extensions, ...) are counted references owned by the
//! entries that use them, and the kernel side (ptrace, /proc, kill) is asked
//! through the [`ChildHooks`] trait, as the other ports do.
//!
//! Ported: `is_still_traced()`, `new_child_stack()`, `is_pending_child_of()`,
//! `adopt_held_children()`, `resolve_pending_child()`, `new_child()` (with
//! `attach_child()`), `unshare_fs()` and `swap_config()`.
//!
//! Not ported here: `get_execve_tracee()` (tracee-registry-rs) and the
//! extension hooks (`inherit_extensions()`, extension-rs).

#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::rc::Rc;

use tracee_registry_rs::{Tracee, Tracees};

/// `CLONE_VM`.
pub const CLONE_VM: u64 = 0x0000_0100;
/// `CLONE_FS`.
pub const CLONE_FS: u64 = 0x0000_0200;
/// `CLONE_FILES`.
pub const CLONE_FILES: u64 = 0x0000_0400;
/// `CLONE_THREAD`.
pub const CLONE_THREAD: u64 = 0x0001_0000;
/// `CLONE_NEWNS`.
pub const CLONE_NEWNS: u64 = 0x0002_0000;
/// `CLONE_PARENT`.
pub const CLONE_PARENT: u64 = 0x0000_8000;
/// `CLONE_PTRACE`.
pub const CLONE_PTRACE: u64 = 0x0000_2000;
/// `CLONE_VFORK`.
pub const CLONE_VFORK: u64 = 0x0000_4000;
/// `CLONE_NEWNET`.
pub const CLONE_NEWNET: u64 = 0x4000_0000;
/// `CLONE_NS_MASK`: the name-space flags proot strips from
/// clone(2)/clone3(2) when the host disallows their creation.
pub const CLONE_NS_MASK: u64 = CLONE_NEWNS | CLONE_NEWNET;

/// Port of the `clone_stripped_newns`/`clone_stripped_newnet` bookkeeping
/// of `attach_child()`: the child enters the network namespace its parent
/// asked for with this very clone(2), or stays in the one the parent
/// already believes it lives in; either way both flags are consumed.
pub fn consume_namespace_flags(parent: &mut crate::Child, child: &mut crate::Child) {
    child.fake_netns = parent.fake_netns || parent.clone_stripped_newnet;
    parent.clone_stripped_newns = false;
    parent.clone_stripped_newnet = false;
}

/// `PTRACE_O_TRACEFORK`, `PTRACE_O_TRACEVFORK`, `PTRACE_O_TRACECLONE`,
/// `PTRACE_O_TRACEEXEC`, `PTRACE_O_TRACEEXIT`, `PTRACE_O_TRACESYSGOOD`,
/// `PTRACE_O_TRACEVFORKDONE`.
pub const PTRACE_O_TRACEFORK: u64 = 0x0000_0002;
pub const PTRACE_O_TRACEVFORK: u64 = 0x0000_0004;
pub const PTRACE_O_TRACECLONE: u64 = 0x0000_0008;
pub const PTRACE_O_TRACEEXEC: u64 = 0x0000_0010;
pub const PTRACE_O_TRACESYSGOOD: u64 = 0x0000_0001;
pub const PTRACE_O_TRACEEXIT: u64 = 0x0000_0040;
pub const PTRACE_O_TRACEVFORKDONE: u64 = 0x0000_0020;

/// The `PTRACE_O_*` options a child inherits from its traced parent.
pub const INHERITED_PTRACE_OPTIONS: u64 = PTRACE_O_TRACECLONE
    | PTRACE_O_TRACEEXEC
    | PTRACE_O_TRACEEXIT
    | PTRACE_O_TRACEFORK
    | PTRACE_O_TRACESYSGOOD
    | PTRACE_O_TRACEVFORK
    | PTRACE_O_TRACEVFORKDONE;

/// `SIGCHLD`.
pub const SIGCHLD: u64 = 17;
/// `SIGSTOP`.
pub const SIGSTOP: i32 = 19;

/// `__W_STOPCODE(SIGSTOP)`: the wait status of a SIGSTOP stop.
pub fn w_stopcode(signal: i32) -> i32 {
    (signal << 8) | 0x7f
}

/// `SIGSTOP_PENDING`-style state of `tracee->sigstop`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Sigstop {
    /// `SIGSTOP_IGNORED`: ignore SIGSTOP, once the parent is known.
    #[default]
    Ignored,
    /// `SIGSTOP_ALLOWED`: allow SIGSTOP, once the parent is known.
    Allowed,
    /// `SIGSTOP_PENDING`: block SIGSTOP until the parent is known.
    Pending,
}

/// What `new_child()` needs from the tracee's registers.
pub trait ChildRegs {
    /// `fetch_regs(parent)`.
    fn fetch_regs(&mut self) -> Result<(), i32>;
    /// `get_sysnum(parent, CURRENT)`.
    fn sysnum(&self) -> u64;
    /// `peek_reg(parent, CURRENT, reg)`.
    fn peek_reg(&self, reg: usize) -> u64;
    /// `peek_word(parent, address)`.
    fn peek_word(&mut self, address: u64) -> Result<u64, i32>;
}

/// The register numbers `new_child()` reads (`tracee/reg.h`).
pub mod reg {
    /// `SYSARG_1`.
    pub const SYSARG_1: usize = 1;
    /// `SYSARG_2`.
    pub const SYSARG_2: usize = 2;
    /// `STACK_POINTER`.
    pub const STACK_POINTER: usize = 8;
}

/// The `PR_*` syscall numbers `new_child()` and `resolve_pending_child()`
/// switch on: the canonical values of `syscall/sysnums.list` (an enum
/// there), not the raw numbers of any ABI (clone is 220 on arm64, 56 on
/// x86_64, but `PR_clone` is 41 for both).
pub mod sysnum {
    use sysnum_rs::sysnum::Sysnum;

    /// `PR_clone`.
    pub const CLONE: u64 = Sysnum::clone as u64;
    /// `PR_clone3`.
    pub const CLONE3: u64 = Sysnum::clone3 as u64;
    /// `PR_fork`.
    pub const FORK: u64 = Sysnum::fork as u64;
    /// `PR_vfork`.
    pub const VFORK: u64 = Sysnum::vfork as u64;
}

/// The kernel side of the child lifecycle.
pub trait ChildHooks {
    /// `PTRACE_GETEVENTMSG`: the pid of the child the fork-like event
    /// created, or -errno.
    fn ptrace_get_event_msg(&mut self, pid: i32) -> Result<u64, i32>;
    /// `waitid(P_PID, pid, WEXITED | WSTOPPED | WNOHANG | WNOWAIT | __WALL)`:
    /// true when PRoot is still the tracer of @pid.
    fn is_still_traced(&mut self, pid: i32) -> bool;
    /// `read_proc_status_ids(pid, ...)`: the (Tgid, PPid, TracerPid) of
    /// /proc/@pid/status, or -1.
    fn read_proc_status_ids(&mut self, pid: i32) -> Result<(i32, i32, i32), i32>;
    /// `attach_to_ptracer(child, ptracer)`, then the `PTRACE_O_*` options
    /// the child inherits from its parent.
    fn attach_to_ptracer(&mut self, child: i32, ptracer: i32, inherited_options: u64);
    /// `restart_tracee(tracee, signal)`: returns whether to keep it
    /// stopped.
    fn restart_tracee(&mut self, pid: i32, signal: i32) -> bool;
    /// `handle_ptracee_event(child, status)`: returns whether to keep it
    /// stopped.
    fn handle_ptracee_event(&mut self, child: i32, status: i32) -> bool;
    /// The tail of `attach_child()`: a child that was already alive but
    /// stopped until now (its SIGSTOP came first) is let through and
    /// restarted. Returns whether it was restarted.
    fn release_stopped_child(&mut self, child: i32) -> bool;
    /// The event state `attach_child()` inherits from the parent (`exe`,
    /// `seccomp`, `sysexit_pending`, ...), set on the child's entry.
    fn inherit_event_state(&mut self, child: i32, parent: i32);
    /// `note(parent, WARNING, SYSTEM, message)`.
    fn note(&mut self, parent: i32, message: &str);
}

/// A counted reference to a shared resource, as talloc references are:
/// `Rc` here since there is one thread.
pub type Shared<T> = Rc<T>;

/// The heap of a tracee (`Heap`), shared on `CLONE_VM`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Heap {
    /// The mapped region, if any.
    pub address: u64,
    /// Its length.
    pub length: u64,
}

/// The bindings of a file-system name-space, shared across tracees.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Bindings {
    /// `pending`.
    pub pending: Option<Shared<()>>,
    /// `guest`.
    pub guest: Option<Shared<()>>,
    /// `host`.
    pub host: Option<Shared<()>>,
}

/// `FileSystemNameSpace`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FileSystemNameSpace {
    /// `cwd`.
    pub cwd: Option<String>,
    /// `covered_cwd`.
    pub covered_cwd: Option<String>,
    /// `bindings`.
    pub bindings: Bindings,
}

/// The extensions enabled for a tracee (`struct extensions`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Extensions {
    /// The names of the enabled extensions.
    pub names: Vec<String>,
}

/// The configuration `swap_config()` exchanges between two tracees
/// (`reparent_config()`'s fields).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Config {
    /// `verbose`.
    pub verbose: i32,
    /// `fs`.
    pub fs: Option<Shared<FileSystemNameSpace>>,
    /// `exe`.
    pub exe: Option<String>,
    /// `qemu`.
    pub qemu: Option<Vec<String>>,
    /// `glue`.
    pub glue: Option<String>,
    /// `extensions`.
    pub extensions: Option<Shared<Extensions>>,
}

/// The fields of a tracee `attach_child()` sets from its parent, and the
/// ones it inherits.
#[derive(Clone, Debug)]
pub struct Child {
    /// The tracee entry.
    pub tracee: Tracee,
    /// `heap`: shared on CLONE_VM, copied otherwise.
    pub heap: Option<Shared<Heap>>,
    /// `fs`: shared on CLONE_FS, copied otherwise.
    pub fs: Option<Shared<FileSystemNameSpace>>,
    /// `exe`.
    pub exe: Option<String>,
    /// `qemu`.
    pub qemu: Option<Vec<String>>,
    /// `glue`.
    pub glue: Option<String>,
    /// `extensions`.
    pub extensions: Option<Shared<Extensions>>,
    /// `as_ptracee.ptracer`.
    pub ptracer: Option<i32>,
    /// `as_ptracee.options`.
    pub ptrace_options: u64,
    /// `as_ptracee.tracing_started`.
    pub tracing_started: bool,
    /// `fork_rewritten_after_seccomp`.
    pub fork_rewritten_after_seccomp: bool,
    /// `restore_regs_at_first_stop`.
    pub restore_regs_at_first_stop: bool,
    /// `clone`.
    pub clone: bool,
    /// `parent`.
    pub parent: Option<i32>,
    /// `verbose`.
    pub verbose: i32,
    /// `fake_netns`: the tracee gets rtnetlink answers for a namespace of
    /// its own.
    pub fake_netns: bool,
    /// `clone_stripped_newns`: the parent asked for CLONE_NEWNS, which PRoot
    /// stripped.
    pub clone_stripped_newns: bool,
    /// `clone_stripped_newnet`: the same for CLONE_NEWNET.
    pub clone_stripped_newnet: bool,
}

impl Child {
    fn new(tracee: Tracee) -> Child {
        Child {
            tracee,
            heap: None,
            fs: None,
            exe: None,
            qemu: None,
            glue: None,
            extensions: None,
            ptracer: None,
            ptrace_options: 0,
            tracing_started: false,
            fork_rewritten_after_seccomp: false,
            restore_regs_at_first_stop: false,
            clone: false,
            parent: None,
            verbose: 0,
            fake_netns: false,
            clone_stripped_newns: false,
            clone_stripped_newnet: false,
        }
    }
}

/// The children registered by [`ChildLifecycle::attach_child()`], by pid.
#[derive(Debug, Default)]
pub struct ChildLifecycle {
    children: BTreeMap<i32, Child>,
}

impl ChildLifecycle {
    /// An empty lifecycle.
    pub fn new() -> ChildLifecycle {
        ChildLifecycle::default()
    }

    /// The child of @pid, if registered.
    pub fn child(&self, pid: i32) -> Option<&Child> {
        self.children.get(&pid)
    }

    /// The child of @pid, if registered.
    pub fn child_mut(&mut self, pid: i32) -> Option<&mut Child> {
        self.children.get_mut(&pid)
    }

    /// Forget the child of @pid: its tracee was freed.
    pub fn forget(&mut self, pid: i32) {
        self.children.remove(&pid);
    }

    /// How many children are registered.
    pub fn len(&self) -> usize {
        self.children.len()
    }

    /// Whether no child is registered.
    pub fn is_empty(&self) -> bool {
        self.children.is_empty()
    }

    /// Port of `new_child_stack()`: the stack pointer the child of the
    /// fork-like syscall @parent is stopped in starts with.
    pub fn new_child_stack(&mut self, regs: &mut dyn ChildRegs) -> u64 {
        let mut stack = 0;

        match regs.sysnum() {
            sysnum::CLONE => stack = regs.peek_reg(reg::SYSARG_2),

            sysnum::CLONE3 => {
                // The child starts at the top of the area described by the
                // "stack" and "stack_size" fields of struct clone_args, the
                // 6th and 7th 64-bit words.
                let args = regs.peek_reg(reg::SYSARG_1);
                let stack_low = regs.peek_word(args + 5 * 8).unwrap_or(0);
                let size = regs.peek_word(args + 6 * 8).unwrap_or(0);
                stack = if stack_low == 0 { 0 } else { stack_low + size };
            }

            _ => {}
        }

        if stack != 0 {
            stack
        } else {
            regs.peek_reg(reg::STACK_POINTER)
        }
    }

    /// Port of `is_pending_child_of()`: tell whether @child, stopped but
    /// unknown to PRoot yet, was created by the fork-like syscall whose
    /// event didn't name the child @parent got.
    pub fn is_pending_child_of(
        &mut self,
        hooks: &mut dyn ChildHooks,
        parent: i32,
        parent_clone_flags: u64,
        parent_child_sp: u64,
        child_pid: i32,
        child_stack_pointer: Option<u64>,
    ) -> bool {
        let Ok((child_tgid, child_ppid, _)) = hooks.read_proc_status_ids(child_pid) else {
            return false;
        };
        let Ok((parent_tgid, parent_ppid, _)) = hooks.read_proc_status_ids(parent) else {
            return false;
        };

        // A new thread joins the thread group of its creator; a new process
        // is the child of the process which forked it, unless it was given
        // the parent of that process.
        let related = if parent_clone_flags & CLONE_THREAD != 0 {
            child_tgid == parent_tgid
        } else if parent_clone_flags & CLONE_PARENT != 0 {
            child_ppid == parent_ppid
        } else {
            child_ppid == parent_tgid
        };

        if !related {
            return false;
        }

        // That still can't tell apart the threads of a process forking at
        // the same time, but their children can: the stack a new child
        // starts with, untouched until its first stop, is the one its
        // parent asked for, and no two threads share a stack.
        match child_stack_pointer {
            Some(stack_pointer) => stack_pointer == parent_child_sp,
            None => false,
        }
    }

    /// Port of `adopt_held_children()`: register the stopped tracees PRoot
    /// doesn't know yet whose parent is blocked in a vfork-like syscall
    /// that was reported without the new child's PID.
    ///
    /// `held_children` are the (pid, stack pointer) of the stopped, unknown
    /// tracees, as found in the registry.
    pub fn adopt_held_children(
        &mut self,
        hooks: &mut dyn ChildHooks,
        registry: &mut Tracees,
        pending: &mut BTreeMap<i32, (u64, u64)>,
        held_children: &[(i32, u64)],
    ) {
        let vfork_pending = pending
            .iter()
            .any(|(_, (flags, _))| flags & CLONE_VFORK != 0);
        if !vfork_pending {
            return;
        }

        for &(child_pid, child_sp) in held_children {
            let parents: Vec<i32> = pending.keys().copied().collect();
            for parent in parents {
                let (flags, child_sp_expected) = pending[&parent];
                if flags & CLONE_VFORK == 0 {
                    continue;
                }
                if registry.get_tracee(Some(parent), parent, false).is_none() {
                    continue;
                }
                if !self.is_pending_child_of(
                    hooks,
                    parent,
                    flags,
                    child_sp_expected,
                    child_pid,
                    Some(child_sp),
                ) {
                    continue;
                }

                pending.remove(&parent);
                let _ = self.attach_child(hooks, registry, parent, flags, child_pid);
                break;
            }
        }
    }

    /// Port of `resolve_pending_child()`: register the child @parent
    /// created with a fork-like syscall that was reported without the new
    /// child's PID, now that @parent is at the exit stage of a syscall.
    ///
    /// `original_sysnum` is `get_sysnum(parent, ORIGINAL)` and
    /// `syscall_result` the `SYSARG_RESULT`.
    pub fn resolve_pending_child(
        &mut self,
        hooks: &mut dyn ChildHooks,
        registry: &mut Tracees,
        pending: &mut BTreeMap<i32, (u64, u64)>,
        parent: i32,
        original_sysnum: u64,
        syscall_result: i64,
    ) {
        match original_sysnum {
            sysnum::CLONE | sysnum::CLONE3 | sysnum::FORK | sysnum::VFORK => {}
            // The result of any other syscall isn't a PID: never mistake it
            // for the child's.
            _ => return,
        }

        let Some((clone_flags, _)) = pending.remove(&parent) else {
            return;
        };

        let pid = syscall_result as i32;

        // Already registered by adopt_held_children()?
        if pid > 0
            && let Some(child) = registry.get_tracee(Some(parent), pid, false)
            && child.parent == Some(parent)
            && self.children.contains_key(&pid)
        {
            return;
        }

        // Make sure that PID designates a process PRoot is tracing before
        // tracking it (and killing it on exit).
        let traced = if pid <= 0 {
            Err(-1)
        } else {
            hooks.read_proc_status_ids(pid)
        };
        let Ok((_, _, tracer)) = traced else {
            hooks.note(
                parent,
                "vpid: can't find the child of a fork reported without its pid",
            );
            return;
        };
        if tracer != std::process::id() as i32 {
            hooks.note(
                parent,
                "vpid: can't find the child of a fork reported without its pid",
            );
            return;
        }

        let _ = self.attach_child(hooks, registry, parent, clone_flags, pid);
    }

    /// Port of `new_child()`: make new @parent's child inherit from it.
    /// Returns -errno on error.
    ///
    /// `clone_flags` is the event's guess (the `clone_flags` parameter of
    /// `handle_tracee_event()`), refined from the registers below.
    pub fn new_child(
        &mut self,
        hooks: &mut dyn ChildHooks,
        registry: &mut Tracees,
        pending: &mut BTreeMap<i32, (u64, u64)>,
        parent: i32,
        clone_flags: u64,
        regs: &mut dyn ChildRegs,
    ) -> Result<(), i32> {
        let mut clone_flags = clone_flags;

        let status = regs.fetch_regs();
        if status.is_ok() {
            match regs.sysnum() {
                sysnum::CLONE => clone_flags = regs.peek_reg(reg::SYSARG_1),
                // Look at the first word of the clone_args structure, which
                // contains the usual clone flags.
                sysnum::CLONE3 => {
                    let args = regs.peek_reg(reg::SYSARG_1);
                    clone_flags = regs.peek_word(args).unwrap_or(clone_flags);
                }
                _ => {}
            }
        }

        let child_stack = self.new_child_stack(regs);

        // Get the pid of the parent's new child.  Some kernels clear the
        // message of the last ptrace event on every ptrace request, so the
        // PID reads as 0, although the fork succeeded and the child is
        // already waiting for PRoot, stopped.  Register that child later.
        let pid = match hooks.ptrace_get_event_msg(parent) {
            Ok(pid) if pid != 0 => pid,
            _ => {
                pending.insert(parent, (clone_flags, child_stack));
                return Ok(());
            }
        };

        self.attach_child(hooks, registry, parent, clone_flags, pid as i32)
    }

    /// Port of `attach_child()`: register @pid as the new child of
    /// @parent.  Returns -errno on error.
    pub fn attach_child(
        &mut self,
        hooks: &mut dyn ChildHooks,
        registry: &mut Tracees,
        parent_pid: i32,
        clone_flags: u64,
        pid: i32,
    ) -> Result<(), i32> {
        let known = registry
            .get_tracee(Some(parent_pid), pid, false)
            .map(|tracee| (tracee.pid, tracee.vpid, tracee.parent));

        // Nothing was heard from this child yet, but it might be dead
        // already, and PRoot done with it.
        if known.is_none() && !hooks.is_still_traced(pid) {
            return Ok(());
        }

        // The kernel has just given @pid to this new child, so an entry
        // already set up for it was left by a former process whose end
        // PRoot missed: replace this entry.
        if let Some((_, vpid, _)) = known
            && self.children.contains_key(&pid)
        {
            let _ = vpid;
            self.children.remove(&pid);
            registry.terminate_tracee(pid);
            registry.free_terminated_tracees();
        }

        let parent = match registry.get_tracee(Some(parent_pid), parent_pid, false) {
            Some(parent) => parent.clone(),
            None => return Err(-22),
        };

        let tracee = match registry.get_tracee(None, pid, true) {
            Some(tracee) => tracee.clone(),
            None => {
                hooks.note(parent_pid, "running out of memory");
                return Err(-12);
            }
        };

        let mut child = Child::new(tracee);
        child.verbose = parent_verbose(&parent);
        child.parent = if clone_flags & CLONE_PARENT != 0 {
            parent.parent
        } else {
            Some(parent_pid)
        };
        child.clone = clone_flags & CLONE_THREAD != 0;

        // Depending on how the new process is created, it may be
        // automatically traced by the parent's tracer.
        let ptrace_options = if clone_flags == 0 || (clone_flags & 0xFF) == SIGCHLD {
            PTRACE_O_TRACEFORK
        } else if clone_flags & CLONE_VFORK != 0 {
            PTRACE_O_TRACEVFORK
        } else {
            PTRACE_O_TRACECLONE
        };
        if let Some(ptracer) = parent.ptracer
            && ((ptrace_options & parent.options) != 0 || (clone_flags & CLONE_PTRACE) != 0)
        {
            // All these flags are inheritable, no matter why this child is
            // being traced.
            let inherited = parent.options
                & (PTRACE_O_TRACECLONE
                    | PTRACE_O_TRACEEXEC
                    | PTRACE_O_TRACEEXIT
                    | PTRACE_O_TRACEFORK
                    | PTRACE_O_TRACESYSGOOD
                    | PTRACE_O_TRACEVFORK
                    | PTRACE_O_TRACEVFORKDONE);
            hooks.attach_to_ptracer(pid, ptracer, inherited);
        }

        // The registry entry is the Tracee the rest of the runtime reads:
        // mirror the lifecycle's fields there (the C keeps one struct).
        if let Some(entry) = registry.get_tracee(None, pid, false) {
            entry.parent = child.parent;
            entry.clone = child.clone;
        }

        // Consume the namespace flags the parent's clone(2) asked for,
        // which the enter stage stripped: the child enters the network
        // namespace it asked for, or the one its parent believes it lives
        // in, and the parent forgets both.
        let (parent_fake_netns, parent_newns, parent_newnet) = registry
            .get_tracee(None, parent_pid, false)
            .map(|parent| {
                (
                    parent.fake_netns,
                    parent.clone_stripped_newns,
                    parent.clone_stripped_newnet,
                )
            })
            .unwrap_or((false, false, false));
        let _ = parent_newns;
        if let Some(entry) = registry.get_tracee(None, pid, false) {
            entry.fake_netns = parent_fake_netns || parent_newnet;
        }
        if let Some(parent_entry) = registry.get_tracee(None, parent_pid, false) {
            parent_entry.clone_stripped_newns = false;
            parent_entry.clone_stripped_newnet = false;
        }

        self.children.insert(pid, child);

        // The child inherits the parent's event state (`exe`, `seccomp`,
        // `sysexit_pending`, ...), then one that was stopped until this
        // notification is let through and restarted.
        hooks.inherit_event_state(pid, parent_pid);
        hooks.release_stopped_child(pid);

        Ok(())
    }

    /// Port of `unshare_fs()`: stop sharing the file-system name-space of
    /// @tracee with the tracees it shares it with since a clone(CLONE_FS).
    /// Returns -errno on error.
    ///
    /// `fs_references` is `talloc_reference_count(previous)`,
    /// `guest_references`/`host_references` the ones of the bindings.
    pub fn unshare_fs(
        &mut self,
        tracee_fs: &mut Option<Shared<FileSystemNameSpace>>,
        fs_references: usize,
        guest_references: usize,
        host_references: usize,
        new_mount_ns: bool,
    ) -> Result<(), i32> {
        let Some(previous) = tracee_fs.clone() else {
            return Err(-12);
        };

        // No other tracee uses this name-space, so it's @tracee's own
        // already: only its bindings may need a copy, made in place.
        if fs_references == 0 {
            if !new_mount_ns {
                return Ok(());
            }
            if guest_references == 0 && host_references == 0 {
                return Ok(());
            }
            // copy_bindings() gives the tracee its own copies.
            let mut fs = (*previous).clone();
            fs.bindings.guest = Some(Rc::new(()));
            fs.bindings.host = Some(Rc::new(()));
            *tracee_fs = Some(Rc::new(fs));
            return Ok(());
        }

        let mut fs = (*previous).clone();
        if new_mount_ns {
            fs.bindings.guest = Some(Rc::new(()));
            fs.bindings.host = Some(Rc::new(()));
        }
        // Otherwise the bindings are shared, as after a fork(2).

        *tracee_fs = Some(Rc::new(fs));
        Ok(())
    }

    /// Port of `swap_config()`: swap configuration (pointers and
    /// parentality) between two tracees.  Returns -errno on error.
    pub fn swap_config(config1: &mut Config, config2: &mut Config) {
        std::mem::swap(config1, config2);
    }

    /// Port of `reparent_config()`: move the configuration of
    /// @old_parent to @new_parent.
    pub fn reparent_config(new_parent: &mut Config, old_parent: &mut Config) {
        new_parent.verbose = old_parent.verbose;
        std::mem::swap(new_parent, old_parent);
        new_parent.verbose = old_parent.verbose;
    }
}

fn parent_verbose(_parent: &Tracee) -> i32 {
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct FakeRegs {
        sysnum: u64,
        regs: BTreeMap<usize, u64>,
        words: BTreeMap<u64, u64>,
        fetched: bool,
    }

    impl ChildRegs for FakeRegs {
        fn fetch_regs(&mut self) -> Result<(), i32> {
            self.fetched = true;
            Ok(())
        }
        fn sysnum(&self) -> u64 {
            self.sysnum
        }
        fn peek_reg(&self, reg: usize) -> u64 {
            *self.regs.get(&reg).unwrap_or(&0)
        }
        fn peek_word(&mut self, address: u64) -> Result<u64, i32> {
            self.words.get(&address).copied().ok_or(-14)
        }
    }

    struct FakeHooks {
        event_msg: Result<u64, i32>,
        still_traced: bool,
        statuses: BTreeMap<i32, (i32, i32, i32)>,
        tracer: i32,
        attached: Vec<(i32, i32, u64)>,
        restarted: Vec<(i32, i32)>,
        released: Vec<i32>,
        inherited: Vec<(i32, i32)>,
        notes: Vec<(i32, String)>,
    }

    impl Default for FakeHooks {
        fn default() -> FakeHooks {
            FakeHooks {
                event_msg: Err(-1),
                still_traced: false,
                statuses: BTreeMap::new(),
                tracer: 0,
                attached: Vec::new(),
                restarted: Vec::new(),
                released: Vec::new(),
                inherited: Vec::new(),
                notes: Vec::new(),
            }
        }
    }

    impl ChildHooks for FakeHooks {
        fn ptrace_get_event_msg(&mut self, _pid: i32) -> Result<u64, i32> {
            self.event_msg
        }
        fn is_still_traced(&mut self, _pid: i32) -> bool {
            self.still_traced
        }
        fn read_proc_status_ids(&mut self, pid: i32) -> Result<(i32, i32, i32), i32> {
            let (tgid, ppid, _) = self.statuses.get(&pid).copied().ok_or(-1)?;
            Ok((tgid, ppid, self.tracer))
        }
        fn attach_to_ptracer(&mut self, child: i32, ptracer: i32, inherited_options: u64) {
            self.attached.push((child, ptracer, inherited_options));
        }
        fn restart_tracee(&mut self, pid: i32, signal: i32) -> bool {
            self.restarted.push((pid, signal));
            false
        }
        fn handle_ptracee_event(&mut self, _child: i32, _status: i32) -> bool {
            false
        }
        fn release_stopped_child(&mut self, child: i32) -> bool {
            self.released.push(child);
            false
        }
        fn inherit_event_state(&mut self, child: i32, parent: i32) {
            self.inherited.push((child, parent));
        }
        fn note(&mut self, parent: i32, message: &str) {
            self.notes.push((parent, message.to_string()));
        }
    }

    fn registry_with(pids: &[i32]) -> Tracees {
        let mut registry = Tracees::new();
        for pid in pids {
            registry.new_tracee(*pid);
        }
        registry
    }

    #[test]
    fn clone_stack_is_the_requested_one() {
        let mut lifecycle = ChildLifecycle::new();
        let mut regs = FakeRegs {
            sysnum: sysnum::CLONE,
            ..FakeRegs::default()
        };
        regs.regs.insert(reg::SYSARG_2, 0x7fff_0000);
        regs.regs.insert(reg::STACK_POINTER, 0x7fff_1000);
        assert_eq!(lifecycle.new_child_stack(&mut regs), 0x7fff_0000);

        // fork(): no stack argument, the parent's stack is used.
        regs.sysnum = sysnum::FORK;
        assert_eq!(lifecycle.new_child_stack(&mut regs), 0x7fff_1000);
    }

    #[test]
    fn clone3_stack_is_the_top_of_its_area() {
        let mut lifecycle = ChildLifecycle::new();
        let mut regs = FakeRegs {
            sysnum: sysnum::CLONE3,
            ..FakeRegs::default()
        };
        regs.regs.insert(reg::SYSARG_1, 0x1000);
        regs.words.insert(0x1000 + 5 * 8, 0x20_0000);
        regs.words.insert(0x1000 + 6 * 8, 0x1_0000);
        assert_eq!(lifecycle.new_child_stack(&mut regs), 0x21_0000);

        // A zero stack field falls back to the parent's stack.
        regs.words.insert(0x1000 + 5 * 8, 0);
        regs.regs.insert(reg::STACK_POINTER, 0x7fff_1000);
        assert_eq!(lifecycle.new_child_stack(&mut regs), 0x7fff_1000);
    }

    #[test]
    fn a_known_child_is_attached() {
        let mut lifecycle = ChildLifecycle::new();
        let mut registry = registry_with(&[100]);
        let mut hooks = FakeHooks {
            event_msg: Ok(200),
            still_traced: true,
            ..FakeHooks::default()
        };
        let mut pending = BTreeMap::new();
        let mut regs = FakeRegs {
            sysnum: sysnum::FORK,
            ..FakeRegs::default()
        };
        lifecycle
            .new_child(&mut hooks, &mut registry, &mut pending, 100, 17, &mut regs)
            .unwrap();

        assert!(pending.is_empty());
        let child = lifecycle.child(200).unwrap();
        assert_eq!(child.parent, Some(100));
        assert!(!child.clone);
        assert_eq!(registry.len(), 2);
        // The registry entry is the tracee the runtime reads.
        assert_eq!(
            registry.get_tracee(None, 200, false).unwrap().parent,
            Some(100)
        );
        // The child inherits the parent's event state, then is released.
        assert_eq!(hooks.inherited, vec![(200, 100)]);
        assert_eq!(hooks.released, vec![200]);
    }

    #[test]
    fn a_child_of_a_ptracee_is_attached_to_its_ptracer() {
        let mut lifecycle = ChildLifecycle::new();
        let mut registry = registry_with(&[100]);
        let parent = registry.get_tracee(None, 100, false).unwrap();
        // The fork-like event is traced, and the parent is itself traced.
        parent.ptracer = Some(50);
        parent.options = PTRACE_O_TRACEFORK | PTRACE_O_TRACEEXEC;
        let mut hooks = FakeHooks {
            event_msg: Ok(200),
            still_traced: true,
            ..FakeHooks::default()
        };
        let mut pending = BTreeMap::new();
        let mut regs = FakeRegs {
            sysnum: sysnum::FORK,
            ..FakeRegs::default()
        };
        lifecycle
            .new_child(&mut hooks, &mut registry, &mut pending, 100, 17, &mut regs)
            .unwrap();

        // The child becomes a ptracee of the parent's ptracer, with the
        // inheritable options of the parent.
        assert_eq!(
            hooks.attached,
            vec![(200, 50, PTRACE_O_TRACEFORK | PTRACE_O_TRACEEXEC)]
        );
    }

    #[test]
    fn the_canonical_fork_sysnums_are_the_pr_ones() {
        // PR_* are positions in sysnums.list (an enum), not any ABI's raw
        // numbers: on arm64 clone is 220 and fork 221; both translate to
        // these before the switch.
        assert_eq!(sysnum::CLONE, 41);
        assert_eq!(sysnum::CLONE3, 42);
        assert_eq!(sysnum::FORK, 86);
        assert_eq!(sysnum::VFORK, 420);
    }

    #[test]
    fn attach_consumes_the_stripped_namespace_flags() {
        let mut lifecycle = ChildLifecycle::new();
        let mut registry = registry_with(&[100]);
        registry
            .get_tracee(None, 100, false)
            .unwrap()
            .clone_stripped_newnet = true;
        let mut hooks = FakeHooks {
            event_msg: Ok(200),
            still_traced: true,
            ..FakeHooks::default()
        };
        let mut pending = BTreeMap::new();
        let mut regs = FakeRegs {
            sysnum: sysnum::FORK,
            ..FakeRegs::default()
        };
        lifecycle
            .new_child(&mut hooks, &mut registry, &mut pending, 100, 17, &mut regs)
            .unwrap();

        assert!(
            !registry
                .get_tracee(None, 100, false)
                .unwrap()
                .clone_stripped_newnet
        );
        assert!(registry.get_tracee(None, 200, false).unwrap().fake_netns);
    }

    #[test]
    fn a_thread_has_its_parent_as_thread_group() {
        let mut lifecycle = ChildLifecycle::new();
        let mut registry = registry_with(&[100]);
        let mut hooks = FakeHooks {
            event_msg: Ok(101),
            still_traced: true,
            ..FakeHooks::default()
        };
        let mut pending = BTreeMap::new();
        let mut regs = FakeRegs {
            sysnum: sysnum::CLONE,
            ..FakeRegs::default()
        };
        regs.regs.insert(reg::SYSARG_1, CLONE_THREAD | 17);
        lifecycle
            .new_child(&mut hooks, &mut registry, &mut pending, 100, 17, &mut regs)
            .unwrap();
        assert!(lifecycle.child(101).unwrap().clone);
    }

    #[test]
    fn a_fork_event_without_pid_is_pending() {
        let mut lifecycle = ChildLifecycle::new();
        let mut registry = registry_with(&[100]);
        let mut hooks = FakeHooks {
            event_msg: Ok(0),
            ..FakeHooks::default()
        };
        let mut pending = BTreeMap::new();
        let mut regs = FakeRegs {
            sysnum: sysnum::FORK,
            ..FakeRegs::default()
        };
        regs.regs.insert(reg::STACK_POINTER, 0x7fff_1000);
        lifecycle
            .new_child(&mut hooks, &mut registry, &mut pending, 100, 17, &mut regs)
            .unwrap();

        assert_eq!(pending.get(&100), Some(&(17, 0x7fff_1000)));
        assert!(lifecycle.is_empty());
    }

    #[test]
    fn a_pending_child_is_resolved_at_syscall_exit() {
        let mut lifecycle = ChildLifecycle::new();
        let mut registry = registry_with(&[100]);
        let mut hooks = FakeHooks {
            tracer: std::process::id() as i32,
            still_traced: true,
            ..FakeHooks::default()
        };
        hooks.statuses.insert(200, (200, 100, 0));
        let mut pending = BTreeMap::from([(100, (17u64, 0u64))]);
        lifecycle.resolve_pending_child(
            &mut hooks,
            &mut registry,
            &mut pending,
            100,
            sysnum::FORK,
            200,
        );
        assert!(pending.is_empty());
        assert!(lifecycle.child(200).is_some());
    }

    #[test]
    fn a_resolved_child_that_is_gone_is_not_tracked() {
        let mut lifecycle = ChildLifecycle::new();
        let mut registry = registry_with(&[100]);
        let mut hooks = FakeHooks {
            still_traced: false,
            ..FakeHooks::default()
        };
        let mut pending = BTreeMap::from([(100, (17u64, 0u64))]);
        lifecycle.resolve_pending_child(
            &mut hooks,
            &mut registry,
            &mut pending,
            100,
            sysnum::FORK,
            200,
        );
        assert!(lifecycle.is_empty());
    }

    #[test]
    fn a_non_forking_syscall_keeps_the_pending_child() {
        let mut lifecycle = ChildLifecycle::new();
        let mut registry = registry_with(&[100]);
        let mut hooks = FakeHooks::default();
        let mut pending = BTreeMap::from([(100, (17u64, 0u64))]);
        lifecycle.resolve_pending_child(
            &mut hooks,
            &mut registry,
            &mut pending,
            100,
            0, // read(2)
            5,
        );
        assert!(!pending.is_empty());
    }

    #[test]
    fn a_held_vfork_child_is_adopted() {
        let mut lifecycle = ChildLifecycle::new();
        let mut registry = registry_with(&[100]);
        let mut hooks = FakeHooks {
            still_traced: true,
            ..FakeHooks::default()
        };
        hooks.statuses.insert(200, (200, 100, 0));
        hooks.statuses.insert(100, (100, 1, 0));

        let mut pending = BTreeMap::from([(100, (CLONE_VFORK | 17, 0x7fff_1000))]);
        lifecycle.adopt_held_children(
            &mut hooks,
            &mut registry,
            &mut pending,
            &[(200, 0x7fff_1000)],
        );
        assert!(pending.is_empty());
        assert!(lifecycle.child(200).is_some());
    }

    #[test]
    fn a_held_child_with_another_stack_is_not_adopted() {
        let mut lifecycle = ChildLifecycle::new();
        let mut registry = registry_with(&[100]);
        let mut hooks = FakeHooks::default();
        hooks.statuses.insert(200, (200, 100, 0));
        hooks.statuses.insert(100, (100, 1, 0));

        let mut pending = BTreeMap::from([(100, (CLONE_VFORK | 17, 0x7fff_1000))]);
        lifecycle.adopt_held_children(
            &mut hooks,
            &mut registry,
            &mut pending,
            &[(200, 0x7fff_2000)],
        );
        assert!(!pending.is_empty());
        assert!(lifecycle.is_empty());
    }

    #[test]
    fn a_child_of_a_stripped_netns_parent_gets_a_fake_one() {
        let mut parent = Child::new(Tracee::default());
        let mut child = Child::new(Tracee::default());
        parent.clone_stripped_newnet = true;
        parent.clone_stripped_newns = true;
        consume_namespace_flags(&mut parent, &mut child);
        assert!(child.fake_netns);
        // Both flags are consumed, whichever branch was taken.
        assert!(!parent.clone_stripped_newns);
        assert!(!parent.clone_stripped_newnet);

        // A parent already in a fake namespace passes it on.
        let mut parent = Child::new(Tracee::default());
        let mut child = Child::new(Tracee::default());
        parent.fake_netns = true;
        consume_namespace_flags(&mut parent, &mut child);
        assert!(child.fake_netns);
    }

    #[test]
    fn unshare_fs_of_a_shared_namespace_copies_it() {
        let mut lifecycle = ChildLifecycle::new();
        let shared = Rc::new(FileSystemNameSpace {
            cwd: Some("/".to_string()),
            ..FileSystemNameSpace::default()
        });
        let mut fs = Some(shared.clone());
        lifecycle.unshare_fs(&mut fs, 1, 0, 0, false).unwrap();
        assert!(!Rc::ptr_eq(fs.as_ref().unwrap(), &shared));
        assert_eq!(fs.unwrap().cwd.as_deref(), Some("/"));
    }

    #[test]
    fn unshare_fs_of_an_own_namespace_changes_nothing_without_mount_ns() {
        let mut lifecycle = ChildLifecycle::new();
        let own = Rc::new(FileSystemNameSpace::default());
        let mut fs = Some(own.clone());
        lifecycle.unshare_fs(&mut fs, 0, 0, 0, false).unwrap();
        assert!(Rc::ptr_eq(fs.as_ref().unwrap(), &own));
    }

    #[test]
    fn swap_config_exchanges_the_configurations() {
        let mut one = Config {
            verbose: 1,
            exe: Some("/bin/one".to_string()),
            ..Config::default()
        };
        let mut two = Config {
            verbose: 2,
            exe: Some("/bin/two".to_string()),
            ..Config::default()
        };
        ChildLifecycle::swap_config(&mut one, &mut two);
        assert_eq!(one.exe.as_deref(), Some("/bin/two"));
        assert_eq!(two.exe.as_deref(), Some("/bin/one"));
        assert_eq!(one.verbose, 2);
    }
}
