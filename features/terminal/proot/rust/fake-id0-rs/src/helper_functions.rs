//! Port of `extension/fake_id0/helper_functions.c`: the meta files
//! (`<dir>/.proot-meta-file.<name>` holding an octal mode and the owner/group
//! ids), the permission checks that read them, and the path helpers the
//! handlers share.

use crate::{
    as_int, c_string, errno, peek_uint32, Config, Host, Reg, RegVersion, Tracee, PATH_MAX,
    SYSARG_RESULT,
};

/// `META_TAG` (`helper_functions.h`): the meta file of `<dir>/<name>` is
/// `<dir>/` META_TAG `<name>`.
pub const META_TAG: &[u8] = b".proot-meta-file.";

/// `OWNER_PERMS`: the owner's permission digit.
pub const OWNER_PERMS: i32 = 0;
/// `GROUP_PERMS`: the group's permission digit.
pub const GROUP_PERMS: i32 = 1;
/// `OTHER_PERMS`: the other's permission digit.
pub const OTHER_PERMS: i32 = 2;

/// `AT_FDCWD` (`fcntl.h`).
pub const AT_FDCWD: i32 = -100;

/// `dtoo(n)`: a decimal number to its octal-looking representation, used to
/// store a mode readably (`0o644` is stored as `644`).
pub fn dtoo(n: i32) -> i32 {
    let mut n = n;
    let mut i = 1i32;
    let mut octal = 0i32;
    while n != 0 {
        let rem = n % 8;
        n /= 8;
        octal = octal.wrapping_add(rem.wrapping_mul(i));
        i = i.wrapping_mul(10);
    }
    octal
}

/// `otod(n)`: the inverse of [`dtoo`], the stored digits read as octal.
pub fn otod(n: i32) -> i32 {
    let mut n = n;
    let mut decimal = 0i32;
    let mut i = 0u32;
    while n != 0 {
        let mut pow = 1i32;
        for _ in 0..i {
            pow = pow.wrapping_mul(8);
        }
        let rem = n % 10;
        n /= 10;
        decimal = decimal.wrapping_add(rem.wrapping_mul(pow));
        i += 1;
    }
    decimal
}

/// `path_exists(path)`: `access(2)`'s answer, 0 when the path exists and -1
/// otherwise.
pub fn path_exists(host: &mut dyn Host, path: &[u8]) -> i32 {
    if host.path_exists(path) {
        0
    } else {
        -1
    }
}

/// `get_host_uid()`: the real uid of PRoot, which owns the files the tracees
/// create. The C caches it; the host answers it.
pub fn get_host_uid(host: &dyn Host) -> u32 {
    host.getuid()
}

/// `get_host_gid()`: the real gid of PRoot.
pub fn get_host_gid(host: &dyn Host) -> u32 {
    host.getgid()
}

/// `get_fd_path(tracee, path, fd_sysarg, version)`: the path a descriptor
/// argument stands for. `IGNORE_SYSARG` is the guest root, `AT_FDCWD` the
/// working directory, and another descriptor the file it is open on.
///
/// Returns the C's status (1 when the path doesn't belong to the guestfs,
/// -errno on error) and the path.
pub fn get_fd_path(tracee: &mut dyn Tracee, fd_sysarg: Reg, version: RegVersion) -> (i32, Vec<u8>) {
    let mut path = Vec::new();

    if fd_sysarg != crate::IGNORE_SYSARG {
        let fd = tracee.peek_reg(version, fd_sysarg);
        // AT_CWD translates to -100, so replace it with a canonicalized
        // version.
        if as_int(fd) == AT_FDCWD {
            match tracee.getcwd() {
                Ok(cwd) => path = c_string(&cwd).to_vec(),
                Err(status) => return (status, path),
            }
        } else {
            // See read_sysarg_path for an explanation of the use of
            // MODIFIED.
            match tracee.readlink_proc_pid_fd(tracee.pid(), fd as i32) {
                Ok(target) => path = c_string(&target).to_vec(),
                Err(status) => return (status, path),
            }
        }
    } else {
        // The root of the guestfs is the relative path of __at calls with
        // no descriptor.
        match tracee.translate_path(AT_FDCWD, b"/", true) {
            Ok(translated) => path = c_string(&translated).to_vec(),
            // The C ignores translate_path()'s status; the guest root is
            // what it meant to translate.
            Err(_) => path = b"/".to_vec(),
        }
    }

    // If a path does not belong to the guestfs, a handler either exits with
    // 0 or sets the syscall to void (in the case of chmod and chown).
    if !tracee.belongs_to_guestfs(&path) {
        return (1, path);
    }

    (0, path)
}

/// `resolve_proc_fd_path(tracee, path)`: a path through
/// `/proc/<pid>/fd/<n>`, or `/proc/self/fd/<n>` (the tracee's), stands for the
/// file that descriptor is open on, whose meta file isn't under /proc.
/// Replaces `path` with that file's and returns 0, or 1 if it isn't in the
/// guestfs; returns -1 for any other path.
pub fn resolve_proc_fd_path(tracee: &mut dyn Tracee, path: &mut Vec<u8>) -> i32 {
    let text = c_string(path);
    let (pid, fd) = if let Some(fd) = self_fd(text) {
        (tracee.pid(), fd)
    } else {
        match proc_pid_fd(text) {
            Some((pid, fd)) => (pid, fd),
            None => return -1,
        }
    };

    let target = match tracee.readlink_proc_pid_fd(pid, fd) {
        Ok(target) => target,
        Err(_) => return -1,
    };
    if target.first() != Some(&b'/') {
        return -1;
    }
    *path = c_string(&target).to_vec();
    if tracee.belongs_to_guestfs(path) {
        0
    } else {
        1
    }
}

/// `sscanf(path, "/proc/self/fd/%lu%n", &fd, &end) == 1 && end > 0 &&
/// path[end] == '\0'`: the descriptor of a self fd path.
fn self_fd(path: &[u8]) -> Option<i32> {
    let rest = path.strip_prefix(b"/proc/self/fd/")?;
    let (fd, end) = parse_ulong(rest)?;
    (end == rest.len()).then_some(fd as i32)
}

/// `sscanf(path, "/proc/%lu/fd/%lu%n", &pid, &fd, &end) == 2 && end > 0 &&
/// path[end] == '\0'`: the (pid, descriptor) of a proc fd path.
fn proc_pid_fd(path: &[u8]) -> Option<(i32, i32)> {
    let rest = path.strip_prefix(b"/proc/")?;
    let (pid, end) = parse_ulong(rest)?;
    let rest = rest[end..].strip_prefix(b"/fd/")?;
    let (fd, end) = parse_ulong(rest)?;
    if end != rest.len() {
        return None;
    }
    Some((pid as i32, fd as i32))
}

/// The `%lu` conversion of `sscanf()`: optional blanks, an optional sign and
/// decimal digits; returns the value and the number of bytes read.
fn parse_ulong(bytes: &[u8]) -> Option<(u64, usize)> {
    let mut at = 0;
    while bytes.get(at).is_some_and(u8::is_ascii_whitespace) {
        at += 1;
    }
    let negative = match bytes.get(at) {
        Some(b'-') => {
            at += 1;
            true
        }
        Some(b'+') => {
            at += 1;
            false
        }
        _ => false,
    };
    let start = at;
    let mut value: u64 = 0;
    while let Some(digit) = bytes.get(at).filter(|byte| byte.is_ascii_digit()) {
        value = value.wrapping_mul(10).wrapping_add(u64::from(digit - b'0'));
        at += 1;
    }
    if at == start {
        return None;
    }
    Some((
        if negative {
            value.wrapping_neg()
        } else {
            value
        },
        at,
    ))
}

/// `read_sysarg_path(tracee, path, path_sysarg, version)`: the path a syscall
/// argument points to.
///
/// CURRENT is already canonicalized; MODIFIED is used for exit calls because
/// on ARM the result of a syscall is in SYSARG_1; ORIGINAL is necessary for
/// execve(2) because of the modifications PRoot makes to the executable path.
///
/// Returns the C's status (1 when the path doesn't belong to the guestfs,
/// -errno on error) and the path.
pub fn read_sysarg_path(
    tracee: &mut dyn Tracee,
    path_sysarg: Reg,
    version: RegVersion,
) -> (i32, Vec<u8>) {
    let mut path = Vec::new();

    let size = match version {
        RegVersion::Modified | RegVersion::Current => {
            let address = tracee.peek_reg(version, path_sysarg);
            match tracee.read_string(address, PATH_MAX) {
                Ok(string) => {
                    path = c_string(&string).to_vec();
                    string.len() as i32
                }
                Err(status) => return (status, path),
            }
        }
        RegVersion::Original => {
            let address = tracee.peek_reg(version, path_sysarg);
            let original = match tracee.read_string(address, PATH_MAX) {
                Ok(string) => string,
                Err(status) => return (status, path),
            };
            let size = original.len() as i32;
            // The C ignores translate_path()'s status here.
            if let Ok(translated) = tracee.translate_path(AT_FDCWD, &original, true) {
                path = c_string(&translated).to_vec();
            }
            size
        }
    };

    if size < 0 {
        return (size, path);
    }
    if size as usize >= PATH_MAX {
        return (-errno::ENAMETOOLONG, path);
    }

    // If a path does not belong to the guestfs, a handler either exits with
    // 0 or sets the syscall to void (in the case of chmod and chown). This is
    // only checked if the path actually exists: some package installations
    // fail otherwise, as they try to create symlinks with null targets.
    if !path.is_empty() && !tracee.belongs_to_guestfs(&path) {
        return (1, path);
    }

    (0, path)
}

/// `get_name(path)`: the final component of a path.
pub fn get_name(path: &[u8]) -> &[u8] {
    match path.iter().rposition(|&byte| byte == b'/') {
        Some(at) => &path[at + 1..],
        None => path,
    }
}

/// What a meta file records: (mode, owner, group), as `read_meta_file()`.
pub type MetaEntry = (u32, u32, u32);

/// `read_meta_file(path, mode, owner, group, config)`: the mode, owner and
/// group of a meta file. A missing meta file is permissive: the emulated
/// effective ids and mode 0o755.
///
/// The C's `fscanf()` leaves a field it couldn't read untouched; here a
/// missing field is 0.
pub fn read_meta_file(host: &mut dyn Host, path: &[u8], config: &Config) -> MetaEntry {
    let content = match host.read_file(path) {
        Ok(content) => content,
        Err(_) => {
            // If the metafile doesn't exist, allow overly permissive
            // behavior.
            return (otod(755) as u32, config.euid, config.egid);
        }
    };

    let text = String::from_utf8_lossy(&content);
    let mut fields = text.split_whitespace();
    let mode = fields
        .next()
        .and_then(|field| field.parse::<i32>().ok())
        .map(|mode| otod(mode) as u32)
        .unwrap_or(0);
    // The C scans them with %d into a uid_t/gid_t: "-1" is (uid_t) -1.
    let owner = fields
        .next()
        .and_then(|field| field.parse::<i32>().ok())
        .unwrap_or(0) as u32;
    let group = fields
        .next()
        .and_then(|field| field.parse::<i32>().ok())
        .unwrap_or(0) as u32;
    (mode, owner, group)
}

/// `write_meta_file(path, mode, owner, group, is_creat, config)`: record
/// them in the meta file. When `is_creat`, the umask applies, as it would to
/// a real creation. Returns -1 when the file can't be written, 0 otherwise.
pub fn write_meta_file(
    host: &mut dyn Host,
    path: &[u8],
    mode: u32,
    owner: u32,
    group: u32,
    is_creat: bool,
    config: &Config,
) -> i32 {
    // In syscalls that can't create a file (chmod, for example), the umask
    // isn't used in determining the permissions of the file.
    let mode = if is_creat {
        mode & !config.umask & 0o777
    } else {
        mode
    };
    // %d of a mode_t/uid_t: an id above 2^31 is written negative.
    let content = format!(
        "{}\n{}\n{}\n",
        dtoo(mode as i32),
        owner as i32,
        group as i32
    );
    match host.write_file(path, content.as_bytes()) {
        Ok(()) => 0,
        Err(_) => -1,
    }
}

/// `get_permissions(meta_path, config, uses_real)`: the permission digit the
/// meta file gives the emulated uid/gid -- the real ids when `uses_real`,
/// the effective ones otherwise -- keeping the C's quirk that root always
/// gets RW.
pub fn get_permissions(
    host: &mut dyn Host,
    meta_path: &[u8],
    config: &Config,
    uses_real: bool,
) -> i32 {
    let (mode, owner, group) = read_meta_file(host, meta_path, config);

    let emulated_uid = if uses_real { config.ruid } else { config.euid };
    // The C's dangling else: the group is always the effective one.
    let emulated_gid = config.egid;

    let perms = if emulated_uid == owner || emulated_uid == 0 {
        OWNER_PERMS
    } else if emulated_gid == group {
        GROUP_PERMS
    } else {
        OTHER_PERMS
    };

    let mut omode = dtoo(mode as i32);
    match perms {
        OWNER_PERMS => {
            omode /= 10;
            omode /= 10;
            omode %= 10;
        }
        GROUP_PERMS => {
            omode /= 10;
            omode %= 10;
        }
        _ => omode %= 10,
    }

    // Root always has RW permissions for every file. Has weird interactions
    // with sudo v su, eg. su can echo into a file with perms of 400 but sudo
    // cannot.
    if emulated_uid == 0 {
        omode |= 6;
    }
    omode
}

/// `check_dir_perms(tracee, type, path, rel_path, config)`: check the
/// permissions of every directory of `path`, up to `rel_path`. 'r' checks
/// only execute permission, 'w' also write permission on the parent of the
/// file. The check uses guest paths only.
pub fn check_dir_perms(
    tracee: &mut dyn Tracee,
    host: &mut dyn Host,
    r#type: u8,
    path: &[u8],
    rel_path: &[u8],
    config: &Config,
) -> i32 {
    let x = 1;
    let w = 2;

    let mut shorten_path = Vec::new();
    get_dir_path(path, &mut shorten_path);
    let meta_path = match get_meta_path(&shorten_path) {
        Ok(meta_path) => meta_path,
        Err(status) => return status,
    };

    let perms = get_permissions(host, &meta_path, config, false);

    if r#type == b'w' && (perms & w) != w {
        return -errno::EACCES;
    }
    if r#type == b'r' && (perms & x) != x {
        return -errno::EACCES;
    }

    while shorten_path != rel_path && rel_path.len() < shorten_path.len() {
        let mut parent = Vec::new();
        get_dir_path(&shorten_path, &mut parent);
        shorten_path = parent;
        if !tracee.belongs_to_guestfs(&shorten_path) {
            break;
        }

        let meta_path = match get_meta_path(&shorten_path) {
            Ok(meta_path) => meta_path,
            Err(status) => return status,
        };
        let perms = get_permissions(host, &meta_path, config, false);
        if (perms & x) != x {
            return -errno::EACCES;
        }
    }

    0
}

/// `get_dir_path(path, dir_path)`: a path without its final component.
pub fn get_dir_path(path: &[u8], dir_path: &mut Vec<u8>) -> i32 {
    *dir_path = path.to_vec();
    let mut offset = dir_path.len() as isize - 1;
    if offset > 0 {
        let at = |offset: isize| offset as usize;
        // Skip trailing path separators.
        while offset > 1 && dir_path[at(offset)] == b'/' {
            offset -= 1;
        }
        // Search for the previous path separator.
        while offset > 1 && dir_path[at(offset)] != b'/' {
            offset -= 1;
        }
        // Cut the end of the string before the last component.
        dir_path.truncate(at(offset));
    }
    0
}

/// `get_meta_path(orig_path, meta_path)`: `orig_path` with META_TAG added to
/// its final component (`<dir>/.proot-meta-file.<name>`), or -ENAMETOOLONG.
pub fn get_meta_path(orig_path: &[u8]) -> Result<Vec<u8>, i32> {
    // "dir/" names "dir", not an empty name inside its parent.
    let mut length = orig_path.len();
    if length >= PATH_MAX {
        return Err(-errno::ENAMETOOLONG);
    }
    let mut trimmed = orig_path.to_vec();
    while length > 1 && trimmed[length - 1] == b'/' {
        length -= 1;
        trimmed.truncate(length);
    }

    // Separate the final component from the path.
    let mut meta_path = Vec::new();
    get_dir_path(&trimmed, &mut meta_path);
    let filename = get_name(&trimmed);

    // Add a / between the final component and the rest of the path.
    if meta_path != b"/" {
        meta_path.push(b'/');
    }

    if meta_path.len() + filename.len() + META_TAG.len() >= PATH_MAX {
        return Err(-errno::ENAMETOOLONG);
    }

    // Insert the meta tag between the path and its final component.
    meta_path.extend_from_slice(META_TAG);
    meta_path.extend_from_slice(filename);
    Ok(meta_path)
}

/// `peek_reg(tracee, version, SYSARG_RESULT)` as the C's `(int)`.
pub fn peek_result(tracee: &mut dyn Tracee, version: RegVersion) -> i32 {
    as_int(tracee.peek_reg(version, SYSARG_RESULT))
}

/// `poke_reg(tracee, SYSARG_RESULT, value)`.
pub fn poke_result(tracee: &mut dyn Tracee, value: u64) {
    tracee.poke_reg(SYSARG_RESULT, value);
}

/// `peek_uint32()` of the tracee's memory, 0 on error (the C keeps errno).
pub fn peek_id(tracee: &mut dyn Tracee, address: u64) -> u32 {
    peek_uint32(tracee, address).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{FakeHost, FakeTracee};
    use crate::{RegVersion, SYSARG_1, SYSARG_3};

    #[test]
    fn dtoo_and_otod_are_inverse_on_modes() {
        assert_eq!(dtoo(0o755), 755);
        assert_eq!(otod(755), 0o755);
        assert_eq!(dtoo(0o644), 644);
        assert_eq!(otod(644), 0o644);
        assert_eq!(dtoo(0), 0);
        assert_eq!(otod(0), 0);
        for mode in [0o7777, 0o4755, 0o2750, 0o700, 0o007] {
            assert_eq!(otod(dtoo(mode)), mode);
        }
    }

    #[test]
    fn get_name_is_the_final_component() {
        assert_eq!(get_name(b"/a/b/c"), b"c");
        assert_eq!(get_name(b"/a/b/"), b"");
        assert_eq!(get_name(b"name"), b"name");
        assert_eq!(get_name(b"/"), b"");
    }

    #[test]
    fn get_dir_path_drops_the_final_component() {
        let mut path = Vec::new();
        get_dir_path(b"/a/b", &mut path);
        assert_eq!(path, b"/a");
        get_dir_path(b"/a", &mut path);
        assert_eq!(path, b"/");
        get_dir_path(b"/", &mut path);
        assert_eq!(path, b"/");
        // A single component is kept, as strcpy() leaves it.
        get_dir_path(b"a", &mut path);
        assert_eq!(path, b"a");
        // Trailing separators are skipped.
        get_dir_path(b"/a/b///", &mut path);
        assert_eq!(path, b"/a");
    }

    #[test]
    fn get_meta_path_inserts_the_tag() {
        assert_eq!(get_meta_path(b"/a/b").unwrap(), b"/a/.proot-meta-file.b");
        assert_eq!(get_meta_path(b"/b").unwrap(), b"/.proot-meta-file.b");
        // "dir/" names "dir".
        assert_eq!(get_meta_path(b"/a/b/").unwrap(), b"/a/.proot-meta-file.b");
        // The empty path has no final component.
        assert_eq!(get_meta_path(b"").unwrap(), b"/.proot-meta-file.");
    }

    #[test]
    fn get_meta_path_refuses_too_long_paths() {
        let long = vec![b'a'; PATH_MAX];
        assert_eq!(get_meta_path(&long), Err(-errno::ENAMETOOLONG));
        // The tag itself is what overflows here.
        let nearly = vec![b'a'; PATH_MAX - META_TAG.len()];
        assert_eq!(get_meta_path(&nearly), Err(-errno::ENAMETOOLONG));
    }

    #[test]
    fn a_missing_meta_file_is_permissive() {
        let mut host = FakeHost::new();
        let config = Config {
            euid: 42,
            egid: 43,
            ..Config::default()
        };
        assert_eq!(
            read_meta_file(&mut host, b"/missing", &config),
            (0o755, 42, 43)
        );
    }

    #[test]
    fn a_meta_file_round_trips_through_write_and_read() {
        let mut host = FakeHost::new();
        let config = Config::default();
        assert_eq!(
            write_meta_file(&mut host, b"/meta", 0o644, 1000, 1001, false, &config),
            0
        );
        assert_eq!(
            read_meta_file(&mut host, b"/meta", &config),
            (0o644, 1000, 1001)
        );
        // The C's format: the mode as octal digits, then the ids, decimal.
        assert_eq!(host.files[b"/meta".as_slice()], b"644\n1000\n1001\n");
    }

    #[test]
    fn write_meta_file_applies_the_umask_on_creation() {
        let mut host = FakeHost::new();
        let config = Config {
            umask: 0o022,
            ..Config::default()
        };
        assert_eq!(
            write_meta_file(&mut host, b"/meta", 0o777, 0, 0, true, &config),
            0
        );
        assert_eq!(read_meta_file(&mut host, b"/meta", &config).0, 0o755);
        // Not on other calls.
        assert_eq!(
            write_meta_file(&mut host, b"/meta", 0o777, 0, 0, false, &config),
            0
        );
        assert_eq!(read_meta_file(&mut host, b"/meta", &config).0, 0o777);
    }

    #[test]
    fn negative_ids_are_stored_as_the_c_prints_them() {
        let mut host = FakeHost::new();
        let config = Config::default();
        write_meta_file(
            &mut host,
            b"/meta",
            0o644,
            u32::MAX,
            u32::MAX,
            false,
            &config,
        );
        assert_eq!(host.files[b"/meta".as_slice()], b"644\n-1\n-1\n");
        assert_eq!(
            read_meta_file(&mut host, b"/meta", &config),
            (0o644, u32::MAX, u32::MAX)
        );
    }

    #[test]
    fn the_owner_permission_digit_is_read_from_a_meta_file() {
        let mut host = FakeHost::new().with_file(b"/meta", b"751\n1000\n1000\n");
        let config = Config {
            euid: 1000,
            egid: 1000,
            ..Config::default()
        };
        assert_eq!(get_permissions(&mut host, b"/meta", &config, false), 7);
    }

    #[test]
    fn the_group_permission_digit_is_read_from_a_meta_file() {
        let mut host = FakeHost::new().with_file(b"/meta", b"751\n1000\n2000\n");
        let config = Config {
            euid: 3000,
            egid: 2000,
            ..Config::default()
        };
        assert_eq!(get_permissions(&mut host, b"/meta", &config, false), 5);
    }

    #[test]
    fn the_other_permission_digit_is_read_from_a_meta_file() {
        let mut host = FakeHost::new().with_file(b"/meta", b"751\n1000\n2000\n");
        let config = Config {
            euid: 3000,
            egid: 3000,
            ..Config::default()
        };
        assert_eq!(get_permissions(&mut host, b"/meta", &config, false), 1);
    }

    #[test]
    fn root_always_gets_read_and_write() {
        let mut host = FakeHost::new().with_file(b"/meta", b"400\n1000\n1000\n");
        let config = Config {
            euid: 0,
            egid: 0,
            ..Config::default()
        };
        // The owner digit 4, then RW forced.
        assert_eq!(get_permissions(&mut host, b"/meta", &config, false), 6);
    }

    #[test]
    fn the_real_ids_are_used_when_asked() {
        let mut host = FakeHost::new().with_file(b"/meta", b"750\n1000\n1000\n");
        let config = Config {
            ruid: 1000,
            euid: 2000,
            egid: 3000,
            ..Config::default()
        };
        assert_eq!(get_permissions(&mut host, b"/meta", &config, true), 7);
        assert_eq!(get_permissions(&mut host, b"/meta", &config, false), 0);
    }

    #[test]
    fn the_group_check_uses_the_effective_gid_even_with_real_ids() {
        // The C's dangling else: emulated_gid is always config->egid.
        let mut host = FakeHost::new().with_file(b"/meta", b"751\n1000\n2000\n");
        let config = Config {
            ruid: 3000,
            rgid: 2000,
            euid: 3000,
            egid: 3000,
            ..Config::default()
        };
        // With the real gid (2000) it would be the group digit 5; the
        // effective one (3000) gives the other digit 1.
        assert_eq!(get_permissions(&mut host, b"/meta", &config, true), 1);
    }

    #[test]
    fn check_dir_perms_walks_up_to_the_relative_path() {
        let mut tracee = FakeTracee::new();
        let mut host = FakeHost::new()
            .with_dir(b"/", &[])
            .with_dir(b"/a", &[])
            .with_file(b"/.proot-meta-file.a", b"755\n0\n0\n");
        let config = Config::default();
        // "/a/b": the parent "/a" must be searchable.
        assert_eq!(
            check_dir_perms(&mut tracee, &mut host, b'r', b"/a/b", b"/", &config),
            0
        );
    }

    #[test]
    fn check_dir_perms_denies_a_missing_execute_bit() {
        let mut tracee = FakeTracee::new();
        let mut host = FakeHost::new().with_file(b"/.proot-meta-file.a", b"644\n0\n0\n");
        let config = Config::default();
        assert_eq!(
            check_dir_perms(&mut tracee, &mut host, b'r', b"/a/b", b"/", &config),
            -errno::EACCES
        );
    }

    #[test]
    fn check_dir_perms_denies_a_missing_write_bit() {
        let mut tracee = FakeTracee::new();
        let mut host = FakeHost::new().with_file(b"/.proot-meta-file.a", b"555\n1000\n0\n");
        let config = Config {
            euid: 1000,
            ..Config::default()
        };
        assert_eq!(
            check_dir_perms(&mut tracee, &mut host, b'w', b"/a/b", b"/", &config),
            -errno::EACCES
        );
    }

    #[test]
    fn check_dir_perms_stops_at_a_path_outside_the_guestfs() {
        let mut tracee = FakeTracee {
            guestfs_prefix: b"/guest".to_vec(),
            ..FakeTracee::new()
        };
        // "/a" exists on the host but not in the guestfs.
        let mut host = FakeHost::new().with_file(b"/.proot-meta-file.a", b"755\n0\n0\n");
        let config = Config::default();
        let status = check_dir_perms(&mut tracee, &mut host, b'r', b"/a/b", b"/", &config);
        assert_eq!(status, 0);
    }

    #[test]
    fn a_fd_path_of_0_is_a_descriptor_not_at_fdcwd() {
        // The C casts the register to a signed int: 0 is a descriptor, not
        // AT_FDCWD (-100).
        let mut tracee = FakeTracee::new().with_current(SYSARG_1, 0);
        tracee.fd_paths.insert(0, b"/dev/null".to_vec());
        let (status, path) = get_fd_path(&mut tracee, SYSARG_1, RegVersion::Current);
        assert_eq!(status, 0);
        assert_eq!(path, b"/dev/null");
    }

    #[test]
    fn at_fdcwd_is_the_working_directory() {
        let mut tracee = FakeTracee::new().with_current(SYSARG_1, AT_FDCWD as i64 as u64);
        let (status, path) = get_fd_path(&mut tracee, SYSARG_1, RegVersion::Current);
        assert_eq!(status, 0);
        assert_eq!(path, b"/guest");
    }

    #[test]
    fn a_fd_path_is_what_the_descriptor_is_open_on() {
        let mut tracee = FakeTracee::new().with_current(SYSARG_1, 7);
        tracee.fd_paths.insert(7, b"/guest/file".to_vec());
        let (status, path) = get_fd_path(&mut tracee, SYSARG_1, RegVersion::Current);
        assert_eq!(status, 0);
        assert_eq!(path, b"/guest/file");
    }

    #[test]
    fn an_unknown_fd_is_an_error() {
        let mut tracee = FakeTracee::new().with_current(SYSARG_1, 9);
        let (status, _) = get_fd_path(&mut tracee, SYSARG_1, RegVersion::Current);
        assert_eq!(status, -errno::EBADF);
    }

    #[test]
    fn an_ignored_fd_is_the_guest_root() {
        let mut tracee = FakeTracee::new();
        let (status, path) = get_fd_path(&mut tracee, crate::IGNORE_SYSARG, RegVersion::Current);
        assert_eq!(status, 0);
        assert_eq!(path, b"/");
    }

    #[test]
    fn a_fd_path_outside_the_guestfs_is_1() {
        let mut tracee = FakeTracee {
            in_guestfs: false,
            ..FakeTracee::new()
        };
        let (status, _) = get_fd_path(&mut tracee, crate::IGNORE_SYSARG, RegVersion::Current);
        assert_eq!(status, 1);
    }

    #[test]
    fn a_sysarg_path_is_read_at_current() {
        let mut tracee = FakeTracee::new()
            .with_current(SYSARG_1, 0x1000)
            .with_memory(0x1000, b"/guest/file\0".to_vec());
        let (status, path) = read_sysarg_path(&mut tracee, SYSARG_1, RegVersion::Current);
        assert_eq!(status, 0);
        assert_eq!(path, b"/guest/file");
    }

    #[test]
    fn a_sysarg_path_is_translated_at_original() {
        let mut tracee = FakeTracee::new()
            .with_original(SYSARG_1, 0x1000)
            .with_memory(0x1000, b"/guest/file\0".to_vec());
        let (status, path) = read_sysarg_path(&mut tracee, SYSARG_1, RegVersion::Original);
        assert_eq!(status, 0);
        // The fake translates identically.
        assert_eq!(path, b"/guest/file");
    }

    #[test]
    fn a_sysarg_path_of_a_path_outside_the_guestfs_is_1() {
        let mut tracee = FakeTracee {
            in_guestfs: false,
            ..FakeTracee::new()
        }
        .with_current(SYSARG_1, 0x1000)
        .with_memory(0x1000, b"/host/file\0".to_vec());
        let (status, _) = read_sysarg_path(&mut tracee, SYSARG_1, RegVersion::Current);
        assert_eq!(status, 1);
    }

    #[test]
    fn an_empty_sysarg_path_is_not_checked() {
        let mut tracee = FakeTracee {
            in_guestfs: false,
            ..FakeTracee::new()
        }
        .with_current(SYSARG_1, 0x1000)
        .with_memory(0x1000, b"\0".to_vec());
        let (status, path) = read_sysarg_path(&mut tracee, SYSARG_1, RegVersion::Current);
        assert_eq!(status, 0);
        assert!(path.is_empty());
    }

    #[test]
    fn an_unreadable_sysarg_path_is_an_error() {
        let mut tracee = FakeTracee::new().with_current(SYSARG_1, 0x2000);
        let (status, _) = read_sysarg_path(&mut tracee, SYSARG_1, RegVersion::Current);
        assert_eq!(status, -errno::EFAULT);
    }

    #[test]
    fn a_proc_self_fd_path_resolves_to_the_descriptor_target() {
        let mut tracee = FakeTracee::new().with_sysnum(0);
        tracee.fd_paths.insert(3, b"/guest/target".to_vec());
        let mut path = b"/proc/self/fd/3".to_vec();
        assert_eq!(resolve_proc_fd_path(&mut tracee, &mut path), 0);
        assert_eq!(path, b"/guest/target");
    }

    #[test]
    fn a_proc_pid_fd_path_resolves_to_the_descriptor_target() {
        let mut tracee = FakeTracee::new();
        tracee.fd_paths.insert(4, b"/guest/target".to_vec());
        let mut path = b"/proc/1234/fd/4".to_vec();
        assert_eq!(resolve_proc_fd_path(&mut tracee, &mut path), 0);
        assert_eq!(path, b"/guest/target");
    }

    #[test]
    fn a_proc_fd_path_outside_the_guestfs_is_1() {
        let mut tracee = FakeTracee {
            in_guestfs: false,
            ..FakeTracee::new()
        };
        tracee.fd_paths.insert(3, b"/host/target".to_vec());
        let mut path = b"/proc/self/fd/3".to_vec();
        assert_eq!(resolve_proc_fd_path(&mut tracee, &mut path), 1);
    }

    #[test]
    fn a_non_proc_path_is_not_resolved() {
        let mut tracee = FakeTracee::new();
        let mut path = b"/guest/file".to_vec();
        assert_eq!(resolve_proc_fd_path(&mut tracee, &mut path), -1);
        assert_eq!(path, b"/guest/file");
    }

    #[test]
    fn a_proc_fd_path_with_a_trailing_junk_is_not_resolved() {
        let mut tracee = FakeTracee::new();
        let mut path = b"/proc/self/fd/3x".to_vec();
        assert_eq!(resolve_proc_fd_path(&mut tracee, &mut path), -1);
    }

    #[test]
    fn a_proc_fd_path_whose_target_is_not_absolute_is_not_resolved() {
        let mut tracee = FakeTracee::new();
        tracee.fd_paths.insert(3, b"pipe:[123]".to_vec());
        let mut path = b"/proc/self/fd/3".to_vec();
        assert_eq!(resolve_proc_fd_path(&mut tracee, &mut path), -1);
    }

    #[test]
    fn the_result_helpers_are_the_c_int_cast() {
        let mut tracee = FakeTracee::new();
        tracee.poke_reg(SYSARG_RESULT, (-errno::EPERM as i64) as u64);
        assert_eq!(peek_result(&mut tracee, RegVersion::Current), -errno::EPERM);
        poke_result(&mut tracee, 5);
        assert_eq!(tracee.peek_reg(RegVersion::Current, SYSARG_RESULT), 5);
    }

    #[test]
    fn a_peeked_id_is_0_on_error() {
        let mut tracee = FakeTracee::new();
        assert_eq!(peek_id(&mut tracee, 0x1000), 0);
        tracee.memory.insert(0x1000, vec![1, 2, 3, 0]);
        assert_eq!(peek_id(&mut tracee, 0x1000), 0x0003_0201);
    }

    #[test]
    fn the_host_ids_are_the_hosts() {
        let host = FakeHost::new();
        assert_eq!(get_host_uid(&host), 1000);
        assert_eq!(get_host_gid(&host), 1000);
    }

    #[test]
    fn path_exists_is_the_access_answer() {
        let mut host = FakeHost::new().with_file(b"/file", b"");
        assert_eq!(path_exists(&mut host, b"/file"), 0);
        assert_eq!(path_exists(&mut host, b"/missing"), -1);
    }

    #[test]
    fn a_directory_meta_path_is_read_through_its_parent() {
        let mut host = FakeHost::new().with_file(b"/.proot-meta-file.a", b"755\n1\n2\n");
        let config = Config::default();
        assert_eq!(
            read_meta_file(&mut host, &get_meta_path(b"/a").unwrap(), &config),
            (0o755, 1, 2)
        );
    }

    #[test]
    fn a_zero_sysarg_is_at_fdcwd() {
        // SYSARG_1 defaults to 0, not AT_FDCWD: this checks the cast that
        // makes -100 match.
        let mut tracee = FakeTracee::new().with_current(SYSARG_3, AT_FDCWD as i64 as u64);
        let (status, path) = get_fd_path(&mut tracee, SYSARG_3, RegVersion::Current);
        assert_eq!(status, 0);
        assert_eq!(path, b"/guest");
    }
}
