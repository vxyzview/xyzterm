//! The f2fs case-insensitivity workaround, as in `path/f2fs-bug.c`.

#![allow(dead_code)]

use std::ffi::{CStr, CString};
use std::os::raw::c_int;

use crate::compat::PATH_MAX;
use crate::note::{self, SYSTEM, WARNING};
use crate::path::temp::{get_temp_directory, remove_temp_directory_name};
use crate::path::Tracee;

const EEXIST: i32 = libc::EEXIST;
const EINTR: i32 = libc::EINTR;

fn errno() -> i32 {
    unsafe { *crate::compat::errno_location() }
}

/// Probe the filesystem for the f2fs case-sensitivity bug.
fn probe_f2fs_bug(tracee: &Tracee) -> bool {
    note::verbose(tracee, 6, "Checking for f2fs case sensitivity bug");

    let mut result = false;

    // Get the base temporary directory.
    let base_tmp = get_temp_directory();
    if base_tmp.len() >= PATH_MAX as usize - 30 {
        return false;
    }

    // Create a temporary subdirectory.  The template is mutated in place, so
    // keep it in a buffer that may be written to.
    let mut tmp = base_tmp.to_vec();
    tmp.extend_from_slice(b"/proot_f2fsbug_XXXXXX\0");
    if unsafe { libc::mkdtemp(tmp.as_mut_ptr() as *mut libc::c_char) }.is_null() {
        note::note(
            Some(tracee),
            WARNING,
            SYSTEM,
            "Unable to create temp directory for f2fs bug probe",
        );
        return false;
    }
    tmp.pop(); // The trailing NUL.


    // Build test file paths.
    let file1 = join(&tmp, b"/aa");
    let file2 = join(&tmp, b"/Aa");
    let file3 = join(&tmp, b"/aA");

    // Create the first file.
    let c_file1 = CString::new(file1.clone()).unwrap_or_default();
    let fd = unsafe {
        libc::open(
            c_file1.as_ptr(),
            libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL,
            0o600,
        )
    };
    if fd < 0 {
        note::note(
            Some(tracee),
            WARNING,
            SYSTEM,
            "Unable to create first file for f2fs bug probe",
        );
        remove_temp_directory_name(&tmp);
        return false;
    }
    unsafe { libc::close(fd) };

    // Create the second file, this checks if filesystem is normally case
    // insensitive.
    let c_file2 = CString::new(file2.clone()).unwrap_or_default();
    let fd = unsafe {
        libc::open(
            c_file2.as_ptr(),
            libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL,
            0o600,
        )
    };
    if fd < 0 {
        note::note(
            Some(tracee),
            WARNING,
            SYSTEM,
            &format!(
                "Looks like there is case-insensitive file system in {}",
                String::from_utf8_lossy(&tmp)
            ),
        );
        remove_temp_files(&tmp, &file1, &file2, &file3);
        return false;
    }
    unsafe { libc::close(fd) };

    // Prewarm the third file (on a normal kernel this has no side effect).
    let c_file3 = CString::new(file3.clone()).unwrap_or_default();
    let access_result = unsafe { libc::access(c_file3.as_ptr(), libc::F_OK) };
    if access_result == 0 {
        note::note(
            Some(tracee),
            WARNING,
            SYSTEM,
            "f2fs bug probe detected successful access() on non-existent file",
        );
        remove_temp_files(&tmp, &file1, &file2, &file3);
        return false;
    }

    // Create the third file from a child process. It sends the errno of
    // open(2) through a pipe.
    let mut pipe_fds = [0 as c_int; 2];
    if unsafe { libc::pipe(pipe_fds.as_mut_ptr()) } < 0 {
        note::note(Some(tracee), WARNING, SYSTEM, "pipe() failed for f2fs bug probe");
        remove_temp_files(&tmp, &file1, &file2, &file3);
        return false;
    }

    let pid = unsafe { libc::fork() };
    if pid == 0 {
        // Child.
        let fd = unsafe {
            libc::open(
                c_file3.as_ptr(),
                libc::O_WRONLY | libc::O_CREAT,
                0o600,
            )
        };
        let error = if fd < 0 {
            errno()
        } else {
            unsafe { libc::close(fd) };
            0
        };
        let bytes = error.to_ne_bytes();
        let written = unsafe {
            libc::write(
                pipe_fds[1],
                bytes.as_ptr() as *const libc::c_void,
                bytes.len(),
            )
        };
        unsafe { libc::_exit(if written as usize == bytes.len() { 0 } else { 1 }) };
    }

    unsafe { libc::close(pipe_fds[1]) };
    if pid == -1 {
        unsafe { libc::close(pipe_fds[0]) };
        note::note(Some(tracee), WARNING, SYSTEM, "fork() failed for f2fs bug probe");
        remove_temp_files(&tmp, &file1, &file2, &file3);
        return false;
    }

    let mut error: c_int = 0;
    let mut size: isize;
    loop {
        size = unsafe {
            libc::read(
                pipe_fds[0],
                &mut error as *mut c_int as *mut libc::c_void,
                std::mem::size_of::<c_int>(),
            )
        };
        if !(size < 0 && errno() == EINTR) {
            break;
        }
    }
    unsafe { libc::close(pipe_fds[0]) };

    let mut wstatus: c_int = 0;
    while unsafe { libc::waitpid(pid, &mut wstatus, 0) } < 0 && errno() == EINTR {}

    // Set the result based on the errno the child got.
    if size as usize != std::mem::size_of::<c_int>() {
        note::note(
            Some(tracee),
            WARNING,
            SYSTEM,
            &format!("got unexpected status from f2fs bug probe process (wstatus=0x{wstatus:X})"),
        );
    } else if error == 0 {
        note::verbose(tracee, 6, "f2fs bug not present on device");
    } else if error == EEXIST {
        note::verbose(tracee, 1, "f2fs bug detected");
        note::verbose(tracee, 1, "enabling f2fs bug workaround");
        result = true;
    } else {
        unsafe { *crate::compat::errno_location() = error };
        note::note(
            Some(tracee),
            WARNING,
            SYSTEM,
            &format!(
                "f2fs bug probe failed to open third file with different errno than expected (errno={})",
                error
            ),
        );
    }

    remove_temp_files(&tmp, &file1, &file2, &file3);
    result
}

fn join(base: &[u8], suffix: &[u8]) -> Vec<u8> {
    let mut path = base.to_vec();
    path.extend_from_slice(suffix);
    path
}

fn remove_temp_files(tmp: &[u8], file1: &[u8], file2: &[u8], file3: &[u8]) {
    for file in [file1, file2, file3] {
        let c = CString::new(file).unwrap_or_default();
        unsafe { libc::unlink(c.as_ptr()) };
    }
    remove_temp_directory_name(tmp);
}

/// `should_skip_file_access_due_to_f2fs_bug()`: whether accessing `path` may
/// corrupt an inode on this (f2fs) device.
pub fn should_skip_file_access_due_to_f2fs_bug(tracee: &Tracee, path: &[u8]) -> bool {
    struct Probe {
        probed: bool,
        detected: bool,
    }
    static mut PROBE: Probe = Probe {
        probed: false,
        detected: false,
    };
    let probe = unsafe { &mut *std::ptr::addr_of_mut!(PROBE) };

    if !probe.probed {
        match std::env::var_os("PROOT_F2FS_WORKAROUND") {
            Some(value) if value == "1" => {
                note::verbose(tracee, 1, "enabling f2fs bug workaround due to env variable");
                probe.detected = true;
            }
            Some(value) if value == "0" => {
                note::verbose(tracee, 1, "disabling f2fs bug workaround due to env variable");
                probe.detected = false;
            }
            _ => {
                probe.detected = probe_f2fs_bug(tracee);
            }
        }
        probe.probed = true;
    }

    if !probe.detected {
        return false;
    }

    debug_assert!(path.len() < PATH_MAX as usize - 1);
    let Some(slash) = path.iter().rposition(|&byte| byte == b'/') else {
        return false;
    };
    let dirname = if slash == 0 { &b"/"[..] } else { &path[..slash] };
    let bname = &path[slash + 1..];

    let c_dirname = CString::new(dirname).unwrap_or_default();
    let dir = unsafe { libc::opendir(c_dirname.as_ptr()) };
    if dir.is_null() {
        note::verbose(tracee,
            4,
            &format!(
                "f2fs bug workaround cannot list directory {}",
                String::from_utf8_lossy(dirname)
            ),
        );
        // Don't skip access to an unlistable directory (e.g. "/data" on
        // Android).
        return false;
    }

    let mut skip = true;
    loop {
        unsafe { *crate::compat::errno_location() = 0 };
        let entry = unsafe { libc::readdir(dir) };
        if entry.is_null() {
            break;
        }
        let name = unsafe { CStr::from_ptr((*entry).d_name.as_ptr()) }.to_bytes();
        if name == bname {
            // Found the file name in the listing, so it exists.
            note::verbose(tracee,
                4,
                &format!(
                    "f2fs bug workaround found file {}",
                    String::from_utf8_lossy(path)
                ),
            );
            skip = false;
            break;
        }
    }
    unsafe { libc::closedir(dir) };

    if skip {
        // Do not pass this name to the kernel or the inode will go into a bad
        // state.
        note::verbose(tracee,
            4,
            &format!(
                "f2fs bug workaround did not find file {}",
                String::from_utf8_lossy(path)
            ),
        );
    }
    skip
}
