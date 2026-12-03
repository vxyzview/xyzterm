//! Port of `syscall/seccomp.c` and `tracee/seccomp.c`: BPF filter construction,
//! filtered-syscall bookkeeping and `PTRACE_EVENT_SECCOMP`/`SIGSYS` handling.

use std::os::raw::c_int;

use crate::compat::Word;
use crate::mem::{alloc_mem, read_data, write_data};
use crate::reg::{peek_reg, poke_reg};
use crate::tracee::Tracee;

/// `FILTER_SYSEXIT`: this syscall has to be handled at both its stages.
pub const FILTER_SYSEXIT: u32 = 1 << 0;

const BPF_LD: u16 = 0x00;
const BPF_W: u16 = 0x00;
const BPF_ABS: u16 = 0x20;
const BPF_JMP: u16 = 0x05;
const BPF_JEQ: u16 = 0x10;
const BPF_K: u16 = 0x00;
const BPF_JA: u16 = 0x04;
const BPF_RET: u16 = 0x06;
const SECCOMP_RET_KILL: u32 = 0x0000_0000;
const SECCOMP_RET_TRACE: u32 = 0x7ff0_0000;
const SECCOMP_RET_ALLOW: u32 = 0x7fff_0000;
const SECCOMP_RET_DATA: u32 = 0x0000_ffff;

#[allow(dead_code)] // used only when building for x86_64
const AUDIT_ARCH_I386: u32 = 0x4000_0003;
#[allow(dead_code)] // used only when building for x86_64
const AUDIT_ARCH_X86_64: u32 = 0xc000_003e;
#[allow(dead_code)]
const AUDIT_ARCH_ARM: u32 = 0x4000_0028;
#[allow(dead_code)] // used only when building for aarch64
const AUDIT_ARCH_AARCH64: u32 = 0xc000_00b7;

use crate::abi::Abi;
use crate::compat::SYSCALL_AVOIDER;
use crate::extension::FilteredSysnum;
use crate::sysnum_tables::PR_void;
use crate::sysnum::{detranslate_sysnum, Sysnum};
use crate::sysnum_tables::*;

struct SeccompArch {
    value: u32,
    abis: &'static [Abi],
}

#[cfg(target_arch = "x86_64")]
const SECCOMP_ARCHS: &[SeccompArch] = &[
    SeccompArch {
        value: AUDIT_ARCH_X86_64,
        abis: &[Abi::Default, Abi::Abi3],
    },
    SeccompArch {
        value: AUDIT_ARCH_I386,
        abis: &[Abi::Abi2],
    },
];

#[cfg(target_arch = "aarch64")]
const SECCOMP_ARCHS: &[SeccompArch] = &[
    SeccompArch {
        value: AUDIT_ARCH_AARCH64,
        abis: &[Abi::Default],
    },
    SeccompArch {
        value: AUDIT_ARCH_ARM,
        abis: &[Abi::Abi2],
    },
];

#[cfg(target_arch = "arm")]
const SECCOMP_ARCHS: &[SeccompArch] = &[SeccompArch {
    value: AUDIT_ARCH_ARM,
    abis: &[Abi::Default],
}];

#[cfg(target_arch = "x86")]
const SECCOMP_ARCHS: &[SeccompArch] = &[SeccompArch {
    value: AUDIT_ARCH_I386,
    abis: &[Abi::Default],
}];

fn bpf_stmt(code: u16, k: u32) -> libc::sock_filter {
    libc::sock_filter {
        code,
        jt: 0,
        jf: 0,
        k,
    }
}

fn bpf_jump(code: u16, k: u32, jt: u8, jf: u8) -> libc::sock_filter {
    libc::sock_filter { code, jt, jf, k }
}

fn add_trace_syscall(program: &mut Vec<libc::sock_filter>, syscall: Word, flag: u32) -> c_int {
    if syscall > u32::MAX as Word {
        return -libc::ERANGE;
    }
    program.push(bpf_jump(
        BPF_JMP + BPF_JEQ + BPF_K,
        syscall as u32,
        0,
        1,
    ));
    program.push(bpf_stmt(
        BPF_RET + BPF_K,
        SECCOMP_RET_TRACE + (flag & SECCOMP_RET_DATA),
    ));
    0
}

fn start_arch_section(
    program: &mut Vec<libc::sock_filter>,
    arch: u32,
    nb_traced_syscalls: usize,
    start_len: &mut usize,
) -> c_int {
    let section_length = 1 + nb_traced_syscalls * 2;
    if section_length > u32::MAX as usize - 1 {
        return -libc::ERANGE;
    }
    program.push(bpf_stmt(BPF_LD + BPF_W + BPF_ABS, 4));
    program.push(bpf_jump(BPF_JMP + BPF_JEQ + BPF_K, arch, 1, 0));
    program.push(bpf_stmt(BPF_JMP + BPF_JA + BPF_K, section_length as u32 + 1));
    program.push(bpf_stmt(BPF_LD + BPF_W + BPF_ABS, 0));
    *start_len = program.len();
    0
}

fn end_arch_section(
    program: &mut Vec<libc::sock_filter>,
    nb_traced_syscalls: usize,
    start_len: usize,
) -> c_int {
    program.push(bpf_stmt(BPF_RET + BPF_K, SECCOMP_RET_ALLOW));
    if program.len() - start_len != 1 + nb_traced_syscalls * 2 {
        return -libc::ERANGE;
    }
    0
}

fn set_seccomp_filters(sysnums: &[FilteredSysnum]) -> c_int {
    let mut program: Vec<libc::sock_filter> = Vec::new();

    for arch in SECCOMP_ARCHS {
        let mut nb_traced_syscalls = 0;
        for abi in arch.abis {
            for filtered in sysnums {
                if filtered.value == PR_void {
                    break;
                }
                if detranslate_sysnum(*abi, filtered.value) != SYSCALL_AVOIDER {
                    nb_traced_syscalls += 1;
                }
            }
        }
        let mut start_len = 0;
        let status = start_arch_section(&mut program, arch.value, nb_traced_syscalls, &mut start_len);
        if status < 0 {
            return status;
        }
        for abi in arch.abis {
            for filtered in sysnums {
                if filtered.value == PR_void {
                    break;
                }
                let syscall = detranslate_sysnum(*abi, filtered.value);
                if syscall == SYSCALL_AVOIDER {
                    continue;
                }
                let status = add_trace_syscall(&mut program, syscall, filtered.flags as u32);
                if status < 0 {
                    return status;
                }
            }
        }
        let status = end_arch_section(&mut program, nb_traced_syscalls, start_len);
        if status < 0 {
            return status;
        }
    }

    program.push(bpf_stmt(BPF_RET + BPF_K, SECCOMP_RET_KILL));

    let mut fprog = libc::sock_fprog {
        len: program.len() as libc::c_ushort,
        filter: program.as_mut_ptr(),
    };
    if unsafe { libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) } < 0 {
        return -crate::mem::errno();
    }
    if unsafe {
        libc::prctl(
            libc::PR_SET_SECCOMP,
            libc::SECCOMP_MODE_FILTER,
            &mut fprog as *mut libc::sock_fprog,
            0,
            0,
        )
    } < 0
    {
        return -crate::mem::errno();
    }
    0
}

static PROOT_SYSNUMS: &[FilteredSysnum] = &[
    FilteredSysnum { value: PR_accept, flags: FILTER_SYSEXIT as Word },
    FilteredSysnum { value: PR_accept4, flags: FILTER_SYSEXIT as Word },
    FilteredSysnum { value: PR_access, flags: 0 },
    FilteredSysnum { value: PR_acct, flags: 0 },
    FilteredSysnum { value: PR_bind, flags: 0 },
    FilteredSysnum { value: PR_brk, flags: FILTER_SYSEXIT as Word },
    FilteredSysnum { value: PR_chdir, flags: FILTER_SYSEXIT as Word },
    FilteredSysnum { value: PR_chmod, flags: 0 },
    FilteredSysnum { value: PR_chown, flags: 0 },
    FilteredSysnum { value: PR_chown32, flags: 0 },
    FilteredSysnum { value: PR_chroot, flags: FILTER_SYSEXIT as Word },
    FilteredSysnum { value: PR_clone, flags: 0 },
    FilteredSysnum { value: PR_clone3, flags: 0 },
    FilteredSysnum { value: PR_connect, flags: 0 },
    FilteredSysnum { value: PR_creat, flags: 0 },
    FilteredSysnum { value: PR_recvfrom, flags: 0 },
    FilteredSysnum { value: PR_recvmmsg, flags: 0 },
    FilteredSysnum { value: PR_recvmmsg_time64, flags: 0 },
    FilteredSysnum { value: PR_recvmsg, flags: 0 },
    FilteredSysnum { value: PR_sendmmsg, flags: 0 },
    FilteredSysnum { value: PR_sendmsg, flags: 0 },
    FilteredSysnum { value: PR_sendto, flags: 0 },
    FilteredSysnum { value: PR_socket, flags: 0 },
    FilteredSysnum { value: PR_execve, flags: FILTER_SYSEXIT as Word },
    FilteredSysnum { value: PR_execveat, flags: FILTER_SYSEXIT as Word },
    FilteredSysnum { value: PR_faccessat, flags: 0 },
    FilteredSysnum { value: PR_faccessat2, flags: FILTER_SYSEXIT as Word },
    FilteredSysnum { value: PR_fchdir, flags: FILTER_SYSEXIT as Word },
    FilteredSysnum { value: PR_fchmodat, flags: 0 },
    FilteredSysnum { value: PR_fchmodat2, flags: 0 },
    FilteredSysnum { value: PR_fchownat, flags: 0 },
    FilteredSysnum { value: PR_fsconfig, flags: 0 },
    FilteredSysnum { value: PR_fsmount, flags: 0 },
    FilteredSysnum { value: PR_fsopen, flags: 0 },
    FilteredSysnum { value: PR_fspick, flags: 0 },
    FilteredSysnum { value: PR_fstatat64, flags: 0 },
    FilteredSysnum { value: PR_futimesat, flags: 0 },
    FilteredSysnum { value: PR_getcwd, flags: FILTER_SYSEXIT as Word },
    FilteredSysnum { value: PR_getpeername, flags: FILTER_SYSEXIT as Word },
    FilteredSysnum { value: PR_getsockname, flags: FILTER_SYSEXIT as Word },
    FilteredSysnum { value: PR_getxattr, flags: 0 },
    FilteredSysnum { value: PR_inotify_add_watch, flags: 0 },
    #[cfg(target_os = "android")]
    FilteredSysnum { value: PR_ioctl, flags: 0 },
    FilteredSysnum { value: PR_lchown, flags: 0 },
    FilteredSysnum { value: PR_lchown32, flags: 0 },
    FilteredSysnum { value: PR_lgetxattr, flags: 0 },
    FilteredSysnum { value: PR_link, flags: 0 },
    FilteredSysnum { value: PR_linkat, flags: 0 },
    FilteredSysnum { value: PR_listxattr, flags: 0 },
    FilteredSysnum { value: PR_llistxattr, flags: 0 },
    FilteredSysnum { value: PR_lremovexattr, flags: 0 },
    FilteredSysnum { value: PR_lsetxattr, flags: 0 },
    FilteredSysnum { value: PR_lstat, flags: 0 },
    FilteredSysnum { value: PR_lstat64, flags: 0 },
    #[cfg(target_os = "android")]
    FilteredSysnum { value: PR_memfd_create, flags: 0 },
    FilteredSysnum { value: PR_mkdir, flags: 0 },
    FilteredSysnum { value: PR_mkdirat, flags: 0 },
    FilteredSysnum { value: PR_mknod, flags: 0 },
    FilteredSysnum { value: PR_mknodat, flags: 0 },
    FilteredSysnum { value: PR_mount, flags: FILTER_SYSEXIT as Word },
    FilteredSysnum { value: PR_mount_setattr, flags: 0 },
    FilteredSysnum { value: PR_move_mount, flags: 0 },
    FilteredSysnum { value: PR_name_to_handle_at, flags: 0 },
    FilteredSysnum { value: PR_newfstatat, flags: 0 },
    FilteredSysnum { value: PR_oldlstat, flags: 0 },
    FilteredSysnum { value: PR_oldstat, flags: 0 },
    FilteredSysnum { value: PR_open, flags: 0 },
    FilteredSysnum { value: PR_open_tree, flags: 0 },
    FilteredSysnum { value: PR_open_tree_attr, flags: 0 },
    FilteredSysnum { value: PR_openat, flags: 0 },
    FilteredSysnum { value: PR_openat2, flags: 0 },
    FilteredSysnum { value: PR_pipe, flags: FILTER_SYSEXIT as Word },
    FilteredSysnum { value: PR_pipe2, flags: FILTER_SYSEXIT as Word },
    FilteredSysnum { value: PR_pivot_root, flags: FILTER_SYSEXIT as Word },
    FilteredSysnum { value: PR_prctl, flags: 0 },
    FilteredSysnum { value: PR_prlimit64, flags: 0 },
    FilteredSysnum { value: PR_ptrace, flags: FILTER_SYSEXIT as Word },
    FilteredSysnum { value: PR_readlink, flags: FILTER_SYSEXIT as Word },
    FilteredSysnum { value: PR_readlinkat, flags: FILTER_SYSEXIT as Word },
    FilteredSysnum { value: PR_removexattr, flags: 0 },
    FilteredSysnum { value: PR_rename, flags: FILTER_SYSEXIT as Word },
    FilteredSysnum { value: PR_renameat, flags: FILTER_SYSEXIT as Word },
    FilteredSysnum { value: PR_renameat2, flags: FILTER_SYSEXIT as Word },
    FilteredSysnum { value: PR_rmdir, flags: 0 },
    FilteredSysnum { value: PR_setrlimit, flags: 0 },
    FilteredSysnum { value: PR_setxattr, flags: 0 },
    FilteredSysnum { value: PR_socketcall, flags: FILTER_SYSEXIT as Word },
    FilteredSysnum { value: PR_stat, flags: 0 },
    FilteredSysnum { value: PR_stat64, flags: 0 },
    FilteredSysnum { value: PR_statfs, flags: FILTER_SYSEXIT as Word },
    FilteredSysnum { value: PR_statfs64, flags: FILTER_SYSEXIT as Word },
    FilteredSysnum { value: PR_statx, flags: FILTER_SYSEXIT as Word },
    FilteredSysnum { value: PR_swapoff, flags: 0 },
    FilteredSysnum { value: PR_swapon, flags: 0 },
    FilteredSysnum { value: PR_symlink, flags: 0 },
    FilteredSysnum { value: PR_symlinkat, flags: 0 },
    FilteredSysnum { value: PR_truncate, flags: 0 },
    FilteredSysnum { value: PR_truncate64, flags: 0 },
    FilteredSysnum { value: PR_umount, flags: FILTER_SYSEXIT as Word },
    FilteredSysnum { value: PR_umount2, flags: FILTER_SYSEXIT as Word },
    #[cfg(target_arch = "x86_64")]
    FilteredSysnum { value: PR_uname, flags: 0 },
    FilteredSysnum { value: PR_unshare, flags: FILTER_SYSEXIT as Word },
    FilteredSysnum { value: PR_setns, flags: FILTER_SYSEXIT as Word },
    FilteredSysnum { value: PR_unlink, flags: 0 },
    FilteredSysnum { value: PR_unlinkat, flags: 0 },
    FilteredSysnum { value: PR_uselib, flags: 0 },
    FilteredSysnum { value: PR_utime, flags: FILTER_SYSEXIT as Word },
    FilteredSysnum { value: PR_utimensat, flags: 0 },
    FilteredSysnum { value: PR_utimes, flags: 0 },
    FilteredSysnum { value: PR_wait4, flags: FILTER_SYSEXIT as Word },
    FilteredSysnum { value: PR_waitpid, flags: FILTER_SYSEXIT as Word },
];

fn merge_filtered_sysnums(sysnums: &mut Vec<FilteredSysnum>, new_sysnums: &[FilteredSysnum]) {
    for new in new_sysnums {
        if new.value == PR_void {
            break;
        }
        if let Some(existing) = sysnums.iter_mut().find(|sysnum| sysnum.value == new.value) {
            existing.flags |= new.flags;
        } else {
            sysnums.push(FilteredSysnum {
                value: new.value,
                flags: new.flags,
            });
        }
    }
}

/// `enable_syscall_filtering()`.
pub fn enable_syscall_filtering(tracee: &Tracee) -> c_int {
    let mut filtered_sysnums: Vec<FilteredSysnum> = Vec::new();
    merge_filtered_sysnums(&mut filtered_sysnums, PROOT_SYSNUMS);

    unsafe {
        let mut extension = (*tracee.extensions).head;
        while !extension.is_null() {
            let filtered = (*extension).filtered_sysnums;
            if !filtered.is_null() && (*extension).nb_filtered_sysnums > 0 {
                let sysnums = std::slice::from_raw_parts(filtered, (*extension).nb_filtered_sysnums);
                merge_filtered_sysnums(&mut filtered_sysnums, sysnums);
            }
            extension = (*extension).next;
        }
    }

    set_seccomp_filters(&filtered_sysnums)
}

static mut FILTERED_FLAGS: [Word; PR_NB_SYSNUM as usize] = [0; PR_NB_SYSNUM as usize];

/// `remember_filtered_sysnums()`.
pub fn remember_filtered_sysnums(tracee: &Tracee) {
    unsafe {
        let flags = std::slice::from_raw_parts_mut(
            std::ptr::addr_of_mut!(FILTERED_FLAGS) as *mut Word,
            PR_NB_SYSNUM as usize,
        );
        for flag in flags.iter_mut() {
            *flag = 0;
        }
        for sysnum in PROOT_SYSNUMS {
            if sysnum.value == PR_void {
                break;
            }
            FILTERED_FLAGS[sysnum.value as usize] |= sysnum.flags;
        }

        if !tracee.extensions.is_null() {
            let mut extension = (*tracee.extensions).head;
            while !extension.is_null() {
                let filtered = (*extension).filtered_sysnums;
                if !filtered.is_null() && (*extension).nb_filtered_sysnums > 0 {
                    for sysnum in std::slice::from_raw_parts(filtered, (*extension).nb_filtered_sysnums) {
                        if sysnum.value == PR_void {
                            break;
                        }
                        FILTERED_FLAGS[sysnum.value as usize] |= sysnum.flags;
                    }
                }
                extension = (*extension).next;
            }
        }
    }
}

/// `filtered_sysnum_flags()`.
pub fn filtered_sysnum_flags(sysnum: Sysnum) -> u32 {
    let index = sysnum as usize;
    if index >= PR_NB_SYSNUM as usize {
        return 0;
    }
    unsafe { FILTERED_FLAGS[index] as u32 }
}

/// Public wrapper used by extensions that emulate a syscall after SIGSYS.
pub fn set_result_after_seccomp_public(tracee: &mut Tracee, result: Word) {
    set_result_after_seccomp(tracee, result);
}

/// `set_result_after_seccomp()`.
fn set_result_after_seccomp(tracee: &mut Tracee, result: Word) {
    poke_reg(tracee, crate::reg::SYSARG_RESULT, result);
    crate::reg::push_specific_regs(tracee, false);
}

/// `set_original_regs_after_seccomp()`.
fn set_original_regs_after_seccomp(tracee: &mut Tracee) {
    tracee._regs[crate::reg::RegVersion::Original as usize] =
        tracee._regs[crate::reg::RegVersion::Current as usize];
}

#[allow(dead_code)]
fn restore_sysarg1_after_sigsys(tracee: &mut Tracee) {
    if tracee.restore_sysarg1_after_sigsys
        && crate::sysnum::get_sysnum(tracee, crate::reg::RegVersion::Original)
            == crate::sysnum::get_sysnum(tracee, crate::reg::RegVersion::Current)
    {
        let value = peek_reg(
            tracee,
            crate::reg::RegVersion::Original,
            crate::reg::SYSARG_1,
        );
        poke_reg(tracee, crate::reg::SYSARG_1, value);
    }
    tracee.restore_sysarg1_after_sigsys = false;
}

/// `handle_seccomp_event()`: handle a SIGSYS raised by the outer seccomp policy.
pub fn handle_seccomp_event(tracee: &mut Tracee) -> c_int {
    tracee.status = 0;
    tracee.restore_original_regs = false;

    let status = crate::reg::fetch_regs(tracee);
    if status != 0 {
        crate::note::note(Some(tracee), crate::note::WARNING, crate::note::INTERNAL, "Couldn't fetch regs on seccomp SIGSYS");
        tracee.restore_sysarg1_after_sigsys = false;
        return libc::SIGSYS;
    }

    #[cfg(any(target_arch = "arm", target_arch = "aarch64"))]
    restore_sysarg1_after_sigsys(tracee);

    crate::reg::save_current_regs(tracee, crate::reg::RegVersion::OriginalSeccompRewrite);

    #[cfg(target_arch = "x86_64")]
    {
        let regs = &mut tracee._regs[crate::reg::RegVersion::Current as usize];
        regs.uregs[15] = regs.uregs[10];
    }
    #[cfg(target_arch = "x86")]
    {
        let regs = &mut tracee._regs[crate::reg::RegVersion::Current as usize];
        regs.uregs[11] = regs.uregs[6] as u64;
    }

    handle_seccomp_event_common(tracee)
}

/// `fix_and_restart_enosys_syscall()`.
pub fn fix_and_restart_enosys_syscall(tracee: &mut Tracee) {
    tracee.status = 0;
    tracee.restore_original_regs = false;
    tracee._regs[crate::reg::RegVersion::Current as usize] =
        tracee._regs[crate::reg::RegVersion::Original as usize];
    crate::reg::save_current_regs(tracee, crate::reg::RegVersion::OriginalSeccompRewrite);
    handle_seccomp_event_common(tracee);
}

fn handle_seccomp_event_common(tracee: &mut Tracee) -> c_int {
    let sysnum = crate::sysnum::get_sysnum(tracee, crate::reg::RegVersion::Current);

    let status = crate::extension::notify_extensions(tracee, crate::extension::Event::SigsysOcc);
    if status < 0 {
        set_result_after_seccomp(tracee, status as Word);
        return 0;
    }
    if status == 1 {
        set_result_after_seccomp(tracee, 0);
        return 0;
    }
    if status == 2 {
        return 0;
    }

    match sysnum {
        PR_open => {
            crate::sysnum::set_sysnum(tracee, PR_openat);
            poke_reg(tracee, crate::reg::SYSARG_4, peek_reg(tracee, crate::reg::RegVersion::Current, crate::reg::SYSARG_3));
            poke_reg(tracee, crate::reg::SYSARG_3, peek_reg(tracee, crate::reg::RegVersion::Current, crate::reg::SYSARG_2));
            poke_reg(tracee, crate::reg::SYSARG_2, peek_reg(tracee, crate::reg::RegVersion::Current, crate::reg::SYSARG_1));
            poke_reg(tracee, crate::reg::SYSARG_1, crate::compat::AT_FDCWD as Word);
            restart_syscall_after_seccomp(tracee);
        }
        PR_openat2 => {
            const RESOLVE_IN_ROOT: Word = 0x10;
            let mut how = [0u8; 24];
            let mut how_size = peek_reg(tracee, crate::reg::RegVersion::Current, crate::reg::SYSARG_4);
            if how_size > 24 { how_size = 24; }
            let how_address = peek_reg(tracee, crate::reg::RegVersion::Current, crate::reg::SYSARG_3);
            if read_data(tracee, how.as_mut_ptr(), how_address, how_size) < 0 {
                let status = -crate::mem::errno();
                set_result_after_seccomp(tracee, status as Word);
                return 0;
            }
            let flags = u64::from_ne_bytes(how[0..8].try_into().unwrap()) as Word;
            let mode = u64::from_ne_bytes(how[8..16].try_into().unwrap()) as Word;
            let resolve = u64::from_ne_bytes(how[16..24].try_into().unwrap()) as Word;
            if resolve & RESOLVE_IN_ROOT != 0 {
                set_original_regs_after_seccomp(tracee);
                let status = crate::syscall::enter::resolve_openat2_in_root(tracee, flags, resolve);
                if status < 0 {
                    set_result_after_seccomp(tracee, status as Word);
                    return 0;
                }
            }
            crate::sysnum::set_sysnum(tracee, PR_openat);
            poke_reg(tracee, crate::reg::SYSARG_3, flags);
            poke_reg(tracee, crate::reg::SYSARG_4, mode);
            tracee.opening_with_openat2 = true;
            restart_syscall_after_seccomp(tracee);
        }
        PR_accept => {
            crate::sysnum::set_sysnum(tracee, PR_accept4);
            poke_reg(tracee, crate::reg::SYSARG_4, 0);
            restart_syscall_after_seccomp(tracee);
        }
        PR_setgroups | PR_setgroups32 => set_result_after_seccomp(tracee, 0),
        PR_mount => {
            crate::syscall::enter::apply_emulated_mount(tracee);
            set_result_after_seccomp(tracee, 0);
        }
        PR_umount | PR_umount2 => {
            crate::syscall::enter::apply_emulated_umount(tracee);
            set_result_after_seccomp(tracee, 0);
        }
        PR_pivot_root => {
            crate::syscall::enter::apply_emulated_pivot_root(tracee);
            set_result_after_seccomp(tracee, 0);
        }
        PR_chroot => {
            let status = crate::syscall::enter::apply_emulated_chroot(
                tracee,
                crate::reg::peek_reg(tracee, crate::reg::RegVersion::Current, crate::reg::SYSARG_1),
                true,
            );
            set_result_after_seccomp(tracee, status as Word);
        }
        PR_unshare => {
            let status = crate::syscall::enter::apply_emulated_unshare(tracee);
            set_result_after_seccomp(tracee, if status < 0 { status as Word } else { 0 });
        }
        PR_setns => set_result_after_seccomp(tracee, 0),
        PR_getpgrp => {
            let result = unsafe { libc::getpgid(tracee.pid) };
            set_result_after_seccomp(tracee, result as Word);
        }
        PR_symlink => {
            crate::sysnum::set_sysnum(tracee, PR_symlinkat);
            poke_reg(tracee, crate::reg::SYSARG_3, peek_reg(tracee, crate::reg::RegVersion::Current, crate::reg::SYSARG_2));
            poke_reg(tracee, crate::reg::SYSARG_2, crate::compat::AT_FDCWD as Word);
            restart_syscall_after_seccomp(tracee);
        }
        PR_link => {
            crate::sysnum::set_sysnum(tracee, PR_linkat);
            poke_reg(tracee, crate::reg::SYSARG_4, peek_reg(tracee, crate::reg::RegVersion::Current, crate::reg::SYSARG_2));
            poke_reg(tracee, crate::reg::SYSARG_2, peek_reg(tracee, crate::reg::RegVersion::Current, crate::reg::SYSARG_1));
            poke_reg(tracee, crate::reg::SYSARG_1, crate::compat::AT_FDCWD as Word);
            poke_reg(tracee, crate::reg::SYSARG_3, crate::compat::AT_FDCWD as Word);
            poke_reg(tracee, crate::reg::SYSARG_5, 0);
            restart_syscall_after_seccomp(tracee);
        }
        PR_chmod => {
            crate::sysnum::set_sysnum(tracee, PR_fchmodat);
            poke_reg(tracee, crate::reg::SYSARG_3, peek_reg(tracee, crate::reg::RegVersion::Current, crate::reg::SYSARG_2));
            poke_reg(tracee, crate::reg::SYSARG_2, peek_reg(tracee, crate::reg::RegVersion::Current, crate::reg::SYSARG_1));
            poke_reg(tracee, crate::reg::SYSARG_1, crate::compat::AT_FDCWD as Word);
            poke_reg(tracee, crate::reg::SYSARG_4, 0);
            restart_syscall_after_seccomp(tracee);
        }
        PR_chown | PR_lchown | PR_chown32 | PR_lchown32 => {
            crate::sysnum::set_sysnum(tracee, PR_fchownat);
            poke_reg(tracee, crate::reg::SYSARG_4, peek_reg(tracee, crate::reg::RegVersion::Current, crate::reg::SYSARG_3));
            poke_reg(tracee, crate::reg::SYSARG_3, peek_reg(tracee, crate::reg::RegVersion::Current, crate::reg::SYSARG_2));
            poke_reg(tracee, crate::reg::SYSARG_2, peek_reg(tracee, crate::reg::RegVersion::Current, crate::reg::SYSARG_1));
            poke_reg(tracee, crate::reg::SYSARG_1, crate::compat::AT_FDCWD as Word);
            let flags = if sysnum == PR_lchown || sysnum == PR_lchown32 {
                crate::compat::AT_SYMLINK_NOFOLLOW as Word
            } else { 0 };
            poke_reg(tracee, crate::reg::SYSARG_5, flags);
            restart_syscall_after_seccomp(tracee);
        }
        PR_unlink | PR_rmdir => {
            crate::sysnum::set_sysnum(tracee, PR_unlinkat);
            poke_reg(tracee, crate::reg::SYSARG_2, peek_reg(tracee, crate::reg::RegVersion::Current, crate::reg::SYSARG_1));
            poke_reg(tracee, crate::reg::SYSARG_1, crate::compat::AT_FDCWD as Word);
            poke_reg(tracee, crate::reg::SYSARG_3, if sysnum == PR_rmdir { crate::compat::AT_REMOVEDIR as Word } else { 0 });
            restart_syscall_after_seccomp(tracee);
        }
        PR_send => {
            crate::sysnum::set_sysnum(tracee, PR_sendto);
            poke_reg(tracee, crate::reg::SYSARG_5, 0);
            poke_reg(tracee, crate::reg::SYSARG_6, 0);
            restart_syscall_after_seccomp(tracee);
        }
        PR_recv => {
            crate::sysnum::set_sysnum(tracee, PR_recvfrom);
            poke_reg(tracee, crate::reg::SYSARG_5, 0);
            poke_reg(tracee, crate::reg::SYSARG_6, 0);
            restart_syscall_after_seccomp(tracee);
        }
        PR_waitpid => {
            crate::sysnum::set_sysnum(tracee, PR_wait4);
            poke_reg(tracee, crate::reg::SYSARG_4, 0);
            restart_syscall_after_seccomp(tracee);
        }
        PR_statfs => {
            set_result_after_seccomp(tracee, (-libc::ENOSYS) as Word);
        }
        PR_utimes => {
            const TIMEVAL_SIZE: usize = 2 * std::mem::size_of::<libc::timeval>();
            let mut times = [0u8; TIMEVAL_SIZE];
            let address = peek_reg(tracee, crate::reg::RegVersion::Current, crate::reg::SYSARG_2);
            if address != 0 {
                if read_data(tracee, times.as_mut_ptr(), address, TIMEVAL_SIZE as Word) < 0 {
                    set_result_after_seccomp(tracee, (-crate::mem::errno()) as Word);
                    return 0;
                }
                let mut timens = [0u8; 2 * std::mem::size_of::<libc::timespec>()];
                for index in 0..2 {
                    let offset = index * std::mem::size_of::<libc::timeval>();
                    let sec = i64::from_ne_bytes(times[offset..offset + 8].try_into().unwrap());
                    let usec = i64::from_ne_bytes(times[offset + 8..offset + 16].try_into().unwrap());
                    let out = index * std::mem::size_of::<libc::timespec>();
                    timens[out..out + 8].copy_from_slice(&sec.to_ne_bytes());
                    timens[out + 8..out + 16].copy_from_slice(&(usec * 1000).to_ne_bytes());
                }
                let status = crate::syscall::syscall::set_sysarg_data(tracee, &timens, crate::reg::SYSARG_2);
                if status < 0 {
                    set_result_after_seccomp(tracee, status as Word);
                    return 0;
                }
            }
            crate::sysnum::set_sysnum(tracee, PR_utimensat);
            poke_reg(tracee, crate::reg::SYSARG_4, 0);
            poke_reg(tracee, crate::reg::SYSARG_3, peek_reg(tracee, crate::reg::RegVersion::Current, crate::reg::SYSARG_2));
            poke_reg(tracee, crate::reg::SYSARG_2, peek_reg(tracee, crate::reg::RegVersion::Current, crate::reg::SYSARG_1));
            poke_reg(tracee, crate::reg::SYSARG_1, crate::compat::AT_FDCWD as Word);
            restart_syscall_after_seccomp(tracee);
        }
        PR_utime => {
            let mut times = [0u8; 2 * std::mem::size_of::<i64>()];
            let address = peek_reg(tracee, crate::reg::RegVersion::Current, crate::reg::SYSARG_2);
            if address != 0 {
                if read_data(tracee, times.as_mut_ptr(), address, 16) < 0 {
                    set_result_after_seccomp(tracee, (-crate::mem::errno()) as Word);
                    return 0;
                }
                let mut timens = [0u8; 2 * std::mem::size_of::<libc::timespec>()];
                let actime = i64::from_ne_bytes(times[0..8].try_into().unwrap());
                let modtime = i64::from_ne_bytes(times[8..16].try_into().unwrap());
                timens[0..8].copy_from_slice(&actime.to_ne_bytes());
                timens[16..24].copy_from_slice(&modtime.to_ne_bytes());
                let status = crate::syscall::syscall::set_sysarg_data(tracee, &timens, crate::reg::SYSARG_2);
                if status < 0 {
                    set_result_after_seccomp(tracee, status as Word);
                    return 0;
                }
            }
            crate::sysnum::set_sysnum(tracee, PR_utimensat);
            poke_reg(tracee, crate::reg::SYSARG_4, 0);
            poke_reg(tracee, crate::reg::SYSARG_3, peek_reg(tracee, crate::reg::RegVersion::Current, crate::reg::SYSARG_2));
            poke_reg(tracee, crate::reg::SYSARG_2, peek_reg(tracee, crate::reg::RegVersion::Current, crate::reg::SYSARG_1));
            poke_reg(tracee, crate::reg::SYSARG_1, crate::compat::AT_FDCWD as Word);
            restart_syscall_after_seccomp(tracee);
        }
        #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
        PR_sendmmsg => {
            let word = crate::abi::sizeof_word(tracee);
            let mut args = vec![0u8; word * 4];
            for index in 0..4 {
                let value = peek_reg(tracee, crate::reg::RegVersion::Current, match index {
                    0 => crate::reg::SYSARG_1,
                    1 => crate::reg::SYSARG_2,
                    2 => crate::reg::SYSARG_3,
                    _ => crate::reg::SYSARG_4,
                });
                args[index * word..(index + 1) * word].copy_from_slice(&value.to_ne_bytes()[..word]);
            }
            let address = alloc_mem(tracee, (word * 4) as isize);
            if write_data(tracee, address, args.as_ptr(), (word * 4) as Word) < 0 {
                set_result_after_seccomp(tracee, (-crate::mem::errno()) as Word);
                return 0;
            }
            crate::sysnum::set_sysnum(tracee, PR_socketcall);
            poke_reg(tracee, crate::reg::SYSARG_1, crate::syscall::socket::SYS_SENDMMSG);
            poke_reg(tracee, crate::reg::SYSARG_2, address);
            restart_syscall_after_seccomp(tracee);
        }
        PR_stat | PR_lstat => {
            crate::sysnum::set_sysnum(tracee, PR_newfstatat);
            poke_reg(tracee, crate::reg::SYSARG_4, if sysnum == PR_lstat { crate::compat::AT_SYMLINK_NOFOLLOW as Word } else { 0 });
            poke_reg(tracee, crate::reg::SYSARG_3, peek_reg(tracee, crate::reg::RegVersion::Current, crate::reg::SYSARG_2));
            poke_reg(tracee, crate::reg::SYSARG_2, peek_reg(tracee, crate::reg::RegVersion::Current, crate::reg::SYSARG_1));
            poke_reg(tracee, crate::reg::SYSARG_1, crate::compat::AT_FDCWD as Word);
            restart_syscall_after_seccomp(tracee);
        }
        PR_pipe => {
            crate::sysnum::set_sysnum(tracee, PR_pipe2);
            poke_reg(tracee, crate::reg::SYSARG_2, 0);
            restart_syscall_after_seccomp(tracee);
        }
        PR_dup2 => {
            crate::sysnum::set_sysnum(tracee, PR_dup3);
            poke_reg(tracee, crate::reg::SYSARG_3, 0);
            restart_syscall_after_seccomp(tracee);
        }
        PR_access => {
            crate::sysnum::set_sysnum(tracee, PR_faccessat);
            poke_reg(tracee, crate::reg::SYSARG_4, 0);
            poke_reg(tracee, crate::reg::SYSARG_3, peek_reg(tracee, crate::reg::RegVersion::Current, crate::reg::SYSARG_2));
            poke_reg(tracee, crate::reg::SYSARG_2, peek_reg(tracee, crate::reg::RegVersion::Current, crate::reg::SYSARG_1));
            poke_reg(tracee, crate::reg::SYSARG_1, crate::compat::AT_FDCWD as Word);
            restart_syscall_after_seccomp(tracee);
        }
        PR_mkdir => {
            crate::sysnum::set_sysnum(tracee, PR_mkdirat);
            poke_reg(tracee, crate::reg::SYSARG_3, peek_reg(tracee, crate::reg::RegVersion::Current, crate::reg::SYSARG_2));
            poke_reg(tracee, crate::reg::SYSARG_2, peek_reg(tracee, crate::reg::RegVersion::Current, crate::reg::SYSARG_1));
            poke_reg(tracee, crate::reg::SYSARG_1, crate::compat::AT_FDCWD as Word);
            restart_syscall_after_seccomp(tracee);
        }
        PR_rename => {
            crate::sysnum::set_sysnum(tracee, PR_renameat);
            poke_reg(tracee, crate::reg::SYSARG_4, peek_reg(tracee, crate::reg::RegVersion::Current, crate::reg::SYSARG_2));
            poke_reg(tracee, crate::reg::SYSARG_3, crate::compat::AT_FDCWD as Word);
            poke_reg(tracee, crate::reg::SYSARG_2, peek_reg(tracee, crate::reg::RegVersion::Current, crate::reg::SYSARG_1));
            poke_reg(tracee, crate::reg::SYSARG_1, crate::compat::AT_FDCWD as Word);
            restart_syscall_after_seccomp(tracee);
        }
        PR_select => {
            let mut timespec_address = 0;
            let timeval_address = peek_reg(tracee, crate::reg::RegVersion::Current, crate::reg::SYSARG_5);
            if timeval_address != 0 {
                let mut tv = [0u8; 16];
                if read_data(tracee, tv.as_mut_ptr(), timeval_address, 16) < 0 {
                    set_result_after_seccomp(tracee, (-libc::EFAULT) as Word);
                    return 0;
                }
                let seconds = i64::from_ne_bytes(tv[0..8].try_into().unwrap());
                let useconds = i64::from_ne_bytes(tv[8..16].try_into().unwrap());
                if !(0..1_000_000).contains(&useconds) {
                    set_result_after_seccomp(tracee, (-libc::EINVAL) as Word);
                    return 0;
                }
                let mut ts = [0u8; 16];
                ts[0..8].copy_from_slice(&seconds.to_ne_bytes());
                ts[8..16].copy_from_slice(&(useconds * 1000).to_ne_bytes());
                timespec_address = alloc_mem(tracee, 16);
                if write_data(tracee, timespec_address, ts.as_ptr(), 16) < 0 {
                    set_result_after_seccomp(tracee, (-libc::EFAULT) as Word);
                    return 0;
                }
            }
            crate::sysnum::set_sysnum(tracee, PR_pselect6);
            poke_reg(tracee, crate::reg::SYSARG_5, timespec_address);
            poke_reg(tracee, crate::reg::SYSARG_6, 0);
            restart_syscall_after_seccomp(tracee);
        }
        PR_poll => {
            let ms = peek_reg(tracee, crate::reg::RegVersion::Current, crate::reg::SYSARG_3) as c_int;
            let mut timespec_address = 0;
            if ms >= 0 {
                let mut ts = [0u8; 16];
                ts[0..8].copy_from_slice(&((ms / 1000) as i64).to_ne_bytes());
                ts[8..16].copy_from_slice(&(((ms % 1000) * 1_000_000) as i64).to_ne_bytes());
                timespec_address = alloc_mem(tracee, 16);
                if write_data(tracee, timespec_address, ts.as_ptr(), 16) < 0 {
                    set_result_after_seccomp(tracee, (-libc::EFAULT) as Word);
                    return 0;
                }
            }
            crate::sysnum::set_sysnum(tracee, PR_ppoll);
            poke_reg(tracee, crate::reg::SYSARG_3, timespec_address);
            poke_reg(tracee, crate::reg::SYSARG_4, 0);
            poke_reg(tracee, crate::reg::SYSARG_5, 0);
            restart_syscall_after_seccomp(tracee);
        }
        PR_epoll_wait => {
            crate::sysnum::set_sysnum(tracee, PR_epoll_pwait);
            poke_reg(tracee, crate::reg::SYSARG_5, 0);
            poke_reg(tracee, crate::reg::SYSARG_6, 0);
            restart_syscall_after_seccomp(tracee);
        }
        PR_time => {
            let time = unsafe { libc::time(std::ptr::null_mut()) };
            let address = peek_reg(tracee, crate::reg::RegVersion::Current, crate::reg::SYSARG_1);
            if address != 0 {
                crate::mem::poke_word(tracee, address, time as Word);
            }
            set_result_after_seccomp(tracee, time as Word);
        }
        PR_statx => {
            set_original_regs_after_seccomp(tracee);
            let status = crate::syscall::statx::handle_statx_syscall(tracee, true);
            set_result_after_seccomp(tracee, status as Word);
        }
        PR_ftruncate => {
            let abi = crate::abi::get_abi(tracee);
            if detranslate_sysnum(abi, PR_ftruncate64) == SYSCALL_AVOIDER {
                set_result_after_seccomp(tracee, (-libc::ENOSYS) as Word);
            } else {
                crate::sysnum::set_sysnum(tracee, PR_ftruncate64);
                poke_reg(tracee, crate::reg::SYSARG_3, peek_reg(tracee, crate::reg::RegVersion::Current, crate::reg::SYSARG_2));
                poke_reg(tracee, crate::reg::SYSARG_2, 0);
                poke_reg(tracee, crate::reg::SYSARG_4, 0);
                restart_syscall_after_seccomp(tracee);
            }
        }
        PR_setresuid | PR_setresgid => {
            let rxid = peek_reg(tracee, crate::reg::RegVersion::Current, crate::reg::SYSARG_1);
            let exid = peek_reg(tracee, crate::reg::RegVersion::Current, crate::reg::SYSARG_2);
            let sxid = peek_reg(tracee, crate::reg::RegVersion::Current, crate::reg::SYSARG_3);
            let mut rxid_ = 0;
            let mut exid_ = 0;
            let mut sxid_ = 0;
            let ret = if sysnum == PR_setresuid {
                unsafe { libc::getresuid(&mut rxid_, &mut exid_, &mut sxid_) }
            } else {
                unsafe { libc::getresgid(&mut rxid_, &mut exid_, &mut sxid_) }
            };
            if ret != 0 {
                set_result_after_seccomp(tracee, (-libc::EPERM) as Word);
                return 0;
            }
            let mut result = 0;
            if rxid != rxid_ as Word && rxid != !0 as Word { result = -libc::EPERM; }
            if exid != exid_ as Word && exid != !0 as Word { result = -libc::EPERM; }
            if sxid != sxid_ as Word && sxid != !0 as Word { result = -libc::EPERM; }
            set_result_after_seccomp(tracee, result as Word);
        }
        PR_fork => {
            crate::sysnum::set_sysnum(tracee, PR_clone);
            poke_reg(tracee, crate::reg::SYSARG_1, libc::SIGCHLD as Word);
            poke_reg(tracee, crate::reg::SYSARG_2, 0);
            poke_reg(tracee, crate::reg::SYSARG_3, 0);
            poke_reg(tracee, crate::reg::SYSARG_4, 0);
            poke_reg(tracee, crate::reg::SYSARG_5, 0);
            restart_syscall_after_seccomp(tracee);
        }
        _ => set_result_after_seccomp(tracee, (-libc::ENOSYS) as Word),
    }
    0
}

/// `restart_syscall_after_seccomp()`: make the syscall be restarted from
/// its first instruction once the SIGSYS handler has rewritten it.
pub fn restart_syscall_after_seccomp(tracee: &mut Tracee) {
    tracee.restore_original_regs_after_seccomp_event = true;
    tracee.restart_how = crate::compat::PTRACE_SYSCALL as c_int;
    {
        let instr = crate::reg::peek_reg(tracee, crate::reg::RegVersion::Current, crate::reg::Reg::InstrPointer);
        crate::reg::poke_reg(tracee, crate::reg::Reg::InstrPointer, instr - crate::reg::get_systrap_size(tracee));
    }
}

// -- signal setup, from `tracee/event.c` ------------------------------------

extern "C" {
    fn _exit(status: c_int) -> !;
}

extern "C" fn kill_all_tracees2(_signal: c_int, _siginfo: *mut libc::siginfo_t, _ucontext: *mut std::ffi::c_void) {
    unsafe { crate::tracee::kill_all_tracees() };
}

fn print_talloc_hierarchy(
    _signal: c_int,
    _siginfo: *mut libc::siginfo_t,
    _ucontext: *mut std::ffi::c_void,
) {
    crate::talloc::enable_leak_report();
}

fn wakeup_event_loop(
    _signal: c_int,
    _siginfo: *mut libc::siginfo_t,
    _ucontext: *mut std::ffi::c_void,
) {
    // The event loop re-checks the shadow pipes after `waitpid(2)` returns.
}

/// `install_filter_signal_handlers()`: the signal handlers of the event loop.
pub fn install_filter_signal_handlers() {
    unsafe {
        let mut signal_action: libc::sigaction = std::mem::zeroed();
        signal_action.sa_sigaction = kill_all_tracees2 as *const () as libc::sighandler_t;
        signal_action.sa_flags = libc::SA_SIGINFO | libc::SA_RESTART;
        libc::sigfillset(&mut signal_action.sa_mask);

        for signum in [libc::SIGQUIT, libc::SIGHUP, libc::SIGTERM, libc::SIGABRT, libc::SIGFPE, libc::SIGSEGV] {
            let status = libc::sigaction(signum, &signal_action, std::ptr::null_mut());
            if status < 0 && crate::mem::errno() != libc::EINVAL {
                crate::note::note_global(
                    crate::note::WARNING,
                    crate::note::SYSTEM,
                    &format!("sigaction({signum})"),
                );
            }
        }

        for signum in [libc::SIGUSR1, libc::SIGUSR2] {
            signal_action.sa_sigaction = print_talloc_hierarchy as *const () as libc::sighandler_t;
            let status = libc::sigaction(signum, &signal_action, std::ptr::null_mut());
            if status < 0 && crate::mem::errno() != libc::EINVAL {
                crate::note::note_global(
                    crate::note::WARNING,
                    crate::note::SYSTEM,
                    &format!("sigaction({signum})"),
                );
            }
        }

        // SIGALRM is the event loop's own wake-up call.
        let mut signal_action: libc::sigaction = std::mem::zeroed();
        signal_action.sa_flags = libc::SA_SIGINFO;
        signal_action.sa_sigaction = wakeup_event_loop as *const () as libc::sighandler_t;
        if libc::sigfillset(&mut signal_action.sa_mask) < 0 {
            crate::note::note_global(crate::note::WARNING, crate::note::SYSTEM, "sigfillset()");
        }
        if libc::sigaction(libc::SIGALRM, &signal_action, std::ptr::null_mut()) < 0 {
            crate::note::note_global(crate::note::WARNING, crate::note::SYSTEM, "sigaction(SIGALRM)");
        }
    }

    let _: Option<Word> = None;
    let _ = _exit;
}
