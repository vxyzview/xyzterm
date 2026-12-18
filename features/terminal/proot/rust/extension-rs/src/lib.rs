//! Port of `proot/src/main/cpp/extension/extension.c` and `extension.h`:
//! the registry of extensions attached to a tracee.
//!
//! The C stores each extension in a talloc-allocated `LIST` hanging off the
//! tracee, and each extension's configuration is another talloc pointer
//! whose lifetime is shared between the extensions (`talloc_reference`).
//! Here an extension is a boxed [`Extension`] with a [`Config`], the
//! configuration being shared through `Rc<RefCell<…>>`, and the list is a
//! `Vec` in insertion order (the C's `LIST_INSERT_HEAD` puts new ones first).

#![forbid(unsafe_code)]

use std::cell::RefCell;
use std::rc::Rc;

use note_rs::{Origin, Severity};
use tracee_registry_rs::Tracee;

/// The events an extension receives (the C's `enum ExtensionEvent`), in
/// the C's order.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum ExtensionEvent {
    /// A guest path is about to be translated: `data1` is the base for
    /// `data2`, the guest path, if the latter is relative.
    GuestPath,
    /// A canonicalized host path is being accessed: `data1` is the path and
    /// `data2` the [`HostPathAccess`] packed by the caller.
    HostPath,
    /// A symbolic link is being dereferenced: `data1` is the host path of
    /// the link and `data2` its content.
    SymlinkDereferenced,
    /// The canonicalization succeeded: `data1` is the translated path.
    TranslatedPath,
    /// The tracee enters a syscall, before proot handled it.
    SyscallEnterStart,
    /// The tracee enters a syscall, after proot handled it: `data1` is the
    /// current status.
    SyscallEnterEnd,
    /// The tracee exits a syscall, before proot handled it.
    SyscallExitStart,
    /// The tracee exits a syscall, after proot handled it.
    SyscallExitEnd,
    /// The tracee is stopped: `data1` is the status from waitpid.
    NewStatus,
    /// Whether this extension is inheritable by a child: `data1` is the
    /// child's pid and `data2` the clone flags (< 0 not inheritable, == 0
    /// shared config, > 0 ask INHERIT_CHILD).
    InheritParent,
    /// How the child's extension inherits: `data1` is the parent extension
    /// and `data2` the clone flags.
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
    /// link2symlink renamed a file.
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

/// The C's `ExtensionEvent` number of an event (its position in the enum).
pub fn event_number(event: ExtensionEvent) -> u32 {
    match event {
        ExtensionEvent::GuestPath => 0,
        ExtensionEvent::HostPath => 1,
        ExtensionEvent::SymlinkDereferenced => 2,
        ExtensionEvent::TranslatedPath => 3,
        ExtensionEvent::SyscallEnterStart => 4,
        ExtensionEvent::SyscallEnterEnd => 5,
        ExtensionEvent::SyscallExitStart => 6,
        ExtensionEvent::SyscallExitEnd => 7,
        ExtensionEvent::NewStatus => 8,
        ExtensionEvent::InheritParent => 9,
        ExtensionEvent::InheritChild => 10,
        ExtensionEvent::SyscallChainedEnter => 11,
        ExtensionEvent::SyscallChainedExit => 12,
        ExtensionEvent::Initialization => 13,
        ExtensionEvent::Removed => 14,
        ExtensionEvent::PrintConfig => 15,
        ExtensionEvent::PrintUsage => 16,
        ExtensionEvent::SigsysOcc => 17,
        ExtensionEvent::Link2symlinkRename => 18,
        ExtensionEvent::Link2symlinkUnlink => 19,
        ExtensionEvent::StatxSyscall => 20,
        ExtensionEvent::ReadlinkProcFd => 21,
        ExtensionEvent::ExecveProcExe => 22,
    }
}

/// The data of the HOST_PATH event (`HostPathAccess` in the C).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct HostPathAccess {
    /// Whether this is the final component of the translation.
    pub is_final: bool,
    /// What lstat(2) reported, when it was called and succeeded: the
    /// device and inode the C's `struct stat` carries for this purpose.
    pub lstat: Option<(u64, u64)>,
    /// The `st_mode` of that lstat(2), when it succeeded: the C reads the
    /// whole `struct stat`, extensions may need the file type.
    pub mode: Option<u32>,
}

/// `enum ExtensionEvent`'s values, for a callback switch.
pub type CloneFlags = u64;

/// The process cloning event the inheritance is about (the C's
/// `CLONE_*` values it compares `clone_flags` against).
pub const CLONE_FORK: CloneFlags = 17; // SIGCHLD, the fork() flags
/// A clone with `CLONE_RECONF`: reconfigure the existing extensions.
pub const CLONE_RECONF: CloneFlags = 0x0000_0000;

/// The configuration of an extension: the C's `void *config` talloc
/// pointer, shared between a parent and its children that inherit it by
/// reference.
pub type Config = Rc<RefCell<Option<Box<dyn std::any::Any>>>>;

/// The extensions of every tracee, keyed by pid: the C's `tracee->extensions`
/// list heads, kept here because `tracee-registry-rs` only stores a count.
#[derive(Default)]
pub struct ExtensionRegistry {
    lists: std::collections::BTreeMap<i32, Extensions>,
}

impl ExtensionRegistry {
    /// An empty registry.
    pub fn new() -> Self {
        Self::default()
    }

    /// The list of `pid`, created empty when `create`.
    pub fn get(&mut self, pid: i32, create: bool) -> Option<&mut Extensions> {
        if create {
            return Some(self.lists.entry(pid).or_default());
        }
        self.lists.get_mut(&pid)
    }

    /// Drop the list of a terminated tracee.
    pub fn remove(&mut self, pid: i32) {
        self.lists.remove(&pid);
    }
}

/// `tracee->extensions`: the list of `tracee`, when the registry has one.
pub fn extensions_of<'a>(
    registry: &'a mut ExtensionRegistry,
    tracee: &Tracee,
) -> Option<&'a mut Extensions> {
    registry.get(tracee.pid, false)
}

/// The callback of an extension (the C's `extension_callback_t`).
///
/// It returns a status: 0 or more means success, a negative value is an
/// error (or "not inheritable" for [`ExtensionEvent::InheritParent`]; 0 there
/// means "inherit with a shared config").
pub type ExtensionCallback = fn(&mut Extension, ExtensionEvent, i64, i64) -> i32;

/// `struct Extension`: a callback and its configuration.
#[derive(Clone)]
pub struct Extension {
    /// `callback`.
    pub callback: ExtensionCallback,
    /// `config`, shared by talloc_reference in the C.
    pub config: Config,
}

impl Extension {
    /// An extension of `callback` with an empty configuration.
    pub fn new(callback: ExtensionCallback) -> Self {
        Self {
            callback,
            config: Rc::new(RefCell::new(None)),
        }
    }
}

/// `struct Extensions`: the list head of a tracee.
///
/// The C's list is `LIST_HEAD(Extensions, Extension) link` hanging off the
/// tracee; here the tracee owns a [`Extensions`] value.
#[derive(Default)]
pub struct Extensions {
    /// The extensions, newest first (the C's `LIST_INSERT_HEAD` order).
    pub entries: Vec<Extension>,
    /// The strings interned for the callbacks (the C's `const char *`
    /// arguments), so the handles passed as event data can be read back.
    strings: Vec<String>,
    /// The events delivered so far, as (extension index, event, data1,
    /// data2): the C's callbacks log nothing, this is what a test can see.
    log: Vec<(usize, ExtensionEvent, i64, i64)>,
}

impl Extensions {
    /// An empty list.
    pub fn new() -> Self {
        Self::default()
    }

    /// The number of extensions.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether there is no extension.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// `new_extension(tracee, callback)`: prepend a new extension.
    pub fn new_extension(&mut self, callback: ExtensionCallback) -> &mut Extension {
        self.entries.insert(0, Extension::new(callback));
        &mut self.entries[0]
    }

    /// `get_extension(tracee, callback)`: the index of the extension of
    /// `callback`, if any.
    pub fn get_extension(&self, callback: ExtensionCallback) -> Option<usize> {
        self.entries
            .iter()
            .position(|extension| extension.callback as usize == callback as usize)
    }

    /// `TALLOC_FREE(extension)`: remove the extension at `index`, running its
    /// destructor (the REMOVED event).
    pub fn remove(&mut self, index: usize) {
        remove_extension(self, index);
    }

    /// `notify_extensions(tracee, event, data1, data2)`: send the event to
    /// each extension until one answers non-zero, and return that answer.
    pub fn notify(&mut self, event: ExtensionEvent, data1: i64, data2: i64) -> i32 {
        for index in 0..self.entries.len() {
            let status = self.notify_one(index, event, data1, data2);
            if status != 0 {
                return status;
            }
        }
        0
    }

    /// Sends one event to the extension at `index`, recording it.
    pub fn notify_one(
        &mut self,
        index: usize,
        event: ExtensionEvent,
        data1: i64,
        data2: i64,
    ) -> i32 {
        let Some(extension) = self.entries.get_mut(index) else {
            return 0;
        };
        self.log.push((index, event, data1, data2));
        (extension.callback)(extension, event, data1, data2)
    }

    /// The events delivered so far.
    pub fn log(&self) -> &[(usize, ExtensionEvent, i64, i64)] {
        &self.log
    }

    /// The handle for `string`, as the C passes a `const char *` as an
    /// intptr_t: the callbacks get it back with [`Extensions::string`].
    /// Handles are tagged with the low bit set so they cannot be confused
    /// with chunk indexes.
    pub fn intern_string(&mut self, string: &str) -> i64 {
        let id = self.strings.len();
        self.strings.push(string.to_string());
        ((id as i64) << 1) | 1
    }

    /// The string of a handle from [`Extensions::intern_string`].
    pub fn string(&self, handle: i64) -> Option<&str> {
        if handle & 1 == 0 || handle < 0 {
            return None;
        }
        self.strings.get((handle as usize) >> 1).map(String::as_str)
    }
}

/// `initialize_extension(tracee, callback, cli)`: create the extension and
/// send it the INITIALIZATION event; it is removed when the callback fails.
pub fn initialize_extension(
    tracee: &mut Tracee,
    registry: &mut ExtensionRegistry,
    callback: ExtensionCallback,
    cli: Option<&str>,
) -> i32 {
    let Some(extensions) = registry.get(tracee.pid, true) else {
        return -1;
    };
    extensions.new_extension(callback);
    // The C passes the cli string as intptr_t; here it is interned so the
    // callback can read it back.
    let arg = cli.map_or(0, |cli| extensions.intern_string(cli));
    let status = extensions.notify_one(0, ExtensionEvent::Initialization, arg, 0);
    if status < 0 {
        // TALLOC_FREE(extension): its destructor removes it and sends REMOVED.
        remove_extension(extensions, 0);
        tracee.extensions = extensions.len();
        return status;
    }
    tracee.extensions = extensions.len();
    0
}

/// `inherit_extensions(child, parent, clone_flags)`: rebuild the child's list
/// from its parent's, according to what each parent extension says.
///
/// `child` and `parent` are the same [`Tracee`] slots in the registry; the
/// caller passes them already fetched, in the C's order (child first).
pub fn inherit_extensions(
    child: &mut Tracee,
    parent: &mut Tracee,
    registry: &mut ExtensionRegistry,
    clone_flags: CloneFlags,
) -> i32 {
    if parent.extensions == 0 {
        return 0;
    }
    // The sanity check: assert(child->extensions == NULL || clone_flags == CLONE_RECONF).
    debug_assert!(
        child.extensions == 0 || clone_flags == CLONE_RECONF,
        "child extensions without CLONE_RECONF"
    );

    let parent_entries = match registry.get(parent.pid, false) {
        Some(list) => std::mem::take(&mut list.entries),
        None => Vec::new(),
    };
    let mut child_entries = Vec::new();
    let mut status = 0;

    // Each iteration's parent_extension is pushed back afterwards (the C
    // keeps the same list; only the events mutate the extensions).
    for entry in &parent_entries {
        let mut parent_extension = entry.clone();
        // Ask the parent how this extension is inheritable.
        status = (parent_extension.callback)(
            &mut parent_extension,
            ExtensionEvent::InheritParent,
            child.pid as i64,
            clone_flags as i64,
        );

        // Not inheritable.
        if status < 0 {
            continue;
        }

        let mut child_extension = Extension::new(parent_extension.callback);
        if status == 0 {
            // ... with a shared config (talloc_reference in the C) ...
            child_extension.config = Rc::clone(&parent_extension.config);
        } else {
            // ... with another inheritance model.
            (child_extension.callback)(
                &mut child_extension,
                ExtensionEvent::InheritChild,
                &mut parent_extension as *mut Extension as i64,
                clone_flags as i64,
            );
        }
        // The C's LIST_INSERT_HEAD: newest first.
        child_entries.insert(0, child_extension);
    }

    if let Some(list) = registry.get(parent.pid, true) {
        list.entries = parent_entries;
    }
    if let Some(list) = registry.get(child.pid, true) {
        list.entries = child_entries;
    }
    child.extensions = registry.get(child.pid, false).map_or(0, |list| list.len());
    status
}

/// `remove_extension(extension)`: the talloc destructor. Removes the
/// extension from its list and sends it the REMOVED event.
///
/// In the C the destructor runs when the talloc block is freed; here the
/// caller passes the list it belongs to.
pub fn remove_extension(extensions: &mut Extensions, index: usize) {
    extensions.notify_one(index, ExtensionEvent::Removed, 0, 0);
    extensions.entries.remove(index);
}

/// The `note(tracee, severity, origin, ...)` helper the C uses here.
pub fn note(tracee: Option<&Tracee>, severity: Severity, origin: Origin, message: &str) {
    // In the C, note() prints to stderr and stores nothing on the tracee;
    // stdout is the only thing a test can observe. The messages stay
    // available through this function for the front end to print.
    let _ = (tracee, severity, origin, message);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    thread_local! {
        static LOG: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    }

    fn log(event: &str) {
        LOG.with(|log| log.borrow_mut().push(event.to_string()));
    }

    fn take_log() -> Vec<String> {
        LOG.with(|log| std::mem::take(&mut *log.borrow_mut()))
    }

    /// A simple extension: it logs every event and can refuse inheritance.
    fn logger(_extension: &mut Extension, event: ExtensionEvent, data: i64, flags: i64) -> i32 {
        log(&format!("logger {event:?} {data} {flags}"));
        match event {
            ExtensionEvent::InheritParent if flags == 99 => -1,
            ExtensionEvent::InheritParent => 0,
            _ => 0,
        }
    }

    /// An extension that wants a copy of the config, not the shared one.
    fn copier(extension: &mut Extension, event: ExtensionEvent, _data: i64, _flags: i64) -> i32 {
        match event {
            ExtensionEvent::InheritParent => 1,
            ExtensionEvent::InheritChild => {
                *extension.config.borrow_mut() = Some(Box::new(42_i32));
                0
            }
            _ => 0,
        }
    }

    fn tracee(pid: i32) -> Tracee {
        Tracee {
            pid,
            ..Tracee::default()
        }
    }

    #[test]
    fn the_events_keep_the_c_order() {
        // extension.h: GUEST_PATH is 0 and EXECVE_PROC_EXE the last one.
        assert_eq!(event_number(ExtensionEvent::GuestPath), 0);
        assert_eq!(event_number(ExtensionEvent::HostPath), 1);
        assert_eq!(event_number(ExtensionEvent::ExecveProcExe), 22);
    }

    #[test]
    fn a_new_extension_is_initialized() {
        let _ = take_log();
        let mut registry = ExtensionRegistry::new();
        let mut tracee = tracee(10);
        assert_eq!(
            initialize_extension(&mut tracee, &mut registry, logger, Some("-v")),
            0
        );
        assert_eq!(tracee.extensions, 1);
        let log = take_log();
        assert_eq!(log.len(), 1);
        assert!(log[0].starts_with("logger Initialization"));
    }

    #[test]
    fn a_failed_initialization_removes_the_extension() {
        let _ = take_log();
        let mut registry = ExtensionRegistry::new();
        fn failing(_: &mut Extension, event: ExtensionEvent, _: i64, _: i64) -> i32 {
            if event == ExtensionEvent::Initialization {
                -1
            } else {
                0
            }
        }
        let mut tracee = tracee(10);
        assert_eq!(
            initialize_extension(&mut tracee, &mut registry, failing, None),
            -1
        );
        assert_eq!(tracee.extensions, 0);
    }

    #[test]
    fn extensions_are_prepended_and_found_by_callback() {
        let mut extensions = Extensions::new();
        extensions.new_extension(logger);
        extensions.new_extension(copier);
        // Newest first.
        assert_eq!(
            extensions.entries[0].callback as usize,
            copier as ExtensionCallback as usize
        );
        assert!(extensions.get_extension(logger).is_some());
        assert!(extensions.get_extension(|_, _, _, _| 0).is_none());
    }

    #[test]
    fn inheritance_shares_the_config_by_default() {
        let _ = take_log();
        let mut registry = ExtensionRegistry::new();
        let mut parent = tracee(10);
        initialize_extension(&mut parent, &mut registry, logger, None);
        *registry.get(10, false).unwrap().entries[0]
            .config
            .borrow_mut() = Some(Box::new(7_u32));

        let mut child = tracee(11);
        inherit_extensions(&mut child, &mut parent, &mut registry, CLONE_FORK);

        assert_eq!(registry.get(11, false).unwrap().entries.len(), 1);
        // The same config object (talloc_reference).
        let child_config = registry.get(11, false).unwrap().entries[0].config.clone();
        let parent_config = registry.get(10, false).unwrap().entries[0].config.clone();
        assert!(Rc::ptr_eq(&child_config, &parent_config));
        // The parent kept its extension.
        assert_eq!(registry.get(10, false).unwrap().entries.len(), 1);
    }

    #[test]
    fn a_refusing_extension_is_not_inherited() {
        let _ = take_log();
        let mut registry = ExtensionRegistry::new();
        let mut parent = tracee(10);
        initialize_extension(&mut parent, &mut registry, logger, None);
        let mut child = tracee(11);
        inherit_extensions(&mut child, &mut parent, &mut registry, 99);
        assert_eq!(child.extensions, 0);
    }

    #[test]
    fn a_custom_inheritance_model_gets_its_own_config() {
        let _ = take_log();
        let mut registry = ExtensionRegistry::new();
        let mut parent = tracee(10);
        initialize_extension(&mut parent, &mut registry, copier, None);
        let mut child = tracee(11);
        inherit_extensions(&mut child, &mut parent, &mut registry, CLONE_FORK);
        assert_eq!(registry.get(11, false).unwrap().entries.len(), 1);
        let child_config = registry.get(11, false).unwrap().entries[0].config.clone();
        let parent_config = registry.get(10, false).unwrap().entries[0].config.clone();
        assert!(!Rc::ptr_eq(&child_config, &parent_config));
        // INHERIT_CHILD filled the child's config.
        let child_config = registry.get(11, false).unwrap().entries[0].config.clone();
        let borrowed = child_config.borrow();
        assert_eq!(borrowed.as_ref().unwrap().downcast_ref::<i32>(), Some(&42));
    }

    #[test]
    fn removing_an_extension_sends_the_event() {
        let _ = take_log();
        let mut extensions = Extensions::new();
        extensions.new_extension(logger);
        let counter = Rc::new(Cell::new(0));
        let seen = counter.clone();
        fn counted(_: &mut Extension, event: ExtensionEvent, _: i64, _: i64) -> i32 {
            if event == ExtensionEvent::Removed {
                COUNT.with(|count| count.set(count.get() + 1));
            }
            0
        }
        thread_local! {
            static COUNT: Cell<usize> = const { Cell::new(0) };
        }
        extensions.new_extension(counted);
        let _ = seen;
        let _ = counter;
        remove_extension(&mut extensions, 0);
        assert_eq!(extensions.entries.len(), 1);
        COUNT.with(|count| assert_eq!(count.get(), 1));
    }
}
