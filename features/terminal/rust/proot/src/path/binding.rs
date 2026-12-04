//! Bindings: the `-b`/`-m` host-to-guest path mappings, as in
//! `path/binding.c`.
//!
//! The C code threads each `Binding` through two intrusive circular lists
//! (`CIRCLEQ`), one per side, and takes a talloc reference for every insertion.
//! The port keeps the same ownership model but stores the list order in a plain
//! `Vec`, each element still a talloc-referenced `*mut Binding`.

#![allow(dead_code)]

use std::ffi::CString;
use std::os::raw::c_int;

use crate::compat::{PATH_MAX, S_IFBLK, S_IFCHR, S_IFDIR, S_IFIFO, S_IFLNK, S_IFMT, S_IFREG, S_IFSOCK};
use crate::note::{self, ERROR, INTERNAL, SYSTEM, WARNING};
use crate::path::{
    belongs_to_guestfs, compare_paths, compare_paths2, guest_canonicalize, join_paths, realpath2,
    substitute_path_prefix, tracee_fs, tracee_fs_mut, Side, Comparison, Tracee,
};
use crate::talloc::{self, Ctx};
use crate::tracee::FileSystemNameSpace;

use super::temp::{create_temp_directory, create_temp_file};

const ENOENT: i32 = libc::ENOENT;
const ENAMETOOLONG: i32 = libc::ENAMETOOLONG;
const ENOMEM: i32 = libc::ENOMEM;

/// One host/guest path pair.
pub struct Binding {
    pub host: Vec<u8>,
    pub guest: Vec<u8>,
    pub need_substitution: bool,
    pub must_exist: bool,
}

/// One member of the global `tmpfs_list`, giving a binding a private,
/// writable backing directory.
pub struct Tmpfs {
    pub path: Vec<u8>,
    pub length: usize,
}

static mut TMPFS_LIST: Vec<*mut Tmpfs> = Vec::new();

#[allow(static_mut_refs)]
fn tmpfs_list() -> &'static mut Vec<*mut Tmpfs> {
    unsafe { &mut *std::ptr::addr_of_mut!(TMPFS_LIST) }
}

fn show(path: &[u8]) -> String {
    String::from_utf8_lossy(path).into_owned()
}

/// The list of a tracee's bindings for `side`.
fn list(fs: &FileSystemNameSpace, side: Side) -> &Vec<*mut Binding> {
    match side {
        Side::Guest => &fs.bindings.guest.list,
        Side::Host => &fs.bindings.host.list,
        Side::Pending => &fs.bindings.pending.list,
    }
}

pub fn list_mut(fs: &mut FileSystemNameSpace, side: Side) -> &mut Vec<*mut Binding> {
    match side {
        Side::Guest => &mut fs.bindings.guest.list,
        Side::Host => &mut fs.bindings.host.list,
        Side::Pending => &mut fs.bindings.pending.list,
    }
}

fn contains(fs: &FileSystemNameSpace, side: Side, binding: *mut Binding) -> bool {
    list(fs, side).iter().any(|&candidate| candidate == binding)
}

/// `print_bindings()`.
pub fn print_bindings(tracee: &Tracee) {
    let fs = tracee_fs(tracee);
    for &binding in fs.bindings.guest.list.iter() {
        let binding: &Binding = unsafe { &*binding };
        if binding.host == binding.guest {
            note::verbose(tracee, 1, &format!("binding = {}", show(&binding.guest)));
        } else {
            note::verbose(tracee,
                1,
                &format!("binding = {}:{}", show(&binding.guest), show(&binding.host)),
            );
        }
    }
}

/// `get_binding()`: the most specific binding whose `side` path contains
/// `path`.
pub fn get_binding(tracee: &Tracee, side: Side, path: &[u8]) -> Option<*mut Binding> {
    use crate::path::Comparison::{Path1IsPrefix, PathsAreEqual, PathsAreNotComparable};
    debug_assert!(path.first() == Some(&b'/'), "path must be absolute");
    let _ = PathsAreNotComparable;

    if side == Side::Pending {
        return None;
    }

    let fs = tracee_fs(tracee);
    for &binding in list(fs, side).iter() {
        let binding_ref: &Binding = unsafe { &*binding };
        let r#ref = if side == Side::Guest {
            &binding_ref.guest
        } else {
            &binding_ref.host
        };

        let comparison = compare_paths2(r#ref, path);
        if comparison != PathsAreEqual && comparison != Path1IsPrefix {
            continue;
        }

        // Avoid false positives when a prefix of the rootfs is used as an
        // asymmetric binding, ex.: proot -m /usr:/location /usr/local/slackware
        if side == Side::Host
            && compare_paths(&get_root(tracee), b"/") != PathsAreEqual
            && belongs_to_guestfs(tracee, path)
        {
            continue;
        }

        return Some(binding);
    }

    None
}

/// `get_path_binding()`: the path `side` of the binding containing `path`.
pub fn get_path_binding(tracee: &Tracee, side: Side, path: &[u8]) -> Option<Vec<u8>> {
    let binding = get_binding(tracee, side, path)?;
    let binding: &Binding = unsafe { &*binding };
    Some(if side == Side::Guest {
        binding.guest.clone()
    } else {
        binding.host.clone()
    })
}

/// `get_root()`: the host path of the guest rootfs.
pub fn get_root(tracee: &Tracee) -> Vec<u8> {
    if tracee.fs.is_null() {
        return Vec::new();
    }
    let fs = tracee_fs(tracee);

    if fs.bindings.guest.list.is_empty() {
        let Some(&last) = fs.bindings.pending.list.last() else {
            return Vec::new();
        };
        let binding: &Binding = unsafe { &*last };
        if compare_paths(&binding.guest, b"/") != Comparison::PathsAreEqual {
            return Vec::new();
        }
        return binding.host.clone();
    }

    let binding: &Binding = unsafe { &*fs.bindings.guest.list[fs.bindings.guest.list.len() - 1] };
    debug_assert_eq!(binding.guest, b"/");
    binding.host.clone()
}

/// `substitute_binding()`: replace the guest path prefix of `path` with its
/// host counterpart.
///
/// Returns -errno on error, 0 for a symmetric binding, and 1 when a
/// substitution happened.
pub fn substitute_binding(tracee: &Tracee, side: Side, path: &mut Vec<u8>) -> c_int {
    let binding = match get_binding(tracee, side, path) {
        Some(binding) => binding,
        None => return -ENOENT,
    };
    let binding: &Binding = unsafe { &*binding };

    // Is it a "symmetric" binding?
    if !binding.need_substitution {
        return 0;
    }

    let (r#ref, reverse_ref) = if side == Side::Guest {
        (&binding.guest, &binding.host)
    } else {
        (&binding.host, &binding.guest)
    };

    let status = substitute_path_prefix(path, r#ref, reverse_ref);
    if status < 0 {
        return -ENAMETOOLONG;
    }
    // The C function returns 1 when a substitution was performed.
    1
}

/// `remove_binding_from_all_lists()`.
pub fn remove_binding_from_all_lists(tracee: &Tracee, binding: *mut Binding) {
    let fs = tracee_fs(tracee);
    for side in [Side::Pending, Side::Guest, Side::Host] {
        if let Some(index) = list(fs, side).iter().position(|&candidate| candidate == binding) {
            let _ = index;
            let fs = tracee_fs_mut(tracee);
            list_mut(fs, side).retain(|&candidate| candidate != binding);
        }
    }
}

/// `hold_binding()`: take a reference from `holder`.
pub fn hold_binding(holder: Ctx, binding: *mut Binding) -> *mut Binding {
    talloc::talloc_reference(holder, binding as Ctx) as *mut Binding
}

/// `release_binding()`: drop the reference from `holder`.
pub fn release_binding(holder: Ctx, binding: *mut Binding) {
    talloc::talloc_unlink(holder, binding as Ctx);
}

/// `free_binding()`: remove `binding` from every list and free it.
pub fn free_binding(tracee: &Tracee, binding: *mut Binding) {
    if binding.is_null() {
        return;
    }

    // The anchor keeps the binding alive until the references taken by the
    // lists are released.
    let anchor = talloc::talloc_new(std::ptr::null_mut());
    if anchor.is_null() {
        return;
    }
    hold_binding(anchor, binding);
    remove_binding_from_all_lists(tracee, binding);
    release_binding(anchor, binding);
    talloc::talloc_free(anchor as Ctx);
}

/// `insort_binding()`: insert `binding` on `side` in the deterministic order
/// nested bindings require.
fn insort_binding(tracee: &Tracee, side: Side, binding: *mut Binding) {
    use Comparison::{Path1IsPrefix, Path2IsPrefix, PathsAreEqual};

    let fs = tracee_fs(tracee);
    let bindings = list(fs, side);
    let new_ref = match side {
        Side::Guest | Side::Pending => &unsafe { &*binding }.guest,
        Side::Host => &unsafe { &*binding }.host,
    };

    let mut previous: Option<usize> = None;
    let mut next: Option<usize> = None;

    for (index, &iter) in bindings.iter().enumerate() {
        let iter_ref = match side {
            Side::Guest | Side::Pending => &unsafe { &*iter }.guest,
            Side::Host => &unsafe { &*iter }.host,
        };
        // The comparison is new-vs-iterator, like the C code: PATH1_IS_PREFIX
        // means the new binding contains the iterator (so the new one goes
        // after it), PATH2_IS_PREFIX means the iterator is the container.
        match compare_paths2(new_ref, iter_ref) {
            PathsAreEqual => {
                if side != Side::Host {
                    let other: &Binding = unsafe { &*iter };
                    if std::env::var_os("PROOT_IGNORE_MISSING_BINDINGS").is_none() || tracee.verbose > 0 {
                        note::note(
                            Some(tracee),
                            WARNING,
                            INTERNAL,
                            &format!(
                                "both '{}' and '{}' are bound to '{}', only the last binding is active.",
                                show(new_ref),
                                show(&other.guest),
                                show(&other.host)
                            ),
                        );
                    }
                }
                // HOST list: keep the first binding.
                next = Some(index);
            }
            Path1IsPrefix => previous = Some(index + 1),
            Path2IsPrefix => {
                // Use the deepest container, the first one found.
                if next.is_none() {
                    next = Some(index);
                }
            }
            Comparison::PathsAreNotComparable => {}
        }
    }

    let index = previous.or(next).unwrap_or(bindings.len());
    let fs = tracee_fs_mut(tracee);
    list_mut(fs, side).insert(index, binding);
    talloc::talloc_reference(tracee_fs(tracee) as *const FileSystemNameSpace as Ctx, binding as Ctx);
}


/// `get_tmpfs()`: the tmpfs listing holding `path`.
fn get_tmpfs(path: &[u8]) -> Option<*mut Tmpfs> {
    for &tmpfs in tmpfs_list().iter() {
        let tmpfs_ref: &Tmpfs = unsafe { &*tmpfs };
        let comparison = compare_paths2(&tmpfs_ref.path, path);
        if comparison == Comparison::PathsAreEqual || comparison == Comparison::Path1IsPrefix {
            return Some(tmpfs);
        }
    }
    None
}

/// `hold_tmpfs()`: take a talloc reference on the binding's tmpfs listing.
fn hold_tmpfs(binding: &mut Binding) {
    if let Some(tmpfs) = get_tmpfs(&binding.guest) {
        talloc::talloc_reference(binding as *mut Binding as Ctx, tmpfs as Ctx);
    }
}

/// `insort_binding2()`: compute the substitution flags, then insert the
/// binding in both the GUEST and HOST lists.
fn insort_binding2(tracee: &Tracee, binding: *mut Binding) {
    let b: &mut Binding = unsafe { &mut *binding };
    b.need_substitution = compare_paths(&b.host, &b.guest) != Comparison::PathsAreEqual;
    hold_tmpfs(b);
    insort_binding(tracee, Side::Guest, binding);
    insort_binding(tracee, Side::Host, binding);
}

/// `insort_binding3()`: allocate a binding of `host_path` to `guest_path`.
pub fn insort_binding3(
    tracee: &Tracee,
    context: Ctx,
    host_path: &[u8],
    guest_path: &[u8],
) -> *mut Binding {
    debug_assert!(host_path.first() == Some(&b'/'));

    let binding = talloc::talloc_zero_size(context, std::mem::size_of::<Binding>()) as *mut Binding;
    if binding.is_null() {
        note::note(Some(tracee), ERROR, INTERNAL, "can't allocate a binding");
        return std::ptr::null_mut();
    }
    unsafe {
        std::ptr::write(
            binding,
            Binding {
                host: host_path.to_vec(),
                guest: guest_path.to_vec(),
                need_substitution: false,
                must_exist: true,
            },
        );
    }
    insort_binding2(tracee, binding);
    binding
}

/// `insort_host_only_binding()`: add `host_path` to the HOST list only, so
/// that host paths introduced by an extension are not wrongly translated.
pub fn insort_host_only_binding(tracee: &Tracee, context: Ctx, host_path: &[u8]) -> *mut Binding {
    debug_assert!(host_path.first() == Some(&b'/'));

    let binding = talloc::talloc_zero_size(context, std::mem::size_of::<Binding>()) as *mut Binding;
    if binding.is_null() {
        note::note(Some(tracee), ERROR, INTERNAL, "can't allocate a binding");
        return std::ptr::null_mut();
    }
    unsafe {
        std::ptr::write(
            binding,
            Binding {
                host: host_path.to_vec(),
                guest: Vec::new(),
                need_substitution: false,
                must_exist: true,
            },
        );
    }
    insort_binding(tracee, Side::Host, binding);
    binding
}

/// `free_host_only_bindings()`: drop every binding that is only in the HOST
/// list.
pub fn free_host_only_bindings(tracee: &Tracee) {
    let fs = tracee_fs(tracee);
    let only_host: Vec<*mut Binding> = fs
        .bindings
        .host
        .list
        .iter()
        .copied()
        .filter(|&binding| {
            !contains(fs, Side::Guest, binding) && !contains(fs, Side::Pending, binding)
        })
        .collect();
    for binding in only_host {
        free_binding(tracee, binding);
    }
}

/// `insort_tmpfs_binding()`: bind `guest_path` to a fresh temporary directory.
pub fn insort_tmpfs_binding(tracee: &Tracee, context: Ctx, guest_path: &[u8]) -> *mut Binding {
    let tmpfs = talloc::talloc_zero_size(context, std::mem::size_of::<Tmpfs>()) as *mut Tmpfs;
    if tmpfs.is_null() {
        note::note(Some(tracee), ERROR, INTERNAL, "can't allocate a tmpfs binding");
        return std::ptr::null_mut();
    }

    let Some(directory) = create_temp_directory(talloc::talloc_autofree_context(), "proot-tmpfs-") else {
        talloc::talloc_free(tmpfs as Ctx);
        return std::ptr::null_mut();
    };

    unsafe {
        std::ptr::write(
            tmpfs,
            Tmpfs {
                length: directory.len(),
                path: directory,
            },
        );
    }
    tmpfs_list().insert(0, tmpfs);

    let binding = insort_binding3(tracee, context, unsafe { &(*tmpfs).path }, guest_path);
    if !binding.is_null() {
        talloc::talloc_reference(binding as Ctx, tmpfs as Ctx);
    }
    talloc::talloc_unlink(tracee.ctx, tmpfs as Ctx);
    binding
}

/// `is_bound()`: whether a binding of `path` exists on `side`.
fn is_bound(tracee: &Tracee, path: &[u8], side: Side) -> bool {
    let fs = tracee_fs(tracee);
    for &binding in list(fs, side).iter() {
        let binding: &Binding = unsafe { &*binding };
        let r#ref = if side == Side::Guest {
            &binding.guest
        } else {
            &binding.host
        };
        let comparison = compare_paths2(r#ref, path);
        if comparison == Comparison::PathsAreEqual || comparison == Comparison::Path1IsPrefix {
            return true;
        }
    }
    false
}

/// `move_bindings()`: point every binding of the unlinked file `path` at its
/// kept copy `kept`.
fn move_bindings(tracee: &Tracee, path: &[u8], kept: &Tmpfs) {
    let anchors = talloc::talloc_new(std::ptr::null_mut());
    if anchors.is_null() {
        return;
    }

    let fs = tracee_fs(tracee);
    let candidates: Vec<*mut Binding> = fs
        .bindings
        .host
        .list
        .iter()
        .copied()
        .filter(|&binding| {
            let comparison = compare_paths2(&unsafe { &*binding }.host, path);
            comparison == Comparison::PathsAreEqual || comparison == Comparison::Path1IsPrefix
        })
        .collect();

    for binding in candidates {
        hold_binding(anchors, binding);
        let fs = tracee_fs_mut(tracee);
        {
            let binding_ref: &mut Binding = unsafe { &mut *binding };
            let mut host = if path.len() <= binding_ref.host.len() {
                kept.path.clone()
            } else {
                kept.path.clone()
            };
            if binding_ref.host.len() > path.len() {
                host.extend_from_slice(&binding_ref.host[path.len()..]);
            }
            binding_ref.host = host;
            let _root = get_root(tracee);
            binding_ref.need_substitution =
                compare_paths(&binding_ref.host, &binding_ref.guest) != Comparison::PathsAreEqual;
        }
        if let Some(tmpfs) = get_tmpfs(path) {
            hold_tmpfs(unsafe { &mut *binding });
            talloc::talloc_unlink(binding as Ctx, tmpfs as Ctx);
        }
        // Re-insert at the new place.
        list_mut(fs, Side::Host).retain(|&candidate| candidate != binding);
        insort_binding(tracee, Side::Host, binding);
        release_binding(anchors, binding);
    }

    talloc::talloc_free(anchors as Ctx);
}

/// `keep_bound_file()`: keep a copy of an unlinked, bound regular file so the
/// bindings still resolve.
///
/// Returns 1 when the file was kept, 0 otherwise.
pub fn keep_bound_file(tracee: &mut Tracee, host_path: &[u8], guest_path: &[u8]) -> c_int {
    // Skip files that are not bound.
    if !is_bound(tracee, host_path, Side::Host) {
        return 0;
    }

    // Skip files that are bound through their own guest path.
    if let Some(detranslated) = super::detranslate_path_opt(tracee, host_path, None) {
        if detranslated == guest_path {
            note::verbose(tracee,
                3,
                &format!("'{}' is bound location", show(host_path)),
            );
            return 0;
        }
    }

    let mut statl: libc::stat = unsafe { std::mem::zeroed() };
    let c_host = CString::new(host_path).unwrap_or_default();
    if unsafe { libc::lstat(c_host.as_ptr(), &mut statl) } < 0 {
        return 0;
    }
    if (statl.st_mode as u32) & S_IFMT == S_IFDIR {
        return 0;
    }

    let Some(kept) = create_temp_file(tracee.ctx, "proot-unlinked") else {
        return 0;
    };

    let c_kept = CString::new(kept.clone()).unwrap_or_default();
    if unsafe { libc::rename(c_host.as_ptr(), c_kept.as_ptr()) } < 0 {
        note::note(
            Some(tracee),
            WARNING,
            SYSTEM,
            &format!(
                "can't keep '{}' for its bindings: {}",
                show(host_path),
                std::io::Error::last_os_error()
            ),
        );
        return 0;
    }

    let tmpfs = Box::into_raw(Box::new(Tmpfs {
        path: kept,
        length: 0,
    }));
    tmpfs_list().insert(0, tmpfs);

    move_bindings(tracee, host_path, unsafe { &*tmpfs });

    talloc::talloc_unlink(tracee.ctx, tmpfs as Ctx);
    1
}

/// `new_binding()`: canonicalize the guest part of a `-b`/`-m` option and put
/// it in the PENDING list.
pub fn new_binding(
    tracee: &mut Tracee,
    host: &[u8],
    guest: Option<&[u8]>,
    must_exist: bool,
) -> *mut Binding {
    let guest = guest.unwrap_or(host);

    let binding = talloc::talloc_zero_size(tracee.ctx, std::mem::size_of::<Binding>()) as *mut Binding;
    if binding.is_null() {
        note::note(Some(tracee), ERROR, INTERNAL, "can't allocate a binding");
        return std::ptr::null_mut();
    }
    unsafe {
        std::ptr::write(
            binding,
            Binding {
                host: Vec::new(),
                guest: Vec::new(),
                need_substitution: false,
                must_exist,
            },
        );
    }

    // Host side: do not canonicalize "/proc/self/..." now, it depends on the
    // tracee's pid.
    let resolved_host = if host.starts_with(b"/proc/self/") {
        Some(host.to_vec())
    } else {
        let reconf_tracee = tracee.reconf.tracee;
        let result = if reconf_tracee.is_null() {
            realpath2(None, host, true)
        } else {
            realpath2(Some(unsafe { &mut *reconf_tracee }), host, true)
        };
        match result {
            Ok(path) => Some(path),
            Err(error) => {
                note::note(
                    Some(tracee),
                    WARNING,
                    INTERNAL,
                    &format!(
                        "can't sanitize binding \"{}\": {}",
                        show(host),
                        std::io::Error::from_raw_os_error(-error)
                    ),
                );
                None
            }
        }
    };

    let Some(resolved_host) = resolved_host else {
        return std::ptr::null_mut();
    };
    unsafe { (*binding).host = resolved_host };

    // Guest side: if it is relative, prepend the guest cwd.
    let guest_absolute = guest.first() == Some(&b'/');
    let base = if guest_absolute {
        b"/".to_vec()
    } else {
        let reconf_tracee = tracee.reconf.tracee;
        if reconf_tracee.is_null() {
            let mut buffer = vec![0u8; PATH_MAX as usize];
            let status = unsafe { libc::getcwd(buffer.as_mut_ptr() as *mut libc::c_char, buffer.len()) };
            if status.is_null() {
                b"/".to_vec()
            } else {
                buffer
            }
        } else {
            super::getcwd2(unsafe { &*reconf_tracee }).unwrap_or_else(|_| b"/".to_vec())
        }
    };
    let joined = if guest_absolute {
        guest.to_vec()
    } else {
        match join_paths(&[&base, guest]) {
            Ok(path) => path,
            Err(_) => {
                note::note(
                    Some(tracee),
                    WARNING,
                    INTERNAL,
                    &format!("can't sanitize binding \"{}\"", show(host)),
                );
                return std::ptr::null_mut();
            }
        }
    };
    unsafe { (*binding).guest = joined };

    talloc::talloc_reference(tracee_fs(tracee) as *const FileSystemNameSpace as Ctx, binding as Ctx);
    insort_binding(tracee, Side::Pending, binding);
    binding
}

/// `initialize_binding()`: canonicalize the guest part of a pending binding
/// and move it to the real lists.
fn initialize_binding(tracee: &mut Tracee, binding: *mut Binding) {
    let binding_ref: &mut Binding = unsafe { &mut *binding };
    if binding_ref.guest == b"/" {
        // Nothing to canonicalize for the rootfs.
        remove_pending(tracee, binding);
        insort_binding2(tracee, binding);
        return;
    }

    // Strip the "!" suffix, it means "do not dereference".
    if binding_ref.guest.last() == Some(&b'!') {
        binding_ref.guest.pop();
    }

    // Check if the host path exists.
    let c_host = CString::new(binding_ref.host.clone()).unwrap_or_default();
    let mut statl: libc::stat = unsafe { std::mem::zeroed() };
    if unsafe { libc::lstat(c_host.as_ptr(), &mut statl) } < 0 {
        // The guest path type is only known when the host path exists; build
        // the glue from the host path's type otherwise.
        tracee.glue_type = S_IFREG;
    } else {
        // The glue placeholder has the type of the host path.  A non-zero
        // glue_type is what enables the creation of the missing guest
        // components in canonicalize(): it must stay non-zero for a
        // directory too, otherwise a binding such as
        // "/data/user/0/<package>" is dropped with "sanitizing the guest
        // path (binding): No such file or directory" as soon as one of its
        // parent directories is missing from the rootfs.
        tracee.glue_type = (statl.st_mode as u32) & S_IFMT;
    }
    let _ = (S_IFBLK, S_IFCHR, S_IFIFO, S_IFSOCK, S_IFLNK);

    // Canonicalize the guest path.
    let guest_path = binding_ref.guest.clone();
    match guest_canonicalize(tracee, &guest_path) {
        Ok(canonical) => binding_ref.guest = canonical,
        Err(error) => {
            note::note(
                Some(tracee),
                WARNING,
                INTERNAL,
                &format!(
                    "sanitizing the guest path (binding) \"{}\": {}",
                    show(&guest_path),
                    std::io::Error::from_raw_os_error(-error)
                ),
            );
            // Never leak the glue type: it would disable the extension
            // notifications and enable the glue creation for every later
            // path translation of this tracee.
            tracee.glue_type = 0;
            return;
        }
    }

    // The finality kept by canonicalize() must not be part of a binding key.
    super::chop_finality(&mut binding_ref.guest);

    // The glue_type is only used while creating the glue.
    tracee.glue_type = 0;

    remove_pending(tracee, binding);
    insort_binding2(tracee, binding);
}

fn remove_pending(tracee: &mut Tracee, binding: *mut Binding) {
    let fs = tracee_fs_mut(tracee);
    fs.bindings.pending.list.retain(|&candidate| candidate != binding);
}

/// `add_induced_bindings()`: add the bindings implied by the difference
/// between the old and new configurations.
fn add_induced_bindings(tracee: &mut Tracee, new_binding: *mut Binding) {
    let reconf_tracee = tracee.reconf.tracee;
    if reconf_tracee.is_null() {
        return;
    }

    let new_host = unsafe { &(*new_binding).host.clone() };
    let new_guest = unsafe { &(*new_binding).guest.clone() };

    let old_fs = unsafe { &*reconf_tracee }.fs;
    if old_fs.is_null() {
        return;
    }
    let old_list: Vec<*mut Binding> = unsafe { &*old_fs }.bindings.guest.list.clone();

    for &old in old_list.iter() {
        let old: &Binding = unsafe { &*old };
        if compare_paths2(new_host, &old.host) != Comparison::Path1IsPrefix {
            continue;
        }

        let prefix_length = if new_host.len() > 1 { new_host.len() } else { 1 };
        let tail = &old.host[prefix_length.min(old.host.len())..];
        let induced_guest = match join_paths(&[new_guest, tail]) {
            Ok(path) => path,
            Err(_) => continue,
        };

        note::verbose(tracee,
            1,
            &format!(
                "induced binding: {}:{} (old) & {}:{} (new) -> {}:{} (induced)",
                show(&old.guest),
                show(&old.host),
                show(new_guest),
                show(new_host),
                show(&induced_guest),
                show(new_host)
            ),
        );

        insort_binding3(tracee, tracee.ctx, new_host, &induced_guest);
    }
}

/// `initialize_bindings()`: turn the PENDING list into the GUEST and HOST
/// lists.
pub fn initialize_bindings(tracee: &mut Tracee) -> c_int {
    {
        let fs = tracee_fs_mut(tracee);
        if !fs.bindings.guest.list.is_empty() || !fs.bindings.host.list.is_empty() {
            return 0;
        }
    }
    let pending = tracee_fs(tracee).bindings.pending.list.clone();
    if pending.is_empty() {
        note::note(Some(tracee), ERROR, INTERNAL, "no binding defined");
        return -1;
    }

    // The last pending binding must be the rootfs binding.
    let last = *pending.last().unwrap();
    debug_assert_eq!(unsafe { &*last }.guest, b"/");

    for &binding in pending.iter().rev() {
        initialize_binding(tracee, binding);
        add_induced_bindings(tracee, binding);
    }

    if tracee.verbose > 0 {
        print_bindings(tracee);
    }
    0
}

/// `copy_bindings()`: copy the GUEST and HOST lists of `from` into `tracee`.
pub fn copy_bindings(tracee: &mut Tracee, from: *const FileSystemNameSpace) -> c_int {
    let Some(from) = (unsafe { from.as_ref() }) else {
        return -libc::EINVAL;
    };

    let to = tracee_fs_mut(tracee);
    let previous_guest = to.bindings.guest.list.clone();
    let previous_host = to.bindings.host.list.clone();
    to.bindings.guest.list.clear();
    to.bindings.host.list.clear();

    for &binding in from.bindings.host.list.iter() {
        let binding_ref: &Binding = unsafe { &*binding };
        let copied = if from
            .bindings
            .guest
            .list
            .iter()
            .any(|&candidate| candidate as *const Binding == binding as *const Binding)
        {
            insort_binding3(tracee, tracee.ctx, &binding_ref.host, &binding_ref.guest)
        } else {
            insort_host_only_binding(tracee, tracee.ctx, &binding_ref.host)
        };
        if copied.is_null() {
            // Restore the previous lists.
            let to = tracee_fs_mut(tracee);
            to.bindings.guest.list = previous_guest;
            to.bindings.host.list = previous_host;
            return -ENOMEM;
        }
    }

    // Unlink the previous lists.
    let to = tracee_fs_mut(tracee);
    for binding in previous_guest.iter().chain(previous_host.iter()) {
        talloc::talloc_unlink(to as *const FileSystemNameSpace as Ctx, *binding as Ctx);
    }
    0
}

/// `remember_fd_path` support: the binding that owns `host_path`.
pub fn get_host_binding(tracee: &Tracee, path: &[u8]) -> Option<*mut Binding> {
    get_binding(tracee, Side::Host, path)
}

/// Kept for the C `Path` struct consumers.
pub fn binding_host(binding: &Binding) -> &[u8] {
    &binding.host
}

/// Kept for the C `Path` struct consumers.
pub fn binding_guest(binding: &Binding) -> &[u8] {
    &binding.guest
}
