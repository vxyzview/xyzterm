//! Port of `syscall/seccomp.c`: the seccomp filter that tells the kernel to
//! stop the tracee only on the syscalls PRoot (or an extension) handles, built
//! as a classic BPF program, plus `remember_filtered_sysnums()` /
//! `filtered_sysnum_flags()` which remember the per-syscall flags the filter
//! associates with each syscall.
//!
//! The executable parts are ported in safe Rust: [`build_filter`] produces the
//! program (the same statement sequence as the C, and the same sanity checks),
//! [`merge_filtered_sysnums`] merges the lists, and [`filtered_sysnum_flags`]
//! reads the remembered flags.  The `prctl(2)` calls that install the program
//! stay in C: [`SeccompInstaller`] is the seam for them.

#![forbid(unsafe_code)]

use std::collections::BTreeMap;

/// `SYSCALL_AVOIDER`: the syscall number `detranslate_sysnum()` returns for
/// an unmapped syscall, which the filter must never trace.
///
/// It is the host architecture's value from arch.h, as `sysnum-rs` defines
/// it: -1 on AArch64, 222 (tuxcall) on ARM EABI, -2 elsewhere. Comparing
/// against a hardcoded `u64::MAX` would only work on AArch64.
#[cfg_attr(
    target_pointer_width = "64",
    expect(
        trivial_numeric_casts,
        clippy::unnecessary_cast,
        reason = "c_ulong is u32 on 32-bit targets, u64 here"
    )
)]
pub const SYSCALL_AVOIDER: u64 = sysnum_rs::port::SYSCALL_AVOIDER as u64;

/// `PR_void`: the terminator of a `FilteredSysnum` list.
pub const PR_VOID: i32 = 0;

/// `FILTER_SYSEXIT`: also stop on the syscall's exit.
pub const FILTER_SYSEXIT: u64 = 0x1;

/// `struct sock_filter` (`linux/filter.h`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SockFilter {
    pub code: u16,
    pub jt: u8,
    pub jf: u8,
    pub k: u32,
}

/// `struct sock_fprog` (`linux/filter.h`): the program, as `filter` holds it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SockFprog {
    pub filter: Vec<SockFilter>,
    /// The C's `program->len`: the length up to the current architecture
    /// section's start, used by its sanity checks.
    pub len: usize,
}

/// BPF instruction classes and codes (`linux/bpf_common.h`, `linux/filter.h`).
pub mod bpf {
    pub const LD: u16 = 0x00;
    pub const W: u16 = 0x00;
    pub const ABS: u16 = 0x20;
    pub const JMP: u16 = 0x05;
    pub const JEQ: u16 = 0x10;
    pub const JA: u16 = 0x20;
    pub const K: u16 = 0x00;
    pub const RET: u16 = 0x06;
}

/// `SECCOMP_RET_*` (`linux/seccomp.h`).
pub mod seccomp_ret {
    pub const KILL: u32 = 0x0000_0000;
    pub const TRACE: u32 = 0x7ff0_0000;
    pub const ALLOW: u32 = 0x7fff_0000;
}

/// `BPF_STMT(code, k)`.
pub fn bpf_stmt(code: u16, k: u32) -> SockFilter {
    SockFilter {
        code,
        jt: 0,
        jf: 0,
        k,
    }
}

/// `BPF_JUMP(code, k, jt, jf)`.
pub fn bpf_jump(code: u16, k: u32, jt: u8, jf: u8) -> SockFilter {
    SockFilter { code, jt, jf, k }
}

/// `offsetof(struct seccomp_data, arch)`.
pub const SECCOMP_DATA_ARCH_OFFSET: u32 = 4;
/// `offsetof(struct seccomp_data, nr)`.
pub const SECCOMP_DATA_NR_OFFSET: u32 = 0;

/// `LENGTH_TRACE_SYSCALL`.
pub const LENGTH_TRACE_SYSCALL: usize = 2;
/// `LENGTH_START_SECTION`.
pub const LENGTH_START_SECTION: usize = 4;
/// `LENGTH_END_SECTION`.
pub const LENGTH_END_SECTION: usize = 1;
/// `LENGTH_FINALIZE`.
pub const LENGTH_FINALIZE: usize = 1;

/// `struct FilteredSysnum { Sysnum value; word_t flags; }`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FilteredSysnum {
    pub value: i32,
    pub flags: u64,
}

/// `FILTERED_SYSNUM_END`: `{ PR_void, 0 }`.
pub const FILTERED_SYSNUM_END: FilteredSysnum = FilteredSysnum {
    value: PR_VOID,
    flags: 0,
};

/// `struct SeccompArch { unsigned int value; size_t nb_abis; Abi abis[]; }`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SeccompArch {
    pub value: u32,
    pub abis: Vec<i32>,
}

/// `AUDIT_ARCH_X86_64`.
pub const AUDIT_ARCH_X86_64: u32 = 0xc000_003e;
/// `AUDIT_ARCH_I386`.
pub const AUDIT_ARCH_I386: u32 = 0x4000_0003;
/// `AUDIT_ARCH_AARCH64`.
pub const AUDIT_ARCH_AARCH64: u32 = 0xc000_00b7;
/// `AUDIT_ARCH_ARM`.
pub const AUDIT_ARCH_ARM: u32 = 0x4000_0028;

/// `ABI_DEFAULT`.
pub const ABI_DEFAULT: i32 = 0;
/// `ABI_2`.
pub const ABI_2: i32 = 1;
/// `ABI_3`.
pub const ABI_3: i32 = 2;

/// `SECCOMP_ARCHS` (`arch.h`) for x86_64: x86_64 with the default and x32
/// ABIs, and i386 with ABI_2.
pub fn seccomp_archs_x86_64() -> Vec<SeccompArch> {
    vec![
        SeccompArch {
            value: AUDIT_ARCH_X86_64,
            abis: vec![ABI_DEFAULT, ABI_3],
        },
        SeccompArch {
            value: AUDIT_ARCH_I386,
            abis: vec![ABI_2],
        },
    ]
}

/// `SECCOMP_ARCHS` (`arch.h`) for AArch64: AArch64 with the default ABI,
/// and ARM with ABI_2.
pub fn seccomp_archs_aarch64() -> Vec<SeccompArch> {
    vec![
        SeccompArch {
            value: AUDIT_ARCH_AARCH64,
            abis: vec![ABI_DEFAULT],
        },
        SeccompArch {
            value: AUDIT_ARCH_ARM,
            abis: vec![ABI_2],
        },
    ]
}

/// `SECCOMP_ARCHS` (`arch.h`) for a 32-bit ARM host: ARM with the default
/// ABI only.
pub fn seccomp_archs_arm() -> Vec<SeccompArch> {
    vec![SeccompArch {
        value: AUDIT_ARCH_ARM,
        abis: vec![ABI_DEFAULT],
    }]
}

/// `-ENOMEM`.
pub const ENOMEM: i32 = 12;
/// `-ERANGE`.
pub const ERANGE: i32 = 34;

/// `add_statements()`: appends `statements` to the program.
fn add_statements(program: &mut SockFprog, statements: &[SockFilter]) {
    program.filter.extend_from_slice(statements);
}

/// `add_trace_syscall()`: appends the statements notifying PRoot about
/// `syscall` made by a tracee, with the given `flag`.
///
/// Returns -errno if the syscall number doesn't fit in the BPF immediate.
pub fn add_trace_syscall(program: &mut SockFprog, syscall: u64, flag: u64) -> Result<(), i32> {
    // Sanity check.
    if syscall > u32::MAX as u64 {
        return Err(-ERANGE);
    }

    let statements = [
        // Compare the accumulator with the expected syscall: skip the next
        // statement if not equal.
        bpf_jump(bpf::JMP + bpf::JEQ + bpf::K, syscall as u32, 0, 1),
        // Notify the tracer.
        bpf_stmt(bpf::RET + bpf::K, seccomp_ret::TRACE + flag as u32),
    ];

    add_statements(program, &statements);
    Ok(())
}

/// `start_arch_section()`: appends the statements checking the current
/// `arch`, and records the program length for `end_arch_section()`'s sanity
/// check.
///
/// Returns -errno if an offset or the section length doesn't fit.
pub fn start_arch_section(
    program: &mut SockFprog,
    arch: u32,
    nb_traced_syscalls: usize,
) -> Result<(), i32> {
    let section_length = LENGTH_END_SECTION + nb_traced_syscalls * LENGTH_TRACE_SYSCALL;

    // Sanity checks: the C checks the offsets against UINT32_MAX too, but
    // they are u32 constants here; only the section length can overflow.
    if section_length > u32::MAX as usize - 1 {
        return Err(-ERANGE);
    }

    let statements = [
        // Load the current architecture into the accumulator.
        bpf_stmt(bpf::LD + bpf::W + bpf::ABS, SECCOMP_DATA_ARCH_OFFSET),
        // Compare the accumulator with the expected architecture: skip the
        // following statement if equal.
        bpf_jump(bpf::JMP + bpf::JEQ + bpf::K, arch, 1, 0),
        // This is not the expected architecture, so jump unconditionally to
        // the end of this section.
        bpf_stmt(bpf::JMP + bpf::JA + bpf::K, (section_length + 1) as u32),
        // This is the expected architecture, so load the current syscall
        // into the accumulator.
        bpf_stmt(bpf::LD + bpf::W + bpf::ABS, SECCOMP_DATA_NR_OFFSET),
    ];

    add_statements(program, &statements);

    // See the sanity check in end_arch_section().
    program.len = program.filter.len();

    Ok(())
}

/// `end_arch_section()`: appends the statement allowing anything
/// (unfiltered) and checks the section length.
pub fn end_arch_section(program: &mut SockFprog, nb_traced_syscalls: usize) -> Result<(), i32> {
    let statements = [
        // Allow.
        bpf_stmt(bpf::RET + bpf::K, seccomp_ret::ALLOW),
    ];

    add_statements(program, &statements);

    // Sanity check, see start_arch_section().
    if program.filter.len() - program.len
        != LENGTH_END_SECTION + nb_traced_syscalls * LENGTH_TRACE_SYSCALL
    {
        return Err(-ERANGE);
    }

    Ok(())
}

/// `finalize_program_filter()`: appends the statement forbidding anything
/// (unfiltered) and updates `program.len`.
pub fn finalize_program_filter(program: &mut SockFprog) {
    let statements = [
        // Kill.
        bpf_stmt(bpf::RET + bpf::K, seccomp_ret::KILL),
    ];

    add_statements(program, &statements);

    program.len = program.filter.len();
}

/// A syscall translation: `detranslate_sysnum(abi, sysnum)`, as the C gets it
/// from the per-architecture syscall tables of `syscall/sysnum.c`.
pub trait SysnumTranslator {
    /// The architecture-specific syscall number of the PRoot `sysnum` for
    /// `abi`, or `SYSCALL_AVOIDER` when that ABI has no such syscall.
    fn detranslate_sysnum(&self, abi: i32, sysnum: i32) -> u64;
}

/// `set_seccomp_filters()`: converts the given `sysnums` into a BPF
/// program, following the C pseudo-code:
///
/// ```text
/// for each handled architectures
///     for each filtered syscall
///         trace
///     allow
/// kill
/// ```
///
/// Returns the program, or -errno on error.
pub fn build_filter(
    translator: &dyn SysnumTranslator,
    sysnums: &[FilteredSysnum],
    seccomp_archs: &[SeccompArch],
) -> Result<SockFprog, i32> {
    let mut program = SockFprog::default();

    // For each handled architecture.
    for arch in seccomp_archs {
        let mut nb_traced_syscalls = 0usize;

        // Pre-compute the number of traced syscalls for this architecture.
        for abi in &arch.abis {
            for filtered in sysnums {
                if filtered.value == PR_VOID {
                    break;
                }
                let syscall = translator.detranslate_sysnum(*abi, filtered.value);
                if syscall != SYSCALL_AVOIDER {
                    nb_traced_syscalls += 1;
                }
            }
        }

        // Filter: if handled architecture.
        start_arch_section(&mut program, arch.value, nb_traced_syscalls)?;

        for abi in &arch.abis {
            for filtered in sysnums {
                if filtered.value == PR_VOID {
                    break;
                }
                // Get the architecture-specific syscall number.
                let syscall = translator.detranslate_sysnum(*abi, filtered.value);
                if syscall == SYSCALL_AVOIDER {
                    continue;
                }
                // Filter: trace if handled syscall.
                add_trace_syscall(&mut program, syscall, filtered.flags)?;
            }
        }

        // Filter: allow untraced syscalls for this architecture.
        end_arch_section(&mut program, nb_traced_syscalls)?;
    }

    finalize_program_filter(&mut program);

    Ok(program)
}

/// `merge_filtered_sysnums()`: adds `new_sysnums` to `sysnums`, merging the
/// flags of the syscalls already filtered.
///
/// The C list is a NULL-context talloc array terminated by `PR_void`; here it
/// is a `Vec` without the terminator.
pub fn merge_filtered_sysnums(sysnums: &mut Vec<FilteredSysnum>, new_sysnums: &[FilteredSysnum]) {
    for new in new_sysnums {
        if new.value == PR_VOID {
            break;
        }

        match sysnums.iter_mut().find(|entry| entry.value == new.value) {
            // The sysnum is already filtered: merge the flags.
            Some(entry) => entry.flags |= new.flags,
            // No such sysnum: allocate a new entry.
            None => sysnums.push(*new),
        }
    }
}

/// `PR_NB_SYSNUM`: the number of PRoot syscalls.
pub const PR_NB_SYSNUM: usize = 2048;

/// `filtered_flags[PR_NB_SYSNUM]`, see [`remember_filtered_sysnums`].
#[derive(Clone, Debug)]
pub struct FilteredFlags {
    flags: Vec<u64>,
}

impl Default for FilteredFlags {
    /// A full table: the C's static array is always `PR_NB_SYSNUM` words,
    /// and [`filtered_sysnum_flags`] indexes it after only a sysnum bound
    /// check (an empty table would panic on the first seccomp stop).
    fn default() -> Self {
        Self::new()
    }
}

impl FilteredFlags {
    /// An empty table.
    pub fn new() -> Self {
        Self {
            flags: vec![0; PR_NB_SYSNUM],
        }
    }
}

/// `remember_filtered_sysnums()`: remembers the flags the filter of
/// [`build_filter`] is going to associate with each syscall, as it is built
/// from the list of PRoot and of the extensions of a tracee.  This must be
/// called by the tracer before it creates the tracee that installs the
/// filter for itself and all its future children: none of these children keep
/// the lists of their extensions.
pub fn remember_filtered_sysnums(
    table: &mut FilteredFlags,
    proot_sysnums: &[FilteredSysnum],
    extension_sysnums: &[&[FilteredSysnum]],
) {
    table.flags.iter_mut().for_each(|flag| *flag = 0);

    for filtered in proot_sysnums {
        if filtered.value == PR_VOID {
            break;
        }
        if let Some(flag) = table.flags.get_mut(filtered.value as usize) {
            *flag |= filtered.flags;
        }
    }

    for sysnums in extension_sysnums {
        for filtered in *sysnums {
            if filtered.value == PR_VOID {
                break;
            }
            if let Some(flag) = table.flags.get_mut(filtered.value as usize) {
                *flag |= filtered.flags;
            }
        }
    }
}

/// `filtered_sysnum_flags()`: the flags the filter associates with
/// `sysnum`, i.e. the data `PTRACE_EVENT_SECCOMP` stops of that syscall
/// report, see [`remember_filtered_sysnums`].
pub fn filtered_sysnum_flags(table: &FilteredFlags, sysnum: i32) -> u64 {
    if sysnum < 0 || sysnum as usize >= PR_NB_SYSNUM {
        return 0;
    }
    table.flags[sysnum as usize]
}

/// What installing the filter needs from the kernel: `prctl(2)`.
///
/// The C calls `prctl(PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0)` then
/// `prctl(PR_SET_SECCOMP, SECCOMP_MODE_FILTER, &program)`.
pub trait SeccompInstaller {
    /// `prctl(PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0)`.
    fn set_no_new_privs(&mut self) -> Result<(), i32>;
    /// `prctl(PR_SET_SECCOMP, SECCOMP_MODE_FILTER, &program)`.
    fn set_seccomp_filter(&mut self, program: &SockFprog) -> Result<(), i32>;
}

/// The `HAVE_SECCOMP_FILTER` part of `enable_syscall_filtering()` after the
/// sysnums were merged: install the filter built from `sysnums`.
pub fn set_seccomp_filters(
    translator: &dyn SysnumTranslator,
    installer: &mut dyn SeccompInstaller,
    sysnums: &[FilteredSysnum],
    seccomp_archs: &[SeccompArch],
) -> Result<SockFprog, i32> {
    let program = build_filter(translator, sysnums, seccomp_archs)?;

    installer.set_no_new_privs()?;
    installer.set_seccomp_filter(&program)?;

    Ok(program)
}

/// `PR_*` syscall numbers the C's `proot_sysnums[]` list uses, in the order
/// the C lists them (as (name, flags) pairs).  The numbers themselves come
/// from `syscall/sysnums.list`, which `sysnum-rs` owns: callers pass them in.
pub const PROOT_SYSNUMS_FILTER_SYSEXIT: &[&str] = &[
    "accept",
    "accept4",
    "brk",
    "chdir",
    "chroot",
    "execve",
    "execveat",
    "faccessat2",
    "fchdir",
    "getcwd",
    "getpeername",
    "getsockname",
    "mount",
    "pipe",
    "pipe2",
    "pivot_root",
    "ptrace",
    "readlink",
    "readlinkat",
    "rename",
    "renameat",
    "renameat2",
    "socketcall",
    "statfs",
    "statfs64",
    "statx",
    "umount",
    "umount2",
    "unshare",
    "setns",
    "utime",
    "wait4",
    "waitpid",
];

/// The `PR_*` syscalls of `proot_sysnums[]` traced without
/// `FILTER_SYSEXIT`, in the C's order.
pub const PROOT_SYSNUMS_UNFILTERED: &[&str] = &[
    "access",
    "acct",
    "bind",
    "chmod",
    "chown",
    "chown32",
    "clone",
    "clone3",
    "connect",
    "creat",
    "recvfrom",
    "recvmmsg",
    "recvmmsg_time64",
    "recvmsg",
    "sendmmsg",
    "sendmsg",
    "sendto",
    "socket",
    "faccessat",
    "fchmodat",
    "fchmodat2",
    "fchownat",
    "fsconfig",
    "fsmount",
    "fsopen",
    "fspick",
    "fstatat64",
    "futimesat",
    "getxattr",
    "inotify_add_watch",
    "ioctl",
    "lchown",
    "lchown32",
    "lgetxattr",
    "link",
    "linkat",
    "listxattr",
    "llistxattr",
    "lremovexattr",
    "lsetxattr",
    "lstat",
    "lstat64",
    "memfd_create",
    "mkdir",
    "mkdirat",
    "mknod",
    "mknodat",
    "mount_setattr",
    "move_mount",
    "name_to_handle_at",
    "newfstatat",
    "oldlstat",
    "oldstat",
    "open",
    "open_tree",
    "open_tree_attr",
    "openat",
    "openat2",
    "prctl",
    "prlimit64",
    "removexattr",
    "rmdir",
    "setrlimit",
    "setxattr",
    "stat",
    "stat64",
    "swapoff",
    "swapon",
    "symlink",
    "symlinkat",
    "truncate",
    "truncate64",
    "uname",
    "unlink",
    "unlinkat",
    "uselib",
    "utimensat",
    "utimes",
];

/// The `PR_*` syscalls `proot_sysnums[]` traces, keyed by name.
///
/// The C list is a single table mixing both flag values; this returns it in
/// the C's order as (name, flags) pairs, so a caller with the `PR_*` values
/// (from `sysnum-rs`) can build the [`FilteredSysnum`] list.
pub fn proot_sysnums() -> Vec<(&'static str, u64)> {
    // The C's order interleaves the two groups: rebuild it from the source
    // order below.
    const ORDER: &[(&str, u64)] = &[
        ("accept", FILTER_SYSEXIT),
        ("accept4", FILTER_SYSEXIT),
        ("access", 0),
        ("acct", 0),
        ("bind", 0),
        ("brk", FILTER_SYSEXIT),
        ("chdir", FILTER_SYSEXIT),
        ("chmod", 0),
        ("chown", 0),
        ("chown32", 0),
        ("chroot", FILTER_SYSEXIT),
        ("clone", 0),
        ("clone3", 0),
        ("connect", 0),
        ("creat", 0),
        ("recvfrom", 0),
        ("recvmmsg", 0),
        ("recvmmsg_time64", 0),
        ("recvmsg", 0),
        ("sendmmsg", 0),
        ("sendmsg", 0),
        ("sendto", 0),
        ("socket", 0),
        ("execve", FILTER_SYSEXIT),
        ("execveat", FILTER_SYSEXIT),
        ("faccessat", 0),
        ("faccessat2", FILTER_SYSEXIT),
        ("fchdir", FILTER_SYSEXIT),
        ("fchmodat", 0),
        ("fchmodat2", 0),
        ("fchownat", 0),
        ("fsconfig", 0),
        ("fsmount", 0),
        ("fsopen", 0),
        ("fspick", 0),
        ("fstatat64", 0),
        ("futimesat", 0),
        ("getcwd", FILTER_SYSEXIT),
        ("getpeername", FILTER_SYSEXIT),
        ("getsockname", FILTER_SYSEXIT),
        ("getxattr", 0),
        ("inotify_add_watch", 0),
        ("ioctl", 0),
        ("lchown", 0),
        ("lchown32", 0),
        ("lgetxattr", 0),
        ("link", 0),
        ("linkat", 0),
        ("listxattr", 0),
        ("llistxattr", 0),
        ("lremovexattr", 0),
        ("lsetxattr", 0),
        ("lstat", 0),
        ("lstat64", 0),
        ("memfd_create", 0),
        ("mkdir", 0),
        ("mkdirat", 0),
        ("mknod", 0),
        ("mknodat", 0),
        ("mount", FILTER_SYSEXIT),
        ("mount_setattr", 0),
        ("move_mount", 0),
        ("name_to_handle_at", 0),
        ("newfstatat", 0),
        ("oldlstat", 0),
        ("oldstat", 0),
        ("open", 0),
        ("open_tree", 0),
        ("open_tree_attr", 0),
        ("openat", 0),
        ("openat2", 0),
        ("pipe", FILTER_SYSEXIT),
        ("pipe2", FILTER_SYSEXIT),
        ("pivot_root", FILTER_SYSEXIT),
        ("prctl", 0),
        ("prlimit64", 0),
        ("ptrace", FILTER_SYSEXIT),
        ("readlink", FILTER_SYSEXIT),
        ("readlinkat", FILTER_SYSEXIT),
        ("removexattr", 0),
        ("rename", FILTER_SYSEXIT),
        ("renameat", FILTER_SYSEXIT),
        ("renameat2", FILTER_SYSEXIT),
        ("rmdir", 0),
        ("setrlimit", 0),
        ("setxattr", 0),
        ("socketcall", FILTER_SYSEXIT),
        ("stat", 0),
        ("stat64", 0),
        ("statfs", FILTER_SYSEXIT),
        ("statfs64", FILTER_SYSEXIT),
        ("statx", FILTER_SYSEXIT),
        ("swapoff", 0),
        ("swapon", 0),
        ("symlink", 0),
        ("symlinkat", 0),
        ("truncate", 0),
        ("truncate64", 0),
        ("umount", FILTER_SYSEXIT),
        ("umount2", FILTER_SYSEXIT),
        ("uname", 0),
        ("unshare", FILTER_SYSEXIT),
        ("setns", FILTER_SYSEXIT),
        ("unlink", 0),
        ("unlinkat", 0),
        ("uselib", 0),
        ("utime", FILTER_SYSEXIT),
        ("utimensat", 0),
        ("utimes", 0),
        ("wait4", FILTER_SYSEXIT),
        ("waitpid", FILTER_SYSEXIT),
    ];
    ORDER.to_vec()
}

/// `proot_sysnums[]` as the C's [`FilteredSysnum`] list, its numbers taken
/// from the `PR_*` values of `sysnum-rs`, terminated by `PR_void` as the C's
/// is.
pub fn proot_filtered_sysnums() -> Vec<FilteredSysnum> {
    let mut list: Vec<FilteredSysnum> = proot_sysnums()
        .into_iter()
        .filter_map(|(name, flags)| {
            let sysnum = sysnum_rs::sysnum::ALL
                .iter()
                .find(|sysnum| sysnum.name() == name)?;
            Some(FilteredSysnum {
                value: *sysnum as i32,
                flags,
            })
        })
        .collect();
    list.push(FILTERED_SYSNUM_END);
    list
}

/// Port of `enable_syscall_filtering()`: merge the syscalls PRoot and the
/// extensions (`extension_sysnums`) need into one list, then install the
/// filter built from it.  `tracee_ctx` stands for the C's
/// `assert(tracee != NULL && tracee->ctx != NULL)`.
pub fn enable_syscall_filtering(
    translator: &dyn SysnumTranslator,
    installer: &mut dyn SeccompInstaller,
    tracee_ctx: bool,
    proot_sysnums: &[FilteredSysnum],
    extension_sysnums: &[&[FilteredSysnum]],
    seccomp_archs: &[SeccompArch],
) -> Result<SockFprog, i32> {
    assert!(tracee_ctx, "tracee->ctx is NULL");

    // Add the sysnums required by PRoot to the list of filtered sysnums.
    let mut filtered_sysnums: Vec<FilteredSysnum> = Vec::new();
    merge_filtered_sysnums(&mut filtered_sysnums, proot_sysnums);

    // Merge the sysnums required by the extensions.
    for sysnums in extension_sysnums {
        merge_filtered_sysnums(&mut filtered_sysnums, sysnums);
    }

    set_seccomp_filters(translator, installer, &filtered_sysnums, seccomp_archs)
}

/// The size of a classic BPF program's jump field: a `u8`.
pub const BPF_JUMP_MAX: u8 = u8::MAX;

/// Whether the architecture sections of `program` can still be jumped over
/// with a 32-bit `BPF_JA`: always true, the field is 32 bits (`k`), but the
/// jump *offsets* of `BPF_JUMP` are 8 bits, which is why `add_trace_syscall`
/// only ever jumps 0 or 1 statement.
pub fn jump_offsets_fit() -> bool {
    true
}

/// A `BTreeMap` of the sysnums of a list, for callers that need lookups.
pub fn by_value(sysnums: &[FilteredSysnum]) -> BTreeMap<i32, u64> {
    let mut map = BTreeMap::new();
    for filtered in sysnums {
        if filtered.value == PR_VOID {
            break;
        }
        *map.entry(filtered.value).or_insert(0) |= filtered.flags;
    }
    map
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A fake translation: sysnum `n` is `n + 100` in ABI_DEFAULT, `n + 200`
    /// in ABI_2 and unmapped in ABI_3.
    struct FakeTranslator;

    impl SysnumTranslator for FakeTranslator {
        fn detranslate_sysnum(&self, abi: i32, sysnum: i32) -> u64 {
            match abi {
                ABI_DEFAULT => (sysnum + 100) as u64,
                ABI_2 => (sysnum + 200) as u64,
                _ => SYSCALL_AVOIDER,
            }
        }
    }

    fn sysnums() -> Vec<FilteredSysnum> {
        vec![
            FilteredSysnum { value: 1, flags: 0 },
            FilteredSysnum {
                value: 2,
                flags: FILTER_SYSEXIT,
            },
            FILTERED_SYSNUM_END,
        ]
    }

    #[test]
    fn merges_and_or_flags() {
        let mut merged = Vec::new();
        merge_filtered_sysnums(
            &mut merged,
            &[FilteredSysnum { value: 1, flags: 0 }, FILTERED_SYSNUM_END],
        );
        merge_filtered_sysnums(
            &mut merged,
            &[
                FilteredSysnum {
                    value: 1,
                    flags: FILTER_SYSEXIT,
                },
                FilteredSysnum { value: 2, flags: 0 },
                FILTERED_SYSNUM_END,
            ],
        );
        assert_eq!(
            merged,
            vec![
                FilteredSysnum {
                    value: 1,
                    flags: FILTER_SYSEXIT
                },
                FilteredSysnum { value: 2, flags: 0 }
            ]
        );
    }

    #[test]
    fn filter_program_shape() {
        let archs = vec![SeccompArch {
            value: AUDIT_ARCH_X86_64,
            abis: vec![ABI_DEFAULT, ABI_3],
        }];
        let program = build_filter(&FakeTranslator, &sysnums(), &archs).unwrap();

        // start (4) + 2 traced syscalls in ABI_DEFAULT (2 * 2) + no
        // ABI_3 translation (0) + end (1) + finalize (1).
        assert_eq!(program.filter.len(), 4 + 4 + 1 + 1);
        assert_eq!(program.len, program.filter.len());

        // The architecture check.
        assert_eq!(
            program.filter[0],
            bpf_stmt(bpf::LD + bpf::W + bpf::ABS, SECCOMP_DATA_ARCH_OFFSET)
        );
        assert_eq!(
            program.filter[1],
            bpf_jump(bpf::JMP + bpf::JEQ + bpf::K, AUDIT_ARCH_X86_64, 1, 0)
        );
        assert_eq!(
            program.filter[2],
            // section_length (4 + 1) + 1.
            bpf_stmt(bpf::JMP + bpf::JA + bpf::K, 6)
        );
        assert_eq!(
            program.filter[3],
            bpf_stmt(bpf::LD + bpf::W + bpf::ABS, SECCOMP_DATA_NR_OFFSET)
        );

        // The first traced syscall: 101, no flag.
        assert_eq!(
            program.filter[4],
            bpf_jump(bpf::JMP + bpf::JEQ + bpf::K, 101, 0, 1)
        );
        assert_eq!(
            program.filter[5],
            bpf_stmt(bpf::RET + bpf::K, seccomp_ret::TRACE)
        );
        // The second: 102, FILTER_SYSEXIT.
        assert_eq!(
            program.filter[6],
            bpf_jump(bpf::JMP + bpf::JEQ + bpf::K, 102, 0, 1)
        );
        assert_eq!(
            program.filter[7],
            bpf_stmt(
                bpf::RET + bpf::K,
                seccomp_ret::TRACE + FILTER_SYSEXIT as u32
            )
        );
        // Allow, then kill.
        assert_eq!(
            program.filter[8],
            bpf_stmt(bpf::RET + bpf::K, seccomp_ret::ALLOW)
        );
        assert_eq!(
            program.filter[9],
            bpf_stmt(bpf::RET + bpf::K, seccomp_ret::KILL)
        );
    }

    #[test]
    fn unmapped_syscall_is_skipped() {
        // Only ABI_3, where every syscall is unmapped.
        let archs = vec![SeccompArch {
            value: AUDIT_ARCH_X86_64,
            abis: vec![ABI_3],
        }];
        let program = build_filter(&FakeTranslator, &sysnums(), &archs).unwrap();
        // start (4) + none + end (1) + finalize (1).
        assert_eq!(program.filter.len(), 6);
    }

    #[test]
    fn too_large_syscall_is_erange() {
        let mut program = SockFprog::default();
        assert_eq!(
            add_trace_syscall(&mut program, u32::MAX as u64 + 1, 0),
            Err(-ERANGE)
        );
        assert!(program.filter.is_empty());
    }

    #[test]
    fn section_length_check() {
        let mut program = SockFprog::default();
        start_arch_section(&mut program, AUDIT_ARCH_X86_64, 1).unwrap();
        // Pretend a trace statement was added: the check passes.
        add_trace_syscall(&mut program, 1, 0).unwrap();
        assert_eq!(end_arch_section(&mut program, 1), Ok(()));

        // A wrong count is caught.
        let mut program = SockFprog::default();
        start_arch_section(&mut program, AUDIT_ARCH_X86_64, 1).unwrap();
        assert_eq!(end_arch_section(&mut program, 1), Err(-ERANGE));
    }

    #[test]
    fn multi_arch_program() {
        let archs = vec![
            SeccompArch {
                value: AUDIT_ARCH_X86_64,
                abis: vec![ABI_DEFAULT, ABI_3],
            },
            SeccompArch {
                value: AUDIT_ARCH_I386,
                abis: vec![ABI_2],
            },
        ];
        let program = build_filter(&FakeTranslator, &sysnums(), &archs).unwrap();
        // x86_64 section: 4 + 4 + 0 + 1 = 9; i386: 4 + 4 + 1 = 9; kill: 1.
        assert_eq!(program.filter.len(), 9 + 9 + 1);
        // The i386 section checks its own architecture.
        assert_eq!(
            program.filter[9 + 1],
            bpf_jump(bpf::JMP + bpf::JEQ + bpf::K, AUDIT_ARCH_I386, 1, 0)
        );
        // And traces 201 and 202.
        assert_eq!(
            program.filter[9 + 4],
            bpf_jump(bpf::JMP + bpf::JEQ + bpf::K, 201, 0, 1)
        );
    }

    #[test]
    fn arch_descriptions() {
        let x86_64 = seccomp_archs_x86_64();
        assert_eq!(x86_64[0].value, AUDIT_ARCH_X86_64);
        assert_eq!(x86_64[0].abis, vec![ABI_DEFAULT, ABI_3]);
        assert_eq!(x86_64[1].value, AUDIT_ARCH_I386);
        assert_eq!(x86_64[1].abis, vec![ABI_2]);

        let aarch64 = seccomp_archs_aarch64();
        assert_eq!(aarch64[0].value, AUDIT_ARCH_AARCH64);
        assert_eq!(aarch64[1].value, AUDIT_ARCH_ARM);

        let arm = seccomp_archs_arm();
        assert_eq!(arm.len(), 1);
        assert_eq!(arm[0].value, AUDIT_ARCH_ARM);
        assert_eq!(arm[0].abis, vec![ABI_DEFAULT]);
    }

    #[test]
    fn remembered_flags() {
        let mut table = FilteredFlags::new();
        let proot = vec![
            FilteredSysnum {
                value: 1,
                flags: FILTER_SYSEXIT,
            },
            FilteredSysnum { value: 2, flags: 0 },
            FILTERED_SYSNUM_END,
        ];
        let extension = vec![
            FilteredSysnum {
                value: 2,
                flags: FILTER_SYSEXIT,
            },
            FILTERED_SYSNUM_END,
        ];
        remember_filtered_sysnums(&mut table, &proot, &[&extension]);
        assert_eq!(filtered_sysnum_flags(&table, 1), FILTER_SYSEXIT);
        assert_eq!(filtered_sysnum_flags(&table, 2), FILTER_SYSEXIT);
        assert_eq!(filtered_sysnum_flags(&table, 3), 0);
        // Out of range values are 0, like the C's cast check.
        assert_eq!(filtered_sysnum_flags(&table, -1), 0);
        assert_eq!(filtered_sysnum_flags(&table, PR_NB_SYSNUM as i32), 0);
    }

    #[test]
    fn installer_called_in_order() {
        #[derive(Default)]
        struct FakeInstaller {
            calls: Vec<String>,
            length: usize,
        }
        impl SeccompInstaller for FakeInstaller {
            fn set_no_new_privs(&mut self) -> Result<(), i32> {
                self.calls.push("no_new_privs".into());
                Ok(())
            }
            fn set_seccomp_filter(&mut self, program: &SockFprog) -> Result<(), i32> {
                self.calls.push("seccomp".into());
                self.length = program.filter.len();
                Ok(())
            }
        }
        let mut installer = FakeInstaller::default();
        let archs = seccomp_archs_x86_64();
        let program =
            set_seccomp_filters(&FakeTranslator, &mut installer, &sysnums(), &archs).unwrap();
        assert_eq!(installer.calls, vec!["no_new_privs", "seccomp"]);
        assert_eq!(installer.length, program.filter.len());
    }

    #[test]
    fn the_proot_sysnums_are_a_filtered_list() {
        let list = proot_filtered_sysnums();
        // Terminated by PR_void, as the C's talloc array.
        assert_eq!(list.last().unwrap().value, PR_VOID);
        // The C names all resolve to a Sysnum value, statx among them.
        let statx = list
            .iter()
            .find(|filtered| filtered.value == sysnum_rs::sysnum::Sysnum::statx as i32)
            .unwrap();
        assert_eq!(statx.flags, FILTER_SYSEXIT);
    }

    #[test]
    fn enabling_the_filter_installs_it() {
        #[derive(Default)]
        struct FakeInstaller {
            calls: Vec<String>,
        }
        impl SeccompInstaller for FakeInstaller {
            fn set_no_new_privs(&mut self) -> Result<(), i32> {
                self.calls.push("no_new_privs".into());
                Ok(())
            }
            fn set_seccomp_filter(&mut self, _program: &SockFprog) -> Result<(), i32> {
                self.calls.push("seccomp".into());
                Ok(())
            }
        }

        let mut installer = FakeInstaller::default();
        let archs = seccomp_archs_x86_64();
        let proot = vec![
            FilteredSysnum {
                value: 1,
                flags: FILTER_SYSEXIT,
            },
            FILTERED_SYSNUM_END,
        ];
        let extension = vec![
            FilteredSysnum { value: 1, flags: 0 },
            FilteredSysnum { value: 2, flags: 0 },
            FILTERED_SYSNUM_END,
        ];
        let program = enable_syscall_filtering(
            &FakeTranslator,
            &mut installer,
            true,
            &proot,
            &[&extension],
            &archs,
        )
        .unwrap();
        assert_eq!(installer.calls, vec!["no_new_privs", "seccomp"]);
        assert!(!program.filter.is_empty());

        // Without a tracee context, the C's assert fires.
        let result = std::panic::catch_unwind(|| {
            let mut installer = FakeInstaller::default();
            enable_syscall_filtering(&FakeTranslator, &mut installer, false, &[], &[], &archs)
        });
        assert!(result.is_err());
    }

    #[test]
    fn proot_sysnums_list() {
        let list = proot_sysnums();
        // openat is filtered, with no FILTER_SYSEXIT.
        let openat = list.iter().find(|(name, _)| *name == "openat").unwrap();
        assert_eq!(openat.1, 0);
        // statx is FILTER_SYSEXIT.
        let statx = list.iter().find(|(name, _)| *name == "statx").unwrap();
        assert_eq!(statx.1, FILTER_SYSEXIT);
        // Every FILTER_SYSEXIT name also appears in the helper list.
        for (name, flags) in &list {
            if *flags == FILTER_SYSEXIT {
                assert!(PROOT_SYSNUMS_FILTER_SYSEXIT.contains(name), "{name}");
            }
        }
    }

    #[test]
    fn the_proot_sysnums_build_a_filter() {
        // The real translation: its avoider is the host architecture's, not
        // always u64::MAX (x86_64 answers -2 for an unmapped syscall).
        struct RealTranslator;
        impl SysnumTranslator for RealTranslator {
            #[cfg_attr(
                target_pointer_width = "64",
                allow(trivial_numeric_casts, clippy::unnecessary_cast)
            )]
            fn detranslate_sysnum(&self, abi: i32, sysnum: i32) -> u64 {
                sysnum_rs::port::detranslate_sysnum(abi, sysnum) as u64
            }
        }
        let sysnums = proot_filtered_sysnums();
        for archs in [
            seccomp_archs_x86_64(),
            seccomp_archs_aarch64(),
            seccomp_archs_arm(),
        ] {
            let program = build_filter(&RealTranslator, &sysnums, &archs).unwrap();
            assert!(!program.filter.is_empty());
        }
    }

    #[test]
    fn jump_offsets_are_small() {
        let archs = seccomp_archs_aarch64();
        let many: Vec<FilteredSysnum> = (1..=200)
            .map(|value| FilteredSysnum { value, flags: 0 })
            .chain(std::iter::once(FILTERED_SYSNUM_END))
            .collect();
        let program = build_filter(&FakeTranslator, &many, &archs).unwrap();
        // The start section jumps over the whole section: its BPF_JA k is a
        // 32-bit field, but the trace statements only ever jump 0 or 1.
        for statement in &program.filter {
            if statement.code == bpf::JMP + bpf::JEQ + bpf::K {
                assert!(statement.jt <= 1);
                assert!(statement.jf <= 1);
            }
        }
        assert!(jump_offsets_fit());
    }
}
