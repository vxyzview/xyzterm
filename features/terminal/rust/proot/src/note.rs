//! Diagnostics: the `note()` frontend of PRoot.

#![allow(dead_code)]

use std::io::Write;
use std::os::raw::c_int;

use crate::mem::errno;
use crate::tracee::Tracee;

pub const ERROR: c_int = 0;
pub const WARNING: c_int = 1;
pub const INFO: c_int = 2;

/// Where a notice comes from.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    System,
    Internal,
    User,
    Talloc,
}

pub static SYSTEM: Origin = Origin::System;
pub static INTERNAL: Origin = Origin::Internal;
pub static USER: Origin = Origin::User;
pub static TALLOC: Origin = Origin::Talloc;

pub static mut GLOBAL_VERBOSE_LEVEL: c_int = 0;
pub static mut GLOBAL_TOOL_NAME: Option<&'static str> = None;

fn strerror(errnum: c_int) -> String {
    unsafe {
        let ptr = libc::strerror(errnum);
        if ptr.is_null() {
            return String::from("Unknown error");
        }
        std::ffi::CStr::from_ptr(ptr).to_string_lossy().into_owned()
    }
}

/// Report a message. `tracee` selects the tool name and verbosity; pass
/// `None` for the frontend (`tracee == NULL` in C).
pub fn note(tracee: Option<&Tracee>, severity: c_int, origin: Origin, message: &str) {
    let (verbose_level, tool_name) = match tracee {
        None => (
            unsafe { GLOBAL_VERBOSE_LEVEL },
            unsafe { GLOBAL_TOOL_NAME }.unwrap_or(""),
        ),
        Some(t) => (t.verbose, unsafe {
            if t.tool_name.is_null() {
                ""
            } else {
                std::ffi::CStr::from_ptr(t.tool_name).to_str().unwrap_or("")
            }
        }),
    };

    if verbose_level < 0 && severity != ERROR {
        return;
    }

    let mut line = String::new();
    line.push_str(tool_name);
    line.push_str(match severity {
        WARNING => " warning: ",
        ERROR => " error: ",
        _ => " info: ",
    });
    if origin == Origin::Talloc {
        line.push_str("talloc: ");
    }
    line.push_str(message);

    match origin {
        Origin::System => {
            let errnum = if errno() != 0 { errno() } else { 0 };
            line.push_str(": ");
            line.push_str(&strerror(errnum));
            line.push('\n');
        }
        Origin::Talloc => {}
        Origin::Internal | Origin::User => line.push('\n'),
    }

    // PROOT_LOG_FILE sends the log to a file, so it does not mix with the
    // guest's own output on the terminal.
    if let Some(path) = std::env::var_os("PROOT_LOG_FILE") {
        if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
            let _ = file.write_all(line.as_bytes());
            return;
        }
    }
    let _ = std::io::stderr().write_all(line.as_bytes());
}

/// `VERBOSE(tracee, level, ...)`.
pub fn verbose(tracee: &Tracee, level: c_int, message: &str) {
    if tracee.verbose >= level {
        note(Some(tracee), INFO, Origin::Internal, message);
    }
}

/// `note(NULL, ...)` with a tool name, used by the frontend.
pub fn note_global(severity: c_int, origin: Origin, message: &str) {
    note(None, severity, origin, message);
}

/// `note(NULL, ...)` with an explicit tool name, used by the frontend.
pub fn note_global_as(severity: c_int, tool_name: &'static str, message: &str) {
    unsafe { GLOBAL_TOOL_NAME = Some(tool_name) };
    note(None, severity, Origin::Internal, message);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn severity_order_matches_c() {
        assert_eq!(ERROR, 0);
        assert_eq!(WARNING, 1);
        assert_eq!(INFO, 2);
    }
}
