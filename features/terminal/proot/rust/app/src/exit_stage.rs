//! The app's host for the ported exit stage (`syscall/exit.c`): the tracee's
//! registers and memory over the guest file-system name-space, the extension
//! registry and the event tracee state.
//!
//! [`ExitStage`] is the C's `Tracee` for one exit translation, split by what
//! Rust can borrow together, as [`crate::enter_stage::EnterStage`] is.

use std::os::unix::ffi::OsStrExt;

use crate::exec_state::ExecState;
use crate::guest_fs::GuestFs;
use crate::heap_bridge;
use crate::tracee_mem::{LiveMemory, SocketMemory};
use chain_rs::Chain;
use execve_exit_rs::ExecveExitTracee;
use extension_rs::{ExtensionEvent, ExtensionRegistry};
use syscall_exit_rs::{ExitEvent, ExitHost, ExitReg, ExitRegs, ExitTracee, translate_syscall_exit};
use syscall_rs::{Reg, SyscallRegs, TraceeState};

/// `PATH_MAX`.
const PATH_MAX: usize = 4096;

/// The mapping of the exit stage's registers to the bank's.
fn bank_reg(reg: ExitReg) -> Reg {
    match reg {
        ExitReg::Arg1 => Reg::Arg1,
        ExitReg::Arg2 => Reg::Arg2,
        ExitReg::Arg3 => Reg::Arg3,
        ExitReg::Arg4 => Reg::Arg4,
        ExitReg::Arg6 => Reg::Arg6,
        ExitReg::Result => Reg::Result,
    }
}

/// The exit stage of one translation.
pub struct ExitStage<'a> {
    /// The guest name-space (`tracee->fs`).
    pub fs: &'a mut GuestFs,
    /// The execve state (`tracee->load_info`, `new_exe`, ...).
    pub exec: &'a mut ExecState,
    /// The emulated heap (`tracee->heap`).
    pub heap: &'a mut heap_rs::HeapState,
    /// The translated socket paths (the C statics of `syscall/socket.c`).
    pub sockets: &'a mut socket_rs::SocketTranslator,
    /// `tracee->extensions`.
    pub extensions: &'a mut ExtensionRegistry,
    /// The fake_id0 configuration of each tracee, by pid.
    pub fake_id0: &'a mut crate::extension_ctx::FakeId0Configs,
    /// The ashmem-memfd state of each tracee, by pid (--ashmem-memfd).
    pub ashmem: &'a mut std::collections::HashMap<i32, ashmem_memfd_rs::AshmemMemfdState>,
    /// The sysvipc state of the runtime (--sysvipc).
    pub sysvipc: &'a mut crate::sysvipc_ctx::SysvipcState,
    /// The link2symlink state of the runtime (-l).
    pub link2symlink: &'a mut crate::link2symlink_ctx::Link2SymlinkState,
    /// The netlink emulation state of the runtime.
    pub netlink: &'a mut crate::netlink_ctx::NetlinkState,
    /// `tracee->chain`, the chained syscalls (hidden files reissue getdents).
    pub chain: &'a mut Chain,
    /// The extensions of this tracee's list (see [`ExtensionFlags`]).
    pub extension_flags: crate::runtime::ExtensionFlags,
    /// The kompat configuration of this tracee (`None` when -k was not
    /// given, or before its INITIALIZATION).
    pub kompat: &'a mut Option<kompat_rs::KompatConfig>,
    /// The event state of the tracee.
    pub tracee: &'a mut dyn TraceeState,
    /// The registers.
    pub regs: &'a mut dyn SyscallRegs,
    /// `tracee->pid`.
    pub pid: i32,
    /// `tracee->verbose`.
    pub verbose: i32,
}

impl ExitStage<'_> {
    fn memory(&self) -> LiveMemory {
        LiveMemory::new(self.pid, self.regs.is_32on64_mode())
    }

    /// `read_data(tracee, dst, src, size)`.
    fn read_tracee_data(&mut self, src: u64, size: usize) -> Result<Vec<u8>, i32> {
        let memory = self.memory();
        let mut data = vec![0u8; size];
        mem_rs::read_data(&memory, src, &mut data)?;
        Ok(data)
    }

    /// `write_data(tracee, dst, data)`.
    fn write_tracee_data(&mut self, dst: u64, data: &[u8]) -> Result<(), i32> {
        let memory = self.memory();
        mem_rs::write_data(&memory, dst, data)
    }

    /// Scan an auxv buffer of the tracee for `AT_EXECFN` and patch its value
    /// to argv[0] (the loader temp file path is what the kernel wrote).
    fn patch_execfn(&mut self, buffer: u64, length: u64) {
        let word_size = self.regs.sizeof_word() as u64;
        let entry_size = 2 * word_size;
        let mut offset = 0u64;
        while offset + entry_size <= length {
            let Ok(r#type) = self.peek_word(buffer + offset) else {
                break;
            };
            if r#type == auxv_rs::port::AT_NULL {
                break;
            }
            if r#type == auxv_rs::port::AT_EXECFN {
                let _ = self.poke_word(buffer + offset + word_size, self.exec.execfn_addr);
                break;
            }
            offset += entry_size;
        }
    }

    fn notify(&mut self, event: ExtensionEvent) -> i32 {
        // As in the enter stage: fake_id0 with the stage state, the others
        // through the registry.
        let fake_status = {
            let mut context = crate::extension_ctx::StageContext {
                regs: &mut *self.regs,
                tracee: &mut *self.tracee,
                fs: &mut *self.fs,
                exec: Some(&mut *self.exec),
                configs: &mut *self.fake_id0,
                current_config: None,
                pid: self.pid,
                arch: None,
                verbose: self.verbose,
            };
            crate::extension_ctx::dispatch(event, &mut context)
        };
        if fake_status != 0 {
            return fake_status;
        }
        // hidden_files_callback: at the exit of getdents(2)/getdents64(2) it
        // drops the .proot-prefixed entries from the buffer. (The chain exit
        // runs it too: a reissued getdents comes back through here.)
        if self.extension_flags.hidden_files
            && matches!(
                event,
                ExtensionEvent::SyscallExitEnd | ExtensionEvent::SyscallChainedExit
            )
        {
            // The extension works on the whole C Tracee: the adapter lends it
            // this stage plus a chain view, written back after the call.
            let mut adapter = GetdentsAdapter {
                stage: self,
                chain: chain_rs::Tracee::new(0),
            };
            adapter.chain.chain = std::mem::take(adapter.stage.chain);
            let status = hidden_files_rs::handle_getdents(&mut adapter);
            *adapter.stage.chain = std::mem::take(&mut adapter.chain.chain);
            if status != 0 {
                return status;
            }
        }
        // fix_symlink_size_callback: at the exit of a successful lstat(2) it
        // patches the size of a link's stat buffer.
        if self.extension_flags.fix_symlink_size && event == ExtensionEvent::SyscallExitEnd {
            let status = fix_symlink_size_rs::handle_sysexit_end(self);
            if status != 0 {
                return status;
            }
        }
        // kompat_callback: the exit-start event fixes the ELF auxv after an
        // execve, the exit-end one adjusts the results of the syscalls the
        // enter stage replaced.
        if self.kompat.is_some() {
            let kompat_event = match event {
                ExtensionEvent::SyscallExitStart => Some(kompat_rs::KompatEvent::SyscallExitStart),
                ExtensionEvent::SyscallExitEnd => Some(kompat_rs::KompatEvent::SyscallExitEnd),
                _ => None,
            };
            if let Some(kompat_event) = kompat_event {
                let mut config = self.kompat.take();
                let status = kompat_rs::kompat_callback(&mut config, kompat_event, 0, self);
                *self.kompat = config;
                if status < 0 {
                    return status;
                }
            }
        }
        // ashmem_memfd_callback: at the exit start of a stat(2) of an ashmem
        // descriptor it chains ioctl(ASHMEM_GET_SIZE), whose exit copies the
        // size into st_size.
        let ashmem_event = match event {
            ExtensionEvent::SyscallExitStart => Some(ashmem_memfd_rs::Event::SyscallExitStart),
            ExtensionEvent::SyscallChainedExit => Some(ashmem_memfd_rs::Event::SyscallChainedExit),
            _ => None,
        };
        if let Some(ashmem_event) = ashmem_event {
            let pid = self.pid;
            if let Some(mut state) = self.ashmem.remove(&pid) {
                let status = crate::ashmem_ctx::AshmemStage::run(
                    self.regs,
                    self.tracee,
                    pid,
                    self.chain,
                    &mut state,
                    ashmem_event,
                );
                self.ashmem.insert(pid, state);
                if status != 0 {
                    return status;
                }
            }
        }
        // link2symlink_callback at SYSCALL_EXIT_END/SYSCALL_CHAINED_EXIT: the
        // stat of a faked hard link, the removed link's count, the rmdir and
        // getdents fix-ups.
        let link2symlink_event = match event {
            ExtensionEvent::SyscallExitEnd => Some(true),
            ExtensionEvent::SyscallChainedExit => Some(false),
            _ => None,
        };
        if let Some(is_exit_end) = link2symlink_event
            && let Some(handle) = self.link2symlink.configs.get(&self.pid).cloned()
        {
            let mut config = handle.config.borrow_mut();
            let mut state = handle.state.borrow_mut();
            let mut stage = crate::link2symlink_ctx::Link2SymlinkStage {
                regs: &mut *self.regs,
                tracee: &mut *self.tracee,
                chain: &mut *self.chain,
                extensions: &mut *self.extensions,
                pid: self.pid,
                verbose: self.verbose,
            };
            let status = if is_exit_end {
                link2symlink_rs::callback::syscall_exit_end(&mut stage, &mut config, &mut state)
            } else {
                link2symlink_rs::callback::syscall_chained_exit(&mut stage, &mut config, &mut state)
            };
            if status != 0 {
                return status;
            }
        }
        // sysvipc_callback at SYSCALL_EXIT_START: the ppoll/wait states and
        // the shmat chain.
        let sysvipc_event = match event {
            ExtensionEvent::SyscallExitStart => Some(sysvipc_rs::Event::SyscallExitStart),
            ExtensionEvent::SyscallChainedExit => Some(sysvipc_rs::Event::SyscallChainedExit),
            _ => None,
        };
        if let Some(sysvipc_event) = sysvipc_event {
            let status = self.sysvipc.dispatch(
                self.pid,
                &mut *self.regs,
                &mut *self.tracee,
                &mut *self.chain,
                sysvipc_event,
                sysvipc_rs::EventData::default(),
            );
            if status != 0 {
                return status;
            }
        }
        match self.extensions.get(self.pid, false) {
            Some(extensions) => extensions.notify(event, 0, 0),
            None => 0,
        }
    }
}

/// The host `stat` family, for statx-rs.
pub(crate) struct RealMetadata;

/// The host path of a buffer the C keeps NUL-terminated.
pub(crate) fn host_path(path: &[u8]) -> &std::path::Path {
    let bytes = path.strip_suffix(&[0]).unwrap_or(path);
    std::path::Path::new(std::ffi::OsStr::from_bytes(bytes))
}

/// `struct stat` to the fields statx.c reads.
pub(crate) fn statx_stat(metadata: std::fs::Metadata) -> statx_rs::Stat {
    use std::os::unix::fs::MetadataExt;
    statx_rs::Stat {
        st_dev: metadata.dev(),
        st_ino: metadata.ino(),
        st_mode: metadata.mode(),
        st_nlink: metadata.nlink(),
        st_uid: metadata.uid(),
        st_gid: metadata.gid(),
        st_rdev: metadata.rdev(),
        st_size: metadata.size() as i64,
        st_blksize: metadata.blksize() as i64,
        st_blocks: metadata.blocks() as i64,
        st_atime_sec: metadata.atime(),
        st_atime_nsec: metadata.atime_nsec(),
        st_mtime_sec: metadata.mtime(),
        st_mtime_nsec: metadata.mtime_nsec(),
        st_ctime_sec: metadata.ctime(),
        st_ctime_nsec: metadata.ctime_nsec(),
    }
}

impl statx_rs::Metadata for RealMetadata {
    fn stat(&mut self, path: &[u8]) -> Result<statx_rs::Stat, i32> {
        std::fs::metadata(host_path(path))
            .map(statx_stat)
            .map_err(|error| -error.raw_os_error().unwrap_or(5))
    }

    fn lstat(&mut self, path: &[u8]) -> Result<statx_rs::Stat, i32> {
        std::fs::symlink_metadata(host_path(path))
            .map(statx_stat)
            .map_err(|error| -error.raw_os_error().unwrap_or(5))
    }
}

impl statx_rs::StatxContext for ExitStage<'_> {
    fn peek_reg(&self, original: bool, arg: statx_rs::RegArg) -> u64 {
        let reg = match arg {
            statx_rs::RegArg::Sysarg1 => Reg::Arg1,
            statx_rs::RegArg::Sysarg2 => Reg::Arg2,
            statx_rs::RegArg::Sysarg3 => Reg::Arg3,
            statx_rs::RegArg::Sysarg4 => Reg::Arg4,
            statx_rs::RegArg::Sysarg5 => Reg::Arg5,
            statx_rs::RegArg::Result => Reg::Result,
        };
        self.regs.peek(original, reg)
    }

    fn read_string(&mut self, src: u64, max: usize) -> Result<Vec<u8>, i32> {
        let memory = self.memory();
        let mut buffer = vec![0u8; max];
        let length = mem_rs::read_string(&memory, src, &mut buffer)?;
        buffer.truncate(length);
        Ok(buffer)
    }

    fn read_path(&mut self, src: u64) -> Result<Vec<u8>, i32> {
        let memory = self.memory();
        let mut buffer = vec![0u8; PATH_MAX];
        let length = mem_rs::read_path(&memory, src, &mut buffer)?;
        buffer.truncate(length);
        Ok(buffer)
    }

    fn translate_path(
        &mut self,
        dirfd: i32,
        guest_path: &[u8],
        deref_final: bool,
    ) -> Result<Vec<u8>, i32> {
        self.fs
            .translate_path(self.pid, dirfd, guest_path, deref_final)
    }

    fn readlink_proc_pid_fd(&mut self, fd: i32) -> Result<Vec<u8>, i32> {
        std::fs::read_link(format!("/proc/{}/fd/{fd}", self.pid))
            .map(|path| path.as_os_str().as_bytes().to_vec())
            .map_err(|error| -error.raw_os_error().unwrap_or(2))
    }

    fn tracee_pid(&self) -> i32 {
        self.pid
    }

    fn read_data(&mut self, src: u64, size: usize) -> Result<Vec<u8>, i32> {
        self.read_tracee_data(src, size)
    }

    fn write_data(&mut self, dst: u64, data: &[u8]) -> Result<(), i32> {
        self.write_tracee_data(dst, data)
    }

    fn notify_extensions(&mut self, state: &mut statx_rs::StatxState) -> Result<(), i32> {
        let status = {
            let mut context = crate::extension_ctx::StageContext {
                regs: &mut *self.regs,
                tracee: &mut *self.tracee,
                fs: &mut *self.fs,
                exec: Some(&mut *self.exec),
                configs: &mut *self.fake_id0,
                current_config: None,
                pid: self.pid,
                arch: None,
                verbose: self.verbose,
            };
            crate::extension_ctx::dispatch_statx(state, &mut context)
        };
        if status < 0 {
            return Err(status);
        }
        // link2symlink_handle_statx: a file of the extension is statx()ed
        // through one of its names, report the count its name carries.
        if let Some(handle) = self.link2symlink.configs.get(&self.pid).cloned() {
            link2symlink_rs::callback::statx(&mut handle.state.borrow_mut(), state);
        }
        Ok(())
    }
}

/// The hidden files extension's view of one exit stage: the stage itself,
/// plus the chain as the C Tracee carries it (`chain_state()`).
struct GetdentsAdapter<'a, 'b> {
    stage: &'a mut ExitStage<'b>,
    chain: chain_rs::Tracee,
}

impl hidden_files_rs::GetdentsTracee for GetdentsAdapter<'_, '_> {
    fn get_sysnum(&mut self, original: bool) -> i32 {
        if original {
            self.stage.regs.original_sysnum()
        } else {
            self.stage.regs.current_sysnum()
        }
    }

    fn peek_reg(&mut self, original: bool, arg: u32) -> u64 {
        match getdents_reg(arg) {
            Some(reg) => self.stage.regs.peek(original, reg),
            None => 0,
        }
    }

    fn poke_reg(&mut self, arg: u32, value: u64) {
        if let Some(reg) = getdents_reg(arg) {
            self.stage.regs.poke(reg, value);
        }
    }

    fn read_data(&mut self, src: u64, size: usize) -> Result<Vec<u8>, i32> {
        self.stage.read_tracee_data(src, size)
    }

    fn write_data(&mut self, dst: u64, data: &[u8]) -> Result<(), i32> {
        self.stage.write_tracee_data(dst, data)
    }

    fn readlink_proc_pid_fd(&mut self, fd: i32) -> Result<Vec<u8>, i32> {
        std::fs::read_link(format!("/proc/{}/fd/{fd}", self.stage.pid))
            .map(|path| path.as_os_str().as_bytes().to_vec())
            .map_err(|error| -error.raw_os_error().unwrap_or(2))
    }

    fn belongs_to_guestfs(&mut self, host_path: &[u8]) -> bool {
        path_string_rs::belongs_to_guestfs(&self.stage.fs.root(), host_path)
    }

    fn sizeof_word(&mut self) -> usize {
        self.stage.regs.sizeof_word()
    }

    fn chain_state(&mut self) -> &mut chain_rs::Tracee {
        &mut self.chain
    }
}

impl kompat_rs::KompatTracee for ExitStage<'_> {
    fn peek_reg(&mut self, original: bool, reg: kompat_rs::Reg) -> u64 {
        match kompat_reg(reg) {
            Some(reg) => self.regs.peek(original, reg),
            None => 0,
        }
    }

    fn poke_reg(&mut self, reg: kompat_rs::Reg, value: u64) {
        if let Some(reg) = kompat_reg(reg) {
            self.regs.poke(reg, value);
        }
    }

    #[cfg_attr(
        target_pointer_width = "64",
        expect(
            trivial_numeric_casts,
            reason = "c_ulong is u32 on 32-bit targets, u64 here"
        )
    )]
    fn get_sysnum(&mut self, modified: bool) -> i32 {
        if modified {
            let raw = self.regs.peek_modified(Reg::Num);
            sysnum_rs::port::translate_sysnum(
                kompat_rs::abi_index(self.regs.abi()) as i32,
                raw as std::ffi::c_ulong,
            ) as i32
        } else {
            self.regs.original_sysnum()
        }
    }

    fn set_sysnum(&mut self, sysnum: i32) {
        self.regs.set_sysnum(sysnum);
    }

    fn get_abi(&self) -> abi_rs::Abi {
        self.regs.abi()
    }

    fn read_data(&mut self, src: u64, size: usize) -> Result<Vec<u8>, i32> {
        self.read_tracee_data(src, size)
    }

    fn write_data(&mut self, dst: u64, src: &[u8]) -> Result<(), i32> {
        self.write_tracee_data(dst, src)
    }

    fn register_chained_syscall(&mut self, sysnum: i32, args: [u64; 6]) {
        crate::chain_bridge::register_chained_syscall(self.chain, sysnum, args);
    }

    fn force_chain_final_result(&mut self, result: u64) {
        crate::chain_bridge::force_chain_final_result(self.chain, result);
    }

    fn note(&mut self, severity: note_rs::Severity, message: &str) {
        let severity = match severity {
            note_rs::Severity::Info => cli_rs::Severity::Info,
            note_rs::Severity::Warning => cli_rs::Severity::Warning,
            note_rs::Severity::Error => cli_rs::Severity::Error,
        };
        let note = cli_rs::Note {
            severity,
            origin: cli_rs::Origin::Internal,
            message: message.to_string(),
            errno: None,
        };
        eprintln!("{}", note.line("proot"));
    }

    fn adjust_elf_auxv(&mut self) {
        adjust_aux_vectors(self);
    }
}

/// The C `Reg` of kompat (SYSARG_1 is 0, SYSARG_RESULT 6) as the syscall
/// stage's register.
fn kompat_reg(reg: kompat_rs::Reg) -> Option<Reg> {
    match reg.0 {
        0 => Some(Reg::Arg1),
        1 => Some(Reg::Arg2),
        2 => Some(Reg::Arg3),
        3 => Some(Reg::Arg4),
        4 => Some(Reg::Arg5),
        5 => Some(Reg::Arg6),
        6 => Some(Reg::Result),
        _ => None,
    }
}

/// `AT_SYSINFO`, `AT_SYSINFO_EHDR`, `AT_HWCAP`, `AT_RANDOM`, `AT_IGNORE`
/// (`<linux/auxvec.h>`).
const AT_SYSINFO: u64 = 32;
const AT_SYSINFO_EHDR: u64 = 33;
const AT_HWCAP: u64 = 16;
const AT_RANDOM: u64 = 25;
const AT_IGNORE: u64 = 1;

/// `adjust_elf_auxv(tracee, config)` (kompat.c): discard the AT_SYSINFO*
/// vectors, patch AT_HWCAP, and when the virtual release predates 2.6.29
/// add an AT_RANDOM vector, moving argv[]/envp[] one vector down the stack.
fn adjust_aux_vectors(stage: &mut ExitStage<'_>) {
    let Some(config) = stage.kompat.clone() else {
        return;
    };
    let word_size = stage.regs.sizeof_word() as u64;
    let memory = stage.memory();
    let stack_pointer = stage.regs.peek(false, Reg::StackPointer);
    let Ok(vectors_address) = auxv_rs::port::get_elf_aux_vectors_address(&memory, stack_pointer)
    else {
        return;
    };
    if vectors_address == 0 {
        return;
    }
    let Ok(mut vectors) = auxv_rs::port::fetch_elf_aux_vectors(&memory, vectors_address) else {
        return;
    };

    let end = adjust_vectors(&mut vectors, &config);

    // Add the AT_RANDOM vector only if needed.
    if !end && config.needs_kompat(kompat_rs::kernel_version(2, 6, 29)) {
        auxv_rs::port::add_elf_aux_vector(&mut vectors, AT_RANDOM, vectors_address);

        // A new vector needs room: argv[] and envp[] move one vector down
        // the stack, so the new array starts lower.
        let size = (vectors_address - stack_pointer) as usize;
        let mut argv_envp = vec![0u8; size];
        if mem_rs::read_data(&memory, stack_pointer, &mut argv_envp).is_err() {
            return;
        }
        let stack_pointer = stack_pointer - 2 * word_size;
        let vectors_address = vectors_address - 2 * word_size;
        // Safe at execve sysexit, but before the transfer: the kernel might
        // not allow page faults below the stack pointer.
        stage.regs.poke(Reg::StackPointer, stack_pointer);
        if mem_rs::write_data(&memory, stack_pointer, &argv_envp).is_err() {
            return;
        }
        push_aux_vectors(stage, &vectors, vectors_address);
        return;
    }

    push_aux_vectors(stage, &vectors, vectors_address);
}

/// The vector edits of `adjust_elf_auxv`: discard AT_SYSINFO*, patch
/// AT_HWCAP. Returns whether the vectors hold an AT_RANDOM and the kernel is
/// not forced, which stops before a new AT_RANDOM is added.
fn adjust_vectors(
    vectors: &mut [auxv_rs::port::ElfAuxVector],
    config: &kompat_rs::KompatConfig,
) -> bool {
    for vector in vectors.iter_mut() {
        if vector.r#type == auxv_rs::port::AT_NULL {
            break;
        }
        match vector.r#type {
            AT_SYSINFO_EHDR | AT_SYSINFO => {
                vector.r#type = AT_IGNORE;
                vector.value = 0;
            }
            AT_HWCAP => {
                if config.hwcap != u64::MAX {
                    vector.value = config.hwcap;
                }
            }
            // Skip only if not in forced mode.
            AT_RANDOM if config.actual_release != 0 => return true,
            _ => {}
        }
    }
    false
}

/// `push_elf_aux_vectors(tracee, vectors, address)`: writes the vectors back
/// to the tracee's stack.
fn push_aux_vectors(
    stage: &mut ExitStage<'_>,
    vectors: &[auxv_rs::port::ElfAuxVector],
    address: u64,
) {
    let Ok(data) = auxv_rs::port::push_elf_aux_vectors(vectors, stage.regs.sizeof_word()) else {
        return;
    };
    let memory = stage.memory();
    let _ = mem_rs::write_data(&memory, address, &data);
}

impl fix_symlink_size_rs::SymlinkSizeTracee for ExitStage<'_> {
    fn get_sysnum(&mut self, original: bool) -> i32 {
        if original {
            self.regs.original_sysnum()
        } else {
            self.regs.current_sysnum()
        }
    }

    fn peek_reg(&mut self, bank: fix_symlink_size_rs::Bank, arg: u32) -> u64 {
        let Some(reg) = getdents_reg(arg) else {
            return 0;
        };
        match bank {
            fix_symlink_size_rs::Bank::Current => self.regs.peek(false, reg),
            fix_symlink_size_rs::Bank::Original => self.regs.peek(true, reg),
            fix_symlink_size_rs::Bank::Modified => self.regs.peek_modified(reg),
        }
    }

    fn read_string(&mut self, src: u64, max: usize) -> Result<Vec<u8>, i32> {
        let memory = self.memory();
        let mut buffer = vec![0u8; max];
        let length = mem_rs::read_string(&memory, src, &mut buffer)?;
        buffer.truncate(length);
        Ok(buffer)
    }

    fn read_data(&mut self, src: u64, size: usize) -> Result<Vec<u8>, i32> {
        self.read_tracee_data(src, size)
    }

    fn write_data(&mut self, dst: u64, data: &[u8]) -> Result<(), i32> {
        self.write_tracee_data(dst, data)
    }

    fn lstat(&mut self, path: &[u8]) -> Result<statx_rs::Stat, i32> {
        let path = std::ffi::OsStr::from_bytes(path);
        let metadata =
            std::fs::symlink_metadata(path).map_err(|error| -error.raw_os_error().unwrap_or(2))?;
        Ok(statx_stat(metadata))
    }

    fn readlink(&mut self, path: &[u8]) -> Result<Vec<u8>, i32> {
        let path = std::ffi::OsStr::from_bytes(path);
        std::fs::read_link(path)
            .map(|path| path.as_os_str().as_bytes().to_vec())
            .map_err(|error| -error.raw_os_error().unwrap_or(2))
    }
}

/// `SYSARG_<n>` for the getdents extension: 0 is the result, 1..3 the
/// arguments it reads.
fn getdents_reg(arg: u32) -> Option<Reg> {
    match arg {
        0 => Some(Reg::Result),
        1 => Some(Reg::Arg1),
        2 => Some(Reg::Arg2),
        3 => Some(Reg::Arg3),
        _ => None,
    }
}

impl ExitRegs for ExitStage<'_> {
    fn peek(&self, original: bool, reg: ExitReg) -> u64 {
        self.regs.peek(original, bank_reg(reg))
    }

    fn peek_modified(&self, reg: ExitReg) -> u64 {
        self.regs.peek_modified(bank_reg(reg))
    }

    fn poke(&mut self, reg: ExitReg, value: u64) {
        self.regs.poke(bank_reg(reg), value)
    }
}

impl ExitTracee for ExitStage<'_> {
    fn regs(&mut self) -> &mut dyn ExitRegs {
        self
    }

    fn pid(&self) -> i32 {
        self.pid
    }

    fn cwd(&self) -> &[u8] {
        &self.fs.cwd
    }

    fn set_cwd(&mut self, cwd: &[u8]) {
        self.fs.cwd = cwd.to_vec();
    }

    fn covered_cwd(&self) -> Option<&[u8]> {
        self.fs.covered_cwd.as_deref()
    }

    fn translate_path(&mut self, user_path: &[u8], deref_final: bool) -> Result<Vec<u8>, i32> {
        self.fs
            .translate_path(self.pid, -100 /* AT_FDCWD */, user_path, deref_final)
    }

    fn lstat(&mut self, path: &[u8]) -> Result<u32, i32> {
        use std::os::unix::ffi::OsStrExt;
        use std::os::unix::fs::MetadataExt;
        std::fs::symlink_metadata(std::ffi::OsStr::from_bytes(path))
            .map(|metadata| metadata.mode())
            .map_err(|error| -error.raw_os_error().unwrap_or(5))
    }

    fn read_data(&mut self, address: u64, buffer: &mut [u8]) -> Result<(), i32> {
        let memory = self.memory();
        mem_rs::read_data(&memory, address, buffer)
    }

    fn write_data(&mut self, address: u64, buffer: &[u8]) -> Result<(), i32> {
        let memory = self.memory();
        mem_rs::write_data(&memory, address, buffer)
    }

    fn read_path(&mut self, address: u64) -> Result<Vec<u8>, i32> {
        let memory = self.memory();
        let mut buffer = vec![0u8; PATH_MAX];
        let length = mem_rs::read_path(&memory, address, &mut buffer)?;
        buffer.truncate(length.saturating_sub(1));
        Ok(buffer)
    }

    fn verbose(&mut self, level: i32, message: &str) {
        if self.verbose >= level {
            eprintln!("proot info: vpid {}: {message}", 1);
        }
    }

    fn shadow_new_pipe(&mut self, _read_fd: i32) {
        // The shadow pipe table lives in the live event loop, which the exit
        // stage is not given: pipes are not shadowed for now (their real
        // capacity is used, as on a native system).
    }

    fn notify_readlink_proc_fd(
        &mut self,
        proc_fd: &mut syscall_exit_rs::ProcFd,
    ) -> Result<(), i32> {
        // readlink_proc_fd(state): a descriptor opened through a faked hard
        // link is reported by the name its tracee used.
        let Some(handle) = self.link2symlink.configs.get(&self.pid).cloned() else {
            return Ok(());
        };
        let mut state = handle.state.borrow_mut();
        let state = &mut *state;
        let (fd_cache, lost) = (&state.fd_cache, &mut state.lost);
        let (host_path, substituted) = link2symlink_rs::readlink_proc_fd(
            &proc_fd.host_path,
            proc_fd.pid,
            proc_fd.fd,
            fd_cache,
            lost,
        );
        if substituted {
            proc_fd.host_path = host_path;
            proc_fd.substituted = true;
        }
        Ok(())
    }
}

impl ExitHost for ExitStage<'_> {
    fn original_sysnum(&self) -> i32 {
        self.regs.original_sysnum()
    }

    fn syscall_result(&self) -> i64 {
        self.regs.peek(false, Reg::Result) as i64
    }

    fn poke_result(&mut self, value: i64) {
        self.regs.poke(Reg::Result, value as u64)
    }

    fn notify_exit_extensions(&mut self, event: ExitEvent) -> i32 {
        let event = match event {
            ExitEvent::Start => ExtensionEvent::SyscallExitStart,
            ExitEvent::End => ExtensionEvent::SyscallExitEnd,
        };
        self.notify(event)
    }

    fn is_voided_syscall_modified(&self) -> bool {
        // is_voided_syscall(tracee, MODIFIED): the avoider in the MODIFIED
        // bank, but not in ORIGINAL.  A 32-bit tracee reaches the avoider
        // truncated to 32 bits.
        let mut avoider = syscall_rs::SYSCALL_AVOIDER as u64;
        if self.regs.is_32on64_mode() {
            avoider &= 0xFFFF_FFFF;
        }
        self.regs.peek_modified(Reg::Num) == avoider && self.regs.peek(true, Reg::Num) != avoider
    }

    fn peek_modified(&self, reg: ExitReg) -> u64 {
        self.regs.peek_modified(bank_reg(reg))
    }

    fn word_size(&self) -> usize {
        self.regs.sizeof_word()
    }

    fn peek_word(&mut self, address: u64) -> Result<u64, i32> {
        let memory = self.memory();
        mem_rs::peek_word(&memory, address)
    }

    fn poke_word(&mut self, address: u64, value: u64) -> Result<(), i32> {
        let memory = self.memory();
        mem_rs::poke_word(&memory, address, value)
    }

    fn detranslate_path(&mut self, path: &mut Vec<u8>, referer: Option<&[u8]>) -> Result<i32, i32> {
        self.fs
            .detranslate_path(self.pid, path, referer)
            .map(|length| length as i32)
    }

    fn brk_exit(&mut self) {
        let previous = heap_bridge::pull(self.regs, self.heap, self.exec.heap_disabled);
        heap_rs::translate_brk_exit(self.heap);
        self.exec.heap_disabled = heap_bridge::push(self.regs, self.heap, previous);
    }

    fn execve_exit(&mut self) {
        // translate_execve_exit() first commits the ABI of the new program
        // (tracee->is_aarch32 = is_aarch32_regs(tracee, CURRENT), arm64).
        self.regs.update_is_aarch32();
        execve_exit_rs::translate_execve_exit(self);
    }

    fn statx_exit(&mut self) -> i32 {
        statx_rs::handle_statx_syscall(self, &mut RealMetadata, false)
    }

    fn ptrace_exit(&mut self) -> i32 {
        // translate_ptrace_exit(): the ptracer's registers and memory are
        // this stage's, its ptracee is reached with real ptrace(2) calls.
        crate::ptrace_ctx::translate_ptrace_exit(
            &mut *self.regs,
            &mut *self.tracee,
            self.pid,
            crate::runtime::HOST_ARCH,
            &mut *self.chain,
        )
    }

    fn wait_exit(&mut self) -> i32 {
        // translate_wait_exit(): only reached when the wait is emulated.
        crate::ptrace_ctx::translate_wait_exit(
            &mut *self.regs,
            &mut *self.tracee,
            self.pid,
            crate::runtime::HOST_ARCH,
            &mut *self.chain,
        )
    }

    fn waits_in_proot(&self) -> bool {
        self.tracee.waits_in(self.pid) == tracee_registry_rs::WAITS_IN_PROOT
    }

    fn setrlimit_exit(&mut self, is_prlimit64: bool) -> i32 {
        // The resource and the address of the new limit are the ORIGINAL
        // registers: prlimit64's are SYSARG_2 and SYSARG_3, setrlimit's
        // SYSARG_1 and SYSARG_2.
        let (sysarg, next) = if is_prlimit64 {
            (Reg::Arg2, Reg::Arg3)
        } else {
            (Reg::Arg1, Reg::Arg2)
        };
        let resource = self.regs.peek(true, sysarg);
        let address = self.regs.peek(true, next);
        rlimit_rs::translate_setrlimit_exit(
            &mut StackLimitOn(self),
            is_prlimit64,
            resource,
            address,
        )
    }

    fn restart_enosys_syscall(&mut self) {
        // Restart the syscall as the tracee asked it: the ORIGINAL number.
        let original = self.regs.peek(true, Reg::Num);
        self.regs.poke(Reg::Num, original);
    }

    fn prctl_exit(&mut self) {
        /// `PR_SET_NO_NEW_PRIVS`.
        const PR_SET_NO_NEW_PRIVS: u64 = 38;
        /// `PR_GET_AUXV` ("AUXV").
        const PR_GET_AUXV: u64 = 0x4155_5856;

        let option = self.regs.peek(true, Reg::Arg1);
        if option == PR_SET_NO_NEW_PRIVS {
            // A successful call implies arg2 == 1, the only value the
            // kernel accepts.  Only the guest's own calls count: PRoot
            // sets the real flag before the initial execve.
            if self.exec.seen_execve && self.syscall_result() == 0 {
                self.exec.no_new_privs = true;
            }
            return;
        }
        if option != PR_GET_AUXV {
            return;
        }
        // Error or no execfn to fix: nothing to do.
        let result = self.syscall_result();
        if result < 0 || self.exec.execfn_addr == 0 {
            return;
        }
        // If the auxv size exceeds the buffer argument, the kernel wrote
        // nothing.
        let buf_max = self.regs.peek(true, Reg::Arg3);
        if result as u64 > buf_max {
            return;
        }
        let buf_addr = self.regs.peek(true, Reg::Arg2);
        self.patch_execfn(buf_addr, result as u64);
    }

    fn open_exit(&mut self, sysnum: i32) {
        let result = self.syscall_result();
        // See translate_open_path(): remember the guest path the descriptor
        // was opened through.
        if let Some(guest_path) = self.fs.opened_guest_path.take()
            && result >= 0
        {
            self.fs
                .remember_fd_path(self.pid, result as i32, &guest_path);
        }
        if result < 0 {
            return;
        }
        if self.exec.execfn_addr == 0 {
            return;
        }
        // Track /proc/self/auxv opens so read() results can be patched:
        // needed on kernels < 6.4 where prctl(PR_GET_AUXV) is absent and
        // callers read /proc/self/auxv directly.
        let path_reg = if sysnum == sysnum_rs::sysnum::Sysnum::open as i32 {
            Reg::Arg1
        } else {
            Reg::Arg2
        };
        let address = self.regs.peek(true, path_reg);
        let mut path = vec![0u8; b"/proc/self/auxv".len()];
        if mem_rs::read_string(&self.memory(), address, &mut path).is_err() {
            return;
        }
        let path = &path[..path
            .iter()
            .position(|&byte| byte == 0)
            .unwrap_or(path.len())];
        if path != b"/proc/self/auxv" {
            return;
        }
        self.exec.auxv_fd = Some(result as i32);
        self.tracee.set_sysexit_pending(true);
        self.tracee.set_restart_how(syscall_rs::PTRACE_SYSCALL);
    }

    fn read_exit(&mut self) {
        let Some(auxv_fd) = self.exec.auxv_fd else {
            return;
        };
        if self.exec.execfn_addr == 0 {
            return;
        }
        let result = self.syscall_result();
        if result <= 0 {
            return;
        }
        // The tracee's fd argument, from the ORIGINAL registers.
        if self.regs.peek(true, Reg::Arg1) as i32 != auxv_fd {
            return;
        }
        // close(2) is seen only when it happens to stop: this number may
        // refer to another file by now.  The kernel reports
        // "/proc/<PID>/auxv" for "/proc/self/auxv".
        {
            let mut link = Vec::new();
            let host = self.fs.host(self.pid);
            if path_string_rs::FdPathHost::readlink_proc_pid_fd(&host, self.pid, auxv_fd, &mut link)
                .is_err()
                || !link.starts_with(b"/proc/")
                || !link.ends_with(b"/auxv")
            {
                self.exec.auxv_fd = None;
                return;
            }
        }
        let buf_addr = self.regs.peek(true, Reg::Arg2);
        self.patch_execfn(buf_addr, result as u64);
        // Stay in PTRACE_SYSCALL mode to intercept the next read(2) or
        // close(2) of auxv_fd.
        self.tracee.set_sysexit_pending(true);
        self.tracee.set_restart_how(syscall_rs::PTRACE_SYSCALL);
    }

    fn socket_exit(&mut self, sysnum: i32) -> i32 {
        use sysnum_rs::sysnum::Sysnum;
        let result = self.syscall_result() as i32;
        // The C's netlink bookkeeping of the socket family case: record a
        // new socket, finish a pending connect, ack a namespace reply.
        let netlink_result = self.netlink_socket_exit(sysnum, result);
        // The socket was bound to a temporary path, see prepare_long_bind().
        if (sysnum == Sysnum::bind as i32 || sysnum == Sysnum::connect as i32)
            && self.sockets.pending_bind().is_some()
        {
            let mut memory = SocketMemory {
                pid: self.pid,
                fs: &mut *self.fs,
                regs: &mut *self.regs,
                tracee: &mut *self.tracee,
                arch: crate::runtime::HOST_ARCH,
            };
            return self.sockets.finish_socket_bind(&mut memory, result);
        }
        netlink_result
    }

    fn translate_socketcall_exit(&mut self, sock_addr: u64, size_addr: u64, max_size: u64) -> i32 {
        let mut memory = SocketMemory {
            pid: self.pid,
            fs: &mut *self.fs,
            regs: &mut *self.regs,
            tracee: &mut *self.tracee,
            arch: crate::runtime::HOST_ARCH,
        };
        self.sockets
            .translate_socketcall_exit(&mut memory, sock_addr, size_addr, max_size)
    }

    fn chroot_exit(&mut self) -> i32 {
        let result = self.syscall_result() as i32;
        // The kernel made chroot("/") instead, to tell whether the tracee
        // may make chroot(2): see the enter stage.
        if result != 0 && result != -libc::EPERM {
            return result;
        }
        let address = self.regs.peek(true, Reg::Arg1);
        let path = match self.read_path(address) {
            Ok(path) => path,
            Err(status) => return status,
        };
        match self.fs.apply_chroot(&path, result == 0) {
            Ok(()) => 0,
            Err(status) => status,
        }
    }

    fn is_abi2(&self) -> bool {
        self.regs.abi() == abi_rs::Abi::Abi2
    }

    fn status(&self) -> i32 {
        self.tracee.status()
    }
}

/// The stack-limit decision over this stage: the tracee's memory and
/// PRoot's own limits.
struct StackLimitOn<'a, 'b>(&'a mut ExitStage<'b>);

impl rlimit_rs::StackLimit for StackLimitOn<'_, '_> {
    fn peek_uint64(&mut self, address: u64) -> Result<u64, i32> {
        let memory = self.0.memory();
        mem_rs::peek_word(&memory, address)
    }

    fn peek_word(&mut self, address: u64) -> Result<u64, i32> {
        let memory = self.0.memory();
        mem_rs::peek_word(&memory, address)
    }

    fn is_32on64_mode(&self) -> bool {
        self.0.regs.is_32on64_mode()
    }

    fn prlimit64(
        &mut self,
        new_limit: Option<rlimit_rs::RLimit>,
        old: Option<&mut rlimit_rs::RLimit>,
    ) -> Result<(), i32> {
        let new = new_limit.map(|limit| libc::rlimit64 {
            rlim_cur: limit.rlim_cur,
            rlim_max: limit.rlim_max,
        });
        let mut old_limit = libc::rlimit64 {
            rlim_cur: 0,
            rlim_max: 0,
        };
        // SAFETY: prlimit64 reads the new limit and writes the old one
        // through pointers that outlive the call.
        let status = unsafe {
            libc::prlimit64(
                0,
                libc::RLIMIT_STACK,
                new.as_ref().map_or(std::ptr::null(), |limit| limit),
                if old.is_some() {
                    &mut old_limit
                } else {
                    std::ptr::null_mut()
                },
            )
        };
        if status < 0 {
            return Err(-std::io::Error::last_os_error().raw_os_error().unwrap_or(1));
        }
        if let Some(old) = old {
            *old = rlimit_rs::RLimit {
                rlim_cur: old_limit.rlim_cur,
                rlim_max: old_limit.rlim_max,
            };
        }
        Ok(())
    }

    fn verbose(&self, message: &str) {
        let mut error = std::io::stderr();
        let _ =
            std::io::Write::write_fmt(&mut error, format_args!("proot info: vpid 1: {message}\n"));
    }
}

/// The register names of the execve exit, in the syscall bank's names:
/// `None` for the x86-only ones.  On arm64 the C's offset table aliases
/// them to the first register (`RTLD_FINI` is x0 at program startup).
fn execve_bank_reg(reg: reg_rs::Reg) -> Option<Reg> {
    match reg {
        reg_rs::Reg::Num => Some(Reg::Num),
        reg_rs::Reg::Arg1 => Some(Reg::Arg1),
        reg_rs::Reg::Arg2 => Some(Reg::Arg2),
        reg_rs::Reg::Arg3 => Some(Reg::Arg3),
        reg_rs::Reg::Arg4 => Some(Reg::Arg4),
        reg_rs::Reg::Arg5 => Some(Reg::Arg5),
        reg_rs::Reg::Arg6 => Some(Reg::Arg6),
        reg_rs::Reg::Result => Some(Reg::Result),
        reg_rs::Reg::StackPointer => Some(Reg::StackPointer),
        reg_rs::Reg::InstrPointer => Some(Reg::InstructionPointer),
        reg_rs::Reg::RtldFini | reg_rs::Reg::StateFlags | reg_rs::Reg::UserArg1 => None,
    }
}

impl execve_exit_rs::ExecveExitRegs for ExitStage<'_> {
    fn peek(&mut self, version: reg_rs::RegVersion, reg: reg_rs::Reg) -> u64 {
        match execve_bank_reg(reg) {
            Some(reg) => self.regs.peek(version == reg_rs::RegVersion::Original, reg),
            // The C would alias it to the first register: read 0 rather
            // than a wrong register.
            None => 0,
        }
    }

    fn poke(&mut self, reg: reg_rs::Reg, value: u64) -> bool {
        match execve_bank_reg(reg) {
            Some(reg) => {
                self.regs.poke(reg, value);
                true
            }
            None => false,
        }
    }

    fn set_sysnum(&mut self, num: i32) {
        self.regs.set_sysnum(num);
    }

    fn save_current_regs_as_original(&mut self) {
        // The C's save_current_regs(ORIGINAL) followed by
        // _regs_were_changed = true (execve/exit.c): the poked registers
        // must still be pushed.
        self.regs.save_current(true);
        self.regs.mark_changed();
    }
}

impl ExecveExitTracee for ExitStage<'_> {
    fn regs(&mut self) -> &mut dyn execve_exit_rs::ExecveExitRegs {
        self
    }

    fn skip_proot_loader(&self) -> bool {
        self.exec.skip_proot_loader
    }

    fn set_restore_original_regs(&mut self, value: bool) {
        self.tracee.set_restore_original_regs(value);
    }

    fn set_seen_execve(&mut self, value: bool) {
        self.exec.seen_execve = value;
    }

    fn is_notification_ptraced_load_done(&self) -> bool {
        crate::ptrace_ctx::is_notification_ptraced_load_done(&*self.tracee, &*self.regs, self.pid)
    }

    fn pid(&self) -> i32 {
        self.pid
    }

    fn ptracer_has_trace_exec(&self) -> bool {
        crate::ptrace_ctx::ptracer_has_trace_exec(&*self.tracee, self.pid)
    }

    fn kill_trap(&mut self) {
        // SAFETY: kill(2) on our own tracee has no memory contract.
        unsafe {
            libc::kill(self.pid, libc::SIGTRAP);
        }
    }

    fn bind_proc_pid_auxv(&mut self) -> Option<()> {
        // bind_proc_pid_auxv(ptracee): the guest's /proc/<pid>/auxv reads the
        // auxiliary vectors of the new program from a temporary file.
        let memory = self.memory();
        let stack_pointer = self.regs.peek(false, Reg::StackPointer);
        let vectors_address =
            auxv_rs::port::get_elf_aux_vectors_address(&memory, stack_pointer).ok()?;
        if vectors_address == 0 {
            return None;
        }
        let vectors = auxv_rs::port::fetch_elf_aux_vectors(&memory, vectors_address).ok()?;

        let guest_path = format!("/proc/{}/auxv", self.pid).into_bytes();
        // Remove the binding to this path, if any: it holds the auxiliary
        // vectors of the previous execve(2).
        let previous = {
            let bindings = self.fs.bindings.borrow();
            bindings
                .get_binding(binding_rs::Side::Guest, &guest_path)
                .filter(|found| bindings.binding_at(found.binding).guest.path == guest_path)
        };
        if let Some(found) = previous {
            self.fs.bindings.borrow_mut().free_binding(found.binding);
        }

        let entry = path_temp_rs::create_temp_file("auxv").ok()?;
        {
            use std::os::unix::ffi::OsStrExt;
            let path = entry.path().as_os_str().as_bytes();
            let word_size = self.regs.sizeof_word();
            if auxv_rs::port::fill_file_with_auxv(path, &vectors, word_size) < 0 {
                return None;
            }
            self.fs
                .bindings
                .borrow_mut()
                .insort_binding3(path, &guest_path);
        }
        // The file lives with the binding.
        self.fs.auxv_files.borrow_mut().push(entry);
        Some(())
    }

    fn forget_fd_paths(&mut self) {
        self.fs.fd_paths.borrow_mut().forget(self.pid, -1);
    }

    fn unshare_netlink_fds_after_execve(&mut self) {
        // The kernel unshared the descriptor table at execve(2) and closed
        // the close-on-exec descriptors without a close(2) PRoot could see.
        self.netlink_unshare_after_execve();
    }

    fn commit_new_exe(&mut self) {
        if let Some(new_exe) = self.exec.new_exe.clone() {
            self.fs.set_exe(self.pid, &new_exe);
        }
    }

    fn reset_heap(&mut self) {
        // A new process has no heap (the C zeroes it).
        self.heap.tracee.heap = heap_rs::Heap::default();
        self.exec.heap_disabled = false;
    }

    fn mem_prepare_after_execve(&mut self) {
        // Only the pokedata workaround of 32-bit kernels needs it.
    }

    fn transfer_load_script(&mut self) -> i32 {
        let Some(execve_enter_rs::EnterLoadInfo::Loaded(load_info)) = self.exec.load_info.clone()
        else {
            return 0;
        };
        let stack_pointer = self.regs.peek(false, Reg::StackPointer);
        // The C: execfn_addr = peek_word(stack_pointer + sizeof_word), the
        // argv[0] pointer the kernel's AT_EXECFN does not have.
        self.exec.execfn_addr = self
            .peek_word(stack_pointer + self.regs.sizeof_word() as u64)
            .unwrap_or(0);
        let params = load_script_transfer_rs::TransferParams {
            stack_pointer,
            word_size: self.regs.sizeof_word() as u64,
            // tracee->as_ptracee.ptracer != NULL: another proot traces this
            // tracee, so it starts the guest with execve (START_TRACED)
            // instead of branching, and that outer proot handles the exec.
            is_ptraced: self.tracee.ptracer_of(self.pid).is_some(),
            page_size: {
                // SAFETY: sysconf(_SC_PAGE_SIZE) reads a constant.
                let size = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
                if size > 0 { size as u64 } else { 4096 }
            },
        };
        match load_script_transfer_rs::transfer_load_script(self, &load_info, params) {
            Ok(_) => 0,
            Err(status) => status,
        }
    }
}

impl load_script_transfer_rs::TraceeMemory for ExitStage<'_> {
    fn poke_stack_pointer(&mut self, value: u64) {
        self.regs.poke(Reg::StackPointer, value);
    }

    fn poke_userarg1(&mut self, value: u64) {
        // USERARG_1 is SYSARG_1 (the first register) on every product ABI.
        self.regs.poke(Reg::Arg1, value);
    }

    fn write_data(&mut self, address: u64, data: &[u8]) -> Result<(), i32> {
        let memory = self.memory();
        mem_rs::write_data(&memory, address, data)
    }

    fn keep_current_registers(&mut self) {
        // save_current_regs(ORIGINAL) then _regs_were_changed = true, as the
        // C's transfer_load_script(): the poked stack pointer and USERARG_1
        // must still reach the tracee.
        self.regs.save_current(true);
        self.regs.mark_changed();
    }
}

/// Drive the ported exit stage over `stage`.
pub fn translate(stage: &mut ExitStage<'_>) {
    translate_syscall_exit(stage);
}

#[cfg(test)]
mod tests {
    use super::*;
    use auxv_rs::port::ElfAuxVector;

    fn vector(r#type: u64, value: u64) -> ElfAuxVector {
        ElfAuxVector { r#type, value }
    }

    fn config(actual_release: i32, hwcap: u64) -> kompat_rs::KompatConfig {
        kompat_rs::KompatConfig {
            actual_release,
            virtual_release: kompat_rs::kernel_version(4, 19, 0),
            utsname: kompat_rs::Utsname::default(),
            hwcap,
        }
    }

    /// AT_SYSINFO* become AT_IGNORE and AT_HWCAP takes the virtual value.
    #[test]
    fn the_aux_vectors_are_adjusted() {
        let mut vectors = [
            vector(AT_HWCAP, 1),
            vector(AT_SYSINFO_EHDR, 0x400000),
            vector(AT_SYSINFO, 7),
            vector(auxv_rs::port::AT_NULL, 0),
        ];
        let end = adjust_vectors(&mut vectors, &config(6 * 65536 + 1, 0x1234));
        assert!(!end);
        assert_eq!(vectors[0], vector(AT_HWCAP, 0x1234));
        assert_eq!(vectors[1], vector(AT_IGNORE, 0));
        assert_eq!(vectors[2], vector(AT_IGNORE, 0));
    }

    /// The kernel's HWCAP stays when the config has none (-1).
    #[test]
    fn the_hwcap_stays_without_an_override() {
        let mut vectors = [vector(AT_HWCAP, 7), vector(auxv_rs::port::AT_NULL, 0)];
        adjust_vectors(&mut vectors, &config(6 * 65536 + 1, u64::MAX));
        assert_eq!(vectors[0], vector(AT_HWCAP, 7));
    }

    /// An existing AT_RANDOM in non-forced mode stops the edits there, so no
    /// second AT_RANDOM is added.
    #[test]
    fn an_existing_at_random_stops_in_non_forced_mode() {
        let mut vectors = [
            vector(AT_RANDOM, 0x1000),
            vector(AT_SYSINFO_EHDR, 0x400000),
            vector(auxv_rs::port::AT_NULL, 0),
        ];
        let end = adjust_vectors(&mut vectors, &config(6 * 65536 + 1, u64::MAX));
        assert!(end);
        // The vectors after AT_RANDOM were not visited, as the C's goto end.
        assert_eq!(vectors[1], vector(AT_SYSINFO_EHDR, 0x400000));
    }

    /// In forced mode (actual release 0) the AT_RANDOM does not stop it.
    #[test]
    fn at_random_does_not_stop_in_forced_mode() {
        let mut vectors = [
            vector(AT_RANDOM, 0x1000),
            vector(AT_SYSINFO_EHDR, 0x400000),
            vector(auxv_rs::port::AT_NULL, 0),
        ];
        let end = adjust_vectors(&mut vectors, &config(0, u64::MAX));
        assert!(!end);
        assert_eq!(vectors[1], vector(AT_IGNORE, 0));
    }
}
