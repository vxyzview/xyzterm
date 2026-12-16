//! In-memory tracee and host for the unit tests: the C's `Tracee` and file
//! system calls, as maps.

use std::collections::BTreeMap;

use crate::{errno, Abi, Config, Host, ModifiedNode, Reg, RegVersion, Stat, StatLayout, Tracee};

/// A tracee whose register banks, memory and state are plain fields.
pub struct FakeTracee {
    pub original: BTreeMap<u32, u64>,
    pub current: BTreeMap<u32, u64>,
    pub modified: BTreeMap<u32, u64>,
    pub sysnum_original: i32,
    pub sysnum_current: i32,
    pub abi: Abi,
    /// Readable memory, by exact address.
    pub memory: BTreeMap<u64, Vec<u8>>,
    /// Every `write_data()`, in order.
    pub written: Vec<(u64, Vec<u8>)>,
    /// Where the next `alloc_mem()` is.
    pub next_alloc: u64,
    /// Whether `alloc_mem()` fails.
    pub alloc_fails: bool,
    pub pid: i32,
    pub cwd: Vec<u8>,
    /// Descriptors, for `readlink_proc_pid_fd()`.
    pub fd_paths: BTreeMap<i32, Vec<u8>>,
    /// Makes `translate_path()` fail.
    pub translate_error: Option<i32>,
    pub in_guestfs: bool,
    pub guestfs_prefix: Vec<u8>,
    pub host_exe: Vec<u8>,
    pub status: i32,
    pub skip_proot_loader: bool,
    pub socketcall_args: Vec<u64>,
    pub chained: Vec<(i32, [u64; 6])>,
    /// (address, vectors) for the ELF auxiliary vector.
    pub auxv: Option<(u64, Vec<(u64, u64)>)>,
    pub pushed_auxv: Vec<(u64, Vec<(u64, u64)>)>,
    pub modified_nodes: Vec<ModifiedNode>,
    pub configs: BTreeMap<i32, Config>,
    pub requested_sysexit: bool,
    pub chroot_applied: Vec<(u64, bool, i32)>,
    pub stat_layout: StatLayout,
    pub verbose: Vec<String>,
}

impl Default for FakeTracee {
    fn default() -> Self {
        FakeTracee {
            original: BTreeMap::new(),
            current: BTreeMap::new(),
            modified: BTreeMap::new(),
            sysnum_original: 0,
            sysnum_current: 0,
            abi: Abi::Default,
            memory: BTreeMap::new(),
            written: Vec::new(),
            next_alloc: 0x10000,
            alloc_fails: false,
            pid: 1234,
            cwd: b"/guest".to_vec(),
            fd_paths: BTreeMap::new(),
            translate_error: None,
            in_guestfs: true,
            guestfs_prefix: Vec::new(),
            host_exe: b"/guest/bin/prog".to_vec(),
            status: 0,
            skip_proot_loader: false,
            socketcall_args: Vec::new(),
            chained: Vec::new(),
            auxv: None,
            pushed_auxv: Vec::new(),
            modified_nodes: Vec::new(),
            configs: BTreeMap::new(),
            requested_sysexit: false,
            chroot_applied: Vec::new(),
            stat_layout: StatLayout::for_32on64(false),
            verbose: Vec::new(),
        }
    }
}

impl FakeTracee {
    pub fn new() -> Self {
        FakeTracee::default()
    }

    /// Store readable memory at `address`.
    pub fn with_memory(mut self, address: u64, data: Vec<u8>) -> Self {
        self.memory.insert(address, data);
        self
    }

    /// Set a register of the ORIGINAL bank.
    pub fn with_original(mut self, reg: Reg, value: u64) -> Self {
        self.original.insert(reg.0, value);
        self
    }

    /// Set a register of the CURRENT bank.
    pub fn with_current(mut self, reg: Reg, value: u64) -> Self {
        self.current.insert(reg.0, value);
        self
    }

    /// Set a register of the MODIFIED bank.
    pub fn with_modified(mut self, reg: Reg, value: u64) -> Self {
        self.modified.insert(reg.0, value);
        self
    }

    /// Set the syscall number (both banks).
    pub fn with_sysnum(mut self, sysnum: i32) -> Self {
        self.sysnum_original = sysnum;
        self.sysnum_current = sysnum;
        self
    }

    pub fn set_result(&mut self, result: i32) {
        self.current
            .insert(crate::SYSARG_RESULT.0, result as i64 as u64);
    }

    fn peek_bank(&self, version: RegVersion, reg: Reg) -> u64 {
        let bank = match version {
            RegVersion::Original => &self.original,
            RegVersion::Current => &self.current,
            RegVersion::Modified => &self.modified,
        };
        let fallback = match version {
            // MODIFIED is CURRENT after the modifications, CURRENT starts
            // as ORIGINAL.
            RegVersion::Modified => self
                .current
                .get(&reg.0)
                .or_else(|| self.original.get(&reg.0)),
            RegVersion::Current => self.original.get(&reg.0),
            RegVersion::Original => None,
        };
        bank.get(&reg.0).or(fallback).copied().unwrap_or(0)
    }
}

impl Tracee for FakeTracee {
    fn peek_reg(&mut self, version: RegVersion, reg: Reg) -> u64 {
        self.peek_bank(version, reg)
    }

    fn poke_reg(&mut self, reg: Reg, value: u64) {
        self.current.insert(reg.0, value);
    }

    fn get_sysnum(&mut self, version: RegVersion) -> i32 {
        match version {
            RegVersion::Original => self.sysnum_original,
            RegVersion::Current => self.sysnum_current,
            RegVersion::Modified => self.sysnum_current,
        }
    }

    fn set_sysnum(&mut self, sysnum: i32) {
        self.sysnum_current = sysnum;
    }

    fn get_abi(&self) -> Abi {
        self.abi
    }

    fn read_data(&mut self, src: u64, size: usize) -> Result<Vec<u8>, i32> {
        // The nearest region starting at or before src must cover it.
        if let Some((start, data)) = self.memory.range(..=src).next_back() {
            if src + size as u64 <= start + data.len() as u64 {
                let offset = (src - start) as usize;
                return Ok(data[offset..offset + size].to_vec());
            }
        }
        Err(-errno::EFAULT)
    }

    fn write_data(&mut self, dst: u64, data: &[u8]) -> Result<(), i32> {
        self.written.push((dst, data.to_vec()));
        self.memory.insert(dst, data.to_vec());
        Ok(())
    }

    fn alloc_mem(&mut self, size: usize) -> u64 {
        if self.alloc_fails {
            return 0;
        }
        let address = self.next_alloc;
        self.next_alloc += ((size as u64) + 7) & !7;
        address
    }

    fn pid(&self) -> i32 {
        self.pid
    }

    fn getcwd(&mut self) -> Result<Vec<u8>, i32> {
        Ok(self.cwd.clone())
    }

    fn readlink_proc_pid_fd(&mut self, _pid: i32, fd: i32) -> Result<Vec<u8>, i32> {
        self.fd_paths.get(&fd).cloned().ok_or(-errno::EBADF)
    }

    fn translate_path(&mut self, _dirfd: i32, path: &[u8], _follow: bool) -> Result<Vec<u8>, i32> {
        match self.translate_error {
            Some(status) => Err(status),
            None => Ok(path.to_vec()),
        }
    }

    fn belongs_to_guestfs(&mut self, path: &[u8]) -> bool {
        self.in_guestfs && path.starts_with(&self.guestfs_prefix)
    }

    fn host_exe(&self) -> Vec<u8> {
        self.host_exe.clone()
    }

    fn status(&self) -> i32 {
        self.status
    }

    fn skip_proot_loader(&self) -> bool {
        self.skip_proot_loader
    }

    fn request_sysexit(&mut self) {
        self.requested_sysexit = true;
    }

    fn register_chained_syscall(&mut self, sysnum: i32, args: [u64; 6]) {
        self.chained.push((sysnum, args));
    }

    fn peek_socketcall_args(&mut self, _address: u64, count: usize) -> Result<Vec<u64>, i32> {
        if self.socketcall_args.len() < count {
            return Err(-errno::EFAULT);
        }
        Ok(self.socketcall_args[..count].to_vec())
    }

    fn push_socketcall_args(&mut self, args: &[u64]) -> Result<(), i32> {
        self.socketcall_args = args.to_vec();
        Ok(())
    }

    fn elf_aux_vectors_address(&mut self) -> u64 {
        self.auxv.as_ref().map(|(address, _)| *address).unwrap_or(0)
    }

    fn fetch_elf_aux_vectors(&mut self, _address: u64) -> Option<Vec<(u64, u64)>> {
        self.auxv.as_ref().map(|(_, vectors)| vectors.clone())
    }

    fn push_elf_aux_vectors(&mut self, vectors: &[(u64, u64)], address: u64) {
        self.pushed_auxv.push((address, vectors.to_vec()));
    }

    fn apply_emulated_chroot(&mut self, address: u64, permitted: bool) -> i32 {
        let status = if permitted { 0 } else { -errno::EPERM };
        self.chroot_applied.push((address, permitted, status));
        status
    }

    fn config_for_pid(&mut self, pid: i32) -> Option<Config> {
        self.configs.get(&pid).cloned()
    }

    fn verbose(&mut self, _level: u8, message: &str) {
        self.verbose.push(message.to_string());
    }

    fn add_modified_node(&mut self, node: ModifiedNode) {
        self.modified_nodes.push(node);
    }

    fn stat_layout(&self) -> StatLayout {
        self.stat_layout
    }
}

/// A host whose file system is maps of paths.
#[derive(Default)]
pub struct FakeHost {
    /// Every existing path and its mode.
    pub modes: BTreeMap<Vec<u8>, u32>,
    pub files: BTreeMap<Vec<u8>, Vec<u8>>,
    pub dirs: BTreeMap<Vec<u8>, Vec<Vec<u8>>>,
    /// Modes `stat()` reports instead of `lstat()`'s (symlink targets).
    pub stat_modes: BTreeMap<Vec<u8>, u32>,
    /// `lstat()` errors instead of ENOENT.
    pub lstat_errors: BTreeMap<Vec<u8>, i32>,
    pub uid: u32,
    pub gid: u32,
    pub unlinked: Vec<Vec<u8>>,
    pub renamed: Vec<(Vec<u8>, Vec<u8>)>,
    pub chmods: Vec<(Vec<u8>, u32)>,
    pub fail_chmod: bool,
}

impl FakeHost {
    pub fn new() -> Self {
        FakeHost {
            uid: 1000,
            gid: 1000,
            ..FakeHost::default()
        }
    }

    pub fn with_file(mut self, path: &[u8], content: &[u8]) -> Self {
        self.modes.insert(path.to_vec(), 0o100644);
        self.files.insert(path.to_vec(), content.to_vec());
        self
    }

    pub fn with_dir(mut self, path: &[u8], entries: &[&[u8]]) -> Self {
        self.modes.insert(path.to_vec(), 0o40755);
        self.dirs.insert(
            path.to_vec(),
            entries.iter().map(|entry| entry.to_vec()).collect(),
        );
        self
    }

    pub fn with_mode(mut self, path: &[u8], mode: u32) -> Self {
        self.modes.insert(path.to_vec(), mode);
        self
    }

    fn mode_of(&self, path: &[u8]) -> Option<u32> {
        if let Some(mode) = self.modes.get(path) {
            return Some(*mode);
        }
        if self.files.contains_key(path) {
            return Some(0o100644);
        }
        if self.dirs.contains_key(path) {
            return Some(0o40755);
        }
        None
    }
}

impl Host for FakeHost {
    fn path_exists(&mut self, path: &[u8]) -> bool {
        self.mode_of(path).is_some()
    }

    fn lstat(&mut self, path: &[u8]) -> Result<Stat, i32> {
        if let Some(status) = self.lstat_errors.get(path) {
            return Err(*status);
        }
        self.mode_of(path)
            .map(|mode| Stat { mode })
            .ok_or(-errno::ENOENT)
    }

    fn stat(&mut self, path: &[u8]) -> Result<Stat, i32> {
        if let Some(mode) = self.stat_modes.get(path) {
            return Ok(Stat { mode: *mode });
        }
        self.lstat(path)
    }

    fn chmod(&mut self, path: &[u8], mode: u32) -> i32 {
        if self.fail_chmod {
            return -1;
        }
        self.chmods.push((path.to_vec(), mode));
        if self.mode_of(path).is_some() {
            self.modes.insert(path.to_vec(), mode);
        }
        0
    }

    fn unlink(&mut self, path: &[u8]) -> i32 {
        self.unlinked.push(path.to_vec());
        let existed = self.modes.remove(path).is_some()
            | self.files.remove(path).is_some()
            | self.dirs.remove(path).is_some();
        if existed {
            0
        } else {
            -1
        }
    }

    fn rename(&mut self, old: &[u8], new: &[u8]) -> i32 {
        self.renamed.push((old.to_vec(), new.to_vec()));
        let mut moved = false;
        if let Some(mode) = self.modes.remove(old) {
            self.modes.insert(new.to_vec(), mode);
            moved = true;
        }
        if let Some(file) = self.files.remove(old) {
            self.files.insert(new.to_vec(), file);
            moved = true;
        }
        if moved {
            0
        } else {
            -1
        }
    }

    fn read_dir(&mut self, path: &[u8]) -> Result<Vec<Vec<u8>>, i32> {
        self.dirs.get(path).cloned().ok_or(-errno::ENOENT)
    }

    fn read_file(&mut self, path: &[u8]) -> Result<Vec<u8>, i32> {
        self.files.get(path).cloned().ok_or(-errno::ENOENT)
    }

    fn write_file(&mut self, path: &[u8], data: &[u8]) -> Result<(), i32> {
        self.modes.insert(path.to_vec(), 0o100644);
        self.files.insert(path.to_vec(), data.to_vec());
        Ok(())
    }

    fn getuid(&self) -> u32 {
        self.uid
    }

    fn getgid(&self) -> u32 {
        self.gid
    }
}
