//! Port of `syscall/exit.c`: socket/netlink replies, readlink detranslation,
//! open-path remembering, auxv patches, statfs magic and chroot emulation.

#![allow(dead_code, non_snake_case)]

use std::os::raw::c_int;
use crate::compat::{Word, PATH_MAX};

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

fn patch_auxv_execfn(tracee: &Tracee, data: &mut [u8]) {
    let word = if crate::abi::is_32on64_mode(tracee) { 4 } else { 8 };
    let mut offset = 0;
    while offset + word * 2 <= data.len() {
        let typ = Word::from_ne_bytes(data[offset..offset + word].try_into().unwrap());
        if typ == 31 {
            let value = tracee.execfn_addr as u64;
            if word == 8 {
                data[offset + word..offset + word + 8].copy_from_slice(&value.to_ne_bytes());
            } else {
                data[offset + word..offset + word + 4].copy_from_slice(&(value as u32).to_ne_bytes());
            }
            return;
        }
        if typ == 0 {
            return;
        }
        offset += word * 2;
    }
}

fn parse_proc_fd(path: &[u8]) -> Option<(i32, i32)> {
    let mut fields = path.split(|&b| b == b'/');
    if fields.next() != Some(b"") || fields.next() != Some(b"proc") {
        return None;
    }
    let pid = std::str::from_utf8(fields.next()?).ok()?.parse().ok()?;
    if fields.next() != Some(b"fd") {
        return None;
    }
    let fd = std::str::from_utf8(fields.next()?).ok()?.parse().ok()?;
    if fields.next().is_some() {
        return None;
    }
    Some((pid, fd))
}

/// Output speed in baud encoded by the CBAUD/CBAUDEX bits of a `c_cflag`
/// (asm-generic values, shared by arm and aarch64).
fn termios_baud(cflag: u32) -> u32 {
    match cflag & 0o010017 {
        0o000000 => 0,
        0o000001 => 50,
        0o000002 => 75,
        0o000003 => 110,
        0o000004 => 134,
        0o000005 => 150,
        0o000006 => 200,
        0o000007 => 300,
        0o000010 => 600,
        0o000011 => 1200,
        0o000012 => 1800,
        0o000013 => 2400,
        0o000014 => 4800,
        0o000015 => 9600,
        0o000016 => 19200,
        0o000017 => 38400,
        0o010001 => 57600,
        0o010002 => 115200,
        0o010003 => 230400,
        0o010004 => 460800,
        0o010005 => 500000,
        0o010006 => 576000,
        0o010007 => 921600,
        0o010010 => 1000000,
        0o010011 => 1152000,
        0o010012 => 1500000,
        0o010013 => 2000000,
        0o010014 => 2500000,
        0o010015 => 3000000,
        0o010016 => 3500000,
        0o010017 => 4000000,
        // BOTHER with no encoded rate: a pty ignores the speed anyway.
        _ => 38400,
    }
}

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
        PR_bind | PR_connect => {
            // The substitute of a fake netlink socket was connected to
            // PRoot instead, see connect_fake_netlink_socket().
            if tracee.pending_netlink_connect {
                let fd = peek_reg(tracee, RegVersion::Original, SYSARG_1) as c_int;
                netlink::finish_fake_netlink_connect(tracee, fd);
            }
            if !tracee.pending_bind.is_null() {
                let result = peek_reg(tracee, RegVersion::Current, SYSARG_RESULT) as c_int;
                let status = finish_socket_bind(tracee, result);
                set_result(tracee, status);
            }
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
        PR_open | PR_openat | PR_openat2 => {
            let result = peek_reg(tracee, RegVersion::Current, SYSARG_RESULT) as c_int;
            if !tracee.opened_guest_path.is_null() {
                if result >= 0 {
                    let guest = unsafe { std::ffi::CStr::from_ptr(tracee.opened_guest_path) }.to_bytes();
                    crate::path::remember_fd_path(tracee, tracee.pid, result, guest);
                }
                { crate::talloc::talloc_free(tracee.opened_guest_path as crate::talloc::Ctx) };
                tracee.opened_guest_path = std::ptr::null_mut();
            }
            if result >= 0 {
                let mut path = Vec::new();
                let reg = if sysnum == PR_open { SYSARG_1 } else { SYSARG_2 };
                if crate::syscall::syscall::get_sysarg_path(tracee, &mut path, reg) >= 0 && path == b"/proc/self/auxv" {
                    tracee.auxv_fd = result;
                    tracee.sysexit_pending = true;
                    tracee.restart_how = crate::compat::PTRACE_SYSCALL as i32;
                }
            }
        }
        PR_readlink | PR_readlinkat => {
            let result = peek_reg(tracee, RegVersion::Current, SYSARG_RESULT) as c_int;
            if result >= 0 {
                let old_size = result as usize;
                let (output, max_size, input) = if sysnum == PR_readlink {
                    (peek_reg(tracee, RegVersion::Original, SYSARG_2), peek_reg(tracee, RegVersion::Original, SYSARG_3), peek_reg(tracee, RegVersion::Modified, SYSARG_1))
                } else {
                    (peek_reg(tracee, RegVersion::Original, SYSARG_3), peek_reg(tracee, RegVersion::Original, SYSARG_4), peek_reg(tracee, RegVersion::Modified, SYSARG_2))
                };
                let max_size = max_size.min(PATH_MAX as Word);
                if max_size == 0 {
                    set_result(tracee, -libc::EINVAL);
                } else {
                    let mut referee = vec![0u8; PATH_MAX + 1];
                    if crate::mem::read_data(tracee, referee.as_mut_ptr(), output, old_size as Word) < 0 {
                        set_result(tracee, -libc::EFAULT);
                    } else {
                        referee[old_size] = 0;
                        let mut referer = vec![0u8; PATH_MAX];
                        let read_status = crate::syscall::syscall::read_path(tracee, &mut referer, input);
                        if read_status < 0 {
                            set_result(tracee, read_status);
                            return;
                        }
                        referer.truncate(read_status as usize);
                        if referer.len() >= PATH_MAX {
                            set_result(tracee, -libc::ENAMETOOLONG);
                        } else {
                            let mut proc_pid = 0i32;
                            let mut proc_fd = -1i32;
                            if referer.len() == 1 {
                                let dirfd = peek_reg(tracee, RegVersion::Original, SYSARG_1) as c_int;
                                if sysnum == PR_readlink || dirfd < 0 {
                                    set_result(tracee, -libc::EBADF);
                                    return;
                                }
                                proc_pid = tracee.pid;
                                proc_fd = dirfd;
                                let mut link = vec![0u8; PATH_MAX];
                                let status = crate::path::readlink_proc_pid_fd(tracee.pid, dirfd, &mut link);
                                if status < 0 {
                                    set_result(tracee, status);
                                    return;
                                }
                                referer = link;
                            } else if let Some((pid, fd)) = parse_proc_fd(&referer) {
                                proc_pid = pid;
                                proc_fd = fd;
                            }
                            let mut old_size = old_size;
                            if old_size == max_size as usize {
                                let link = vec![0u8; PATH_MAX];
                                let mut link = link;
                                let c_referer = crate::path::cstring(&referer);
                                let n = unsafe { libc::readlink(c_referer.as_ptr(), link.as_mut_ptr() as *mut libc::c_char, PATH_MAX - 1) };
                                if n > 0 {
                                    link.truncate(n as usize);
                                    referee[..n as usize].copy_from_slice(&link[..n as usize]);
                                    referee[n as usize] = 0;
                                    old_size = n as usize;
                                }
                            }
                            if proc_fd >= 0 {
                                let mut state = crate::extension::ReadlinkProcFdState {
                                    pid: proc_pid,
                                    fd: proc_fd,
                                    host_path: referee.as_mut_ptr() as *mut libc::c_char,
                                    substituted: false,
                                };
                                let status = crate::extension::notify_extensions(tracee, crate::extension::Event::ReadlinkProcFd(&mut state));
                                if status < 0 {
                                    set_result(tracee, status);
                                    return;
                                }
                            }
                            let mut guest = referee[..old_size].to_vec();
                            let status = crate::path::detranslate_path(tracee, &mut guest, Some(&referer));
                            if status < 0 {
                                set_result(tracee, status);
                            } else if status == 0 {
                                // Symmetric binding.
                            } else {
                                let mut size = guest.len() + 1;
                                guest.push(0);
                                if size > max_size as usize { size = max_size as usize; }
                                let written = crate::mem::write_data(tracee, output, guest.as_ptr(), size as Word);
                                if written < 0 {
                                    set_result(tracee, written);
                                } else {
                                    set_result(tracee, (size - 1) as c_int);
                                }
                            }
                        }
                    }
                }
            }
        }
        PR_statfs | PR_statfs64 => {
            let result = peek_reg(tracee, RegVersion::Current, SYSARG_RESULT) as c_int;
            if result == 0 {
                let mut path = Vec::new();
                if crate::syscall::syscall::get_sysarg_path(tracee, &mut path, SYSARG_1) >= 0
                    && path.starts_with(b"/dev/shm")
                {
                    let address = peek_reg(tracee, RegVersion::Original, if sysnum == PR_statfs { SYSARG_2 } else { SYSARG_3 });
                    let magic: u32 = 0x01021994;
                    let _ = crate::mem::write_data(tracee, address, &magic as *const u32 as *const u8, 4);
                }
            }
        }
        PR_read => {
            let fd = peek_reg(tracee, RegVersion::Original, SYSARG_1) as c_int;
            let result = peek_reg(tracee, RegVersion::Current, SYSARG_RESULT) as c_int;
            if fd == tracee.auxv_fd && result > 0 {
                let address = peek_reg(tracee, RegVersion::Original, SYSARG_2);
                let mut data = vec![0u8; result as usize];
                if crate::mem::read_data(tracee, data.as_mut_ptr(), address, result as Word) >= 0 {
                    patch_auxv_execfn(tracee, &mut data);
                    let word = std::mem::size_of::<Word>();
                    let mut offset = 0;
                    while offset + word * 2 <= data.len() {
                        let typ = Word::from_ne_bytes(data[offset..offset + word].try_into().unwrap());
                        if typ == 31 {
                            let value = tracee.execfn_addr as u64;
                            let bytes = if word == 8 { value.to_ne_bytes().to_vec() } else { (value as u32).to_ne_bytes().to_vec() };
                            if crate::mem::write_data(tracee, address + (offset + word) as Word, bytes.as_ptr(), word as Word) < 0 {
                                break;
                            }
                        }
                        if typ == 0 {
                            break;
                        }
                        offset += word * 2;
                    }
                }
                tracee.sysexit_pending = true;
                tracee.restart_how = crate::compat::PTRACE_SYSCALL as i32;
            }
        }
        PR_chroot => {
            let result = peek_reg(tracee, RegVersion::Current, SYSARG_RESULT) as c_int;
            if result == 0 || result == -libc::EPERM {
                let status = crate::syscall::enter::apply_emulated_chroot(tracee, 0, result == 0);
                set_result(tracee, status);
            }
        }
        PR_chdir | PR_fchdir => {
            // Commit the guest cwd chosen by the enter stage, if the kernel
            // accepted the host directory.
            let result = peek_reg(tracee, RegVersion::Current, SYSARG_RESULT) as c_int;
            if !tracee.fs.is_null() {
                let pending = unsafe { std::mem::take(&mut (*tracee.fs).pending_cwd) };
                if result == 0 && !pending.is_empty() {
                    unsafe { (*tracee.fs).cwd = pending };
                }
            }
        }
        PR_unshare | PR_setns | PR_mount | PR_umount | PR_umount2 | PR_pivot_root => {
            // Emulated inside PRoot; never hide an error already decided by
            // the enter stage.
            let enter_status = tracee.status;
            set_result(tracee, if enter_status < 0 { enter_status } else { 0 });
        }
        PR_ptrace => {
            let status = unsafe { crate::ptrace::translate_ptrace_exit(tracee) };
            set_result(tracee, status);
        }
        PR_wait4 | PR_waitpid => {
            if tracee.as_ptracer.waits_in == crate::tracee::WaitsIn::WaitsInProot {
                let status = crate::wait::translate_wait_exit(tracee);
                set_result(tracee, status);
            }
        }
        PR_utime => {
            let result = peek_reg(tracee, RegVersion::Current, SYSARG_RESULT) as c_int;
            if result == -libc::ENOSYS {
                crate::seccomp::fix_and_restart_enosys_syscall(tracee);
            }
        }
        PR_prctl => {
            let result = peek_reg(tracee, RegVersion::Current, SYSARG_RESULT) as c_int;
            let option = peek_reg(tracee, RegVersion::Original, SYSARG_1) as c_int;
            if option == crate::compat::PR_GET_AUXV && result > 0 {
                let address = peek_reg(tracee, RegVersion::Original, SYSARG_2);
                let mut data = vec![0u8; result as usize];
                if crate::mem::read_data(tracee, data.as_mut_ptr(), address, result as Word) >= 0 {
                    let word = if crate::abi::is_32on64_mode(tracee) { 4 } else { 8 };
                    let mut offset = 0;
                    while offset + word * 2 <= data.len() {
                        let typ = Word::from_ne_bytes(data[offset..offset + word].try_into().unwrap());
                        if typ == 31 {
                            crate::mem::poke_word(tracee, address + (offset + word) as Word, tracee.execfn_addr);
                            break;
                        }
                        if typ == 0 {
                            break;
                        }
                        offset += word * 2;
                    }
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
            // The enter stage turned TCGETS2 into the classic TCGETS (see
            // translate_syscall_enter). The kernel filled the first 36 bytes
            // of the guest's `struct termios2`; add c_ispeed and c_ospeed.
            const TCGETS2: u32 = 0x802c542a;
            let cmd = peek_reg(tracee, RegVersion::Original, SYSARG_2) as u32;
            if cmd == TCGETS2 {
                let result = peek_reg(tracee, RegVersion::Current, SYSARG_RESULT) as c_int;
                if result == 0 {
                    let argp = peek_reg(tracee, RegVersion::Original, SYSARG_3);
                    let mut cflag = [0u8; 4];
                    // c_iflag, c_oflag, c_cflag: c_cflag sits at offset 8.
                    if crate::mem::read_data(tracee, cflag.as_mut_ptr(), argp + 8, 4) >= 0 {
                        let baud = termios_baud(u32::from_ne_bytes(cflag));
                        let mut speeds = [0u8; 8];
                        speeds[..4].copy_from_slice(&baud.to_ne_bytes());
                        speeds[4..].copy_from_slice(&baud.to_ne_bytes());
                        let status = write_data(tracee, argp + 36, speeds.as_ptr(), 8);
                        if status < 0 {
                            set_result(tracee, status);
                        }
                    }
                }
            }
        }
        _ => {}
    }

    let _ = peek_word;
    let _ = SYSARG_3;
    chain_next_syscall(tracee);
}
