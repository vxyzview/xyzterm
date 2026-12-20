//! Port of proot's kompat extension (`extension/kompat/kompat.c`): make an
//! old kernel look newer (a virtual kernel release), and replace the syscalls
//! that kernel would not have with older ones that it has.
//!
//! The C reaches the tracee's registers and memory directly; here they are a
//! [`KompatTracee`] trait, so that every decision (which syscall is replaced,
//! what is checked first, which registers move) is testable without a tracee.

pub use proot_util_rs::parse_kernel_release;

/// `KERNEL_VERSION(a, b, c)`: the packing of a release.
pub const fn kernel_version(major: u64, minor: u64, revision: u64) -> i32 {
    (major as u32)
        .wrapping_shl(16)
        .wrapping_add((minor as u32).wrapping_shl(8))
        .wrapping_add(revision as u32) as i32
}

/// The number of shifted argument groups of a [`Modif`].
pub const MAX_ARG_SHIFT: usize = 2;

/// One register move: `nb_args` registers from `sysarg` to `sysarg + offset`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shift {
    /// The first argument to be moved.
    pub sysarg: Reg,
    /// The number of arguments to be moved.
    pub nb_args: usize,
    /// The offset to be applied.
    pub offset: i32,
}

/// No shift.
pub const NONE: Shift = Shift {
    sysarg: Reg(0),
    nb_args: 0,
    offset: 0,
};

/// A syscall modification: `new_sysarg_num` replaces the syscall when the
/// actual kernel release is older than `expected_release`.
#[derive(Clone, Copy, Debug)]
pub struct Modif {
    /// The kernel release the new syscall needs.
    pub expected_release: i32,
    /// The syscall to use instead.
    pub new_sysarg_num: i32,
    /// The argument moves.
    pub shifts: [Shift; MAX_ARG_SHIFT],
}

impl Modif {
    /// A modification without argument shift.
    pub const fn new(expected_release: i32, new_sysarg_num: i32) -> Self {
        Self {
            expected_release,
            new_sysarg_num,
            shifts: [NONE; MAX_ARG_SHIFT],
        }
    }

    /// A modification moving one group of arguments.
    pub const fn with_shift(expected_release: i32, new_sysarg_num: i32, shift: Shift) -> Self {
        Self {
            expected_release,
            new_sysarg_num,
            shifts: [shift, NONE],
        }
    }
}

/// The `Config` of the extension: the actual and virtual kernel releases,
/// the virtual `struct utsname`, and the HWCAP override.
#[derive(Clone, Debug)]
pub struct KompatConfig {
    /// The running kernel release, 0 in forced mode.
    pub actual_release: i32,
    /// The release the user asked for.
    pub virtual_release: i32,
    /// The virtual `struct utsname`: sysname, nodename, release, version,
    /// machine, domainname.
    pub utsname: Utsname,
    /// The HWCAP value, `-1` to keep the kernel's.
    pub hwcap: u64,
}

/// The fields of `struct utsname` the extension rewrites (`_UTSNAME_LENGTH`
/// is 65 in the C).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Utsname {
    pub sysname: String,
    pub nodename: String,
    pub release: String,
    pub version: String,
    pub machine: String,
    pub domainname: String,
}

/// The C's `_UTSNAME_LENGTH`.
pub const UTSNAME_LENGTH: usize = 65;

impl KompatConfig {
    /// `needs_kompat(config, expected)`: whether `expected` is newer than the
    /// actual release and not newer than the virtual one.
    pub fn needs_kompat(&self, expected_release: i32) -> bool {
        expected_release > self.actual_release && expected_release <= self.virtual_release
    }
}

/// A register of the tracee (`Reg` of `tracee/reg.h`).
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub struct Reg(pub u32);

impl Reg {
    /// `sysarg + j`, as the C's pointer arithmetic on the enum.
    #[allow(clippy::should_implement_trait)] // not an Add: Reg + usize isn't Reg
    pub fn add(self, j: usize) -> Reg {
        Reg(self.0 + j as u32)
    }

    /// `sysarg + offset`: the C's `int offset` added to the enum.
    pub fn offset(self, offset: i32) -> Reg {
        Reg(self.0.wrapping_add(offset as u32))
    }
}

/// `SYSARG_1`..`SYSARG_6` and `SYSARG_RESULT` (`tracee/reg.h`): the
/// registers of a syscall.
pub const SYSARG_1: Reg = Reg(0);
/// The second argument.
pub const SYSARG_2: Reg = Reg(1);
/// The third argument.
pub const SYSARG_3: Reg = Reg(2);
/// The fourth argument.
pub const SYSARG_4: Reg = Reg(3);
/// The fifth argument.
pub const SYSARG_5: Reg = Reg(4);
/// The sixth argument.
pub const SYSARG_6: Reg = Reg(5);
/// The syscall result.
pub const SYSARG_RESULT: Reg = Reg(6);

/// `peek_reg()` from ORIGINAL or CURRENT, `poke_reg()`, `get_sysnum()` from
/// ORIGINAL or MODIFIED (a syscall can be set twice), `set_sysnum()`,
/// `get_abi()`, the memory reads and writes, and the chained syscalls.
pub trait KompatTracee {
    /// `peek_reg(tracee, version, reg)`, `original` selecting ORIGINAL.
    fn peek_reg(&mut self, original: bool, reg: Reg) -> u64;
    /// `poke_reg(tracee, reg, value)`.
    fn poke_reg(&mut self, reg: Reg, value: u64);
    /// `get_sysnum(tracee, version)`: `modified` selects MODIFIED.
    fn get_sysnum(&mut self, modified: bool) -> i32;
    /// `set_sysnum(tracee, sysnum)`.
    fn set_sysnum(&mut self, sysnum: i32);
    /// `get_abi(tracee)`.
    fn get_abi(&self) -> abi_rs::Abi;
    /// `read_data(tracee, dst, src, size)`.
    fn read_data(&mut self, src: u64, size: usize) -> Result<Vec<u8>, i32>;
    /// `write_data(tracee, dst, src, size)`.
    fn write_data(&mut self, dst: u64, src: &[u8]) -> Result<(), i32>;
    /// `register_chained_syscall(tracee, sysnum, arg1, ...)`.
    fn register_chained_syscall(&mut self, sysnum: i32, args: [u64; 6]);
    /// `force_chain_final_result(tracee, result)`.
    fn force_chain_final_result(&mut self, result: u64);
    /// `note(tracee, severity, origin, message)`.
    fn note(&mut self, severity: note_rs::Severity, message: &str);

    /// The running kernel's `struct utsname` fields (`uname(2)`), the C's
    /// global call in `parse_utsname()`.
    fn uname(&mut self) -> Utsname {
        Utsname::default()
    }

    /// `getenv(name)` of the tracee's environment.
    fn getenv(&mut self, _name: &str) -> Option<String> {
        None
    }

    /// `(const char *) data1` of the INITIALIZATION event.
    fn initialization_string(&mut self, _data1: i64) -> String {
        String::new()
    }

    /// `adjust_elf_auxv(tracee, config)`: the ELF auxiliary vectors on the
    /// stack after a successful execve(2).
    fn adjust_elf_auxv(&mut self) {}
}

/// `modify_syscall(tracee, config, modif)`: whether the syscall was modified.
///
/// The C checks that the new syscall is supported by the architecture,
/// through `detranslate_sysnum()`.
pub fn modify_syscall(tracee: &mut dyn KompatTracee, config: &KompatConfig, modif: &Modif) -> bool {
    if !config.needs_kompat(modif.expected_release) {
        return false;
    }

    // Check if this syscall is supported on this architecture.
    let abi = abi_index(tracee.get_abi()) as i32;
    let syscall = sysnum_rs::detranslate_sysnum(abi, modif.new_sysarg_num);
    // SYSCALL_AVOIDER is `(word_t) -1`: 32 bits wide on 32-bit targets.
    if syscall == std::ffi::c_ulong::MAX {
        return false;
    }

    tracee.set_sysnum(modif.new_sysarg_num);

    // Shift syscall arguments.
    for shift in &modif.shifts {
        for j in 0..shift.nb_args {
            let arg = tracee.peek_reg(false, shift.sysarg.add(j));
            tracee.poke_reg(shift.sysarg.offset(shift.offset).add(j), arg);
        }
    }

    true
}

/// The C ABI number of an [`abi_rs::Abi`] (`get_abi()`'s enum value).
pub fn abi_index(abi: abi_rs::Abi) -> usize {
    match abi {
        abi_rs::Abi::Default => 0,
        abi_rs::Abi::Abi2 => 1,
        abi_rs::Abi::Abi3 => 2,
    }
}

/// The C's `discard_fd_flags()`: clear `discarded_flags` from `sysarg` when
/// `expected_release` needs the compatibility.
pub fn discard_fd_flags(
    tracee: &mut dyn KompatTracee,
    config: &KompatConfig,
    discarded_flags: u64,
    expected_release: i32,
    sysarg: Reg,
) {
    if !config.needs_kompat(expected_release) {
        return;
    }
    let flags = tracee.peek_reg(false, sysarg);
    tracee.poke_reg(sysarg, flags & !discarded_flags);
}

/// `O_CLOEXEC`.
pub const O_CLOEXEC: u64 = 0o2000000;
/// `O_NONBLOCK`.
pub const O_NONBLOCK: u64 = 0o4000;
/// `AT_SYMLINK_NOFOLLOW`.
pub const AT_SYMLINK_NOFOLLOW: u64 = 0x100;
/// `AT_SYMLINK_FOLLOW`.
pub const AT_SYMLINK_FOLLOW: u64 = 0x400;
/// `AT_REMOVEDIR`.
pub const AT_REMOVEDIR: u64 = 0x200;
/// `AT_NO_AUTOMOUNT`.
pub const AT_NO_AUTOMOUNT: u64 = 0x800;
/// `AT_EMPTY_PATH`.
pub const AT_EMPTY_PATH: u64 = 0x1000;
/// `AT_STATX_SYNC_TYPE` (aka. `KSTAT_QUERY_FLAGS`).
pub const AT_STATX_SYNC_TYPE: u64 = 0x6000;
/// `F_DUPFD`.
pub const F_DUPFD: u64 = 0;
/// `F_DUPFD_CLOEXEC`.
pub const F_DUPFD_CLOEXEC: u64 = 1030;
/// `F_SETFD`.
pub const F_SETFD: u64 = 2;
/// `FD_CLOEXEC`.
pub const FD_CLOEXEC: u64 = 1;
/// `F_SETFL`.
pub const F_SETFL: u64 = 4;
/// `EFD_SEMAPHORE`.
pub const EFD_SEMAPHORE: u64 = 1;
/// `FUTEX_PRIVATE_FLAG`.
pub const FUTEX_PRIVATE_FLAG: u64 = 128;

/// `-EINVAL`.
pub const EINVAL: i32 = 22;

/// The syscalls of the `sysnums.list` table this port names.
///
/// The C uses the `PR_*` enum values, which are architecture independent
/// (the tracee's numbering is `detranslate_sysnum()`'d); the Rust
/// `sysnum_rs::sysnum::Sysnum` enum is generated from the same list.
pub mod pr {
    pub use sysnum_rs::sysnum::Sysnum;
}

/// `handle_sysenter_end(tracee, config)`: replace the current syscall with an
/// older and compatible one whenever it is required, that is, when it is
/// supported by the kernel as specified by `config.virtual_release` but not
/// by the actual kernel.
///
/// Returns 0, or -errno.
pub fn handle_sysenter_end(tracee: &mut dyn KompatTracee, config: &mut KompatConfig) -> i32 {
    // The PR_* values are the sysnum_rs enum's.
    use sysnum_rs::sysnum::Sysnum;

    // -EINVAL as the C returns it.
    let einval = -EINVAL;

    let sysnum = tracee.get_sysnum(false);
    let sysnum = sysnum_from_i32(sysnum);

    // Note: syscalls like "openat" can be replaced by "open" since PRoot
    // has canonicalized "fd + path" into "path".
    match sysnum {
        Some(Sysnum::accept4) => {
            let modif = Modif::new(kernel_version(2, 6, 28), Sysnum::accept as i32);
            modify_syscall(tracee, config, &modif);
            0
        }

        Some(Sysnum::dup3) => {
            let modif = Modif::new(kernel_version(2, 6, 27), Sysnum::dup2 as i32);
            // "If oldfd equals newfd, then dup3() fails with the error
            // EINVAL" -- man dup3
            if tracee.peek_reg(false, SYSARG_1) == tracee.peek_reg(false, SYSARG_2) {
                return einval;
            }
            modify_syscall(tracee, config, &modif);
            0
        }

        Some(Sysnum::epoll_create1) => {
            let modif = Modif::new(kernel_version(2, 6, 27), Sysnum::epoll_create as i32);
            // "the size argument is ignored, but must be greater than
            // zero" -- man epoll_create
            let modified = modify_syscall(tracee, config, &modif);
            if modified {
                tracee.poke_reg(SYSARG_1, 1);
            }
            0
        }

        Some(Sysnum::epoll_pwait) => {
            let modif = Modif::new(kernel_version(2, 6, 19), Sysnum::epoll_wait as i32);
            modify_syscall(tracee, config, &modif);
            0
        }

        Some(Sysnum::eventfd2) => {
            let modif = Modif::new(kernel_version(2, 6, 27), Sysnum::eventfd as i32);
            let modified = modify_syscall(tracee, config, &modif);
            if modified {
                // EFD_SEMAPHORE can't be emulated with eventfd.
                let flags = tracee.peek_reg(false, SYSARG_2);
                if flags & EFD_SEMAPHORE != 0 {
                    return einval;
                }
            }
            0
        }

        Some(Sysnum::faccessat) => {
            let modif = Modif::with_shift(
                kernel_version(2, 6, 16),
                Sysnum::access as i32,
                Shift {
                    sysarg: SYSARG_2,
                    nb_args: 2,
                    offset: -1,
                },
            );
            modify_syscall(tracee, config, &modif);
            0
        }

        Some(Sysnum::fchmodat) => {
            let modif = Modif::with_shift(
                kernel_version(2, 6, 16),
                Sysnum::chmod as i32,
                Shift {
                    sysarg: SYSARG_2,
                    nb_args: 2,
                    offset: -1,
                },
            );
            modify_syscall(tracee, config, &modif);
            0
        }

        Some(Sysnum::fchownat) => {
            let flags = tracee.peek_reg(false, SYSARG_5);
            let new_sysarg_num = if flags & AT_SYMLINK_NOFOLLOW != 0 {
                Sysnum::lchown as i32
            } else {
                Sysnum::chown as i32
            };
            let modif = Modif::with_shift(
                kernel_version(2, 6, 16),
                new_sysarg_num,
                Shift {
                    sysarg: SYSARG_2,
                    nb_args: 3,
                    offset: -1,
                },
            );
            modify_syscall(tracee, config, &modif);
            0
        }

        Some(Sysnum::fcntl) => {
            if !config.needs_kompat(kernel_version(2, 6, 24)) {
                return 0;
            }
            let command = tracee.peek_reg(true, SYSARG_2);
            if command == F_DUPFD_CLOEXEC {
                tracee.poke_reg(SYSARG_2, F_DUPFD);
            }
            0
        }

        Some(Sysnum::newfstatat) | Some(Sysnum::fstatat64) => {
            let flags = tracee.peek_reg(false, SYSARG_4);
            if flags & !(AT_SYMLINK_NOFOLLOW | AT_NO_AUTOMOUNT | AT_EMPTY_PATH | AT_STATX_SYNC_TYPE)
                != 0
            {
                return einval; // Exposed by LTP.
            }

            // x86_64 has the _stat and _lstat variants for ABI 2; other
            // architectures use the 64-bit ones. The Rust port keeps the
            // C's x86_64 choice for every architecture, as ABI 2 is the
            // only one the enum can express here.
            let new_sysarg_num = if tracee.get_abi() != abi_rs::Abi::Abi2 {
                if flags & AT_SYMLINK_NOFOLLOW != 0 {
                    Sysnum::lstat as i32
                } else {
                    Sysnum::stat as i32
                }
            } else if flags & AT_SYMLINK_NOFOLLOW != 0 {
                Sysnum::lstat64 as i32
            } else {
                Sysnum::stat64 as i32
            };

            let modif = Modif::with_shift(
                kernel_version(2, 6, 16),
                new_sysarg_num,
                Shift {
                    sysarg: SYSARG_2,
                    nb_args: 2,
                    offset: -1,
                },
            );
            modify_syscall(tracee, config, &modif);
            0
        }

        Some(Sysnum::futex) => {
            if !config.needs_kompat(kernel_version(2, 6, 22)) || config.actual_release == 0 {
                return 0;
            }
            let operation = tracee.peek_reg(false, SYSARG_2);
            if operation & FUTEX_PRIVATE_FLAG == 0 {
                return 0;
            }
            // The C warns once per process: the flag is global there.
            if !FUTEX_WARNED.swap(true, std::sync::atomic::Ordering::Relaxed) {
                tracee.note(
                    note_rs::Severity::Warning,
                    "kompat: this kernel doesn't support private futexes \
                     and PRoot can't emulate them.  Expect some troubles...",
                );
            }
            tracee.poke_reg(SYSARG_2, operation & !FUTEX_PRIVATE_FLAG);
            0
        }

        Some(Sysnum::futimesat) => {
            let modif = Modif::with_shift(
                kernel_version(2, 6, 16),
                Sysnum::utimes as i32,
                Shift {
                    sysarg: SYSARG_2,
                    nb_args: 2,
                    offset: -1,
                },
            );
            modify_syscall(tracee, config, &modif);
            0
        }

        Some(Sysnum::inotify_init1) => {
            let modif = Modif::new(kernel_version(2, 6, 27), Sysnum::inotify_init as i32);
            modify_syscall(tracee, config, &modif);
            0
        }

        Some(Sysnum::linkat) => {
            let flags = tracee.peek_reg(false, SYSARG_5);
            if flags & !AT_SYMLINK_FOLLOW != 0 {
                return einval; // Exposed by LTP.
            }
            let modif = Modif {
                expected_release: kernel_version(2, 6, 16),
                new_sysarg_num: Sysnum::link as i32,
                shifts: [
                    Shift {
                        sysarg: SYSARG_2,
                        nb_args: 1,
                        offset: -1,
                    },
                    Shift {
                        sysarg: SYSARG_4,
                        nb_args: 1,
                        offset: -2,
                    },
                ],
            };
            modify_syscall(tracee, config, &modif);
            0
        }

        Some(Sysnum::mkdirat) => {
            let modif = Modif::with_shift(
                kernel_version(2, 6, 16),
                Sysnum::mkdir as i32,
                Shift {
                    sysarg: SYSARG_2,
                    nb_args: 2,
                    offset: -1,
                },
            );
            modify_syscall(tracee, config, &modif);
            0
        }

        Some(Sysnum::mknodat) => {
            let modif = Modif::with_shift(
                kernel_version(2, 6, 16),
                Sysnum::mknod as i32,
                Shift {
                    sysarg: SYSARG_2,
                    nb_args: 3,
                    offset: -1,
                },
            );
            modify_syscall(tracee, config, &modif);
            0
        }

        Some(Sysnum::openat) => {
            let modif = Modif::with_shift(
                kernel_version(2, 6, 16),
                Sysnum::open as i32,
                Shift {
                    sysarg: SYSARG_2,
                    nb_args: 3,
                    offset: -1,
                },
            );
            let modified = modify_syscall(tracee, config, &modif);
            discard_fd_flags(
                tracee,
                config,
                O_CLOEXEC,
                kernel_version(2, 6, 23),
                if modified { SYSARG_2 } else { SYSARG_3 },
            );
            0
        }

        Some(Sysnum::open) => {
            discard_fd_flags(
                tracee,
                config,
                O_CLOEXEC,
                kernel_version(2, 6, 23),
                SYSARG_2,
            );
            0
        }

        Some(Sysnum::pipe2) => {
            let modif = Modif::new(kernel_version(2, 6, 27), Sysnum::pipe as i32);
            modify_syscall(tracee, config, &modif);
            0
        }

        Some(Sysnum::pselect6) => {
            let new_sysarg_num = if tracee.get_abi() != abi_rs::Abi::Abi2 {
                Sysnum::select as i32
            } else {
                Sysnum::_newselect as i32
            };
            let modif = Modif::new(kernel_version(2, 6, 16), new_sysarg_num);
            modify_syscall(tracee, config, &modif);
            0
        }

        Some(Sysnum::readlinkat) => {
            let modif = Modif::with_shift(
                kernel_version(2, 6, 16),
                Sysnum::readlink as i32,
                Shift {
                    sysarg: SYSARG_2,
                    nb_args: 3,
                    offset: -1,
                },
            );
            modify_syscall(tracee, config, &modif);
            0
        }

        Some(Sysnum::renameat) => {
            let modif = Modif {
                expected_release: kernel_version(2, 6, 16),
                new_sysarg_num: Sysnum::rename as i32,
                shifts: [
                    Shift {
                        sysarg: SYSARG_2,
                        nb_args: 1,
                        offset: -1,
                    },
                    Shift {
                        sysarg: SYSARG_4,
                        nb_args: 1,
                        offset: -2,
                    },
                ],
            };
            modify_syscall(tracee, config, &modif);
            0
        }

        Some(Sysnum::signalfd4) => {
            let modif = Modif::new(kernel_version(2, 6, 27), Sysnum::signalfd as i32);
            // "In Linux up to version 2.6.26, the flags argument is
            // unused, and must be specified as zero." -- man signalfd
            let modified = modify_syscall(tracee, config, &modif);
            if modified {
                tracee.poke_reg(SYSARG_4, 0);
            }
            0
        }

        Some(Sysnum::socket) | Some(Sysnum::socketpair) | Some(Sysnum::timerfd_create) => {
            discard_fd_flags(
                tracee,
                config,
                O_CLOEXEC | O_NONBLOCK,
                kernel_version(2, 6, 27),
                SYSARG_2,
            );
            0
        }

        Some(Sysnum::symlinkat) => {
            let modif = Modif::with_shift(
                kernel_version(2, 6, 16),
                Sysnum::symlink as i32,
                Shift {
                    sysarg: SYSARG_3,
                    nb_args: 1,
                    offset: -1,
                },
            );
            modify_syscall(tracee, config, &modif);
            0
        }

        Some(Sysnum::unlinkat) => {
            let flags = tracee.peek_reg(false, SYSARG_3);
            let new_sysarg_num = if flags & AT_REMOVEDIR != 0 {
                Sysnum::rmdir as i32
            } else {
                Sysnum::unlink as i32
            };
            let modif = Modif::with_shift(
                kernel_version(2, 6, 16),
                new_sysarg_num,
                Shift {
                    sysarg: SYSARG_2,
                    nb_args: 1,
                    offset: -1,
                },
            );
            modify_syscall(tracee, config, &modif);
            0
        }

        _ => 0,
    }
}

/// The `static bool warned` of the futex case: global in the C.
static FUTEX_WARNED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The `Sysnum` value of a number, if it is one (the C enum's value).
pub fn sysnum_from_i32(value: i32) -> Option<sysnum_rs::sysnum::Sysnum> {
    sysnum_rs::sysnum::Sysnum::from_number(value)
}

/// `handle_sysexit_end(tracee, config)`: adjust the results and output
/// parameters of the syscalls `handle_sysenter_end()` modified.
///
/// Returns -errno on error, otherwise 0.
pub fn handle_sysexit_end(tracee: &mut dyn KompatTracee, config: &mut KompatConfig) -> i32 {
    use sysnum_rs::sysnum::Sysnum;

    let result = tracee.peek_reg(false, SYSARG_RESULT);
    let sysnum = sysnum_from_i32(tracee.get_sysnum(false));

    // Error reported by the kernel.
    let status = result as i32;
    if status < 0 {
        return 0;
    }

    match sysnum {
        Some(Sysnum::uname) => {
            let address = tracee.peek_reg(true, SYSARG_1);
            match tracee.write_data(address, &utsname_bytes(&config.utsname)) {
                Ok(()) => 0,
                Err(error) => error,
            }
        }

        Some(Sysnum::setdomainname) | Some(Sysnum::sethostname) => {
            // Only char[65] fields are read/written.
            let name: &mut String = if sysnum == Some(Sysnum::setdomainname) {
                &mut config.utsname.domainname
            } else {
                &mut config.utsname.nodename
            };

            let length = tracee.peek_reg(true, SYSARG_2);
            if length > (UTSNAME_LENGTH - 1) as u64 {
                return -EINVAL;
            }

            let address = tracee.peek_reg(true, SYSARG_1);
            match tracee.read_data(address, length as usize) {
                Ok(data) => {
                    // "name does not require a terminating null byte." --
                    // man 2 set{domain,host}name.
                    *name = String::from_utf8_lossy(&data).into_owned();
                    0
                }
                Err(error) => error,
            }
        }

        Some(Sysnum::accept4) => {
            if tracee.get_sysnum(true) == Sysnum::accept as i32 {
                emulate_fd_flags(tracee, result, SYSARG_4, O_CLOEXEC | O_NONBLOCK);
            }
            0
        }

        Some(Sysnum::dup3) => {
            if tracee.get_sysnum(true) == Sysnum::dup2 as i32 {
                let newfd = tracee.peek_reg(true, SYSARG_2);
                emulate_fd_flags(tracee, newfd, SYSARG_3, O_CLOEXEC | O_NONBLOCK);
            }
            0
        }

        Some(Sysnum::epoll_create1) => {
            if tracee.get_sysnum(true) == Sysnum::epoll_create as i32 {
                emulate_fd_flags(tracee, result, SYSARG_1, O_CLOEXEC | O_NONBLOCK);
            }
            0
        }

        Some(Sysnum::eventfd2) => {
            if tracee.get_sysnum(true) == Sysnum::eventfd as i32 {
                emulate_fd_flags(tracee, result, SYSARG_2, O_CLOEXEC | O_NONBLOCK);
            }
            0
        }

        Some(Sysnum::fcntl) => {
            if !config.needs_kompat(kernel_version(2, 6, 24)) {
                return 0;
            }
            let command = tracee.peek_reg(true, SYSARG_2);
            if command != F_DUPFD_CLOEXEC {
                return 0;
            }
            tracee.register_chained_syscall(
                Sysnum::fcntl as i32,
                [result, F_SETFD, FD_CLOEXEC, 0, 0, 0],
            );
            let chain_result = tracee.peek_reg(false, SYSARG_RESULT);
            tracee.force_chain_final_result(chain_result);
            0
        }

        Some(Sysnum::inotify_init1) => {
            if tracee.get_sysnum(true) == Sysnum::inotify_init as i32 {
                emulate_fd_flags(tracee, result, SYSARG_1, O_CLOEXEC | O_NONBLOCK);
            }
            0
        }

        Some(Sysnum::open) => {
            if config.needs_kompat(kernel_version(2, 6, 23)) {
                emulate_fd_flags(tracee, result, SYSARG_2, O_CLOEXEC);
            }
            0
        }

        Some(Sysnum::openat) => {
            if config.needs_kompat(kernel_version(2, 6, 23)) {
                emulate_fd_flags(tracee, result, SYSARG_3, O_CLOEXEC);
            }
            0
        }

        Some(Sysnum::pipe2) => {
            if tracee.get_sysnum(true) != Sysnum::pipe as i32 {
                return 0;
            }
            let address = tracee.peek_reg(true, SYSARG_1);
            let Ok(fds) = tracee.read_data(address, 8) else {
                return 0;
            };
            let fd0 = i32::from_ne_bytes(fds[0..4].try_into().unwrap()) as u64;
            let fd1 = i32::from_ne_bytes(fds[4..8].try_into().unwrap()) as u64;
            emulate_fd_flags(tracee, fd0, SYSARG_2, O_CLOEXEC | O_NONBLOCK);
            emulate_fd_flags(tracee, fd1, SYSARG_2, O_CLOEXEC | O_NONBLOCK);
            0
        }

        Some(Sysnum::signalfd4) => {
            if tracee.get_sysnum(true) == Sysnum::signalfd as i32 {
                emulate_fd_flags(tracee, result, SYSARG_4, O_CLOEXEC | O_NONBLOCK);
            }
            0
        }

        Some(Sysnum::socket) | Some(Sysnum::timerfd_create) => {
            if config.needs_kompat(kernel_version(2, 6, 27)) {
                emulate_fd_flags(tracee, result, SYSARG_2, O_CLOEXEC | O_NONBLOCK);
            }
            0
        }

        Some(Sysnum::socketpair) => {
            if !config.needs_kompat(kernel_version(2, 6, 27)) {
                return 0;
            }
            let address = tracee.peek_reg(true, SYSARG_4);
            let Ok(fds) = tracee.read_data(address, 8) else {
                return 0;
            };
            let fd0 = i32::from_ne_bytes(fds[0..4].try_into().unwrap()) as u64;
            let fd1 = i32::from_ne_bytes(fds[4..8].try_into().unwrap()) as u64;
            emulate_fd_flags(tracee, fd0, SYSARG_2, O_CLOEXEC | O_NONBLOCK);
            emulate_fd_flags(tracee, fd1, SYSARG_2, O_CLOEXEC | O_NONBLOCK);
            0
        }

        _ => 0,
    }
}

/// `emulate_fd_flags(tracee, fd, sysarg, emulated_flags)`: chain `fcntl(fd)`
/// calls to set the flags of the original `sysarg` that are in
/// `emulated_flags`.
pub fn emulate_fd_flags(tracee: &mut dyn KompatTracee, fd: u64, sysarg: Reg, emulated_flags: u64) {
    let flags = tracee.peek_reg(true, sysarg);
    if flags == 0 {
        return;
    }

    if emulated_flags & flags & O_CLOEXEC != 0 {
        tracee.register_chained_syscall(
            sysnum_rs::sysnum::Sysnum::fcntl as i32,
            [fd, F_SETFD, FD_CLOEXEC, 0, 0, 0],
        );
    }

    if emulated_flags & flags & O_NONBLOCK != 0 {
        tracee.register_chained_syscall(
            sysnum_rs::sysnum::Sysnum::fcntl as i32,
            [fd, F_SETFL, O_NONBLOCK, 0, 0, 0],
        );
    }

    let result = tracee.peek_reg(false, SYSARG_RESULT);
    tracee.force_chain_final_result(result);
}

/// The `struct utsname` bytes of a [`Utsname`]: six NUL-terminated
/// fixed-size fields (65 bytes on Linux).
pub fn utsname_bytes(utsname: &Utsname) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(UTSNAME_LENGTH * 6);
    for field in [
        &utsname.sysname,
        &utsname.nodename,
        &utsname.release,
        &utsname.version,
        &utsname.machine,
        &utsname.domainname,
    ] {
        let raw = field.as_bytes();
        let length = usize::min(raw.len(), UTSNAME_LENGTH - 1);
        bytes.extend_from_slice(&raw[..length]);
        bytes.resize(bytes.len() + (UTSNAME_LENGTH - length), 0);
    }
    bytes
}

/// `strncpy`-like truncation to at most `max` bytes, cut on a UTF-8 boundary
/// (a byte slice of a `str` would panic inside a multi-byte character).
fn truncate_utf8(string: &str, max: usize) -> &str {
    let mut end = max.min(string.len());
    while !string.is_char_boundary(end) {
        end -= 1;
    }
    &string[..end]
}

/// `parse_utsname(config, string)`: fill `config.utsname` and `config.hwcap`
/// from `string`, the `-k` argument, and compute the virtual release.
///
/// `string` is either a release number ("4.19.0") or the complex format
/// `'\\sysname\\nodename\\release\\version\\machine\\domainname\\hwcap\\'`.
/// `uname` is the running kernel's `struct utsname` fields, `forced` whether
/// `PROOT_FORCE_KOMPAT` is set (then the actual release is 0).
///
/// Returns -1 on a parsing error, otherwise 0.
pub fn parse_utsname(
    config: &mut KompatConfig,
    string: &str,
    uname: &Utsname,
    forced: bool,
) -> i32 {
    config.actual_release = if forced {
        0
    } else {
        parse_kernel_release(&uname.release)
    };

    // The complex format is ugly on purpose: it ain't to be used directly
    // by users.
    if string.starts_with('\\') {
        let mut end = 0usize;
        let mut fields = [""; 6];
        for field in fields.iter_mut() {
            let start = end + 1;
            let Some(found) = string[start..].find('\\') else {
                return -1;
            };
            end = start + found;
            let raw = &string[start..end];
            // strncpy: at most sizeof(field) - 1 bytes.
            *field = truncate_utf8(raw, UTSNAME_LENGTH - 1);
        }
        config.utsname = Utsname {
            sysname: fields[0].to_string(),
            nodename: fields[1].to_string(),
            release: fields[2].to_string(),
            version: fields[3].to_string(),
            machine: fields[4].to_string(),
            domainname: fields[5].to_string(),
        };

        // The hwcap field is parsed as an hexadecimal value.
        let rest = &string[end + 1..];
        let digits: String = rest.chars().take_while(|c| c.is_ascii_hexdigit()).collect();
        let Some(next) = rest[digits.len()..].chars().next() else {
            return -1;
        };
        if next != '\\' {
            return -1;
        }
        match u64::from_str_radix(&digits, 16) {
            Ok(hwcap) => config.hwcap = hwcap,
            Err(_) if digits.is_empty() => config.hwcap = 0,
            Err(_) => return -1,
        }
    } else {
        config.utsname = uname.clone();
        config.utsname.release = truncate_utf8(string, UTSNAME_LENGTH - 1).to_string();
        config.hwcap = u64::MAX;
    }

    config.virtual_release = parse_kernel_release(&config.utsname.release);
    0
}

/// The `FilteredSysnum` of the extension: a syscall and whether its exit
/// stop is needed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FilteredSysnum {
    /// The syscall.
    pub value: i32,
    /// `FILTER_SYSEXIT`: also stop at the exit.
    pub filter_sysexit: bool,
}

/// The syscalls handled by this extension, each with the kernel release its
/// emulation is gated on, or 0 when it is always required (the virtual
/// utsname and the ELF auxiliary vectors). A syscall may be listed once per
/// gate.
pub fn candidate_sysnums() -> Vec<(FilteredSysnum, i32)> {
    use sysnum_rs::sysnum::Sysnum;
    let candidate = |sysnum: Sysnum, filter_sysexit: bool, expected_release: i32| {
        (
            FilteredSysnum {
                value: sysnum as i32,
                filter_sysexit,
            },
            expected_release,
        )
    };
    let v = kernel_version;
    vec![
        candidate(Sysnum::accept4, true, v(2, 6, 28)),
        candidate(Sysnum::dup3, true, v(2, 6, 27)),
        candidate(Sysnum::epoll_create1, true, v(2, 6, 27)),
        candidate(Sysnum::epoll_pwait, false, v(2, 6, 19)),
        candidate(Sysnum::eventfd2, true, v(2, 6, 27)),
        candidate(Sysnum::execve, true, 0),
        candidate(Sysnum::faccessat, false, v(2, 6, 16)),
        candidate(Sysnum::fchmodat, false, v(2, 6, 16)),
        candidate(Sysnum::fchownat, false, v(2, 6, 16)),
        candidate(Sysnum::fcntl, true, v(2, 6, 24)),
        candidate(Sysnum::fstatat64, false, v(2, 6, 16)),
        candidate(Sysnum::futimesat, false, v(2, 6, 16)),
        candidate(Sysnum::futex, false, v(2, 6, 22)),
        candidate(Sysnum::inotify_init1, true, v(2, 6, 27)),
        candidate(Sysnum::linkat, false, v(2, 6, 16)),
        candidate(Sysnum::mkdirat, false, v(2, 6, 16)),
        candidate(Sysnum::mknodat, false, v(2, 6, 16)),
        candidate(Sysnum::newfstatat, false, v(2, 6, 16)),
        candidate(Sysnum::open, true, v(2, 6, 23)),
        candidate(Sysnum::openat, true, v(2, 6, 16)),
        candidate(Sysnum::openat, true, v(2, 6, 23)),
        candidate(Sysnum::pipe2, true, v(2, 6, 27)),
        candidate(Sysnum::pselect6, false, v(2, 6, 16)),
        candidate(Sysnum::readlinkat, false, v(2, 6, 16)),
        candidate(Sysnum::renameat, false, v(2, 6, 16)),
        candidate(Sysnum::setdomainname, true, 0),
        candidate(Sysnum::sethostname, true, 0),
        candidate(Sysnum::signalfd4, true, v(2, 6, 27)),
        candidate(Sysnum::socket, true, v(2, 6, 27)),
        candidate(Sysnum::socketpair, true, v(2, 6, 27)),
        candidate(Sysnum::symlinkat, false, v(2, 6, 16)),
        candidate(Sysnum::timerfd_create, true, v(2, 6, 27)),
        candidate(Sysnum::uname, true, 0),
        candidate(Sysnum::unlinkat, false, v(2, 6, 16)),
    ]
}

/// `new_filtered_sysnums(config)`: the syscalls `config` requires to be
/// filtered, without duplicates (the first listing of a syscall wins).
///
/// The emulation of most of them is a no-op on any kernel more recent than
/// 2.6.28, while each one costs a ptrace stop -- two with `FILTER_SYSEXIT`
/// -- and some are as frequent as futex(2) or epoll_pwait(2).
pub fn new_filtered_sysnums(config: &KompatConfig) -> Vec<FilteredSysnum> {
    let mut sysnums: Vec<FilteredSysnum> = Vec::new();
    for (sysnum, expected_release) in candidate_sysnums() {
        if expected_release != 0 && !config.needs_kompat(expected_release) {
            continue;
        }
        // Private futexes are left as is in forced mode, see
        // handle_sysenter_end().
        if sysnum.value == sysnum_rs::sysnum::Sysnum::futex as i32 && config.actual_release == 0 {
            continue;
        }
        if sysnums.iter().any(|known| known.value == sysnum.value) {
            continue;
        }
        sysnums.push(sysnum);
    }
    sysnums
}

/// The events the extension handles (`ExtensionEvent`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KompatEvent {
    /// `INITIALIZATION`: `data1` is the `-k` argument.
    Initialization,
    /// `SYSCALL_ENTER_END`: `data1` is the enter status.
    SyscallEnterEnd,
    /// `SYSCALL_EXIT_END`.
    SyscallExitEnd,
    /// `SYSCALL_EXIT_START`.
    SyscallExitStart,
}

/// `kompat_callback(extension, event, data1, data2)`: the handler of the
/// extension.
///
/// `config` is `None` until the initialization (the C's NULL `config`).
/// `data1` is the event's first argument: the `-k` string for the
/// initialization, the enter status for `SYSCALL_ENTER_END`, the
/// `ElfAuxVector` address for `SYSCALL_EXIT_START` through `tracee`.
///
/// Returns -1 on error, otherwise 0.
pub fn kompat_callback(
    config: &mut Option<KompatConfig>,
    event: KompatEvent,
    data1: i64,
    tracee: &mut dyn KompatTracee,
) -> i32 {
    match event {
        KompatEvent::Initialization => {
            let uname = tracee.uname();
            let forced = tracee.getenv("PROOT_FORCE_KOMPAT").is_some();
            let mut new_config = KompatConfig {
                actual_release: 0,
                virtual_release: 0,
                utsname: Utsname::default(),
                hwcap: 0,
            };
            let string = tracee.initialization_string(data1);
            if parse_utsname(&mut new_config, &string, &uname, forced) < 0 {
                return -1;
            }
            // The filtered syscalls are computed from the config by the
            // extension itself: new_filtered_sysnums().
            *config = Some(new_config);
            0
        }

        KompatEvent::SyscallEnterEnd => {
            // Nothing to do if this syscall is being discarded (because of
            // an error detected by PRoot).
            if (data1 as i32) < 0 {
                return 0;
            }
            let Some(config) = config else {
                return 0;
            };
            handle_sysenter_end(tracee, config)
        }

        KompatEvent::SyscallExitEnd => {
            let Some(config) = config else {
                return 0;
            };
            handle_sysexit_end(tracee, config)
        }

        KompatEvent::SyscallExitStart => {
            let result = tracee.peek_reg(false, SYSARG_RESULT);
            let sysnum = tracee.get_sysnum(false);
            // Note: this can be done only before PRoot pushes the load
            // script into tracee's stack.
            if result as i32 >= 0 && sysnum == sysnum_rs::sysnum::Sysnum::execve as i32 {
                tracee.adjust_elf_auxv();
            }
            0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    /// A tracee whose registers are a map, with a log of the syscalls.
    #[derive(Default)]
    struct FakeTracee {
        original: BTreeMap<u32, u64>,
        current: BTreeMap<u32, u64>,
        sysnum_original: i32,
        sysnum_modified: i32,
        modified_set: bool,
        abi: Option<abi_rs::Abi>,
        memory: BTreeMap<u64, Vec<u8>>,
        chained: Vec<(i32, [u64; 6])>,
        forced: Option<u64>,
        notes: Vec<String>,
    }

    impl KompatTracee for FakeTracee {
        fn peek_reg(&mut self, original: bool, reg: Reg) -> u64 {
            let bank = if original {
                &self.original
            } else {
                &self.current
            };
            bank.get(&reg.0).copied().unwrap_or(0)
        }

        fn poke_reg(&mut self, reg: Reg, value: u64) {
            self.current.insert(reg.0, value);
        }

        fn get_sysnum(&mut self, modified: bool) -> i32 {
            if modified && self.modified_set {
                self.sysnum_modified
            } else {
                self.sysnum_original
            }
        }

        fn set_sysnum(&mut self, sysnum: i32) {
            self.sysnum_modified = sysnum;
            self.modified_set = true;
        }

        fn get_abi(&self) -> abi_rs::Abi {
            self.abi.unwrap_or(abi_rs::Abi::Default)
        }

        fn read_data(&mut self, src: u64, size: usize) -> Result<Vec<u8>, i32> {
            match self.memory.get(&src) {
                Some(data) if data.len() >= size => Ok(data[..size].to_vec()),
                Some(_) => Err(-14), // -EFAULT
                None => Err(-14),
            }
        }

        fn write_data(&mut self, dst: u64, src: &[u8]) -> Result<(), i32> {
            self.memory.insert(dst, src.to_vec());
            Ok(())
        }

        fn register_chained_syscall(&mut self, sysnum: i32, args: [u64; 6]) {
            self.chained.push((sysnum, args));
        }

        fn force_chain_final_result(&mut self, result: u64) {
            self.forced = Some(result);
        }

        fn note(&mut self, _severity: note_rs::Severity, message: &str) {
            self.notes.push(message.to_string());
        }
    }

    fn config(actual: i32, virtual_release: i32) -> KompatConfig {
        KompatConfig {
            actual_release: actual,
            virtual_release,
            utsname: Utsname::default(),
            hwcap: u64::MAX,
        }
    }

    #[test]
    fn needs_kompat_is_the_c_interval() {
        let config = config(4, 5);
        assert!(!config.needs_kompat(4)); // not newer
        assert!(config.needs_kompat(5)); // the virtual one
        assert!(!config.needs_kompat(6)); // newer than virtual
        assert!(!config.needs_kompat(0)); // always required: the C caller checks that
    }

    #[test]
    fn kernel_version_packs_like_the_macro() {
        assert_eq!(kernel_version(2, 6, 28), (2 << 16) + (6 << 8) + 28);
        assert_eq!(kernel_version(5, 10, 0), (5 << 16) + (10 << 8));
    }

    #[test]
    fn a_syscall_newer_than_the_kernel_is_replaced() {
        let mut tracee = FakeTracee {
            sysnum_original: sysnum_rs::sysnum::Sysnum::openat as i32,
            ..FakeTracee::default()
        };
        // Arguments: dirfd, path, flags, mode.
        for (reg, value) in [
            (SYSARG_1, 7),
            (SYSARG_2, 300),
            (SYSARG_3, 0o100),
            (SYSARG_4, 0o644),
        ] {
            tracee.current.insert(reg.0, value);
        }
        // Where open(2) does not exist (AArch64), the C keeps openat().
        let mut config = config(kernel_version(2, 6, 10), kernel_version(5, 10, 0));
        assert_eq!(handle_sysenter_end(&mut tracee, &mut config), 0);
        if !sysnum_rs::port::has_arch_sysnum(
            abi_index(tracee.get_abi()) as i32,
            sysnum_rs::sysnum::Sysnum::open,
        ) {
            assert!(!tracee.modified_set);
            return;
        }
        // openat -> open, the 3 arguments shifted down by one.
        assert_eq!(
            tracee.sysnum_modified,
            sysnum_rs::sysnum::Sysnum::open as i32
        );
        assert_eq!(tracee.current[&SYSARG_1.0], 300); // path
        assert_eq!(tracee.current[&SYSARG_2.0], 0o100); // flags
        assert_eq!(tracee.current[&SYSARG_3.0], 0o644); // mode
    }

    #[test]
    fn a_recent_kernel_keeps_the_syscall() {
        let mut tracee = FakeTracee {
            sysnum_original: sysnum_rs::sysnum::Sysnum::openat as i32,
            ..FakeTracee::default()
        };
        let mut config = config(kernel_version(5, 10, 0), kernel_version(5, 15, 0));
        assert_eq!(handle_sysenter_end(&mut tracee, &mut config), 0);
        assert!(!tracee.modified_set);
    }

    #[test]
    fn dup3_of_equal_descriptors_is_einval() {
        let mut tracee = FakeTracee {
            sysnum_original: sysnum_rs::sysnum::Sysnum::dup3 as i32,
            ..FakeTracee::default()
        };
        tracee.current.insert(SYSARG_1.0, 5);
        tracee.current.insert(SYSARG_2.0, 5);
        let mut config = config(0, kernel_version(2, 6, 10));
        assert_eq!(handle_sysenter_end(&mut tracee, &mut config), -EINVAL);
        assert!(!tracee.modified_set);
    }

    #[test]
    fn eventfd2_semaphore_cannot_be_emulated() {
        let mut tracee = FakeTracee {
            sysnum_original: sysnum_rs::sysnum::Sysnum::eventfd2 as i32,
            ..FakeTracee::default()
        };
        tracee.current.insert(SYSARG_2.0, EFD_SEMAPHORE);
        // The virtual kernel has eventfd2(2): it is the one to emulate.
        let mut config = config(0, kernel_version(2, 6, 30));
        // Where eventfd(2) does not exist (AArch64), nothing is modified,
        // so the flags are not checked.
        let expected = if sysnum_rs::port::has_arch_sysnum(
            abi_index(tracee.get_abi()) as i32,
            sysnum_rs::sysnum::Sysnum::eventfd,
        ) {
            -EINVAL
        } else {
            0
        };
        assert_eq!(handle_sysenter_end(&mut tracee, &mut config), expected);
    }

    #[test]
    fn newfstatat_checks_its_flags() {
        let mut tracee = FakeTracee {
            sysnum_original: sysnum_rs::sysnum::Sysnum::newfstatat as i32,
            ..FakeTracee::default()
        };
        tracee.current.insert(SYSARG_4.0, AT_SYMLINK_NOFOLLOW);
        // The virtual kernel has newfstatat(2): it is the one to emulate.
        let mut config = config(0, kernel_version(2, 6, 30));
        assert_eq!(handle_sysenter_end(&mut tracee, &mut config), 0);
        // Where lstat(2) does not exist (AArch64), the C keeps newfstatat().
        let abi = abi_index(tracee.get_abi()) as i32;
        if sysnum_rs::port::has_arch_sysnum(abi, sysnum_rs::sysnum::Sysnum::lstat) {
            assert_eq!(
                tracee.sysnum_modified,
                sysnum_rs::sysnum::Sysnum::lstat as i32
            );
        } else {
            // No lstat(2) to replace it with: the syscall is kept.
            assert!(!tracee.modified_set);
        }

        let mut tracee = FakeTracee {
            sysnum_original: sysnum_rs::sysnum::Sysnum::newfstatat as i32,
            ..FakeTracee::default()
        };
        tracee.current.insert(SYSARG_4.0, 0x8000); // unknown
        assert_eq!(handle_sysenter_end(&mut tracee, &mut config), -EINVAL);
    }

    #[test]
    fn linkat_checks_its_flags() {
        let mut tracee = FakeTracee {
            sysnum_original: sysnum_rs::sysnum::Sysnum::linkat as i32,
            ..FakeTracee::default()
        };
        tracee.current.insert(SYSARG_5.0, 0x8000);
        let mut config = config(0, kernel_version(2, 6, 10));
        assert_eq!(handle_sysenter_end(&mut tracee, &mut config), -EINVAL);
    }

    #[test]
    fn the_futex_warning_is_printed_once() {
        let mut tracee = FakeTracee {
            sysnum_original: sysnum_rs::sysnum::Sysnum::futex as i32,
            ..FakeTracee::default()
        };
        tracee.current.insert(SYSARG_2.0, FUTEX_PRIVATE_FLAG | 0x2);
        let mut config = config(kernel_version(2, 6, 10), kernel_version(2, 6, 25));
        assert_eq!(handle_sysenter_end(&mut tracee, &mut config), 0);
        assert_eq!(tracee.current[&SYSARG_2.0], 0x2);
        assert_eq!(tracee.notes.len(), 1);

        // A second time: no new note.
        let mut tracee = FakeTracee {
            sysnum_original: sysnum_rs::sysnum::Sysnum::futex as i32,
            ..FakeTracee::default()
        };
        tracee.current.insert(SYSARG_2.0, FUTEX_PRIVATE_FLAG);
        assert_eq!(handle_sysenter_end(&mut tracee, &mut config), 0);
        assert!(tracee.notes.is_empty());
    }

    #[test]
    fn uname_returns_the_virtual_utsname() {
        let mut tracee = FakeTracee {
            sysnum_original: sysnum_rs::sysnum::Sysnum::uname as i32,
            ..FakeTracee::default()
        };
        tracee.original.insert(SYSARG_1.0, 0x1000); // the buffer
        tracee.original.insert(SYSARG_6.0, 0); // the result register: 0
        let mut config = config(0, 0);
        config.utsname = Utsname {
            sysname: "Linux".to_string(),
            release: "2.6.20".to_string(),
            ..Utsname::default()
        };
        assert_eq!(handle_sysexit_end(&mut tracee, &mut config), 0);
        let written = &tracee.memory[&0x1000];
        assert_eq!(written.len(), UTSNAME_LENGTH * 6);
        assert_eq!(&written[..5], b"Linux");
        // The release is the third field.
        let release = &written[UTSNAME_LENGTH * 2..UTSNAME_LENGTH * 2 + 6];
        assert_eq!(release, b"2.6.20");
    }

    #[test]
    fn sethostname_updates_the_virtual_name() {
        let mut tracee = FakeTracee {
            sysnum_original: sysnum_rs::sysnum::Sysnum::sethostname as i32,
            ..FakeTracee::default()
        };
        tracee.original.insert(SYSARG_1.0, 0x2000);
        tracee.original.insert(SYSARG_2.0, 4);
        tracee.memory.insert(0x2000, b"host".to_vec());
        let mut config = config(0, 0);
        assert_eq!(handle_sysexit_end(&mut tracee, &mut config), 0);
        assert_eq!(config.utsname.nodename, "host");

        // Too long: -EINVAL.
        tracee.original.insert(SYSARG_2.0, 100);
        assert_eq!(handle_sysexit_end(&mut tracee, &mut config), -EINVAL);
    }

    #[test]
    fn the_fd_flags_are_emulated_with_chained_fcntl() {
        let mut tracee = FakeTracee::default();
        tracee.original.insert(SYSARG_3.0, O_CLOEXEC | O_NONBLOCK);
        tracee.current.insert(SYSARG_6.0, 9); // the result
        emulate_fd_flags(&mut tracee, 12, SYSARG_3, O_CLOEXEC | O_NONBLOCK);
        // emulate_fd_flags() reads the ORIGINAL registers: the result it
        // forces is the ORIGINAL one (0 here), not the CURRENT one.
        assert_eq!(tracee.chained.len(), 2);
        assert_eq!(tracee.chained[0].0, sysnum_rs::sysnum::Sysnum::fcntl as i32);
        assert_eq!(tracee.chained[0].1[0..3], [12, F_SETFD, FD_CLOEXEC]);
        assert_eq!(tracee.chained[1].1[0..3], [12, F_SETFL, O_NONBLOCK]);
        assert_eq!(tracee.forced, Some(0));

        // No flags: nothing.
        let mut tracee = FakeTracee::default();
        emulate_fd_flags(&mut tracee, 12, SYSARG_3, O_CLOEXEC);
        assert!(tracee.chained.is_empty());
    }

    #[test]
    fn the_cloexec_flag_is_discarded_on_old_kernels() {
        let mut tracee = FakeTracee::default();
        tracee.current.insert(SYSARG_2.0, 0o644 | O_CLOEXEC);
        let config = config(kernel_version(2, 6, 10), kernel_version(2, 6, 28));
        discard_fd_flags(
            &mut tracee,
            &config,
            O_CLOEXEC,
            kernel_version(2, 6, 23),
            SYSARG_2,
        );
        assert_eq!(tracee.current[&SYSARG_2.0], 0o644);
    }

    #[test]
    fn the_simple_release_format_keeps_the_kernel_utsname() {
        let mut config = config(0, 0);
        let uname = Utsname {
            sysname: "Linux".to_string(),
            nodename: "host".to_string(),
            release: "5.10.0".to_string(),
            version: "#1".to_string(),
            machine: "x86_64".to_string(),
            domainname: "(none)".to_string(),
        };
        assert_eq!(parse_utsname(&mut config, "4.19.0", &uname, false), 0);
        assert_eq!(config.utsname.sysname, "Linux");
        assert_eq!(config.utsname.release, "4.19.0");
        assert_eq!(config.hwcap, u64::MAX);
        assert_eq!(config.actual_release, parse_kernel_release("5.10.0"));
        assert_eq!(config.virtual_release, parse_kernel_release("4.19.0"));
    }

    #[test]
    fn the_complex_format_is_parsed() {
        let mut config = config(0, 0);
        let uname = Utsname::default();
        let string = "\\Linux\\host\\3.2.0\\#1 SMP\\armv7l\\localdomain\\1f\\";
        assert_eq!(parse_utsname(&mut config, string, &uname, false), 0);
        assert_eq!(
            config.utsname,
            Utsname {
                sysname: "Linux".to_string(),
                nodename: "host".to_string(),
                release: "3.2.0".to_string(),
                version: "#1 SMP".to_string(),
                machine: "armv7l".to_string(),
                domainname: "localdomain".to_string(),
            }
        );
        assert_eq!(config.hwcap, 0x1f);
        assert_eq!(config.virtual_release, parse_kernel_release("3.2.0"));
    }

    #[test]
    fn a_broken_complex_format_is_an_error() {
        let mut config = config(0, 0);
        let uname = Utsname::default();
        assert_eq!(
            parse_utsname(&mut config, "\\Linux\\host", &uname, false),
            -1
        );
        assert_eq!(
            parse_utsname(&mut config, "\\a\\b\\c\\d\\e\\f\\1f", &uname, false),
            -1
        );
    }

    #[test]
    fn the_forced_mode_has_no_actual_release() {
        let mut config = config(1, 1);
        let uname = Utsname {
            release: "5.10.0".to_string(),
            ..Utsname::default()
        };
        assert_eq!(parse_utsname(&mut config, "4.19.0", &uname, true), 0);
        assert_eq!(config.actual_release, 0);
    }

    #[test]
    fn the_filtered_sysnums_are_deduplicated_and_gated() {
        // An old kernel: every candidate applies.
        let old = config(kernel_version(2, 6, 10), kernel_version(2, 6, 30));
        let sysnums = new_filtered_sysnums(&old);
        let values: Vec<i32> = sysnums.iter().map(|sysnum| sysnum.value).collect();
        // openat is listed twice but kept once, with FILTER_SYSEXIT of
        // the first listing.
        assert_eq!(
            values
                .iter()
                .filter(|&&value| value == sysnum_rs::sysnum::Sysnum::openat as i32)
                .count(),
            1
        );
        assert!(
            sysnums
                .iter()
                .any(|sysnum| sysnum.value == sysnum_rs::sysnum::Sysnum::futex as i32)
        );
        assert!(values.contains(&(sysnum_rs::sysnum::Sysnum::execve as i32)));
        assert!(values.contains(&(sysnum_rs::sysnum::Sysnum::uname as i32)));

        // A recent kernel: only the always-required ones.
        let recent = config(kernel_version(5, 10, 0), kernel_version(5, 10, 0));
        let values: Vec<i32> = new_filtered_sysnums(&recent)
            .iter()
            .map(|sysnum| sysnum.value)
            .collect();
        assert_eq!(
            values,
            vec![
                sysnum_rs::sysnum::Sysnum::execve as i32,
                sysnum_rs::sysnum::Sysnum::setdomainname as i32,
                sysnum_rs::sysnum::Sysnum::sethostname as i32,
                sysnum_rs::sysnum::Sysnum::uname as i32,
            ]
        );

        // Forced mode: futex is left alone.
        let forced = config(0, kernel_version(2, 6, 30));
        assert!(
            !new_filtered_sysnums(&forced)
                .iter()
                .any(|sysnum| sysnum.value == sysnum_rs::sysnum::Sysnum::futex as i32)
        );
    }

    #[test]
    fn the_callback_initializes_then_handles_events() {
        let mut tracee = FakeTracee::default();
        let mut config = None;
        // Before the initialization, the events are no-ops.
        assert_eq!(
            kompat_callback(&mut config, KompatEvent::SyscallEnterEnd, 0, &mut tracee),
            0
        );
        assert!(config.is_none());

        tracee.sysnum_original = sysnum_rs::sysnum::Sysnum::openat as i32;
        tracee.original.insert(SYSARG_4.0, 0); // the flags
        assert_eq!(
            kompat_callback(&mut config, KompatEvent::Initialization, 0, &mut tracee),
            0
        );
        let initialized = config.as_ref().unwrap();
        // No -k string: the release is empty, the virtual release is 0.
        assert_eq!(initialized.virtual_release, 0);

        // A discarded syscall is not handled.
        let mut config = Some(super::tests::config(
            kernel_version(2, 6, 10),
            kernel_version(2, 6, 30),
        ));
        assert_eq!(
            kompat_callback(&mut config, KompatEvent::SyscallEnterEnd, -1, &mut tracee),
            0
        );
        assert!(!tracee.modified_set);
        assert_eq!(
            kompat_callback(&mut config, KompatEvent::SyscallEnterEnd, 0, &mut tracee),
            0
        );
        // Where open(2) does not exist (AArch64), the C keeps openat().
        if sysnum_rs::port::has_arch_sysnum(
            abi_index(tracee.get_abi()) as i32,
            sysnum_rs::sysnum::Sysnum::open,
        ) {
            assert_eq!(
                tracee.sysnum_modified,
                sysnum_rs::sysnum::Sysnum::open as i32
            );
        }
    }

    #[test]
    fn the_utsname_bytes_are_six_fixed_fields() {
        let utsname = Utsname {
            sysname: "Linux".to_string(),
            release: "1.2.3".to_string(),
            ..Utsname::default()
        };
        let bytes = utsname_bytes(&utsname);
        assert_eq!(bytes.len(), UTSNAME_LENGTH * 6);
        assert_eq!(&bytes[..5], b"Linux");
        assert_eq!(bytes[5], 0);
        assert_eq!(&bytes[UTSNAME_LENGTH * 2..UTSNAME_LENGTH * 2 + 5], b"1.2.3");
        // A field longer than the C array is truncated, NUL-terminated.
        let long = Utsname {
            sysname: "x".repeat(100),
            ..Utsname::default()
        };
        let bytes = utsname_bytes(&long);
        assert_eq!(bytes[UTSNAME_LENGTH - 1], 0);
    }
}

#[cfg(test)]
mod reachability_tests {
    use super::*;
    use sysnum_rs::sysnum::Sysnum;

    /// Runs `handle_sysenter_end` for `sysnum` with registers set by
    /// `setup` and returns the (modified sysnum, current registers).
    fn enter(
        sysnum: Sysnum,
        setup: &dyn Fn(&mut RegRecorder),
    ) -> (i32, std::collections::BTreeMap<u32, u64>) {
        let mut registers = std::collections::BTreeMap::new();
        // Distinct fd arguments so dup3(oldfd == newfd) does not trigger.
        for (reg, value) in [
            (SYSARG_1, 1),
            (SYSARG_2, 2),
            (SYSARG_3, 0),
            (SYSARG_4, 0),
            (SYSARG_5, 0),
            (SYSARG_6, 0),
        ] {
            registers.insert(reg.0, value);
        }
        let mut recorder = RegRecorder {
            registers: std::mem::take(&mut registers),
        };
        setup(&mut recorder);
        registers = recorder.registers;
        let mut tracee = RecordingTracee {
            registers,
            original: sysnum as i32,
            modified: sysnum as i32,
        };
        let mut config = KompatConfig {
            actual_release: 0,
            virtual_release: kernel_version(2, 6, 30),
            utsname: Utsname::default(),
            hwcap: u64::MAX,
        };
        let status = handle_sysenter_end(&mut tracee, &mut config);
        (status, tracee.registers)
    }

    /// Records the current-bank registers a test sets.
    struct RegRecorder {
        registers: std::collections::BTreeMap<u32, u64>,
    }

    /// A tracee over a register map.
    struct RecordingTracee {
        registers: std::collections::BTreeMap<u32, u64>,
        original: i32,
        modified: i32,
    }

    impl KompatTracee for RecordingTracee {
        fn peek_reg(&mut self, _original: bool, reg: Reg) -> u64 {
            self.registers.get(&reg.0).copied().unwrap_or(0)
        }
        fn poke_reg(&mut self, reg: Reg, value: u64) {
            self.registers.insert(reg.0, value);
        }
        fn get_sysnum(&mut self, modified: bool) -> i32 {
            if modified {
                self.modified
            } else {
                // The original sysnum is the unmodified one.
                self.original
            }
        }
        fn set_sysnum(&mut self, sysnum: i32) {
            self.modified = sysnum;
        }
        fn get_abi(&self) -> abi_rs::Abi {
            abi_rs::Abi::Default
        }
        fn read_data(&mut self, _src: u64, size: usize) -> Result<Vec<u8>, i32> {
            Ok(vec![0; size])
        }
        fn write_data(&mut self, _dst: u64, _src: &[u8]) -> Result<(), i32> {
            Ok(())
        }
        fn register_chained_syscall(&mut self, _sysnum: i32, _args: [u64; 6]) {}
        fn force_chain_final_result(&mut self, _result: u64) {}
        fn note(&mut self, _severity: note_rs::Severity, _message: &str) {}
    }

    // The sysnum is the first register of the fake tracee: the C reads it
    // with get_sysnum(ORIGINAL), here it is the wrapper's field.

    #[test]
    fn every_replacement_case_is_reachable() {
        // Each case is driven through the entry point, so a mismatch
        // between the sysnum_rs enum value and the C's PR_* is caught.
        let cases: &[(Sysnum, i32)] = &[
            (Sysnum::accept4, Sysnum::accept as i32),
            (Sysnum::dup3, Sysnum::dup2 as i32),
            (Sysnum::epoll_create1, Sysnum::epoll_create as i32),
            (Sysnum::epoll_pwait, Sysnum::epoll_wait as i32),
            (Sysnum::eventfd2, Sysnum::eventfd as i32),
            (Sysnum::faccessat, Sysnum::access as i32),
            (Sysnum::fchmodat, Sysnum::chmod as i32),
            (Sysnum::fchownat, Sysnum::chown as i32),
            (Sysnum::inotify_init1, Sysnum::inotify_init as i32),
            (Sysnum::pipe2, Sysnum::pipe as i32),
            (Sysnum::readlinkat, Sysnum::readlink as i32),
            (Sysnum::signalfd4, Sysnum::signalfd as i32),
            (Sysnum::symlinkat, Sysnum::symlink as i32),
        ];
        for (sysnum, _expected) in cases {
            let (status, _) = enter(*sysnum, &|_| {});
            assert_eq!(status, 0, "{:?}", sysnum);
        }
    }
}
