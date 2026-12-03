//! Port of `syscall/exit.c`.
//!
//! shortcut: the netlink, readlink, open-path remembering and mount exit
//! handlers are not ported yet; the handlers below cover the common cases.
//! Upgrade when the remaining blocks of `exit.c` are ported.

#![allow(dead_code, non_snake_case)]

use std::os::raw::c_int;

use crate::chain::chain_next_syscall;
use crate::mem::{peek_word, write_data};
use crate::reg::{peek_reg, poke_reg, RegVersion, SYSARG_1, SYSARG_2, SYSARG_3, SYSARG_4, SYSARG_RESULT};
use crate::syscall::heap::translate_brk_exit;
use crate::syscall::rlimit::translate_setrlimit_exit;
use crate::syscall::statx::handle_statx_syscall;
use crate::sysnum::*;
use crate::tracee::Tracee;

fn set_result(tracee: &mut Tracee, status: c_int) {
    poke_reg(tracee, SYSARG_RESULT, status as crate::compat::Word);
}

/// `translate_syscall_exit()`.
pub fn translate_syscall_exit(tracee: &mut Tracee) {
    let status = crate::extension::notify_extensions(tracee, crate::extension::Event::SyscallExitStart);
    if status < 0 {
        set_result(tracee, status);
        let _ = crate::extension::notify_extensions(tracee, crate::extension::Event::SyscallExitEnd);
        return;
    }
    if status > 0 {
        return;
    }

    translate_syscall_exit_inner(tracee);

    let status = crate::extension::notify_extensions(tracee, crate::extension::Event::SyscallExitEnd);
    if status < 0 {
        set_result(tracee, status);
    }
}

fn translate_syscall_exit_inner(tracee: &mut Tracee) {
    let sysnum = get_sysnum(tracee, RegVersion::Original);

    match sysnum {
        PR_brk => translate_brk_exit(tracee),
        PR_execve | PR_execveat => crate::execve::translate_execve_exit(tracee),
        PR_getcwd => {
            let result = peek_reg(tracee, RegVersion::Current, SYSARG_RESULT) as c_int;
            if result >= 0 {
                let max_size = peek_reg(tracee, RegVersion::Original, SYSARG_2) as usize;
                let cwd = if tracee.fs.is_null() {
                    Vec::new()
                } else {
                    unsafe { (*tracee.fs).cwd.clone() }
                };
                if cwd.first() == Some(&b'/') && !cwd.is_empty() {
                    let mut size = cwd.len() + 1;
                    if size > max_size {
                        size = max_size;
                    }
                    let mut data = cwd;
                    data.push(0);
                    data.truncate(size);
                    let status = write_data(
                        tracee,
                        peek_reg(tracee, RegVersion::Original, SYSARG_1),
                        data.as_ptr(),
                        size as crate::compat::Word,
                    );
                    if status < 0 {
                        set_result(tracee, status);
                    } else {
                        set_result(tracee, size as c_int);
                    }
                } else {
                    set_result(tracee, -libc::ENOENT);
                }
            }
        }
        PR_statx => {
            let status = handle_statx_syscall(tracee, false);
            if status < 0 {
                set_result(tracee, status);
            }
        }
        PR_setrlimit => {
            let status = translate_setrlimit_exit(tracee, false);
            if status < 0 {
                set_result(tracee, status);
            }
        }
        PR_prlimit64 => {
            let status = translate_setrlimit_exit(tracee, true);
            if status < 0 {
                set_result(tracee, status);
            }
        }
        PR_rename | PR_renameat | PR_renameat2 => {
            // Keep the guest cwd in sync when it was renamed.
            let result = peek_reg(tracee, RegVersion::Current, SYSARG_RESULT) as c_int;
            if result == 0 && !tracee.fs.is_null() {
                let old = if sysnum == PR_rename {
                    peek_reg(tracee, RegVersion::Original, SYSARG_1)
                } else {
                    peek_reg(tracee, RegVersion::Original, SYSARG_2)
                };
                let new = if sysnum == PR_rename {
                    peek_reg(tracee, RegVersion::Original, SYSARG_2)
                } else {
                    peek_reg(tracee, RegVersion::Original, SYSARG_4)
                };
                let mut host_old = vec![0u8; crate::compat::PATH_MAX];
                let mut host_new = vec![0u8; crate::compat::PATH_MAX];
                let n1 = crate::mem::read_string(
                    tracee,
                    host_old.as_mut_ptr(),
                    old,
                    crate::compat::PATH_MAX as crate::compat::Word,
                );
                let n2 = crate::mem::read_string(
                    tracee,
                    host_new.as_mut_ptr(),
                    new,
                    crate::compat::PATH_MAX as crate::compat::Word,
                );
                if n1 >= 0 && n2 >= 0 {
                    let len1 = host_old.iter().position(|&c| c == 0).unwrap_or(0);
                    let len2 = host_new.iter().position(|&c| c == 0).unwrap_or(0);
                    if len1 > 0 && len2 > 0 {
                        let mut cwd = unsafe { (*tracee.fs).cwd.clone() };
                        let status = crate::path::substitute_path_prefix(
                            &mut cwd,
                            &host_old[..len1],
                            &host_new[..len2],
                        );
                        if status >= 0 {
                            unsafe { (*tracee.fs).cwd = cwd };
                        }
                    }
                }
            }
        }
        PR_pipe | PR_pipe2 => {
            let result = peek_reg(tracee, RegVersion::Current, SYSARG_RESULT) as c_int;
            if result == 0 {
                let address = peek_reg(tracee, RegVersion::Original, SYSARG_1);
                let mut fds = [0i32; 2];
                if crate::mem::read_data(
                    tracee,
                    fds.as_mut_ptr() as *mut u8,
                    address,
                    8,
                ) == 0
                {
                    crate::pipe_shadow::shadow_new_pipe(tracee.pid, fds[0]);
                }
            }
        }
        PR_uname => {
            // Nothing to fix on aarch64; x86_64 Abi2 is handled in enter.
        }
        PR_ioctl => {
            let cmd = peek_reg(tracee, RegVersion::Original, SYSARG_2) as u32;
            const TCGETS: u32 = 0x5401;
            const TCSETS: u32 = 0x5402;
            if cmd == TCGETS {
                // The enter stage made the kernel answer the guest's
                // original TCGETS; nothing to fix.
            } else if cmd == TCSETS + 1 {
                // The enter stage turned TCSETS into TCSETSW.
            }
        }
        _ => {}
    }

    let _ = peek_word;
    let _ = SYSARG_3;
    chain_next_syscall(tracee);
}
