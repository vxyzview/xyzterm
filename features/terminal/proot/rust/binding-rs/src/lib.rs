//! The binding table of proot's `path/binding.c`: a host path and a guest
//! path paired, kept in two sorted lists so the longest matching prefix wins.
//!
//! Ported: `get_binding()`, `get_path_binding()`, `get_root()`,
//! `substitute_binding()`, `remove_binding_from_all_lists()`,
//! `add_induced_bindings()` and the ordering of `insort_binding()` /
//! `insort_binding2()`. The C keeps the bindings in talloc-owned CIRCLEQ
//! lists through three link fields (pending, guest, host); here a [`Binding`]
//! is a plain value and the lists are [`Vec`]s of indices into
//! [`Bindings::bindings`], in the same order the C lists have.
//!
//! Not ported: the talloc hold/free dance (`hold_binding()`,
//! `release_binding()`, `free_binding()`), the tmpfs bookkeeping of
//! `hold_tmpfs()`, and `initialize_bindings()` with its canonicalization of
//! the guest paths: they need a `Tracee`, a file system and the temp
//! directory helpers.

pub mod keep_bound_file;

use path_rs::port::Comparison;
use path_rs::port::compare_paths2;
use path_rs::port::join_paths_bytes;
use path_rs::port::realpath2;
use path_string_rs::belongs_to_guestfs;
use path_string_rs::substitute_path_prefix;

/// The size of the C `PATH_MAX` buffers.
pub const PATH_MAX: usize = 4096;

/// The C's `ENAMETOOLONG`, negated when returned as an error.
const ENAMETOOLONG: i32 = 36;

/// Which list of bindings a path is looked up in, as `Side` in
/// `path/path.h`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Side {
    Guest,
    Host,
    /// Bindings as the user gave them, not canonicalized yet.
    Pending,
}

/// A path with its cached length, as `Path` in `path/path.h`.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Path {
    pub path: Vec<u8>,
    pub length: usize,
}

impl Path {
    pub fn new(path: &[u8]) -> Self {
        Path {
            path: path.to_vec(),
            length: path.len(),
        }
    }

    /// Set the path and its cached length together, as the C does with
    /// `strcpy()` followed by `strlen()`.
    pub fn set(&mut self, path: &[u8]) {
        self.path = path.to_vec();
        self.length = path.len();
    }
}

/// One `Binding` from `path/binding.h`.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Binding {
    pub host: Path,
    pub guest: Path,
    pub need_substitution: bool,
    pub must_exist: bool,
}

impl Binding {
    /// A new binding, both paths set: what `insort_binding3()` builds
    /// before `insort_binding2()` decides `need_substitution`.
    pub fn new(host_path: &[u8], guest_path: &[u8]) -> Self {
        Binding {
            host: Path::new(host_path),
            guest: Path::new(guest_path),
            need_substitution: false,
            must_exist: false,
        }
    }
}

/// The binding lists of one file-system name-space, as `Bindings` (per
/// side) in `path/binding.h`, holding the bindings by index.
#[derive(Clone, Default, Debug)]
pub struct Bindings {
    bindings: Vec<Binding>,
    /// The bindings dropped by `free_binding()`, kept as holes so the
    /// indices of the other bindings don't shift: the C frees them.
    freed: Vec<bool>,
    pending: Vec<usize>,
    guest: Vec<usize>,
    host: Vec<usize>,
}

/// What `get_binding()` found: which binding, and where in the list.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Found {
    pub binding: usize,
    pub position: usize,
}

impl Bindings {
    pub fn new() -> Self {
        Self::default()
    }

    fn list(&self, side: Side) -> &[usize] {
        match side {
            Side::Guest => &self.guest,
            Side::Host => &self.host,
            Side::Pending => &self.pending,
        }
    }

    fn list_mut(&mut self, side: Side) -> &mut Vec<usize> {
        match side {
            Side::Guest => &mut self.guest,
            Side::Host => &mut self.host,
            Side::Pending => &mut self.pending,
        }
    }

    /// The bindings in `side`'s list, in order.
    pub fn entries(&self, side: Side) -> Vec<&Binding> {
        self.list(side).iter().map(|&i| &self.bindings[i]).collect()
    }

    /// The number of bindings `side`'s list holds.
    pub fn len(&self, side: Side) -> usize {
        self.list(side).len()
    }

    pub fn is_empty(&self, side: Side) -> bool {
        self.list(side).is_empty()
    }

    /// The binding at `position` in `side`'s list.
    pub fn binding(&self, side: Side, position: usize) -> &Binding {
        &self.bindings[self.list(side)[position]]
    }

    /// The `index`-th binding, by its index in the table (not in a list).
    pub fn binding_at(&self, index: usize) -> &Binding {
        &self.bindings[index]
    }

    /// The index of the last pending binding, the one `initialize_bindings()`
    /// would initialize next (`CIRCLEQ_LAST` of the pending list).
    pub fn pending_last(&self) -> Option<usize> {
        self.pending.last().copied()
    }

    /// Drop the last pending binding from the pending list, as the C's
    /// `initialize_bindings()` leaves it once initialized (the whole list is
    /// freed at the end; the binding itself stays in the table).
    pub fn pop_pending(&mut self) -> Option<usize> {
        self.pending.pop()
    }

    /// Port of `get_binding()`: the first binding of `side` whose path is a
    /// prefix of `path` (longest first, the lists are sorted), skipping a
    /// host-side false positive when `path` belongs to the guest rootfs.
    ///
    /// The C asserts `path` is absolute and that `side` is not pending; here
    /// a pending lookup finds nothing.
    pub fn get_binding(&self, side: Side, path: &[u8]) -> Option<Found> {
        for (position, &binding_index) in self.list(side).iter().enumerate() {
            let binding = &self.bindings[binding_index];
            let reference = match side {
                Side::Guest => &binding.guest,
                Side::Host => &binding.host,
                // The C asserts on PENDING here.
                Side::Pending => return None,
            };

            let comparison = compare_paths2(&reference.path, path);
            if !matches!(
                comparison,
                Comparison::PathsAreEqual | Comparison::Path1IsPrefix
            ) {
                continue;
            }

            // Avoid false positive when a prefix of the rootfs is
            // used as an asymmetric binding, ex.:
            //
            //     proot -m /usr:/location /usr/local/slackware
            //
            // `get_root()` is only called on the host side, as the C's
            // short-circuit evaluation does.
            if side == Side::Host
                && compare_paths2(self.root().unwrap_or(b"/"), b"/") != Comparison::PathsAreEqual
                && belongs_to_guestfs(self.root().unwrap_or(b"/"), path)
            {
                continue;
            }

            return Some(Found {
                binding: binding_index,
                position,
            });
        }

        None
    }

    /// Port of `get_path_binding()`: the side's path of the binding
    /// `get_binding()` found for `path`.
    pub fn get_path_binding(&self, side: Side, path: &[u8]) -> Option<&[u8]> {
        let found = self.get_binding(side, path)?;
        let binding = &self.bindings[found.binding];
        match side {
            Side::Guest => Some(&binding.guest.path),
            Side::Host => Some(&binding.host.path),
            // The C asserts on PENDING here.
            Side::Pending => None,
        }
    }

    /// Port of `get_root()`: the host path of the guest rootfs, that is, the
    /// host path of the last binding of the guest list, or of the pending
    /// list while the bindings are not initialized yet. `None` when there is
    /// no such binding.
    ///
    /// The C asserts the last guest binding is the "/" one, but asserts are
    /// compiled out in the Release build (NDEBUG), and the oracle recorded
    /// what it really does: with only non-root bindings it returns the host
    /// path of the last one (ex. `/usr`, which then makes every host lookup
    /// under it hit the rootfs false-positive guard). On an empty guest list
    /// the C reads past the list head instead; `None` stands for that.
    pub fn root(&self) -> Option<&[u8]> {
        if self.guest.is_empty() {
            let &last = self.pending.last()?;
            let binding = &self.bindings[last];
            if compare_paths2(&binding.guest.path, b"/") != Comparison::PathsAreEqual {
                return None;
            }
            return Some(&binding.host.path);
        }

        let last = &self.bindings[*self.guest.last().unwrap()];
        Some(&last.host.path)
    }

    /// Port of `substitute_binding()`: substitute the guest path (if any)
    /// with the host path in `path`, or the other way around on the host
    /// side.
    ///
    /// Returns `Err(-ENOENT)` when no binding matches, `Ok(0)` for a
    /// symmetric binding (a binding location, no substitution needed), and
    /// `Ok(1)` when the prefix was substituted.
    ///
    /// Like the C, an `-ENAMETOOLONG` from `substitute_path_prefix()` is
    /// ignored: the path is then left unchanged and 1 is still returned.
    pub fn substitute_binding(&self, side: Side, path: &mut Vec<u8>) -> Result<i32, i32> {
        let found = self.get_binding(side, path).ok_or(-2)?; // -ENOENT
        let binding = &self.bindings[found.binding];

        // Is it a "symetric" binding?
        if !binding.need_substitution {
            return Ok(0);
        }

        let (reference, reverse_reference) = match side {
            Side::Guest => (&binding.guest, &binding.host),
            Side::Host => (&binding.host, &binding.guest),
            // The C asserts on PENDING here.
            Side::Pending => return Err(-13), // -EACCES
        };

        if let Ok(substituted) =
            substitute_path_prefix(path, reference.length, &reverse_reference.path)
        {
            *path = substituted;
        }

        Ok(1)
    }

    /// Port of `free_binding()`: drop the binding at `index` from every
    /// list and from the store (as a hole: the C frees it).
    pub fn free_binding(&mut self, index: usize) {
        self.remove_from_all_lists(index);
        self.freed[index] = true;
    }

    /// Port of `new_binding()`: make a binding from the user's host and
    /// guest paths (the guest part defaults to the host one; a relative
    /// guest path is taken from the working directory) and insert it in the
    /// pending list.
    ///
    /// `/proc/self/...` host paths are kept as they are: "self" has to be
    /// resolved by the kernel at syscall time, relative to the tracee, not by
    /// realpath(3) now, relative to proot. `cwd` is the tracee's working
    /// directory, read only for a relative guest path.
    ///
    /// Returns `Err(-errno)` when the binding can't be made (a host path that
    /// doesn't resolve, a guest path too long...), which the caller notes
    /// unless `PROOT_IGNORE_MISSING_BINDINGS` is set and `must_exist` is.
    pub fn new_binding(
        &mut self,
        host: &[u8],
        guest: Option<&[u8]>,
        cwd: impl FnOnce() -> Result<Vec<u8>, i32>,
        must_exist: bool,
    ) -> Result<usize, i32> {
        const PROC_SELF: &[u8] = b"/proc/self";

        let host_path = if host.starts_with(PROC_SELF)
            && (host.len() == PROC_SELF.len() || host[PROC_SELF.len()] == b'/')
        {
            if host.len() >= PATH_MAX {
                return Err(-ENAMETOOLONG);
            }
            host.to_vec()
        } else {
            realpath2(host, true)?
        };

        // Symmetric binding?
        let guest = guest.unwrap_or(host);

        // When not absolute, assume the guest path is relative to the
        // working directory, as with `-b .` for instance.
        let base: Vec<u8> = if guest.first() == Some(&b'/') {
            b"/".to_vec()
        } else {
            cwd()?
        };

        let guest_path = join_paths_bytes(&base, guest).map_err(|_| -ENAMETOOLONG)?;

        let index = self.bindings.len();
        self.bindings.push(Binding {
            host: Path::new(&host_path),
            guest: Path::new(&guest_path),
            need_substitution: false,
            must_exist,
        });
        self.freed.push(false);
        // Keep the list of bindings specified by the user ordered, for the
        // sake of consistency: binding to "/" has to be last.
        self.insort_binding(Side::Pending, index);
        Ok(index)
    }

    /// Port of `initialize_binding()`: canonicalize the guest part of a
    /// pending binding, then insert it in the guest and host lists.
    ///
    /// All bindings but "/" are canonicalized (the exception is required to
    /// bootstrap it), in the guest namespace through `host` (the tracee's
    /// rootfs); a trailing "!" asks for the final component not to be
    /// dereferenced, and so does a host path that is a directory (the tracee
    /// must perceive a symlink guest target as a directory). The finality is
    /// chopped as `substitute_binding()` expects it.
    ///
    /// `host_mode` is `lstat(host)`'s mode (`None` on error), which gives
    /// `glue_type` (S_IFREG for anything that isn't a directory, as
    /// `build_glue()` can't make devices or links): it is put in
    /// `glue_type`, then reset to 0. Returns the -errno of a
    /// canonicalization that failed (the binding is left out), 0 otherwise.
    pub fn initialize_binding<H: path_canon_rs::Host>(
        &mut self,
        index: usize,
        host: &mut H,
        host_mode: Option<u32>,
        glue_type: &mut u32,
    ) -> i32 {
        const S_IFMT: u32 = 0o170000;
        const S_IFDIR: u32 = 0o040000;
        const S_IFLNK: u32 = 0o120000;
        const S_IFCHR: u32 = 0o020000;
        const S_IFBLK: u32 = 0o060000;

        if compare_paths2(&self.bindings[index].guest.path, b"/") != Comparison::PathsAreEqual {
            let mut path = String::from_utf8_lossy(&self.bindings[index].guest.path).into_owned();
            let length = path.len();
            debug_assert!(length > 0);

            // Does the user explicitly tell not to dereference the guest
            // path?
            let mut dereference = path.as_bytes()[length - 1] != b'!';
            if !dereference {
                path.truncate(length - 1);
            }

            // Initial state before canonicalization.
            self.bindings[index].guest.set(b"/");

            // Remember the type of the final component, it will be used in
            // build_glue() later: a symlink host is coerced to S_IFREG like
            // char/block devices.
            *glue_type = match host_mode {
                Some(mode) if mode & S_IFMT == S_IFDIR => S_IFDIR,
                Some(mode) if !matches!(mode & S_IFMT, S_IFBLK | S_IFCHR | S_IFLNK) => {
                    mode & S_IFMT
                }
                _ => 0o100000, // S_IFREG
            };

            // When the source is a directory but the guest target is a
            // symlink, the tracee must perceive the target as a directory:
            // keep the literal target path.
            if host_mode.is_some_and(|mode| mode & S_IFMT == S_IFDIR) {
                dereference = false;
            }

            // Sanitize the guest path of the binding within the alternate
            // rootfs, since substitute_binding() assumes it.
            let mut guest_path = String::from("/");
            if let Err(status) =
                path_canon_rs::canonicalize(host, &path, dereference, &mut guest_path, 0)
            {
                self.bindings[index].guest.set(b"/");
                return status;
            }

            // Remove the trailing "/" or "/." as expected by
            // substitute_binding().
            let chopped = path_string_rs::chop_finality(&guest_path);
            self.bindings[index].guest.set(chopped.as_bytes());

            // Disable definitively the creation of the glue for this binding.
            *glue_type = 0;
        }

        self.insort_binding2(index);
        0
    }

    /// The pending half of `new_binding()`: add the binding to the table and
    /// to the pending list, for `initialize_binding()` to canonicalize and
    /// then insert in the guest and host lists. The host path is taken as
    /// given (the caller resolves it, as `new_binding()` does with realpath).
    pub fn insort_pending_binding(&mut self, host_path: &[u8], guest_path: &[u8]) -> usize {
        let index = self.bindings.len();
        self.bindings.push(Binding::new(host_path, guest_path));
        self.freed.push(false);
        self.insort_binding(Side::Pending, index);
        index
    }

    /// Port of `insort_binding3()` followed by `insort_binding2()`: create
    /// a binding and insert it in the guest and host lists, sorted so the
    /// longest path comes first. The index of the new binding is returned.
    pub fn insort_binding3(&mut self, host_path: &[u8], guest_path: &[u8]) -> usize {
        let index = self.bindings.len();
        self.bindings.push(Binding::new(host_path, guest_path));
        self.freed.push(false);
        self.insort_binding2(index);
        index
    }

    /// Port of `insort_binding2()`: decide whether substitution is needed,
    /// then insert the binding in the guest and host lists.
    pub fn insort_binding2(&mut self, index: usize) {
        self.bindings[index].need_substitution = compare_paths2(
            &self.bindings[index].host.path,
            &self.bindings[index].guest.path,
        ) != Comparison::PathsAreEqual;

        self.insort_binding(Side::Guest, index);
        self.insort_binding(Side::Host, index);
    }

    /// Port of `insort_binding()`: insert `index` in `side`'s list, sorted
    /// by decreasing path length (the C's `compare_paths2()` order), so
    /// nested bindings are substituted deterministically.
    ///
    /// On a duplicate guest path the new binding replaces the old one (the
    /// last binding is active) and the old one is removed from every list,
    /// as `free_binding()` does. On the host side the first inserted
    /// binding stays first, as `copy_bindings()` relies on.
    pub fn insort_binding(&mut self, side: Side, index: usize) {
        let mut previous: Option<usize> = None; // position in the list
        // The C starts `next` at the first element, not at the head, so the
        // "deepest container" update below never fires for a non-empty list:
        // a binding contained by any other is inserted at the head.
        let mut next: Option<usize> = if self.list(side).is_empty() {
            None
        } else {
            Some(0)
        };
        let mut replace: Option<(usize, usize)> = None; // (position, old binding)

        let mut position = 0;
        while position < self.list(side).len() {
            let iterator = self.list(side)[position];
            let (binding_path, iterator_path) = {
                let binding = &self.bindings[index];
                let iterator = &self.bindings[iterator];
                match side {
                    Side::Pending | Side::Guest => (&binding.guest, &iterator.guest),
                    Side::Host => (&binding.host, &iterator.host),
                }
            };

            let comparison = compare_paths2(&binding_path.path, &iterator_path.path);
            match comparison {
                Comparison::PathsAreEqual => {
                    if side == Side::Host {
                        previous = Some(position);
                    } else {
                        // Replace this iterator with the new binding.
                        replace = Some((position, iterator));
                        break;
                    }
                }
                // The new binding contains the iterator.
                Comparison::Path1IsPrefix => previous = Some(position),
                // The iterator contains the new binding: use the deepest
                // container. In the C, `next` is the first element already,
                // so this only sets it when the list was empty.
                Comparison::Path2IsPrefix => {
                    if next.is_none() {
                        next = Some(position);
                    }
                }
                Comparison::PathsAreNotComparable => {}
            }

            position += 1;
        }

        if let Some((position, old)) = replace {
            self.list_mut(side)[position] = index;
            self.remove_from_all_lists(old);
            return;
        }

        let list = self.list_mut(side);
        if let Some(previous) = previous {
            list.insert(previous + 1, index);
        } else if let Some(next) = next {
            list.insert(next, index);
        } else {
            list.insert(0, index);
        }
    }

    /// Port of `add_induced_bindings()`: add the bindings induced by
    /// `new_binding` when the tracee is being sub-reconfigured.
    ///
    /// For example, if the previous configuration ("-r /rootfs1") contains
    /// `-b /home/ced:/usr/local/ced` and the current one ("-r /rootfs2")
    /// introduces `-b /usr:/media`, then `-b /home/ced:/media/local/ced` is
    /// induced.
    ///
    /// `old` holds the bindings of the tracee being reconfigured; its guest
    /// list is walked. `detranslate_path` turns a host path into a guest one
    /// (the C's `detranslate_path(tracee->reconf.tracee, path, NULL)`), and
    /// `verbose` gets the level-2 messages. Returns the indices of the
    /// induced bindings.
    pub fn add_induced_bindings<D>(
        &mut self,
        new_binding: usize,
        old: &Bindings,
        mut detranslate_path: D,
        mut verbose: impl FnMut(&str),
    ) -> Vec<usize>
    where
        D: FnMut(&mut Vec<u8>) -> Result<isize, i32>,
    {
        let mut induced = Vec::new();

        // PRoot has already converted "-b /usr:/media" into
        // "-b /rootfs1/usr:/media" so the host part is really a host path.
        // Here it is converted back to "/usr", as the comparison can't be
        // made on "/rootfs1/usr".
        let mut path = self.bindings[new_binding].host.path.clone();
        if detranslate_path(&mut path).is_err() {
            return induced;
        }

        for old_binding in old.entries(Side::Guest) {
            // A common path prefix between the new and old bindings:
            //
            //   -b /home/ced:[/usr]/local/ced
            //   -b [/usr]:/media
            if compare_paths2(&path, &old_binding.guest.path) != Comparison::Path1IsPrefix {
                continue;
            }

            // Convert the path of the induced binding to the new namespace:
            // "/usr/local/ced" becomes "/media/local/ced".
            let mut prefix_length = path.len();
            if prefix_length == 1 {
                prefix_length = 0;
            }

            let Ok(path2) = join_paths_bytes(
                &self.bindings[new_binding].guest.path,
                &old_binding.guest.path[prefix_length..],
            ) else {
                continue;
            };

            verbose(&format!(
                "induced binding: {}:{} (old) & {}:{} (new) -> {}:{} (induced)",
                String::from_utf8_lossy(&old_binding.host.path),
                String::from_utf8_lossy(&old_binding.guest.path),
                String::from_utf8_lossy(&path),
                String::from_utf8_lossy(&self.bindings[new_binding].guest.path),
                String::from_utf8_lossy(&old_binding.host.path),
                String::from_utf8_lossy(&path2),
            ));

            let index = self.bindings.len();
            self.bindings
                .push(Binding::new(&old_binding.host.path, &path2));
            self.freed.push(false);
            self.insort_binding2(index);
            induced.push(index);
        }

        induced
    }

    /// Port of `remove_binding_from_all_lists()`: unlink a binding from
    /// the pending, guest and host lists (the C frees it afterwards).
    /// Returns how many lists it was linked in.
    pub fn remove_binding_from_all_lists(&mut self, index: usize) -> usize {
        let mut removed = 0;
        for side in [Side::Pending, Side::Guest, Side::Host] {
            let list = self.list_mut(side);
            let before = list.len();
            list.retain(|&i| i != index);
            removed += before - list.len();
        }
        removed
    }

    fn remove_from_all_lists(&mut self, index: usize) {
        self.remove_binding_from_all_lists(index);
    }

    /// Port of `insort_host_only_binding()`: make a binding that stays in
    /// the host list only (see [`copy_bindings()`]).
    pub fn insort_host_only_binding(&mut self, host_path: &[u8], guest_path: &[u8]) -> usize {
        let index = self.bindings.len();
        self.bindings.push(Binding::new(host_path, guest_path));
        self.freed.push(false);
        self.bindings[index].need_substitution = compare_paths2(
            &self.bindings[index].host.path,
            &self.bindings[index].guest.path,
        ) != Comparison::PathsAreEqual;
        self.insort_binding(Side::Host, index);
        index
    }

    /// Port of `copy_bindings()`: a new table with a copy of each binding of
    /// `from`'s host list, in the same order. A binding that is in the host
    /// list only stays there only.
    ///
    /// The copies belong to the new table's guest list, so that removing
    /// them from the lists (as `free_binding()`) does not free the
    /// originals: they are independent entries here.
    pub fn copy_bindings(from: &Bindings) -> Bindings {
        let mut copy = Bindings::new();
        for binding in from.entries(Side::Host) {
            if from
                .list(Side::Guest)
                .iter()
                .any(|&i| std::ptr::eq(&from.bindings[i], binding))
            {
                copy.insort_binding3(&binding.host.path, &binding.guest.path);
            } else {
                copy.insort_host_only_binding(&binding.host.path, &binding.guest.path);
            }
        }
        copy
    }

    /// Port of `static void print_bindings(const Tracee *tracee)`
    /// (`path/binding.c`): the guest list of bindings, one per line, as
    /// `binding = host` when the host and guest paths are equal and
    /// `binding = host:guest` otherwise.
    pub fn print_bindings(&self) -> Vec<String> {
        self.entries(Side::Guest)
            .into_iter()
            .map(|binding| {
                if path_rs::port::compare_paths2(&binding.host.path, &binding.guest.path)
                    == path_rs::port::Comparison::PathsAreEqual
                {
                    format!("binding = {}", String::from_utf8_lossy(&binding.host.path))
                } else {
                    format!(
                        "binding = {}:{}",
                        String::from_utf8_lossy(&binding.host.path),
                        String::from_utf8_lossy(&binding.guest.path)
                    )
                }
            })
            .collect()
    }

    /// Port of `initialize_bindings()`: canonicalize each pending binding
    /// (the one to "/" first, since it bootstraps the canonicalization) and
    /// insert it in the guest and host lists, adding the induced bindings
    /// of a sub-reconfiguration as it goes. The pending list is emptied.
    ///
    /// `old` is the configuration being reconfigured (`tracee->reconf.tracee`),
    /// with `detranslate_path` turning a host path into its guest one;
    /// `verbose` gets the level-2 messages.
    pub fn initialize_bindings<H: path_canon_rs::Host, D>(
        &mut self,
        host: &mut H,
        mut host_mode: impl FnMut(&[u8]) -> Option<u32>,
        old: Option<&Bindings>,
        mut detranslate_path: D,
        mut verbose: impl FnMut(&str),
    ) -> Result<(), i32>
    where
        D: FnMut(&mut Vec<u8>) -> Result<isize, i32>,
    {
        // The binding to "/" has to be installed before the others, as it is
        // required to canonicalize them.
        while let Some(&index) = self.list(Side::Pending).last() {
            // The last pending binding is the one to "/" (see
            // insort_binding()); it bootstraps the canonicalization.

            let mode = host_mode(&self.bindings[index].host.path);
            let mut glue_type = mode.unwrap_or(0o100000);
            let _ = self.initialize_binding(index, host, mode, &mut glue_type);

            // Add induced bindings on sub-reconfiguration.
            if let Some(old) = old {
                self.add_induced_bindings(index, old, &mut detranslate_path, &mut verbose);
            }

            // The C walks the list backwards and unlinks nothing until the
            // end (TALLOC_FREE of the pending list afterwards); popping the
            // last entry here is the same order.
            self.list_mut(Side::Pending).pop();
        }

        // TALLOC_FREE(tracee->fs->bindings.pending);
        // The list is already empty here (the entries were popped); the C
        // frees the list itself, which a Vec doesn't need.

        // if (tracee->verbose > 0) print_bindings(tracee); the caller decides
        // from the verbosity, the lines are its to print.
        for line in self.print_bindings() {
            verbose(&line);
        }

        Ok(())
    }
}

impl Bindings {
    /// Port of `static void remove_bindings(Bindings *bindings, Side side)`
    /// (`path/binding.c`): unlink every binding of the `side` list and empty
    /// the table, as the C's `bzero(bindings, sizeof(Bindings))` does.
    ///
    /// The C unlinks the list's entries one by one through `side`'s link;
    /// since the table is cleared afterwards, the effect is that every
    /// binding is dropped.  Returns the number of bindings that were in the
    /// list.
    /// Port of `is_bound()`: whether a binding of the host list is exactly
    /// `path`, and (when `guest_path` is given) through that guest path.
    pub fn is_bound(&self, path: &[u8], guest_path: Option<&[u8]>) -> bool {
        self.entries(Side::Host).into_iter().any(|binding| {
            binding.host.length == path.len()
                && binding.host.path == path
                && guest_path.is_none_or(|guest_path| {
                    compare_paths2(&binding.guest.path, guest_path) == Comparison::PathsAreEqual
                })
        })
    }

    /// Whether a binding of the host list lies in `path`, that is, its host
    /// path is `path` or below it: what `get_tmpfs()` checks a binding
    /// against the tmpfs list for. A table with no such binding doesn't hold
    /// the tmpfs any more.
    pub fn has_binding_in(&self, path: &[u8]) -> bool {
        self.entries(Side::Host).into_iter().any(|binding| {
            matches!(
                compare_paths2(path, &binding.host.path),
                Comparison::PathsAreEqual | Comparison::Path1IsPrefix
            )
        })
    }

    /// Port of `move_bindings()`: make the bindings to the host path `path`
    /// lead to `kept`, where the file was moved (a temp file the bindings
    /// hold, see `keep_bound_file()`), with the substitution flag of the
    /// new pair. The host list is re-sorted as each moved binding is put
    /// back in it.
    pub fn move_bindings(&mut self, path: &[u8], kept: &[u8]) -> usize {
        let moved: Vec<usize> = self
            .host
            .iter()
            .copied()
            .filter(|&index| {
                let binding = &self.bindings[index];
                binding.host.length == path.len() && binding.host.path == path
            })
            .collect();
        for &index in &moved {
            let position = self.host.iter().position(|&i| i == index).unwrap();
            self.host.remove(position);

            let binding = &mut self.bindings[index];
            binding.host.set(kept);
            binding.need_substitution = compare_paths2(&binding.host.path, &binding.guest.path)
                != Comparison::PathsAreEqual;

            self.insort_binding(Side::Host, index);
        }
        moved.len()
    }

    /// Port of `free_host_only_bindings()`: free the bindings of the host
    /// list that are in no other list.
    pub fn free_host_only_bindings(&mut self) -> usize {
        let mut freed = 0;
        for position in (0..self.host.len()).rev() {
            let index = self.host[position];
            if !self.pending.contains(&index) && !self.guest.contains(&index) {
                self.host.remove(position);
                self.freed[index] = true;
                freed += 1;
            }
        }
        freed
    }

    /// Port of the destructors of the lists of bindings: `remove_bindings()`
    /// of each side. The C has one per side (`remove_pending_bindings()`,
    /// `remove_guest_bindings()`, `remove_host_bindings()`), each an
    /// independent talloc destructor.
    pub fn remove_all_bindings(&mut self) -> [usize; 3] {
        [
            self.remove_bindings(Side::Pending),
            self.remove_bindings(Side::Guest),
            self.remove_bindings(Side::Host),
        ]
    }

    /// Port of `remove_bindings()`, the destructor of one side's list: the C
    /// frees every binding of the list; here the list, and the bindings only
    /// it holds, are dropped.
    pub fn remove_bindings(&mut self, side: Side) -> usize {
        let removed = self.list_mut(side).len();
        self.bindings.clear();
        self.freed.clear();
        self.pending.clear();
        self.guest.clear();
        self.host.clear();
        removed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(bindings: &Bindings, side: Side) -> Vec<&[u8]> {
        bindings
            .entries(side)
            .iter()
            .map(|b| match side {
                Side::Guest => b.guest.path.as_slice(),
                Side::Host => b.host.path.as_slice(),
                Side::Pending => b.guest.path.as_slice(),
            })
            .collect()
    }

    #[test]
    fn a_freed_binding_leaves_every_list() {
        let mut bindings = Bindings::new();
        bindings.insort_binding3(b"/", b"/");
        let usr = bindings.insort_binding3(b"/usr", b"/usr");
        bindings.insort_binding3(b"/usr/bin", b"/usr/bin");
        assert_eq!(bindings.len(Side::Guest), 3);

        bindings.free_binding(usr);
        assert_eq!(bindings.len(Side::Guest), 2);
        assert_eq!(bindings.len(Side::Host), 2);
        assert_eq!(
            paths(&bindings, Side::Guest),
            vec![b"/usr/bin".as_slice(), b"/".as_slice()]
        );
        // The other bindings keep their indices.
        assert_eq!(
            bindings
                .get_binding(Side::Guest, b"/usr/bin/x")
                .unwrap()
                .binding,
            2
        );
    }

    /// A host whose tree is a list of existing directories.
    struct FakeHost {
        tree: Vec<String>,
    }

    impl path_canon_rs::Host for FakeHost {
        fn substitute_binding(&mut self, guest_path: &mut String) -> Result<(), i32> {
            *guest_path = format!("/rootfs{guest_path}");
            Ok(())
        }

        fn lstat(&mut self, host_path: &str) -> Result<u32, i32> {
            if self.tree.iter().any(|path| path == host_path) {
                Ok(0o040755)
            } else {
                Err(-2)
            }
        }

        fn readlink(&mut self, _host_path: &str) -> Option<String> {
            None
        }

        fn readlink_proc(
            &mut self,
            _scratch_path: &str,
            _proc_base: &str,
            _component: &str,
            _comparison: path_rs::port::Comparison,
        ) -> (i32, Option<String>) {
            (0, None)
        }

        fn detranslate_path(&mut self, path: &mut String, _referrer: &str) -> Result<(), i32> {
            let stripped = path.strip_prefix("/rootfs").unwrap_or(path);
            *path = stripped.to_string();
            Ok(())
        }
    }

    #[test]
    fn a_copy_keeps_the_host_order_and_host_only_bindings() {
        let mut from = Bindings::new();
        from.insort_binding3(b"/usr", b"/usr");
        from.insort_binding3(b"/data", b"/mnt");
        // A binding of the host list only.
        from.insort_host_only_binding(b"/proc", b"/proc");

        let copy = Bindings::copy_bindings(&from);
        assert_eq!(copy.len(Side::Host), 3);
        // The host-only one is not in the guest list of the copy either.
        assert_eq!(copy.len(Side::Guest), 2);
        assert!(
            copy.entries(Side::Guest)
                .iter()
                .all(|b| b.host.path != b"/proc")
        );

        // Of the bindings of the same host path, the first inserted stays
        // first, so get_binding() picks the same one as in `from`.
        let mut from = Bindings::new();
        from.insort_binding3(b"/", b"/");
        from.insort_binding3(b"/data", b"/mnt/one");
        from.insort_binding3(b"/data", b"/mnt/two");
        let copy = Bindings::copy_bindings(&from);
        assert_eq!(
            copy.get_binding(Side::Host, b"/data/x").unwrap().position,
            from.get_binding(Side::Host, b"/data/x").unwrap().position
        );

        // The copies are independent of the originals.
        let mut copy = copy;
        copy.free_binding(0);
        assert_eq!(from.len(Side::Host), 3);
    }

    #[test]
    fn the_pending_bindings_are_initialized_root_first() {
        let mut bindings = Bindings::new();
        let cwd = || Ok(b"/".to_vec());
        bindings
            .new_binding(b"/usr", Some(b"/usr"), cwd, true)
            .unwrap();
        bindings.new_binding(b"/", Some(b"/"), cwd, true).unwrap();

        let mut host = FakeHost {
            tree: vec![
                "/rootfs".to_string(),
                "/rootfs/usr".to_string(),
                "/usr".to_string(),
                "/".to_string(),
            ],
        };
        // Modes read from the tree by the same host.
        let modes: std::collections::BTreeMap<Vec<u8>, Option<u32>> = host
            .tree
            .clone()
            .into_iter()
            .map(|path| (path.into_bytes(), Some(0o040755)))
            .collect();
        let mode = |path: &[u8]| modes.get(path).copied().flatten();
        let logs = std::cell::RefCell::new(Vec::new());

        bindings
            .initialize_bindings(
                &mut host,
                mode,
                None,
                |_| Err(-2),
                |message| {
                    logs.borrow_mut().push(message.to_string());
                },
            )
            .unwrap();

        // The pending list is emptied, both bindings are in the lists.
        assert!(bindings.entries(Side::Pending).is_empty());
        // The binding to "/" was initialized first, the other next to it.
        let roots: Vec<&[u8]> = bindings
            .entries(Side::Guest)
            .iter()
            .map(|b| b.guest.path.as_slice())
            .collect();
        assert!(roots.contains(&b"/usr".as_slice()));
        assert!(roots.contains(&b"/".as_slice()));
        assert_eq!(bindings.len(Side::Guest), 2);
        assert_eq!(bindings.len(Side::Host), 2);
        // Sorted by decreasing path length: "/usr" first.
        assert_eq!(paths(&bindings, Side::Host), vec![b"/usr".as_slice(), b"/"]);
        // print_bindings(): the guest list, "binding = host" for the ones
        // whose host and guest paths are equal.
        let logs = logs.borrow();
        assert_eq!(logs.len(), 2);
        assert!(logs.contains(&"binding = /usr".to_string()));
        assert!(logs.contains(&"binding = /".to_string()));
    }

    #[test]
    fn a_moved_binding_leads_to_the_kept_file() {
        let mut bindings = Bindings::new();
        bindings.insort_binding3(b"/", b"/");
        bindings.insort_binding3(b"/data", b"/mnt/data");
        bindings.insort_binding3(b"/data", b"/mnt/other");

        assert!(bindings.is_bound(b"/data", None));
        assert!(bindings.is_bound(b"/data", Some(b"/mnt/data")));
        assert!(!bindings.is_bound(b"/data", Some(b"/mnt/none")));
        assert!(!bindings.is_bound(b"/dat", None));

        // Both bindings to /data now lead to the kept file.
        assert_eq!(bindings.move_bindings(b"/data", b"/tmp/kept-1"), 2);
        assert!(!bindings.is_bound(b"/data", None));
        assert!(bindings.is_bound(b"/tmp/kept-1", Some(b"/mnt/data")));
        let hosts: Vec<&[u8]> = paths(&bindings, Side::Host);
        assert!(hosts.contains(&b"/tmp/kept-1".as_slice()));
        // Asymmetric now: substitution is needed both ways.
        let found = bindings.get_binding(Side::Host, b"/tmp/kept-1").unwrap();
        assert!(
            bindings
                .binding(Side::Host, found.position)
                .need_substitution
        );

        // Nothing to move: nothing changes.
        assert_eq!(bindings.move_bindings(b"/elsewhere", b"/tmp/kept-2"), 0);

        // A binding entered in the host list only is freed, the others
        // stay.
        let mut bindings = Bindings::new();
        let guest_and_host = bindings.insort_binding3(b"/usr", b"/usr");
        let host_only = bindings.bindings.len();
        bindings.bindings.push(Binding::new(b"/only", b"/only"));
        bindings.freed.push(false);
        bindings.insort_binding(Side::Host, host_only);
        assert_eq!(bindings.free_host_only_bindings(), 1);
        assert_eq!(bindings.len(Side::Host), 1);
        assert!(!bindings.freed[guest_and_host]);
        assert!(bindings.freed[host_only]);
    }

    #[test]
    fn a_reconfiguration_induces_bindings() {
        // The previous configuration: -b /home/ced:/usr/local/ced.
        let mut old = Bindings::new();
        old.insort_binding3(b"/", b"/");
        old.insort_binding3(b"/home/ced", b"/usr/local/ced");

        let mut bindings = Bindings::new();
        bindings.insort_binding3(b"/", b"/");
        let usr = bindings.insort_binding3(b"/rootfs2/usr", b"/media");

        // The host part is converted back to "/usr" in the old namespace.
        let mut messages = Vec::new();
        let induced = bindings.add_induced_bindings(
            usr,
            &old,
            |path| {
                let text = String::from_utf8_lossy(path).into_owned();
                if let Some(rest) = text.strip_prefix("/rootfs2") {
                    *path = rest.as_bytes().to_vec();
                    Ok(0)
                } else {
                    Err(-1)
                }
            },
            |message| messages.push(message.to_string()),
        );

        assert_eq!(induced.len(), 1);
        let binding = &bindings.bindings[induced[0]];
        assert_eq!(binding.host.path.as_slice(), b"/home/ced");
        assert_eq!(binding.guest.path.as_slice(), b"/media/local/ced");
        assert!(messages[0].contains("/media/local/ced"));

        // Without a common prefix, nothing is induced.
        let mut old = Bindings::new();
        old.insort_binding3(b"/", b"/");
        old.insort_binding3(b"/home/ced", b"/opt/ced");
        assert!(
            bindings
                .add_induced_bindings(usr, &old, |_| Ok(0), |_| {})
                .is_empty()
        );

        // A host path that can't be detranslated stops everything.
        assert!(
            bindings
                .add_induced_bindings(usr, &old, |_| Err(-1), |_| {})
                .is_empty()
        );
    }

    #[test]
    fn removing_a_side_empties_the_table() {
        let mut bindings = Bindings::new();
        bindings.insort_binding3(b"/", b"/");
        bindings.insort_binding3(b"/usr", b"/usr");
        assert_eq!(bindings.len(Side::Guest), 2);

        assert_eq!(bindings.remove_bindings(Side::Guest), 2);
        assert_eq!(bindings.len(Side::Guest), 0);
        assert_eq!(bindings.len(Side::Host), 0);
        assert_eq!(bindings.len(Side::Pending), 0);
        assert!(bindings.root().is_none());

        // It can be filled again afterwards.
        bindings.insort_binding3(b"/bin", b"/bin");
        assert_eq!(bindings.len(Side::Guest), 1);
    }

    #[test]
    fn a_tmpfs_is_held_by_the_bindings_under_it() {
        let mut bindings = Bindings::new();
        let kept = bindings.insort_binding3(b"/tmp/kept", b"/guest");

        // The kept file itself and its parents hold it ...
        assert!(bindings.has_binding_in(b"/tmp/kept"));
        assert!(bindings.has_binding_in(b"/tmp"));
        // ... a sibling name does not ...
        assert!(!bindings.has_binding_in(b"/tmp/kept-other"));
        // ... and a freed binding holds nothing anymore.
        bindings.free_binding(kept);
        assert!(!bindings.has_binding_in(b"/tmp"));
    }

    #[test]
    fn longest_prefix_first() {
        let mut bindings = Bindings::new();
        bindings.insort_binding3(b"/", b"/");
        bindings.insort_binding3(b"/usr", b"/usr");
        bindings.insort_binding3(b"/usr/bin", b"/usr/bin");
        bindings.insort_binding3(b"/usr/local", b"/usr/local");

        assert_eq!(
            paths(&bindings, Side::Guest),
            vec![
                b"/usr/local".as_slice(),
                b"/usr/bin".as_slice(),
                b"/usr".as_slice(),
                b"/".as_slice(),
            ]
        );
        assert_eq!(paths(&bindings, Side::Host), paths(&bindings, Side::Guest));
    }

    #[test]
    fn insertion_in_reverse_order_keeps_longest_first() {
        let mut bindings = Bindings::new();
        bindings.insort_binding3(b"/", b"/");
        bindings.insort_binding3(b"/usr", b"/usr");
        bindings.insort_binding3(b"/usr/bin", b"/usr/bin");

        // The C inserts a binding contained by any other at the head, so
        // equal-length siblings end up in reverse insertion order.
        assert_eq!(
            paths(&bindings, Side::Guest),
            vec![b"/usr/bin".as_slice(), b"/usr".as_slice(), b"/".as_slice()]
        );
    }

    #[test]
    fn get_binding_longest_prefix() {
        let mut bindings = Bindings::new();
        bindings.insort_binding3(b"/", b"/");
        bindings.insort_binding3(b"/usr", b"/usr");
        bindings.insort_binding3(b"/usr/bin", b"/usr/bin");

        let found = bindings.get_binding(Side::Guest, b"/usr/bin/ls").unwrap();
        assert_eq!(
            bindings
                .binding(Side::Guest, found.position)
                .guest
                .path
                .as_slice(),
            b"/usr/bin"
        );

        let found = bindings.get_binding(Side::Guest, b"/usr/share").unwrap();
        assert_eq!(
            bindings
                .binding(Side::Guest, found.position)
                .guest
                .path
                .as_slice(),
            b"/usr"
        );

        let found = bindings.get_binding(Side::Guest, b"/etc/passwd").unwrap();
        assert_eq!(
            bindings
                .binding(Side::Guest, found.position)
                .guest
                .path
                .as_slice(),
            b"/"
        );

        // "/usrbi" is only a string prefix of "/usr/bin": no component
        // boundary, so only the root binding matches. Note that "/" matches
        // every absolute path: compare_paths2() strips its trailing slash,
        // leaving a zero-length prefix.
        let found = bindings.get_binding(Side::Guest, b"/usrbi").unwrap();
        assert_eq!(
            bindings
                .binding(Side::Guest, found.position)
                .guest
                .path
                .as_slice(),
            b"/"
        );
        assert_eq!(
            bindings.get_path_binding(Side::Guest, b"/usr/bin"),
            Some(b"/usr/bin".as_slice())
        );
        assert_eq!(
            bindings.get_path_binding(Side::Guest, b"/usrbi"),
            Some(b"/".as_slice())
        );
    }

    #[test]
    fn rootfs_false_positive_guard() {
        // A prefix of the rootfs used as an asymmetric binding must not
        // capture paths that belong to the rootfs.
        let mut bindings = Bindings::new();
        bindings.insort_binding3(b"/usr/local/slackware", b"/");
        bindings.insort_binding3(b"/usr", b"/location");

        // "/usr/local/slackware/etc" is in the rootfs, so it must not be
        // captured by the asymmetric "/usr" binding: the guard skips both
        // (the rootfs binding too) and nothing matches.
        assert_eq!(
            bindings.get_binding(Side::Host, b"/usr/local/slackware/etc"),
            None
        );

        // Outside the rootfs, the asymmetric binding matches.
        let found = bindings.get_binding(Side::Host, b"/usr/share").unwrap();
        assert_eq!(
            bindings
                .binding(Side::Host, found.position)
                .host
                .path
                .as_slice(),
            b"/usr"
        );

        // The guest side is not guarded.
        let found = bindings.get_binding(Side::Guest, b"/location/x").unwrap();
        assert_eq!(
            bindings
                .binding(Side::Guest, found.position)
                .guest
                .path
                .as_slice(),
            b"/location"
        );
    }

    #[test]
    fn rootfs_guard_is_skipped_when_root_is_slash() {
        let mut bindings = Bindings::new();
        bindings.insort_binding3(b"/", b"/");
        bindings.insort_binding3(b"/usr", b"/usr");

        // With root == "/", every host path belongs to the guestfs, but the
        // C only applies the guard when the root is not "/".
        let found = bindings.get_binding(Side::Host, b"/usr/bin/ls").unwrap();
        assert_eq!(
            bindings
                .binding(Side::Host, found.position)
                .host
                .path
                .as_slice(),
            b"/usr"
        );
    }

    #[test]
    fn symmetric_substitution() {
        let mut bindings = Bindings::new();
        bindings.insort_binding3(b"/", b"/");
        bindings.insort_binding3(b"/usr/bin", b"/usr/bin");

        assert!(!bindings.binding(Side::Guest, 0).need_substitution);

        let mut path = b"/usr/bin/ls".to_vec();
        assert_eq!(bindings.substitute_binding(Side::Guest, &mut path), Ok(0));
        assert_eq!(path, b"/usr/bin/ls");

        let mut path = b"/etc/passwd".to_vec();
        assert_eq!(bindings.substitute_binding(Side::Host, &mut path), Ok(0));
        assert_eq!(path, b"/etc/passwd");
    }

    #[test]
    fn asymmetric_substitution() {
        let mut bindings = Bindings::new();
        bindings.insort_binding3(b"/", b"/");
        bindings.insort_binding3(b"/home/user", b"/mnt");

        assert!(bindings.binding(Side::Guest, 0).need_substitution);

        // Guest to host: /mnt/file -> /home/user/file
        let mut path = b"/mnt/file".to_vec();
        assert_eq!(bindings.substitute_binding(Side::Guest, &mut path), Ok(1));
        assert_eq!(path, b"/home/user/file");

        // Host to guest: /home/user/file -> /mnt/file
        let mut path = b"/home/user/file".to_vec();
        assert_eq!(bindings.substitute_binding(Side::Host, &mut path), Ok(1));
        assert_eq!(path, b"/mnt/file");

        // "/" is symmetric: no substitution, path unchanged.
        let mut path = b"/etc".to_vec();
        assert_eq!(bindings.substitute_binding(Side::Guest, &mut path), Ok(0));
        assert_eq!(path, b"/etc");
    }

    #[test]
    fn no_binding_is_enoent() {
        let mut bindings = Bindings::new();
        bindings.insort_binding3(b"/usr", b"/usr");

        // "/etc/passwd" matches no binding of this table.
        let mut path = b"/etc/passwd".to_vec();
        assert_eq!(bindings.substitute_binding(Side::Guest, &mut path), Err(-2));
        assert_eq!(path, b"/etc/passwd");
        assert!(bindings.get_binding(Side::Guest, b"/etc/passwd").is_none());
        assert_eq!(bindings.get_path_binding(Side::Guest, b"/etc/passwd"), None);

        // An empty table finds nothing either.
        let empty = Bindings::new();
        assert!(empty.get_binding(Side::Guest, b"/").is_none());
        assert_eq!(empty.root(), None);
        let mut path = b"/".to_vec();
        assert_eq!(empty.substitute_binding(Side::Guest, &mut path), Err(-2));
    }

    #[test]
    fn duplicate_guest_binding_replaces_the_old_one() {
        let mut bindings = Bindings::new();
        bindings.insort_binding3(b"/", b"/");
        bindings.insort_binding3(b"/old", b"/same");
        bindings.insort_binding3(b"/new", b"/same");

        // Only one binding for /same remains, the last one, in either list.
        for side in [Side::Guest, Side::Host] {
            let same: Vec<&Binding> = bindings
                .entries(side)
                .into_iter()
                .filter(|b| b.guest.path.as_slice() == b"/same")
                .collect();
            assert_eq!(same.len(), 1, "{side:?}");
            assert_eq!(same[0].host.path.as_slice(), b"/new", "{side:?}");
        }
        assert_eq!(
            bindings.get_path_binding(Side::Guest, b"/same/x"),
            Some(b"/same".as_slice())
        );
    }

    #[test]
    fn duplicate_host_binding_keeps_the_first() {
        let mut bindings = Bindings::new();
        bindings.insort_binding3(b"/", b"/");
        bindings.insort_binding3(b"/same", b"/first");
        bindings.insort_binding3(b"/same", b"/second");

        // Both stay in the host list; get_binding() finds the first one.
        let hosts: Vec<&Binding> = bindings
            .entries(Side::Host)
            .into_iter()
            .filter(|b| b.host.path.as_slice() == b"/same")
            .collect();
        assert_eq!(hosts.len(), 2);
        assert_eq!(hosts[0].guest.path.as_slice(), b"/first");
        assert_eq!(hosts[1].guest.path.as_slice(), b"/second");
        assert_eq!(
            bindings.get_path_binding(Side::Host, b"/same/x"),
            Some(b"/same".as_slice())
        );
    }

    #[test]
    fn root_from_guest_and_pending_lists() {
        // Pending: not initialized yet, the "/" binding gives the root.
        let mut bindings = Bindings::new();
        let index = bindings.bindings.len();
        bindings.bindings.push(Binding::new(b"/rootfs", b"/"));
        bindings.insort_binding(Side::Pending, index);
        assert_eq!(bindings.root(), Some(b"/rootfs".as_slice()));

        // Another pending binding: "/" still sorts last, so it is still
        // the root.
        let index = bindings.bindings.len();
        bindings.bindings.push(Binding::new(b"/other", b"/other"));
        bindings.insort_binding(Side::Pending, index);
        assert_eq!(bindings.root(), Some(b"/rootfs".as_slice()));

        // A pending list whose last binding is not "/" has no root.
        let mut bindings = Bindings::new();
        let index = bindings.bindings.len();
        bindings.bindings.push(Binding::new(b"/rootfs", b"/"));
        bindings.insort_binding(Side::Pending, index);
        let index = bindings.bindings.len();
        bindings.bindings.push(Binding::new(b"/a/b/c", b"/a/b/c"));
        bindings.insort_binding(Side::Pending, index);
        // "/" was inserted first, and a contained binding goes to the head,
        // so "/" is still last.
        assert_eq!(bindings.root(), Some(b"/rootfs".as_slice()));
        let index = bindings.bindings.len();
        bindings.bindings.push(Binding::new(b"/a", b"/a"));
        bindings.insort_binding(Side::Pending, index);
        // Still sorted: /a/b/c, /a, /.
        assert_eq!(bindings.root(), Some(b"/rootfs".as_slice()));

        // Once the guest list exists, its last binding is the root.
        let mut bindings = Bindings::new();
        bindings.insort_binding3(b"/rootfs", b"/");
        bindings.insort_binding3(b"/usr", b"/usr");
        assert_eq!(bindings.root(), Some(b"/rootfs".as_slice()));
    }

    #[test]
    fn new_bindings_go_to_the_pending_list() {
        let mut bindings = Bindings::new();

        // A symmetric binding of an existing host path, sorted by length:
        // "/" last.
        assert!(
            bindings
                .new_binding(b"/", None, || unreachable!(), true)
                .is_ok()
        );
        assert!(
            bindings
                .new_binding(b"/etc", None, || unreachable!(), false)
                .is_ok()
        );
        let paths: Vec<&[u8]> = paths(&bindings, Side::Pending);
        assert_eq!(paths, [b"/etc".as_slice(), b"/".as_slice()]);

        // A relative guest path is taken from the working directory.
        let index = bindings
            .new_binding(b"/", Some(b"work"), || Ok(b"/home/user".to_vec()), false)
            .unwrap();
        assert_eq!(
            bindings.bindings[index].guest.path.as_slice(),
            b"/home/user/work"
        );

        // A host path that doesn't exist fails with its -errno, and the
        // working directory is only read for a relative guest path.
        assert_eq!(
            bindings.new_binding(b"/does/not/exist", None, || unreachable!(), false),
            Err(-2)
        );
        assert_eq!(
            bindings.new_binding(b"/", Some(b"rel"), || Err(-13), false),
            Err(-13)
        );

        // /proc/self is kept as it is (the kernel resolves it, not
        // realpath), but a longer path fails.
        let index = bindings
            .new_binding(b"/proc/self/fd/0", None, || unreachable!(), false)
            .unwrap();
        assert_eq!(
            bindings.bindings[index].host.path.as_slice(),
            b"/proc/self/fd/0"
        );
        let long = format!("/proc/self/{}", "a".repeat(PATH_MAX));
        assert_eq!(
            bindings.new_binding(long.as_bytes(), None, || unreachable!(), false),
            Err(-ENAMETOOLONG)
        );
    }

    #[test]
    fn initializing_a_binding_canonicalizes_its_guest_path() {
        use path_canon_rs::RealFilesystemHost;

        let mut host = RealFilesystemHost;
        let mut bindings = Bindings::new();

        // The rootfs binding is not canonicalized: it bootstraps the others.
        let root = bindings
            .new_binding(b"/", None, || unreachable!(), true)
            .unwrap();
        let mut glue_type = 1234;
        assert_eq!(
            bindings.initialize_binding(root, &mut host, Some(0o040755), &mut glue_type),
            0
        );
        assert_eq!(glue_type, 1234);
        assert_eq!(bindings.binding(Side::Guest, 0).guest.path, b"/");

        // A directory binding on /tmp: canonicalized, trailing "/" or "/."
        // chopped, the glue type disabled.
        let tmp = bindings
            .new_binding(b"/tmp", Some(b"/tmp/./"), || unreachable!(), false)
            .unwrap();
        let mut glue_type = 0;
        assert_eq!(
            bindings.initialize_binding(tmp, &mut host, Some(0o040755), &mut glue_type),
            0
        );
        assert_eq!(glue_type, 0);
        assert_eq!(
            bindings.binding(Side::Guest, 0).guest.path.as_slice(),
            b"/tmp"
        );

        // A missing guest path: the -errno, the binding left out of the
        // lists.
        let missing = bindings
            .new_binding(b"/tmp", Some(b"/no/such/path"), || unreachable!(), false)
            .unwrap();
        let mut glue_type = 0;
        assert_eq!(
            bindings.initialize_binding(missing, &mut host, Some(0o040755), &mut glue_type),
            -2
        );
        assert_eq!(bindings.len(Side::Guest), 2);

        // A regular file: the glue type is kept while canonicalizing, by
        // the final component's type.
        let file = bindings
            .new_binding(b"/tmp", Some(b"/tmp//"), || unreachable!(), false)
            .unwrap();
        let mut glue_type = 0;
        assert_eq!(
            bindings.initialize_binding(file, &mut host, Some(0o100644), &mut glue_type),
            0
        );
        assert_eq!(glue_type, 0);
        assert_eq!(
            bindings.binding(Side::Guest, 0).guest.path.as_slice(),
            b"/tmp"
        );
    }

    #[test]
    fn pending_lookup_finds_nothing() {
        let mut bindings = Bindings::new();
        let index = bindings.bindings.len();
        bindings.bindings.push(Binding::new(b"/host", b"/guest"));
        bindings.insort_binding(Side::Pending, index);

        assert_eq!(bindings.get_binding(Side::Pending, b"/guest/x"), None);
        assert_eq!(bindings.get_path_binding(Side::Pending, b"/guest/x"), None);
        let mut path = b"/guest/x".to_vec();
        assert_eq!(
            bindings.substitute_binding(Side::Pending, &mut path),
            Err(-2)
        );
    }
}
