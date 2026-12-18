//! Port of `keep_bound_file()` (`path/binding.c`): when the guest removes a
//! file that bindings lead to, the file is moved to a temporary one, which
//! the bindings lead to from now on.
//!
//! A mount holds the file it was made from, whereas a binding is only a
//! path to it.  For instance bubblewrap removes the source of the mounts it
//! makes for `--bind-data` and `--ro-bind-data` right after.  The file is
//! moved to a temporary one, which is removed once no binding leads to it
//! anymore.
//!
//! The C keeps the temporary files of the whole process in a global list,
//! owned by the bindings that hold them (talloc references).  Here a
//! [`Tmpfs`] is a value, and the bindings that lead to it are the ones that
//! hold it: the host keeps the list and drops an entry once no binding of
//! any tracee leads into it (see `hold_tmpfs()`).

#![forbid(unsafe_code)]

use std::path::PathBuf;

use crate::Bindings;

/// The `Tmpfs` of `path/binding.c`: the directory standing for a tmpfs the
/// guest mounted, or the file standing for one the guest removed while
/// bindings lead to it.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Tmpfs {
    /// The host path.
    pub path: Vec<u8>,
    /// Its length, cached as the C's `length`.
    pub length: usize,
}

impl Tmpfs {
    pub fn new(path: &[u8]) -> Self {
        Tmpfs {
            path: path.to_vec(),
            length: path.len(),
        }
    }
}

/// Port of `get_tmpfs()`: the tmpfs `path` lies in, if any: its directory
/// or a parent of it.
pub fn get_tmpfs<'a>(tmpfs_list: &'a [Tmpfs], path: &[u8]) -> Option<&'a Tmpfs> {
    tmpfs_list.iter().find(|tmpfs| {
        matches!(
            path_rs::port::compare_paths2(&tmpfs.path, path),
            path_rs::port::Comparison::PathsAreEqual | path_rs::port::Comparison::Path1IsPrefix
        )
    })
}

/// Port of `hold_tmpfs()`: record that `bindings` holds the tmpfs its
/// `binding_index`-th binding lies in, if any.  Returns the tmpfs when found.
///
/// The C takes a talloc reference from the binding to the tmpfs; here the
/// caller keeps the tmpfs alive (it is stored in the host's list) and the
/// binding table only records that it leads there.
pub fn hold_tmpfs(
    bindings: &Bindings,
    binding_index: usize,
    tmpfs_list: &[Tmpfs],
) -> Option<Tmpfs> {
    let binding = bindings.binding_at(binding_index);
    get_tmpfs(tmpfs_list, &binding.host.path).cloned()
}

/// What [`keep_bound_file`] needs from the process, besides the tracee's
/// bindings.
pub trait KeepHost {
    /// Run `f` on the bindings of the tracee the syscall belongs to.
    fn with_bindings<R>(&mut self, f: impl FnOnce(&mut Bindings) -> R) -> R;
    /// Run `f` on the bindings of each tracee of the process, one at a time,
    /// as the C walks its tracee list: `tracee->fs` may be `None` for a
    /// tracee without any, and then it has no binding.  A table shared by
    /// several tracees is given once per tracee, as in the C.
    fn for_each_tracee_bindings(&mut self, f: impl FnMut(&mut Bindings));
    /// `lstat(path)`: the metadata, or `None` on error.
    fn lstat(&mut self, path: &[u8]) -> Option<std::fs::Metadata>;
    /// `create_temp_file(tracee->ctx, "proot-unlinked")`: the name of an
    /// empty temporary file.
    fn create_temp_file(&mut self, prefix: &str) -> std::io::Result<PathBuf>;
    /// `rename(host_path, kept)`: move the file.
    fn rename(&mut self, from: &[u8], to: &[u8]) -> std::io::Result<()>;
    /// `LIST_INSERT_HEAD(&tmpfs_list, kept, link)` with `forget_tmpfs()` as
    /// its destructor: record the tmpfs of the kept file, so that it is
    /// removed once no binding leads to it anymore.
    fn insert_tmpfs(&mut self, tmpfs: Tmpfs);
    /// `VERBOSE(tracee, 1, ...)`.
    fn verbose(&mut self, level: i32, message: &str);
}

/// Port of `keep_bound_file(Tracee *tracee, const char *host_path, const
/// char *guest_path)`: the file `host_path` the guest removes through
/// `guest_path` is moved to a temporary one when bindings lead to it.
///
/// Nothing changes when no binding leads to `host_path`, when it is a
/// directory, when the guest removes it through one of its own bindings,
/// that is a mount point the kernel wouldn't remove, or when the file can't
/// be moved.  Returns 1 if the file was moved, otherwise 0.
pub fn keep_bound_file<H: KeepHost>(host: &mut H, host_path: &[u8], guest_path: &[u8]) -> i32 {
    // Is any tracee bound to it?
    let mut bound = false;
    host.for_each_tracee_bindings(|bindings| {
        if bindings.is_bound(host_path, None) {
            bound = true;
        }
    });
    if !bound {
        return 0;
    }

    // The tracee itself removing it through a binding of its own?
    if host.with_bindings(|bindings| bindings.is_bound(host_path, Some(guest_path))) {
        return 0;
    }

    let Some(statl) = host.lstat(host_path) else {
        return 0;
    };
    if statl.is_dir() {
        return 0;
    }

    let kept = match host.create_temp_file("proot-unlinked") {
        Ok(kept) => kept,
        Err(_) => return 0,
    };
    let kept_path = {
        use std::os::unix::ffi::OsStrExt;
        kept.as_os_str().as_bytes().to_vec()
    };
    if kept_path.len() >= crate::PATH_MAX {
        return 0;
    }

    // It replaces the empty temporary file.
    if let Err(error) = host.rename(host_path, &kept_path) {
        host.verbose(
            1,
            &format!(
                "can't keep '{}' for its bindings: {error}",
                String::from_utf8_lossy(host_path)
            ),
        );
        return 0;
    }

    host.insert_tmpfs(Tmpfs::new(&kept_path));

    // Every tracee's bindings to it now lead to the kept file.
    host.for_each_tracee_bindings(|bindings| {
        bindings.move_bindings(host_path, &kept_path);
    });

    1
}
