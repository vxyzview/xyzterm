//! Port of `extension/fix_symlink_size/fix_symlink_size.c`: make
//! `[l]stat(2)` report the size of the link a faked hard link was replaced
//! with, not the size of the link itself.

#![allow(dead_code)]

use std::ffi::CString;
use std::os::raw::{c_char, c_int};

use crate::compat::{PATH_MAX, S_IFLNK, S_IFMT};
use crate::extension::{config, tracee, Event, Extension, FilteredSysnum, FILTER_SYSEXIT, FILTERED_SYSNUM_END};
use crate::mem::{read_data, read_string, write_data};
use crate::reg::{peek_reg, RegVersion, SYSARG_1, SYSARG_2, SYSARG_RESULT};
use crate::sysnum::{get_sysnum, PR_lstat, PR_lstat64};
use crate::tracee::Tracee;

/// The syscalls this extension filters.
pub static FILTERED_SYSNUMS: [FilteredSysnum; 3] = [
    FilteredSysnum { value: PR_lstat, flags: FILTER_SYSEXIT },
    FilteredSysnum { value: PR_lstat64, flags: FILTER_SYSEXIT },
    FILTERED_SYSNUM_END,
];

/// `handle_sysexit_end()`.
unsafe fn handle_sysexit_end(tracee: &mut Tracee) -> c_int {
    match get_sysnum(tracee, RegVersion::Original) {
        PR_lstat | PR_lstat64 => {
            // Override only if it succeeded.
            if peek_reg(tracee, RegVersion::Current, SYSARG_RESULT) != 0 {
                return 0;
            }

            let mut original = vec![0u8; PATH_MAX];
            let size = read_string(
                tracee,
                original.as_mut_ptr(),
                peek_reg(tracee, RegVersion::Modified, SYSARG_1),
                PATH_MAX as u64,
            );
            if size < 0 {
                return size;
            }
            if size as usize >= PATH_MAX {
                return -libc::ENAMETOOLONG;
            }
            original.truncate(size as usize);
            let Ok(c_original) = CString::new(original) else {
                return 0;
            };

            let mut statl: libc::stat = std::mem::zeroed();
            let status = libc::lstat(c_original.as_ptr(), &mut statl);
            if status < 0 {
                return status;
            }
            if (statl.st_mode & S_IFMT as libc::mode_t) != S_IFLNK as libc::mode_t {
                return 0;
            }

            let mut intermediate = vec![0u8; PATH_MAX];
            let size = libc::readlink(
                c_original.as_ptr(),
                intermediate.as_mut_ptr() as *mut c_char,
                intermediate.len(),
            );
            if size < 0 {
                return -1;
            }

            // Overwrite the stat struct with the correct size.
            let stat_address = peek_reg(tracee, RegVersion::Original, SYSARG_2);
            let status = read_data(
                tracee,
                &mut statl as *mut libc::stat as *mut u8,
                stat_address,
                std::mem::size_of::<libc::stat>() as u64,
            );
            if status < 0 {
                return status;
            }
            statl.st_size = size as libc::off_t;
            write_data(
                tracee,
                stat_address,
                &statl as *const libc::stat as *const u8,
                std::mem::size_of::<libc::stat>() as u64,
            )
        }
        _ => 0,
    }
}

/// `fix_symlink_size_callback()`.
pub unsafe fn callback(extension: &mut Extension, event: &mut Event) -> c_int {
    match event {
        Event::Initialization(_) => {
            extension.filtered_sysnums = FILTERED_SYSNUMS.as_ptr();
            extension.nb_filtered_sysnums = FILTERED_SYSNUMS.len();
            let _ = config::<u8>(extension);
            0
        }
        Event::SyscallExitEnd => handle_sysexit_end(tracee(extension)),
        _ => 0,
    }
}
