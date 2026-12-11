//! Port of `path/temp.c`: the directory proot keeps its temporary files in
//! (`PROOT_TMP_DIR` or `/tmp`, resolved with `realpath()`), the creation of
//! uniquely named temporary files and directories, and their recursive
//! removal (`clean_temp_cwd()`, `remove_temp_directory2()`).
//!
//! The C function caches the directory in a static; here the caller decides:
//! [`get_temp_directory`] takes no state and resolves every time, and
//! [`TempDirectory`] is the cached form for a long-running app.  The removal
//! functions of the C take the current directory as their state: here the
//! directory to clean is walked explicitly instead of with `chdir()`, and the
//! C's `chdir()` failure modes are reported through [`CleanReport`].

use std::path::{Path, PathBuf};

/// `P_tmpdir` on Android and glibc/musl Linux.
pub const P_TMPDIR: &str = "/tmp";

/// What the environment says, then the resolved directory.
///
/// `PROOT_TMP_DIR` when it is set (even empty), else `P_tmpdir`. The result is
/// its `realpath` when that succeeds, otherwise the raw value: the C code only
/// warns then, and callers get the unresolved path.
pub fn get_temp_directory() -> PathBuf {
    let requested = match std::env::var_os("PROOT_TMP_DIR") {
        Some(value) => PathBuf::from(value),
        None => PathBuf::from(P_TMPDIR),
    };

    match realpath(&requested) {
        Some(resolved) => resolved,
        None => requested,
    }
}

/// C's `realpath(path, NULL)`: every component resolved, symlinks followed,
/// the result absolute. `None` when the path does not exist.
fn realpath(path: &Path) -> Option<PathBuf> {
    // An empty path names nothing: realpath() fails on it with ENOENT.
    if path.as_os_str().is_empty() {
        return None;
    }
    std::fs::canonicalize(path).ok()
}

/// The cached form: resolves once, on first use, like the C static.
#[derive(Default)]
pub struct TempDirectory(std::sync::OnceLock<PathBuf>);

impl TempDirectory {
    pub fn get(&self) -> &Path {
        self.0.get_or_init(get_temp_directory)
    }
}

impl std::fmt::Debug for TempDirectory {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("TempDirectory").field(&self.0.get()).finish()
    }
}

/// Port of `create_temp_name()`: `"<temp dir>/<prefix>-<pid>-XXXXXX"`, the
/// template `mkdtemp`/`mkstemp` fill in. Nothing is created.
pub fn create_temp_name(prefix: &str) -> String {
    format!(
        "{}/{prefix}-{}-XXXXXX",
        get_temp_directory().display(),
        std::process::id()
    )
}

/// Port of `create_temp_directory()`: a new directory from
/// [`create_temp_name`], removed when the guard drops (the C talloc
/// destructor does the same when the name is freed).
pub fn create_temp_directory(prefix: &str) -> std::io::Result<TempEntry> {
    let template = create_temp_name(prefix);
    let path = mkdtemp(&template)?;
    Ok(TempEntry {
        path,
        directory: true,
    })
}

/// Port of `create_temp_file()`: a new empty file from [`create_temp_name`],
/// removed when the guard drops.
pub fn create_temp_file(prefix: &str) -> std::io::Result<TempEntry> {
    let template = create_temp_name(prefix);
    let (path, file) = mkstemp(&template)?;
    drop(file);
    Ok(TempEntry {
        path,
        directory: false,
    })
}

/// Port of `open_temp_file()`: the created file, open for writing.
pub fn open_temp_file(prefix: &str) -> std::io::Result<(TempEntry, std::fs::File)> {
    let template = create_temp_name(prefix);
    let (path, file) = mkstemp(&template)?;
    Ok((
        TempEntry {
            path,
            directory: false,
        },
        file,
    ))
}

/// A created temporary entry that removes itself on drop, like the C name
/// with its talloc destructor: a directory is removed with
/// [`remove_temp_directory`], a file is unlinked.
#[derive(Debug)]
pub struct TempEntry {
    path: PathBuf,
    directory: bool,
}

impl TempEntry {
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempEntry {
    fn drop(&mut self) {
        if self.directory {
            let _ = remove_temp_directory(&self.path);
        } else {
            // remove_temp_file(): the guest may have removed it already.
            match std::fs::remove_file(&self.path) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(_) => {}
            }
        }
    }
}

/// C's `mkdtemp(template)`: makes the template's trailing "XXXXXX" unique
/// and creates the directory (0700).
fn mkdtemp(template: &str) -> std::io::Result<PathBuf> {
    let prefix = template
        .strip_suffix("XXXXXX")
        .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::InvalidInput))?;
    for attempt in 0..100 {
        let candidate = PathBuf::from(format!("{prefix}{:06x}", random_suffix(attempt)));
        debug_assert!(!candidate.to_string_lossy().ends_with("XXXXXX"));
        match std::fs::create_dir(&candidate) {
            Ok(()) => {
                // mkdtemp() makes it 0700 whatever the umask; create_dir()
                // only asks for 0777.
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&candidate, std::fs::Permissions::from_mode(0o700))?;
                return Ok(candidate);
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }
    Err(std::io::Error::from(std::io::ErrorKind::AlreadyExists))
}

/// C's `mkstemp(template)`: as [`mkdtemp`], a file (0600) opened for writing.
fn mkstemp(template: &str) -> std::io::Result<(PathBuf, std::fs::File)> {
    let prefix = template
        .strip_suffix("XXXXXX")
        .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::InvalidInput))?;
    for attempt in 0..100 {
        let candidate = PathBuf::from(format!("{prefix}{:06x}", random_suffix(attempt)));
        debug_assert!(!candidate.to_string_lossy().ends_with("XXXXXX"));
        match std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(file) => {
                use std::os::unix::fs::PermissionsExt;
                file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
                return Ok((candidate, file));
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }
    Err(std::io::Error::from(std::io::ErrorKind::AlreadyExists))
}

/// Six hex digits that vary per call and per attempt; libc uses random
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

/// What the C's `clean_temp_cwd()` did, which it sums in `nb_errors` (and
/// which it reports with `note()`): the files and directories it removed,
/// and the errors it counted.
#[derive(Debug, Default, PartialEq, Eq, Clone)]
pub struct CleanReport {
    /// The entries removed, in directory order.
    pub removed: Vec<PathBuf>,
    /// The number of errors, the C's `nb_errors` (`-1` for a fatal one,
    /// when the C does `nb_errors = -1; goto end`).
    pub errors: i32,
    /// The messages, as the C's `note()` calls.
    pub messages: Vec<String>,
}

impl CleanReport {
    fn warning(&mut self, message: String) {
        self.errors += 1;
        self.messages.push(format!("warning: {message}"));
    }

    fn error(&mut self, message: String) {
        self.messages.push(format!("error: {message}"));
    }
}

/// Port of `clean_temp_cwd()`: remove everything below `cwd` recursively,
/// after checking that `cwd` lies in `temp_directory` (the C checks
/// `/proc/self/cwd` against `get_temp_directory()`, here the resolved `cwd`).
///
/// Every entry is chmod'ed 0700 (unless it is a symlink, see the C comment)
/// then removed: directories are walked into, files unlinked.
pub fn clean_temp_cwd(cwd: &Path, temp_directory: &Path) -> CleanReport {
    let mut report = CleanReport::default();

    // Sanity check: ensure the current directory lies in "/tmp".
    let resolved = std::fs::canonicalize(cwd).unwrap_or_else(|_| cwd.to_path_buf());
    if !resolved.starts_with(temp_directory) {
        report.error(format!(
            "trying to remove a directory outside of '{}', please report this error.",
            temp_directory.display()
        ));
        report.errors += 1;
        return report;
    }

    clean_directory(cwd, &mut report);
    report
}

fn clean_directory(directory: &Path, report: &mut CleanReport) {
    let entries = match std::fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) => {
            report.warning(format!("can't open '{}': {error}", directory.display()));
            return;
        }
    };

    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) => {
                report.warning(format!("can't readdir '{}': {error}", directory.display()));
                continue;
            }
        };
        let name = entry.file_name().to_string_lossy().into_owned();
        if name == "." || name == ".." {
            continue;
        }
        let path = entry.path();
        let file_type = match entry.file_type() {
            Ok(file_type) => file_type,
            Err(error) => {
                report.warning(format!("can't stat '{}': {error}", name));
                continue;
            }
        };

        // Skip chmod on symlinks: chmod follows them and would report
        // spurious errors when the target no longer exists.
        if !file_type.is_symlink() {
            use std::os::unix::fs::PermissionsExt;
            if let Err(error) =
                std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700))
            {
                report.warning(format!("cant chmod '{name}': {error}"));
                continue;
            }
        }

        let status = if file_type.is_dir() {
            clean_directory(&path, report);
            std::fs::remove_dir(&path)
        } else {
            std::fs::remove_file(&path)
        };
        match status {
            Ok(()) => report.removed.push(path),
            Err(error) => report.warning(format!("can't remove '{}': {error}", name)),
        }
    }
}

/// Port of `remove_temp_directory2(path)`: remove recursively `path`, which
/// has to be a directory lying in the temp directory.  Returns the C's
/// result: 0 on success, -1 on error (the messages are in the report).
///
/// Unlike the C this does not `chdir()` around, so the process's current
/// directory is never left changed on error.
pub fn remove_temp_directory2(path: &Path) -> Result<CleanReport, i32> {
    let mut report = CleanReport::default();
    let temp_directory = get_temp_directory();

    use std::os::unix::fs::PermissionsExt;
    if let Err(error) = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700)) {
        report.error(format!("can't chmod '{}': {error}", path.display()));
        return Err(-1);
    }
    if let Err(error) = std::fs::metadata(path).and_then(|meta| {
        if meta.is_dir() {
            Ok(())
        } else {
            Err(std::io::Error::from(std::io::ErrorKind::NotADirectory))
        }
    }) {
        report.error(format!("can't chdir to '{}': {error}", path.display()));
        return Err(-1);
    }

    let clean = clean_temp_cwd(path, &temp_directory);
    let result = if clean.errors == 0 { 0 } else { -1 };
    report.removed = clean.removed;
    report.messages.extend(clean.messages);
    report.errors = clean.errors;

    // Try to remove path even if something went wrong.
    if let Err(error) = std::fs::remove_dir(path) {
        report.error(format!("cant remove '{}': {error}", path.display()));
        return Err(-1);
    }

    if result == 0 {
        Ok(report)
    } else {
        Err(-1)
    }
}

/// Port of `remove_temp_directory(path)` (a talloc destructor): always
/// succeeds, returns 0.
pub fn remove_temp_directory(path: &Path) -> i32 {
    let _ = remove_temp_directory2(path);
    0
}

/// Port of `remove_temp_file(path)` (a talloc destructor): unlink, ignoring
/// ENOENT, and always returns 0.
pub fn remove_temp_file(path: &Path) -> i32 {
    match std::fs::remove_file(path) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => {}
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    /// A fresh directory under the system temp dir, removed on drop.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new() -> Self {
            // create_temp_directory() makes a 0700 directory; keep the
            // guard alive by leaking it: the Drop below removes the tree.
            let entry = create_temp_directory("path-temp-test").unwrap();
            let path = entry.path().to_path_buf();
            std::mem::forget(entry);
            Scratch(path)
        }
        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn clean_removes_a_tree() {
        let scratch = Scratch::new();
        let root = scratch.path();
        std::fs::create_dir(root.join("a")).unwrap();
        std::fs::create_dir(root.join("a/b")).unwrap();
        std::fs::write(root.join("a/b/file"), b"x").unwrap();
        std::fs::write(root.join("top"), b"y").unwrap();
        std::fs::set_permissions(root.join("a"), std::fs::Permissions::from_mode(0o500)).unwrap();

        // The temp directory is the parent: root is inside it.
        let report = clean_temp_cwd(root, root.parent().unwrap());
        assert_eq!(report.errors, 0, "{:?}", report.messages);
        assert_eq!(report.removed.len(), 4);
        assert_eq!(std::fs::read_dir(root).unwrap().count(), 0);
    }

    #[test]
    fn clean_skips_chmod_of_symlinks() {
        let scratch = Scratch::new();
        let root = scratch.path();
        // A dangling symlink: chmod() would fail on it, unlink succeeds.
        std::os::unix::fs::symlink(root.join("missing"), root.join("dangling")).unwrap();
        let report = clean_temp_cwd(root, root.parent().unwrap());
        assert_eq!(report.errors, 0, "{:?}", report.messages);
        assert!(!root.join("dangling").exists());
    }

    #[test]
    fn clean_refuses_a_directory_outside_the_temp_dir() {
        let scratch = Scratch::new();
        let root = scratch.path();
        std::fs::write(root.join("keep"), b"x").unwrap();
        // "/" is not inside root/tmp.
        let report = clean_temp_cwd(root, Path::new("/nonexistent-tmp-dir"));
        assert_eq!(report.errors, 1);
        assert_eq!(report.removed.len(), 0);
        assert!(root.join("keep").exists());
        assert!(report.messages[0].contains("outside of"));
    }

    #[test]
    fn remove_temp_directory_removes_recursively() {
        let scratch = Scratch::new();
        let root = scratch.path();
        std::fs::create_dir(root.join("sub")).unwrap();
        std::fs::write(root.join("sub/f"), b"x").unwrap();
        std::fs::write(root.join("g"), b"y").unwrap();

        assert_eq!(remove_temp_directory(root), 0);
        assert!(!root.exists());
    }

    #[test]
    fn remove_temp_directory2_reports_a_missing_path() {
        let scratch = Scratch::new();
        let missing = scratch.path().join("missing");
        assert_eq!(remove_temp_directory2(&missing), Err(-1));
        // remove_temp_directory() hides the error.
        assert_eq!(remove_temp_directory(&missing), 0);
    }

    #[test]
    fn remove_temp_file_ignores_missing_files() {
        let scratch = Scratch::new();
        let file = scratch.path().join("f");
        std::fs::write(&file, b"x").unwrap();
        assert_eq!(remove_temp_file(&file), 0);
        assert!(!file.exists());
        assert_eq!(remove_temp_file(&file), 0);
    }

    #[test]
    fn temp_entries_remove_themselves() {
        let directory = create_temp_directory("drop-dir").unwrap();
        let path = directory.path().to_path_buf();
        assert!(path.is_dir());
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o700);
        drop(directory);
        assert!(!path.exists());

        let file = create_temp_file("drop-file").unwrap();
        let path = file.path().to_path_buf();
        assert!(path.is_file());
        drop(file);
        assert!(!path.exists());
    }
}
