//! Port of the tracee registry of `tracee/tracee.c`: the global list of
//! tracees, their lookup by pid, and their termination.
//!
//! The C keeps `static Tracees tracees` with BSD `LIST_*` macros and talloc
//! lifetimes.  Here the list is a `Vec<Tracee>` owned by [`Tracees`], and the
//! talloc destructors become explicit calls: `terminate_tracee()` marks,
//! `free_terminated_tracees()` frees, and [`Tracees::remove`] does what
//! `remove_tracee()` did for the entries that are dropped.
//!
//! Ported: the registry itself, `get_tracee()`, `get_first_tracee()`,
//! `terminate_tracee()`, `free_terminated_tracees()`, `get_execve_tracee()`,
//! the lookup of `get_ptracee()` ([`Tracees::get_stopped_ptracee`],
//! [`Tracees::has_ptracees`]) and the zombie handling of `remove_tracee()`
//! ([`Tracees::remove`]).
//!
//! Not ported here: `attach_child()`, `new_child()`, `resolve_pending_child()`
//! (tracee-child-rs) and the ptracer wake-up of `remove_tracee()` (it restarts
//! tracees: [`RemovedTracee::wake_ptracer`] reports it).

#![forbid(unsafe_code)]

/// `__WALL`: wait for all the children, whatever their clone flags.
pub const WALL: u64 = 0x4000_0000;
/// `__WCLONE`: wait for the cloned children only.
pub const WCLONE: u64 = 0x8000_0000;

/// `DOESNT_WAIT`: the ptracer has no wait in progress.
pub const DOESNT_WAIT: i32 = 0;
/// `WAITS_IN_KERNEL`: the ptracer's wait went to the kernel.
pub const WAITS_IN_KERNEL: i32 = 1;
/// `WAITS_IN_PROOT`: PRoot emulates the ptracer's wait.
pub const WAITS_IN_PROOT: i32 = 2;

/// `EXPECTED_WAIT_CLONE(wait_options, tracee)`: whether the wait options
/// accept the event of this tracee.
pub fn expected_wait_clone(wait_options: u64, is_clone: bool) -> bool {
    (wait_options & WALL) != 0
        || ((wait_options & WCLONE) != 0 && is_clone)
        || ((wait_options & WCLONE) == 0 && !is_clone)
}

/// `Tracee`, the fields these functions use.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Tracee {
    /// `pid`.
    pub pid: i32,
    /// `vpid`.
    pub vpid: i32,
    /// `parent`, by pid: the C keeps a pointer, the registry resolves it.
    pub parent: Option<i32>,
    /// `terminated`.
    pub terminated: bool,
    /// `killall_on_exit`.
    pub killall_on_exit: bool,
    /// `clone`.
    pub clone: bool,
    /// `extensions`: the number of extensions attached.  The list itself
    /// lives in extension-rs's `ExtensionRegistry`, keyed by pid: the
    /// registry only needs to know whether there is one (the C tests
    /// `tracee->extensions == NULL`).
    pub extensions: usize,
    /// `as_ptracee.ptracer`, by pid.
    pub ptracer: Option<i32>,
    /// `as_ptracee.event4.ptracer.pending`.
    pub ptracer_event_pending: bool,
    /// `as_ptracee.event4.ptracer.value`.
    pub ptracer_event_value: i32,
    /// `as_ptracee.event4.proot.pending`.
    pub proot_event_pending: bool,
    /// `as_ptracee.event4.proot.value`.
    pub proot_event_value: i32,
    /// `as_ptracee.is_zombie`.
    pub is_zombie: bool,
    /// `as_ptracee.options`.
    pub options: u64,
    /// `as_ptracee.tracing_started`.
    pub tracing_started: bool,
    /// `as_ptracee.ignore_syscalls`.
    pub ignore_syscalls: bool,
    /// `as_ptracee.ignore_loader_syscalls`.
    pub ignore_loader_syscalls: bool,
    /// `running`.
    pub running: bool,
    /// `as_ptracer.nb_ptracees`.
    pub nb_ptracees: usize,
    /// `as_ptracer.wait_pid`.
    pub wait_pid: i32,
    /// `as_ptracer.wait_options`.
    pub wait_options: u64,
    /// `as_ptracer.waits_in` ([`DOESNT_WAIT`], [`WAITS_IN_KERNEL`] or
    /// [`WAITS_IN_PROOT`]).
    pub waits_in: i32,
    /// The position of the C's `as_ptracer.zombies` list, for the tracees
    /// that are on it: the zombies come first, and in list order.
    pub zombie: Option<usize>,
    /// `fake_netns`: the tracee gets rtnetlink answers for a network
    /// namespace of its own.
    pub fake_netns: bool,
    /// `clone_stripped_newns`: the tracee asked for CLONE_NEWNS, which PRoot
    /// stripped, so its next child gets isolated bindings.
    pub clone_stripped_newns: bool,
    /// `clone_stripped_newnet`: the same for CLONE_NEWNET.
    pub clone_stripped_newnet: bool,
}

/// The C's `static Tracees tracees` plus `next_vpid`.
#[derive(Debug)]
pub struct Tracees {
    entries: Vec<Tracee>,
    /// The `ctx` collector of `get_tracee()`: flushed on every lookup of an
    /// existing tracee that is not the current one.  Here it is only a
    /// counter of flushes, the allocations it owned are the caller's.
    ctx_flushes: u64,
    next_vpid: i32,
    /// How many zombies were inserted, to number them: the C inserts at
    /// the head of each ptracer's list, the newest first.
    next_zombie: usize,
}

impl Default for Tracees {
    fn default() -> Self {
        Tracees {
            entries: Vec::new(),
            ctx_flushes: 0,
            // `static uint64_t next_vpid = 1`: the first tracee is the
            // root of the guest, vpid 1.
            next_vpid: 1,
            next_zombie: 0,
        }
    }
}

impl Tracees {
    /// An empty registry.
    pub fn new() -> Self {
        Self::default()
    }

    /// `new_tracee(pid)`: appends a tracee with the next vpid.
    pub fn new_tracee(&mut self, pid: i32) -> &mut Tracee {
        let vpid = self.next_vpid;
        self.next_vpid += 1;
        self.entries.push(Tracee {
            pid,
            vpid,
            ..Tracee::default()
        });
        self.entries.last_mut().expect("just pushed")
    }

    /// `tracee->pid = pid`: the first tracee takes its child's pid once
    /// `launch_process()` forked it (the C mutates the same field).
    pub fn set_pid(&mut self, old_pid: i32, new_pid: i32) {
        if let Some(tracee) = self.entries.iter_mut().find(|tracee| tracee.pid == old_pid) {
            tracee.pid = new_pid;
        }
    }

    /// `get_tracee(current_tracee, pid, create)`: the tracee of `pid`, with
    /// its `ctx` collector flushed first, or a new one when `create`.
    ///
    /// `current` is the pid of the C's `current_tracee`, if any: when it is
    /// `pid` itself the tracee is returned untouched (the caller may still
    /// hold pointers into its collector).
    pub fn get_tracee(
        &mut self,
        current: Option<i32>,
        pid: i32,
        create: bool,
    ) -> Option<&mut Tracee> {
        if current == Some(pid) {
            return self.entries.iter_mut().find(|tracee| tracee.pid == pid);
        }

        if let Some(index) = self.entries.iter().position(|tracee| tracee.pid == pid) {
            // TALLOC_FREE(tracee->ctx); tracee->ctx = talloc_new(tracee);
            self.ctx_flushes += 1;
            return Some(&mut self.entries[index]);
        }

        if create {
            Some(self.new_tracee(pid))
        } else {
            None
        }
    }

    /// `get_first_tracee()`: the head of the list (the oldest entry).
    pub fn first(&self) -> Option<&Tracee> {
        self.entries.first()
    }

    /// `LIST_NEXT(tracee, link)`: the entry after `pid`.
    pub fn next_after(&self, pid: i32) -> Option<&Tracee> {
        let index = self.entries.iter().position(|tracee| tracee.pid == pid)?;
        self.entries.get(index + 1)
    }

    /// All the tracees, in list order.
    pub fn iter(&self) -> impl Iterator<Item = &Tracee> {
        self.entries.iter()
    }

    /// The tracee of @pid, if any, without the `ctx` flush of
    /// [`Tracees::get_tracee`] (the callers that have no collector of their
    /// own: the ptrace emulation reads fields of other tracees).
    pub fn get(&self, pid: i32) -> Option<&Tracee> {
        self.entries.iter().find(|tracee| tracee.pid == pid)
    }

    /// [`Tracees::get`], mutable.
    pub fn get_mut(&mut self, pid: i32) -> Option<&mut Tracee> {
        self.entries.iter_mut().find(|tracee| tracee.pid == pid)
    }

    /// `attach_to_ptracer(ptracee, ptracer)`: the ptracee's tracer state is
    /// reset (the C's `bzero(&PTRACEE, sizeof(PTRACEE))`) and the tracer now
    /// counts one more ptracee.
    pub fn attach_to_ptracer(&mut self, ptracee: i32, ptracer: i32) {
        if let Some(entry) = self.get_mut(ptracee) {
            entry.ptracer = Some(ptracer);
            entry.ptracer_event_pending = false;
            entry.ptracer_event_value = 0;
            entry.proot_event_pending = false;
            entry.proot_event_value = 0;
            entry.is_zombie = false;
            entry.options = 0;
            entry.tracing_started = false;
            entry.ignore_syscalls = false;
            entry.ignore_loader_syscalls = false;
        }
        if let Some(entry) = self.get_mut(ptracer) {
            entry.nb_ptracees += 1;
        }
    }

    /// `detach_from_ptracer(ptracee)`: unset its tracer and count it out.
    pub fn detach_from_ptracer(&mut self, ptracee: i32) {
        let Some(ptracer) = self.get(ptracee).and_then(|tracee| tracee.ptracer) else {
            return;
        };
        if let Some(entry) = self.get_mut(ptracee) {
            entry.ptracer = None;
        }
        if let Some(entry) = self.get_mut(ptracer) {
            debug_assert!(entry.nb_ptracees > 0);
            entry.nb_ptracees = entry.nb_ptracees.saturating_sub(1);
        }
    }

    /// `TALLOC_FREE(zombie)`: a zombie whose death was notified is gone, with
    /// no wake-up of its ptracer (it is the one being answered).
    pub fn free_zombie(&mut self, pid: i32) {
        let ptracer = self.get(pid).and_then(|tracee| tracee.ptracer);
        self.detach_from_ptracer(pid);
        if let Some(index) = self.entries.iter().position(|tracee| tracee.pid == pid) {
            self.entries.remove(index);
        }
        self.renumber_zombies(ptracer);
    }

    /// How many tracees are registered.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether no tracee is registered.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The number of `ctx` collector flushes `get_tracee()` did.
    pub fn ctx_flushes(&self) -> u64 {
        self.ctx_flushes
    }

    /// `terminate_tracee(tracee)`: mark it terminated, and when it asked to
    /// kill everything on exit, mark all tracees terminated (the C calls
    /// `kill_all_tracees()`, which sends signals; the marking is what this
    /// registry owns).
    pub fn terminate_tracee(&mut self, pid: i32) {
        let Some(tracee) = self.entries.iter_mut().find(|tracee| tracee.pid == pid) else {
            return;
        };
        tracee.terminated = true;
        if tracee.killall_on_exit {
            self.kill_all();
        }
    }

    /// `kill_all_tracees()`: mark every tracee to be killed (the C also
    /// signals them; see [`Tracees::pids_to_kill`]).
    pub fn kill_all(&mut self) {
        for tracee in &mut self.entries {
            tracee.terminated = true;
        }
    }

    /// The pids `kill_all_tracees()` sends SIGKILL to (the kernel does it
    /// for SIGKILL; the C relies on that for the first tracee).
    pub fn pids_to_kill(&self) -> Vec<i32> {
        self.entries.iter().map(|tracee| tracee.pid).collect()
    }

    /// `were_all_tracees_killed()`.
    pub fn were_all_tracees_killed(&self) -> bool {
        self.entries.iter().all(|tracee| tracee.terminated)
    }

    /// `free_terminated_tracees()`: drop the terminated entries (the C's
    /// TALLOC_FREE runs `remove_tracee`'s destructor, which unlinks them).
    pub fn free_terminated_tracees(&mut self) {
        self.entries.retain(|tracee| !tracee.terminated);
    }

    /// `get_execve_tracee(leader)`: an execve(2) from a thread makes that
    /// thread the process the leader was, then frees the leader.
    ///
    /// `former_pid` is the PTRACE_GETEVENTMSG answer (0 or an error when
    /// the caller couldn't read it): the leader is returned as is when it
    /// is 0, the leader itself, or a thread that isn't registered.
    ///
    /// Returns the pid of the tracee to use from now on.
    pub fn get_execve_tracee(&mut self, leader_pid: i32, former_pid: i64) -> i32 {
        if former_pid == 0 || former_pid as i32 == leader_pid {
            return leader_pid;
        }
        let former_pid = former_pid as i32;
        if !self.entries.iter().any(|tracee| tracee.pid == former_pid) {
            return leader_pid;
        }
        let Some(leader) = self
            .entries
            .iter()
            .find(|tracee| tracee.pid == leader_pid)
            .cloned()
        else {
            return leader_pid;
        };

        // From now on, the thread is the process the leader was.  The C
        // re-parents to the thread pointer; parents are pids here, and the
        // thread takes the leader's pid below, so it stays `leader_pid`.
        for relative in &mut self.entries {
            if relative.parent == Some(leader_pid) {
                relative.parent = Some(leader_pid);
            }
        }

        let thread_index = self
            .entries
            .iter()
            .position(|tracee| tracee.pid == former_pid)
            .expect("found above");
        let leader_index = self
            .entries
            .iter()
            .position(|tracee| tracee.pid == leader_pid)
            .expect("found above");
        self.entries[thread_index].pid = leader.pid;
        self.entries[thread_index].vpid = leader.vpid;
        self.entries[thread_index].parent = leader.parent;
        self.entries[thread_index].clone = leader.clone;
        self.entries[thread_index].killall_on_exit = leader.killall_on_exit;

        // Not terminate_tracee(): the process isn't over.  The leader is
        // freed by identity: the thread now has the same pid.
        self.entries.remove(leader_index);
        leader_pid
    }

    /// The list part of `remove_tracee()`: unlink the tracee, orphan its
    /// children (`relative->parent = NULL`), release its ptracees
    /// (`relative->as_ptracee.ptracer = NULL`, and their pending events),
    /// and zombify it until its ptracer is notified.
    ///
    /// Returns what the caller still has to do: restart tracees, wake the
    /// ptracer.  Nothing for a plain tracee.
    pub fn remove(&mut self, pid: i32) -> Option<RemovedTracee> {
        let index = self.entries.iter().position(|tracee| tracee.pid == pid)?;
        let removed = self.entries.remove(index);
        // Released ptracees the caller must restart: (pid, event value,
        // whether the event is proot's to handle first).
        let mut restart_ptracees = Vec::new();

        for tracee in &mut self.entries {
            // Its children are now orphan.
            if tracee.parent == Some(pid) {
                tracee.parent = None;
            }

            // Its tracees are now free.
            if tracee.ptracer == Some(pid) {
                // The C handles a pending proot event then restarts the
                // ptracee with the event's signal; a pending ptracer event is
                // restarted with event4.proot.value, as the C (mis)reads it.
                // A zombie has no live process to restart.
                if !tracee.is_zombie {
                    if tracee.proot_event_pending {
                        restart_ptracees.push((tracee.pid, tracee.proot_event_value, true));
                    } else if tracee.ptracer_event_pending {
                        restart_ptracees.push((tracee.pid, tracee.proot_event_value, false));
                    }
                }
                tracee.ptracer = None;
                tracee.proot_event_pending = false;
                tracee.proot_event_value = 0;
                tracee.ptracer_event_pending = false;
                tracee.ptracer_event_value = 0;
                tracee.options = 0;
                tracee.tracing_started = false;
                tracee.ignore_syscalls = false;
                tracee.ignore_loader_syscalls = false;
            }
        }
        // The zombie list is a per-ptracer list of the registry: renumber
        // the remaining zombies of this ptracer.
        self.renumber_zombies(removed.ptracer);

        // Nothing else to do if it's not a ptracee.
        let Some(ptracer) = removed.ptracer else {
            return Some(RemovedTracee {
                removed,
                zombie: None,
                wake_ptracer: false,
                restart_ptracees,
            });
        };

        // Zombify this ptracee until its ptracer is notified about its
        // death.
        if removed.ptracer_event_pending
            && (wifexited(removed.ptracer_event_value) || wifsignaled(removed.ptracer_event_value))
        {
            let mut zombie = Tracee {
                parent: removed.parent,
                clone: removed.clone,
                pid: removed.pid,
                ptracer: Some(ptracer),
                ptracer_event_pending: true,
                ptracer_event_value: removed.ptracer_event_value,
                is_zombie: true,
                ..Tracee::default()
            };
            zombie.nb_ptracees = 0;
            let position = self.next_zombie;
            self.next_zombie += 1;
            zombie.zombie = Some(position);
            // The C detaches the ptracee then attaches the zombie to the same
            // ptracer: the count is unchanged.
            self.entries.push(zombie.clone());
            return Some(RemovedTracee {
                removed,
                zombie: Some(zombie),
                wake_ptracer: false,
                restart_ptracees,
            });
        }

        // Detach it from its ptracer.
        if let Some(ptracer_entry) = self.entries.iter_mut().find(|tracee| tracee.pid == ptracer) {
            ptracer_entry.nb_ptracees = ptracer_entry.nb_ptracees.saturating_sub(1);
            // Wake its ptracer if there's nothing else to wait for.
            if ptracer_entry.nb_ptracees == 0 && ptracer_entry.wait_pid != 0 {
                ptracer_entry.wait_pid = 0;
                return Some(RemovedTracee {
                    removed,
                    zombie: None,
                    wake_ptracer: true,
                    restart_ptracees,
                });
            }
        }

        Some(RemovedTracee {
            removed,
            zombie: None,
            wake_ptracer: false,
            restart_ptracees,
        })
    }

    /// Renumber the zombies of @ptracer once one of them is gone: the C
    /// lists them head first, each new one at the head.
    fn renumber_zombies(&mut self, ptracer: Option<i32>) {
        let Some(ptracer) = ptracer else {
            return;
        };
        let mut zombies: Vec<&mut Tracee> = self
            .entries
            .iter_mut()
            .filter(|tracee| tracee.is_zombie && tracee.ptracer == Some(ptracer))
            .collect();
        zombies.sort_by_key(|zombie| std::cmp::Reverse(zombie.zombie));
        for (position, zombie) in zombies.iter_mut().enumerate() {
            zombie.zombie = Some(position);
        }
    }

    /// `get_ptracee(ptracer, pid, only_stopped, only_with_pevent, wait_options)`:
    /// the first ptracee of @ptracer matching, zombies first (the C's
    /// `PTRACER.zombies` list comes before the global one), in list order.
    ///
    /// @pid -1 matches any ptracee.
    pub fn get_ptracee(
        &self,
        ptracer: i32,
        pid: i32,
        only_stopped: bool,
        only_with_pevent: bool,
        wait_options: u64,
    ) -> Option<&Tracee> {
        let matches = |tracee: &&Tracee| {
            (pid == tracee.pid || pid == -1)
                && expected_wait_clone(wait_options, tracee.clone)
                && tracee.ptracer == Some(ptracer)
        };

        // Return zombies first.
        let mut zombies: Vec<&Tracee> = self
            .entries
            .iter()
            .filter(|tracee| tracee.is_zombie && matches(tracee))
            .collect();
        zombies.sort_by_key(|zombie| zombie.zombie);
        if let Some(zombie) = zombies.first() {
            return Some(zombie);
        }

        for tracee in self.entries.iter().filter(|tracee| !tracee.is_zombie) {
            // Discard tracees that don't have this ptracer.
            if tracee.ptracer != Some(ptracer) {
                continue;
            }
            // Not the ptracee you're looking for?
            if pid != tracee.pid && pid != -1 {
                continue;
            }
            // Not the expected kind of cloned process?
            if !expected_wait_clone(wait_options, tracee.clone) {
                continue;
            }
            // No need to do more checks if its stopped state doesn't
            // matter.  Be careful when using such maybe-running tracee.
            if !only_stopped {
                return Some(tracee);
            }
            // Is this tracee in the stopped state?
            if tracee.running {
                continue;
            }
            // Has a pending event for its ptracer?
            if tracee.ptracer_event_pending || !only_with_pevent {
                return Some(tracee);
            }
            // No need to go further if the specific tracee isn't in the
            // expected state?
            if pid == tracee.pid {
                return None;
            }
        }

        None
    }

    /// `get_stopped_ptracee(ptracer, pid, only_with_pevent, wait_options)`:
    /// only a stopped tracee is returned.
    pub fn get_stopped_ptracee(
        &self,
        ptracer: i32,
        pid: i32,
        only_with_pevent: bool,
        wait_options: u64,
    ) -> Option<&Tracee> {
        self.get_ptracee(ptracer, pid, true, only_with_pevent, wait_options)
    }

    /// `has_ptracees(ptracer, pid, wait_options)`: whether some (maybe
    /// running) ptracee matches.
    pub fn has_ptracees(&self, ptracer: i32, pid: i32, wait_options: u64) -> bool {
        self.get_ptracee(ptracer, pid, false, false, wait_options)
            .is_some()
    }

    /// The list part of `update_wait_status(ptracer, ptracee)` (`ptrace/wait.c`):
    /// update the pid & wait status of @ptracer's wait(2) for @ptracee.
    ///
    /// The register and memory side (restarting the original syscall, poking
    /// the event at `SYSARG_2`) is the caller's, which owns the ptracer's
    /// registers.
    pub fn update_wait_status(&mut self, ptracer: i32, ptracee: i32) -> WaitStatusUpdate {
        let (event, parent) = match self.get(ptracee) {
            Some(tracee) => (tracee.ptracer_event_value, tracee.parent),
            None => (0, None),
        };

        // Special case: the Linux kernel reports the terminating event
        // issued by a process to both its parent and its tracer, except
        // when they are the same.  In this case the kernel reports the
        // terminating event only once to the tracing parent...
        if parent == Some(ptracer) && (wifexited(event) || wifsignaled(event)) {
            // ... So hide this terminating event from the tracer and make
            // the second one appear to the parent.  This ensures the exit
            // status is collected from the kernel's point of view.
            self.detach_from_ptracer(ptracee);
            if self
                .get(ptracee)
                .map(|tracee| tracee.is_zombie)
                .unwrap_or(false)
            {
                self.free_zombie(ptracee);
            }
            return WaitStatusUpdate::RestartOriginal;
        }

        WaitStatusUpdate::Poke {
            value: event,
            pid: ptracee,
        }
    }

    /// The rest of `update_wait_status()`, once the event was poked: it is
    /// not pending anymore and a notified zombie can rest in peace.
    pub fn finish_wait_status(&mut self, ptracee: i32) {
        if let Some(tracee) = self.get_mut(ptracee) {
            tracee.ptracer_event_pending = false;
        }
        if self
            .get(ptracee)
            .map(|tracee| tracee.is_zombie)
            .unwrap_or(false)
        {
            self.free_zombie(ptracee);
        }
    }
}

/// What [`Tracees::update_wait_status`] leaves to its caller.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WaitStatusUpdate {
    /// The ptracer's original syscall must be restarted (as a chained
    /// syscall); the C returns 0.
    RestartOriginal,
    /// The value to poke at the ptracer's `SYSARG_2` address, when it is not
    /// 0, then [`Tracees::finish_wait_status`]: the C returns @pid.
    Poke {
        /// `PTRACEE.event4.ptracer.value`.
        value: i32,
        /// The ptracee's pid.
        pid: i32,
    },
}

/// What [`Tracees::remove`] left to do after unlinking a tracee.
#[derive(Clone, Debug)]
pub struct RemovedTracee {
    /// The entry that was unlinked.
    pub removed: Tracee,
    /// The zombie that replaced it in its ptracer's list, if it was one:
    /// the C allocates a dummy tracee there, the registry keeps it in the
    /// list, flagged `is_zombie`.
    pub zombie: Option<Tracee>,
    /// The ptracer is waiting and has no ptracee left: its wait(2) must be
    /// answered `-ECHILD` and it must be restarted.
    pub wake_ptracer: bool,
    /// Ptracees released from the removed ptracer: `(pid, event value,
    /// whether handle_tracee_event() runs first)`. The runtime restarts them,
    /// as the C's remove_tracee() does.
    pub restart_ptracees: Vec<(i32, i32, bool)>,
}

/// `WIFEXITED(status)`.
impl RemovedTracee {
    /// What [`Tracees::remove`] leaves to the caller, done: the C pokes
    /// `-ECHILD` in its waiting ptracer's `wait(2)` result and restarts it.
    /// Returns the ptracer to restart, if any.
    pub fn wake_ptracer(&self) -> Option<i32> {
        if self.wake_ptracer {
            Some(self.removed.ptracer?)
        } else {
            None
        }
    }
}

pub fn wifexited(status: i32) -> bool {
    (status & 0x7f) == 0
}

/// `WIFSIGNALED(status)`.
pub fn wifsignaled(status: i32) -> bool {
    let term = status & 0x7f;
    term != 0 && term != 0x7f
}

/// `has_ptracees()`-style lookup of the pending-children bookkeeping: the
/// C compares `child->parent == parent` and a held-child flag.  Kept as a
/// small helper so the registry stays the only owner of the list.
pub fn is_pending_child_of(parent: &Tracee, child: Option<&Tracee>) -> bool {
    match child {
        Some(child) => child.parent == Some(parent.pid),
        None => false,
    }
}

/// `read_proc_status_ids(pid, tgid, ppid, tracer)`: parse the `Tgid:`,
/// `PPid:` and `TracerPid:` lines of `/proc/<pid>/status`.
///
/// Returns `(tgid, ppid, tracer)` with -1 (the C's -errno) on error.
pub fn read_proc_status_ids(status: &str) -> Result<(i32, i32, i32), i32> {
    let mut tgid = None;
    let mut ppid = None;
    let mut tracer = None;
    for line in status.lines() {
        let (key, value) = match line.split_once(':') {
            Some(pair) => pair,
            None => continue,
        };
        let value = value.trim();
        match key {
            "Tgid" => tgid = value.parse().ok(),
            "PPid" => ppid = value.parse().ok(),
            "TracerPid" => tracer = value.parse().ok(),
            _ => {}
        }
    }
    match (tgid, ppid, tracer) {
        (Some(tgid), Some(ppid), Some(tracer)) => Ok((tgid, ppid, tracer)),
        _ => Err(-1),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vpids_are_assigned_in_order() {
        let mut tracees = Tracees::new();
        assert_eq!(tracees.new_tracee(100).vpid, 1);
        assert_eq!(tracees.new_tracee(200).vpid, 2);
        assert_eq!(tracees.len(), 2);
        assert_eq!(tracees.first().unwrap().pid, 100);
    }

    #[test]
    fn get_tracee_flushes_ctx_unless_current() {
        let mut tracees = Tracees::new();
        tracees.new_tracee(100);
        tracees.new_tracee(200);

        // An existing tracee: the ctx collector is flushed.
        assert_eq!(tracees.get_tracee(None, 100, false).unwrap().pid, 100);
        assert_eq!(tracees.ctx_flushes(), 1);

        // The current tracee: no flush.
        assert_eq!(tracees.get_tracee(Some(100), 100, false).unwrap().pid, 100);
        assert_eq!(tracees.ctx_flushes(), 1);

        // Unknown, create=false: None.
        assert!(tracees.get_tracee(None, 300, false).is_none());
        // Unknown, create=true: a new entry.
        assert_eq!(tracees.get_tracee(None, 300, true).unwrap().pid, 300);
        assert_eq!(tracees.len(), 3);
    }

    #[test]
    fn terminate_and_free() {
        let mut tracees = Tracees::new();
        tracees.new_tracee(1);
        tracees.new_tracee(2);
        tracees.terminate_tracee(1);
        assert!(!tracees.were_all_tracees_killed());
        tracees.free_terminated_tracees();
        assert_eq!(tracees.len(), 1);
        assert_eq!(tracees.first().unwrap().pid, 2);
    }

    #[test]
    fn killall_on_exit_terminates_everything() {
        let mut tracees = Tracees::new();
        tracees.new_tracee(1);
        tracees.new_tracee(2);
        tracees.get_tracee(None, 1, false).unwrap().killall_on_exit = true;
        tracees.terminate_tracee(1);
        assert!(tracees.were_all_tracees_killed());
        assert_eq!(tracees.pids_to_kill(), vec![1, 2]);
    }

    #[test]
    fn remove_orphans_children() {
        let mut tracees = Tracees::new();
        tracees.new_tracee(1);
        tracees.new_tracee(2).parent = Some(1);
        assert!(is_pending_child_of(
            &Tracee {
                pid: 1,
                ..Tracee::default()
            },
            tracees.iter().find(|tracee| tracee.pid == 2)
        ));
        let removed = tracees.remove(1).unwrap();
        assert_eq!(removed.removed.pid, 1);
        assert!(removed.zombie.is_none());
        assert!(!removed.wake_ptracer);
        assert_eq!(tracees.len(), 1);
        assert_eq!(tracees.first().unwrap().parent, None);
        assert!(tracees.remove(42).is_none());
    }

    #[test]
    fn a_dead_ptracee_becomes_a_zombie_for_its_ptracer() {
        let mut tracees = Tracees::new();
        tracees.new_tracee(1);
        let ptracee = tracees.new_tracee(2);
        ptracee.ptracer = Some(1);
        ptracee.ptracer_event_pending = true;
        // WIFEXITED(9).
        ptracee.ptracer_event_value = 9 << 8;
        tracees.get_tracee(None, 1, false).unwrap().nb_ptracees = 1;

        // The zombie replaces the ptracee: found by its former pid, first,
        // and still counted (the C detaches then re-attaches it).
        let removed = tracees.remove(2).unwrap();
        let zombie = removed.zombie.unwrap();
        assert!(zombie.is_zombie);
        assert_eq!(zombie.ptracer, Some(1));
        assert!(!removed.wake_ptracer);
        assert_eq!(
            tracees.get_stopped_ptracee(1, 2, true, WALL).unwrap().pid,
            2
        );
        let ptracer_count = tracees.get_tracee(None, 1, false).unwrap().nb_ptracees;
        assert_eq!(ptracer_count, 1, "{:?}", tracees.entries);

        // Once the ptracer is notified, the zombie is detached and freed.
        tracees.get_tracee(None, 1, false).unwrap().nb_ptracees = 0;
        tracees
            .get_tracee(None, 2, false)
            .unwrap()
            .ptracer_event_pending = false;
        let removed = tracees.remove(2).unwrap();
        assert!(removed.zombie.is_none());
        assert_eq!(tracees.len(), 1);
    }

    #[test]
    fn removing_the_last_ptracee_wakes_the_ptracer() {
        let mut tracees = Tracees::new();
        tracees.new_tracee(1);
        let ptracee = tracees.new_tracee(2);
        ptracee.ptracer = Some(1);
        let ptracer = tracees.get_tracee(None, 1, false).unwrap();
        ptracer.nb_ptracees = 1;
        ptracer.wait_pid = 2;

        let removed = tracees.remove(2).unwrap();
        assert!(removed.zombie.is_none());
        assert!(removed.wake_ptracer);
        // The caller pokes -ECHILD in the ptracer's wait(2) result and
        // restarts it.
        assert_eq!(removed.wake_ptracer(), Some(1));
        assert_eq!(tracees.get_tracee(None, 1, false).unwrap().wait_pid, 0);
    }

    #[test]
    fn a_freed_ptracer_releases_its_stopped_ptracees() {
        let mut tracees = Tracees::new();
        tracees.new_tracee(1);
        let ptracee = tracees.new_tracee(2);
        ptracee.ptracer = Some(1);
        ptracee.proot_event_pending = true;
        ptracee.proot_event_value = 5;
        let zombie = tracees.new_tracee(3);
        zombie.ptracer = Some(1);
        zombie.ptracer_event_pending = true;
        zombie.is_zombie = true;

        let removed = tracees.remove(1).unwrap();
        // The stopped ptracee is restarted with its pending event handled
        // first; a zombie has no live process to restart.
        assert_eq!(removed.restart_ptracees, vec![(2, 5, true)]);
        assert_eq!(tracees.get_tracee(None, 2, false).unwrap().ptracer, None);
        assert_eq!(tracees.get_tracee(None, 3, false).unwrap().ptracer, None);
    }

    #[test]
    fn stopped_ptracees_are_filtered() {
        let mut tracees = Tracees::new();
        tracees.new_tracee(1);
        let stopped = tracees.new_tracee(2);
        stopped.ptracer = Some(1);
        stopped.ptracer_event_pending = true;
        let running = tracees.new_tracee(3);
        running.ptracer = Some(1);
        running.running = true;

        // The running one is skipped.
        assert_eq!(
            tracees.get_stopped_ptracee(1, -1, true, WALL).unwrap().pid,
            2
        );
        // Without __WALL, clones are not waited for.
        assert!(tracees.get_stopped_ptracee(1, -1, true, 0).is_some());
        // A specific pid in the wrong state stops the search.
        assert!(tracees.get_stopped_ptracee(1, 3, true, WALL).is_none());

        // has_ptracees accepts running ones.
        assert!(tracees.has_ptracees(1, 3, WALL));
        assert!(!tracees.has_ptracees(1, 42, WALL));
        assert!(!tracees.has_ptracees(2, -1, WALL));
    }

    #[test]
    fn next_after_walks_the_list() {
        let mut tracees = Tracees::new();
        tracees.new_tracee(1);
        tracees.new_tracee(2);
        tracees.new_tracee(3);
        assert_eq!(tracees.next_after(1).unwrap().pid, 2);
        assert_eq!(tracees.next_after(3), None);
        assert_eq!(tracees.next_after(42), None);
    }

    #[test]
    fn execve_from_a_thread_hands_the_leader_over() {
        let mut tracees = Tracees::new();
        tracees.new_tracee(10);
        tracees.new_tracee(11);
        tracees.new_tracee(12);
        // 12 is a child of the leader 10.
        tracees.get_tracee(None, 12, false).unwrap().parent = Some(10);
        // The leader's fields are the ones the thread takes over.
        tracees.get_tracee(None, 11, false).unwrap().killall_on_exit = false;
        tracees.get_tracee(None, 10, false).unwrap().clone = true;
        tracees.get_tracee(None, 10, false).unwrap().killall_on_exit = true;

        // No former pid, or the leader itself: nothing changes.
        assert_eq!(tracees.get_execve_tracee(10, 0), 10);
        assert_eq!(tracees.get_execve_tracee(10, 10), 10);
        // An unknown thread: nothing changes.
        assert_eq!(tracees.get_execve_tracee(10, 99), 10);

        // The thread 11 becomes the process the leader 10 was.
        assert_eq!(tracees.get_execve_tracee(10, 11), 10);
        assert_eq!(tracees.len(), 2);
        let thread = tracees.iter().find(|tracee| tracee.pid == 10).unwrap();
        assert!(thread.clone);
        assert!(thread.killall_on_exit);
        let relative = tracees.iter().find(|tracee| tracee.pid == 12).unwrap();
        assert_eq!(relative.parent, Some(10));
        assert!(tracees.iter().all(|tracee| tracee.pid != 11));
    }

    #[test]
    fn proc_status_parsing() {
        let status = "Name:\tcat\nTgid:\t42\nPid:\t43\nPPid:\t1\nTracerPid:\t7\n";
        assert_eq!(read_proc_status_ids(status), Ok((42, 1, 7)));
        assert_eq!(read_proc_status_ids("Name:\tcat\n"), Err(-1));
    }

    #[test]
    fn attach_resets_the_ptracee_and_counts_it() {
        let mut tracees = Tracees::new();
        tracees.new_tracee(1);
        let ptracee = tracees.new_tracee(2);
        ptracee.options = 0xff;
        ptracee.tracing_started = true;
        ptracee.ignore_syscalls = true;
        ptracee.proot_event_value = 42;

        tracees.attach_to_ptracer(2, 1);
        let ptracee = tracees.get(2).unwrap();
        assert_eq!(ptracee.ptracer, Some(1));
        // bzero(&PTRACEE): every field is reset.
        assert_eq!(ptracee.options, 0);
        assert!(!ptracee.tracing_started);
        assert!(!ptracee.ignore_syscalls);
        assert_eq!(ptracee.proot_event_value, 0);
        assert_eq!(tracees.get(1).unwrap().nb_ptracees, 1);

        tracees.detach_from_ptracer(2);
        assert_eq!(tracees.get(2).unwrap().ptracer, None);
        assert_eq!(tracees.get(1).unwrap().nb_ptracees, 0);
        // Nothing to detach anymore.
        tracees.detach_from_ptracer(2);
        assert_eq!(tracees.get(1).unwrap().nb_ptracees, 0);
    }

    #[test]
    fn a_notified_zombie_is_freed_without_waking_its_ptracer() {
        let mut tracees = Tracees::new();
        tracees.new_tracee(1);
        tracees.get_mut(1).unwrap().nb_ptracees = 1;
        tracees.get_mut(1).unwrap().wait_pid = 2;
        let zombie = tracees.new_tracee(2);
        zombie.ptracer = Some(1);
        zombie.is_zombie = true;
        zombie.zombie = Some(0);

        tracees.free_zombie(2);
        assert!(tracees.get(2).is_none());
        assert_eq!(tracees.get(1).unwrap().nb_ptracees, 0);
        // update_wait_status() does not wake the ptracer it answers.
        assert_eq!(tracees.get(1).unwrap().wait_pid, 2);
    }
}
