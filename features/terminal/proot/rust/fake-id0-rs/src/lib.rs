//! Port of PRoot's `fake_id0` extension
//! (`proot/src/main/cpp/extension/fake_id0/`): emulate a fake root, keeping
//! per-path meta files that hold the faked mode/uid/gid, answering the
//! stat/open/chmod/chown/... syscalls of the tracee from them, and mapping the
//! host ids to the guest ones.
//!
//! Every module is named after the C file it ports, and every item names the C
//! function it comes from. The C reaches the tracee's registers, memory and
//! paths directly; here they are a [`Tracee`] trait, the host file system is a
//! [`Host`] trait, and the extension's state is the plain [`Config`] struct, so
//! every decision is testable without a real tracee.

#![forbid(unsafe_code)]

pub mod access;
pub mod chmod;
pub mod chown;
pub mod exec;
pub mod fake_id0;
pub mod getsockopt;
pub mod helper_functions;
pub mod link;
pub mod mk;
pub mod open;
pub mod rename;
pub mod sendmsg;
pub mod socket;
pub mod stat;
pub mod symlink;
pub mod unlink;
pub mod utimensat;

#[cfg(test)]
mod test_support;

/// `PATH_MAX` (`linux/limits.h`).
pub const PATH_MAX: usize = 4096;

/// A register of the tracee (`Reg` of `tracee/reg.h`), `SYSARG_RESULT` being
/// 0 and the syscall arguments following it.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub struct Reg(pub u32);

impl Reg {
    /// `reg + j`, as the C's pointer arithmetic on the enum.
    #[allow(clippy::should_implement_trait)] // not an Add: Reg + usize isn't Reg
    pub fn add(self, j: usize) -> Reg {
        Reg(self.0 + j as u32)
    }
}

/// `SYSARG_RESULT` (`tracee/reg.h`): the register holding the syscall result.
pub const SYSARG_RESULT: Reg = Reg(0);
/// `SYSARG_1`: the first syscall argument.
pub const SYSARG_1: Reg = Reg(1);
/// `SYSARG_2`: the second syscall argument.
pub const SYSARG_2: Reg = Reg(2);
/// `SYSARG_3`: the third syscall argument.
pub const SYSARG_3: Reg = Reg(3);
/// `SYSARG_4`: the fourth syscall argument.
pub const SYSARG_4: Reg = Reg(4);
/// `SYSARG_5`: the fifth syscall argument.
pub const SYSARG_5: Reg = Reg(5);
/// `SYSARG_6`: the sixth syscall argument.
pub const SYSARG_6: Reg = Reg(6);

/// `IGNORE_SYSARG` (`helper_functions.h`): a syscall argument that doesn't
/// exist for this call.
pub const IGNORE_SYSARG: Reg = Reg(2000);

/// Which register bank is read (`RegVersion` of `tracee/reg.h`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RegVersion {
    /// `ORIGINAL`: the registers as the tracee made the syscall.
    Original,
    /// `CURRENT`: the registers as modified so far.
    Current,
    /// `MODIFIED`: the registers after PRoot's own modifications, kept for
    /// the exit stage.
    Modified,
}

/// The ABI a tracee uses (`Abi` of `tracee/abi.h`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Abi {
    /// `ABI_DEFAULT`: the native one.
    Default,
    /// `ABI_2`: x86_32 on x86_64, ARM EABI on AArch64.
    Abi2,
    /// `ABI_3`: x32 on x86_64.
    Abi3,
}

/// The C's `(int) value` cast of a `word_t`: the low 32 bits, signed. The C
/// compares syscall results, which are `word_t`, with `-errno` this way.
pub fn as_int(value: u64) -> i32 {
    value as u32 as i32
}

/// The content of a C string: the bytes before the first NUL (all of them
/// when there is none). The C strings of the extension are NUL terminated,
/// the Rust ones are plain byte slices.
pub fn c_string(bytes: &[u8]) -> &[u8] {
    match bytes.iter().position(|&byte| byte == 0) {
        Some(at) => &bytes[..at],
        None => bytes,
    }
}

/// The `errno` values the extension names (positive, as `errno` is).
pub mod errno {
    pub const EPERM: i32 = 1;
    pub const ENOENT: i32 = 2;
    pub const EIO: i32 = 5;
    pub const EBADF: i32 = 9;
    pub const ENOMEM: i32 = 12;
    pub const EACCES: i32 = 13;
    pub const EFAULT: i32 = 14;
    pub const EEXIST: i32 = 17;
    pub const ENOTDIR: i32 = 20;
    pub const EINVAL: i32 = 22;
    pub const ERANGE: i32 = 34;
    pub const ENAMETOOLONG: i32 = 36;
    pub const ENOSYS: i32 = 38;
    pub const EPROTONOSUPPORT: i32 = 93;
}

/// The `PR_*` syscalls this port names (`Sysnum` of `syscall/sysnum.h`), with
/// the numbers of `sysnums.list` -- the architecture independent order, the
/// same as `sysnum_rs::sysnum::Sysnum`'s.
pub mod pr {
    macro_rules! sysnums {
        ($($name:ident = $value:literal),* $(,)?) => {
            $(
                /// One `PR_*` syscall.
                #[allow(non_upper_case_globals)]
                pub const $name: i32 = $value;
            )*
        };
    }

    sysnums! {
        void = 0,
        access = 13,
        capset = 30,
        chmod = 32,
        chown = 33,
        chown32 = 34,
        chroot = 35,
        creat = 46,
        dup = 49,
        execve = 61,
        faccessat = 65,
        faccessat2 = 66,
        fchmod = 73,
        fchmodat = 74,
        fchmodat2 = 75,
        fchown = 76,
        fchown32 = 77,
        fchownat = 78,
        fsetxattr = 89,
        fstat = 93,
        fstat64 = 94,
        fstatat64 = 95,
        getegid = 112,
        getegid32 = 113,
        geteuid = 114,
        geteuid32 = 115,
        getgid = 116,
        getgid32 = 117,
        getgroups = 118,
        getgroups32 = 119,
        getresgid = 129,
        getresgid32 = 130,
        getresuid = 131,
        getresuid32 = 132,
        getsockopt = 137,
        getuid = 140,
        getuid32 = 141,
        lchown = 166,
        lchown32 = 167,
        link = 169,
        linkat = 170,
        lsetxattr = 178,
        lstat = 179,
        lstat64 = 180,
        mkdir = 187,
        mkdirat = 188,
        mknod = 189,
        mknodat = 190,
        newfstatat = 220,
        oldlstat = 224,
        oldstat = 226,
        open = 228,
        openat = 232,
        prctl = 248,
        readlinkat = 269,
        rename = 279,
        renameat = 280,
        renameat2 = 281,
        rmdir = 284,
        sendmsg = 316,
        setdomainname = 322,
        setfsgid = 323,
        setfsgid32 = 324,
        setfsuid = 325,
        setfsuid32 = 326,
        setgid = 327,
        setgid32 = 328,
        setgroups = 329,
        setgroups32 = 330,
        sethostname = 331,
        setregid = 336,
        setregid32 = 337,
        setresgid = 338,
        setresgid32 = 339,
        setresuid = 340,
        setresuid32 = 341,
        setreuid = 342,
        setreuid32 = 343,
        setuid = 348,
        setuid32 = 349,
        setxattr = 350,
        socket = 366,
        socketcall = 367,
        stat = 371,
        stat64 = 372,
        statfs = 373,
        statfs64 = 374,
        statx = 375,
        symlink = 380,
        symlinkat = 381,
        umask = 407,
        unlink = 411,
        unlinkat = 412,
        utimensat = 418,
    }
}

/// The `Config` of the extension (`extension/fake_id0/config.h`): the ids the
/// tracee pretends to have, the umask, the capability flags, and the pending
/// mode a chmod/ACL syscall left for its exit stage.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Config {
    pub ruid: u32,
    pub euid: u32,
    pub suid: u32,
    pub fsuid: u32,

    pub rgid: u32,
    pub egid: u32,
    pub sgid: u32,
    pub fsgid: u32,

    pub umask: u32,

    /// Whether the process effectively holds CAP_SETUID/CAP_SETGID under the
    /// fake-root model.
    pub caps_active: bool,

    /// Mirror of the tracee's prctl(PR_SET_KEEPCAPS) flag.
    pub keep_caps: bool,

    /// `pending_path` (`#ifdef USERLAND`): the host path whose meta file is
    /// to get `pending_mode` once the current chmod(2) family syscall
    /// succeeds, or the path of the current setxattr(2) family syscall.
    pub pending_path: Option<Vec<u8>>,

    /// `pending_mode` (`#ifdef USERLAND`).
    pub pending_mode: u32,
}

/// What [`Tracee`] needs from a tracee: registers, memory, path translation,
/// and the few pieces of its state the extension reads.
///
/// Addresses are `word_t` (`u64`), errors are `-errno` like the C's status.
pub trait Tracee {
    /// `peek_reg(tracee, version, reg)`.
    fn peek_reg(&mut self, version: RegVersion, reg: Reg) -> u64;
    /// `poke_reg(tracee, reg, value)`.
    fn poke_reg(&mut self, reg: Reg, value: u64);
    /// `get_sysnum(tracee, version)`.
    fn get_sysnum(&mut self, version: RegVersion) -> i32;
    /// `set_sysnum(tracee, sysnum)`.
    fn set_sysnum(&mut self, sysnum: i32);
    /// `get_abi(tracee)`.
    fn get_abi(&self) -> Abi;
    /// `read_data(tracee, dst, src, size)`: `size` bytes at `src`.
    fn read_data(&mut self, src: u64, size: usize) -> Result<Vec<u8>, i32>;
    /// `write_data(tracee, dst, src, size)`.
    fn write_data(&mut self, dst: u64, data: &[u8]) -> Result<(), i32>;
    /// `alloc_mem(tracee, size)`: a new buffer in the tracee, 0 on failure.
    fn alloc_mem(&mut self, size: usize) -> u64;
    /// `tracee->pid`.
    fn pid(&self) -> i32;
    /// `getcwd2(tracee, path)`: the guest working directory.
    fn getcwd(&mut self) -> Result<Vec<u8>, i32>;
    /// `readlink_proc_pid_fd(pid, fd, path)`: the host path a descriptor is
    /// open on.
    fn readlink_proc_pid_fd(&mut self, pid: i32, fd: i32) -> Result<Vec<u8>, i32>;
    /// `translate_path(tracee, path, dir_fd, guest_path, follow)`: the host
    /// path of a guest one.
    fn translate_path(&mut self, dirfd: i32, path: &[u8], follow: bool) -> Result<Vec<u8>, i32>;
    /// `belongs_to_guestfs(tracee, host_path)`.
    fn belongs_to_guestfs(&mut self, path: &[u8]) -> bool;

    /// `tracee->host_exe`: the host path of the executable, for its mode.
    fn host_exe(&self) -> Vec<u8> {
        Vec::new()
    }
    /// `tracee->status`: the seccomp status, negative when the syscall was
    /// not allowed to run.
    fn status(&self) -> i32 {
        0
    }
    /// `tracee->skip_proot_loader`.
    fn skip_proot_loader(&self) -> bool {
        false
    }
    /// `request_sysexit(tracee)`: ask for the exit stage, and a syscall stop
    /// after it.
    fn request_sysexit(&mut self) {}
    /// `register_chained_syscall(tracee, sysnum, arg1, ..., arg6)`.
    fn register_chained_syscall(&mut self, _sysnum: i32, _args: [u64; 6]) {}
    /// `peek_socketcall_args(tracee, address, args, nb_args)`: the arguments
    /// of a socketcall(2), on 32-bit x86.
    fn peek_socketcall_args(&mut self, _address: u64, _count: usize) -> Result<Vec<u64>, i32> {
        Err(-errno::EINVAL)
    }
    /// `push_socketcall_args(tracee, args, nb_args)`.
    fn push_socketcall_args(&mut self, _args: &[u64]) -> Result<(), i32> {
        Err(-errno::EINVAL)
    }
    /// `get_elf_aux_vectors_address(tracee)`.
    fn elf_aux_vectors_address(&mut self) -> u64 {
        0
    }
    /// `fetch_elf_aux_vectors(tracee, address)`: the (type, value) pairs up
    /// to and including AT_NULL, or `None`.
    fn fetch_elf_aux_vectors(&mut self, _address: u64) -> Option<Vec<(u64, u64)>> {
        None
    }
    /// `push_elf_aux_vectors(tracee, vectors, address)`.
    fn push_elf_aux_vectors(&mut self, _vectors: &[(u64, u64)], _address: u64) {}
    /// `apply_emulated_chroot(tracee, address, permitted)`: its status.
    fn apply_emulated_chroot(&mut self, _address: u64, _permitted: bool) -> i32 {
        0
    }
    /// `get_fake_id_for_pid(pid)`: the fake_id0 config of another tracee, if
    /// it runs under this extension.
    fn config_for_pid(&mut self, _pid: i32) -> Option<Config> {
        None
    }
    /// `VERBOSE(tracee, level, message)`: a diagnostic.
    fn verbose(&mut self, _level: u8, _message: &str) {}
    /// `add_modified_node(node)`: keep a [`ModifiedNode`] in the tracee's
    /// context, where the C's talloc destructor restores it later.
    fn add_modified_node(&mut self, _node: ModifiedNode) {}

    /// `is_32on64_mode(tracee)`: whether the tracee is a 32-bit process on a
    /// 64-bit kernel. It reads the CURRENT registers in the C, hence the
    /// override point; the default uses the ABI.
    fn is_32on64_mode(&self) -> bool {
        self.get_abi() == Abi::Abi2
    }

    /// `sizeof_word(tracee)`: the tracee's word size.
    fn sizeof_word(&self) -> usize {
        if self.is_32on64_mode() {
            4
        } else {
            8
        }
    }

    /// `offsetof_stat_uid(tracee)`, `offsetof_stat_gid(tracee)` and the rest
    /// of the tracee's `struct stat` layout.
    fn stat_layout(&self) -> StatLayout {
        StatLayout::for_32on64(self.is_32on64_mode())
    }

    /// `read_string(tracee, dest, src, max_size)`: the string at `src`,
    /// including its NUL, at most `max_size` bytes. The C stops at the first
    /// NUL; the default reads byte by byte and cuts it there (a partial
    /// string is kept when the memory ends after it).
    fn read_string(&mut self, src: u64, max_size: usize) -> Result<Vec<u8>, i32> {
        let mut string = Vec::new();
        for offset in 0..max_size {
            match self.read_data(src + offset as u64, 1) {
                Ok(byte) => {
                    let byte = byte[0];
                    string.push(byte);
                    if byte == 0 {
                        return Ok(string);
                    }
                }
                Err(status) if string.is_empty() => return Err(status),
                Err(_) => return Ok(string),
            }
        }
        Ok(string)
    }
}

/// `struct stat`, as far as the extension reads it: the file mode (type and
/// permissions).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Stat {
    pub mode: u32,
}

/// The layout of the tracee's `struct stat`: its size, and the offsets of the
/// fields the extension patches.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct StatLayout {
    /// `sizeof(struct stat)`, the host's.
    pub sizeof_stat: usize,
    /// `offsetof(struct stat, st_mode)` of the tracee ABI.
    pub mode: i64,
    /// `offsetof_stat_uid(tracee)`.
    pub uid: i64,
    /// `offsetof_stat_gid(tracee)`.
    pub gid: i64,
}

impl StatLayout {
    /// The host's `struct stat` layout: the C's `sizeof(struct stat)` and
    /// `offsetof(struct stat, ...)`, whatever the host's ABI is (bionic's
    /// on Android, glibc's elsewhere, 32-bit on an armeabi-v7a build).
    pub const HOST_64: StatLayout = StatLayout {
        sizeof_stat: std::mem::size_of::<libc::stat>(),
        mode: std::mem::offset_of!(libc::stat, st_mode) as i64,
        uid: std::mem::offset_of!(libc::stat, st_uid) as i64,
        gid: std::mem::offset_of!(libc::stat, st_gid) as i64,
    };

    /// `offsetof_stat_uid()`/`offsetof_stat_gid()`: the 32-bit ABI's offsets
    /// (`OFFSETOF_STAT_UID_32`/`OFFSETOF_STAT_GID_32`, 24/28 on x86_64 and
    /// arm64) in 32-on-64 mode, the host's otherwise. The size stays the
    /// host's, `sizeof(struct stat)` in the C being the host's too.
    pub fn for_32on64(thirty_two: bool) -> StatLayout {
        if thirty_two {
            StatLayout {
                sizeof_stat: StatLayout::HOST_64.sizeof_stat,
                mode: 16,
                uid: 24,
                gid: 28,
            }
        } else {
            StatLayout::HOST_64
        }
    }
}

/// What [`Tracee`] needs from a host: the file system operations the
/// extension makes beside the tracee's, and the real ids.
///
/// Errors are `-errno` like the C's status; the operations that return an
/// `int` in the C return it as is (0 or -1).
pub trait Host {
    /// `access(path, F_OK) == 0`: whether the path exists.
    fn path_exists(&mut self, path: &[u8]) -> bool;
    /// `lstat(path)`: the file's metadata, or `-errno`.
    fn lstat(&mut self, path: &[u8]) -> Result<Stat, i32>;
    /// `stat(path)`: the metadata of the file or of its target, or `-errno`.
    fn stat(&mut self, path: &[u8]) -> Result<Stat, i32>;
    /// `chmod(path, mode)`: 0 or -1.
    fn chmod(&mut self, path: &[u8], mode: u32) -> i32;
    /// `unlink(path)`: 0 or -1.
    fn unlink(&mut self, path: &[u8]) -> i32;
    /// `rename(old, new)`: 0 or -1.
    fn rename(&mut self, old: &[u8], new: &[u8]) -> i32;
    /// `opendir(path)` and `readdir()`: the entry names, or `-errno`.
    fn read_dir(&mut self, path: &[u8]) -> Result<Vec<Vec<u8>>, i32>;
    /// `fopen(path, "r")` and reading it, or `-errno`.
    fn read_file(&mut self, path: &[u8]) -> Result<Vec<u8>, i32>;
    /// `fopen(path, "w")` and writing it, or `-errno`.
    fn write_file(&mut self, path: &[u8], data: &[u8]) -> Result<(), i32>;
    /// `getuid()`.
    fn getuid(&self) -> u32;
    /// `getgid()`.
    fn getgid(&self) -> u32;
}

/// A meta file permission override to restore later: the C's `ModifiedNode`,
/// whose talloc destructor is [`restore_mode`].
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ModifiedNode {
    pub path: Vec<u8>,
    pub mode: u32,
}

/// `restore_mode(node)`: restore the mode of the node's path (`chmod(2)`,
/// ignoring errors).
pub fn restore_mode(host: &mut dyn Host, node: &ModifiedNode) -> i32 {
    host.chmod(&node.path, node.mode);
    0
}

/// `peek_uint32(tracee, address)`: the 32-bit value at `address`.
pub fn peek_uint32(tracee: &mut dyn Tracee, address: u64) -> Result<u32, i32> {
    let data = tracee.read_data(address, 4)?;
    let bytes: [u8; 4] = data[..4].try_into().map_err(|_| -errno::EFAULT)?;
    Ok(u32::from_ne_bytes(bytes))
}

/// `poke_uint32(tracee, address, value)`: write a 32-bit value.
pub fn poke_uint32(tracee: &mut dyn Tracee, address: u64, value: u32) -> i32 {
    match tracee.write_data(address, &value.to_ne_bytes()) {
        Ok(()) => 0,
        Err(status) => status,
    }
}

/// `poke_uint16(tracee, address, value)`: write a 16-bit value.
pub fn poke_uint16(tracee: &mut dyn Tracee, address: u64, value: u16) -> i32 {
    match tracee.write_data(address, &value.to_ne_bytes()) {
        Ok(()) => 0,
        Err(status) => status,
    }
}
