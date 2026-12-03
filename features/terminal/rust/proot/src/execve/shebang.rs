//! Port of `execve/shebang.c`: expand the shebang of the program to
//! execute.

#![allow(dead_code, non_snake_case)]

use std::os::raw::{c_char, c_int, c_void};

use crate::aoxp::{
    fetch_array_of_xpointers, push_array_of_xpointers, resize_array_of_xpointers,
    write_xpointees, ArrayOfXPointers,
};
use crate::compat::PATH_MAX;
use crate::reg::SYSARG_2;
use crate::execve::translate_and_check_exec;

/// `BINPRM_BUF_SIZE` of `<linux/binfmts.h>`.
const BINPRM_BUF_SIZE: usize = 256;

/// `MAXSYMLINKS` as defined by the Android C library.
const MAXSYMLINKS: usize = 40;

fn read_one(fd: c_int) -> Result<Option<u8>, c_int> {
    let mut byte: u8 = 0;
    let status = unsafe { libc::read(fd, &mut byte as *mut u8 as *mut c_void, 1) };
    if status < 0 {
        return Err(-unsafe { *crate::compat::errno_location() });
    }
    Ok(if status == 0 { None } else { Some(byte) })
}

/// Extract into `user_path` and `argument` the shebang from `host_path`.
/// Returns `-errno` on error, 1 if a shebang was found and extracted, 0
/// otherwise.
fn extract_shebang(host_path: &[u8], user_path: &mut Vec<u8>, argument: &mut Vec<u8>) -> c_int {
    assert!(BINPRM_BUF_SIZE < PATH_MAX);

    argument.clear();

    let mut path = host_path.to_vec();
    path.push(0);
    let fd = unsafe { libc::open(path.as_ptr() as *const c_char, libc::O_RDONLY) };
    if fd < 0 {
        return -unsafe { *crate::compat::errno_location() };
    }

    let mut tmp2 = [0u8; 2];
    let status = unsafe { libc::read(fd, tmp2.as_mut_ptr() as *mut c_void, 2) };
    if status < 0 {
        let status = -unsafe { *crate::compat::errno_location() };
        unsafe { libc::close(fd) };
        return status;
    }
    if status < 2 {
        unsafe { libc::close(fd) };
        return 0;
    }

    // Check if it really is a script text.
    if tmp2[0] != b'#' || tmp2[1] != b'!' {
        unsafe { libc::close(fd) };
        return 0;
    }

    let mut current_length = 2usize;
    user_path.clear();
    *user_path = vec![0];

    // Skip leading spaces.
    let mut tmp: u8;
    loop {
        match read_one(fd) {
            Err(status) => {
                unsafe { libc::close(fd) };
                return status;
            }
            Ok(None) => {
                unsafe { libc::close(fd) };
                return -libc::ENOEXEC;
            }
            Ok(Some(byte)) => {
                tmp = byte;
                current_length += 1;
                if !(tmp == b' ' || tmp == b'\t') || current_length >= BINPRM_BUF_SIZE {
                    break;
                }
            }
        }
    }

    // Slurp the interpreter path until the first space or end-of-line.
    let mut i = 0usize;
    while current_length < BINPRM_BUF_SIZE {
        match tmp {
            b' ' | b'\t' => {
                // Remove spaces in between the interpreter and the
                // hypothetical argument.
                if user_path.len() <= i {
                    user_path.resize(i + 1, 0);
                }
                user_path[i] = 0;
            }
            b'\n' | b'\r' => {
                // There is no argument.
                if user_path.len() <= i {
                    user_path.resize(i + 1, 0);
                }
                user_path[i] = 0;
                argument.clear();
                argument.push(0);
                unsafe { libc::close(fd) };
                return 1;
            }
            _ => {
                // There is an argument if the previous character in
                // user_path[] is '\0'.
                if i > 1 && user_path[i - 1] == 0 {
                    return slurp_argument(fd, tmp, i, user_path, argument);
                }
                if user_path.len() <= i {
                    user_path.resize(i + 1, 0);
                }
                user_path[i] = tmp;
            }
        }

        current_length += 1;
        i += 1;

        match read_one(fd) {
            Err(status) => {
                unsafe { libc::close(fd) };
                return status;
            }
            Ok(None) => {
                if user_path.len() <= i {
                    user_path.resize(i + 1, 0);
                }
                user_path[i] = 0;
                argument.clear();
                argument.push(0);
                unsafe { libc::close(fd) };
                return 1;
            }
            Ok(Some(byte)) => tmp = byte,
        }
    }

    // The interpreter path is too long, truncate it.
    if user_path.len() <= i {
        user_path.resize(i + 1, 0);
    }
    user_path[i] = 0;
    argument.clear();
    argument.push(0);
    unsafe { libc::close(fd) };
    1
}

/// The `argument:` label of `extract_shebang()`.
fn slurp_argument(
    fd: c_int,
    mut tmp: u8,
    mut current_length: usize,
    _user_path: &mut Vec<u8>,
    argument: &mut Vec<u8>,
) -> c_int {
    let mut i = 0usize;
    while current_length < BINPRM_BUF_SIZE {
        match tmp {
            b'\n' | b'\r' => {
                if argument.len() <= i {
                    argument.resize(i + 1, 0);
                }
                argument[i] = 0;

                // Remove trailing spaces.
                while i > 0 && (argument[i] == b' ' || argument[i] == b'\t') {
                    argument[i] = 0;
                    i -= 1;
                }

                unsafe { libc::close(fd) };
                return 1;
            }
            _ => {
                if argument.len() <= i {
                    argument.resize(i + 1, 0);
                }
                argument[i] = tmp;
            }
        }

        current_length += 1;
        i += 1;

        match read_one(fd) {
            Err(status) => {
                unsafe { libc::close(fd) };
                return status;
            }
            Ok(None) => {
                argument.clear();
                argument.push(0);
                unsafe { libc::close(fd) };
                return 1;
            }
            Ok(Some(byte)) => tmp = byte,
        }
    }

    // The argument is too long, truncate it.
    if argument.len() <= i {
        argument.resize(i + 1, 0);
    }
    argument[i] = 0;
    unsafe { libc::close(fd) };
    1
}

/// Expand in `argv[]` the shebang of `user_path`, if any.
pub fn expand_shebang(tracee: &mut crate::tracee::Tracee, host_path: &mut Vec<u8>, user_path: &mut Vec<u8>) -> c_int {
    let mut argv: *mut ArrayOfXPointers = std::ptr::null_mut();
    let mut has_shebang = false;

    let mut argument = vec![0u8; BINPRM_BUF_SIZE];
    let mut i = 0usize;

    while i < MAXSYMLINKS {
        // Translate this path (user -> host), then check it is executable.
        let status = translate_and_check_exec(tracee, host_path, user_path);
        if status < 0 {
            return status;
        }

        // Remember the initial user path.
        let old_user_path = user_path.clone();

        // Extract into user_path and argument the shebang from host_path.
        let status = extract_shebang(host_path, user_path, &mut argument);
        if status < 0 {
            return status;
        }

        // No more shebang.
        if status == 0 {
            break;
        }
        has_shebang = true;

        // Translate new path (user -> host), then check it is executable.
        let status = translate_and_check_exec(tracee, host_path, user_path);
        if status < 0 {
            return status;
        }

        // Fetch argv[] only on demand.
        if argv.is_null() {
            let status = unsafe {
                fetch_array_of_xpointers(tracee, &mut argv, crate::reg::SYSARG_2, 0)
            };
            if status < 0 {
                return status;
            }
        }

        let argv_length = unsafe { (*argv).length };
        let argument_present = argument.first().copied().unwrap_or(0) != 0;

        // Assuming the shebang of "script" is "#!/bin/sh -x", a call to:
        //
        //     execve("./script", { "script.sh", NULL }, ...)
        //
        // becomes:
        //
        //     execve("/bin/sh", { "/bin/sh", "-x", "./script", NULL }, ...)
        let mut owners: Vec<Vec<u8>> = vec![user_path.clone(), argument.clone(), old_user_path];
        for owner in owners.iter_mut() {
            if owner.last() != Some(&0) {
                owner.push(0);
            }
        }

        let status = unsafe {
            resize_array_of_xpointers(
                argv,
                0,
                if argument_present {
                    2 + (argv_length == 1) as isize
                } else {
                    1 + (argv_length == 1) as isize
                },
            )
        };
        if status < 0 {
            return status;
        }

        let pointers: Vec<*const c_void> = if argument_present {
            owners
                .iter()
                .map(|o| o.as_ptr() as *const c_void)
                .collect()
        } else {
            vec![
                owners[0].as_ptr() as *const c_void,
                owners[2].as_ptr() as *const c_void,
            ]
        };
        let status = unsafe { write_xpointees(argv, 0, pointers.len(), &pointers) };
        if status < 0 {
            return status;
        }

        i += 1;
    }

    if i == MAXSYMLINKS {
        return -libc::ELOOP;
    }

    // Push argv[] only on demand.
    if !argv.is_null() {
        let status = unsafe { push_array_of_xpointers(argv, crate::reg::SYSARG_2) };
        if status < 0 {
            return status;
        }
    }

    let _ = SYSARG_2;
    has_shebang as c_int
}
