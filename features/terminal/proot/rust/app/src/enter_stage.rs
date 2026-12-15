//! The app's host for the ported enter stage (`syscall/enter.c`): the tracee's
//! registers and memory over the guest file-system name-space, the extension
//! registry and the event tracee state.
//!
//! [`EnterStage`] is the C's `Tracee` for one translation, split by what Rust
//! can borrow together: the registers ([`SyscallRegs`]), the event state
//! ([`TraceeState`]), the name-space ([`GuestFs`]) and the extensions.

use crate::guest_fs::GuestFs;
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

/// The enter stage of one translation.
pub struct EnterStage<'a> {
    /// The guest name-space (`tracee->fs`).
    pub fs: &'a mut GuestFs,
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

    fn handle_specific(&mut self, _sysnum: i32) -> Option<i32> {
        // The C's default: the generic cases above are all there is to do.
        // The per-syscall specific cases (execve, mount, ptrace, ...) are
        // not wired yet.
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
        match self.set_sysarg_path(&new_path, reg) {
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
        let _ = self.set_sysarg_path(b"/dev/null", reg);
    }

    fn note_clone_namespaces(&mut self, _newns: bool, _newnet: bool) {
        // The registry's clone_stripped_newns/newnet fields are not reachable
        // from the enter stage yet.
    }

    fn forget_auxv_fd(&mut self, _fd: i32) {
        // The auxv descriptor is not tracked yet.
    }

    fn execve_enter(&mut self) -> i32 {
        // translate_execve_enter() without the loader injection: translate
        // the program path, check it is executable, then hand it to the
        // kernel.  The shebang expansion and the loader belong to
        // execve-enter-rs, which is not wired yet.
        let user_path = match self.get_sysarg_path(Reg::Arg1) {
            Ok(path) => path,
            Err(status) => return status,
        };
        // translate_and_check_exec(): the C refuses a relative path (the
        // kernel's cwd is not the guest's, since chdir(2) is emulated).
        if user_path.first() != Some(&b'/') {
            return -13; // -EACCES
        }
        let host_path = match self.fs.translate_path(
            self.pid, -100, // AT_FDCWD
            &user_path, true,
        ) {
            Ok(path) => path,
            Err(status) => return status,
        };
        // It must exist, not be a directory (the C reports -EACCES then,
        // the kernel's answer for a directory) and be executable.
        {
            use std::os::unix::fs::MetadataExt;
            match std::fs::symlink_metadata(std::ffi::OsStr::from_bytes(&host_path)) {
                Ok(metadata) => {
                    let mode = metadata.mode();
                    if mode & 0o170000 == 0o040000 {
                        return -13;
                    }
                    if mode & 0o100 == 0 {
                        return -13;
                    }
                }
                Err(error) => return -error.raw_os_error().unwrap_or(2),
            }
        }
        match self.set_sysarg_path(&host_path, Reg::Arg1) {
            Ok(()) => 0,
            Err(status) => status,
        }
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

/// Drive the ported enter stage over `stage` and return the C's status.
pub fn translate(stage: &mut EnterStage<'_>) -> i32 {
    translate_syscall_enter(stage)
}
