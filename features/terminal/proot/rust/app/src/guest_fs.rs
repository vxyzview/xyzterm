//! The guest file-system name-space of the Rust runtime: the C
//! `FileSystemNameSpace` (`tracee/tracee.h`) with its bindings
//! (`binding-rs`), its working directory and its remembered descriptors
//! (`path-string-rs`' [`FdPaths`]).
//!
//! [`GuestFs`] owns the state; [`FsHost`] lends it to the ported path
//! functions, which reach the C's `Tracee` through traits. The paths stay
//! byte strings in [`GuestFs`]; the ported functions take `&str`, so the
//! boundary converts with [`String::from_utf8_lossy`] (the port's known
//! limitation: non-UTF-8 paths are not kept byte for byte there).

use std::cell::{RefCell, RefMut};
use std::collections::BTreeMap;
use std::rc::Rc;

use binding_rs::{Bindings, Side};
use path_canon_rs::{Host, Translated, translate_path_guest};
use path_proc_rs::Comparison;
use path_string_rs::{DetranslateHost, FdPathHost, FdPaths, detranslate_path, recall_fd_path};

/// The guest file-system name-space of one tracee.
pub struct GuestFs {
    /// `bindings`: the guest and host binding lists, once initialized
    /// (`pending` is empty then). The C shares them between the name-spaces
    /// of a parent and its children (`talloc_reference`), so a mount(2) one
    /// process emulated is seen by all of them; a chroot(2) gets a new set.
    pub bindings: Rc<RefCell<Bindings>>,
    /// `fs->cwd`: the guest working directory.
    pub cwd: Vec<u8>,
    /// `fd_paths[]`: the guest paths descriptors were opened through.  The
    /// C keeps the table in a process-global static of `path/path.c`: every
    /// tracee shares it (and the entries are keyed by pid).
    pub fd_paths: Rc<RefCell<FdPaths>>,
    /// `tracee->pid`: whose name-space this is.
    pub pid: i32,
    /// `tracee->opened_guest_path`: the guest path of the open(2)-like
    /// syscall being made, for the descriptor it returns to be remembered.
    pub opened_guest_path: Option<Vec<u8>>,
    /// `tracee->exe` of each tracee, by pid: the guest path of the program
    /// it runs, for the `/proc/<pid>/exe` emulation.  The C keeps it on each
    /// `Tracee`; one table shared by the copied name-spaces keeps them in
    /// step.
    pub exes: Rc<RefCell<BTreeMap<i32, Vec<u8>>>>,
    /// `bind_mount_emulated` (`syscall/enter.c`): a bind mount was emulated
    /// as a binding, so unlink(2) has to keep the file it removes.
    pub bind_mount_emulated: bool,
    /// `fs->covered_cwd`: the host path of the working directory when a
    /// mount covered it (see `cover_cwd()`), else `None`.
    pub covered_cwd: Option<Vec<u8>>,
    /// The synthesized mount tables of the mountinfo extension (the C's
    /// `create_temp_file(tracee->ctx, "mountinfo")` names): the guest opens
    /// them after the enter stage returns, so they live with the name-space.
    pub mountinfo_files: Rc<RefCell<Vec<path_temp_rs::TempEntry>>>,
    /// The temporary files the /proc/<pid>/auxv binding leads to (the C
    /// reparents them to the binding): kept with the name-space that owns it.
    pub auxv_files: Rc<RefCell<Vec<path_temp_rs::TempEntry>>>,
    /// The link2symlink extension's state for this tracee (-l), which the
    /// path events of the canonicalization go through. None when the
    /// extension is not attached.
    pub link2symlink: Option<crate::link2symlink_ctx::Link2SymlinkFs>,
}

impl GuestFs {
    /// Install the guest name space: every binding of `pairs` (the C's
    /// `new_binding()` calls, in order) is canonicalized root first, as
    /// `initialize_bindings()` does. `pairs` are `(host, guest)` paths,
    /// `guest` defaulting to `host`.
    pub fn initialize(pid: i32, pairs: &[(String, Option<String>)], cwd: &[u8]) -> GuestFs {
        let mut bindings = Bindings::new();
        for (host, guest) in pairs {
            let guest = guest.as_deref().unwrap_or(host);
            // The C's new_binding(): the binding waits in the pending list until
            // initialize_binding() canonicalizes it (below), so it must not be
            // inserted in the guest/host lists yet.
            bindings.insort_pending_binding(host.as_bytes(), guest.as_bytes());
        }

        // initialize_bindings(): the last pending binding is "/", the one
        // that bootstraps the canonicalization, so the loop takes them from
        // the end. Each one is canonicalized against the bindings already
        // initialized; the host gets a snapshot of them, refreshed before
        // each binding (the C passes the one tracee, which Rust cannot
        // borrow both mutably and immutably).
        let cwd_for_host = cwd.to_vec();
        let fd_paths = Rc::new(RefCell::new(FdPaths::new()));
        let mut covered_cwd_for_host = None;
        while let Some(index) = bindings.pending_last() {
            let host_path = bindings.binding_at(index).host.path.clone();
            let mode = lstat_mode(&host_path).ok();
            let mut glue_type = mode.unwrap_or(0o100000);

            let mut host = FsHost {
                bindings: BindingAccess::Snapshot(bindings.clone()),
                fd_paths: fd_paths.borrow_mut(),
                cwd: &cwd_for_host,
                pid,
                // No tracee runs yet: the binding canonicalization only
                // needs the bindings themselves.
                exes: &RefCell::new(BTreeMap::new()),
                covered_cwd: &mut covered_cwd_for_host,
                glue_type,
                // No tracee runs yet: no extension is attached.
                link2symlink: None,
            };
            // The C ignores the status: a binding that cannot be
            // canonicalized keeps its guest path at "/" and is still
            // inserted.
            let _ = bindings.initialize_binding(index, &mut host, mode, &mut glue_type);
            bindings.pop_pending();
        }

        GuestFs {
            bindings: Rc::new(RefCell::new(bindings)),
            cwd: cwd.to_vec(),
            fd_paths,
            opened_guest_path: None,
            pid,
            exes: Rc::new(RefCell::new(BTreeMap::new())),
            bind_mount_emulated: false,
            covered_cwd: None,
            mountinfo_files: Rc::new(RefCell::new(Vec::new())),
            auxv_files: Rc::new(RefCell::new(Vec::new())),
            link2symlink: None,
        }
    }

    /// The name-space of a child of this tracee, @child: the C's
    /// `attach_child()` copies `fs` unless `CLONE_FS` shares it.  The tables
    /// the C keeps outside it (fd paths, exes) stay shared.
    pub fn fork_for(&self, child: i32) -> GuestFs {
        GuestFs {
            // The C shares the binding tree between the parent's and the
            // child's name-space (talloc_reference): a mount(2) emulated in
            // one is seen by the other. A CLONE_NEWNS child gets its own
            // copy; clone_stripped_newns is not tracked yet.
            // shortcut: a CLONE_NEWNS child shares the bindings so far.
            bindings: Rc::clone(&self.bindings),
            cwd: self.cwd.clone(),
            fd_paths: Rc::clone(&self.fd_paths),
            opened_guest_path: None,
            pid: child,
            exes: Rc::clone(&self.exes),
            bind_mount_emulated: self.bind_mount_emulated,
            covered_cwd: self.covered_cwd.clone(),
            mountinfo_files: Rc::clone(&self.mountinfo_files),
            auxv_files: Rc::clone(&self.auxv_files),
            // link2symlink's INHERIT_CHILD returns 0: the child's
            // configuration is fresh, set by the runtime when inherited.
            link2symlink: None,
        }
    }

    /// `tracee->exe = ...`: the guest path of the program @pid runs.
    pub fn set_exe(&mut self, pid: i32, exe: &[u8]) {
        self.exes.borrow_mut().insert(pid, exe.to_vec());
    }

    /// Forget the exe of @pid: its tracee is freed.
    pub fn forget_exe(&mut self, pid: i32) {
        self.exes.borrow_mut().remove(&pid);
    }

    /// The host path of the guest rootfs (`get_root()`).
    pub fn root(&self) -> Vec<u8> {
        self.bindings
            .borrow()
            .root()
            .map(<[u8]>::to_vec)
            .unwrap_or_else(|| b"/".to_vec())
    }

    /// `apply_emulated_chroot()`: the kernel never makes the guest's
    /// chroot(2) -- the kernel gets host paths, which it would look up from
    /// the new root. The new root becomes the root binding of a name-space
    /// of this tracee's own; the bindings below it stay at their paths from
    /// there, the others can't be reached anymore. When `permitted` is
    /// false, the path is only checked, as the kernel does first, and the
    /// call fails with -EPERM. Returns the C's status.
    pub fn apply_chroot(&mut self, new_root: &[u8], permitted: bool) -> Result<(), i32> {
        use std::os::unix::ffi::OsStrExt;

        // The kernel rejects an empty path.
        if new_root.is_empty() {
            return Err(-2); // -ENOENT
        }

        let old_cwd = String::from_utf8_lossy(&self.cwd).into_owned();
        let user_path = String::from_utf8_lossy(new_root).into_owned();

        // Canonicalize the guest path, as the guest paths of the bindings
        // are, so that it compares with them.
        let new_root_guest = {
            let mut host = self.host(self.pid);
            path_canon_rs::guest_canonicalize(&mut host, &old_cwd, &user_path)?
        };

        let new_root_host = self.translate_path(self.pid, -100, new_root_guest.as_bytes(), true)?;
        let new_root_host = std::fs::canonicalize(std::ffi::OsStr::from_bytes(&new_root_host))
            .map_err(|error| -error.raw_os_error().unwrap_or(2))?;
        let metadata = std::fs::metadata(&new_root_host)
            .map_err(|error| -error.raw_os_error().unwrap_or(2))?;
        if !metadata.is_dir() {
            return Err(-20); // -ENOTDIR
        }

        // The kernel checks the permission to search the new root before
        // the privilege.
        if !permitted {
            let root =
                std::ffi::CString::new(new_root_host.as_os_str().as_bytes()).map_err(|_| -22)?;
            // SAFETY: root is a valid NUL-terminated string.
            return if unsafe { libc::access(root.as_ptr(), libc::X_OK) } < 0 {
                Err(-std::io::Error::last_os_error().raw_os_error().unwrap_or(13))
            } else {
                Err(-1) // -EPERM
            };
        }

        // Nothing changes when the new root is the current one.
        if self.root() == new_root_host.as_os_str().as_bytes() {
            return Ok(());
        }

        // The working directory, as a host path.
        let cwd_host = self.translate_path(self.pid, -100, &self.cwd.clone(), true)?;

        // A binding below the new root moves along with it:
        // "/new_root/proc" becomes "/proc".  The root is initialized first
        // (initialize() takes the pending bindings from the end), then the
        // moved ones in the guest list's order.
        let length = new_root_guest.len();
        let mut pairs: Vec<(String, Option<String>)> = Vec::new();
        {
            let bindings = self.bindings.borrow();
            for binding in bindings.entries(Side::Guest) {
                if path_proc_rs::compare_paths(new_root_guest.as_bytes(), &binding.guest.path)
                    != Comparison::Path1IsPrefix
                {
                    continue;
                }
                let guest = &binding.guest.path[if length == 1 { 0 } else { length }..];
                pairs.push((
                    String::from_utf8_lossy(&binding.host.path).into_owned(),
                    Some(String::from_utf8_lossy(guest).into_owned()),
                ));
            }
        }
        pairs.reverse();
        pairs.push((
            String::from_utf8_lossy(new_root_host.as_os_str().as_bytes()).into_owned(),
            Some("/".to_string()),
        ));

        // The tables the C keeps outside the name-space stay.
        let fd_paths = Rc::clone(&self.fd_paths);
        let exes = Rc::clone(&self.exes);
        let cwd = self.cwd.clone();
        let mut new_fs = GuestFs::initialize(self.pid, &pairs, &cwd);
        new_fs.fd_paths = fd_paths;
        new_fs.exes = exes;
        // A chroot changes the name-space, not the extensions.
        new_fs.link2symlink = self.link2symlink.take();

        // The working directory stays, it's "/" once out of reach.
        let mut cwd = cwd_host;
        new_fs.cwd = match new_fs.detranslate_path(self.pid, &mut cwd, None) {
            Ok(_) => cwd,
            Err(_) => b"/".to_vec(),
        };

        *self = new_fs;
        Ok(())
    }

    /// The state lent to the ported path functions of the tracee @pid.
    pub fn host(&mut self, pid: i32) -> FsHost<'_> {
        FsHost {
            bindings: BindingAccess::Borrowed(self.bindings.borrow_mut()),
            fd_paths: self.fd_paths.borrow_mut(),
            cwd: &self.cwd,
            pid,
            exes: &self.exes,
            covered_cwd: &mut self.covered_cwd,
            glue_type: 0,
            link2symlink: self.link2symlink.clone(),
        }
    }

    /// Remember the guest path a descriptor was opened through: the C's
    /// `fd_paths` update in `open_exit`, which needs the binding table to
    /// translate the path back and the descriptor table mutably at once.
    pub fn remember_fd_path(&mut self, pid: i32, fd: i32, guest_path: &[u8]) {
        let bindings = self.bindings.borrow();
        let host = FdHost {
            bindings: &bindings,
        };
        self.fd_paths
            .borrow_mut()
            .remember(&host, pid, fd, guest_path);
    }

    /// `get_fd_guest_path(tracee, fd, path)`: the guest path of what the
    /// descriptor is open on.
    pub fn fd_guest_path(&mut self, pid: i32, fd: i32) -> Result<Vec<u8>, i32> {
        let root = self.root();
        // The host borrows the live table; recall() reads a snapshot.
        let fd_paths = self.fd_paths.borrow().snapshot();
        let mut host = self.host(pid);
        let mut guest_path = Vec::new();
        path_string_rs::get_fd_guest_path(&mut host, &fd_paths, &root, pid, fd, &mut guest_path)?;
        Ok(guest_path)
    }

    /// `insort_binding3(tracee, ...)`: add a binding while running (the
    /// socket translation makes symlinks it has to expose).
    pub fn insort_binding3(&mut self, host_path: &[u8], guest_path: &[u8]) -> bool {
        self.bindings
            .borrow_mut()
            .insort_binding3(host_path, guest_path);
        true
    }

    /// `guest_canonicalize(tracee, user_path, guest_path)`: the canonical
    /// guest path of @user_path.
    pub fn guest_canonicalize(&mut self, pid: i32, user_path: &[u8]) -> Result<Vec<u8>, i32> {
        let cwd = String::from_utf8_lossy(&self.cwd).into_owned();
        let user_path = String::from_utf8_lossy(user_path).into_owned();
        let mut host = self.host(pid);
        path_canon_rs::guest_canonicalize(&mut host, &cwd, &user_path).map(String::into_bytes)
    }

    /// `cover_cwd(tracee, guest_path)`: remember the host working directory
    /// when a mount is about to cover it.
    pub fn cover_cwd(&mut self, pid: i32, guest_path: &[u8]) {
        let mut host = self.host(pid);
        path_string_rs::cover_cwd(&mut host, guest_path);
    }

    /// `get_binding(tracee, GUEST, guest_path)`: the index of the binding.
    pub fn get_guest_binding(&self, guest_path: &[u8]) -> Option<usize> {
        self.bindings
            .borrow()
            .get_binding(Side::Guest, guest_path)
            .map(|found| found.binding)
    }

    /// The guest path of the binding at @index.
    pub fn binding_guest_path(&self, index: usize) -> Vec<u8> {
        self.bindings.borrow().binding_at(index).guest.path.clone()
    }

    /// `free_binding(tracee, binding)`.
    pub fn free_binding(&mut self, index: usize) {
        self.bindings.borrow_mut().free_binding(index);
    }

    /// `free_host_only_bindings(tracee)`.
    pub fn free_host_only_bindings(&mut self) {
        self.bindings.borrow_mut().free_host_only_bindings();
    }

    /// `insort_host_only_binding(tracee, bindings, host_path, guest_path)`:
    /// a binding only the host side reaches, the old root a pivot_root(".",
    /// ".") stacked over the new one.
    pub fn insort_host_only_binding(&mut self, host_path: &[u8], guest_path: &[u8]) {
        self.bindings
            .borrow_mut()
            .insort_host_only_binding(host_path, guest_path);
    }

    /// `unshare_fs(tracee, new_mount_ns)` (`tracee/tracee.c:1020`): stop
    /// sharing the name-space with the tracees a `clone(CLONE_FS)` shared it
    /// with. The port keeps one name-space per tracee (a fork copies it), so
    /// the working directory is private already; only the bindings are shared
    /// (`Rc`), and a new mount name-space gets its own copy so the emulated
    /// mount(2) calls made from now on do not reach the others.
    pub fn unshare_fs(&mut self, new_mount_ns: bool) -> Result<(), i32> {
        if !new_mount_ns {
            return Ok(());
        }
        if std::rc::Rc::strong_count(&self.bindings) == 1 {
            // Its bindings are its own already.
            return Ok(());
        }
        let copy = binding_rs::Bindings::copy_bindings(&self.bindings.borrow());
        self.bindings = std::rc::Rc::new(std::cell::RefCell::new(copy));
        Ok(())
    }

    /// `translate_path(tracee, result, dir_fd, user_path, deref_final)`:
    /// the host path of a guest path.
    pub fn translate_path(
        &mut self,
        pid: i32,
        dir_fd: i32,
        user_path: &[u8],
        deref_final: bool,
    ) -> Result<Vec<u8>, i32> {
        self.translate_path_guest(pid, dir_fd, user_path, deref_final)
            .map(|translated| translated.host_path.into_bytes())
    }

    /// `translate_path_guest()`: both the host path and the canonicalized
    /// guest path.
    pub fn translate_path_guest(
        &mut self,
        pid: i32,
        dir_fd: i32,
        user_path: &[u8],
        deref_final: bool,
    ) -> Result<Translated, i32> {
        let cwd = String::from_utf8_lossy(&self.cwd).into_owned();
        let user_path = String::from_utf8_lossy(user_path).into_owned();
        let mut host = self.host(pid);
        translate_path_guest(&mut host, &cwd, dir_fd, &user_path, deref_final, true)
    }

    /// `detranslate_path(tracee, path, referrer)`: remove or substitute the
    /// leading part of a translated path.
    pub fn detranslate_path(
        &mut self,
        pid: i32,
        path: &mut Vec<u8>,
        referrer: Option<&[u8]>,
    ) -> Result<isize, i32> {
        let root = self.root();
        let mut host = self.host(pid);
        detranslate_path(&mut host, &root, path, referrer)
    }

    /// `which(tracee, paths, guest_path, command)`: the guest path of
    /// `command`, searched in the guest name space (the C resolves every
    /// candidate through the tracee's bindings).
    ///
    /// Returns the guest path, or the C's error code with the path it left
    /// (empty on failure).
    pub fn which(
        &mut self,
        pid: i32,
        paths: Option<&str>,
        command: &str,
    ) -> Result<String, (i32, String)> {
        use std::os::unix::ffi::OsStrExt;
        use std::os::unix::fs::PermissionsExt;

        let is_explicit = command.contains('/');
        let mut guest_path = String::new();

        // Is the command available without any $PATH look-up?
        let mut found = false;
        if let Ok(host_path) = self.translate_path(pid, -100, command.as_bytes(), true)
            && let Ok(statr) = std::fs::metadata(std::ffi::OsStr::from_bytes(&host_path))
        {
            if is_explicit && !statr.is_file() {
                return Err((-13, guest_path)); // -EACCES
            }
            if is_explicit && (statr.permissions().mode() & 0o100) == 0 {
                return Err((-13, guest_path)); // -EACCES
            }
            // Don't dereference the final component to preserve argv0 in
            // case it is a symlink to script.
            if let Ok(mut path) = self.translate_path(pid, -100, command.as_bytes(), false)
                && self.detranslate_path(pid, &mut path, None).is_ok()
            {
                guest_path = String::from_utf8_lossy(&path).into_owned();
                found = true;
            }
        }

        if is_explicit {
            return if found {
                Ok(guest_path)
            } else {
                Err((-1, guest_path))
            };
        }

        // Otherwise search the command in $PATH.
        let from_env;
        let paths = match paths {
            Some(paths) => paths,
            None => {
                from_env = std::env::var("PATH").unwrap_or_default();
                &from_env
            }
        };
        if paths.is_empty() {
            return Err((-1, guest_path));
        }
        for directory in paths.split(':') {
            let directory = if directory.is_empty() { "." } else { directory };
            let Ok(joined) = path_string_rs::join_paths(&[Some(directory), Some(command)]) else {
                continue;
            };
            let Ok(host_path) = self.translate_path(pid, -100, joined.as_bytes(), true) else {
                continue;
            };
            let Ok(statr) = std::fs::metadata(std::ffi::OsStr::from_bytes(&host_path)) else {
                continue;
            };
            if !statr.is_file() || (statr.permissions().mode() & 0o100) == 0 {
                continue;
            }
            // Don't dereference the final component, as above.
            if let Ok(mut path) = self.translate_path(pid, -100, joined.as_bytes(), false)
                && self.detranslate_path(pid, &mut path, None).is_ok()
            {
                guest_path = String::from_utf8_lossy(&path).into_owned();
                found = true;
                break;
            }
        }

        if found {
            Ok(guest_path)
        } else {
            Err((-1, guest_path))
        }
    }

    /// `forget_closed_fd_paths(pid)`: drop the remembered descriptors of
    /// `pid` that are closed, or refer to another host path now.
    pub fn forget_closed_fd_paths(&mut self, pid: i32) {
        let bindings = self.bindings.borrow();
        let host = FdHost {
            bindings: &bindings,
        };
        self.fd_paths.borrow_mut().forget_closed(&host, pid);
    }
}

/// What a [`FsHost`] can do with the bindings: use the name-space's own
/// lists, or a snapshot taken while they are being initialized (the C
/// passes the one tracee everywhere; Rust cannot borrow the bindings both
/// mutably, to initialize them, and immutably, to resolve them).
enum BindingAccess<'a> {
    Borrowed(RefMut<'a, Bindings>),
    Snapshot(Bindings),
}

impl BindingAccess<'_> {
    fn get(&self) -> &Bindings {
        match self {
            BindingAccess::Borrowed(bindings) => bindings,
            BindingAccess::Snapshot(bindings) => bindings,
        }
    }

    fn get_mut(&mut self) -> &mut Bindings {
        match self {
            BindingAccess::Borrowed(bindings) => bindings,
            BindingAccess::Snapshot(bindings) => bindings,
        }
    }
}

/// A [`GuestFs`] lent to the ported path functions.
pub struct FsHost<'a> {
    bindings: BindingAccess<'a>,
    fd_paths: RefMut<'a, FdPaths>,
    cwd: &'a [u8],
    pid: i32,
    /// `tracee->exe` of each tracee, by pid.
    exes: &'a RefCell<BTreeMap<i32, Vec<u8>>>,
    /// `fs->covered_cwd`, for `cover_cwd()`.
    covered_cwd: &'a mut Option<Vec<u8>>,
    glue_type: u32,
    /// The link2symlink state the path events go through, when attached.
    link2symlink: Option<crate::link2symlink_ctx::Link2SymlinkFs>,
}

impl FsHost<'_> {
    fn root(&self) -> Vec<u8> {
        self.bindings
            .get()
            .root()
            .map(<[u8]>::to_vec)
            .unwrap_or_else(|| b"/".to_vec())
    }

    fn known_tracee(&self) -> path_proc_rs::KnownTracee {
        path_proc_rs::KnownTracee {
            exe: self
                .exes
                .borrow()
                .get(&self.pid)
                .cloned()
                .unwrap_or_default(),
            cwd: self.cwd.to_vec(),
            root: self.root(),
        }
    }
}

/// `lstat(path)`: the mode of a host path, or `-errno`.
fn lstat_mode(path: &[u8]) -> Result<u32, i32> {
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::MetadataExt;
    let path = std::ffi::OsStr::from_bytes(path);
    std::fs::symlink_metadata(path)
        .map(|metadata| metadata.mode())
        .map_err(|error| -error.raw_os_error().unwrap_or(5))
}

/// `readlink(path)`: the link's content, or `-errno`.
fn readlink_bytes(path: &[u8]) -> Result<Vec<u8>, i32> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::OsStr::from_bytes(path);
    std::fs::read_link(path)
        .map(|target| target.as_os_str().as_bytes().to_vec())
        .map_err(|error| -error.raw_os_error().unwrap_or(2))
}

/// `readlink("/proc/<pid>/fd/<fd>")`: the host path of a descriptor, or
/// `-errno`.
fn readlink_proc_pid_fd(pid: i32, fd: i32, path: &mut Vec<u8>) -> Result<(), i32> {
    *path = readlink_bytes(format!("/proc/{pid}/fd/{fd}").as_bytes())?;
    Ok(())
}

/// The shared part of a host for the calls that need the descriptor table
/// mutably too: the bindings as they are, and the process.
struct FdHost<'a> {
    bindings: &'a Bindings,
}

impl FdPathHost for FdHost<'_> {
    fn substitute_binding_guest(&self, path: &mut Vec<u8>) -> Result<i32, i32> {
        self.bindings.substitute_binding(Side::Guest, path)
    }

    fn readlink_proc_pid_fd(&self, pid: i32, fd: i32, path: &mut Vec<u8>) -> Result<(), i32> {
        readlink_proc_pid_fd(pid, fd, path)
    }
}

impl Host for FsHost<'_> {
    fn substitute_binding(&mut self, guest_path: &mut String) -> Result<(), i32> {
        let mut path = guest_path.as_bytes().to_vec();
        self.bindings
            .get_mut()
            .substitute_binding(Side::Guest, &mut path)?;
        *guest_path = String::from_utf8_lossy(&path).into_owned();
        Ok(())
    }

    fn lstat(&mut self, host_path: &str) -> Result<u32, i32> {
        lstat_mode(host_path.as_bytes())
    }

    fn readlink(&mut self, host_path: &str) -> Option<String> {
        readlink_bytes(host_path.as_bytes())
            .ok()
            .map(|target| String::from_utf8_lossy(&target).into_owned())
    }

    fn readlink_proc(
        &mut self,
        _scratch_path: &str,
        proc_base: &str,
        component: &str,
        comparison: Comparison,
    ) -> (i32, Option<String>) {
        let known = self.known_tracee();
        match path_proc_rs::readlink_proc(
            self.pid as u32,
            proc_base.as_bytes(),
            component.as_bytes(),
            comparison,
            Some(&known),
        ) {
            Ok((action, target)) => {
                let action = match action {
                    path_proc_rs::Action::Default => path_canon_rs::DEFAULT,
                    path_proc_rs::Action::Canonicalize => path_canon_rs::CANONICALIZE,
                    path_proc_rs::Action::DontCanonicalize => path_canon_rs::DONT_CANONICALIZE,
                };
                // The C strings keep a terminating NUL; a Rust String does
                // not.
                let target = target.map(|target| {
                    let target = target.strip_suffix(&[0]).unwrap_or(&target);
                    String::from_utf8_lossy(target).into_owned()
                });
                (action, target)
            }
            Err(code) => (code, None),
        }
    }

    fn detranslate_path(&mut self, path: &mut String, referrer: &str) -> Result<(), i32> {
        let root = self.root();
        let mut bytes = path.as_bytes().to_vec();
        detranslate_path(self, &root, &mut bytes, Some(referrer.as_bytes()))?;
        *path = String::from_utf8_lossy(&bytes).into_owned();
        Ok(())
    }

    fn fd_guest_path(&mut self, fd: i32) -> Result<String, i32> {
        let mut guest_path = Vec::new();
        readlink_proc_pid_fd(self.pid, fd, &mut guest_path)?;

        // Named descriptors may reference special objects like pipes,
        // sockets, inodes, ... they do not belong to the file-system.
        if guest_path.first() != Some(&b'/') {
            return Err(-20); // -ENOTDIR
        }

        if DetranslateHost::recall_fd_path(self, self.pid, fd, &mut guest_path) {
            return Ok(String::from_utf8_lossy(&guest_path).into_owned());
        }

        // Remove the leading "root" part of the base (required!).
        let root = self.root();
        detranslate_path(self, &root, &mut guest_path, None)?;
        Ok(String::from_utf8_lossy(&guest_path).into_owned())
    }

    fn extensions_initialized(&self) -> bool {
        self.glue_type == 0
    }

    fn guest_path(&mut self, result: &mut String, user_path: &str) -> i32 {
        match &self.link2symlink {
            Some(link2symlink) => link2symlink.guest_path(result, user_path),
            None => 0,
        }
    }

    fn host_path(&mut self, host_path: &str, access: extension_rs::HostPathAccess) -> i32 {
        match &self.link2symlink {
            Some(link2symlink) => link2symlink.host_path(host_path, &access),
            None => 0,
        }
    }

    fn symlink_dereferenced(&mut self, host_path: &str, content: &mut String) -> i32 {
        match &self.link2symlink {
            Some(link2symlink) => link2symlink.symlink_dereferenced(host_path, content),
            None => 0,
        }
    }

    fn translated_path(&mut self, result: &mut String) -> i32 {
        match &self.link2symlink {
            Some(link2symlink) => link2symlink.translated_path(result),
            None => 0,
        }
    }
}

impl path_string_rs::CoverCwdHost for FsHost<'_> {
    fn covered_cwd(&self) -> Option<&[u8]> {
        self.covered_cwd.as_ref().map(Vec::as_slice)
    }

    fn cwd(&self) -> &[u8] {
        self.cwd
    }

    fn translate_cwd(&mut self, host_path: &mut [u8]) -> Result<(), i32> {
        let cwd = String::from_utf8_lossy(self.cwd).into_owned();
        let translated = path_canon_rs::translate_path_guest(
            self, &cwd, -100, /* AT_FDCWD */
            ".", false, true,
        )?;
        let host = translated.host_path.into_bytes();
        if host.len() + 1 > host_path.len() {
            return Err(-36); // -ENAMETOOLONG
        }
        host_path[..host.len()].copy_from_slice(&host);
        host_path[host.len()] = 0;
        Ok(())
    }

    fn lstat(&mut self, host_path: &[u8]) -> Result<u32, i32> {
        lstat_mode(host_path)
    }

    fn set_covered_cwd(&mut self, host_path: &[u8]) {
        *self.covered_cwd = Some(host_path.to_vec());
    }
}

impl FdPathHost for FsHost<'_> {
    fn substitute_binding_guest(&self, path: &mut Vec<u8>) -> Result<i32, i32> {
        self.bindings.get().substitute_binding(Side::Guest, path)
    }

    fn readlink_proc_pid_fd(&self, pid: i32, fd: i32, path: &mut Vec<u8>) -> Result<(), i32> {
        readlink_proc_pid_fd(pid, fd, path)
    }
}

impl DetranslateHost for FsHost<'_> {
    fn substitute_binding_host(&mut self, path: &mut Vec<u8>) -> Result<i32, i32> {
        self.bindings.get_mut().substitute_binding(Side::Host, path)
    }

    fn host_binding(&self, path: &[u8]) -> Option<Vec<u8>> {
        self.bindings
            .get()
            .get_path_binding(Side::Host, path)
            .map(<[u8]>::to_vec)
    }

    fn readlink_proc2(&mut self, proc_path: &mut Vec<u8>, referrer: &[u8]) -> Result<isize, i32> {
        let known = self.known_tracee();
        let target = path_proc_rs::readlink_proc2(self.pid as u32, referrer, Some(&known))?;
        match target {
            Some(target) => {
                // path_proc returns a NUL-terminated target; the C returns
                // strlen(), which never counts it.
                *proc_path = target.into_iter().filter(|&byte| byte != 0).collect();
                Ok(proc_path.len() as isize)
            }
            None => Ok(0),
        }
    }

    fn recall_fd_path(&mut self, pid: i32, fd: i32, path: &mut Vec<u8>) -> bool {
        let bindings = self.bindings.get();
        let host = FdHost { bindings };
        recall_fd_path(&self.fd_paths, &host, pid, fd, path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};

    /// `AT_FDCWD`.
    const AT_FDCWD: i32 = -100;

    /// A fresh directory under the system temporary one, removed on drop.
    struct TempTree(PathBuf);

    impl TempTree {
        fn new() -> TempTree {
            static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            let unique = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let path =
                std::env::temp_dir().join(format!("guest-fs-{}-{unique}", std::process::id()));
            std::fs::create_dir_all(&path).unwrap();
            // GuestFs canonicalizes its binding hosts, so the expected paths
            // must be canonical too: on Android TMPDIR is /data/user/0/...,
            // a link to /data/data/..., and the raw path never matched.
            TempTree(std::fs::canonicalize(&path).unwrap())
        }

        fn dir(&self, relative: &str) -> PathBuf {
            let path = self.0.join(relative);
            std::fs::create_dir_all(&path).unwrap();
            path
        }

        fn file(&self, relative: &str) -> PathBuf {
            let path = self.0.join(relative);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, b"x").unwrap();
            path
        }
    }

    impl Drop for TempTree {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn bytes(path: &Path) -> Vec<u8> {
        use std::os::unix::ffi::OsStrExt;
        path.as_os_str().as_bytes().to_vec()
    }

    #[test]
    fn a_new_mount_name_space_copies_shared_bindings() {
        let tree = TempTree::new();
        let rootfs = bytes(&tree.dir("rootfs"));
        let mut fs = GuestFs::initialize(
            1,
            &[(String::from_utf8(rootfs).unwrap(), Some("/".to_string()))],
            b"/",
        );
        // A fork shares the binding table.
        let sibling = fs.bindings.clone();
        assert!(std::rc::Rc::strong_count(&fs.bindings) > 1);

        // unshare(CLONE_FS) alone keeps it: the working directory is
        // already per tracee in this port.
        fs.unshare_fs(false).unwrap();
        assert!(std::rc::Rc::ptr_eq(&fs.bindings, &sibling));

        // unshare(CLONE_NEWNS) splits it: the copy holds the same bindings.
        fs.unshare_fs(true).unwrap();
        assert!(!std::rc::Rc::ptr_eq(&fs.bindings, &sibling));
        assert_eq!(
            fs.bindings.borrow().entries(binding_rs::Side::Host),
            sibling.borrow().entries(binding_rs::Side::Host)
        );
        // Its bindings are its own now: another unshare copies nothing.
        assert_eq!(std::rc::Rc::strong_count(&fs.bindings), 1);
        let own = std::rc::Rc::as_ptr(&fs.bindings);
        fs.unshare_fs(true).unwrap();
        assert_eq!(std::rc::Rc::as_ptr(&fs.bindings), own);
    }

    #[test]
    fn the_root_binding_translates_and_detranslates() {
        let tree = TempTree::new();
        let passwd = tree.file("rootfs/etc/passwd");
        let rootfs = bytes(&tree.dir("rootfs"));
        let mut fs = GuestFs::initialize(
            1,
            &[(
                String::from_utf8(rootfs.clone()).unwrap(),
                Some("/".to_string()),
            )],
            b"/",
        );

        // The guest's "/etc/passwd" is the rootfs one.
        let translated = fs
            .translate_path(42, AT_FDCWD, b"/etc/passwd", true)
            .unwrap();
        assert_eq!(translated, bytes(&passwd));

        // And back: the root is removed.
        let mut path = translated;
        fs.detranslate_path(42, &mut path, None).unwrap();
        assert_eq!(path, b"/etc/passwd");
    }

    #[test]
    fn a_binding_maps_a_guest_path() {
        let tree = TempTree::new();
        tree.file("rootfs/etc/hosts");
        let bound = tree.dir("elsewhere");
        let rootfs = bytes(&tree.dir("rootfs"));
        let mut fs = GuestFs::initialize(
            1,
            &[
                (String::from_utf8(rootfs).unwrap(), Some("/".to_string())),
                (
                    String::from_utf8(bytes(&bound)).unwrap(),
                    Some("/mnt".to_string()),
                ),
            ],
            b"/",
        );

        // A file under the binding goes to its host directory, existing or
        // not (the final component is not checked).
        let translated = fs.translate_path(42, AT_FDCWD, b"/mnt/file", true).unwrap();
        assert_eq!(translated, [bytes(&bound), b"/file".to_vec()].concat());

        // The root binding still answers everything else.
        let translated = fs
            .translate_path(42, AT_FDCWD, b"/etc/hosts", true)
            .unwrap();
        assert_eq!(
            translated,
            [bytes(&tree.0), b"/rootfs/etc/hosts".to_vec()].concat()
        );
    }

    #[test]
    fn a_chroot_keeps_the_bindings_below_the_new_root() {
        let tree = TempTree::new();
        let rootfs = bytes(&tree.dir("rootfs"));
        let new_root = tree.dir("rootfs/newroot");
        tree.dir("rootfs/newroot/sub");
        tree.file("rootfs/newroot/etc/passwd");
        let elsewhere = tree.dir("elsewhere");
        tree.file("elsewhere/file");

        let mut fs = GuestFs::initialize(
            1,
            &[
                (
                    String::from_utf8(rootfs.clone()).unwrap(),
                    Some("/".to_string()),
                ),
                (
                    String::from_utf8(bytes(&elsewhere)).unwrap(),
                    Some("/newroot/mnt".to_string()),
                ),
            ],
            b"/",
        );
        fs.set_exe(1, b"/bin/sh");
        fs.cwd = b"/newroot/sub".to_vec();

        fs.apply_chroot(b"/newroot", true).unwrap();

        // The new root is the root binding ...
        assert_eq!(fs.root(), bytes(&new_root));
        // ... the binding below it moved along ...
        let translated = fs.translate_path(1, AT_FDCWD, b"/mnt/file", true).unwrap();
        use std::os::unix::ffi::OsStrExt;
        assert_eq!(
            translated,
            std::fs::canonicalize(elsewhere.join("file"))
                .unwrap()
                .as_os_str()
                .as_bytes()
                .to_vec()
        );
        // ... the working directory stayed ...
        assert_eq!(fs.cwd, b"/sub");
        // ... and the tables outside the name-space are kept.
        assert_eq!(fs.exes.borrow().get(&1), Some(&b"/bin/sh".to_vec()));

        // A path that can't be searched is -EPERM when not permitted, and
        // only checked otherwise.
        assert_eq!(fs.apply_chroot(b"/", false), Err(-1));
    }

    #[test]
    fn a_relative_path_is_from_the_cwd() {
        let tree = TempTree::new();
        let file = tree.file("rootfs/work/a");
        let rootfs = bytes(&tree.dir("rootfs"));
        let mut fs = GuestFs::initialize(
            1,
            &[(String::from_utf8(rootfs).unwrap(), Some("/".to_string()))],
            b"/work",
        );

        assert_eq!(
            fs.translate_path(42, AT_FDCWD, b"a", true).unwrap(),
            bytes(&file)
        );
    }

    #[test]
    fn the_bindings_are_initialized_root_first() {
        let tree = TempTree::new();
        tree.file("rootfs/etc/hosts");
        let bound = tree.dir("elsewhere");
        let rootfs = bytes(&tree.dir("rootfs"));
        let fs = GuestFs::initialize(
            1,
            &[
                (
                    String::from_utf8(rootfs.clone()).unwrap(),
                    Some("/".to_string()),
                ),
                (
                    String::from_utf8(bytes(&bound)).unwrap(),
                    Some("/mnt".to_string()),
                ),
            ],
            b"/",
        );

        // The pending list is emptied, both bindings are installed, and the
        // root is the last one of the guest list.
        assert_eq!(fs.bindings.borrow().pending_last(), None);
        assert_eq!(fs.bindings.borrow().len(Side::Guest), 2);
        assert_eq!(fs.root(), rootfs);
        // The binding is found from its guest path, and leads to its host.
        assert_eq!(
            fs.bindings
                .borrow()
                .get_path_binding(Side::Guest, b"/mnt/x"),
            Some(b"/mnt".as_slice())
        );
        let found = fs
            .bindings
            .borrow()
            .get_binding(Side::Guest, b"/mnt/x")
            .unwrap();
        assert_eq!(
            fs.bindings.borrow().binding_at(found.binding).host.path,
            bytes(&bound)
        );
    }
}
