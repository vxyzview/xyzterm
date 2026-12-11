//! Port of `get_temp_directory()` from proot's `path/temp.c`: the directory
//! proot keeps its temporary files in, `PROOT_TMP_DIR` or `/tmp`, resolved
//! with `realpath()`.
//!
//! The C function caches its answer in a static; here the caller decides:
//! [`get_temp_directory`] takes no state and resolves every time, and
//! [`TempDirectory`] is the cached form for a long-running app.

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
/// with its talloc destructor: a directory is removed recursively.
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
            let _ = std::fs::remove_dir_all(&self.path);
        } else {
            let _ = std::fs::remove_file(&self.path);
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
