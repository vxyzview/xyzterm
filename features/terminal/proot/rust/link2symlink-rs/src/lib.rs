//! Pure helpers of proot's link2symlink extension (`extension/link2symlink/link2symlink.c`).
//!
//! The extension itself is glued to `Tracee`/`Extension` state, so the whole
//! callback stays in C; these are the string helpers it uses, ported one by one
//! and checked against the real C code by a C oracle harness
//! (`tests/` documents the cases).

/// The `.l2s.` infix of every name this extension makes (PREFIX in
/// link2symlink.c; the app build does not define USERLAND).
pub const PREFIX: &[u8] = b".l2s.";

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
/// The C also consults the l2s directory descriptor (`PROOT_L2S_DIR`) to leave
/// chains kept there alone; that check is not ported, so pass `lost` from the
/// same table for the whole run, or a moved chain gets re-searched each time.
pub fn repair_chain_link(path: &[u8], target: &[u8], lost: &mut LostIntermediates) -> Vec<u8> {
    use std::os::unix::ffi::OsStrExt;

    let Some((_, name)) = split_name(target) else {
        return target.to_vec();
    };
    if !name.starts_with(PREFIX) {
        return target.to_vec();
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
        find_moved_final(target, target)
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
    Ok(repair_chain_link(path, &target, lost))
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
        let Some(value) = std::env::var_os("PROOT_L2S_DIR") else {
            return Ok(None);
        };
        use std::os::unix::ffi::OsStrExt;
        let mut path = value.as_bytes().to_vec();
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
