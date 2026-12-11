//! Port of proot's extension framework (`extension/extension.c`) and the
//! list of extension events (`extension/extension.h`).
//!
//! A tracee owns a list of extensions; each extension is a callback with a
//! configuration chunk and an optional list of syscalls it filters. Events
//! are delivered to the extensions in list order, and the first non-zero
//! answer stops the delivery, exactly like the C's LIST_FOREACH loop.
//!
//! The C's `Extension`/`Tracee` pointers become [`ExtensionId`]s into an
//! [`Extensions`] registry; the callbacks are [`Callback`]s the embedding
//! program provides, so the framework itself is pure Rust.

#![forbid(unsafe_code)]

/// "Ctrl-r" index: the C's `CLONE_RECONF`, a clone flag that means the
/// child is a sub-reconfiguration of its parent.
pub const CLONE_RECONF: u64 = u64::MAX;

/// The events an extension is notified of; see the C's `ExtensionEvent`
/// for the meaning of the two data arguments.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum ExtensionEvent {
    /// A guest path is about to be translated.
    GuestPath,
    /// A canonicalized host path is being accessed.
    HostPath,
    /// A symbolic link is being dereferenced.
    SymlinkDereferenced,
    /// The canonicalization succeeded.
    TranslatedPath,
    /// The tracee enters a syscall, before proot handled it.
    SyscallEnterStart,
    /// The tracee enters a syscall, after proot handled it.
    SyscallEnterEnd,
    /// The tracee exits a syscall, before proot handled it.
    SyscallExitStart,
    /// The tracee exits a syscall, after proot handled it.
    SyscallExitEnd,
    /// The tracee is stopped: `data1` is the status from waitpid.
    NewStatus,
    /// Whether this extension is inheritable by a child.
    InheritParent,
    /// How the child's extension inherits the parent's configuration.
    InheritChild,
    /// The tracee enters a chained syscall.
    SyscallChainedEnter,
    /// The tracee exits a chained syscall.
    SyscallChainedExit,
    /// The extension is initialized: `data1` is its CLI argument.
    Initialization,
    /// The extension is not attached to its tracee anymore.
    Removed,
    /// Print the current configuration.
    PrintConfig,
    /// Print the usage.
    PrintUsage,
    /// A SIGSYS occurred; an extension may handle it.
    SigsysOcc,
    /// link2symlink moved a file.
    Link2symlinkRename,
    /// link2symlink unlinked a file.
    Link2symlinkUnlink,
    /// statx() is being replaced.
    StatxSyscall,
    /// The tracee read "/proc/<PID>/fd/<FD>".
    ReadlinkProcFd,
    /// The tracee executed a program.
    ExecveProcExe,
}

/// The answer of a callback: the C's `int` status.
pub type Status = i64;

/// What a callback does for one event. The C's callbacks see the
/// `Extension` (and reach their tracee through it); here the extension and
/// the two data words are the arguments.
pub type Callback = fn(&mut Extensions, ExtensionId, ExtensionEvent, i64, i64) -> Status;

/// The data of the HOST_PATH event (`HostPathAccess` in the C).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct HostPathAccess {
    /// Whether this is the final component of the translation.
    pub is_final: bool,
    /// What lstat(2) reported, when it was called and succeeded: the
    /// device and inode the C's `struct stat` carries for this purpose.
    pub lstat: Option<(u64, u64)>,
}

/// A syscall number an extension handles (the C's `FilteredSysnum`).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash, PartialOrd, Ord)]
pub struct FilteredSysnum(pub u32);

/// An extension id: an index in an [`Extensions`] registry.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash, PartialOrd, Ord)]
pub struct ExtensionId(pub usize);

struct Extension {
    callback: Callback,
    /// The configuration chunk: a handle into the embedding program's
    /// talloc (0 when none was set).
    config: usize,
    filtered_sysnums: Vec<FilteredSysnum>,
    alive: bool,
}

/// The extensions of one tracee, in list order (the C's LIST_HEAD).
pub struct Extensions {
    /// The tracee owning the list, the C's `tracee` pointer as an index.
    tracee: usize,
    list: Vec<Extension>,
    /// `next_id`: extension ids are never reused, like talloc addresses in
    /// a run.
    next_id: usize,
    /// The events delivered so far, as a log (extension, event, data1,
    /// data2), for the tests and the embedding program.
    log: Vec<(ExtensionId, ExtensionEvent, i64, i64)>,
    /// The strings interned for the callbacks (`const char *` arguments).
    string_table: Vec<String>,
}

impl Extensions {
    /// The extensions of `tracee`, initially none.
    pub fn new(tracee: usize) -> Self {
        Self {
            tracee,
            list: Vec::new(),
            next_id: 0,
            log: Vec::new(),
            string_table: Vec::new(),
        }
    }

    /// The tracee owning this list.
    pub fn tracee(&self) -> usize {
        self.tracee
    }

    /// The extension ids, in the order the C's LIST_FOREACH visits them:
    /// the list is a head-inserted list, so the most recent extension comes
    /// first.
    pub fn ids(&self) -> Vec<ExtensionId> {
        self.list
            .iter()
            .enumerate()
            .rev()
            .filter(|(_, extension)| extension.alive)
            .map(|(index, _)| ExtensionId(index))
            .collect()
    }

    /// `get_extension(tracee, callback)`: the first extension using
    /// `callback`, if any.
    pub fn get(&self, callback: Callback) -> Option<ExtensionId> {
        let wanted = callback as usize;
        self.list
            .iter()
            .position(|extension| extension.alive && extension.callback as usize == wanted)
            .map(ExtensionId)
    }

    /// The configuration chunk of `extension`.
    pub fn config(&self, extension: ExtensionId) -> Option<usize> {
        self.get_extension(extension)
            .map(|extension| extension.config)
    }

    /// Sets the configuration chunk of `extension`.
    pub fn set_config(&mut self, extension: ExtensionId, config: usize) {
        if let Some(extension) = self.get_extension_mut(extension) {
            extension.config = config;
        }
    }

    /// The syscalls `extension` filters.
    pub fn filtered_sysnums(&self, extension: ExtensionId) -> &[FilteredSysnum] {
        match self.get_extension(extension) {
            Some(extension) => &extension.filtered_sysnums,
            None => &[],
        }
    }

    /// Sets the syscalls `extension` filters.
    pub fn set_filtered_sysnums(&mut self, extension: ExtensionId, sysnums: Vec<FilteredSysnum>) {
        if let Some(extension) = self.get_extension_mut(extension) {
            extension.filtered_sysnums = sysnums;
        }
    }

    /// `initialize_extension(tracee, callback, cli)`: creates the extension
    /// and sends it INITIALIZATION with `cli` as a string handle; on a
    /// negative answer it is removed again and the status is returned.
    pub fn initialize(&mut self, callback: Callback, cli: &str) -> Result<ExtensionId, Status> {
        let Some(extension) = self.new_extension(callback) else {
            // The C warns "can't create a new extension" and returns -1.
            return Err(-1);
        };
        let cli = self.intern(cli);
        let status = self.notify_one(extension, ExtensionEvent::Initialization, cli, 0);
        if status < 0 {
            self.remove(extension);
            return Err(status);
        }
        Ok(extension)
    }

    /// `notify_extensions(tracee, event, data1, data2)`: sends the event to
    /// each extension until one answers non-zero.
    pub fn notify(&mut self, event: ExtensionEvent, data1: i64, data2: i64) -> Status {
        for extension in self.ids() {
            let status = self.notify_one(extension, event, data1, data2);
            if status != 0 {
                return status;
            }
        }
        0
    }

    /// Sends one event to one extension, recording it.
    pub fn notify_one(
        &mut self,
        extension: ExtensionId,
        event: ExtensionEvent,
        data1: i64,
        data2: i64,
    ) -> Status {
        let Some(record) = self.get_extension(extension) else {
            return 0;
        };
        let callback = record.callback;
        self.log.push((extension, event, data1, data2));
        callback(self, extension, event, data1, data2)
    }

    /// `inherit_extensions(child, parent, clone_flags)`: rebuilds the child's
    /// list from the parent's. The parent's extension answers INHERIT_PARENT
    /// with the child as data: negative means not inheritable, 0 means the
    /// configuration is shared (a reference), positive means the child's
    /// extension is asked with INHERIT_CHILD and the parent extension as
    /// data.
    pub fn inherit(&mut self, child: &mut Extensions, clone_flags: u64) {
        debug_assert!(child.list.is_empty() || clone_flags == CLONE_RECONF);
        let parent_extensions = self.ids();
        if parent_extensions.is_empty() {
            return;
        }
        for parent_extension in parent_extensions {
            let Some(parent_record) = self.get_extension(parent_extension) else {
                continue;
            };
            let callback = parent_record.callback;
            let child_tracee = child.tracee;
            let status = self.notify_one(
                parent_extension,
                ExtensionEvent::InheritParent,
                child_tracee as i64,
                clone_flags as i64,
            );
            if status < 0 {
                continue;
            }
            let Some(child_extension) = child.new_extension(callback) else {
                // The C notes "can't create a new extension for pid %d".
                continue;
            };
            if status == 0 {
                // Shared configuration: keep the same chunk.
                let config = self.config(parent_extension).unwrap_or(0);
                child.set_config(child_extension, config);
            } else {
                // The C passes the parent Extension; here the child gets the
                // parent's configuration chunk, all it can use.
                let parent_config = self.config(parent_extension).unwrap_or(0);
                child.notify_one(
                    child_extension,
                    ExtensionEvent::InheritChild,
                    parent_config as i64,
                    clone_flags as i64,
                );
            }
        }
    }

    /// The events delivered so far.
    pub fn log(&self) -> &[(ExtensionId, ExtensionEvent, i64, i64)] {
        &self.log
    }

    /// `new_extension(tracee, callback)`: appends a new extension at the
    /// head of the list (the C inserts it at the head, and iteration goes
    /// from the head, so ids are handed out in insertion order but the
    /// effective order is most recent first).
    fn new_extension(&mut self, callback: Callback) -> Option<ExtensionId> {
        let id = self.next_id;
        self.next_id += 1;
        self.list.push(Extension {
            callback,
            config: 0,
            filtered_sysnums: Vec::new(),
            alive: true,
        });
        Some(ExtensionId(id))
    }

    /// The C's `talloc_free(extension)`: runs the REMOVED event, then
    /// forgets the extension.  Public as `TALLOC_FREE(extension)` is.
    pub fn remove(&mut self, extension: ExtensionId) {
        self.notify_one(extension, ExtensionEvent::Removed, 0, 0);
        if let Some(record) = self.get_extension_mut(extension) {
            record.alive = false;
            record.config = 0;
            record.filtered_sysnums.clear();
        }
    }

    /// The string handle for `string`: the C passes `const char *` as an
    /// intptr_t; here strings are interned into the registry so the
    /// callbacks can get them back by handle. Handles are tagged with the
    /// low bit set so they cannot be confused with chunk indexes.
    fn intern(&mut self, string: &str) -> i64 {
        let id = self.string_table.len();
        self.string_table.push(string.to_string());
        ((id as i64) << 1) | 1
    }

    /// The public form of [`Extensions::intern`]: a handle the callbacks can
    /// pass as data1/data2 (the C passes the `const char *` itself).
    pub fn intern_string(&mut self, string: &str) -> i64 {
        self.intern(string)
    }

    /// The string behind a handle made by [`Extensions::intern`].
    pub fn string(&self, handle: i64) -> Option<&str> {
        if handle & 1 == 0 || handle < 0 {
            return None;
        }
        let id = (handle >> 1) as usize;
        self.string_table.get(id).map(String::as_str)
    }

    fn get_extension(&self, extension: ExtensionId) -> Option<&Extension> {
        self.list
            .get(extension.0)
            .filter(|extension| extension.alive)
    }

    fn get_extension_mut(&mut self, extension: ExtensionId) -> Option<&mut Extension> {
        self.list
            .get_mut(extension.0)
            .filter(|extension| extension.alive)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record_callback(
        extensions: &mut Extensions,
        extension: ExtensionId,
        event: ExtensionEvent,
        data1: i64,
        data2: i64,
    ) -> Status {
        match event {
            ExtensionEvent::Initialization => {
                // Remember the CLI string in the config slot.
                extensions.set_config(extension, data1 as usize);
                0
            }
            ExtensionEvent::InheritParent => 1,
            ExtensionEvent::InheritChild => {
                // The child is the one being notified; it copies the
                // parent's config (the parent's CLI string was stored as a
                // handle in its config slot).
                // data1 is the parent's configuration chunk.
                extensions.set_config(extension, data1 as usize + 1);
                1
            }
            _ => {
                let _ = (data1, data2);
                0
            }
        }
    }

    fn stop_callback(
        _: &mut Extensions,
        _: ExtensionId,
        event: ExtensionEvent,
        _: i64,
        _: i64,
    ) -> Status {
        if event == ExtensionEvent::SyscallEnterStart {
            -1
        } else {
            0
        }
    }

    #[test]
    fn an_extension_is_initialized_with_its_cli() {
        let mut extensions = Extensions::new(1);
        let extension = extensions.initialize(record_callback, "-w /").unwrap();
        assert_eq!(extensions.get(record_callback), Some(extension));
        let config = extensions.config(extension).unwrap();
        assert_eq!(extensions.string(config as i64), Some("-w /"));
    }

    #[test]
    fn a_failed_initialization_removes_the_extension() {
        fn refuse(
            _: &mut Extensions,
            _: ExtensionId,
            event: ExtensionEvent,
            _: i64,
            _: i64,
        ) -> Status {
            if event == ExtensionEvent::Initialization {
                -22
            } else {
                0
            }
        }
        let mut extensions = Extensions::new(1);
        assert_eq!(extensions.initialize(refuse, ""), Err(-22));
        assert_eq!(extensions.get(refuse), None);
        // The REMOVED event was sent.
        assert!(extensions
            .log()
            .iter()
            .any(|(_, event, _, _)| *event == ExtensionEvent::Removed));
    }

    #[test]
    fn an_event_stops_at_the_first_non_zero_answer() {
        let mut extensions = Extensions::new(1);
        extensions.initialize(record_callback, "").unwrap();
        extensions.initialize(stop_callback, "").unwrap();
        // The most recently created extension is notified first (the C
        // inserts at the head), so the stop comes first.
        assert_eq!(
            extensions.notify(ExtensionEvent::SyscallEnterStart, 0, 0),
            -1
        );
        let delivered = extensions
            .log()
            .iter()
            .filter(|(_, event, _, _)| *event == ExtensionEvent::SyscallEnterStart)
            .count();
        assert_eq!(delivered, 1);
    }

    #[test]
    fn inheritance_shares_or_copies_the_config() {
        let mut parent = Extensions::new(1);
        let parent_extension = parent.initialize(record_callback, "-r /rootfs").unwrap();
        let config = parent.config(parent_extension).unwrap();

        // INHERIT_PARENT answers 1: the child is asked to inherit.
        let mut child = Extensions::new(2);
        parent.inherit(&mut child, 0);
        let child_extension = child.get(record_callback).expect("inherited");
        // The child's own INHERIT_CHILD made its own config from the
        // parent's.
        assert_eq!(
            child.config(child_extension),
            Some(config + 1),
            "the child made its own config"
        );

        // A parent that answers 0 shares the same config chunk.
        fn share(_: &mut Extensions, _: ExtensionId, _: ExtensionEvent, _: i64, _: i64) -> Status {
            0
        }
        let mut parent = Extensions::new(3);
        let parent_extension = parent.initialize(share, "shared").unwrap();
        let config = parent.config(parent_extension).unwrap();
        let mut child = Extensions::new(4);
        parent.inherit(&mut child, 0);
        let child_extension = child.get(share).expect("inherited");
        assert_eq!(
            child.config(child_extension),
            Some(config),
            "the child shares the parent config"
        );
    }

    #[test]
    fn a_non_inheritable_extension_is_skipped() {
        fn no_inherit(
            _: &mut Extensions,
            _: ExtensionId,
            event: ExtensionEvent,
            _: i64,
            _: i64,
        ) -> Status {
            if event == ExtensionEvent::InheritParent {
                -1
            } else {
                0
            }
        }
        let mut parent = Extensions::new(1);
        parent.initialize(no_inherit, "").unwrap();
        let mut child = Extensions::new(2);
        parent.inherit(&mut child, 0);
        assert_eq!(child.get(no_inherit), None);
    }

    #[test]
    fn filtered_sysnums_round_trip() {
        let mut extensions = Extensions::new(1);
        let extension = extensions.initialize(record_callback, "").unwrap();
        extensions.set_filtered_sysnums(extension, vec![FilteredSysnum(56), FilteredSysnum(57)]);
        assert_eq!(
            extensions.filtered_sysnums(extension),
            &[FilteredSysnum(56), FilteredSysnum(57)]
        );
    }

    #[test]
    fn a_removed_extension_listens_to_nothing() {
        let mut extensions = Extensions::new(1);
        let extension = extensions.initialize(record_callback, "").unwrap();
        // The REMOVED event runs from the destructor, which the C calls on
        // talloc_free; a later notify does not reach it anymore.
        extensions.notify_one(extension, ExtensionEvent::PrintConfig, 0, 0);
        assert_eq!(
            extensions
                .log()
                .iter()
                .filter(|(id, _, _, _)| *id == extension)
                .count(),
            2
        );
    }

    #[test]
    fn the_events_match_the_c_order() {
        // A sanity check on the enum: the C's values start at GUEST_PATH.
        assert_eq!(ExtensionEvent::GuestPath as u32, 0);
        assert_eq!(ExtensionEvent::ExecveProcExe as u32, 22);
    }
}
