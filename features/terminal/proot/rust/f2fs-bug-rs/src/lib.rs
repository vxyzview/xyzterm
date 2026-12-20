//! The f2fs case-insensitivity probe of proot's `path/f2fs-bug.c`, ported to
//! safe Rust.
//!
//! The f2fs bug: on a case-insensitive f2fs, creating `aa` and then `Aa`
//! succeeds (both names reach the same inode) and the inode is left in a bad
//! state. The probe creates `aa`, then `Aa` (which must fail with `EEXIST` on a
//! normal filesystem), checks that `aA` does not exist yet, and finally opens
//! `aA` with `O_CREAT`: an `EEXIST` there is the bug.
//!
//! The C code reports through `note()`/`VERBOSE()` and answers a single bool;
//! here the messages are returned in [`ProbeOutcome::Diagnostics`] and the
//! caller decides what to print.
//!
//! The C opens the third file in a child process (it forks, sends the errno
//! over a pipe and ignores the child's exit status, which some tool may set).
//! Forking needs `unsafe`, which this port avoids: [`probe_f2fs_bug`] opens it
//! in the calling process; [`probe_f2fs_bug_with`] takes the open as a closure
//! for callers that want a child (or a test that injects failures).

use std::fs;
use std::io;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

/// The errno values the C code compares against.
const EEXIST: i32 = 17;

/// The temporary directory of the probe, `proot_f2fsbug_XXXXXX` under the base
/// directory: 0700, removed when dropped (the C `rmdir(tmp)`).
#[derive(Debug)]
pub struct TempDirectory {
    path: PathBuf,
}

impl TempDirectory {
    /// Make a new directory in `base`, like `mkdtemp()` with the template
    /// `<base>/proot_f2fsbug_XXXXXX`.
    pub fn create(base: &Path) -> io::Result<Self> {
        for attempt in 0..100 {
            let path = base.join(format!("proot_f2fsbug_{:06x}", random_suffix(attempt)));
            match fs::create_dir(&path) {
                Ok(()) => {
                    fs::set_permissions(&path, fs::Permissions::from_mode(0o700))?;
                    return Ok(TempDirectory { path });
                }
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error),
            }
        }
        Err(io::Error::from(io::ErrorKind::AlreadyExists))
    }

    /// The directory.
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

/// What the probe asks of a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenMode {
    /// `O_WRONLY|O_CREAT|O_EXCL`, 0600: fail when the name exists.
    Exclusive,
    /// `O_WRONLY|O_CREAT`, 0600: the third file.
    Create,
}

/// What the probe found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProbeOutcome {
    /// Case-sensitive filesystem: `probe_f2fs_bug()` returned `false` quietly.
    Clean,
    /// The bug is there: `probe_f2fs_bug()` returned `true`.
    BugDetected,
    /// `probe_f2fs_bug()` returned `false`, with the warnings the C printed.
    Diagnostics(Vec<String>),
}

impl ProbeOutcome {
    /// The C `probe_f2fs_bug()` return value.
    pub fn is_bug(&self) -> bool {
        matches!(self, ProbeOutcome::BugDetected)
    }
}

/// The C `open(path, flags, 0600)`: `Ok` when the file opened, `Err(errno)`.
fn std_open(path: &Path, mode: OpenMode) -> Result<(), i32> {
    let mut options = fs::OpenOptions::new();
    options.write(true).mode(0o600);
    match mode {
        OpenMode::Exclusive => options.create_new(true),
        OpenMode::Create => options.create(true),
    };
    options
        .open(path)
        .map(drop)
        .map_err(|error| error.raw_os_error().unwrap_or(5)) // EIO without errno
}

/// Port of `probe_f2fs_bug()`: creates `aa`, `Aa` and `aA` under a fresh
/// directory of `base`, detects the f2fs case-insensitivity bug, and cleans up
/// like the C: `aa`, `Aa`, `aA` unlinked in that order, then the directory
/// removed.
pub fn probe_f2fs_bug(base: &Path) -> ProbeOutcome {
    probe_f2fs_bug_with(base, &mut std_open)
}

/// [`probe_f2fs_bug`] with the `open(2)` calls injected: `open(path, mode)`
/// answers `Ok(())` or `Err(errno)`.
pub fn probe_f2fs_bug_with(
    base: &Path,
    open: &mut dyn FnMut(&Path, OpenMode) -> Result<(), i32>,
) -> ProbeOutcome {
    // Create temporary subdirectory.
    let tmp = match TempDirectory::create(base) {
        Ok(tmp) => tmp,
        Err(_) => {
            return ProbeOutcome::Diagnostics(vec![
                "Unable to create temp directory for f2fs bug probe".to_string(),
            ]);
        }
    };

    let outcome = probe_in(tmp.path(), open);

    // end_delete_temp_files: unlink in the C order, then rmdir. The guard
    // removes the directory too (as a no-op), and anything left on a panic.
    for name in ["aa", "Aa", "aA"] {
        let _ = fs::remove_file(tmp.path().join(name));
    }
    let _ = fs::remove_dir(tmp.path());
    drop(tmp);

    outcome
}

/// The body of the probe, between `mkdtemp` and `end_delete_temp_files`.
fn probe_in(tmp: &Path, open: &mut dyn FnMut(&Path, OpenMode) -> Result<(), i32>) -> ProbeOutcome {
    let file1 = tmp.join("aa");
    let file2 = tmp.join("Aa");
    let file3 = tmp.join("aA");

    // Create first file.
    if open(&file1, OpenMode::Exclusive).is_err() {
        return ProbeOutcome::Diagnostics(vec![
            "Unable to create first file for f2fs bug probe".to_string(),
        ]);
    }

    // Create second file, this checks if filesystem is normally case insensitive.
    if open(&file2, OpenMode::Exclusive).is_err() {
        return ProbeOutcome::Diagnostics(vec![format!(
            "Looks like there is case-insensitive file system in {}",
            tmp.display()
        )]);
    }

    // Prewarm third file (on normal kernel this won't have any side effect).
    if file3.exists() {
        return ProbeOutcome::Diagnostics(vec![
            "f2fs bug probe detected successful access() on non-existent file".to_string(),
        ]);
    }

    // Create third file: an existing name with another case is the bug.
    match open(&file3, OpenMode::Create) {
        Ok(()) => ProbeOutcome::Clean,
        Err(EEXIST) => ProbeOutcome::BugDetected,
        Err(error) => ProbeOutcome::Diagnostics(vec![format!(
            "f2fs bug probe failed to open third file with different errno than expected (errno={error})"
        )]),
    }
}

/// The probe result the C keeps in statics (`f2fs_bug_probed`,
/// `f2fs_bug_detected`).
#[derive(Clone, Debug)]
pub struct F2fsWorkaround {
    enabled: bool,
}

impl F2fsWorkaround {
    /// The C first-call logic: `PROOT_F2FS_WORKAROUND=1` enables the
    /// workaround, `0` disables it, anything else probes `base`. The outcome
    /// is `None` when the environment decided.
    pub fn detect(base: &Path) -> (Self, Option<ProbeOutcome>) {
        use std::ffi::OsStr;
        match std::env::var_os("PROOT_F2FS_WORKAROUND") {
            Some(value) if value == OsStr::new("1") => (Self { enabled: true }, None),
            Some(value) if value == OsStr::new("0") => (Self { enabled: false }, None),
            _ => {
                let outcome = probe_f2fs_bug(base);
                (
                    Self {
                        enabled: outcome.is_bug(),
                    },
                    Some(outcome),
                )
            }
        }
    }

    /// Whether the workaround is active.
    pub fn is_enabled(&self) -> bool {
        self.enabled
    }
}

/// Port of `should_skip_file_access_due_to_f2fs_bug()`: on a filesystem with
/// the bug, true when `path` is not listed in its directory, so the kernel
/// must not be given its name (the inode would go into a bad state).
pub fn should_skip_file_access_due_to_f2fs_bug(workaround: &F2fsWorkaround, path: &Path) -> bool {
    if !workaround.is_enabled() {
        return false;
    }

    // Don't skip access to unlistable directory (e.g. "/data" on Android).
    let directory = dirname(path);
    let Ok(entries) = fs::read_dir(&directory) else {
        return false;
    };
    let name = basename(path);

    for entry in entries.flatten() {
        if entry.file_name() == name {
            // Found file name on listing so it exists.
            return false;
        }
    }

    // File not found in list: do not pass its name to kernel.
    true
}

/// libc `dirname()` on the bytes: the directory of `path`, "." when there is
/// no slash, "/" for a root path. Trailing slashes are stripped first, as the
/// C implementations do.
pub fn dirname(path: &Path) -> PathBuf {
    use std::os::unix::ffi::{OsStrExt, OsStringExt};
    let bytes = path.as_os_str().as_bytes();
    if bytes.is_empty() {
        return PathBuf::from(".");
    }
    let mut end = bytes.len();
    while end > 1 && bytes[end - 1] == b'/' {
        end -= 1;
    }
    // All slashes: the root.
    if bytes[..end].iter().all(|&c| c == b'/') {
        return PathBuf::from("/");
    }
    let Some(slash) = bytes[..end].iter().rposition(|&c| c == b'/') else {
        return PathBuf::from(".");
    };
    let mut end = slash;
    while end > 0 && bytes[end - 1] == b'/' {
        end -= 1;
    }
    if end == 0 {
        return PathBuf::from("/");
    }
    PathBuf::from(std::ffi::OsString::from_vec(bytes[..end].to_vec()))
}

/// libc `basename()` on the bytes: the last component of `path`, "/" for a
/// root path, "." for an empty one (the POSIX C library answer).
pub fn basename(path: &Path) -> std::ffi::OsString {
    use std::os::unix::ffi::{OsStrExt, OsStringExt};
    let bytes = path.as_os_str().as_bytes();
    if bytes.is_empty() {
        return std::ffi::OsString::from(".");
    }
    let mut end = bytes.len();
    while end > 1 && bytes[end - 1] == b'/' {
        end -= 1;
    }
    if bytes[..end].iter().all(|&c| c == b'/') {
        return std::ffi::OsString::from("/");
    }
    let start = bytes[..end]
        .iter()
        .rposition(|&c| c == b'/')
        .map_or(0, |slash| slash + 1);
    std::ffi::OsString::from_vec(bytes[start..end].to_vec())
}

/// Six hex digits that vary per call and per attempt; mkdtemp uses random
/// letters, the exact alphabet is not part of any contract.
fn random_suffix(attempt: u32) -> u32 {
    use std::sync::atomic::{AtomicU32, Ordering};
    static COUNTER: AtomicU32 = AtomicU32::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    let count = COUNTER.fetch_add(1, Ordering::Relaxed);
    (nanos ^ std::process::id() ^ count.wrapping_mul(0x9e37) ^ attempt) & 0xff_ffff
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_base() -> PathBuf {
        std::env::temp_dir()
    }

    #[test]
    fn a_normal_filesystem_is_clean() {
        let outcome = probe_f2fs_bug(&temp_base());
        assert_eq!(outcome, ProbeOutcome::Clean, "{outcome:?}");
        assert!(!outcome.is_bug());
    }

    #[test]
    fn an_existing_third_name_is_the_bug() {
        // A filesystem where "aA" already exists (case-insensitive) gives
        // EEXIST when the third file is opened with O_CREAT.
        let mut opens = 0;
        let outcome = probe_f2fs_bug_with(&temp_base(), &mut |path, mode| {
            opens += 1;
            match opens {
                1 | 2 => std_open(path, mode),
                3 => Err(EEXIST),
                _ => unreachable!(),
            }
        });
        assert_eq!(outcome, ProbeOutcome::BugDetected);
        assert!(outcome.is_bug());
    }

    #[test]
    fn an_unexpected_errno_is_a_diagnostic() {
        let mut opens = 0;
        let outcome = probe_f2fs_bug_with(&temp_base(), &mut |path, mode| {
            opens += 1;
            match opens {
                1 | 2 => std_open(path, mode),
                3 => Err(13), // EACCES
                _ => unreachable!(),
            }
        });
        match outcome {
            ProbeOutcome::Diagnostics(messages) => {
                assert!(messages[0].contains("errno=13"), "{messages:?}");
            }
            other => panic!("unexpected outcome {other:?}"),
        }
    }

    #[test]
    fn the_second_file_failing_warns_about_case_insensitivity() {
        let mut opens = 0;
        let outcome = probe_f2fs_bug_with(&temp_base(), &mut |path, mode| {
            opens += 1;
            match opens {
                1 => std_open(path, mode),
                _ => Err(EEXIST),
            }
        });
        match outcome {
            ProbeOutcome::Diagnostics(messages) => {
                assert!(messages[0].contains("case-insensitive"), "{messages:?}");
            }
            other => panic!("unexpected outcome {other:?}"),
        }
    }

    #[test]
    fn a_failing_first_file_is_reported() {
        let outcome = probe_f2fs_bug_with(&temp_base(), &mut |_, _| Err(13));
        match outcome {
            ProbeOutcome::Diagnostics(messages) => {
                assert!(messages[0].contains("first file"), "{messages:?}");
            }
            other => panic!("unexpected outcome {other:?}"),
        }
    }

    #[test]
    fn the_probe_cleans_up_after_itself() {
        // A private base: the other tests create their directories in the
        // shared temp directory at the same time.
        let base = TempDirectory::create(&temp_base()).unwrap();
        for _ in 0..3 {
            assert_eq!(probe_f2fs_bug(base.path()), ProbeOutcome::Clean);
        }
        assert_eq!(fs::read_dir(base.path()).unwrap().count(), 0);
    }

    #[test]
    fn the_workaround_reads_the_environment() {
        // The variable is process-wide; this is the only test that sets it.
        // SAFETY: no other test reads or writes it, and every read below
        // happens after the matching write.
        unsafe {
            std::env::set_var("PROOT_F2FS_WORKAROUND", "0");
        }
        let (workaround, outcome) = F2fsWorkaround::detect(&temp_base());
        assert!(!workaround.is_enabled());
        assert!(outcome.is_none());
        // SAFETY: as above.
        unsafe {
            std::env::remove_var("PROOT_F2FS_WORKAROUND");
            std::env::set_var("PROOT_F2FS_WORKAROUND", "1");
        }
        let (workaround, outcome) = F2fsWorkaround::detect(&temp_base());
        assert!(workaround.is_enabled());
        assert!(outcome.is_none());
        // SAFETY: as above.
        unsafe {
            std::env::remove_var("PROOT_F2FS_WORKAROUND");
        }

        let (workaround, outcome) = F2fsWorkaround::detect(&temp_base());
        assert!(!workaround.is_enabled());
        assert_eq!(outcome, Some(ProbeOutcome::Clean));
    }

    #[test]
    fn the_skip_needs_the_workaround_and_an_unlisted_name() {
        let disabled = F2fsWorkaround { enabled: false };
        assert!(!should_skip_file_access_due_to_f2fs_bug(
            &disabled,
            Path::new("/nonexistent/name")
        ));

        // A file that is listed is never skipped.
        let dir = TempDirectory::create(&temp_base()).unwrap();
        let path = dir.path().join("listed");
        fs::write(&path, b"x").unwrap();
        assert!(!should_skip_file_access_due_to_f2fs_bug(
            &F2fsWorkaround { enabled: true },
            &path
        ));
        assert!(should_skip_file_access_due_to_f2fs_bug(
            &F2fsWorkaround { enabled: true },
            &dir.path().join("not-listed")
        ));

        // An unlistable directory is not skipped either.
        assert!(!should_skip_file_access_due_to_f2fs_bug(
            &F2fsWorkaround { enabled: true },
            Path::new("/definitely/not/a/directory/file")
        ));
    }

    #[test]
    fn dirname_and_basename_follow_libc() {
        assert_eq!(dirname(Path::new("/a/b/c")), PathBuf::from("/a/b"));
        assert_eq!(dirname(Path::new("/a")), PathBuf::from("/"));
        assert_eq!(dirname(Path::new("a")), PathBuf::from("."));
        assert_eq!(dirname(Path::new("///")), PathBuf::from("/"));
        assert_eq!(dirname(Path::new("/a/b/")), PathBuf::from("/a"));

        assert_eq!(basename(Path::new("/a/b/c")), std::ffi::OsString::from("c"));
        assert_eq!(basename(Path::new("/a/b/")), std::ffi::OsString::from("b"));
        assert_eq!(basename(Path::new("/")), std::ffi::OsString::from("/"));
        assert_eq!(basename(Path::new("")), std::ffi::OsString::from("."));
    }

    #[test]
    fn the_temp_directory_is_private_and_removed() {
        let dir = TempDirectory::create(&temp_base()).unwrap();
        let path = dir.path().to_path_buf();
        let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o700);
        assert!(path.exists());
        drop(dir);
        assert!(!path.exists());
    }
}
