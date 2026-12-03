//! Port of `syscall/exit.c`.
//!
//! shortcut: the netlink, readlink, open-path remembering and mount exit
//! handlers are not ported yet; the handlers below cover the common cases.
//! Upgrade when the remaining blocks of `exit.c` are ported.

#![allow(dead_code, non_snake_case)]

use std::os::raw::c_int;
use crate::compat::Word;

use crate::chain::chain_next_syscall;
use crate::mem::{peek_word, write_data};
use crate::reg::{peek_reg, poke_reg, RegVersion, SYSARG_1, SYSARG_2, SYSARG_3, SYSARG_4, SYSARG_5, SYSARG_6, SYSARG_RESULT};
use crate::syscall::heap::translate_brk_exit;
use crate::syscall::rlimit::translate_setrlimit_exit;
use crate::syscall::statx::handle_statx_syscall;
use crate::syscall::socket::{
    finish_socket_bind, handle_getsockopt_exit_end, handle_socket_exit_end,
    translate_recvfrom_exit, translate_recvmsg_exit, translate_recvmmsg_exit, translate_sendmmsg_exit,
    translate_socketcall_exit,
};
use crate::syscall::netlink;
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
        PR_socket => {
            let result = peek_reg(tracee, RegVersion::Current, SYSARG_RESULT) as c_int;
            netlink::record_netlink_socket(tracee, result);
            let status = handle_socket_exit_end(tracee, false);
            if status < 0 {
                set_result(tracee, status);
            }
        }
        PR_bind => {
            let result = peek_reg(tracee, RegVersion::Current, SYSARG_RESULT) as c_int;
            let result = finish_socket_bind(tracee, result);
            set_result(tracee, result);
        }
        PR_connect => {
            let fd = peek_reg(tracee, RegVersion::Original, SYSARG_1) as c_int;
            if tracee.pending_netlink_connect {
                netlink::finish_fake_netlink_connect(tracee, fd);
            }
            let _ = finish_socket_bind(tracee, 0);
        }
        PR_accept | PR_accept4 => {
            let result = peek_reg(tracee, RegVersion::Current, SYSARG_RESULT) as c_int;
            if result >= 0 {
                let (address, size_addr, max_reg) = if sysnum == PR_accept {
                    (SYSARG_2, SYSARG_3, SYSARG_4)
                } else {
                    (SYSARG_3, SYSARG_4, SYSARG_6)
                };
                let status = translate_socketcall_exit(
                    tracee,
                    peek_reg(tracee, RegVersion::Original, address),
                    peek_reg(tracee, RegVersion::Modified, size_addr),
                    peek_reg(tracee, RegVersion::Modified, max_reg),
                );
                if status < 0 {
                    set_result(tracee, status);
                }
            }
        }
        PR_getsockname | PR_getpeername => {
            let status = translate_socketcall_exit(
                tracee,
                peek_reg(tracee, RegVersion::Original, SYSARG_2),
                peek_reg(tracee, RegVersion::Modified, SYSARG_3),
                peek_reg(tracee, RegVersion::Modified, SYSARG_4),
            );
            if status < 0 {
                set_result(tracee, status);
            }
        }
        PR_sendmmsg => {
            let vector = peek_reg(tracee, RegVersion::Original, SYSARG_2);
            let copy = peek_reg(tracee, RegVersion::Modified, SYSARG_2);
            let result = peek_reg(tracee, RegVersion::Current, SYSARG_RESULT) as c_int;
            if result > 0 && copy != vector {
                let _ = translate_sendmmsg_exit(tracee, vector, copy, result as Word);
            }
        }
        PR_recvfrom => {
            let result = peek_reg(tracee, RegVersion::Current, SYSARG_RESULT) as c_int;
            translate_recvfrom_exit(
                tracee,
                peek_reg(tracee, RegVersion::Original, SYSARG_5),
                peek_reg(tracee, RegVersion::Original, SYSARG_6),
                result,
            );
        }
        PR_recvmsg => {
            let result = peek_reg(tracee, RegVersion::Current, SYSARG_RESULT) as c_int;
            translate_recvmsg_exit(tracee, peek_reg(tracee, RegVersion::Original, SYSARG_2), result);
        }
        PR_recvmmsg => {
            let result = peek_reg(tracee, RegVersion::Current, SYSARG_RESULT) as c_int;
            let address = peek_reg(tracee, RegVersion::Original, SYSARG_2);
            translate_recvmmsg_exit(tracee, address, result);
        }
        PR_socketcall => {
            let address = peek_reg(tracee, RegVersion::Original, SYSARG_2);
            if address != 0 {
                let mut args = [0 as crate::compat::Word; 6];
                if crate::syscall::socket::peek_socketcall_args(tracee, address, &mut args, 6) > 0 {
                    match args[0] as c_int {
                        1 => {
                            let result = peek_reg(tracee, RegVersion::Current, SYSARG_RESULT) as c_int;
                            netlink::record_netlink_socket(tracee, result);
                        }
                        2 => {
                            let result = peek_reg(tracee, RegVersion::Current, SYSARG_RESULT) as c_int;
                            let status = finish_socket_bind(tracee, result);
                            set_result(tracee, status);
                        }
                        3 => {
                            let fd = args[0] as c_int;
                            if tracee.pending_netlink_connect {
                                netlink::finish_fake_netlink_connect(tracee, fd);
                            }
                        }
                        4 | 5 | 6 => {
                            let result = peek_reg(tracee, RegVersion::Current, SYSARG_RESULT) as c_int;
                            let (name, size) = match args[0] as c_int {
                                4 => (args[4], args[5]),
                                5 | 6 => (crate::mem::peek_word(tracee, args[1]), args[1] + 8),
                                _ => (0, 0),
                            };
                            translate_recvfrom_exit(tracee, name, size, result);
                        }
                        17 => {
                            let vector = args[1];
                            let copy = peek_reg(tracee, RegVersion::Modified, SYSARG_2);
                            let result = peek_reg(tracee, RegVersion::Current, SYSARG_RESULT) as c_int;
                            if result > 0 && copy != vector {
                                let _ = translate_sendmmsg_exit(tracee, vector, copy, result as Word);
                            }
                        }
                        18 => {
                            let status = translate_socketcall_exit(
                                tracee,
                                args[4],
                                args[5],
                                crate::mem::peek_word(tracee, args[5]),
                            );
                            let _ = status;
                        }
                        7 | 8 | 9 | 10 => {}
                        _ => {}
                    }
                }
            }
        }
        PR_getsockopt => {
            let status = handle_getsockopt_exit_end(tracee);
            let _ = status;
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
