//! Temporary files and directories, as in `path/temp.c`.
//!
//! The C code hangs a talloc destructor on each path name so the objects are
//! removed when they are freed. The port keeps that behaviour: everything here
//! is allocated under the given context and registered in a removal list whose
//! entries are consumed by `talloc_free`.

#![allow(dead_code)]

use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_int};
use std::sync::OnceLock;

use crate::compat::PATH_MAX;
use crate::note::{self, ERROR, INFO, SYSTEM, WARNING};
use crate::talloc::{self, Ctx};

/// Canonical temporary directory reported by `get_temp_directory()`.
static TEMP_DIRECTORY: OnceLock<Vec<u8>> = OnceLock::new();

/// Kind of object `create_temp_*` made, so its destructor removes the right
/// thing.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum TempKind {
    Directory,
    File,
    /// A glue placeholder in the guest rootfs: removed only when empty.
    Placeholder,
}

struct TempEntry {
    name: Vec<u8>,
    kind: TempKind,
}

static TEMP_ENTRIES: OnceLock<std::sync::Mutex<Vec<TempEntry>>> = OnceLock::new();

fn entries() -> &'static std::sync::Mutex<Vec<TempEntry>> {
    TEMP_ENTRIES.get_or_init(|| std::sync::Mutex::new(Vec::new()))
}

/// Remove the object `name` refers to, ignoring failures the way the C
/// destructors do.
pub fn forget_temp_object(name: &[u8]) {
    let kind = {
        let mut list = entries().lock().unwrap_or_else(|e| e.into_inner());
        match list.iter().position(|entry| entry.name == name) {
            Some(index) => list.remove(index).kind,
            None => return,
        }
    };
    let c = CString::new(name).unwrap_or_default();
    match kind {
        TempKind::Directory => {
            remove_temp_directory(&c) ;
        }
        TempKind::File => {
            if unsafe { libc::unlink(c.as_ptr()) } < 0
                && unsafe { *crate::compat::errno_location() } != libc::ENOENT
            {
                note::note_global(ERROR, SYSTEM, &format!("can't remove '{}'", show(name)));
            }
        }
        TempKind::Placeholder => {
            remove_placeholder(&c);
        }
    }
}

/// `remove_placeholder()`: remove `path` when it is empty only.
fn remove_placeholder(path: &CStr) {
    let mut statl: libc::stat = unsafe { std::mem::zeroed() };
    if unsafe { libc::lstat(path.as_ptr(), &mut statl) } != 0 {
        return; // Not fatal.
    }
    if (statl.st_mode as u32) & crate::compat::S_IFMT != crate::compat::S_IFDIR {
        if statl.st_size != 0 {
            return; // Not fatal.
        }
        unsafe { libc::unlink(path.as_ptr()) };
    } else {
        unsafe { libc::rmdir(path.as_ptr()) };
    }
}

fn show(path: &[u8]) -> String {
    String::from_utf8_lossy(path).into_owned()
}

/// Register `name` for removal, as `talloc_set_destructor` does in C.
pub fn remember_temp_object(name: &[u8], kind: TempKind) {
    entries()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .push(TempEntry {
            name: name.to_vec(),
            kind,
        });
}

/// Remove every object still registered (PRoot is exiting).
pub fn remove_all_temp_objects() {
    let names: Vec<Vec<u8>> = {
        let list = entries().lock().unwrap_or_else(|e| e.into_inner());
        list.iter().map(|entry| entry.name.clone()).collect()
    };
    for name in names {
        forget_temp_object(&name);
    }
}

/// `get_temp_directory()`: `$PROOT_TMP_DIR` or `P_tmpdir`, canonicalized.
pub fn get_temp_directory() -> &'static [u8] {
    TEMP_DIRECTORY.get_or_init(|| {
        let mut directory: Vec<u8> = match std::env::var_os("PROOT_TMP_DIR") {
            Some(value) => value.to_string_lossy().into_owned().into_bytes(),
            None => b"/tmp".to_vec(),
        };

        match realpath(&directory) {
            Some(canonical) => directory = canonical,
            None => note::note_global(
                WARNING,
                SYSTEM,
                &format!("can't canonicalize {}", show(&directory)),
            ),
        }
        directory
    })
}

/// `realpath(3)` for byte paths.
pub fn realpath(path: &[u8]) -> Option<Vec<u8>> {
    let c = CString::new(path).ok()?;
    let mut buffer = vec![0u8; PATH_MAX as usize];
    let result = unsafe { libc::realpath(c.as_ptr(), buffer.as_mut_ptr() as *mut c_char) };
    if result.is_null() {
        return None;
    }
    Some(c_bytes(result))
}

/// Bytes of a NUL-terminated C string.
pub fn c_bytes(ptr: *const c_char) -> Vec<u8> {
    if ptr.is_null() {
        return Vec::new();
    }
    unsafe { CStr::from_ptr(ptr) }.to_bytes().to_vec()
}

/// Read `/proc/self/cwd`, without following it through bindings.
fn self_cwd() -> Option<Vec<u8>> {
    let mut buffer = vec![0u8; PATH_MAX as usize];
    let status = unsafe {
        libc::readlink(
            c"/proc/self/cwd".as_ptr(),
            buffer.as_mut_ptr() as *mut c_char,
            buffer.len(),
        )
    };
    if status < 0 {
        return None;
    }
    buffer.truncate(status as usize);
    Some(buffer)
}

/// Recursively empty the current working directory, which must lie in
/// `get_temp_directory()`. Returns -1 on a fatal error, otherwise the number of
/// non-fatal errors. Changes the process working directory.
fn clean_temp_cwd() -> c_int {
    let temp_directory = get_temp_directory().to_vec();
    let mut errors: c_int = 0;

    let cwd = match self_cwd() {
        Some(cwd) => cwd,
        None => {
            note::note_global(WARNING, SYSTEM, "can't readlink '/proc/self/cwd'");
            return 1;
        }
    };
    if !cwd.starts_with(&temp_directory) {
        note::note_global(
            ERROR,
            note::INTERNAL,
            &format!(
                "trying to remove a directory outside of '{}', please report this error.",
                show(&temp_directory)
            ),
        );
        return 1;
    }

    let dir = unsafe { libc::opendir(c".".as_ptr()) };
    if dir.is_null() {
        note::note_global(WARNING, SYSTEM, "can't open '.'");
        return 1;
    }

    loop {
        unsafe { *crate::compat::errno_location() = 0 };
        let entry = unsafe { libc::readdir(dir) };
        if entry.is_null() {
            break;
        }
        let name = unsafe { CStr::from_ptr((*entry).d_name.as_ptr()) }
            .to_bytes()
            .to_vec();
        if name == b"." || name == b".." {
            continue;
        }
        let c_name = CString::new(name.clone()).unwrap_or_default();
        let (is_link, is_dir) = unsafe { ((*entry).d_type == libc::DT_LNK, (*entry).d_type == libc::DT_DIR) };

        // Only unlink the symlink itself: chmod(2) would follow it and report
        // spurious errors when the target is already gone.
        if !is_link && unsafe { libc::chmod(c_name.as_ptr(), 0o700) } < 0 {
            note::note_global(WARNING, SYSTEM, &format!("cant chmod '{}'", show(&name)));
            errors += 1;
            continue;
        }

        let status = if is_dir {
            if unsafe { libc::chdir(c_name.as_ptr()) } < 0 {
                note::note_global(WARNING, SYSTEM, &format!("can't chdir '{}'", show(&name)));
                errors += 1;
                continue;
            }
            let status = clean_temp_cwd();
            if status < 0 {
                errors = -1;
                break;
            }
            errors += status;
            if unsafe { libc::chdir(c"..".as_ptr()) } < 0 {
                note::note_global(ERROR, SYSTEM, "can't chdir to '..'");
                errors = -1;
                break;
            }
            unsafe { libc::rmdir(c_name.as_ptr()) }
        } else {
            unsafe { libc::unlink(c_name.as_ptr()) }
        };
        if status < 0 {
            note::note_global(WARNING, SYSTEM, &format!("can't remove '{}'", show(&name)));
            errors += 1;
        }
    }
    if unsafe { *crate::compat::errno_location() } != 0 {
        note::note_global(WARNING, SYSTEM, "can't readdir '.'");
        errors += 1;
    }
    unsafe { libc::closedir(dir) };
    errors
}

/// `remove_temp_directory()`: recursively remove `path`, then restore the
/// working directory. Returns -1 on error.
fn remove_temp_directory(path: &CStr) -> c_int {
    let mut result = 0;

    let cwd = std::env::current_dir().ok().map(|p| {
        use std::os::unix::ffi::OsStrExt;
        p.as_os_str().as_bytes().to_vec()
    });
    let cwd = match cwd {
        Some(cwd) => cwd,
        None => {
            note::note_global(ERROR, SYSTEM, "can't get current directory");
            return -1;
        }
    };

    if unsafe { libc::chmod(path.as_ptr(), 0o700) } < 0 {
        note::note_global(ERROR, SYSTEM, &format!("can't chmod '{}'", path.to_string_lossy()));
        return -1;
    }
    if unsafe { libc::chdir(path.as_ptr()) } < 0 {
        note::note_global(ERROR, SYSTEM, &format!("can't chdir to '{}'", path.to_string_lossy()));
        return -1;
    }

    if clean_temp_cwd() != 0 {
        result = -1;
    }

    if unsafe { libc::chdir(c"..".as_ptr()) } < 0 {
        note::note_global(ERROR, SYSTEM, "can't chdir to '..'");
        return -1;
    }
    if unsafe { libc::rmdir(path.as_ptr()) } < 0 {
        note::note_global(ERROR, SYSTEM, &format!("cant remove '{}'", path.to_string_lossy()));
        return -1;
    }

    let c_cwd = CString::new(cwd).unwrap_or_default();
    if unsafe { libc::chdir(c_cwd.as_ptr()) } < 0 {
        note::note_global(ERROR, SYSTEM, &format!("can't chdir to '{}'", c_cwd.to_string_lossy()));
        result = -1;
    }
    result
}

/// `create_temp_name()`: `"$TMPDIR/<prefix>-<pid>-XXXXXX"`.
pub fn create_temp_name(ctx: Ctx, prefix: &str) -> Option<Vec<u8>> {
    let directory = get_temp_directory();
    let pid = unsafe { libc::getpid() };
    let mut name = directory.to_vec();
    name.extend_from_slice(b"/");
    name.extend_from_slice(prefix.as_bytes());
    name.extend_from_slice(format!("-{pid}-XXXXXX").as_bytes());
    if name.len() + 1 >= PATH_MAX as usize {
        return None;
    }
    let _ = ctx;
    Some(name)
}

/// `create_temp_directory()`: make a temporary directory that is removed with
/// `ctx` (or at exit).
pub fn create_temp_directory(ctx: Ctx, prefix: &str) -> Option<Vec<u8>> {
    let name = create_temp_name(ctx, prefix)?;
    let mut buffer = name.clone();
    buffer.push(0);
    if unsafe { libc::mkdtemp(buffer.as_mut_ptr() as *mut c_char) }.is_null() {
        note::note_global(ERROR, SYSTEM, "can't create temporary directory");
        note::note_global(
            INFO,
            note::USER,
            "Please set PROOT_TMP_DIR env. variable to an alternate location (with write permission).",
        );
        return None;
    }
    let name = string_from_c_buffer(buffer);
    remember_temp_object(&name, TempKind::Directory);
    Some(name)
}

/// `create_temp_file()`: make an empty temporary file.
pub fn create_temp_file(ctx: Ctx, prefix: &str) -> Option<Vec<u8>> {
    let name = create_temp_name(ctx, prefix)?;
    let mut buffer = name.clone();
    buffer.push(0);
    let fd = unsafe { libc::mkstemp(buffer.as_mut_ptr() as *mut c_char) };
    if fd < 0 {
        note::note_global(ERROR, SYSTEM, "can't create temporary file");
        note::note_global(
            INFO,
            note::USER,
            "Please set PROOT_TMP_DIR env. variable to an alternate location (with write permission).",
        );
        return None;
    }
    unsafe { libc::close(fd) };
    let name = string_from_c_buffer(buffer);
    remember_temp_object(&name, TempKind::File);
    Some(name)
}

/// `open_temp_file()`: the open stream of a new temporary file, and its name.
pub fn open_temp_file(ctx: Ctx, prefix: &str) -> Option<(*mut libc::FILE, Vec<u8>)> {
    let name = create_temp_name(ctx, prefix)?;
    let mut buffer = name.clone();
    buffer.push(0);
    let fd = unsafe { libc::mkstemp(buffer.as_mut_ptr() as *mut c_char) };
    let _ = name;
    if fd < 0 {
        note::note_global(ERROR, SYSTEM, "can't create temporary file");
        return None;
    }
    let file = unsafe { libc::fdopen(fd, c"w".as_ptr()) };
    if file.is_null() {
        unsafe { libc::close(fd) };
        note::note_global(ERROR, SYSTEM, "can't create temporary file");
        return None;
    }
    let name = string_from_c_buffer(buffer);
    remember_temp_object(&name, TempKind::File);
    Some((file, name))
}

/// Store `name` under `ctx` as a C string, for callers that want the path in
/// the tracee's lifetime context.
pub fn store_path(ctx: Ctx, name: &[u8]) -> *mut c_char {
    let c = CString::new(name).unwrap_or_default();
    talloc::talloc_strdup(ctx, c.as_ptr())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn temp_name_keeps_prefix_and_pid() {
        let name = create_temp_name(std::ptr::null_mut(), "proot-test").expect("name");
        let text = show(&name);
        assert!(text.starts_with('/'), "absolute: {text}");
        assert!(text.contains("/proot-test-"), "prefix: {text}");
        assert!(text.ends_with("-XXXXXX"), "template: {text}");
    }

    #[test]
    fn created_directory_is_removed_on_forget() {
        let dir = create_temp_directory(std::ptr::null_mut(), "proot-test").expect("dir");
        let c = CString::new(dir.clone()).unwrap();
        assert_eq!(unsafe { libc::access(c.as_ptr(), libc::F_OK) }, 0);
        forget_temp_object(&dir);
        assert_ne!(unsafe { libc::access(c.as_ptr(), libc::F_OK) }, 0);
    }

    #[test]
    fn created_file_is_removed_on_forget() {
        let file = create_temp_file(std::ptr::null_mut(), "proot-test").expect("file");
        let c = CString::new(file.clone()).unwrap();
        assert_eq!(unsafe { libc::access(c.as_ptr(), libc::F_OK) }, 0);
        forget_temp_object(&file);
        assert_ne!(unsafe { libc::access(c.as_ptr(), libc::F_OK) }, 0);
    }
}

/// `remove_temp_directory()` for a byte path.
pub fn remove_temp_directory_name(name: &[u8]) -> c_int {
    match CString::new(name) {
        Ok(name) => remove_temp_directory(&name),
        Err(_) => -libc::EINVAL,
    }
}

/// The NUL-terminated bytes rewritten in place by `mkdtemp`/`mkstemp`.
fn string_from_c_buffer(buffer: Vec<u8>) -> Vec<u8> {
    let length = buffer.iter().position(|&byte| byte == 0).unwrap_or(buffer.len());
    buffer[..length].to_vec()
}
