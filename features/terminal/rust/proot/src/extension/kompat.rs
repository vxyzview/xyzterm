//! Port of `extension/kompat/kompat.c`: emulate the kernel behaviors of an
//! older release and virtualize `uname(2)`.

#![allow(dead_code, non_snake_case, non_upper_case_globals)]

use std::os::raw::{c_char, c_int};

use crate::abi::{get_abi, sizeof_word};
#[cfg(target_arch = "x86_64")]
use crate::abi::Abi;
use crate::auxv::{add_elf_aux_vector, fetch_elf_aux_vectors, get_elf_aux_vectors_address, push_elf_aux_vectors};
use crate::chain::{force_chain_final_result, register_chained_syscall};
use crate::compat::*;
use crate::extension::{
    tracee as tracee_of, Event, Extension, FilteredSysnum, FILTER_SYSEXIT, FILTERED_SYSNUM_END,
};
use crate::mem::{read_data, write_data};
use crate::note::{note, ERROR, USER, WARNING};
use crate::reg::{peek_reg, poke_reg, Reg, RegVersion, SYSARG_1, SYSARG_2, SYSARG_3, SYSARG_4, SYSARG_5, SYSARG_RESULT, STACK_POINTER};
use crate::sysnum::*;
use crate::talloc::{self, Ctx};
use crate::tracee::Tracee;

const fn kernel_version(major: i32, minor: i32, revision: i32) -> i32 {
    (major << 16) | (minor << 8) | revision
}
const MAX_ARG_SHIFT: usize = 2;
const AT_IGNORE: Word = 1;
const AT_HWCAP: Word = 16;
const AT_NO_AUTOMOUNT: Word = 0x800;
const F_DUPFD: c_int = 0;
const F_SETFD: c_int = 2;
const F_SETFL: c_int = 4;
const FD_CLOEXEC: c_int = 1;

#[derive(Clone, Copy)]
struct Shift {
    sysarg: Reg,
    nb_args: usize,
    offset: isize,
}

impl Shift {
    const NONE: Shift = Shift {
        sysarg: Reg::Sysarg1,
        nb_args: 0,
        offset: 0,
    };
}

#[derive(Clone, Copy)]
struct Modif {
    expected_release: i32,
    new_sysarg_num: Sysnum,
    shifts: [Shift; MAX_ARG_SHIFT],
}

impl Modif {
    const fn new(expected_release: i32, new_sysarg_num: Sysnum) -> Self {
        Modif {
            expected_release,
            new_sysarg_num,
            shifts: [Shift::NONE; MAX_ARG_SHIFT],
        }
    }
}

#[repr(C)]
pub struct Config {
    actual_release: i32,
    virtual_release: i32,
    utsname: libc::utsname,
    hwcap: Word,
}

fn reg_at(base: Reg, offset: isize) -> Reg {
    let index = base as isize + offset;
    match index {
        1 => Reg::Sysarg1,
        2 => Reg::Sysarg2,
        3 => Reg::Sysarg3,
        4 => Reg::Sysarg4,
        5 => Reg::Sysarg5,
        6 => Reg::Sysarg6,
        _ => base,
    }
}

fn needs_kompat(config: &Config, expected_release: i32) -> bool {
    expected_release > config.actual_release && expected_release <= config.virtual_release
}

fn modify_syscall(tracee: &mut Tracee, config: &Config, modif: &Modif) -> bool {
    if !needs_kompat(config, modif.expected_release) {
        return false;
    }
    let syscall = detranslate_sysnum(get_abi(tracee), modif.new_sysarg_num);
    if syscall == SYSCALL_AVOIDER {
        return false;
    }
    set_sysnum(tracee, modif.new_sysarg_num);
    for shift in modif.shifts.iter() {
        for j in 0..shift.nb_args {
            let arg = peek_reg(tracee, RegVersion::Current, reg_at(shift.sysarg, j as isize));
            poke_reg(tracee, reg_at(shift.sysarg, j as isize + shift.offset), arg);
        }
    }
    true
}

fn parse_kernel_release(release: &[u8]) -> i32 {
    let major;
    let mut minor = 0u32;
    let mut revision = 0u32;
    let mut index = 0usize;
    let parse = |index: &mut usize| -> u32 {
        let mut value = 0u32;
        while *index < release.len() && release[*index].is_ascii_digit() {
            value = value * 10 + (release[*index] - b'0') as u32;
            *index += 1;
        }
        value
    };
    major = parse(&mut index);
    if index < release.len() && release[index] == b'.' {
        index += 1;
        minor = parse(&mut index);
    }
    if index < release.len() && release[index] == b'.' {
        index += 1;
        revision = parse(&mut index);
    }
    kernel_version(major as i32, minor as i32, revision as i32)
}

fn discard_fd_flags(
    tracee: &mut Tracee,
    config: &Config,
    discarded_flags: i32,
    expected_release: i32,
    sysarg: Reg,
) {
    if !needs_kompat(config, expected_release) {
        return;
    }
    let flags = peek_reg(tracee, RegVersion::Current, sysarg);
    poke_reg(tracee, sysarg, flags & !(discarded_flags as Word));
}

fn handle_sysenter_end(tracee: &mut Tracee, config: &Config) -> c_int {
    match get_sysnum(tracee, RegVersion::Original) {
        PR_accept4 => {
            modify_syscall(
                tracee,
                config,
                &Modif::new(kernel_version(2, 6, 28), PR_accept),
            );
        }
        PR_dup3 => {
            if peek_reg(tracee, RegVersion::Current, SYSARG_1)
                == peek_reg(tracee, RegVersion::Current, SYSARG_2)
            {
                return -libc::EINVAL;
            }
            modify_syscall(
                tracee,
                config,
                &Modif::new(kernel_version(2, 6, 27), PR_dup2),
            );
        }
        PR_epoll_create1 => {
            let modified = modify_syscall(
                tracee,
                config,
                &Modif::new(kernel_version(2, 6, 27), PR_epoll_create),
            );
            if modified {
                poke_reg(tracee, SYSARG_1, 1);
            }
        }
        PR_epoll_pwait => {
            modify_syscall(
                tracee,
                config,
                &Modif::new(kernel_version(2, 6, 19), PR_epoll_wait),
            );
        }
        PR_eventfd2 => {
            let modified = modify_syscall(
                tracee,
                config,
                &Modif::new(kernel_version(2, 6, 27), PR_eventfd),
            );
            if modified {
                let flags = peek_reg(tracee, RegVersion::Current, SYSARG_2);
                if (flags & libc::EFD_SEMAPHORE as Word) != 0 {
                    return -libc::EINVAL;
                }
            }
        }
        PR_faccessat => {
            let mut modif = Modif::new(kernel_version(2, 6, 16), PR_access);
            modif.shifts[0] = Shift {
                sysarg: SYSARG_2,
                nb_args: 2,
                offset: -1,
            };
            modify_syscall(tracee, config, &modif);
        }
        PR_fchmodat => {
            let mut modif = Modif::new(kernel_version(2, 6, 16), PR_chmod);
            modif.shifts[0] = Shift {
                sysarg: SYSARG_2,
                nb_args: 2,
                offset: -1,
            };
            modify_syscall(tracee, config, &modif);
        }
        PR_fchownat => {
            let mut modif = Modif::new(kernel_version(2, 6, 16), PR_chown);
            modif.shifts[0] = Shift {
                sysarg: SYSARG_2,
                nb_args: 3,
                offset: -1,
            };
            let flags = peek_reg(tracee, RegVersion::Current, SYSARG_5);
            modif.new_sysarg_num = if (flags & AT_SYMLINK_NOFOLLOW as Word) != 0 {
                PR_lchown
            } else {
                PR_chown
            };
            modify_syscall(tracee, config, &modif);
        }
        PR_fcntl => {
            if !needs_kompat(config, kernel_version(2, 6, 24)) {
                return 0;
            }
            let command = peek_reg(tracee, RegVersion::Original, SYSARG_2);
            if command == F_DUPFD_CLOEXEC as Word {
                poke_reg(tracee, SYSARG_2, F_DUPFD as Word);
            }
        }
        PR_newfstatat | PR_fstatat64 => {
            let mut modif = Modif::new(kernel_version(2, 6, 16), PR_stat);
            modif.shifts[0] = Shift {
                sysarg: SYSARG_2,
                nb_args: 2,
                offset: -1,
            };
            let flags = peek_reg(tracee, RegVersion::Current, SYSARG_4);
            if (flags
                & !((AT_SYMLINK_NOFOLLOW | AT_NO_AUTOMOUNT | AT_EMPTY_PATH | 0x6000) as Word))
                != 0
            {
                return -libc::EINVAL;
            }
            #[cfg(target_arch = "x86_64")]
            {
                modif.new_sysarg_num = if (flags & AT_SYMLINK_NOFOLLOW as Word) != 0 {
                    if get_abi(tracee) != Abi::Abi2 {
                        PR_lstat
                    } else {
                        PR_lstat64
                    }
                } else if get_abi(tracee) != Abi::Abi2 {
                    PR_stat
                } else {
                    PR_stat64
                };
            }
            #[cfg(not(target_arch = "x86_64"))]
            {
                modif.new_sysarg_num = if (flags & AT_SYMLINK_NOFOLLOW as Word) != 0 {
                    PR_lstat64
                } else {
                    PR_stat64
                };
            }
            modify_syscall(tracee, config, &modif);
        }
        PR_futex => {
            if !needs_kompat(config, kernel_version(2, 6, 22)) || config.actual_release == 0 {
                return 0;
            }
            let operation = peek_reg(tracee, RegVersion::Current, SYSARG_2);
            if (operation & FUTEX_PRIVATE_FLAG as Word) == 0 {
                return 0;
            }
            if !warned_futex() {
                note(
                    Some(tracee),
                    WARNING,
                    USER,
                    &*format!(
                        "kompat: this kernel doesn't support private futexes \
                         and PRoot can't emulate them.  Expect some troubles..."
                    ),
                );
            }
            poke_reg(
                tracee,
                SYSARG_2,
                operation & !(FUTEX_PRIVATE_FLAG as Word),
            );
        }
        PR_futimesat => {
            let mut modif = Modif::new(kernel_version(2, 6, 16), PR_utimes);
            modif.shifts[0] = Shift {
                sysarg: SYSARG_2,
                nb_args: 2,
                offset: -1,
            };
            modify_syscall(tracee, config, &modif);
        }
        PR_inotify_init1 => {
            modify_syscall(
                tracee,
                config,
                &Modif::new(kernel_version(2, 6, 27), PR_inotify_init),
            );
        }
        PR_linkat => {
            let mut modif = Modif::new(kernel_version(2, 6, 16), PR_link);
            modif.shifts[0] = Shift {
                sysarg: SYSARG_2,
                nb_args: 1,
                offset: -1,
            };
            modif.shifts[1] = Shift {
                sysarg: SYSARG_4,
                nb_args: 1,
                offset: -2,
            };
            let flags = peek_reg(tracee, RegVersion::Current, SYSARG_5);
            if (flags & !(AT_SYMLINK_FOLLOW as Word)) != 0 {
                return -libc::EINVAL;
            }
            modify_syscall(tracee, config, &modif);
        }
        PR_mkdirat => {
            let mut modif = Modif::new(kernel_version(2, 6, 16), PR_mkdir);
            modif.shifts[0] = Shift {
                sysarg: SYSARG_2,
                nb_args: 2,
                offset: -1,
            };
            modify_syscall(tracee, config, &modif);
        }
        PR_mknodat => {
            let mut modif = Modif::new(kernel_version(2, 6, 16), PR_mknod);
            modif.shifts[0] = Shift {
                sysarg: SYSARG_2,
                nb_args: 3,
                offset: -1,
            };
            modify_syscall(tracee, config, &modif);
        }
        PR_openat => {
            let mut modif = Modif::new(kernel_version(2, 6, 16), PR_open);
            modif.shifts[0] = Shift {
                sysarg: SYSARG_2,
                nb_args: 3,
                offset: -1,
            };
            let modified = modify_syscall(tracee, config, &modif);
            discard_fd_flags(
                tracee,
                config,
                libc::O_CLOEXEC,
                kernel_version(2, 6, 23),
                if modified { SYSARG_2 } else { SYSARG_3 },
            );
        }
        PR_open => {
            discard_fd_flags(
                tracee,
                config,
                libc::O_CLOEXEC,
                kernel_version(2, 6, 23),
                SYSARG_2,
            );
        }
        PR_pipe2 => {
            modify_syscall(
                tracee,
                config,
                &Modif::new(kernel_version(2, 6, 27), PR_pipe),
            );
        }
        PR_pselect6 => {
            #[allow(unused_mut)]
            let mut modif = Modif::new(kernel_version(2, 6, 16), PR__newselect);
            #[cfg(target_arch = "x86_64")]
            {
                modif.new_sysarg_num = if get_abi(tracee) != Abi::Abi2 {
                    PR_select
                } else {
                    PR__newselect
                };
            }
            modify_syscall(tracee, config, &modif);
        }
        PR_readlinkat => {
            let mut modif = Modif::new(kernel_version(2, 6, 16), PR_readlink);
            modif.shifts[0] = Shift {
                sysarg: SYSARG_2,
                nb_args: 3,
                offset: -1,
            };
            modify_syscall(tracee, config, &modif);
        }
        PR_renameat => {
            let mut modif = Modif::new(kernel_version(2, 6, 16), PR_rename);
            modif.shifts[0] = Shift {
                sysarg: SYSARG_2,
                nb_args: 1,
                offset: -1,
            };
            modif.shifts[1] = Shift {
                sysarg: SYSARG_4,
                nb_args: 1,
                offset: -2,
            };
            modify_syscall(tracee, config, &modif);
        }
        PR_signalfd4 => {
            let modified = modify_syscall(
                tracee,
                config,
                &Modif::new(kernel_version(2, 6, 27), PR_signalfd),
            );
            if modified {
                poke_reg(tracee, SYSARG_4, 0);
            }
        }
        PR_socket | PR_socketpair | PR_timerfd_create => {
            discard_fd_flags(
                tracee,
                config,
                libc::O_CLOEXEC | libc::O_NONBLOCK,
                kernel_version(2, 6, 27),
                SYSARG_2,
            );
        }
        PR_symlinkat => {
            let mut modif = Modif::new(kernel_version(2, 6, 16), PR_symlink);
            modif.shifts[0] = Shift {
                sysarg: SYSARG_3,
                nb_args: 1,
                offset: -1,
            };
            modify_syscall(tracee, config, &modif);
        }
        PR_unlinkat => {
            let mut modif = Modif::new(kernel_version(2, 6, 16), PR_unlink);
            modif.shifts[0] = Shift {
                sysarg: SYSARG_2,
                nb_args: 1,
                offset: -1,
            };
            let flags = peek_reg(tracee, RegVersion::Current, SYSARG_3);
            modif.new_sysarg_num = if (flags & AT_REMOVEDIR as Word) != 0 {
                PR_rmdir
            } else {
                PR_unlink
            };
            modify_syscall(tracee, config, &modif);
        }
        _ => {}
    }
    0
}

fn warned_futex() -> bool {
    use std::sync::atomic::{AtomicBool, Ordering};
    static WARNED: AtomicBool = AtomicBool::new(false);
    !WARNED.swap(true, Ordering::Relaxed)
}

fn adjust_elf_auxv(tracee: &mut Tracee, config: &Config) {
    let vectors_address = get_elf_aux_vectors_address(tracee);
    if vectors_address == 0 {
        return;
    }
    let vectors = fetch_elf_aux_vectors(tracee, vectors_address);
    if vectors.is_null() {
        return;
    }

    let mut index = 0usize;
    loop {
        let vector = unsafe { *vectors.add(index) };
        if vector.r#type == AT_NULL {
            break;
        }
        match vector.r#type {
            AT_SYSINFO_EHDR | AT_SYSINFO => unsafe {
                (*vectors.add(index)).r#type = AT_IGNORE;
                (*vectors.add(index)).value = 0;
            },
            AT_HWCAP => {
                if config.hwcap != !0u64 as Word {
                    unsafe { (*vectors.add(index)).value = config.hwcap };
                }
            }
            AT_RANDOM => {
                if config.actual_release != 0 {
                    { push_elf_aux_vectors(tracee, vectors, vectors_address) };
                    return;
                }
            }
            _ => {}
        }
        index += 1;
    }

    if !needs_kompat(config, kernel_version(2, 6, 29)) {
        { push_elf_aux_vectors(tracee, vectors, vectors_address) };
        return;
    }

    let mut vectors_mut = vectors;
    if add_elf_aux_vector(&mut vectors_mut, AT_RANDOM, vectors_address) < 0 {
        { push_elf_aux_vectors(tracee, vectors, vectors_address) };
        return;
    }

    let stack_pointer = peek_reg(tracee, RegVersion::Current, STACK_POINTER);
    let size = vectors_address - stack_pointer;
    let argv_envp = talloc::talloc_size(tracee.ctx, size as usize);
    if argv_envp.is_null() {
        { push_elf_aux_vectors(tracee, vectors, vectors_address) };
        return;
    }
    if read_data(tracee, argv_envp, stack_pointer, size) < 0 {
        { push_elf_aux_vectors(tracee, vectors, vectors_address) };
        return;
    }

    let word = 2 * sizeof_word(tracee) as Word;
    let stack_pointer = stack_pointer - word;
    let vectors_address = vectors_address - word;
    poke_reg(tracee, STACK_POINTER, stack_pointer);
    if write_data(tracee, stack_pointer, argv_envp, size) < 0 {
        return;
    }
    { push_elf_aux_vectors(tracee, vectors_mut, vectors_address) };
}

fn emulate_fd_flags(tracee: &mut Tracee, fd: Word, sysarg: Reg, emulated_flags: c_int) {
    let flags = peek_reg(tracee, RegVersion::Original, sysarg);
    if flags == 0 {
        return;
    }
    if (emulated_flags as Word & flags & libc::O_CLOEXEC as Word) != 0 {
        register_chained_syscall(
            tracee,
            PR_fcntl,
            fd,
            F_SETFD as Word,
            FD_CLOEXEC as Word,
            0,
            0,
            0,
        );
    }
    if (emulated_flags as Word & flags & libc::O_NONBLOCK as Word) != 0 {
        register_chained_syscall(
            tracee,
            PR_fcntl,
            fd,
            F_SETFL as Word,
            libc::O_NONBLOCK as Word,
            0,
            0,
            0,
        );
    }
    force_chain_final_result(tracee, peek_reg(tracee, RegVersion::Current, SYSARG_RESULT));
}

fn handle_sysexit_end(tracee: &mut Tracee, config: &mut Config) -> c_int {
    let result = peek_reg(tracee, RegVersion::Current, SYSARG_RESULT);
    if (result as c_int) < 0 {
        return 0;
    }
    let sysnum = get_sysnum(tracee, RegVersion::Original);
    match sysnum {
        PR_uname => {
            let address = peek_reg(tracee, RegVersion::Original, SYSARG_1);
            let size = std::mem::size_of::<libc::utsname>() as Word;
            write_data(
                tracee,
                address,
                &config.utsname as *const libc::utsname as *const u8,
                size,
            )
        }
        PR_setdomainname | PR_sethostname => {
            let target = if sysnum == PR_setdomainname {
                &mut config.utsname.domainname
            } else {
                &mut config.utsname.nodename
            };
            let length = peek_reg(tracee, RegVersion::Original, SYSARG_2) as usize;
            if length > target.len() - 1 {
                return -libc::EINVAL;
            }
            let address = peek_reg(tracee, RegVersion::Original, SYSARG_1);
            let status = read_data(tracee, target.as_mut_ptr() as *mut u8, address, length as Word);
            if status < 0 {
                return status;
            }
            target[length] = 0;
            0
        }
        PR_accept4 => {
            if get_sysnum(tracee, RegVersion::Modified) == PR_accept {
                emulate_fd_flags(
                    tracee,
                    result,
                    SYSARG_4,
                    libc::O_CLOEXEC | libc::O_NONBLOCK,
                );
            }
            0
        }
        PR_dup3 => {
            if get_sysnum(tracee, RegVersion::Modified) == PR_dup2 {
                emulate_fd_flags(
                    tracee,
                    peek_reg(tracee, RegVersion::Original, SYSARG_2),
                    SYSARG_3,
                    libc::O_CLOEXEC | libc::O_NONBLOCK,
                );
            }
            0
        }
        PR_epoll_create1 => {
            if get_sysnum(tracee, RegVersion::Modified) == PR_epoll_create {
                emulate_fd_flags(
                    tracee,
                    result,
                    SYSARG_1,
                    libc::O_CLOEXEC | libc::O_NONBLOCK,
                );
            }
            0
        }
        PR_eventfd2 => {
            if get_sysnum(tracee, RegVersion::Modified) == PR_eventfd {
                emulate_fd_flags(
                    tracee,
                    result,
                    SYSARG_2,
                    libc::O_CLOEXEC | libc::O_NONBLOCK,
                );
            }
            0
        }
        PR_fcntl => {
            if !needs_kompat(config, kernel_version(2, 6, 24)) {
                return 0;
            }
            let command = peek_reg(tracee, RegVersion::Original, SYSARG_2);
            if command != F_DUPFD_CLOEXEC as Word {
                return 0;
            }
            register_chained_syscall(
                tracee,
                PR_fcntl,
                result,
                F_SETFD as Word,
                FD_CLOEXEC as Word,
                0,
                0,
                0,
            );
            force_chain_final_result(tracee, peek_reg(tracee, RegVersion::Current, SYSARG_RESULT));
            0
        }
        PR_inotify_init1 => {
            if get_sysnum(tracee, RegVersion::Modified) == PR_inotify_init {
                emulate_fd_flags(
                    tracee,
                    result,
                    SYSARG_1,
                    libc::O_CLOEXEC | libc::O_NONBLOCK,
                );
            }
            0
        }
        PR_open => {
            if needs_kompat(config, kernel_version(2, 6, 23)) {
                emulate_fd_flags(tracee, result, SYSARG_2, libc::O_CLOEXEC);
            }
            0
        }
        PR_openat => {
            if needs_kompat(config, kernel_version(2, 6, 23)) {
                emulate_fd_flags(tracee, result, SYSARG_3, libc::O_CLOEXEC);
            }
            0
        }
        PR_pipe2 => {
            if get_sysnum(tracee, RegVersion::Modified) != PR_pipe {
                return 0;
            }
            let mut fds = [0 as c_int; 2];
            if read_data(
                tracee,
                fds.as_mut_ptr() as *mut u8,
                peek_reg(tracee, RegVersion::Modified, SYSARG_1),
                std::mem::size_of::<[c_int; 2]>() as Word,
            ) < 0
            {
                return 0;
            }
            emulate_fd_flags(tracee, fds[0] as Word, SYSARG_2, libc::O_CLOEXEC | libc::O_NONBLOCK);
            emulate_fd_flags(tracee, fds[1] as Word, SYSARG_2, libc::O_CLOEXEC | libc::O_NONBLOCK);
            0
        }
        PR_signalfd4 => {
            if get_sysnum(tracee, RegVersion::Modified) == PR_signalfd {
                emulate_fd_flags(
                    tracee,
                    result,
                    SYSARG_4,
                    libc::O_CLOEXEC | libc::O_NONBLOCK,
                );
            }
            0
        }
        PR_socket | PR_timerfd_create => {
            if needs_kompat(config, kernel_version(2, 6, 27)) {
                emulate_fd_flags(
                    tracee,
                    result,
                    SYSARG_2,
                    libc::O_CLOEXEC | libc::O_NONBLOCK,
                );
            }
            0
        }
        PR_socketpair => {
            if !needs_kompat(config, kernel_version(2, 6, 27)) {
                return 0;
            }
            let mut fds = [0 as c_int; 2];
            if read_data(
                tracee,
                fds.as_mut_ptr() as *mut u8,
                peek_reg(tracee, RegVersion::Modified, SYSARG_4),
                std::mem::size_of::<[c_int; 2]>() as Word,
            ) < 0
            {
                return 0;
            }
            emulate_fd_flags(tracee, fds[0] as Word, SYSARG_2, libc::O_CLOEXEC | libc::O_NONBLOCK);
            emulate_fd_flags(tracee, fds[1] as Word, SYSARG_2, libc::O_CLOEXEC | libc::O_NONBLOCK);
            0
        }
        _ => 0,
    }
}

fn parse_utsname(config: &mut Config, string: &[u8]) -> c_int {
    let mut utsname: libc::utsname = unsafe { std::mem::zeroed() };
    let status = unsafe { libc::uname(&mut utsname) };
    if status < 0 || std::env::var_os("PROOT_FORCE_KOMPAT").is_some() {
        config.actual_release = 0;
    } else {
        let release = unsafe { std::ffi::CStr::from_ptr(utsname.release.as_ptr()) };
        config.actual_release = parse_kernel_release(release.to_bytes());
    }

    if string.first() == Some(&b'\\') {
        let parts: Vec<&[u8]> = string[1..].split(|&byte| byte == b'\\').collect();
        if parts.len() < 7 {
            note(
                None,
                ERROR,
                USER,
                &*format!("can't find hwcap field in '{}'", String::from_utf8_lossy(string)),
            );
            return -1;
        }
        copy_cstr(&mut config.utsname.sysname, parts[0]);
        copy_cstr(&mut config.utsname.nodename, parts[1]);
        copy_cstr(&mut config.utsname.release, parts[2]);
        copy_cstr(&mut config.utsname.version, parts[3]);
        copy_cstr(&mut config.utsname.machine, parts[4]);
        copy_cstr(&mut config.utsname.domainname, parts[5]);
        let text = std::str::from_utf8(parts[6]).unwrap_or("");
        let hex_end = text.find('\\').unwrap_or(text.len());
        match u64::from_str_radix(&text[..hex_end], 16) {
            Ok(value) => config.hwcap = value as Word,
            _ => {
                note(
                    None,
                    ERROR,
                    USER,
                    &*format!("can't find hwcap field in '{}'", String::from_utf8_lossy(string)),
                );
                return -1;
            }
        }
    } else {
        config.utsname = utsname;
        let length = string.len().min(config.utsname.release.len() - 1);
        for i in 0..length {
            config.utsname.release[i] = string[i] as c_char;
        }
        config.utsname.release[length] = 0;
        config.hwcap = !0u64 as Word;
    }

    let release = unsafe { std::ffi::CStr::from_ptr(config.utsname.release.as_ptr()) };
    config.virtual_release = parse_kernel_release(release.to_bytes());
    0
}

fn copy_cstr(target: &mut [c_char; 65], value: &[u8]) {
    let length = value.len().min(target.len() - 1);
    for i in 0..length {
        target[i] = value[i] as c_char;
    }
    target[length] = 0;
}

const CANDIDATE_SYSNUMS: [(Sysnum, i32); 34] = [
    (PR_accept4, kernel_version(2, 6, 28)),
    (PR_dup3, kernel_version(2, 6, 27)),
    (PR_epoll_create1, kernel_version(2, 6, 27)),
    (PR_epoll_pwait, 0),
    (PR_eventfd2, kernel_version(2, 6, 27)),
    (PR_execve, 0),
    (PR_faccessat, 0),
    (PR_fchmodat, 0),
    (PR_fchownat, 0),
    (PR_fcntl, kernel_version(2, 6, 24)),
    (PR_fstatat64, 0),
    (PR_futimesat, 0),
    (PR_futex, kernel_version(2, 6, 22)),
    (PR_inotify_init1, kernel_version(2, 6, 27)),
    (PR_linkat, 0),
    (PR_mkdirat, 0),
    (PR_mknodat, 0),
    (PR_newfstatat, 0),
    (PR_open, 0),
    (PR_openat, 0),
    (PR_openat, 0),
    (PR_pipe2, kernel_version(2, 6, 27)),
    (PR_pselect6, 0),
    (PR_readlinkat, 0),
    (PR_renameat, 0),
    (PR_setdomainname, 0),
    (PR_sethostname, 0),
    (PR_signalfd4, kernel_version(2, 6, 27)),
    (PR_socket, kernel_version(2, 6, 27)),
    (PR_socketpair, kernel_version(2, 6, 27)),
    (PR_symlinkat, 0),
    (PR_timerfd_create, kernel_version(2, 6, 27)),
    (PR_uname, 0),
    (PR_unlinkat, 0),
];

fn new_filtered_sysnums(extension: &mut Extension, config: &Config) -> *mut FilteredSysnum {
    let mut values: Vec<(Sysnum, Word)> = Vec::new();
    for (sysnum, expected_release) in CANDIDATE_SYSNUMS {
        if expected_release != 0 && !needs_kompat(config, expected_release) {
            continue;
        }
        if sysnum == PR_futex && config.actual_release == 0 {
            continue;
        }
        if values.iter().any(|(value, _)| *value == sysnum) {
            continue;
        }
        let flags = match sysnum {
            PR_accept4 | PR_dup3 | PR_epoll_create1 | PR_eventfd2 | PR_execve | PR_fcntl
            | PR_inotify_init1 | PR_open | PR_openat | PR_pipe2 | PR_setdomainname
            | PR_sethostname | PR_signalfd4 | PR_socket | PR_socketpair | PR_timerfd_create
            | PR_uname => FILTER_SYSEXIT,
            _ => 0,
        };
        values.push((sysnum, flags));
    }
    let array = talloc::talloc_array_size(
        extension as *mut Extension as Ctx,
        std::mem::size_of::<FilteredSysnum>(),
        values.len() + 1,
    ) as *mut FilteredSysnum;
    if array.is_null() {
        return std::ptr::null_mut();
    }
    for (i, (value, flags)) in values.iter().enumerate() {
        unsafe {
            (*array.add(i)).value = *value;
            (*array.add(i)).flags = *flags;
        }
    }
    unsafe {
        (*array.add(values.len())).value = FILTERED_SYSNUM_END.value;
        (*array.add(values.len())).flags = 0;
        extension.filtered_sysnums = array;
        extension.nb_filtered_sysnums = values.len() + 1;
    }
    array
}

pub unsafe fn callback(extension: &mut Extension, event: &mut Event) -> c_int {
    match event {
        Event::Initialization(argument) => {
            let config = talloc::talloc_zero_size(
                extension as *mut Extension as Ctx,
                std::mem::size_of::<Config>(),
            )
                as *mut Config;
            if config.is_null() {
                return -1;
            }
            (*extension).config = config as Ctx;
            let string = argument.as_deref().unwrap_or(b"");
            if parse_utsname(&mut *config, string) < 0 {
                return -1;
            }
            if new_filtered_sysnums(extension, &*config).is_null() {
                return -1;
            }
            0
        }
        Event::SyscallEnterEnd(status) => {
            if *status < 0 {
                return 0;
            }
            let tracee = tracee_of(extension);
            let config = &mut *((*extension).config as *mut Config);
            handle_sysenter_end(tracee, config)
        }
        Event::SyscallExitEnd => {
            let tracee = tracee_of(extension);
            let config = &mut *((*extension).config as *mut Config);
            handle_sysexit_end(tracee, config)
        }
        Event::SyscallExitStart => {
            let tracee = tracee_of(extension);
            let config = &mut *((*extension).config as *mut Config);
            let result = peek_reg(tracee, RegVersion::Current, SYSARG_RESULT);
            if (result as c_int) >= 0 && get_sysnum(tracee, RegVersion::Original) == PR_execve {
                adjust_elf_auxv(tracee, config);
            }
            0
        }
        _ => 0,
    }
}

// Silence unused-import warnings for constants used only through the glob.
const _: Word = AT_NULL;
const _: Word = SYSCALL_AVOIDER;
