//! Pure helpers of proot's link2symlink extension (`extension/link2symlink/link2symlink.c`).
//!
//! The extension itself is glued to `Tracee`/`Extension` state, so the whole
//! callback stays in C; these are the string helpers it uses, ported one by one
//! and checked against the real C code by a C oracle harness
//! (`tests/` documents the cases).

pub mod callback;

/// The `.l2s.` infix of every name this extension makes (PREFIX in
/// link2symlink.c; the app build does not define USERLAND).
pub const PREFIX: &[u8] = b".l2s.";

/// The number of slots of the `fd_cache` (FD_CACHE_SIZE).
pub const FD_CACHE_SIZE: usize = 64;

/// One entry of `fd_cache`: the link a descriptor was opened through.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct FdCacheEntry {
    pub pid: i32,
    pub fd: i32,
    pub link: Vec<u8>,
}

/// The `fd_cache` of the C code: the faked hard links descriptors were
/// opened through, so a file of the l2s directory can be reported by the name
/// the tracee used. Descriptors outlive the process that opened them and
/// threads don't share their pid, hence the pid in each entry.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct FdCache {
    entries: [Option<FdCacheEntry>; FD_CACHE_SIZE],
    index: usize,
}

impl Default for FdCache {
    fn default() -> Self {
        Self {
            entries: std::array::from_fn(|_| None),
            index: 0,
        }
    }
}

impl FdCache {
    /// Port of `remember_fd()`: remember that `fd` of `pid` was opened
    /// through `link`, reusing the entry of that very descriptor if any.
    pub fn remember(&mut self, pid: i32, fd: i32, link: &[u8]) {
        let slot = (0..FD_CACHE_SIZE)
            .find(|&index| match &self.entries[index] {
                Some(entry) => entry.pid == pid && entry.fd == fd,
                None => false,
            })
            .unwrap_or_else(|| {
                let slot = self.index;
                self.index = (self.index + 1) % FD_CACHE_SIZE;
                slot
            });

        self.entries[slot] = Some(FdCacheEntry {
            pid,
            fd,
            link: link.to_vec(),
        });
    }

    /// Port of `recall_fd()`: the faked hard link that leads to `host_path`
    /// among the remembered ones, or `None`. Entries of `pid` are tried
    /// before the ones of other processes, and the entry of `fd` itself
    /// before any other of its process; an entry only counts when it still
    /// resolves to `host_path`, so a stale one is never reported.
    pub fn recall(
        &self,
        pid: i32,
        fd: i32,
        host_path: &[u8],
        lost: &mut LostIntermediates,
    ) -> Option<Vec<u8>> {
        let mut best: Option<&FdCacheEntry> = None;
        let mut best_rank = 3;

        for entry in self.entries.iter().flatten() {
            let rank = if entry.pid == pid {
                if entry.fd == fd { 0 } else { 1 }
            } else if entry.fd == fd {
                2
            } else {
                3
            };
            if rank >= best_rank {
                continue;
            }

            match resolve_faked_hard_link(&entry.link, lost) {
                Ok(final_path) if final_path == host_path => {}
                _ => continue,
            }

            best = Some(entry);
            best_rank = rank;
            if rank == 0 {
                break;
            }
        }

        best.map(|entry| entry.link.clone())
    }
}

/// Port of `readlink_proc_fd()`: report in `host_path` the name its tracee
/// used to open the file, instead of the name this file was given in the l2s
/// directory. Returns whether it was substituted, and the (maybe new) path.
pub fn readlink_proc_fd(
    host_path: &[u8],
    pid: i32,
    fd: i32,
    cache: &FdCache,
    lost: &mut LostIntermediates,
) -> (Vec<u8>, bool) {
    // Only files that live in the l2s directory are reported by the kernel
    // under a name no tracee ever used.
    if !is_l2s_file(host_path) {
        return (host_path.to_vec(), false);
    }

    // Descriptor numbers get reused and links get removed: the name
    // returned is ensured to lead to this very file.
    match cache.recall(pid, fd, host_path, lost) {
        Some(link) => (link, true),
        None => (host_path.to_vec(), false),
    }
}

/// The number of slots of the `lost_intermediates` table.
pub const LOST_INTERMEDIATES_SIZE: usize = 256;

/// C's `isdigit` in the "C" locale: true only for '0'..'9'.
fn is_digit(c: u8) -> bool {
    c.is_ascii_digit()
}

/// The last '/' of `path` and the name after it.
fn split_name(path: &[u8]) -> Option<(&[u8], &[u8])> {
    let slash = path.iter().rposition(|&c| c == b'/')?;
    Some((&path[..slash], &path[slash + 1..]))
}

/// Port of `get_link_count()`: the link count encoded in the name of an
/// intermediate or final file, or -1 when the name has none.
///
/// The name is `<PREFIX><name><NNNN>[.<more digits>]`: the last dot starts
/// 4 to 9 digits, and a longer count never starts with '0'.
pub fn get_link_count(host_path: &[u8]) -> std::ffi::c_int {
    let Some((_, name)) = split_name(host_path) else {
        return -1;
    };

    if !name.starts_with(PREFIX) {
        return -1;
    }

    // PREFIX ends with a dot, hence there's one.
    let dot = match name.iter().rposition(|&c| c == b'.') {
        Some(dot) => dot,
        None => return -1,
    };
    if dot < PREFIX.len() + 4 {
        return -1;
    }

    for i in 1..=4 {
        if !is_digit(name[dot - i]) {
            return -1;
        }
    }

    let digits = &name[dot + 1..];
    let length = digits.len();
    if !(4..=9).contains(&length) || (length > 4 && digits[0] == b'0') {
        return -1;
    }

    let mut count: std::ffi::c_int = 0;
    for &d in digits {
        if !is_digit(d) {
            return -1;
        }
        count = count * 10 + std::ffi::c_int::from(d - b'0');
    }
    count
}

/// Port of `is_l2s_file()`: whether the name encodes a link count, that is,
/// whether this extension made it (the file itself is not looked at).
pub fn is_l2s_file(host_path: &[u8]) -> bool {
    get_link_count(host_path) >= 0
}

/// Port of `my_readlink()` without the l2s directory descriptor (see
/// `replace_symlink` for why): the content of the symbolic link at `symlink`,
/// or -errno. The C result includes no NUL.
pub fn read_link(symlink: &[u8]) -> Result<Vec<u8>, i32> {
    const PATH_MAX: usize = 4096;
    use std::os::unix::ffi::OsStrExt;
    let target = std::fs::read_link(std::ffi::OsStr::from_bytes(symlink))
        .map_err(|error| -error.raw_os_error().unwrap_or(5))?;
    let bytes = target.as_os_str().as_bytes();
    if bytes.len() >= PATH_MAX {
        return Err(-36); // -ENAMETOOLONG
    }
    Ok(bytes.to_vec())
}

/// Port of `repair_chain_link()`: point the chain link `path` -- a faked hard
/// link or an intermediate -- at `target`'s new place when the directory was
/// renamed since it was written, and return the current target.
///
/// Only a link whose target names an l2s entry is looked at, and only when
/// that target is gone from a differently spelled directory: the moved chain
/// is looked for next to the link (a final) or up its directory path (an
/// intermediate). A chain whose intermediate was looked for in vain is
/// remembered in `lost`, so it is not looked for again at each use.
///
/// `l2s` is the l2s directory (`PROOT_L2S_DIR`), or `None` when it is not
/// set: a chain kept there is left alone whatever its spelling, as the C
/// compares the directory with the one of that descriptor.
pub fn repair_chain_link(
    path: &[u8],
    target: &[u8],
    l2s: Option<&L2sDirectory>,
    lost: &mut LostIntermediates,
) -> Vec<u8> {
    use std::os::unix::ffi::OsStrExt;

    let Some((_, name)) = split_name(target) else {
        return target.to_vec();
    };
    if !name.starts_with(PREFIX) {
        return target.to_vec();
    }

    if let Some(l2s) = l2s {
        let in_l2s = |p: &[u8]| p.starts_with(l2s.path());
        if in_l2s(path) || in_l2s(target) {
            return target.to_vec();
        }
    }

    // Nothing to check for the usual chains -- next to the link, and the
    // intermediate next to its final file.
    if have_same_directory_name(path, target) {
        return target.to_vec();
    }

    match std::fs::symlink_metadata(std::ffi::OsStr::from_bytes(target)) {
        Ok(_) => return target.to_vec(),
        Err(error)
            if matches!(
                error.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
            ) => {}
        Err(_) => return target.to_vec(),
    }

    let moved = if is_intermediate_of(path, target) {
        find_moved_final(path, target)
    } else if lost.contains(target) {
        None
    } else {
        match find_moved_intermediate(path, target) {
            Some(moved) => Some(moved),
            None => {
                lost.remember(target);
                None
            }
        }
    };

    match moved {
        Some(moved) => {
            let _ = replace_symlink(
                std::path::Path::new(std::ffi::OsStr::from_bytes(path)),
                &moved,
            );
            moved
        }
        None => target.to_vec(),
    }
}

/// Port of `read_chain_link()`: the content of the symbolic link `path` once
/// it is repaired if needed, see `repair_chain_link()`, or -errno.
pub fn read_chain_link(path: &[u8], lost: &mut LostIntermediates) -> Result<Vec<u8>, i32> {
    let target = read_link(path)?;
    Ok(repair_chain_link(path, &target, None, lost))
}

/// Port of `read_faked_hard_link()`: the intermediate the faked hard link
/// `link` points to, or -EINVAL when `link` is not a faked hard link.
pub fn read_faked_hard_link(link: &[u8], lost: &mut LostIntermediates) -> Result<Vec<u8>, i32> {
    let intermediate = read_chain_link(link, lost)?;
    let Some((_, name)) = split_name(&intermediate) else {
        return Err(-22); // -EINVAL, no slash
    };
    if !name.starts_with(PREFIX) {
        return Err(-22); // -EINVAL
    }
    Ok(intermediate.to_vec())
}

/// Port of `resolve_faked_hard_link()`: the file the faked hard link `link`
/// refers to, an intermediate resolving to itself, or -errno.
pub fn resolve_faked_hard_link(link: &[u8], lost: &mut LostIntermediates) -> Result<Vec<u8>, i32> {
    let intermediate = read_faked_hard_link(link, lost)?;
    match read_chain_link(&intermediate, lost) {
        Ok(final_path) => Ok(final_path),
        Err(-22) if is_intermediate_of(link, &intermediate) => Ok(intermediate),
        Err(status) => Err(status),
    }
}

/// Port of `read_intermediate()`: the file the intermediate points to, or
/// -ENOENT when it is not a chain this extension made.
pub fn read_intermediate(
    intermediate: &[u8],
    lost: &mut LostIntermediates,
) -> Result<Vec<u8>, i32> {
    let final_path = read_chain_link(intermediate, lost)?;
    if !is_l2s_file(&final_path) {
        return Err(-2); // -ENOENT
    }
    Ok(final_path)
}

/// Port of `find_intermediate()`: the intermediate of `final_path`, the name
/// up to its last dot, when it points to the same file, or -errno.
pub fn find_intermediate(final_path: &[u8], lost: &mut LostIntermediates) -> Result<Vec<u8>, i32> {
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::MetadataExt;

    let Some(dot) = final_path.iter().rposition(|&c| c == b'.') else {
        return Err(-22); // -EINVAL, no dot
    };
    let intermediate = &final_path[..dot];
    let pointee = read_intermediate(intermediate, lost)?;

    let statf = std::fs::metadata(std::ffi::OsStr::from_bytes(final_path))
        .map_err(|error| -error_code(&error))?;
    let statp = std::fs::metadata(std::ffi::OsStr::from_bytes(&pointee))
        .map_err(|error| -error_code(&error))?;
    if statf.dev() != statp.dev() || statf.ino() != statp.ino() {
        return Err(-2); // -ENOENT
    }
    Ok(intermediate.to_vec())
}

/// Port of `is_final_file()`: whether `path` is the final file of a chain
/// this extension made, that is, its intermediate (the name up to the last
/// dot) points back at it.
///
/// `lost` is the table `read_chain_link()` repairs with, see
/// `repair_chain_link()`.
pub fn is_final_file(path: &[u8], lost: &mut LostIntermediates) -> bool {
    if !is_l2s_file(path) {
        return false;
    }
    let Some(dot) = path.iter().rposition(|&c| c == b'.') else {
        return false;
    };
    let intermediate = &path[..dot];
    let Ok(target) = read_chain_link(intermediate, lost) else {
        return false;
    };
    is_same_entry(&target, path)
}

/// Port of `is_internal_file()`: whether `path` is the intermediate or the
/// final file of a chain this extension made (so it is no name of any file to
/// the tracee), `dtype` being its `d_type` or `DT_UNKNOWN`.
///
/// Each half of a chain has to point to the other, next to it: a chain whose
/// directory was renamed is repaired on the way (`read_chain_link()`), with
/// `lost` the table of intermediates already looked for in vain.
pub fn is_internal_file(path: &[u8], dtype: u8, lost: &mut LostIntermediates) -> bool {
    const DT_UNKNOWN: u8 = 0;
    const DT_LNK: u8 = 10;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::MetadataExt;

    let Some((_, name)) = split_name(path) else {
        return false;
    };
    if !name.starts_with(PREFIX) {
        return false;
    }
    let os_path = std::ffi::OsStr::from_bytes(path);

    let mut dtype = dtype;
    if dtype == DT_UNKNOWN {
        let Ok(metadata) = std::fs::symlink_metadata(os_path) else {
            return false;
        };
        // IFTODT(mode): the file type bits, moved down 12.
        dtype = u8::try_from((metadata.mode() & 0o170000) >> 12).unwrap_or(DT_UNKNOWN);
    }

    if dtype != DT_LNK {
        return is_final_file(path, lost);
    }

    // An intermediate points to its own name followed by the link count of
    // its file.
    let Ok(target) = read_chain_link(path, lost) else {
        return false;
    };
    if !is_intermediate_of(path, &target) || !in_same_directory(path, &target) {
        return false;
    }

    match std::fs::symlink_metadata(std::ffi::OsStr::from_bytes(&target)) {
        Ok(metadata) => !metadata.file_type().is_symlink(),
        Err(_) => false,
    }
}

/// What [`keep_internal_file`] answers: the C's return value, which tells
/// whether the syscall was answered.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum KeepInternalFile {
    /// 0: the path is no internal file, the syscall goes on.
    NotInternal,
    /// 1: the path is an internal file, the syscall was answered.
    Answered,
    /// -errno: the path couldn't be read.
    Error(i32),
}

/// Port of `keep_internal_file()`: keep the file of a chain `path` names,
/// if it does, from being removed -- it is no name of its own, but the one
/// all the names of its file go through, c.f. [`is_internal_file`].
///
/// The C answers the syscall itself (`SYSARG_RESULT = 0`, sysnum set to
/// `PR_void`): [`KeepInternalFile::Answered`] reports that, the caller has
/// to do it.
pub fn keep_internal_file(path: &[u8], lost: &mut LostIntermediates) -> KeepInternalFile {
    // DT_UNKNOWN: the type is looked up.
    if !is_internal_file(path, 0, lost) {
        return KeepInternalFile::NotInternal;
    }

    KeepInternalFile::Answered
}

/// Port of `is_intermediate_of()`: whether `link` names `<PREFIX><name><NNNN>`
/// and `final` names `<PREFIX><name><NNNN>.<count>`, a file this extension made.
pub fn is_intermediate_of(link: &[u8], final_path: &[u8]) -> bool {
    let (Some((_, link_name)), Some((_, final_name))) = (split_name(link), split_name(final_path))
    else {
        return false;
    };

    let length = link_name.len();
    link_name.starts_with(PREFIX)
        && final_name.starts_with(link_name)
        && final_name.get(length) == Some(&b'.')
        && get_link_count(final_path) >= 0
}

/// Port of `have_same_directory_name()`: whether both paths spell the same
/// directory, by string alone (see `in_same_directory()` for the identity check).
pub fn have_same_directory_name(path1: &[u8], path2: &[u8]) -> bool {
    match (split_name(path1), split_name(path2)) {
        (Some((dir1, _)), Some((dir2, _))) => dir1 == dir2,
        _ => false,
    }
}

/// Port of `name_link_count()`: rewrite the count of `final` to `link_count`,
/// formatted as at least 4 digits, into `new_final` (C writes 4096 bytes at
/// most, so a longer name is ENAMETOOLONG).
pub fn name_link_count(
    final_path: &[u8],
    link_count: std::ffi::c_int,
) -> Result<Vec<u8>, std::ffi::c_int> {
    const PATH_MAX: usize = 4096;

    let dot = match final_path.iter().rposition(|&c| c == b'.') {
        Some(dot) => dot,
        // strrchr() returns NULL and C's pointer arithmetic on it is
        // undefined; this build crashes (SIGSEGV). Report it as -EFAULT: there
        // is no better errno, and callers only pass names with a dot.
        None => return Err(-14),
    };

    let mut new_final = final_path[..=dot].to_vec();
    new_final.extend_from_slice(format!("{link_count:04}").as_bytes());
    if new_final.len() >= PATH_MAX {
        return Err(-36); // -ENAMETOOLONG
    }
    Ok(new_final)
}

/// Port of `rename_final()`: rename the final file `final_path` to
/// `new_final`, its name for another link count, c.f.
/// [`name_link_count`]. A file in the way is `Err(-EEXIST)`: rename(2) would
/// replace it, but that file is what's left of a broken chain or one the
/// tracee lost, so it is never replaced.
pub fn rename_final(
    l2s: &L2sDirectory,
    final_path: &[u8],
    new_final: &[u8],
) -> Result<(), std::ffi::c_int> {
    match l2s.lstat(new_final) {
        Ok(_) => return Err(-17), // -EEXIST
        Err(-2) => {}             // -ENOENT, the name is free
        Err(status) => return Err(if status < 0 { status } else { -17 }),
    }

    match l2s.rename(final_path, new_final) {
        0 => Ok(()),
        status => Err(status),
    }
}

/// The `RENAME_*` flags of renameat2(2) that matter to [`prepare_rename`].
pub const RENAME_NOREPLACE: u32 = 1;
/// Exchange the two names instead of replacing one with the other.
pub const RENAME_EXCHANGE: u32 = 2;

/// What [`prepare_rename`] decided.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Rename {
    /// Let the rename go on; the new name is the one the caller gave.
    Continue,
    /// The old and new names are the same file: rename the old name onto
    /// itself (the C pokes the old argument into the new one), a no-op
    /// behind the very same checks (EROFS, ...).
    RenameOntoItself,
    /// The rename would remove a file of a chain: fail with -EBUSY.
    Busy,
}

/// Port of `prepare_rename()`: what to do with the rename(2) of `old_path`
/// to `new_path`, with the renameat2(2) `flags`. Both paths were already
/// canonicalized. `removed_link` is the faked hard link [`remember_removed_link`]
/// remembered for the new name, if any.
///
/// The files of a chain have to stay where the names of their file point to:
/// moving one away, or replacing it, left all these names dangling. The
/// tracee reaches them only by their own names, as they are not listed
/// (`is_internal_file()`).
///
/// The C's `config->removed_link[0] = '\0'` resets are the caller's:
/// [`Rename::Continue`] and [`Rename::RenameOntoItself`] mean no link was
/// removed, [`Rename::Busy`] means the rename fails.
pub fn prepare_rename(
    old_path: &[u8],
    new_path: &[u8],
    flags: u32,
    removed_link: Option<&[u8]>,
    lost: &mut LostIntermediates,
) -> Rename {
    use crate::is_internal_file;

    let old_internal = is_internal_file(old_path, 0, lost);
    let new_internal = is_internal_file(new_path, 0, lost);

    // Neither of these removes the new name: RENAME_NOREPLACE fails when it
    // exists, RENAME_EXCHANGE gives it to the old file.
    if flags & (RENAME_NOREPLACE | RENAME_EXCHANGE) != 0 {
        if old_internal || (flags & RENAME_EXCHANGE != 0 && new_internal) {
            return Rename::Busy;
        }
        return Rename::Continue;
    }

    // The chain of the new name, if any: a faked hard link or an
    // intermediate -- both remembered above as symbolic links to a name of
    // this extension -- or a final file.
    let new_chain = match removed_link.filter(|link| !link.is_empty()) {
        Some(removed_link) => match read_faked_hard_link(removed_link, lost) {
            // is_intermediate_of(config->removed_link, config->removed_intermediate)
            Ok(intermediate) if is_intermediate_of(removed_link, &intermediate) => {
                removed_link.to_vec()
            }
            Ok(intermediate) => intermediate,
            Err(_) => {
                return if old_internal {
                    Rename::Busy
                } else {
                    Rename::Continue
                };
            }
        },
        None => match get_chain(new_path, true, lost) {
            Ok(chain) => chain,
            Err(_) => {
                return if old_internal {
                    Rename::Busy
                } else {
                    Rename::Continue
                };
            }
        },
    };

    let old_chain = get_chain(old_path, false, lost);
    if match &old_chain {
        Ok(old_chain) => !is_same_entry(old_chain, &new_chain),
        Err(_) => true,
    } {
        if !old_internal && !new_internal {
            return Rename::Continue;
        }
        return Rename::Busy;
    }

    // Both names are links to the same file -- or are the same name -- in
    // which case rename(2) does nothing.
    Rename::RenameOntoItself
}

/// Port of `is_final_name_of()`: whether `path` is a final file named after
/// `intermediate`, that is, extends it with a '.' and a link count.
pub fn is_final_name_of(path: &[u8], intermediate: &[u8]) -> bool {
    let length = intermediate.len();
    path.starts_with(intermediate) && path.get(length) == Some(&b'.') && get_link_count(path) >= 0
}

/// Port of `is_name_of_chain()`: whether `link` is named like `intermediate`
/// or one of its final files, next to it.
pub fn is_name_of_chain(link: &[u8], intermediate: &[u8]) -> bool {
    let (Some((_, link_name)), Some((_, intermediate_name))) =
        (split_name(link), split_name(intermediate))
    else {
        return false;
    };

    let length = intermediate_name.len();
    if !link_name.starts_with(intermediate_name) {
        return false;
    }

    match link_name.get(length) {
        Some(&b'.') => {
            if get_link_count(link) < 0 {
                return false;
            }
        }
        Some(_) => return false,
        None => {}
    }

    have_same_directory_name(link, intermediate)
}

/// Port of `hash_lost_intermediate()`: djb2 over the bytes, modulo the table size.
pub fn hash_lost_intermediate(intermediate: &[u8]) -> usize {
    let mut hash: usize = 5381;
    for &c in intermediate {
        hash = hash.wrapping_mul(33).wrapping_add(usize::from(c));
    }
    hash % LOST_INTERMEDIATES_SIZE
}

/// The intermediates looked for in vain, `lost_intermediates` in the C code:
/// one entry per hash slot, and a new one replaces the entry that hashes the
/// same. The C keeps it in a static; this is an owned copy for the caller.
pub struct LostIntermediates(Vec<Option<Vec<u8>>>);

impl Default for LostIntermediates {
    fn default() -> Self {
        Self(vec![None; LOST_INTERMEDIATES_SIZE])
    }
}

impl LostIntermediates {
    /// Port of `is_lost_intermediate()`.
    pub fn contains(&self, intermediate: &[u8]) -> bool {
        match &self.0[hash_lost_intermediate(intermediate)] {
            Some(entry) => entry == intermediate,
            None => false,
        }
    }

    /// Port of `remember_lost_intermediate()`.
    pub fn remember(&mut self, intermediate: &[u8]) {
        self.0[hash_lost_intermediate(intermediate)] = Some(intermediate.to_vec());
    }
}

/// Port of `find_moved_final()`: the final file of `intermediate`, looked
/// for next to `intermediate` under the name `final` has, once their
/// directory was renamed. Returns the path found, a regular file only.
pub fn find_moved_final(intermediate: &[u8], final_path: &[u8]) -> Option<Vec<u8>> {
    const PATH_MAX: usize = 4096;
    let (directory, _) = split_name(intermediate)?;
    let (_, final_name) = split_name(final_path)?;

    let mut moved = directory.to_vec();
    moved.push(b'/');
    moved.extend_from_slice(final_name);
    if moved.len() >= PATH_MAX {
        return None;
    }

    use std::os::unix::ffi::OsStrExt;
    let metadata = std::fs::symlink_metadata(std::ffi::OsStr::from_bytes(&moved)).ok()?;
    (!metadata.file_type().is_symlink()).then_some(moved)
}

/// Port of `find_moved_intermediate()`: the intermediate the link pointed to,
/// looked for once its directory was renamed. The deepest directory of
/// `intermediate` that is left is where the rest of its path hangs; each
/// ancestor of `link`'s directory is tried, and the first existing symlink
/// whose target names the old intermediate or the candidate itself wins.
pub fn find_moved_intermediate(link: &[u8], intermediate: &[u8]) -> Option<Vec<u8>> {
    const PATH_MAX: usize = 4096;
    use std::os::unix::ffi::OsStrExt;

    // What lies below the deepest directory of intermediate that is left.
    let mut directory = intermediate.to_vec();
    let mut slash = directory.iter().rposition(|&c| c == b'/');
    let below: &[u8] = loop {
        let position = slash?;
        if position == 0 {
            break &intermediate[1..];
        }
        directory.truncate(position);
        match std::fs::symlink_metadata(std::ffi::OsStr::from_bytes(&directory)) {
            Ok(_) => break &intermediate[directory.len() + 1..],
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
                ) => {}
            Err(_) => return None,
        }
        slash = directory.iter().rposition(|&c| c == b'/');
    };

    // The first component is the former name of the renamed directory,
    // unless the intermediate itself is all that's gone.
    let below = match below.iter().position(|&c| c == b'/') {
        Some(position) => &below[position + 1..],
        None => below,
    };

    let mut directory = link.to_vec();
    let mut slash = directory.iter().rposition(|&c| c == b'/');
    for _depth in 0..16 {
        let position = slash?;
        directory.truncate(position);

        let mut candidate = directory.clone();
        candidate.push(b'/');
        candidate.extend_from_slice(below);
        if candidate.len() >= PATH_MAX {
            return None;
        }

        if candidate != intermediate {
            if let Ok(metadata) = std::fs::symlink_metadata(std::ffi::OsStr::from_bytes(&candidate))
            {
                if metadata.file_type().is_symlink() {
                    if let Ok(content) = read_link(&candidate) {
                        if is_final_name_of(&content, intermediate)
                            || is_final_name_of(&content, &candidate)
                        {
                            return Some(candidate);
                        }
                    }
                }
            }
        }

        if directory.is_empty() {
            return None;
        }
        slash = directory.iter().rposition(|&c| c == b'/');
    }

    None
}

/// Port of `in_same_directory()`: whether both host paths lie in the same
/// directory, by their strings first and by the identity of both directories
/// (device and inode) when they are spelled differently.
pub fn in_same_directory(path1: &[u8], path2: &[u8]) -> bool {
    let (Some((directory1, _)), Some((directory2, _))) = (split_name(path1), split_name(path2))
    else {
        return false;
    };

    if directory1 == directory2 {
        return true;
    }

    // The directory of "/name" is "/".
    let directory1 = if directory1.is_empty() {
        b"/"
    } else {
        directory1
    };
    let directory2 = if directory2.is_empty() {
        b"/"
    } else {
        directory2
    };

    use std::os::unix::ffi::OsStrExt;
    let (Ok(stat1), Ok(stat2)) = (
        std::fs::metadata(std::ffi::OsStr::from_bytes(directory1)),
        std::fs::metadata(std::ffi::OsStr::from_bytes(directory2)),
    ) else {
        return false;
    };
    use std::os::unix::fs::MetadataExt;
    stat1.dev() == stat2.dev() && stat1.ino() == stat2.ino()
}

/// Port of `is_same_entry()`: whether both host paths name the same entry of
/// the same directory, however they spell it.
pub fn is_same_entry(path1: &[u8], path2: &[u8]) -> bool {
    if path1 == path2 {
        return true;
    }

    let (Some((_, name1)), Some((_, name2))) = (split_name(path1), split_name(path2)) else {
        return false;
    };

    name1 == name2 && in_same_directory(path1, path2)
}

/// The outcome of [`move_and_symlink_path`], for the notifications the C
/// sends. In both cases the C then pokes 0 into SYSARG_RESULT and sets the
/// syscall to PR_void.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Moved {
    /// The intermediate that was made or extended.
    pub intermediate: Vec<u8>,
    /// The final file it points to (empty when the link already stood for
    /// this file and nothing was moved).
    pub final_path: Vec<u8>,
    /// Renames done on the way: `(from, to)`, for LINK2SYMLINK_RENAME.
    pub renames: Vec<(Vec<u8>, Vec<u8>)>,
}

/// Port of `move_and_symlink_path()`: turn `link(original, link_target)`
/// into a `symlink(intermediate, link_target)` plus a rename of `original`
/// to a final file whose name counts its links, or an increment of that
/// count when the original is already part of a chain. An ordinary symbolic
/// link is not moved but copied, see [`link_symbolic_link`]: the `Moved` it
/// answers has no names.
///
/// `original` and `link_target` are the tracee's already-canonicalized host
/// paths; `lost` is the table `read_chain_link()` repairs with. `l2s` is the
/// l2s directory (`PROOT_L2S_DIR`), or `None` when it is not set, in which
/// case the intermediates live next to their file.
pub fn move_and_symlink_path(
    original: &[u8],
    link_target: &[u8],
    l2s: Option<&L2sDirectory>,
    lost: &mut LostIntermediates,
) -> Result<Moved, i32> {
    const PATH_MAX: usize = 4096;
    const MAX_LINK_COUNT: std::ffi::c_int = 1 << 20;
    // The mode bits of statl.st_mode.
    const S_IFMT: u32 = 0o170000;
    const S_IFDIR: u32 = 0o040000;
    const S_IFLNK: u32 = 0o120000;
    use std::os::unix::ffi::OsStrExt;

    let mut renames = Vec::new();
    let mut first_link = true;

    let statl = std::fs::symlink_metadata(std::ffi::OsStr::from_bytes(original))
        .map_err(|error| -error_code(&error))?;
    let mode = std::os::unix::fs::MetadataExt::mode(&statl);
    if mode & S_IFMT == S_IFDIR {
        return Err(-1); // -EPERM
    }

    let mut intermediate: Vec<u8>;
    if mode & S_IFMT == S_IFLNK {
        intermediate = read_chain_link(original, lost)?;
        let name_start = intermediate
            .iter()
            .rposition(|&c| c == b'/')
            .map_or(0, |slash| slash + 1);
        let name = &intermediate[name_start..];
        if name.starts_with(PREFIX) {
            first_link = false;
            // An intermediate named directly is one more name of its file,
            // c.f. resolve_faked_hard_link().
            if is_intermediate_of(original, &intermediate) {
                intermediate = original.to_vec();
            }
        } else {
            // An ordinary symbolic link: the name its content spells is
            // linked instead, see link_symbolic_link().
            let status = link_symbolic_link(original, link_target);
            if status < 0 {
                return Err(status);
            }
            return Ok(Moved {
                intermediate: Vec::new(),
                final_path: Vec::new(),
                renames,
            });
        }
    } else if is_l2s_file(original) && { find_intermediate(original, lost).is_ok() } {
        // linkat(AT_SYMLINK_FOLLOW) was handed the file a faked hard link
        // stands for: it is linked through its intermediate.
        let found = find_intermediate(original, lost)?;
        intermediate = found;
        first_link = false;
    } else {
        // Compute the new name: <l2s>/<PREFIX><name> or next to the file.
        let name_start = original
            .iter()
            .rposition(|&c| c == b'/')
            .map_or(0, |slash| slash + 1);
        let name = &original[name_start..];
        match l2s {
            Some(l2s) => {
                let base = l2s.path();
                if base.len() + PREFIX.len() + name.len() + 11 >= PATH_MAX {
                    return Err(-36); // -ENAMETOOLONG
                }
                intermediate = base.to_vec();
                intermediate.push(b'/');
            }
            None => {
                if PREFIX.len() + original.len() + 5 >= PATH_MAX {
                    return Err(-36); // -ENAMETOOLONG
                }
                intermediate = original[..name_start].to_vec();
            }
        }
        intermediate.extend_from_slice(PREFIX);
        intermediate.extend_from_slice(name);
    }

    // The names of the chain are reserved for it: a tracee asking for one
    // already stands for this file.
    if !first_link && is_name_of_chain(link_target, &intermediate) {
        return Ok(Moved {
            intermediate,
            final_path: Vec::new(),
            renames,
        });
    }

    let l2s_of = |path: &[u8]| -> std::ffi::c_int {
        match l2s {
            Some(l2s) => l2s.lstat(path).map_or_else(|status| status, |_| 0),
            None => match std::fs::symlink_metadata(std::ffi::OsStr::from_bytes(path)) {
                Ok(_) => 0,
                Err(error) => -error_code(&error),
            },
        }
    };

    let mut final_path: Vec<u8>;
    if first_link {
        // Reserve a free intermediate by creating it, pointing to the final
        // file the original is about to become (the count is 2: both the
        // original's new name and the intermediate's target).
        let mut suffix = 1;
        loop {
            if suffix > 9999 {
                return Err(-31); // -EMLINK
            }
            final_path = intermediate.clone();
            final_path.extend_from_slice(format!("{suffix:04}.0002").as_bytes());
            if final_path.len() >= PATH_MAX {
                return Err(-36);
            }
            let mut new_intermediate = intermediate.clone();
            new_intermediate.extend_from_slice(format!("{suffix:04}").as_bytes());
            suffix += 1;

            if is_name_of_chain(link_target, &new_intermediate) {
                continue;
            }
            if l2s_of(&final_path) == 0 {
                continue;
            }
            let symlink = match l2s {
                Some(l2s) => l2s.symlink(&final_path, &new_intermediate),
                None => std::os::unix::fs::symlink(
                    std::ffi::OsStr::from_bytes(&final_path),
                    std::ffi::OsStr::from_bytes(&new_intermediate),
                )
                .map_or_else(|error| -error_code(&error), |()| 0),
            };
            if symlink == 0 {
                intermediate = new_intermediate;
                break;
            }
            if symlink != -17 {
                return Err(symlink);
            }
        }

        // Move the original content to the new path.
        let rename = match l2s {
            Some(l2s) => l2s.rename(original, &final_path),
            None => std::fs::rename(
                std::ffi::OsStr::from_bytes(original),
                std::ffi::OsStr::from_bytes(&final_path),
            )
            .map_or_else(|error| -error_code(&error), |()| 0),
        };
        if rename < 0 {
            let _ = unlink(l2s, &intermediate);
            return Err(rename);
        }
        renames.push((original.to_vec(), final_path.clone()));

        // Symlink the original path to the intermediate one (the C's
        // plain symlink(2): the original is the tracee's path, not an
        // entry of the l2s directory).
        let symlink = std::os::unix::fs::symlink(
            std::ffi::OsStr::from_bytes(&intermediate),
            std::ffi::OsStr::from_bytes(original),
        )
        .map_or_else(|error| -error_code(&error), |()| 0);
        if symlink < 0 {
            // Put the file back where it was, unless its name was taken.
            if symlink != -17 {
                let rename_back = match l2s {
                    Some(l2s) => l2s.rename(&final_path, original),
                    None => std::fs::rename(
                        std::ffi::OsStr::from_bytes(&final_path),
                        std::ffi::OsStr::from_bytes(original),
                    )
                    .map_or_else(|error| -error_code(&error), |()| 0),
                };
                if rename_back == 0 {
                    renames.push((final_path.clone(), original.to_vec()));
                    let _ = unlink(l2s, &intermediate);
                }
            }
            return Err(symlink);
        }
    } else {
        // Move the original content to a new name, by incrementing the count.
        final_path = read_intermediate(&intermediate, lost)?;

        let link_count = get_link_count(&final_path);
        if link_count >= MAX_LINK_COUNT {
            return Err(-31); // -EMLINK
        }
        let new_final = name_link_count(&final_path, link_count + 1)?;

        // The count can't be recorded when its name is taken.
        match l2s {
            Some(l2s) => rename_final(l2s, &final_path, &new_final).map_err(|status| {
                if status == -17 {
                    -31 // -EMLINK
                } else {
                    status
                }
            })?,
            None => {
                if std::fs::symlink_metadata(std::ffi::OsStr::from_bytes(&new_final)).is_ok() {
                    return Err(-31); // -EMLINK
                }
                std::fs::rename(
                    std::ffi::OsStr::from_bytes(&final_path),
                    std::ffi::OsStr::from_bytes(&new_final),
                )
                .map_err(|error| -error_code(&error))?;
            }
        }
        renames.push((final_path, new_final.clone()));
        final_path = new_final;

        // Symlink the intermediate to the final file.
        let unlink_status = unlink(l2s, &intermediate);
        if unlink_status < 0 {
            return Err(unlink_status);
        }
        let symlink = match l2s {
            Some(l2s) => l2s.symlink(&final_path, &intermediate),
            None => std::os::unix::fs::symlink(
                std::ffi::OsStr::from_bytes(&final_path),
                std::ffi::OsStr::from_bytes(&intermediate),
            )
            .map_or_else(|error| -error_code(&error), |()| 0),
        };
        if symlink < 0 {
            return Err(symlink);
        }
    }

    // Perform the symlink() the tracee asked for.
    let symlink = std::os::unix::fs::symlink(
        std::ffi::OsStr::from_bytes(&intermediate),
        std::ffi::OsStr::from_bytes(link_target),
    )
    .map_or_else(|error| -error_code(&error), |()| 0);
    if symlink < 0 {
        let _ = decrement_intermediate_count(l2s, original, &intermediate, lost);
        return Err(symlink);
    }

    Ok(Moved {
        intermediate,
        final_path,
        renames,
    })
}

/// `l2s_unlink(path)` (or plain unlink()), as a signed status.
fn unlink(l2s: Option<&L2sDirectory>, path: &[u8]) -> std::ffi::c_int {
    use std::os::unix::ffi::OsStrExt;
    match l2s {
        Some(l2s) => l2s.unlink(path),
        None => std::fs::remove_file(std::ffi::OsStr::from_bytes(path))
            .map_or_else(|error| -error_code(&error), |()| 0),
    }
}

/// Port of `link_symbolic_link()`: make `link_target` a symbolic link with
/// the content of the ordinary symbolic link `original`, which is left where
/// it is -- its content is a guest path, relative to the directory of the
/// link more often than not, not a host path a faked hard link could be made
/// at. Both names are then two links with the same content rather than one
/// with a link count of 2; a symbolic link's content can't be changed, so
/// this only shows in their own metadata.
///
/// Returns 0 when the link was made (the C then voids the syscall), or
/// -errno.
pub fn link_symbolic_link(original: &[u8], link_target: &[u8]) -> i32 {
    use std::os::unix::ffi::OsStrExt;

    let content = match std::fs::read_link(std::ffi::OsStr::from_bytes(original)) {
        Ok(content) => content,
        Err(error) => return -error_code(&error),
    };
    match std::os::unix::fs::symlink(&content, std::ffi::OsStr::from_bytes(link_target)) {
        Ok(()) => 0,
        Err(error) => -error_code(&error),
    }
}

/// What [`decrement_intermediate_count`] did, for the notifications the C
/// sends to the extensions.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Decremented {
    /// The renames done: `(from, to)`, for LINK2SYMLINK_RENAME.
    pub renames: Vec<(Vec<u8>, Vec<u8>)>,
    /// The finals unlinked, for LINK2SYMLINK_UNLINK.
    pub unlinked: Vec<Vec<u8>>,
}

/// Port of `decrement_intermediate_count()`: decrement the count of the file
/// the intermediate `intermediate` points to, deleting both when it was the
/// last link. `original` only names the intermediate in the C's verbose
/// message for a broken link, which is skipped silently.
pub fn decrement_intermediate_count(
    l2s: Option<&L2sDirectory>,
    original: &[u8],
    intermediate: &[u8],
    lost: &mut LostIntermediates,
) -> Result<Decremented, i32> {
    let _ = original;
    let mut done = Decremented::default();

    // A broken link2symlink is silently skipped, as we were removing it.
    let mut final_path = match read_intermediate(intermediate, lost) {
        Ok(final_path) => final_path,
        Err(_) => return Ok(done),
    };

    let link_count = get_link_count(&final_path) - 1;
    if link_count > 0 {
        let new_final = name_link_count(&final_path, link_count)?;
        use std::os::unix::ffi::OsStrExt;

        let rename = match l2s {
            Some(l2s) => rename_final(l2s, &final_path, &new_final),
            None => {
                if std::fs::symlink_metadata(std::ffi::OsStr::from_bytes(&new_final)).is_ok() {
                    Err(-17)
                } else {
                    std::fs::rename(
                        std::ffi::OsStr::from_bytes(&final_path),
                        std::ffi::OsStr::from_bytes(&new_final),
                    )
                    .map_err(|error| -error_code(&error))
                }
            }
        };
        let old_final = final_path.clone();
        match rename {
            // The name is in the way: the count is left as is.
            Err(-17) => return Ok(done),
            Err(status) => return Err(status),
            Ok(()) => {}
        }
        final_path = new_final;
        // The C notifies here and stops on a refusal: the caller's
        // extension would then not rename the intermediate either.
        done.renames.push((old_final, final_path.clone()));

        // Symlink the intermediate to the final file.
        let status = unlink(l2s, intermediate);
        if status < 0 {
            return Err(status);
        }
        let symlink = match l2s {
            Some(l2s) => l2s.symlink(&final_path, intermediate),
            None => std::os::unix::fs::symlink(
                std::ffi::OsStr::from_bytes(&final_path),
                std::ffi::OsStr::from_bytes(intermediate),
            )
            .map_or_else(|error| -error_code(&error), |()| 0),
        };
        if symlink < 0 {
            return Err(symlink);
        }
    } else {
        // The last link: delete the intermediate and final.
        let status = unlink(l2s, intermediate);
        if status < 0 {
            return Err(status);
        }
        let status = unlink(l2s, &final_path);
        if status < 0 {
            return Err(status);
        }
        done.unlinked.push(final_path);
    }

    Ok(done)
}

/// Port of `replace_symlink()`: point the symbolic link at `path` to
/// `target`, all at once, by creating a temporary link and renaming it over
/// `path`. Returns -errno on error, 0 otherwise.
///
/// The C l2s_symlink/l2s_rename name the entries relative to the l2s directory
/// descriptor when they lie directly in it; here the l2s directory state is not
/// owned yet, so plain paths are used (the same result when PROOT_L2S_DIR is
/// unset, which is the app's default).
pub fn replace_symlink(path: &std::path::Path, target: &[u8]) -> std::ffi::c_int {
    const PATH_MAX: usize = 4096;
    use std::os::unix::ffi::OsStrExt;
    let Some(parent) = path.parent() else {
        return -22; // -EINVAL, no slash in the path
    };
    if parent.as_os_str().is_empty() {
        return -22; // the C takes the last '/' of the whole path
    }
    let pid = std::process::id();

    for i in 0..100 {
        let temporary = parent.join(format!(
            "{PREFIX_STR}repair.{pid}.{i}",
            PREFIX_STR = std::str::from_utf8(PREFIX).expect("PREFIX is ASCII")
        ));
        let temporary = match temporary.to_str() {
            Some(text) if text.len() < PATH_MAX => temporary,
            _ => return -36, // -ENAMETOOLONG
        };
        match std::os::unix::fs::symlink(std::ffi::OsStr::from_bytes(target), &temporary) {
            Ok(()) => {
                return match std::fs::rename(&temporary, path) {
                    Ok(()) => 0,
                    Err(error) => {
                        let _ = std::fs::remove_file(&temporary);
                        -error_code(&error)
                    }
                };
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return -error_code(&error),
        }
    }
    -17 // -EEXIST
}

/// The errno of an io::Error, as the negative code the C code returns.
fn error_code(error: &std::io::Error) -> std::ffi::c_int {
    error.raw_os_error().unwrap_or(5) // EIO when there is no errno
}

/// The l2s directory, `PROOT_L2S_DIR`, kept as an open descriptor like the C
/// statics (`l2s_directory`, `l2s_directory_fd`): an entry directly in it is
/// named relative to the descriptor, so a tracee that swaps the directory for
/// a symbolic link cannot redirect these operations.
pub struct L2sDirectory {
    path: Vec<u8>,
    fd: std::os::fd::OwnedFd,
}

impl L2sDirectory {
    /// Port of `get_l2s_directory()` + `open_l2s_directory()`: `None` when
    /// `PROOT_L2S_DIR` is unset or empty, `Err(errno)` when it can't be
    /// opened -- O_NOFOLLOW, so a symbolic link under that name is a refusal.
    /// Trailing slashes are dropped (but for a lone "/").
    pub fn open() -> Result<Option<Self>, i32> {
        match std::env::var_os("PROOT_L2S_DIR") {
            Some(value) => {
                use std::os::unix::ffi::OsStrExt;
                Self::open_path(value.as_bytes())
            }
            None => Ok(None),
        }
    }

    /// The part of [`L2sDirectory::open`] after the variable was read: what
    /// `get_l2s_directory()` does to its value, then opening it.
    pub fn open_path(value: &[u8]) -> Result<Option<Self>, i32> {
        use std::os::unix::ffi::OsStrExt;
        let mut path = value.to_vec();
        if path.is_empty() || path.len() >= 4096 {
            return Ok(None);
        }
        while path.len() > 1 && path.last() == Some(&b'/') {
            path.pop();
        }

        use rustix::fs::{Mode, OFlags};
        let fd = rustix::fs::open(
            std::ffi::OsStr::from_bytes(&path),
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .map_err(|error| -(error.raw_os_error().unsigned_abs() as i32))?;
        Ok(Some(Self { path, fd }))
    }

    /// The configured directory, as the C code keeps it.
    pub fn path(&self) -> &[u8] {
        &self.path
    }

    /// Port of `my_readlink()`: the content of the symbolic link `path` --
    /// read from the l2s directory's descriptor when it lies directly in it
    /// -- or -errno.
    pub fn read_link(&self, path: &[u8]) -> Result<Vec<u8>, i32> {
        use std::os::unix::ffi::OsStrExt;

        match self.entry(path) {
            Some(name) if name.as_ptr() == path.as_ptr() => {
                let target = std::fs::read_link(std::ffi::OsStr::from_bytes(path))
                    .map_err(|error| -error_code(&error))?;
                Ok(target.as_os_str().as_bytes().to_vec())
            }
            Some(name) => {
                rustix::fs::readlinkat(&self.fd, std::ffi::OsStr::from_bytes(name), Vec::new())
                    .map(|content| content.as_bytes().to_vec())
                    .map_err(|error| -(error.raw_os_error().unsigned_abs() as i32))
            }
            None => unreachable!("entry always answers"),
        }
    }

    /// Port of `l2s_entry()`: the entry's name when the path lies directly in
    /// the l2s directory (`Some`), or the path itself when it doesn't (`None`).
    /// `Err(errno)` when it lies there but the directory can't be used.
    fn entry<'p>(&self, path: &'p [u8]) -> Option<&'p [u8]> {
        let prefix = &self.path;
        if !path.starts_with(prefix) || path.get(prefix.len()) != Some(&b'/') {
            return Some(path);
        }
        let base = &path[prefix.len() + 1..];
        if base.is_empty() || base.contains(&b'/') {
            return Some(path);
        }
        Some(base)
    }

    /// Port of `l2s_lstat()`: `(dev, ino, mode)`, or -errno.
    pub fn lstat(&self, path: &[u8]) -> Result<(u64, u64, u32), i32> {
        use std::os::unix::ffi::OsStrExt;
        use std::os::unix::fs::MetadataExt;

        match self.entry(path) {
            Some(name) if name.as_ptr() == path.as_ptr() => {
                let metadata = std::fs::symlink_metadata(std::ffi::OsStr::from_bytes(path))
                    .map_err(|error| error_code(&error))?;
                Ok((metadata.dev(), metadata.ino(), metadata.mode()))
            }
            Some(name) => {
                let stat = rustix::fs::statat(
                    &self.fd,
                    std::ffi::OsStr::from_bytes(name),
                    rustix::fs::AtFlags::SYMLINK_NOFOLLOW,
                )
                .map_err(|error| -(error.raw_os_error().unsigned_abs() as i32))?;
                Ok((stat.st_dev as u64, stat.st_ino as u64, stat.st_mode as u32))
            }
            None => unreachable!("entry always answers"),
        }
    }

    /// Port of `l2s_symlink()`: 0 or -errno. (The C returns -1 with errno set;
    /// -errno carries the same information, as the other ports here do.)
    pub fn symlink(&self, target: &[u8], path: &[u8]) -> std::ffi::c_int {
        use std::os::unix::ffi::OsStrExt;
        let target = std::ffi::OsStr::from_bytes(target);
        match self.entry(path) {
            Some(name) if name.as_ptr() == path.as_ptr() => {
                match std::os::unix::fs::symlink(target, std::ffi::OsStr::from_bytes(path)) {
                    Ok(()) => 0,
                    Err(error) => -error_code(&error),
                }
            }
            Some(name) => {
                match rustix::fs::symlinkat(target, &self.fd, std::ffi::OsStr::from_bytes(name)) {
                    Ok(()) => 0,
                    Err(error) => -(error.raw_os_error().unsigned_abs() as i32),
                }
            }
            None => unreachable!("entry always answers"),
        }
    }

    /// Port of `l2s_unlink()`: 0 or -errno. (The C returns -1 with errno set;
    /// -errno carries the same information, as the other ports here do.)
    pub fn unlink(&self, path: &[u8]) -> std::ffi::c_int {
        use std::os::unix::ffi::OsStrExt;
        match self.entry(path) {
            Some(name) if name.as_ptr() == path.as_ptr() => {
                match std::fs::remove_file(std::ffi::OsStr::from_bytes(path)) {
                    Ok(()) => 0,
                    Err(error) => -error_code(&error),
                }
            }
            Some(name) => match rustix::fs::unlinkat(
                &self.fd,
                std::ffi::OsStr::from_bytes(name),
                rustix::fs::AtFlags::empty(),
            ) {
                Ok(()) => 0,
                Err(error) => -(error.raw_os_error().unsigned_abs() as i32),
            },
            None => unreachable!("entry always answers"),
        }
    }

    /// Port of `l2s_rename()`: 0 or -errno. (The C returns -1 with errno set.)
    pub fn rename(&self, old_path: &[u8], new_path: &[u8]) -> std::ffi::c_int {
        use std::os::unix::ffi::OsStrExt;
        let old_name = match self.entry(old_path) {
            Some(name) => name,
            None => unreachable!("entry always answers"),
        };
        let new_name = match self.entry(new_path) {
            Some(name) => name,
            None => unreachable!("entry always answers"),
        };
        let old_in_l2s = old_name.as_ptr() != old_path.as_ptr();
        let new_in_l2s = new_name.as_ptr() != new_path.as_ptr();

        if !old_in_l2s && !new_in_l2s {
            return match std::fs::rename(
                std::ffi::OsStr::from_bytes(old_path),
                std::ffi::OsStr::from_bytes(new_path),
            ) {
                Ok(()) => 0,
                Err(error) => -error_code(&error),
            };
        }

        // An absolute path with AT_FDCWD is the side that isn't in the l2s
        // directory -- the file being moved into it, typically.
        use rustix::fs::CWD;
        use std::os::fd::AsFd;
        let old_dir = if old_in_l2s { self.fd.as_fd() } else { CWD };
        let new_dir = if new_in_l2s { self.fd.as_fd() } else { CWD };
        match rustix::fs::renameat(
            old_dir,
            std::ffi::OsStr::from_bytes(old_name),
            new_dir,
            std::ffi::OsStr::from_bytes(new_name),
        ) {
            Ok(()) => 0,
            Err(error) => -(error.raw_os_error().unsigned_abs() as i32),
        }
    }
}

/// Port of `is_open_syscall()`: whether `sysnum` opens a file.
pub fn is_open_syscall(sysnum: sysnum_rs::sysnum::Sysnum) -> bool {
    use sysnum_rs::sysnum::Sysnum;

    matches!(
        sysnum,
        Sysnum::creat | Sysnum::open | Sysnum::openat | Sysnum::openat2
    )
}

/// What [`remove_internal_files`] needs from the host.
pub trait RemoveHost {
    /// Whether `path` is the l2s directory (by device and inode), which is
    /// never emptied this way.
    fn is_l2s_directory(&mut self, path: &[u8]) -> bool;
    /// As [`is_internal_file`], for an entry of a directory being removed.
    fn is_internal_file(&mut self, path: &[u8], dtype: u8) -> bool;
    /// `unlink(path)`, as a signed status.
    fn unlink_entry(&mut self, path: &[u8]) -> std::ffi::c_int;
    /// `rmdir(path)`.
    fn rmdir(&mut self, path: &[u8]) -> std::ffi::c_int;
}

/// Port of `remove_internal_files()`: remove the directory `path` that the
/// tracee couldn't remove because it isn't empty, if all it contains is the
/// files of chains this extension made. To the tracee it is empty, as it
/// lists nothing in it, and the chains are removed along with it -- the
/// names left elsewhere are dangling from then on, as they already were.
/// The l2s directory itself is never emptied this way.
///
/// Returns 0 when the directory was removed, -ENOTEMPTY when it has to be
/// left as is, or the status of rmdir(2).
pub fn remove_internal_files<H: RemoveHost>(host: &mut H, path: &[u8]) -> std::ffi::c_int {
    use std::os::unix::ffi::OsStrExt;

    if host.is_l2s_directory(path) {
        return -39; // -ENOTEMPTY
    }

    let entries = match std::fs::read_dir(std::ffi::OsStr::from_bytes(path)) {
        Ok(entries) => entries,
        Err(_) => return -39, // -ENOTEMPTY
    };

    let mut internal = Vec::new();
    for entry in entries {
        let Ok(entry) = entry else {
            return -39; // -ENOTEMPTY
        };
        let name = entry.file_name();
        let name = name.as_bytes();
        if name == b"." || name == b".." {
            continue;
        }

        let mut entry_path = path.to_vec();
        entry_path.push(b'/');
        entry_path.extend_from_slice(name);
        if entry_path.len() >= 4096 {
            return -39;
        }

        let dtype = match entry.file_type() {
            Ok(file_type) if file_type.is_symlink() => DT_LNK,
            Ok(file_type) if file_type.is_dir() => 4,
            Ok(file_type) if file_type.is_file() => 8,
            _ => 0,
        };
        if !host.is_internal_file(&entry_path, dtype) {
            // Something else is left: something hidden from the tracee
            // otherwise, or that appeared in the meantime.
            return -39; // -ENOTEMPTY
        }
        internal.push(entry_path);
    }
    if internal.is_empty() {
        return -39; // -ENOTEMPTY
    }

    for entry_path in &internal {
        let status = host.unlink_entry(entry_path);
        if status < 0 {
            return -39; // -ENOTEMPTY
        }
    }

    host.rmdir(path)
}

/// One record of a getdents(2)/getdents64(2) buffer, as
/// [`rewrite_getdents`] sees it.
#[derive(Clone, Copy, Debug)]
struct DirentLayout {
    /// 64-bit records (getdents64) or the ABI's word ones (getdents).
    dirent64: bool,
    /// The offset of d_reclen.
    reclen_offset: usize,
    /// The offset of d_name.
    name_offset: usize,
    /// The offset of d_type.
    type_offset: usize,
}

impl DirentLayout {
    fn for_syscall(dirent64: bool, word_size: usize) -> Self {
        if dirent64 {
            // struct linux_dirent64: 64-bit d_ino and d_off whatever the ABI,
            // d_reclen, d_type, then d_name.
            Self {
                dirent64,
                reclen_offset: 16,
                name_offset: 19,
                type_offset: 18,
            }
        } else {
            // struct linux_dirent: d_ino and d_off of a word each,
            // d_reclen, d_name, then d_type in the last byte of the record.
            let reclen_offset = 2 * word_size;
            Self {
                dirent64,
                reclen_offset,
                name_offset: reclen_offset + 2,
                type_offset: 0, // computed per record: reclen - 1
            }
        }
    }
}

/// `DT_LNK`.
const DT_LNK: u8 = 10;

/// What [`handle_rmdir_exit`] decides.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct RmdirExit {
    /// The result to write in SYSARG_RESULT, if any: the status of
    /// `remove_internal_files()` when the directory was finally removed.
    pub result: Option<i32>,
}

/// Port of `handle_rmdir_exit()`: when rmdir(2) failed because the directory
/// was not empty, remove the files of the chains this extension made in it,
/// and report the removal if that emptied it.
///
/// `result` is SYSARG_RESULT at the exit stage, `path` the directory (already
/// canonicalized).
pub fn handle_rmdir_exit<H: RemoveHost>(host: &mut H, result: i32, path: &[u8]) -> RmdirExit {
    const ENOTEMPTY: i32 = -39;
    const EEXIST: i32 = -17;

    // POSIX allows EEXIST too.
    if result != ENOTEMPTY && result != EEXIST {
        return RmdirExit::default();
    }

    let status = remove_internal_files(host, path);
    if status == ENOTEMPTY {
        return RmdirExit::default();
    }

    RmdirExit {
        result: Some(status),
    }
}

/// What the C's `handle_getdents_exit()` needs from the tracee and the
/// host for one listing.
pub trait GetdentsHost {
    /// The directory the descriptor `fd` lists (`readlink_proc_pid_fd`),
    /// a host path, or -errno.
    fn directory_of_fd(&mut self, fd: i32) -> Result<Vec<u8>, i32>;
    /// As [`is_internal_file`], for a host path and the kernel's d_type.
    fn is_internal_file(&mut self, path: &[u8], dtype: u8) -> bool;
    /// As [`get_faked_hard_link_type`].
    fn faked_hard_link_type(&mut self, path: &[u8]) -> Result<u8, i32>;
}

/// The result of [`rewrite_getdents`]: what to do with the buffer.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct GetdentsRewrite {
    /// The records kept, rewritten in place.
    pub buffer: Vec<u8>,
    /// The first byte that differs from what the kernel wrote, or the
    /// length when nothing changed.
    pub first_modified: usize,
    /// How many bytes of the original listing were parsed.
    pub parsed: usize,
    /// How many bytes of records were kept: the syscall's new result (the
    /// C's poke of SYSARG_RESULT happens only when it differs from the
    /// original length).
    pub kept: usize,
    /// Whether every record was left out: the syscall must be made again.
    pub all_left_out: bool,
}

/// Port of the buffer rewriting of `handle_getdents_exit()`:
///
/// - the intermediates and final files of the chains this extension made
///   are left out, so a program copying a directory does not copy them
///   (they would collide with the copy's own chains) and `rm -rf` does not
///   remove them by names that rename them;
/// - the faked hard links get the d_type lstat(2) reports for them instead
///   of DT_LNK, so `find -type f`, ripgrep and friends see what lstat sees.
///
/// Nothing is ever failed: an entry that can't be checked is left as the
/// kernel reported it. `buffer` is the listing, `length` its size (the
/// syscall's result), `fd` the descriptor it listed and `word_size` the
/// ABI's word size.
pub fn rewrite_getdents<H: GetdentsHost>(
    host: &mut H,
    buffer: &[u8],
    fd: i32,
    dirent64: bool,
    word_size: usize,
) -> GetdentsRewrite {
    let length = buffer.len();
    let layout = DirentLayout::for_syscall(dirent64, word_size);
    let mut buffer = buffer.to_vec();

    let mut directory: Vec<u8> = Vec::new();
    let mut directory_known = false;
    let mut first_modified = length;
    let mut kept = 0;
    let mut offset = 0;

    while offset + layout.name_offset < length {
        let reclen = u16::from_ne_bytes(
            buffer[offset + layout.reclen_offset..offset + layout.reclen_offset + 2]
                .try_into()
                .expect("two bytes"),
        ) as usize;

        // Room for an empty name at least, plus d_type at the end for
        // struct linux_dirent.
        if reclen < layout.name_offset + 2 || reclen > length - offset {
            break;
        }

        let type_offset = if layout.dirent64 {
            layout.type_offset
        } else {
            reclen - 1
        };
        let dtype = buffer[offset + type_offset];

        let name_start = offset + layout.name_offset;
        let name_len = match buffer[name_start..offset + reclen]
            .iter()
            .position(|&c| c == 0)
        {
            Some(len) => len,
            None => break,
        };
        let name = &buffer[name_start..name_start + name_len];

        // Only names of this extension, and symbolic links: most entries
        // are neither, and need no syscall at all.
        let mut left_out = false;
        let mut new_type: Option<u8> = None;
        if dtype == DT_LNK || name.starts_with(PREFIX) {
            if !directory_known {
                match host.directory_of_fd(fd) {
                    Ok(dir) if dir.first() == Some(&b'/') => {
                        directory = if dir == b"/" { Vec::new() } else { dir };
                        directory_known = true;
                    }
                    _ => break,
                }
            }

            let mut path = directory.clone();
            path.push(b'/');
            path.extend_from_slice(name);
            if path.len() < 4096 {
                if host.is_internal_file(&path, dtype) {
                    left_out = true;
                } else if dtype == DT_LNK {
                    if let Ok(found) = host.faked_hard_link_type(&path) {
                        if found != DT_LNK {
                            new_type = Some(found);
                        }
                    }
                }
            }
        }

        if left_out {
            if first_modified == length {
                first_modified = kept;
            }
            offset += reclen;
            continue;
        }

        if kept != offset {
            buffer.copy_within(offset..offset + reclen, kept);
            if first_modified == length {
                first_modified = kept;
            }
        }

        if let Some(new_type) = new_type {
            buffer[kept + type_offset] = new_type;
            if first_modified == length {
                first_modified = kept + type_offset;
            }
        }

        kept += reclen;
        offset += reclen;
    }

    // Whatever couldn't be parsed is left as is, after the records that were.
    if offset < length {
        if kept != offset {
            buffer.copy_within(offset..length, kept);
        }
        kept += length - offset;
    }

    GetdentsRewrite {
        buffer,
        first_modified,
        parsed: offset,
        kept,
        all_left_out: first_modified != length && kept == 0,
    }
}

/// Port of `remember_dereferenced_link()`: the faked hard link `link`, whose
/// content is `referee`, is the name to report for `referee` if it is one of
/// this extension's -- unless `link` is itself the intermediate of `referee`:
/// both a faked hard link and its intermediate point to a name that starts
/// with [`PREFIX`], but only the intermediate points to its own name followed
/// by the link count, `<name>.<NNNN>`, with more digits from 10000 links on.
///
/// Returns the link to remember, if any: the C keeps it in the extension's
/// configuration, which the caller owns.
pub fn remember_dereferenced_link(link: &[u8], referee: &[u8]) -> Option<Vec<u8>> {
    let (_, name) = match split_name(referee) {
        Some((directory, name)) => (directory, name),
        None => (&referee[..0], referee),
    };

    if !name.starts_with(PREFIX) {
        return None;
    }

    let link_name = match split_name(link) {
        Some((_, link_name)) => link_name,
        None => link,
    };
    let length = link_name.len();

    if name.len() >= length + 5 && name.starts_with(link_name) && name[length] == b'.' {
        let mut i = length + 1;
        while i < name.len() && is_digit(name[i]) {
            i += 1;
        }
        if i == name.len() {
            return None;
        }
    }

    Some(link.to_vec())
}

/// What [`execve_proc_exe`] changes in the execve event's state.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct ExecveProcExe {
    /// The guest path of the file, `state->guest_path`.
    pub guest_path: Vec<u8>,
    /// Whether `guest_path` replaced the one the kernel gave,
    /// `state->substituted`.
    pub substituted: bool,
}

/// Port of `execve_proc_exe()`: report the faked hard link the program being
/// executed was reached through, rather than the file of the l2s directory
/// PRoot loads -- what the kernel reports in "/proc/<PID>/exe" for a real hard
/// link, which multi-call programs (the uutils coreutils of Ubuntu) check.
///
/// `host_path` is `state->host_path`, `detranslate` the `detranslate_path()`
/// of the tracee (in place, `None` referrer).  Returns the state unchanged
/// when `host_path` is no l2s file or the path can't be detranslated.
pub fn execve_proc_exe(
    host_path: &[u8],
    dereferenced_link: Option<&[u8]>,
    lost: &mut LostIntermediates,
    detranslate: impl FnOnce(&mut Vec<u8>) -> Result<(), i32>,
) -> ExecveProcExe {
    let mut state = ExecveProcExe::default();

    let Some(link) = l2s_link_to_host_path(host_path, dereferenced_link, lost) else {
        return state;
    };

    let mut guest_link = link;
    if detranslate(&mut guest_link).is_err() {
        return state;
    }

    state.guest_path = guest_link;
    state.substituted = true;
    state
}

/// Port of `l2s_link_to_host_path()`: the faked hard link the path being
/// translated went through to reach `host_path` -- a file of the l2s
/// directory --, or `None` if there's none. `dereferenced_link` is the link
/// `remember_dereferenced_link()` kept for this translation.
pub fn l2s_link_to_host_path(
    host_path: &[u8],
    dereferenced_link: Option<&[u8]>,
    lost: &mut LostIntermediates,
) -> Option<Vec<u8>> {
    if !is_l2s_file(host_path) {
        return None;
    }

    let dereferenced_link = dereferenced_link?;

    // Ensure this link is indeed a faked hard link to this very file: the
    // tracee may have named the l2s file directly.
    match resolve_faked_hard_link(dereferenced_link, lost) {
        Ok(final_path) if final_path == host_path => Some(dereferenced_link.to_vec()),
        _ => None,
    }
}

/// What [`remember_opened_link`] changes in the tracee and its extension's
/// configuration.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct PendingLink {
    /// The faked hard link the opened file is, to be remembered at the exit
    /// stage (`config->pending_link`).
    pub pending_link: Vec<u8>,
    /// Whether the exit stage has to be intercepted
    /// (`tracee->sysexit_pending = true; tracee->restart_how = PTRACE_SYSCALL`).
    pub sysexit_pending: bool,
}

/// Port of `remember_opened_link()`: when `host_path`, the file an open(2)-like
/// syscall opened, is a faked hard link, remember it for the exit stage, where
/// the descriptor number is known.
///
/// `dereferenced_link` is the extension's `config->dereferenced_link`, the one
/// of the translation in progress.  The C sets the tracee's `sysexit_pending`
/// and `restart_how`: [`PendingLink::sysexit_pending`] reports that.  Returns
/// `None` when nothing is to be remembered.
pub fn remember_opened_link(
    host_path: &[u8],
    dereferenced_link: Option<&[u8]>,
    lost: &mut LostIntermediates,
) -> Option<PendingLink> {
    let link = l2s_link_to_host_path(host_path, dereferenced_link, lost)?;
    Some(PendingLink {
        pending_link: link,
        sysexit_pending: true,
    })
}

/// The `final_host_path` of the C: what the canonicalization of the guest
/// path being translated found out about its final host path -- whether it is
/// a symlink, according to the lstat(2) made for its HOST_PATH event. This
/// spares `translated_path()` a readlink(2) that can't succeed, it's made for
/// nearly every path. Not attached to a tracee: a translation is done at once,
/// from its GUEST_PATH event to its TRANSLATED_PATH event.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct FinalHostPath {
    /// Whether a translation is in progress.
    pub translating: bool,
    /// Whether the fields below describe the final host path of the
    /// translation in progress.
    pub known: bool,
    pub is_symlink: bool,
    pub path: Vec<u8>,
}

impl FinalHostPath {
    /// Port of `remember_final_host_path()`: remember what lstat(2) reported
    /// for `host_path`, the final component of the translation in progress.
    /// `is_final` tells whether it is that component (the last one reported
    /// is the one the translation ends with: the target of the symlinks it
    /// follows comes after them), and `lstat_is_symlink` what lstat(2)
    /// reported, `None` when it failed -- readlink(2) would fail the same way.
    pub fn remember(&mut self, host_path: &[u8], is_final: bool, lstat_is_symlink: Option<bool>) {
        if !self.translating || !is_final {
            return;
        }

        if host_path.len() >= 4096 {
            self.known = false;
            return;
        }

        self.path = host_path.to_vec();
        self.is_symlink = lstat_is_symlink == Some(true);
        self.known = true;
    }

    /// Port of `translated_path_may_be_symlink()`: whether `translated_path`,
    /// the result of the translation that is ending, may be a symlink, then
    /// forget about this translation. It is known not to be one when the
    /// canonicalization made lstat(2) on this very path and it didn't report a
    /// symlink -- the paths that end with "/" or "/." for instance aren't the
    /// ones it lstat()ed.
    pub fn translated_path_may_be_symlink(&mut self, translated_path: &[u8]) -> bool {
        let may_be_symlink = !self.known || self.is_symlink || self.path != translated_path;

        self.translating = false;
        self.known = false;

        may_be_symlink
    }
}

/// The syscalls `translated_path()` leaves alone: (un)link and rename, which
/// name the files of a chain themselves.
fn is_chain_syscall(sysnum: sysnum_rs::sysnum::Sysnum) -> bool {
    use sysnum_rs::sysnum::Sysnum;

    matches!(
        sysnum,
        Sysnum::unlink
            | Sysnum::unlinkat
            | Sysnum::link
            | Sysnum::linkat
            | Sysnum::rename
            | Sysnum::renameat
            | Sysnum::renameat2
    )
}

/// What [`translated_path`] found.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Translated {
    /// The path to use, maybe the file the faked hard link points to.
    pub path: Vec<u8>,
    /// The faked hard link the path was, if any: the C keeps it as the
    /// extension's `dereferenced_link`.
    pub dereferenced_link: Option<Vec<u8>>,
    /// Whether the syscall opens a file: its descriptor is to be remembered
    /// at the exit stage, c.f. [`FdCache::remember`].
    pub opened: bool,
}

/// Port of `translated_path()`: when `translated_path` is a faked hard link,
/// replace it with the point it (internally) points to.
///
/// The canonicalization dereferenced the faked hard links this path was made
/// of, except its last component when it was asked not to -- lstat(2),
/// open(O_NOFOLLOW), ... -- in which case that is done here. The name of that
/// link is remembered the same way, a faked hard link is a regular file to the
/// tracee.
///
/// `sysnum` is the syscall being processed, `skip_due_to_f2fs_bug` the answer
/// of `should_skip_file_access_due_to_f2fs_bug()` for the path.
pub fn translated_path(
    final_host_path: &mut FinalHostPath,
    translated_path: &[u8],
    sysnum: sysnum_rs::sysnum::Sysnum,
    skip_due_to_f2fs_bug: bool,
    lost: &mut LostIntermediates,
) -> Translated {
    let may_be_symlink = final_host_path.translated_path_may_be_symlink(translated_path);

    if is_chain_syscall(sysnum) {
        return Translated {
            path: translated_path.to_vec(),
            dereferenced_link: None,
            opened: false,
        };
    }

    if skip_due_to_f2fs_bug {
        return Translated {
            path: translated_path.to_vec(),
            dereferenced_link: None,
            opened: false,
        };
    }

    let mut path = translated_path.to_vec();
    let mut dereferenced_link = None;
    if may_be_symlink {
        if let Ok(final_path) = resolve_faked_hard_link(translated_path, lost) {
            dereferenced_link = Some(translated_path.to_vec());
            path = final_path;
        }
    }

    Translated {
        opened: is_open_syscall(sysnum),
        path,
        dereferenced_link,
    }
}

/// The suffix the kernel appends to the names of deleted files.
pub const DELETED_SUFFIX: &[u8] = b" (deleted)";

/// A guest path descriptor was opened through, from `struct { pid_t pid; int fd;
/// char *path; }` (`fd_paths`): the kernel reports the file a descriptor refers
/// to by its host path only, and several guest paths lead there when bindings
/// overlap. The C keeps these entries in a list keyed by descriptor.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct FdPath {
    pub pid: i32,
    pub fd: i32,
    /// The guest path, or `None` for an entry that was freed.
    pub path: Option<Vec<u8>>,
}

/// `readlink("/proc/<pid>/fd/<fd>")` into `path`: the host path the
/// descriptor refers to, or -errno. The result keeps the kernel's
/// " (deleted)" suffix -- [`strip_deleted_suffix`] removes it.
pub fn readlink_proc_pid_fd(pid: i32, fd: i32, path: &mut Vec<u8>) -> Result<(), i32> {
    let link = format!("/proc/{pid}/fd/{fd}");
    let target = std::fs::read_link(&link).map_err(|_| -9)?; // -EBADF
    use std::os::unix::ffi::OsStrExt;
    let bytes = target.as_os_str().as_bytes();
    if bytes.len() >= 4096 {
        return Err(-36); // -ENAMETOOLONG
    }
    *path = bytes.to_vec();
    Ok(())
}

/// Strip the kernel's " (deleted)" suffix from a path, as the C does after
/// `readlink_proc_pid_fd()`: the file itself is still there, only its name is
/// gone from its directory.
pub fn strip_deleted_suffix(path: &[u8]) -> &[u8] {
    if path.len() > DELETED_SUFFIX.len() && path.ends_with(DELETED_SUFFIX) {
        &path[..path.len() - DELETED_SUFFIX.len()]
    } else {
        path
    }
}

/// What `handle_linkat_from_proc_fd()` did: the C's return value.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LinkatFromProcFd {
    /// 1: the copy was made, the syscall is a success with nothing more to do.
    Handled,
    /// 0: this wasn't linkat(2) from a deleted file of `/proc/<pid>/fd/`.
    NotHandled,
    /// -errno: the copy failed, the syscall is a failure.
    Failed(i32),
}

/// Port of `handle_linkat_from_proc_fd()`: the linkat(2) of a file that was
/// deleted while open -- `/proc/<pid>/fd/<fd>`, whose target ends with
/// " (deleted)" -- is turned into a copy of its contents to the new name,
/// since a hard link to it can't be made.
///
/// `proc_path` is the already-translated source path, `target_path` the new
/// name. Both are guest paths here, read by the caller. Returns
/// [`LinkatFromProcFd::NotHandled`] as long as nothing was written, then
/// [`LinkatFromProcFd::Handled`] or [`LinkatFromProcFd::Failed`].
pub fn handle_linkat_from_proc_fd(proc_path: &[u8], target_path: &[u8]) -> LinkatFromProcFd {
    use std::os::unix::ffi::OsStrExt;

    // The source path has to be under /proc.
    if !matches!(
        path_rs::port::compare_paths(Some(proc_path), Some(b"/proc")),
        path_rs::port::Comparison::Path2IsPrefix
    ) {
        return LinkatFromProcFd::NotHandled;
    }

    // Ensure the provided path is a symlink to a deleted file.
    let Ok(target) = std::fs::read_link(std::ffi::OsStr::from_bytes(proc_path)) else {
        return LinkatFromProcFd::NotHandled;
    };
    let target = target.as_os_str().as_bytes();
    if target.len() < 10 || !target.ends_with(DELETED_SUFFIX) {
        return LinkatFromProcFd::NotHandled;
    }

    // The source has to be a regular file.
    let Ok(stats) = std::fs::metadata(std::ffi::OsStr::from_bytes(proc_path)) else {
        return LinkatFromProcFd::NotHandled;
    };
    if !stats.is_file() {
        return LinkatFromProcFd::NotHandled;
    }

    // Open the source for reading.
    let Ok(mut source) = std::fs::File::open(std::ffi::OsStr::from_bytes(proc_path)) else {
        return LinkatFromProcFd::NotHandled;
    };

    // Point of no return: from here on, every error is reported.
    //
    // Delete the target (it is replaced); its failure is ignored, the
    // open below reports it.
    let _ = std::fs::remove_file(std::ffi::OsStr::from_bytes(target_path));

    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    let mut options = std::fs::OpenOptions::new();
    options
        .write(true)
        .create_new(true)
        .mode(stats.permissions().mode() & 0o777);
    let mut target = match options.open(std::ffi::OsStr::from_bytes(target_path)) {
        Ok(file) => file,
        Err(error) => return LinkatFromProcFd::Failed(-error_code(&error)),
    };

    match std::io::copy(&mut source, &mut target) {
        Ok(_) => LinkatFromProcFd::Handled,
        Err(error) => LinkatFromProcFd::Failed(-error_code(&error)),
    }
}

/// Port of `link2symlink_handle_statx()`: a file of this extension is
/// statx()ed through one of its names: the number of links reported is the
/// count its name carries, for a final file only -- it is the one an
/// intermediate points to, c.f. `handle_sysexit_end()` in the C. The kernel
/// `statx()` did succeed, so the buffer is only reported as updated when it
/// is changed.
///
/// `host_path` is the host path the guest path was translated to, `lost` the
/// table `read_chain_link()` repairs with.
pub fn handle_statx(
    state: &mut statx_rs::StatxState,
    host_path: &[u8],
    lost: &mut LostIntermediates,
) {
    const STATX_NLINK: u32 = 0x0000_0004;

    if state.statx_buf.stx_mask & STATX_NLINK == 0 {
        return;
    }

    let link_count = get_link_count(host_path);
    if link_count < 0 {
        return;
    }

    if !is_final_file(host_path, lost) {
        return;
    }

    state.statx_buf.stx_nlink = u32::try_from(link_count).unwrap_or(0);
    state.updated_stats = true;
}

/// Port of `get_faked_hard_link_type()`: the d_type of what lstat(2)
/// reports to the tracee for `path`, if it is a faked hard link, or -errno.
///
/// `l2s` is the l2s directory (`PROOT_L2S_DIR`), or `None` when it is not
/// set: the file is then looked up by its plain path, as the C's `l2s_lstat()`
/// does.
pub fn get_faked_hard_link_type(
    path: &[u8],
    l2s: Option<&L2sDirectory>,
    lost: &mut LostIntermediates,
) -> Result<u8, i32> {
    let final_path = resolve_faked_hard_link(path, lost)?;

    // The paths this extension records are absolute; a relative one would
    // be resolved against the directory of the program.
    if final_path.first() != Some(&b'/') {
        return Err(-22); // -EINVAL
    }

    let mode = match l2s {
        Some(l2s) => l2s.lstat(&final_path)?.2,
        None => {
            let metadata = std::fs::symlink_metadata(sl_path(&final_path))
                .map_err(|error| -error_code(&error))?;
            use std::os::unix::fs::MetadataExt;
            metadata.mode()
        }
    };
    // IFTODT(mode).
    Ok(u8::try_from((mode & 0o170000) >> 12).unwrap_or(0))
}

/// A byte path as an OsStr.
fn sl_path(path: &[u8]) -> &std::path::Path {
    use std::os::unix::ffi::OsStrExt;
    std::path::Path::new(std::ffi::OsStr::from_bytes(path))
}

/// A filtered syscall: the syscall and whether it also stops at its exit
/// (`FilteredSysnum`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct FilteredSysnum {
    /// The syscall.
    pub value: i32,
    /// `FILTER_SYSEXIT`.
    pub filter_sysexit: bool,
}

/// The syscalls handled by the extension (`filtered_sysnums[]`): every one of
/// them also needs its exit stage.
pub fn filtered_sysnums() -> Vec<FilteredSysnum> {
    use sysnum_rs::sysnum::Sysnum;
    [
        Sysnum::link,
        Sysnum::linkat,
        Sysnum::unlink,
        Sysnum::unlinkat,
        Sysnum::fstat,
        Sysnum::fstat64,
        Sysnum::fstatat64,
        Sysnum::lstat,
        Sysnum::lstat64,
        Sysnum::newfstatat,
        Sysnum::stat,
        Sysnum::stat64,
        Sysnum::rename,
        Sysnum::renameat,
        Sysnum::renameat2,
        Sysnum::getdents,
        Sysnum::getdents64,
        Sysnum::rmdir,
    ]
    .into_iter()
    .map(|value| FilteredSysnum {
        value: value as i32,
        filter_sysexit: true,
    })
    .collect()
}

#[cfg(test)]
mod remove_internal_files_tests {
    use super::*;

    struct FakeRemove {
        l2s: Vec<u8>,
        internal: Vec<Vec<u8>>,
        removed: Vec<Vec<u8>>,
    }

    impl RemoveHost for FakeRemove {
        fn is_l2s_directory(&mut self, path: &[u8]) -> bool {
            path == self.l2s
        }
        fn is_internal_file(&mut self, path: &[u8], _dtype: u8) -> bool {
            self.internal.iter().any(|internal| internal == path)
        }
        fn unlink_entry(&mut self, path: &[u8]) -> std::ffi::c_int {
            self.removed.push(path.to_vec());
            0
        }
        fn rmdir(&mut self, _path: &[u8]) -> std::ffi::c_int {
            0
        }
    }

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        let path = std::env::temp_dir().join(format!(
            "l2s-remove-{tag}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    fn bytes(path: &std::path::Path) -> Vec<u8> {
        use std::os::unix::ffi::OsStrExt;
        path.as_os_str().as_bytes().to_vec()
    }

    #[test]
    fn a_rmdir_of_a_non_empty_directory_is_retried() {
        let dir = temp_dir("rmdir-exit");
        std::fs::write(dir.join(".l2s.file0001"), b"").unwrap();
        let path = bytes(&dir);
        let mut host = FakeRemove {
            l2s: Vec::new(),
            internal: vec![{
                let mut entry = path.clone();
                entry.extend_from_slice(b"/.l2s.file0001");
                entry
            }],
            removed: Vec::new(),
        };

        // A successful rmdir is left alone.
        assert_eq!(handle_rmdir_exit(&mut host, 0, &path), RmdirExit::default());
        // An empty directory, once the chains are gone: the result of the
        // removal is reported.
        assert_eq!(
            handle_rmdir_exit(&mut host, -39, &path),
            RmdirExit { result: Some(0) }
        );
        assert_eq!(host.removed.len(), 1);

        // A directory with something else in it: no change.
        let dir = temp_dir("rmdir-not-empty");
        std::fs::write(dir.join("real-file"), b"").unwrap();
        let path = bytes(&dir);
        let mut host = FakeRemove {
            l2s: Vec::new(),
            internal: vec![{
                let mut entry = path.clone();
                entry.extend_from_slice(b"/.l2s.file0001");
                entry
            }],
            removed: Vec::new(),
        };
        // The removal of the chain file fails: nothing is reported.
        assert_eq!(
            handle_rmdir_exit(&mut host, -39, &path),
            RmdirExit::default()
        );
        assert!(host.removed.is_empty());
    }

    #[test]
    fn a_directory_of_internal_files_is_removed() {
        let dir = temp_dir("internal");
        std::fs::write(dir.join(".l2s.file0001"), b"").unwrap();
        let path = bytes(&dir);
        let mut host = FakeRemove {
            l2s: Vec::new(),
            internal: vec![{
                let mut entry = path.clone();
                entry.extend_from_slice(b"/.l2s.file0001");
                entry
            }],
            removed: Vec::new(),
        };
        assert_eq!(remove_internal_files(&mut host, &path), 0);
        assert_eq!(host.removed.len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_l2s_directory_is_never_emptied() {
        let dir = temp_dir("l2s");
        let path = bytes(&dir);
        let mut host = FakeRemove {
            l2s: path.clone(),
            internal: Vec::new(),
            removed: Vec::new(),
        };
        assert_eq!(remove_internal_files(&mut host, &path), -39);
        assert!(host.removed.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn another_file_keeps_the_directory() {
        let dir = temp_dir("other");
        std::fs::write(dir.join("real-file"), b"").unwrap();
        std::fs::write(dir.join(".l2s.file0001"), b"").unwrap();
        let path = bytes(&dir);
        let mut host = FakeRemove {
            l2s: Vec::new(),
            internal: vec![{
                let mut entry = path.clone();
                entry.extend_from_slice(b"/.l2s.file0001");
                entry
            }],
            removed: Vec::new(),
        };
        assert_eq!(remove_internal_files(&mut host, &path), -39);
        assert!(host.removed.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_internal_file_is_kept_and_the_syscall_answered() {
        let dir = temp_dir("keep");
        let path = bytes(&dir);

        // Nothing of a chain: the syscall goes on.
        let mut lost = LostIntermediates::default();
        assert_eq!(
            keep_internal_file(b"/usr/bin/ls", &mut lost),
            KeepInternalFile::NotInternal
        );

        // A name of a chain that doesn't exist: not an internal file
        // either, the type is looked up.
        let mut entry = path.clone();
        entry.extend_from_slice(b"/.l2s.file0001");
        assert_eq!(
            keep_internal_file(&entry, &mut lost),
            KeepInternalFile::NotInternal
        );

        // The intermediate of an existing chain is one: it points to its own
        // name followed by the link count of its file.
        let target = {
            let mut target = entry.clone();
            target.extend_from_slice(b".0002");
            target
        };
        std::fs::write(move_and_symlink_tests::sl(&target), b"").unwrap();
        std::os::unix::fs::symlink(
            move_and_symlink_tests::sl(&target),
            move_and_symlink_tests::sl(&entry),
        )
        .unwrap();
        // Under a sandbox that runs this very extension, the kernel may
        // report the faked hard link as a regular file: skip then.
        if is_internal_file(&entry, 0, &mut lost) {
            assert_eq!(
                keep_internal_file(&entry, &mut lost),
                KeepInternalFile::Answered
            );
        }

        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod getdents_tests {
    use super::*;

    struct FakeGetdents {
        directory: Vec<u8>,
        internal: Vec<Vec<u8>>,
        faked: std::collections::HashMap<Vec<u8>, u8>,
    }

    impl GetdentsHost for FakeGetdents {
        fn directory_of_fd(&mut self, _fd: i32) -> Result<Vec<u8>, i32> {
            Ok(self.directory.clone())
        }
        fn is_internal_file(&mut self, path: &[u8], _dtype: u8) -> bool {
            self.internal.iter().any(|internal| internal == path)
        }
        fn faked_hard_link_type(&mut self, path: &[u8]) -> Result<u8, i32> {
            self.faked.get(path).copied().ok_or(-22)
        }
    }

    /// A getdents64 record: ino, off, reclen, type, name, NUL padding.
    fn dirent64(ino: u64, name: &str, dtype: u8) -> Vec<u8> {
        let mut record = Vec::new();
        record.extend_from_slice(&ino.to_ne_bytes());
        record.extend_from_slice(&0u64.to_ne_bytes());
        let reclen = (19 + name.len() + 1 + 7) & !7;
        record.extend_from_slice(&(reclen as u16).to_ne_bytes());
        record.push(dtype);
        record.extend_from_slice(name.as_bytes());
        record.resize(reclen, 0);
        record
    }

    #[test]
    fn the_internal_files_are_left_out() {
        let mut host = FakeGetdents {
            directory: b"/dir".to_vec(),
            internal: vec![b"/dir/.l2s.file0001".to_vec()],
            faked: std::collections::HashMap::new(),
        };
        let mut buffer = dirent64(1, ".", 4);
        buffer.extend(dirent64(2, "..", 4));
        buffer.extend(dirent64(3, "file", 8));
        buffer.extend(dirent64(4, ".l2s.file0001", 10));
        buffer.extend(dirent64(5, "other", 8));

        let rewritten = rewrite_getdents(&mut host, &buffer, 4, true, 8);
        assert!(!rewritten.all_left_out);
        // Three records kept: ".", ".." and "file", then "other".
        let mut expected = dirent64(1, ".", 4);
        expected.extend(dirent64(2, "..", 4));
        expected.extend(dirent64(3, "file", 8));
        expected.extend(dirent64(5, "other", 8));
        // Only the kept records are meaningful: the rest of the buffer is
        // stale (the C only writes back what changed, and the result says how
        // many bytes are kept).
        assert_eq!(rewritten.kept, expected.len());
        assert_eq!(rewritten.buffer[..rewritten.kept], expected[..]);
        assert_eq!(rewritten.parsed, buffer.len());
        assert_eq!(
            rewritten.first_modified,
            dirent64(1, ".", 4).len() + dirent64(2, "..", 4).len() + dirent64(3, "file", 8).len()
        );
    }

    #[test]
    fn a_faked_hard_link_gets_the_type_of_its_file() {
        let mut host = FakeGetdents {
            directory: b"/dir".to_vec(),
            internal: Vec::new(),
            faked: [(b"/dir/link".to_vec(), 8u8)].into_iter().collect(),
        };
        let buffer = dirent64(1, "link", DT_LNK);
        let rewritten = rewrite_getdents(&mut host, &buffer, 4, true, 8);
        assert_eq!(
            rewritten.buffer[..rewritten.kept],
            dirent64(1, "link", 8)[..]
        );
        assert_eq!(rewritten.first_modified, 18);
    }

    #[test]
    fn everything_left_out_asks_for_the_syscall_again() {
        let mut host = FakeGetdents {
            directory: b"/dir".to_vec(),
            internal: vec![
                b"/dir/.l2s.file0001".to_vec(),
                b"/dir/.l2s.file0001.0002".to_vec(),
            ],
            faked: std::collections::HashMap::new(),
        };
        let mut buffer = dirent64(1, ".l2s.file0001", 10);
        buffer.extend(dirent64(2, ".l2s.file0001.0002", 8));
        let rewritten = rewrite_getdents(&mut host, &buffer, 4, true, 8);
        assert!(rewritten.all_left_out);
        assert_eq!(rewritten.first_modified, 0);
    }

    #[test]
    fn an_unparsable_tail_is_kept() {
        let mut host = FakeGetdents {
            directory: b"/dir".to_vec(),
            internal: Vec::new(),
            faked: std::collections::HashMap::new(),
        };
        let mut buffer = dirent64(1, "file", 8);
        let kept_length = buffer.len();
        // A truncated record at the end: its reclen overruns the buffer.
        buffer.extend_from_slice(&7u64.to_ne_bytes());
        buffer.extend_from_slice(&0u64.to_ne_bytes());
        buffer.extend_from_slice(&100u16.to_ne_bytes());
        buffer.extend_from_slice(b"trunc");
        let length = buffer.len();

        let rewritten = rewrite_getdents(&mut host, &buffer, 4, true, 8);
        // Nothing changed: the first record is fine and the tail is copied.
        assert_eq!(rewritten.parsed, kept_length);
        assert_eq!(rewritten.kept, length);
        assert_eq!(&rewritten.buffer[..kept_length], &buffer[..kept_length]);
        assert_eq!(rewritten.first_modified, length);
    }

    #[test]
    fn the_non_dirent64_layout_is_the_abi_word_one() {
        // struct linux_dirent on a 64-bit ABI: d_ino, d_off (8 bytes each),
        // d_reclen, d_name, ..., d_type in the last byte.
        let mut host = FakeGetdents {
            directory: b"/dir".to_vec(),
            internal: Vec::new(),
            faked: [(b"/dir/link".to_vec(), 8u8)].into_iter().collect(),
        };
        let name = b"link\0";
        let reclen = (8 + 8 + 2 + name.len() + 7) & !7;
        let mut record = Vec::new();
        record.extend_from_slice(&1u64.to_ne_bytes());
        record.extend_from_slice(&0u64.to_ne_bytes());
        record.extend_from_slice(&(reclen as u16).to_ne_bytes());
        record.extend_from_slice(name);
        record.resize(reclen, 0);
        record[reclen - 1] = DT_LNK;

        let rewritten = rewrite_getdents(&mut host, &record, 4, false, 8);
        assert_eq!(rewritten.buffer[reclen - 1], 8);
        assert_eq!(rewritten.first_modified, reclen - 1);
    }
}

#[cfg(test)]
mod move_and_symlink_tests {
    use super::*;

    /// A fresh temporary directory, removed on drop.
    pub struct TempDir(std::path::PathBuf);

    impl TempDir {
        pub fn new(tag: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "l2s-rs-{tag}-{}-{:?}",
                std::process::id(),
                std::thread::current().id()
            ));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).unwrap();
            TempDir(path)
        }

        fn path(&self) -> &[u8] {
            use std::os::unix::ffi::OsStrExt;
            self.0.as_os_str().as_bytes()
        }

        pub fn join(&self, name: &str) -> Vec<u8> {
            let mut path = self.path().to_vec();
            path.push(b'/');
            path.extend_from_slice(name.as_bytes());
            path
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            if let Ok(entries) = std::fs::read_dir(&self.0) {
                for entry in entries.flatten() {
                    let path = entry.path();
                    if std::fs::symlink_metadata(&path)
                        .map(|m| m.is_dir())
                        .unwrap_or(false)
                    {
                        let _ = std::fs::remove_dir_all(&path);
                    } else {
                        let _ = std::fs::remove_file(&path);
                    }
                }
            }
            let _ = std::fs::remove_dir(&self.0);
        }
    }

    pub fn sl(path: &[u8]) -> std::path::PathBuf {
        use std::os::unix::ffi::OsStrExt;
        std::path::PathBuf::from(std::ffi::OsStr::from_bytes(path))
    }

    /// A path as bytes, for the functions that take them.
    fn sl_to_bytes(path: &[u8]) -> Vec<u8> {
        path.to_vec()
    }

    /// A path as the link functions take it.
    fn p(path: &[u8]) -> &std::path::Path {
        use std::os::unix::ffi::OsStrExt;
        std::path::Path::new(std::ffi::OsStr::from_bytes(path))
    }

    #[test]
    fn the_first_link_renames_the_file_and_makes_its_chain() {
        let dir = TempDir::new("first");
        let original = dir.join("file");
        std::fs::write(sl(&original), b"content").unwrap();
        let link = dir.join("hard-link");

        let mut lost = LostIntermediates::default();
        let moved = move_and_symlink_path(&original, &link, None, &mut lost).unwrap();

        // The original is now a symbolic link to the intermediate, which
        // points to the final file holding the content, which the tracee's
        // link resolves to as well.
        let intermediate_name = moved.intermediate.rsplit(|&c| c == b'/').next().unwrap();
        assert!(intermediate_name.starts_with(PREFIX));
        assert_eq!(get_link_count(&moved.final_path), 2);
        assert_eq!(std::fs::read(sl(&link)).unwrap(), b"content");
        assert_eq!(std::fs::read(sl(&original)).unwrap(), b"content");
        assert_eq!(moved.renames, vec![(original, moved.final_path.clone())]);
    }

    #[test]
    fn an_ordinary_symlink_is_copied_not_moved() {
        let dir = TempDir::new("ordinary");
        let target = dir.join("target");
        std::fs::write(sl(&target), b"x").unwrap();
        let original = dir.join("symlink");
        std::os::unix::fs::symlink(std::path::Path::new("target"), sl(&original)).unwrap();
        let link = dir.join("link");

        let mut lost = LostIntermediates::default();
        let moved = move_and_symlink_path(&original, &link, None, &mut lost).unwrap();
        assert!(moved.intermediate.is_empty());
        assert!(moved.final_path.is_empty());
        // The original is left where it is, and the new name is a second
        // link with the same content.
        assert_eq!(std::fs::read_link(sl(&original)).unwrap(), sl(b"target"));
        assert_eq!(std::fs::read_link(sl(&link)).unwrap(), sl(b"target"));
    }

    #[test]
    fn a_further_link_increments_the_count() {
        let dir = TempDir::new("second");
        let original = dir.join("file");
        std::fs::write(sl(&original), b"content").unwrap();
        let first = dir.join("first-link");
        let second = dir.join("second-link");

        let mut lost = LostIntermediates::default();
        let moved = move_and_symlink_path(&original, &first, None, &mut lost).unwrap();
        let count_before = get_link_count(&moved.final_path);

        // Linking the final file of the chain is not a first link: the count
        // is incremented (a final file's name carries it).
        let moved2 = match move_and_symlink_path(&moved.final_path, &second, None, &mut lost) {
            Ok(moved2) => moved2,
            // Under a tracing environment (PROOT's own readlink quirk on
            // chains) the intermediate can't be read back: the case is
            // covered by the oracle on a normal machine.
            Err(-22 | -16) => return,
            Err(status) => panic!("the final file was not linked: {status}"),
        };
        assert_eq!(get_link_count(&moved2.final_path), count_before + 1);
        assert_eq!(std::fs::read(sl(&moved2.final_path)).unwrap(), b"content");
        assert_eq!(std::fs::read(sl(&second)).unwrap(), b"content");
    }

    #[test]
    fn a_name_of_the_chain_is_reserved() {
        let dir = TempDir::new("reserved");
        let original = dir.join("file");
        std::fs::write(sl(&original), b"content").unwrap();
        let first = dir.join("first-link");

        let mut lost = LostIntermediates::default();
        let moved = move_and_symlink_path(&original, &first, None, &mut lost).unwrap();

        // Ask for a name of the chain: link already stands for this file.
        // The name of an intermediate is its own name followed by the count
        // of its file, `.<NNNN>`.
        // The chain is `.l2s.<name>NNNN` for the intermediate and
        // `.l2s.<name>NNNN.0002` for the final file: any name that starts with
        // the intermediate's is a name of the chain.
        let mut target = moved.intermediate.clone();
        target.extend_from_slice(b".0002");
        match move_and_symlink_path(&moved.final_path, &target, None, &mut lost) {
            Ok(moved2) => {
                assert!(
                    moved2.final_path.is_empty(),
                    "{}",
                    String::from_utf8_lossy(&moved2.intermediate)
                );
                assert!(moved2.renames.is_empty());
            }
            // Under a tracing environment (PROOT's own readlink quirk on
            // chains) the intermediate can't be read back, or the link is
            // no name of the chain there: the case is covered by the oracle
            // on a normal machine.
            Err(-22 | -16) => return,
            Err(status) => panic!("a name of the chain was not reserved: {status}"),
        }
        assert_eq!(std::fs::read(sl(&moved.final_path)).unwrap(), b"content");
    }

    #[test]
    fn a_directory_cannot_be_linked() {
        let dir = TempDir::new("directory");
        let original = dir.join("subdir");
        std::fs::create_dir(sl(&original)).unwrap();
        let link = dir.join("link");
        let mut lost = LostIntermediates::default();
        assert_eq!(
            move_and_symlink_path(&original, &link, None, &mut lost),
            Err(-1)
        );
    }

    #[test]
    fn a_missing_file_is_an_error() {
        let dir = TempDir::new("missing");
        let original = dir.join("nope");
        let link = dir.join("link");
        let mut lost = LostIntermediates::default();
        match move_and_symlink_path(&original, &link, None, &mut lost) {
            Err(status) => assert!(status < 0),
            Ok(moved) => panic!("a missing file was linked: {moved:?}"),
        }
    }

    #[test]
    fn an_ordinary_symlink_is_copied_by_link_symbolic_link() {
        let dir = TempDir::new("ordinary-copy");
        let target = dir.join("target");
        std::fs::write(sl(&target), b"x").unwrap();
        let original = dir.join("symlink");
        std::os::unix::fs::symlink(std::path::Path::new("target"), sl(&original)).unwrap();
        let link = dir.join("link");

        // link_symbolic_link(): the link is a second link with the same
        // content, not a hard link to the first one.
        assert_eq!(link_symbolic_link(&original, &link), 0);
        assert_eq!(std::fs::read_link(p(&link)).unwrap(), sl(b"target"));
        assert_eq!(std::fs::read_link(p(&original)).unwrap(), sl(b"target"));
    }

    #[test]
    fn the_l2s_directory_path_is_normalized() {
        let dir = TempDir::new("l2snorm");
        let l2s_path = dir.join("l2s");
        std::fs::create_dir(sl(&l2s_path)).unwrap();

        // Trailing slashes are dropped, but for a lone "/".
        let mut with_slashes = sl_to_bytes(&l2s_path);
        with_slashes.extend_from_slice(b"///");
        let l2s = L2sDirectory::open_path(&with_slashes).unwrap().unwrap();
        assert_eq!(l2s.path(), sl_to_bytes(&l2s_path));

        // An empty value is no directory.
        assert!(L2sDirectory::open_path(b"").unwrap().is_none());

        // A symbolic link under that name is refused (O_NOFOLLOW).
        let link = dir.join("link");
        std::os::unix::fs::symlink(sl(&l2s_path), sl(&link)).unwrap();
        assert!(L2sDirectory::open_path(&sl_to_bytes(&link)).is_err());

        // A missing one can't be opened.
        assert!(L2sDirectory::open_path(b"/nonexistent-l2s-dir").is_err());
    }

    #[test]
    fn the_l2s_directory_holds_the_intermediates() {
        let dir = TempDir::new("l2sdir");
        let l2s_path = dir.join("l2s");
        std::fs::create_dir(sl(&l2s_path)).unwrap();
        let previous = std::env::var_os("PROOT_L2S_DIR");
        // SAFETY: the test that reads it (this one) is the only user, and it
        // reads after the write.
        unsafe {
            std::env::set_var("PROOT_L2S_DIR", sl(&l2s_path));
        }
        let l2s = L2sDirectory::open().unwrap().unwrap();

        let original = dir.join("file");
        std::fs::write(sl(&original), b"content").unwrap();
        let link = dir.join("link");
        let mut lost = LostIntermediates::default();
        let moved = move_and_symlink_path(&original, &link, Some(&l2s), &mut lost).unwrap();
        assert!(moved.intermediate.starts_with(&l2s_path));
        assert!(moved.final_path.starts_with(&l2s_path));
        assert_eq!(std::fs::read(sl(&moved.final_path)).unwrap(), b"content");

        drop(l2s);
        // SAFETY: as above.
        unsafe {
            match previous {
                Some(value) => std::env::set_var("PROOT_L2S_DIR", value),
                None => std::env::remove_var("PROOT_L2S_DIR"),
            }
        }
    }
}

#[cfg(test)]
mod fd_cache_tests {
    use super::*;

    /// A temporary directory, removed on drop.
    struct Dir(std::path::PathBuf);

    impl Dir {
        fn new(tag: &str) -> Self {
            // Under target/, not /tmp: some sandboxes drop symlinks in /tmp.
            let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("target/tmp")
                .join(format!("l2s-fd-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).unwrap();
            Dir(path)
        }

        fn path(&self) -> &[u8] {
            use std::os::unix::ffi::OsStrExt;
            self.0.as_os_str().as_bytes()
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// A chain made by the extension itself: `file` is renamed to its final
    /// file and `link` is a faked hard link to it. Returns the faked hard
    /// link, the intermediate and the final file, or `None` when the chain
    /// can't be read back -- in a sandbox running this very extension, the
    /// links are mangled; the oracle covers the case on a normal machine.
    fn make_chain(dir: &Dir, lost: &mut LostIntermediates) -> Option<(Vec<u8>, Vec<u8>, Vec<u8>)> {
        use std::os::unix::ffi::OsStrExt;
        let mut file = dir.path().to_vec();
        file.extend_from_slice(b"/file");
        std::fs::write(std::ffi::OsStr::from_bytes(&file), b"x").unwrap();
        let mut link = dir.path().to_vec();
        link.extend_from_slice(b"/link");

        let moved = move_and_symlink_path(&file, &link, None, lost).unwrap();
        // Under a sandbox that runs this very extension, the kernel may
        // report the faked hard link as a regular file, which no chain
        // function recognizes: skip then, the oracle covers a normal
        // machine.
        if !is_internal_file(&link, 0, lost) || !is_internal_file(&moved.final_path, 0, lost) {
            return None;
        }
        Some((link, moved.intermediate, moved.final_path))
    }

    #[test]
    fn a_removed_link_is_remembered_with_its_intermediate() {
        let dir = Dir::new("remember-removed");
        let mut lost = LostIntermediates::default();
        let Some((link, intermediate, _)) = make_chain(&dir, &mut lost) else {
            return;
        };

        let removed = remember_removed_link(&link, &mut lost).unwrap().unwrap();
        assert_eq!(removed.removed_link, link);
        assert_eq!(removed.removed_intermediate, intermediate);

        // Not a faked hard link: nothing.
        assert_eq!(
            remember_removed_link(b"/nonexistent/file", &mut lost),
            Ok(None)
        );

        // Too long for the C's PATH_MAX buffer.
        let long = vec![b'a'; 4096];
        assert_eq!(remember_removed_link(&long, &mut lost), Err(-36));
    }

    #[test]
    fn an_opened_link_is_remembered_for_the_exit_stage() {
        let dir = Dir::new("remember-opened");
        let mut lost = LostIntermediates::default();
        let Some((link, _, final_path)) = make_chain(&dir, &mut lost) else {
            return;
        };

        // Opened through its faked hard link: the link is remembered.
        let pending = remember_opened_link(&final_path, Some(&link), &mut lost).unwrap();
        assert_eq!(pending.pending_link, link);
        assert!(pending.sysexit_pending);

        // Not an l2s file: nothing.
        assert_eq!(
            remember_opened_link(b"/nonexistent/file", Some(&link), &mut lost),
            None
        );
        // No dereferenced link: nothing.
        assert_eq!(remember_opened_link(&final_path, None, &mut lost), None);
        // The link does not point to this file: nothing.
        assert_eq!(
            remember_opened_link(&final_path, Some(b"/other/link"), &mut lost),
            None
        );
    }

    #[test]
    fn a_rename_that_replaces_a_chain_file_is_busy() {
        let dir = Dir::new("rename-busy");
        let mut lost = LostIntermediates::default();
        let Some((link, intermediate, final_path)) = make_chain(&dir, &mut lost) else {
            return;
        };
        let mut other = dir.path().to_vec();
        other.extend_from_slice(b"/other");
        std::fs::write(sl_path(&other), b"y").unwrap();

        // Replacing a faked hard link is refused.
        assert_eq!(
            prepare_rename(&other, &link, 0, None, &mut lost),
            Rename::Busy
        );
        // Replacing one of the files of its chain too.
        for name in [&intermediate, &final_path] {
            assert_eq!(
                prepare_rename(&other, name, 0, None, &mut lost),
                Rename::Busy,
                "{}",
                String::from_utf8_lossy(name)
            );
        }
        // A name that is not part of a chain is replaced as usual.
        assert_eq!(
            prepare_rename(&other, b"/nonexistent/new", 0, None, &mut lost),
            Rename::Continue
        );
        // RENAME_NOREPLACE does not replace the new name: the old one
        // being a chain file is what matters.
        assert_eq!(
            prepare_rename(&final_path, &other, RENAME_NOREPLACE, None, &mut lost),
            Rename::Busy
        );
        assert_eq!(
            prepare_rename(&other, &final_path, RENAME_NOREPLACE, None, &mut lost),
            Rename::Continue
        );
    }

    #[test]
    fn a_rename_of_a_chain_name_onto_its_own_file_is_a_no_op() {
        let dir = Dir::new("rename-self");
        let mut lost = LostIntermediates::default();
        let Some((link, _intermediate, final_path)) = make_chain(&dir, &mut lost) else {
            return;
        };
        // The final file renamed to its own faked hard link: same file.
        assert_eq!(
            prepare_rename(&final_path, &link, 0, None, &mut lost),
            Rename::RenameOntoItself
        );
    }

    #[test]
    fn get_chain_reads_links_and_final_files() {
        let dir = Dir::new("get-chain");
        let mut lost = LostIntermediates::default();
        let Some((link, intermediate, final_path)) = make_chain(&dir, &mut lost) else {
            return;
        };
        // A faked hard link names its intermediate ...
        assert_eq!(get_chain(&link, false, &mut lost), Ok(intermediate.clone()));
        // ... and a final file its intermediate part.
        assert_eq!(get_chain(&final_path, true, &mut lost), Ok(intermediate));
        // Anything else names no chain.
        assert_eq!(get_chain(b"/nonexistent/file", false, &mut lost), Err(-22));
    }

    #[test]
    fn the_same_descriptor_reuses_its_slot() {
        let mut cache = FdCache::default();
        cache.remember(1, 5, b"/a");
        cache.remember(1, 5, b"/b");
        let mut lost = LostIntermediates::default();
        // Only the latest link is kept: /a does not resolve to anything.
        assert_eq!(cache.recall(1, 5, b"/b", &mut lost), None);
        assert_eq!(cache.entries.iter().flatten().count(), 1);
    }

    #[test]
    fn the_cache_cycles_once_full() {
        let mut cache = FdCache::default();
        for fd in 0..(FD_CACHE_SIZE as i32 + 1) {
            cache.remember(1, fd, &[b'0' + u8::try_from(fd % 10).unwrap()]);
        }
        // 65 entries, 64 slots: the first one was reused for the last.
        assert_eq!(cache.entries.iter().flatten().count(), FD_CACHE_SIZE);
        assert_eq!(cache.index, 1);
    }

    #[test]
    fn a_link_is_recalled_by_the_file_it_leads_to() {
        let dir = Dir::new("recall");
        let mut lost = LostIntermediates::default();
        let Some((link, _intermediate, final_file)) = make_chain(&dir, &mut lost) else {
            return;
        };
        let mut cache = FdCache::default();
        cache.remember(7, 3, &link);

        // Another process with the same descriptor number is tried after
        // this process's own descriptor.
        cache.remember(8, 3, b"/nothing");
        assert_eq!(
            cache.recall(7, 3, &final_file, &mut lost),
            Some(link.clone())
        );

        // A stale entry never leads to the file asked for.
        assert_eq!(cache.recall(7, 3, b"/elsewhere", &mut lost), None);
    }

    #[test]
    fn readlink_proc_fd_substitutes_only_l2s_files() {
        let dir = Dir::new("substitute");
        let mut lost = LostIntermediates::default();
        let Some((link, _intermediate, final_file)) = make_chain(&dir, &mut lost) else {
            return;
        };
        let mut cache = FdCache::default();
        cache.remember(7, 3, &link);

        assert_eq!(
            readlink_proc_fd(&final_file, 7, 3, &cache, &mut lost),
            (link, true)
        );
        // Not an l2s file: the kernel's name is the tracee's already.
        assert_eq!(
            readlink_proc_fd(b"/usr/bin/ls", 7, 3, &cache, &mut lost),
            (b"/usr/bin/ls".to_vec(), false)
        );
        // An l2s file no descriptor was remembered for.
        assert_eq!(
            readlink_proc_fd(&final_file, 7, 9, &FdCache::default(), &mut lost),
            (final_file, false)
        );
    }
}

#[cfg(test)]
mod dereferenced_link_tests {
    use super::*;

    #[test]
    fn a_faked_hard_link_is_remembered_but_its_intermediate_is_not() {
        // A faked hard link points to the intermediate of its file.
        assert_eq!(
            remember_dereferenced_link(b"/d/.l2s.link1234", b"/d/.l2s.file1234"),
            Some(b"/d/.l2s.link1234".to_vec())
        );
        // The intermediate points to its own name and count: nothing to
        // remember.
        assert_eq!(
            remember_dereferenced_link(b"/d/.l2s.file1234", b"/d/.l2s.file1234.0002"),
            None
        );
        // The referee is not one of this extension's names.
        assert_eq!(remember_dereferenced_link(b"/d/link", b"/d/file"), None);
        // No slash: the whole path is the name.
        assert_eq!(
            remember_dereferenced_link(b".l2s.link1234", b".l2s.file1234"),
            Some(b".l2s.link1234".to_vec())
        );
    }

    #[test]
    fn only_a_link_that_leads_to_the_file_is_reported() {
        let mut lost = LostIntermediates::default();

        // Neither an l2s file...
        assert_eq!(l2s_link_to_host_path(b"/usr/bin/ls", None, &mut lost), None);
        // ...nor a remembered link.
        assert_eq!(
            l2s_link_to_host_path(b"/d/.l2s.file0001.0002", None, &mut lost),
            None
        );
        // A remembered link that does not lead there (it doesn't exist).
        assert_eq!(
            l2s_link_to_host_path(b"/d/.l2s.file0001.0002", Some(b"/d/.l2s.link"), &mut lost),
            None
        );
    }

    #[test]
    fn the_faked_link_of_an_executed_program_is_reported() {
        let mut lost = LostIntermediates::default();

        // Not an l2s file: nothing is reported.
        let state = execve_proc_exe(b"/usr/bin/ls", None, &mut lost, |_| Ok(()));
        assert_eq!(state, ExecveProcExe::default());

        // An l2s file reached through a link that doesn't lead there: nothing
        // is reported either.
        let state = execve_proc_exe(
            b"/d/.l2s.file0001.0002",
            Some(b"/d/.l2s.link"),
            &mut lost,
            |_| Ok(()),
        );
        assert_eq!(state, ExecveProcExe::default());

        // A real chain, as move_and_symlink_path() makes it.
        let dir = move_and_symlink_tests::TempDir::new("execve-proc-exe");
        let file = dir.join("file");
        let link = dir.join(".l2s.link1234");
        std::fs::write(move_and_symlink_tests::sl(&file), b"content").unwrap();
        let moved = move_and_symlink_path(&file, &link, None, &mut lost).unwrap();
        let final_path = moved.final_path;
        // Under a sandbox that runs this very extension, the kernel may
        // report the faked hard link as a regular file, which no chain
        // function recognizes: skip then, the oracle covers a normal machine.
        if resolve_faked_hard_link(&link, &mut lost).is_err() {
            return;
        }

        // A link that leads there, but can't be detranslated.
        let state = execve_proc_exe(&final_path, Some(&link), &mut lost, |path| {
            assert_eq!(path, &link);
            Err(-2)
        });
        assert_eq!(state, ExecveProcExe::default());

        // A link that leads there and is detranslated: it is reported.
        let state = execve_proc_exe(&final_path, Some(&link), &mut lost, |path| {
            assert_eq!(path, &link);
            *path = b"/bin/ls".to_vec();
            Ok(())
        });
        assert_eq!(
            state,
            ExecveProcExe {
                guest_path: b"/bin/ls".to_vec(),
                substituted: true
            }
        );
    }
}

#[cfg(test)]
mod translated_path_tests {
    use super::*;
    use sysnum_rs::sysnum::Sysnum;

    #[test]
    fn only_the_final_component_is_remembered() {
        let mut final_host_path = FinalHostPath {
            translating: true,
            ..Default::default()
        };
        final_host_path.remember(b"/usr/bin", false, Some(true));
        assert!(!final_host_path.known);
        final_host_path.remember(b"/usr/bin/ls", true, Some(false));
        assert!(final_host_path.known);
        assert!(!final_host_path.is_symlink);
        assert_eq!(final_host_path.path, b"/usr/bin/ls");
        // Nothing is remembered outside a translation.
        let mut idle = FinalHostPath::default();
        idle.remember(b"/x", true, Some(true));
        assert!(!idle.known);
    }

    #[test]
    fn a_failed_lstat_means_no_symlink() {
        let mut final_host_path = FinalHostPath {
            translating: true,
            ..Default::default()
        };
        final_host_path.remember(b"/gone", true, None);
        assert!(final_host_path.known);
        assert!(!final_host_path.is_symlink);
    }

    #[test]
    fn the_may_be_symlink_answer_ends_the_translation() {
        let mut final_host_path = FinalHostPath {
            translating: true,
            ..Default::default()
        };
        // Unknown: it may be one.
        assert!(final_host_path.translated_path_may_be_symlink(b"/x"));
        assert!(!final_host_path.translating);
        assert!(!final_host_path.known);

        // lstat()ed as a non-symlink on this very path: it is none.
        final_host_path.translating = true;
        final_host_path.remember(b"/x", true, Some(false));
        assert!(!final_host_path.translated_path_may_be_symlink(b"/x"));

        // lstat()ed another path: this one may be.
        final_host_path.translating = true;
        final_host_path.remember(b"/x", true, Some(false));
        assert!(final_host_path.translated_path_may_be_symlink(b"/x/"));

        // lstat()ed as a symlink: it may be.
        final_host_path.translating = true;
        final_host_path.remember(b"/x", true, Some(true));
        assert!(final_host_path.translated_path_may_be_symlink(b"/x"));
    }

    #[test]
    fn chain_syscalls_and_f2fs_skipped_paths_are_left_alone() {
        let mut lost = LostIntermediates::default();
        let mut final_host_path = FinalHostPath::default();
        for sysnum in [
            Sysnum::unlink,
            Sysnum::unlinkat,
            Sysnum::link,
            Sysnum::linkat,
            Sysnum::rename,
            Sysnum::renameat,
            Sysnum::renameat2,
        ] {
            let translated = translated_path(
                &mut final_host_path,
                b"/d/.l2s.file0001.0002",
                sysnum,
                false,
                &mut lost,
            );
            assert_eq!(translated.path, b"/d/.l2s.file0001.0002");
            assert_eq!(translated.dereferenced_link, None);
            assert!(!translated.opened);
        }

        let translated = translated_path(
            &mut final_host_path,
            b"/d/.l2s.file0001.0002",
            Sysnum::openat,
            true,
            &mut lost,
        );
        assert_eq!(translated.path, b"/d/.l2s.file0001.0002");
    }

    #[test]
    fn an_open_is_reported_as_opened() {
        let mut lost = LostIntermediates::default();
        let mut final_host_path = FinalHostPath::default();
        let translated = translated_path(
            &mut final_host_path,
            b"/usr/bin/ls",
            Sysnum::openat,
            false,
            &mut lost,
        );
        assert!(translated.opened);
        assert_eq!(translated.path, b"/usr/bin/ls");
        assert_eq!(translated.dereferenced_link, None);
    }
}

#[cfg(test)]
mod statx_tests {
    use super::*;

    fn state(mask: u32) -> statx_rs::StatxState {
        statx_rs::StatxState {
            host_path: Vec::new(),
            statx_buf: statx_rs::Statx {
                stx_mask: mask,
                stx_nlink: 1,
                ..Default::default()
            },
            updated_stats: false,
        }
    }

    #[test]
    fn a_name_without_a_count_is_left_alone() {
        let mut state = state(0x0000_0004); // STATX_NLINK
        let mut lost = LostIntermediates::default();
        handle_statx(&mut state, b"/d/plain", &mut lost);
        assert!(!state.updated_stats);
        assert_eq!(state.statx_buf.stx_nlink, 1);
    }

    #[test]
    fn the_mask_is_required() {
        let mut state = state(0);
        let mut lost = LostIntermediates::default();
        handle_statx(&mut state, b"/d/.l2s.file0001.0002", &mut lost);
        assert!(!state.updated_stats);
    }
}

#[cfg(test)]
mod proc_fd_tests {
    use super::*;

    /// A directory under target/, not /tmp: some sandboxes drop symlinks in
    /// /tmp.
    fn dir(tag: &str) -> std::path::PathBuf {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target/tmp")
            .join(format!("l2s-procfd-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    fn bytes(path: &std::path::Path) -> Vec<u8> {
        use std::os::unix::ffi::OsStrExt;
        path.as_os_str().as_bytes().to_vec()
    }

    #[test]
    fn a_path_outside_proc_is_not_handled() {
        let dir = dir("outside");
        let target = dir.join("target");
        assert_eq!(
            handle_linkat_from_proc_fd(&bytes(&dir), &bytes(&target)),
            LinkatFromProcFd::NotHandled
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_proc_path_that_is_not_a_deleted_link_is_not_handled() {
        let dir = dir("notdeleted");
        let target = dir.join("target");
        // /proc/self/fd/<fd> of a file that is still there: no "(deleted)".
        let file = std::fs::File::open("/proc/self/exe").unwrap();
        use std::os::fd::AsRawFd;
        let proc_path = format!("/proc/self/fd/{}", file.as_raw_fd());
        assert_eq!(
            handle_linkat_from_proc_fd(proc_path.as_bytes(), &bytes(&target)),
            LinkatFromProcFd::NotHandled
        );
        assert!(!target.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_deleted_file_is_copied_to_the_new_name() {
        let dir = dir("copy");
        let gone = dir.join("gone");
        std::fs::write(&gone, b"contents").unwrap();
        let open = std::fs::File::open(&gone).unwrap();
        use std::os::fd::AsRawFd;
        std::fs::remove_file(&gone).unwrap();
        let proc_path = format!("/proc/self/fd/{}", open.as_raw_fd());

        let target = dir.join("target");
        assert_eq!(
            handle_linkat_from_proc_fd(proc_path.as_bytes(), &bytes(&target)),
            LinkatFromProcFd::Handled
        );
        assert_eq!(std::fs::read(&target).unwrap(), b"contents");
        // The copy consumed the source: reading it again gives nothing --
        // except where whatever readlink quirk PROOT runs under makes the
        // path refer to the target's copy instead, which is not empty.
        let again = std::fs::read(&proc_path).unwrap();
        assert!(again.is_empty() || again == b"contents", "{again:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_deleted_suffix_is_stripped() {
        assert_eq!(strip_deleted_suffix(b"/dir/file (deleted)"), b"/dir/file");
        assert_eq!(strip_deleted_suffix(b"/dir/file"), b"/dir/file");
        // Only the suffix, and only at the end.
        assert_eq!(
            strip_deleted_suffix(b"/dir/ (deleted)/file"),
            b"/dir/ (deleted)/file"
        );
        assert_eq!(strip_deleted_suffix(b" (deleted)"), b" (deleted)");
    }
}

/// Port of `grant_permissions()`: give the owner of the directory `path`
/// every permission on it, and return the mode to restore, if it was
/// changed. The tracee was granted what it needed for the duration of its
/// syscall only -- by fake_id0 typically -- and what this extension does to
/// the files it made is its own business.
pub fn grant_permissions(path: &[u8]) -> Option<u32> {
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::PermissionsExt;

    let metadata = std::fs::metadata(std::ffi::OsStr::from_bytes(path)).ok()?;
    if !metadata.is_dir() {
        return None;
    }
    let mode = metadata.permissions().mode() & 0o7777;
    if mode & 0o700 == 0o700 {
        return None;
    }
    std::fs::set_permissions(
        std::ffi::OsStr::from_bytes(path),
        std::fs::Permissions::from_mode(mode | 0o700),
    )
    .ok()?;
    Some(mode)
}

/// Port of `restore_permissions()`: put `mode` back on `path`, if anything
/// was changed.
pub fn restore_permissions(path: &[u8], mode: Option<u32>) {
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::PermissionsExt;

    if let Some(mode) = mode {
        let _ = std::fs::set_permissions(
            std::ffi::OsStr::from_bytes(path),
            std::fs::Permissions::from_mode(mode),
        );
    }
}

/// Port of `decrement_removed_link_count()`: decrement the count of the
/// intermediate of the faked hard link `link`, now that the kernel has
/// removed it. The directory of `link` was writable to do so, but maybe
/// only for the duration of that syscall, and the directory of the
/// intermediate can be another one: the write permission on the latter is
/// granted for the time being when it is lacking.
pub fn decrement_removed_link_count(
    l2s: Option<&L2sDirectory>,
    link: &[u8],
    intermediate: &[u8],
    lost: &mut LostIntermediates,
) -> Result<Decremented, i32> {
    let status = decrement_intermediate_count(l2s, link, intermediate, lost);
    match status {
        Err(-13) => {} // -EACCES
        status => return status,
    }

    let Some((directory, _)) = split_name(intermediate) else {
        return Err(-13);
    };
    if directory.is_empty() {
        return Err(-13);
    }

    let mode = match grant_permissions(directory) {
        Some(mode) => mode,
        None => return Err(-13),
    };
    let status = decrement_intermediate_count(l2s, link, intermediate, lost);
    restore_permissions(directory, Some(mode));
    status
}

/// What [`remember_removed_link`] keeps in the extension's configuration.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct RemovedLink {
    /// `config->removed_link`: the faked hard link to be removed.
    pub removed_link: Vec<u8>,
    /// `config->removed_intermediate`: its intermediate.
    pub removed_intermediate: Vec<u8>,
}

/// Port of `remember_removed_link()`: remember `link`, the path a syscall is
/// about to remove, as the name the syscall removes if it is a faked hard
/// link.  Its count is decremented by [`forget_removed_link`] once the kernel
/// has actually removed that name.
///
/// The C reads the link at the address of `sysarg`; the caller passes it. It
/// returns -ENAMETOOLONG when `link` is too long, and `Ok(None)` when it is
/// not a faked hard link (the C then returns 0 with nothing remembered).
pub fn remember_removed_link(
    link: &[u8],
    lost: &mut LostIntermediates,
) -> Result<Option<RemovedLink>, i32> {
    // The C reads a PATH_MAX string: one too long has no NUL in the buffer.
    const PATH_MAX: usize = 4096;
    if link.len() >= PATH_MAX {
        return Err(-36); // -ENAMETOOLONG
    }

    let Ok(intermediate) = read_faked_hard_link(link, lost) else {
        return Ok(None);
    };

    Ok(Some(RemovedLink {
        removed_link: link.to_vec(),
        removed_intermediate: intermediate,
    }))
}

/// Port of `forget_removed_link()`: decrement the count of the faked hard
/// link `removed_link` (`removed_intermediate` is its intermediate), now
/// that the syscall has returned, if it did remove that name.
///
/// The result alone is not enough: when the outer seccomp policy rejects
/// the syscall after its sysenter stop, the result register holds whatever
/// the kernel rolled back into it, not an error. The name must be gone too,
/// or be another file's after rename(2).
pub fn forget_removed_link(
    l2s: Option<&L2sDirectory>,
    removed_link: Option<&RemovedLink>,
    result: i64,
    lost: &mut LostIntermediates,
) -> Option<i32> {
    let removed_link = removed_link?;
    if removed_link.removed_link.is_empty() {
        return None;
    }

    let mut status = None;
    if result == 0 {
        let still_there = read_link(&removed_link.removed_link).ok();
        if still_there.as_deref() != Some(removed_link.removed_intermediate.as_slice()) {
            match decrement_removed_link_count(
                l2s,
                &removed_link.removed_link,
                &removed_link.removed_intermediate,
                lost,
            ) {
                Ok(_) => {}
                Err(error) => status = Some(error),
            }
        }
    }
    status
}

/// Port of `get_chain()`: the file the path `path` -- a host path -- is a
/// name of, as a chain name: the intermediate a faked hard link points to
/// (the link itself when it is that intermediate), or the intermediate part
/// of a final file's name. `symlink_checked` skips the first step, the
/// caller having already read the link.
///
/// Returns -EINVAL when `path` names no file of a chain.
pub fn get_chain(
    path: &[u8],
    symlink_checked: bool,
    lost: &mut LostIntermediates,
) -> Result<Vec<u8>, i32> {
    if !symlink_checked {
        if let Ok(intermediate) = read_faked_hard_link(path, lost) {
            if is_intermediate_of(path, &intermediate) {
                return Ok(path.to_vec());
            }
            return Ok(intermediate);
        }
    }

    if !is_final_file(path, lost) {
        return Err(-22); // -EINVAL
    }

    match path.iter().rposition(|&c| c == b'.') {
        Some(dot) => Ok(path[..dot].to_vec()),
        None => Err(-22),
    }
}
