//! The app's host for the ported enter stage (`syscall/enter.c`): the tracee's
//! registers and memory over the guest file-system name-space, the extension
//! registry and the event tracee state.
//!
//! [`EnterStage`] is the C's `Tracee` for one translation, split by what Rust
//! can borrow together: the registers ([`SyscallRegs`]), the event state
//! ([`TraceeState`]), the name-space ([`GuestFs`]) and the extensions.

use crate::exec_state::ExecState;
use crate::guest_fs::GuestFs;
use crate::heap_bridge;
use execve_enter_rs::ExecuteeEnterTracee;
use extension_rs::{ExtensionEvent, ExtensionRegistry};
use mem_rs::{RemoteMemory, ShortRead};
use reg_rs::Arch;
use std::os::unix::ffi::OsStrExt;
use syscall_enter_rs::{EnterEvent, EnterHost, translate_syscall_enter};
use syscall_rs::{Reg, SyscallRegs, TraceeState};

/// `PATH_MAX`.
const PATH_MAX: usize = 4096;
/// `O_ACCMODE`, `O_RDONLY`.
const O_ACCMODE: u64 = 3;
const O_RDONLY: u64 = 0;

/// The tracee's memory, by pid: whole buffers through `process_vm_readv(2)` /
/// `process_vm_writev(2)`, words through `ptrace(2)`.
struct LiveMemory {
    pid: i32,
}

impl RemoteMemory for LiveMemory {
    fn read_vm(&self, dest: &mut [u8], address: u64) -> Result<(), ShortRead> {
        live_rs::read_vm(live_rs::LiveTracee { pid: self.pid }, address, dest)
            .map_err(|_| ShortRead)
    }

    fn write_vm(&self, source: &[u8], address: u64) -> Result<(), ShortRead> {
        live_rs::write_vm(live_rs::LiveTracee { pid: self.pid }, address, source)
            .map_err(|_| ShortRead)
    }

    fn write_vectored(&self, sources: &[&[u8]], address: u64) -> Result<(), ShortRead> {
        let mut offset = 0;
        for source in sources {
            self.write_vm(source, address + offset)?;
            offset += source.len() as u64;
        }
        Ok(())
    }

    fn peek_word(&self, address: u64) -> Result<u64, i32> {
        live_rs::peek_word(self.pid, address)
    }

    fn poke_word(&self, address: u64, value: u64) -> Result<(), i32> {
        live_rs::poke_word(self.pid, address, value)
    }

    fn sizeof_word(&self) -> usize {
        // The 64-bit ABIs of the product; a 32-bit tracee on a 64-bit kernel
        // (is_32on64) is not modelled yet.
        8
    }

    fn is_32on64(&self) -> bool {
        false
    }

    fn page_size(&self) -> usize {
        // SAFETY: sysconf(_SC_PAGE_SIZE) reads a constant.
        let size = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
        if size > 0 { size as usize } else { 4096 }
    }
}

impl aoxp_rs::RemoteMemory for LiveMemory {
    fn read_data(&self, dest: &mut [u8], address: u64) -> Result<(), i32> {
        mem_rs::read_data(self, address, dest)
    }

    fn read_string(&self, dest: &mut [u8], address: u64) -> Result<usize, i32> {
        mem_rs::read_string(self, address, dest)
    }

    fn peek_word(&self, address: u64) -> Result<u64, i32> {
        mem_rs::peek_word(self, address)
    }

    fn sizeof_word(&self) -> usize {
        8
    }

    fn is_32on64_mode(&self) -> bool {
        false
    }
}

/// The enter stage of one translation.
pub struct EnterStage<'a> {
    /// The guest name-space (`tracee->fs`).
    pub fs: &'a mut GuestFs,
    /// The execve state (`tracee->load_info`, `new_exe`, ...).
    pub exec: &'a mut ExecState,
    /// The emulated heap (`tracee->heap`).
    pub heap: &'a mut heap_rs::HeapState,
    /// `tracee->extensions`.
    pub extensions: &'a mut ExtensionRegistry,
    /// The event state of the tracee.
    pub tracee: &'a mut dyn TraceeState,
    /// The registers.
    pub regs: &'a mut dyn SyscallRegs,
    /// `tracee->pid`.
    pub pid: i32,
    /// The architecture of the tracee, for the stack red zone.
    pub arch: Arch,
}

impl EnterStage<'_> {
    fn memory(&self) -> LiveMemory {
        LiveMemory { pid: self.pid }
    }

    /// `translate_brk_enter()`: the heap emulation, over the tracee's banks.
    fn brk_enter(&mut self) {
        self.heap.tracee.abi = 0;
        self.heap.tracee.verbose = 0;
        // The BSS is the last mapping of the program being executed.
        self.heap.tracee.mappings = match &self.exec.load_info {
            Some(execve_enter_rs::EnterLoadInfo::Loaded(load_info)) => load_info
                .mappings
                .iter()
                .map(|mapping| heap_rs::Mapping {
                    addr: mapping.addr,
                    length: mapping.length,
                })
                .collect(),
            _ => Vec::new(),
        };
        self.heap.tracee.modified_sysnum = heap_rs::Sysnum::Brk;
        let previous = heap_bridge::pull(self.regs, self.heap, self.exec.heap_disabled);
        heap_rs::translate_brk_enter(self.heap);
        self.exec.heap_disabled = heap_bridge::push(self.regs, self.heap, previous);
    }

    /// `alloc_mem(tracee, size)`: a block below the stack pointer, which is
    /// lowered (0 on error, as the C).
    fn alloc(&mut self, size: usize) -> u64 {
        let stack_pointer = self.regs.peek(false, Reg::StackPointer);
        let original_stack_pointer = self.regs.peek(true, Reg::StackPointer);
        // The x86_64 ABI's red zone; the other targets have none.
        let red_zone = if stack_pointer == original_stack_pointer && self.arch == Arch::X86_64 {
            128
        } else {
            0
        };
        match mem_rs::alloc_mem(
            stack_pointer,
            original_stack_pointer,
            size as i64,
            red_zone,
            self.tracee.is_enter_stage(),
        ) {
            Ok(address) => {
                self.regs.poke(Reg::StackPointer, address);
                address
            }
            Err(_) => 0,
        }
    }
}

impl SyscallRegs for EnterStage<'_> {
    fn peek(&self, original: bool, reg: Reg) -> u64 {
        self.regs.peek(original, reg)
    }
    fn poke(&mut self, reg: Reg, value: u64) {
        self.regs.poke(reg, value)
    }
    fn peek_modified(&self, reg: Reg) -> u64 {
        self.regs.peek_modified(reg)
    }
    fn save_current(&mut self, original: bool) {
        self.regs.save_current(original)
    }
    fn set_sysnum(&mut self, sysnum: i32) {
        self.regs.set_sysnum(sysnum)
    }
    fn original_sysnum(&self) -> i32 {
        self.regs.original_sysnum()
    }
    fn current_sysnum(&self) -> i32 {
        self.regs.current_sysnum()
    }
    fn push_specific(&mut self, override_sysnum: bool) -> Result<(), i32> {
        self.regs.push_specific(override_sysnum)
    }
    fn set_restore_flags(&mut self, original: bool, after_seccomp: bool) {
        self.regs.set_restore_flags(original, after_seccomp)
    }
}

impl EnterHost for EnterStage<'_> {
    fn syscall_number(&self) -> i32 {
        self.regs.original_sysnum()
    }

    fn pid(&self) -> i32 {
        self.pid
    }

    fn forget_closed_fd_paths(&mut self, pid: i32) {
        self.fs.forget_closed_fd_paths(pid);
    }

    fn forget_closed_fd_paths_for_fd(&mut self, fd: i32) {
        self.fs.fd_paths.borrow_mut().forget(self.pid, fd);
        // No netlink socket is ever substituted in this runtime, so there
        // is no fake netlink descriptor to forget.
    }

    fn notify_extensions(&mut self, event: EnterEvent, status: i32) -> i32 {
        let (event, data1) = match event {
            EnterEvent::Start => (ExtensionEvent::SyscallEnterStart, 0),
            EnterEvent::End => (ExtensionEvent::SyscallEnterEnd, status as i64),
        };
        match self.extensions.get(self.pid, false) {
            Some(extensions) => extensions.notify(event, data1, 0),
            None => 0,
        }
    }

    fn get_sysarg_path(&mut self, reg: Reg) -> Result<Vec<u8>, i32> {
        let address = self.regs.peek(false, reg);
        // The parameter may be NULL, which some syscalls allow.
        if address == 0 {
            return Ok(Vec::new());
        }
        let memory = self.memory();
        let mut buffer = vec![0u8; PATH_MAX];
        let length = mem_rs::read_path(&memory, address, &mut buffer)?;
        // read_path counts the terminator; a path argument does not hold it.
        buffer.truncate(length.saturating_sub(1));
        Ok(buffer)
    }

    fn set_sysarg_path(&mut self, path: &[u8], reg: Reg) -> Result<(), i32> {
        let mut data = path.to_vec();
        data.push(0);
        let address = self.alloc(data.len());
        if address == 0 {
            return Err(-14); // -EFAULT
        }
        let memory = self.memory();
        mem_rs::write_data(&memory, address, &data)?;
        self.regs.poke(reg, address);
        Ok(())
    }

    fn translate_path(
        &mut self,
        dir_fd: i32,
        path: &[u8],
        deref_final: bool,
    ) -> Result<Vec<u8>, i32> {
        self.fs.translate_path(self.pid, dir_fd, path, deref_final)
    }

    fn keep_bound_file(&mut self, _host_path: &[u8], _guest_path: &[u8]) -> i32 {
        // The binding move of an unlinked file is not ported yet: nothing is
        // kept alive, and the syscall goes on as the C's "not kept" (0).
        0
    }

    fn translate_path_guest(
        &mut self,
        dir_fd: i32,
        path: &[u8],
        deref_final: bool,
    ) -> Result<(Vec<u8>, Vec<u8>), i32> {
        let translated = self
            .fs
            .translate_path_guest(self.pid, dir_fd, path, deref_final)?;
        Ok((
            translated.host_path.into_bytes(),
            translated.guest_path.into_bytes(),
        ))
    }

    fn bind_mount_emulated(&self) -> bool {
        // Mount emulation is not ported yet: no bind mount was emulated.
        false
    }

    fn handle_specific(&mut self, sysnum: i32) -> Option<i32> {
        if sysnum == sysnum_rs::sysnum::Sysnum::brk as i32 {
            self.brk_enter();
            return Some(0);
        }
        // The per-syscall specific cases (mount, ptrace, wait, the socket
        // family, ...) are not wired yet.
        None
    }

    fn request_sysexit(&mut self) {
        self.tracee.set_sysexit_pending(true);
        self.tracee.set_restart_how(syscall_rs::PTRACE_SYSCALL);
    }

    fn force_fork_sysexit(&mut self) {
        // The child lifecycle registers the child at the fork event, so the
        // forced exit stop cannot deadlock on an unattached child anymore.
        self.request_sysexit();
    }

    fn read_string(&mut self, address: u64, size: usize) -> Result<Vec<u8>, i32> {
        let memory = self.memory();
        let mut buffer = vec![0u8; size];
        let length = mem_rs::read_string(&memory, address, &mut buffer)?;
        // The C buffer is NUL-terminated; its caller compares as a C string.
        buffer.truncate(length.saturating_sub(1));
        Ok(buffer)
    }

    fn read_data(&mut self, address: u64, size: usize) -> Result<Vec<u8>, i32> {
        let memory = self.memory();
        let mut data = vec![0u8; size];
        mem_rs::read_data(&memory, address, &mut data)?;
        Ok(data)
    }

    fn poke_word(&mut self, address: u64, value: u64) -> Result<(), i32> {
        let memory = self.memory();
        mem_rs::poke_word(&memory, address, value)
    }

    fn peek_word(&mut self, address: u64) -> Result<u64, i32> {
        let memory = self.memory();
        mem_rs::peek_word(&memory, address)
    }

    fn translate_open_path(
        &mut self,
        dirfd: i32,
        path: &[u8],
        reg: Reg,
        flags: u64,
        _remember: bool,
    ) -> i32 {
        // The C keeps the guest path on the tracee to remember the descriptor
        // at the exit stage; that bookkeeping is not ported yet, so the path
        // is only translated and written back here.
        let deref_final = path_string_rs::open_derefs_final(flags);
        let new_path = match self.fs.translate_path(self.pid, dirfd, path, deref_final) {
            Ok(path) => path,
            Err(status) => return status,
        };
        match EnterHost::set_sysarg_path(self, &new_path, reg) {
            Ok(()) => 0,
            Err(status) => status,
        }
    }

    fn is_open_path(&self, flags: u64) -> bool {
        path_string_rs::is_open_path(flags)
    }

    fn take_opening_with_openat2(&mut self, _flags: u64) -> bool {
        // The openat2 rewrite's flag is not on the tracee state yet; an
        // O_PATH descriptor is still remembered through is_open_path().
        false
    }

    fn maybe_redirect_userns_file(&mut self, reg: Reg, flags: u64) {
        if (flags & O_ACCMODE) == O_RDONLY {
            return;
        }
        let Ok(host_path) = self.get_sysarg_path(reg) else {
            return;
        };
        if !path_string_rs::is_proc_userns_file(&host_path) {
            return;
        }
        let _ = EnterHost::set_sysarg_path(self, b"/dev/null", reg);
    }

    fn note_clone_namespaces(&mut self, _newns: bool, _newnet: bool) {
        // The registry's clone_stripped_newns/newnet fields are not reachable
        // from the enter stage yet.
    }

    fn forget_auxv_fd(&mut self, _fd: i32) {
        // The auxv descriptor is not tracked yet.
    }

    fn execve_enter(&mut self) -> i32 {
        // A loader that is named but missing is a deployment problem: say so
        // once instead of silently running without it.
        static LOADER_WARNED: std::sync::Once = std::sync::Once::new();
        if !loader_available()
            && let Some(path) = std::env::var_os("PROOT_LOADER")
        {
            LOADER_WARNED.call_once(|| {
                eprintln!(
                    "proot warning: cannot use the loader {}: no such file, running without it",
                    path.to_string_lossy()
                )
            });
        }
        let status = match execve_enter_rs::translate_execve_enter(self) {
            Ok(()) => 0,
            Err(errno) => errno,
        };
        // The skip decision outlives the translation: the exit stage reads it
        // to keep the new program's registers.
        self.exec.skip_proot_loader = self.skip_proot_loader();
        status
    }

    fn note_error(&mut self, message: &str) {
        eprintln!("proot error: {message}");
    }

    fn detranslate_path(&mut self, path: &[u8]) -> Result<Vec<u8>, i32> {
        let mut path = path.to_vec();
        self.fs.detranslate_path(self.pid, &mut path, None)?;
        Ok(path)
    }

    fn lstat_mode(&mut self, path: &[u8]) -> Result<u32, i32> {
        use std::os::unix::ffi::OsStrExt;
        use std::os::unix::fs::MetadataExt;
        std::fs::symlink_metadata(std::ffi::OsStr::from_bytes(path))
            .map(|metadata| metadata.mode())
            .map_err(|error| -error.raw_os_error().unwrap_or(5))
    }

    fn set_cwd(&mut self, path: &[u8]) {
        self.fs.cwd = path.to_vec();
    }

    fn set_sysarg_data(&mut self, data: &[u8], reg: Reg) -> i32 {
        let address = self.alloc(data.len());
        if address == 0 {
            return -14; // -EFAULT
        }
        let memory = self.memory();
        match mem_rs::write_data(&memory, address, data) {
            Ok(()) => {
                self.regs.poke(reg, address);
                0
            }
            Err(status) => status,
        }
    }

    fn seccomp_ptrace_event_is_supported(&self) -> bool {
        live_rs::kernel_supports_ptrace_event_seccomp()
    }
}

/// The host file system as `translate_and_check_exec()` and the load-info
/// hooks see it, over the guest name-space.
struct GuestFileSystem<'a> {
    fs: &'a mut GuestFs,
    pid: i32,
}

impl GuestFileSystem<'_> {
    fn translate(&mut self, user_path: &[u8]) -> Result<Vec<u8>, i32> {
        self.fs
            .translate_path(self.pid, -100 /* AT_FDCWD */, user_path, true)
    }
}

impl execve_enter_rs::ExecFileSystem for GuestFileSystem<'_> {
    fn exists(&self, host_path: &str) -> bool {
        access(host_path, libc::F_OK)
    }

    fn is_executable(&self, host_path: &str) -> bool {
        access(host_path, libc::X_OK)
    }

    fn lstat(&self, host_path: &str) -> bool {
        std::fs::symlink_metadata(host_path).is_ok()
    }

    fn translate_path(&mut self, user_path: &str) -> Result<String, i32> {
        self.translate(user_path.as_bytes())
            .map(|host| String::from_utf8_lossy(&host).into_owned())
    }
}

/// `access(path, mode)`, false on a path with a NUL in it.
fn access(path: &str, mode: i32) -> bool {
    let Ok(path) = std::ffi::CString::new(path) else {
        return false;
    };
    // SAFETY: path is a valid NUL-terminated string.
    unsafe { libc::access(path.as_ptr(), mode) == 0 }
}

/// The loader the C extracts from its own binary: here `PROOT_LOADER`, when
/// it names a file.  Without one, exec runs the translated program directly.
fn loader_available() -> bool {
    std::env::var_os("PROOT_LOADER").is_some_and(|path| std::path::Path::new(&path).is_file())
}

/// The host files `extract_shebang()` opens, by handle (an index).
#[derive(Default)]
struct HostFiles {
    files: Vec<Option<std::fs::File>>,
}

impl shebang_rs::ShebangFile for HostFiles {
    fn open(&mut self, host_path: &[u8]) -> Result<u64, i32> {
        let file = std::fs::File::open(std::ffi::OsStr::from_bytes(host_path))
            .map_err(|error| -error.raw_os_error().unwrap_or(1))?;
        self.files.push(Some(file));
        Ok((self.files.len() - 1) as u64)
    }

    fn read(&mut self, fd: u64, buf: &mut [u8]) -> Result<usize, i32> {
        use std::io::Read;
        let file = self
            .files
            .get_mut(fd as usize)
            .and_then(Option::as_mut)
            .ok_or(-9 /* -EBADF */)?;
        file.read(buf)
            .map_err(|error| -error.raw_os_error().unwrap_or(5))
    }

    fn close(&mut self, fd: u64) {
        if let Some(slot) = self.files.get_mut(fd as usize) {
            *slot = None;
        }
    }
}

/// [`shebang_rs::ExecContext`] over the guest name-space.
struct ShebangContext<'a> {
    fs: &'a mut GuestFs,
    pid: i32,
    files: &'a mut HostFiles,
}

impl shebang_rs::ExecContext for ShebangContext<'_> {
    fn translate_and_check_exec(
        &mut self,
        host_path: &mut [u8],
        user_path: &[u8],
    ) -> Result<(), i32> {
        let mut fs = GuestFileSystem {
            fs: self.fs,
            pid: self.pid,
        };
        let host = execve_enter_rs::translate_and_check_exec(
            &mut fs,
            &String::from_utf8_lossy(user_path),
        )?;
        let host = host.as_bytes();
        if host.len() >= host_path.len() {
            return Err(-36); // -ENAMETOOLONG
        }
        host_path[..host.len()].copy_from_slice(host);
        // The C buffer is a C string: what follows the path is the NUL the
        // callers stop at.
        host_path[host.len()] = 0;
        Ok(())
    }

    fn file(&mut self) -> &mut dyn shebang_rs::ShebangFile {
        self.files
    }
}

/// [`execve_enter_rs::InterpHooks`] over the guest name-space, for one load
/// info.
struct LoadInfoHooks<'a> {
    fs: &'a mut GuestFs,
    pid: i32,
    host_path: Vec<u8>,
    has_qemu: bool,
}

impl execve_enter_rs::InterpHooks for LoadInfoHooks<'_> {
    fn pread_interp(&mut self, offset: u64, size: u64) -> Result<Vec<u8>, i32> {
        use std::os::unix::fs::FileExt;
        let file = std::fs::File::open(std::ffi::OsStr::from_bytes(&self.host_path))
            .map_err(|error| -error.raw_os_error().unwrap_or(1))?;
        let mut buffer = vec![0u8; size as usize];
        file.read_exact_at(&mut buffer, offset)
            .map_err(|error| -error.raw_os_error().unwrap_or(5))?;
        Ok(buffer)
    }

    fn has_qemu(&self) -> bool {
        self.has_qemu
    }

    fn translate_path(&mut self, user_path: &str) -> Result<String, i32> {
        GuestFileSystem {
            fs: self.fs,
            pid: self.pid,
        }
        .translate(user_path.as_bytes())
        .map(|host| String::from_utf8_lossy(&host).into_owned())
    }
}

impl execve_enter_rs::ExecuteeEnterTracee for EnterStage<'_> {
    fn is_notification_ptraced_load_done(&self) -> bool {
        // IS_NOTIFICATION_PTRACED_LOAD_DONE(): the proot event is pending
        // and is PTRACE_EVENT_EXEC.  Only a tracee ptraced by someone else
        // has one, and the registry's ptracee state is not reachable from a
        // translation yet.
        false
    }

    fn set_ignore_loader_syscalls(&mut self, value: bool) {
        self.exec.ignore_loader_syscalls = value;
    }

    fn set_sysnum_void(&mut self) {
        self.regs.set_sysnum(syscall_rs::PR_VOID);
    }

    fn get_sysarg_path_argument(&mut self) -> Result<Vec<u8>, i32> {
        // get_sysarg_path() of a NULL address is -EFAULT (unlike the paths
        // some other syscalls allow to be NULL).
        if self.regs.peek(false, Reg::Arg1) == 0 {
            return Err(-14); // -EFAULT
        }
        self.get_sysarg_path(Reg::Arg1)
    }

    fn expand_shebang(
        &mut self,
        host_path: &mut [u8],
        user_path: &mut Vec<u8>,
    ) -> Result<i32, i32> {
        let memory = self.memory();
        let argv_address = self.regs.peek(false, Reg::Arg2);
        // The C fetches argv[] only on demand; a failed fetch is kept for
        // the case a shebang is found (then the C returns its error).
        let (mut argv, argv_error) =
            match aoxp_rs::fetch_array_of_xpointers(&memory, argv_address, 0) {
                Ok(argv) => (Some(argv), 0),
                Err(errno) => (None, errno),
            };

        let mut files = HostFiles::default();
        let status = {
            let mut context = ShebangContext {
                fs: self.fs,
                pid: self.pid,
                files: &mut files,
            };
            match shebang_rs::expand_shebang(&mut context, host_path, user_path, &mut argv) {
                // -ENOSYS stands for "fetch argv[] first": the C would have
                // fetched it and returned that error.
                Err(-38) => Err(argv_error),
                other => other,
            }
        }?;

        // Push argv[] only if a shebang changed it, as the C does at the
        // end: push_array_of_xpointers() allocates and pokes the register
        // only when some pointee changed.
        if let Some(mut argv) = argv
            && argv
                .xpointers
                .iter()
                .any(|xpointer| xpointer.local.is_some())
        {
            let size = aoxp_rs::sizeof_array_of_xpointers(&mut argv, &memory)?;
            let address = self.alloc(size);
            if address == 0 {
                return Err(-14); // -EFAULT
            }
            self.regs.poke(Reg::Arg2, address);
            let pid = self.pid;
            aoxp_rs::push_array_of_xpointers(
                &mut argv,
                &memory,
                &mut |_memory, address, data| {
                    mem_rs::write_data(&LiveMemory { pid }, address, data)
                },
                address,
            )?;
        }
        Ok(status)
    }

    fn has_qemu(&self) -> bool {
        self.exec.qemu.is_some()
    }

    fn set_host_exe(&mut self, host_path: &[u8]) {
        self.exec.host_exe = Some(host_path.to_vec());
    }

    fn notify_execve_proc_exe(
        &mut self,
        _host_path: &[u8],
        _guest_path: &mut Vec<u8>,
    ) -> Result<bool, i32> {
        // An extension (link2symlink in the C) may substitute the guest path
        // through the EXECVE_PROC_EXE event. The registry's event interface
        // passes interned strings by handle, with no way back for a
        // substituted path yet, so nothing substitutes.
        Ok(false)
    }

    fn detranslate_path(&mut self, path: &mut Vec<u8>) -> Result<(), i32> {
        self.fs.detranslate_path(self.pid, path, None)?;
        Ok(())
    }

    fn set_new_exe(&mut self, new_exe: Option<&[u8]>) {
        self.exec.new_exe = new_exe.map(<[u8]>::to_vec);
    }

    fn skip_proot_loader(&self) -> bool {
        // Without a usable loader to inject (PROOT_LOADER, or the Android
        // build's libloader.so), the host kernel runs the translated program
        // as-is: the C extracts its built-in loader from its own binary here.
        self.exec.skip_proot_loader || !loader_available()
    }

    fn set_skip_proot_loader(&mut self, value: bool) {
        self.exec.skip_proot_loader = value;
    }

    fn expand_runner(
        &mut self,
        _host_path: &mut [u8],
        _user_path: &mut Vec<u8>,
    ) -> Result<i32, i32> {
        // -q: the runner expansion (the qemu command line and the host
        // loader paths) is not wired yet. Refuse it rather than run the
        // guest program as if no emulator was asked for.
        self.note_error("the qemu runner (-q) is not supported by the Rust runtime yet");
        Err(-38) // -ENOSYS
    }

    fn clear_load_info(&mut self) {
        self.exec.load_info = None;
    }

    fn set_load_info(&mut self, load_info: execve_enter_rs::EnterLoadInfo) {
        self.exec.load_info = Some(load_info);
    }

    fn new_load_info(&mut self) -> Result<load_script_transfer_rs::LoadInfo, i32> {
        Ok(load_script_transfer_rs::LoadInfo::default())
    }

    fn disable_heap(&mut self) {
        self.exec.heap_disabled = true;
    }

    fn set_sysarg_path(&mut self, path: &[u8]) -> Result<(), i32> {
        EnterHost::set_sysarg_path(self, path, Reg::Arg1)
    }

    fn extract_load_info(
        &mut self,
        load_info: &mut load_script_transfer_rs::LoadInfo,
    ) -> Result<(), i32> {
        let mut hooks = LoadInfoHooks {
            fs: self.fs,
            pid: self.pid,
            host_path: load_info.host_path.clone().into_bytes(),
            has_qemu: self.exec.qemu.is_some(),
        };
        execve_enter_rs::extract_load_info(&mut hooks, load_info)
    }

    fn compute_load_addresses(&mut self, load_info: &mut load_script_transfer_rs::LoadInfo) {
        let arch = match crate::runtime::HOST_ARCH {
            Arch::Arm64 => execve_enter_rs::Arch::Arm64,
            _ => execve_enter_rs::Arch::X86_64,
        };
        execve_enter_rs::compute_load_addresses(
            load_info,
            execve_enter_rs::PicAddresses::for_arch(arch),
            false, // no 32-bit loader in this app
        );
    }

    fn loader_path(&mut self) -> Option<Vec<u8>> {
        // get_loader_path(): PROOT_LOADER, else the loader the C extracts
        // from its own binary. The Rust app ships no embedded loader: the
        // Android build sets PROOT_LOADER to the libloader.so it installs.
        std::env::var_os("PROOT_LOADER").map(|path| path.as_encoded_bytes().to_vec())
    }
}

/// Drive the ported enter stage over `stage` and return the C's status.
pub fn translate(stage: &mut EnterStage<'_>) -> i32 {
    translate_syscall_enter(stage)
}
