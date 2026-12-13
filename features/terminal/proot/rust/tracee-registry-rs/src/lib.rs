//! Port of the tracee registry of `tracee/tracee.c`: the global list of
//! tracees, their lookup by pid, and their termination.
//!
//! The C keeps `static Tracees tracees` with BSD `LIST_*` macros and talloc
//! lifetimes.  Here the list is a `Vec<Tracee>` owned by [`Tracees`], and the
//! talloc destructors become explicit calls: `terminate_tracee()` marks,
//! `free_terminated_tracees()` frees, and [`Tracees::remove`] does what
//! `remove_tracee()` did for the entries that are dropped.
//!
//! Not ported here (they need the event loop and ptrace): `attach_child()`,
//! `new_child()`, `resolve_pending_child()`, the zombie handling of
//! `remove_tracee()`, `swap_config()` and `reparent_config()`.

#![forbid(unsafe_code)]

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
}

/// The C's `static Tracees tracees` plus `next_vpid`.
#[derive(Debug, Default)]
pub struct Tracees {
    entries: Vec<Tracee>,
    /// The `ctx` collector of `get_tracee()`: flushed on every lookup of an
    /// existing tracee that is not the current one.  Here it is only a
    /// counter of flushes, the allocations it owned are the caller's.
    ctx_flushes: u64,
    next_vpid: i32,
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

    /// The list part of `remove_tracee()` for one entry: unlink it, and
    /// orphan its children (`relative->parent = NULL`) and ptracees.  The
    /// zombie/ptracer handling needs the event loop and is left to it.
    ///
    /// Returns the removed tracee, if any.
    pub fn remove(&mut self, pid: i32) -> Option<Tracee> {
        let index = self.entries.iter().position(|tracee| tracee.pid == pid)?;
        let removed = self.entries.remove(index);
        for tracee in &mut self.entries {
            if tracee.parent == Some(pid) {
                tracee.parent = None;
            }
        }
        Some(removed)
    }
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
        assert_eq!(tracees.new_tracee(100).vpid, 0);
        assert_eq!(tracees.new_tracee(200).vpid, 1);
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
        assert_eq!(removed.pid, 1);
        assert_eq!(tracees.len(), 1);
        assert_eq!(tracees.first().unwrap().parent, None);
        assert!(tracees.remove(42).is_none());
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
}
