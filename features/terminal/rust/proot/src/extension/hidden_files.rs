//! Port of `extension/hidden_files/hidden_files.c`: hide entries whose name
//! starts with `.proot` from `getdents(2)`/`getdents64(2)`.

#![allow(dead_code)]

use std::os::raw::c_int;

use crate::abi::sizeof_word;
use crate::chain::{has_chained_syscalls, register_chained_syscall};
use crate::compat::{PATH_MAX, Word};
use crate::extension::{Event, Extension, FilteredSysnum, FILTER_SYSEXIT, FILTERED_SYSNUM_END};
use crate::mem::{read_data, write_data};
use crate::path::{belongs_to_guestfs, readlink_proc_pid_fd};
use crate::reg::{peek_reg, poke_reg, RegVersion, SYSARG_1, SYSARG_2, SYSARG_3, SYSARG_RESULT};
use crate::sysnum::{get_sysnum, PR_getdents, PR_getdents64};
use crate::tracee::Tracee;

const HIDDEN_PREFIX: &[u8] = b".proot";

/// The syscalls this extension filters.
pub static FILTERED_SYSNUMS: [FilteredSysnum; 3] = [
    FilteredSysnum { value: PR_getdents, flags: FILTER_SYSEXIT },
    FilteredSysnum { value: PR_getdents64, flags: FILTER_SYSEXIT },
    FILTERED_SYSNUM_END,
];

fn has_prefix(prefix: &[u8], string: &[u8]) -> bool {
    let length = prefix.len().min(string.len());
    string[..length] == prefix[..length] && length == prefix.len()
}

/// `handle_getdents()`.
unsafe fn handle_getdents(tracee: &mut Tracee) -> c_int {
    match get_sysnum(tracee, RegVersion::Original) {
        PR_getdents64 | PR_getdents => {
            // The result of getdents is the number of bytes read, or -errno.
            let result = peek_reg(tracee, RegVersion::Current, SYSARG_RESULT) as c_int;
            if result <= 0 {
                return 0;
            }

            // Another extension already asked for getdents to be made again.
            if has_chained_syscalls(tracee) {
                return 0;
            }

            let original_start = peek_reg(tracee, RegVersion::Current, SYSARG_2);
            let count = peek_reg(tracee, RegVersion::Current, SYSARG_3);
            let size = result as usize;

            let (reclen_offset, name_offset) =
                if get_sysnum(tracee, RegVersion::Original) == PR_getdents64 {
                    (16usize, 19usize)
                } else {
                    (2 * sizeof_word(tracee), 2 * sizeof_word(tracee) + 2)
                };

            let mut path = vec![0u8; PATH_MAX];
            let status = readlink_proc_pid_fd(
                tracee.pid,
                peek_reg(tracee, RegVersion::Original, SYSARG_1) as c_int,
                &mut path,
            );
            if status < 0 {
                return 0;
            }
            if !belongs_to_guestfs(tracee, &path) {
                return 0;
            }

            let mut original = vec![0u8; size];
            let mut copy = vec![0u8; size];
            let status = read_data(
                tracee,
                original.as_mut_ptr(),
                original_start,
                size as Word,
            );
            if status < 0 {
                return status;
            }

            let mut offset = 0usize;
            let mut nleft = 0usize;
            while offset < size {
                if offset + name_offset >= size {
                    return 0;
                }
                let reclen = u16::from_ne_bytes([
                    original[offset + reclen_offset],
                    original[offset + reclen_offset + 1],
                ]) as usize;
                if reclen <= name_offset || reclen > size - offset {
                    return 0;
                }
                let name = &original[offset + name_offset..offset + reclen];
                let Some(nul) = name.iter().position(|&byte| byte == 0) else {
                    return 0;
                };
                let name = &name[..nul];

                if !has_prefix(HIDDEN_PREFIX, name) {
                    copy[nleft..nleft + reclen]
                        .copy_from_slice(&original[offset..offset + reclen]);
                    nleft += reclen;
                }
                offset += reclen;
            }

            if nleft == 0 {
                // Call getdents again: the buffer held only hidden entries.
                let sysnum = if get_sysnum(tracee, RegVersion::Original) == PR_getdents64 {
                    PR_getdents64
                } else {
                    PR_getdents
                };
                register_chained_syscall(
                    tracee,
                    sysnum,
                    peek_reg(tracee, RegVersion::Original, SYSARG_1),
                    original_start,
                    count,
                    0,
                    0,
                    0,
                );
            } else {
                let status = write_data(
                    tracee,
                    original_start,
                    copy.as_ptr(),
                    nleft as Word,
                );
                if status < 0 {
                    return status;
                }
                poke_reg(tracee, SYSARG_RESULT, nleft as Word);
            }
            0
        }
        _ => 0,
    }
}

/// `hidden_files_callback()`.
pub unsafe fn callback(extension: &mut Extension, event: &mut Event) -> c_int {
    match event {
        Event::Initialization(_) => {
            extension.filtered_sysnums = FILTERED_SYSNUMS.as_ptr();
            extension.nb_filtered_sysnums = FILTERED_SYSNUMS.len();
            0
        }
        Event::SyscallChainedExit | Event::SyscallExitEnd => {
            handle_getdents(crate::extension::tracee(extension))
        }
        _ => 0,
    }
}
