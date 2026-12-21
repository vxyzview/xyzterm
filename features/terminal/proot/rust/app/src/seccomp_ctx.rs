//! The SIGSYS/seccomp handler (`tracee/seccomp.c`) in the runtime: the
//! driver of `handle_seccomp_event()` over one tracee's registers -
//! including the ORIGINAL_SECCOMP_REWRITE bank - the enter stage's
//! emulations and the extensions' SIGSYS_OCC notification.
//!
//! The common handler itself is ported by `seccomp-rewrite-rs`; this is the
//! [`SeccompRewriteContext`] it runs on, the C's `Tracee`.

use reg_rs::RegVersion;
use seccomp_rewrite_rs as seccomp;
use seccomp_rewrite_rs::{
    ExtensionStatus, PathComparison, SeccompRewriteContext, Statfs64, SysnumNames,
};
use syscall_enter_rs::EnterHost;
use syscall_rs::regs::TraceeRegs;
use syscall_rs::{Reg, SyscallRegs, TraceeState};

use crate::enter_stage::EnterStage;
use crate::exec_state::ExecState;
use crate::guest_fs::GuestFs;
use crate::runtime::ExtensionFlags;

/// The C's `Tracee` for the seccomp handler: the register banks (with the
/// seccomp rewrite one), the tracee state, and the enter stage's emulations.
pub struct SeccompStage<'a, 'b> {
    /// The register banks and their ptrace side.
    pub regs: TraceeRegs<'a>,
    /// The tracee fields (`restart_how`, `restore_original_regs*`, ...).
    pub tracee: &'b mut dyn TraceeState,
    /// `tracee->chain`.
    pub chain: &'b mut chain_rs::Chain,
    /// The guest name-space.
    pub fs: &'b mut GuestFs,
    /// The execve state.
    pub exec: &'b mut ExecState,
    /// The emulated heap.
    pub heap: &'b mut heap_rs::HeapState,
    /// The translated socket paths.
    pub sockets: &'b mut socket_rs::SocketTranslator,
    /// `tracee->extensions`.
    pub extensions: &'b mut extension_rs::ExtensionRegistry,
    /// The fake_id0 configurations.
    pub fake_id0: &'b mut crate::extension_ctx::FakeId0Configs,
    /// The ashmem-memfd states.
    pub ashmem: &'b mut std::collections::HashMap<i32, ashmem_memfd_rs::AshmemMemfdState>,
    /// The sysvipc state of the runtime (--sysvipc).
    pub sysvipc: &'b mut crate::sysvipc_ctx::SysvipcState,
    /// The link2symlink state of the runtime (-l).
    pub link2symlink: &'b mut crate::link2symlink_ctx::Link2SymlinkState,
    /// The netlink emulation state of the runtime.
    pub netlink: &'b mut crate::netlink_ctx::NetlinkState,
    /// The kompat configuration.
    pub kompat: &'b mut Option<kompat_rs::KompatConfig>,
    /// The extension flags.
    pub extension_flags: ExtensionFlags,
    /// `tracee->pid`.
    pub pid: i32,
    /// The architecture.
    pub arch: reg_rs::Arch,
    /// The bindings of every tracee, for `keep_bound_file()`.
    pub all_bindings: &'b [std::rc::Rc<std::cell::RefCell<binding_rs::Bindings>>],
    /// The C's `tmpfs_list` (`path/binding.c`).
    pub tmpfs: &'b mut crate::tmpfs_ctx::TmpfsList,
    /// `tracee->verbose`.
    pub verbose: i32,
    /// The state the C keeps in `struct Tracee` fields for this handler.
    pub state: seccomp::SeccompRewriteState,
}

impl SeccompStage<'_, '_> {
    /// The enter stage over this tracee, for the emulations the seccomp
    /// handler asks for (`apply_emulated_mount()`, `translate_path()`, ...).
    fn enter(&mut self) -> EnterStage<'_> {
        EnterStage {
            fs: self.fs,
            exec: self.exec,
            heap: self.heap,
            sockets: self.sockets,
            extensions: self.extensions,
            fake_id0: self.fake_id0,
            ashmem: self.ashmem,
            sysvipc: self.sysvipc,
            link2symlink: self.link2symlink,
            netlink: self.netlink,
            tracee: self.tracee,
            regs: &mut self.regs,
            chain: self.chain,
            kompat: self.kompat,
            pid: self.pid,
            arch: self.arch,
            all_bindings: self.all_bindings,
            tmpfs: self.tmpfs,
            extension_flags: self.extension_flags,
            verbose: self.verbose,
        }
    }

    /// The extension's SIGSYS_OCC answer as the common handler's status:
    /// fake_id0 first (attached by -0), then the runtime's own extensions (the
    /// C walks one list).
    fn notify_extension_sigsys(&mut self) -> ExtensionStatus {
        // fake_id0 emulates the setuid family and chroot when the outer policy
        // traps them; its status is the C's extension status.
        let status = {
            let mut context = crate::extension_ctx::StageContext {
                regs: &mut self.regs,
                tracee: self.tracee,
                fs: self.fs,
                exec: Some(self.exec),
                configs: self.fake_id0,
                current_config: None,
                pid: self.pid,
                arch: None,
                verbose: self.verbose,
            };
            crate::extension_ctx::dispatch(extension_rs::ExtensionEvent::SigsysOcc, &mut context)
        };
        match status {
            s if s < 0 => return ExtensionStatus::Error(s),
            1 => return ExtensionStatus::Handled,
            2 => return ExtensionStatus::HandledWithResult,
            _ => {}
        }

        if let Some(mut state) = self.ashmem.remove(&self.pid) {
            let status = crate::ashmem_ctx::AshmemStage::run(
                &mut self.regs,
                self.tracee,
                self.pid,
                self.chain,
                &mut state,
                ashmem_memfd_rs::Event::SigsysOcc,
            );
            self.ashmem.insert(self.pid, state);
            match status {
                s if s < 0 => return ExtensionStatus::Error(s),
                1 => return ExtensionStatus::Handled,
                2 => return ExtensionStatus::HandledWithResult,
                _ => {}
            }
        }
        // sysvipc_callback at SIGSYS_OCC: the ipc syscall was blocked by the
        // seccomp filter, the extension answers it (or restarts it).
        let pid = self.pid;
        if self.sysvipc.configs.contains_key(&pid) {
            let status = self.sysvipc.dispatch(
                pid,
                &mut self.regs,
                &mut *self.tracee,
                &mut *self.chain,
                sysvipc_rs::Event::SigsysOcc,
                sysvipc_rs::EventData::default(),
            );
            match status {
                s if s < 0 => return ExtensionStatus::Error(s),
                1 => return ExtensionStatus::Handled,
                2 => return ExtensionStatus::HandledWithResult,
                _ => {}
            }
        }
        ExtensionStatus::Continue
    }
}

/// Maps a seccomp register to the runtime one.
fn sysarg_reg(reg: seccomp::Reg) -> Reg {
    match reg {
        seccomp::Reg::Arg1 => Reg::Arg1,
        seccomp::Reg::Arg2 => Reg::Arg2,
        seccomp::Reg::Arg3 => Reg::Arg3,
        seccomp::Reg::Arg4 => Reg::Arg4,
        seccomp::Reg::Arg5 => Reg::Arg5,
        seccomp::Reg::Arg6 => Reg::Arg6,
        seccomp::Reg::Result => Reg::Result,
    }
}

impl SeccompRewriteContext for SeccompStage<'_, '_> {
    fn current_sysnum(&self) -> i32 {
        self.regs.current_sysnum()
    }

    fn original_sysnum(&self) -> i32 {
        self.regs.original_sysnum()
    }

    fn set_sysnum(&mut self, sysnum: i32) {
        self.regs.set_sysnum(sysnum);
    }

    fn peek_reg(&self, reg: seccomp::Reg) -> u64 {
        self.regs.peek(false, sysarg_reg(reg))
    }

    fn poke_reg(&mut self, reg: seccomp::Reg, value: u64) {
        self.regs.poke(sysarg_reg(reg), value);
    }

    fn sizeof_word(&self) -> usize {
        self.regs.sizeof_word()
    }

    fn poke_word(&mut self, address: u64, value: u64) -> i32 {
        match EnterHost::poke_word(&mut self.enter(), address, value) {
            Ok(()) => 0,
            Err(status) => status,
        }
    }

    fn systrap_size(&self) -> u64 {
        // get_systrap_size(tracee): 2 on an ARM thumb/AArch32 bank.
        self.regs
            .tracee
            .bank(RegVersion::Current)
            .get_systrap_size()
    }

    fn instruction_pointer(&self) -> u64 {
        self.regs.peek(false, Reg::InstructionPointer)
    }

    fn set_instruction_pointer(&mut self, value: u64) {
        self.regs.poke(Reg::InstructionPointer, value);
    }

    fn push_specific_regs(&mut self) {
        let _ = self.regs.push_specific(false);
    }

    fn restore_syscall_number(&mut self) {
        // x86_64: _regs[CURRENT].orig_rax = _regs[CURRENT].rax (the ORIGINAL
        // bank's syscall number from the CURRENT one).
        let current = self
            .regs
            .tracee
            .peek_reg(RegVersion::Current, reg_rs::Reg::Num);
        self.regs.tracee.regs[RegVersion::Original.index()].poke_reg(reg_rs::Reg::Num, current);
    }

    fn save_current_regs(&mut self) {
        self.regs
            .tracee
            .save_current_regs(RegVersion::OriginalSeccompRewrite);
    }

    fn copy_current_to_original_regs(&mut self) {
        self.regs.tracee.regs[RegVersion::Original.index()] =
            self.regs.tracee.regs[RegVersion::Current.index()];
    }

    fn copy_original_to_current_regs(&mut self) {
        self.regs.tracee.regs[RegVersion::Current.index()] =
            self.regs.tracee.regs[RegVersion::Original.index()];
    }

    fn read_data(&mut self, src: u64, data: &mut [u8]) -> i32 {
        let memory = crate::tracee_mem::LiveMemory::new(self.pid, self.regs.is_32on64_mode());
        match mem_rs::read_data(&memory, src, data) {
            Ok(()) => 0,
            Err(status) => status,
        }
    }

    fn write_data(&mut self, dst: u64, data: &[u8]) -> i32 {
        let memory = crate::tracee_mem::LiveMemory::new(self.pid, self.regs.is_32on64_mode());
        match mem_rs::write_data(&memory, dst, data) {
            Ok(()) => 0,
            Err(status) => status,
        }
    }

    fn alloc_mem(&mut self, size: usize) -> u64 {
        crate::tracee_mem::alloc_on_stack(&mut self.regs, self.tracee, self.arch, size)
    }

    fn read_string(&mut self, src: u64, max: usize) -> Result<Vec<u8>, i32> {
        EnterHost::read_string(&mut self.enter(), src, max)
    }

    fn translate_path(
        &mut self,
        dirfd: i32,
        guest_path: &[u8],
        deref_final: bool,
    ) -> Result<Vec<u8>, i32> {
        EnterHost::translate_path(&mut self.enter(), dirfd, guest_path, deref_final)
    }

    fn statfs64(&mut self, path: &[u8]) -> Result<Statfs64, i32> {
        let path = std::ffi::CString::new(path).map_err(|_| -libc::EINVAL)?;
        // SAFETY: statfs writes into the whole struct and path is a valid
        // NUL-terminated string.
        let mut buffer: libc::statfs = unsafe { std::mem::zeroed() };
        // SAFETY: as above.
        if unsafe { libc::statfs(path.as_ptr(), &mut buffer) } < 0 {
            return Err(-std::io::Error::last_os_error().raw_os_error().unwrap_or(1));
        }
        // SAFETY: fsid_t is two 32-bit integers on Linux (glibc, musl and
        // bionic), so its bytes are [u32; 2].
        let f_fsid: [u32; 2] = unsafe { std::mem::transmute_copy(&buffer.f_fsid) };
        // glibc's struct statfs has no public f_flags field (it sits in the
        // private padding); bionic's has one.
        #[cfg(target_os = "android")]
        let f_flags = buffer.f_flags as u64;
        #[cfg(not(target_os = "android"))]
        let f_flags = 0;
        Ok(Statfs64 {
            f_type: buffer.f_type as u64,
            f_bsize: buffer.f_bsize as u64,
            f_blocks: buffer.f_blocks as u64,
            f_bfree: buffer.f_bfree as u64,
            f_bavail: buffer.f_bavail as u64,
            f_files: buffer.f_files as u64,
            f_ffree: buffer.f_ffree as u64,
            f_fsid,
            f_namelen: buffer.f_namelen as u64,
            f_frsize: buffer.f_frsize as u64,
            f_flags,
        })
    }

    fn compare_paths(&self, path1: &[u8], path2: &[u8]) -> PathComparison {
        match path_rs::port::compare_paths(Some(path1), Some(path2)) {
            path_rs::port::Comparison::PathsAreEqual => PathComparison::PathsAreEqual,
            path_rs::port::Comparison::Path1IsPrefix => PathComparison::Path1IsPrefix,
            path_rs::port::Comparison::Path2IsPrefix => PathComparison::Path2IsPrefix,
            path_rs::port::Comparison::PathsAreNotComparable => PathComparison::NotComparable,
        }
    }

    fn getpgid(&mut self) -> i32 {
        // SAFETY: getpgid reads the process table.
        unsafe { libc::getpgid(self.pid) }
    }

    fn time(&mut self) -> i64 {
        // SAFETY: time(NULL) just reads the clock.
        unsafe { libc::time(std::ptr::null_mut()) as i64 }
    }

    fn getresuid(&mut self) -> Option<(u32, u32, u32)> {
        let (mut ruid, mut euid, mut suid) = (0, 0, 0);
        // SAFETY: getresuid writes into the three ids.
        if unsafe { libc::getresuid(&mut ruid, &mut euid, &mut suid) } < 0 {
            return None;
        }
        Some((ruid, euid, suid))
    }

    fn getresgid(&mut self) -> Option<(u32, u32, u32)> {
        let (mut rgid, mut egid, mut sgid) = (0, 0, 0);
        // SAFETY: getresgid writes into the three ids.
        if unsafe { libc::getresgid(&mut rgid, &mut egid, &mut sgid) } < 0 {
            return None;
        }
        Some((rgid, egid, sgid))
    }

    fn resolve_openat2_in_root(&mut self, flags: u64, resolve: u64) -> i32 {
        EnterHost::resolve_openat2_in_root(&mut self.enter(), flags, resolve)
    }

    fn apply_emulated_mount(&mut self) {
        EnterHost::apply_emulated_mount(&mut self.enter());
    }

    fn apply_emulated_pivot_root(&mut self) {
        EnterHost::apply_emulated_pivot_root(&mut self.enter());
    }

    fn apply_emulated_umount(&mut self) {
        EnterHost::apply_emulated_umount(&mut self.enter());
    }

    fn apply_emulated_unshare(&mut self) -> u64 {
        EnterHost::apply_emulated_unshare(&mut self.enter()) as u64
    }

    fn apply_emulated_chroot(&mut self, path: u64, _deref_final: bool) -> u64 {
        // apply_emulated_chroot(tracee, address, permitted = false): the
        // kernel already refused the chroot, so the path is only checked and
        // the call fails with -EPERM as the kernel would.
        let memory = crate::tracee_mem::LiveMemory::new(self.pid, self.regs.is_32on64_mode());
        let mut buffer = vec![0u8; 4096];
        let Ok(length) = mem_rs::read_path(&memory, path, &mut buffer) else {
            return (-2i64) as u64; // -ENOENT
        };
        buffer.truncate(length.saturating_sub(1));
        match self.fs.apply_chroot(&buffer, false) {
            Ok(()) => 0,
            Err(status) => status as u64,
        }
    }

    fn detranslate_ftruncate64(&self) -> u64 {
        sysnum_rs::port::detranslate_sysnum(
            self.regs.abi() as i32,
            sysnum_rs::sysnum::Sysnum::ftruncate64 as i32,
        ) as u64
    }

    fn handle_statx_syscall(&mut self) -> i32 {
        // The enter side has no StatxContext of its own (the exit stage owns
        // it in this port), so the syscall is answered through an adapter
        // over this whole stage.
        let mut adapter = StatxAdapter { stage: self };
        statx_rs::handle_statx_syscall(&mut adapter, &mut crate::exit_stage::RealMetadata, true)
    }
}

/// `statx_rs::StatxContext` over the seccomp stage: its registers, memory
/// and the extensions the statx event reaches.
struct StatxAdapter<'a, 'b, 'c> {
    stage: &'a mut SeccompStage<'b, 'c>,
}

impl statx_rs::StatxContext for StatxAdapter<'_, '_, '_> {
    fn peek_reg(&self, original: bool, arg: statx_rs::RegArg) -> u64 {
        let reg = match arg {
            statx_rs::RegArg::Sysarg1 => Reg::Arg1,
            statx_rs::RegArg::Sysarg2 => Reg::Arg2,
            statx_rs::RegArg::Sysarg3 => Reg::Arg3,
            statx_rs::RegArg::Sysarg4 => Reg::Arg4,
            statx_rs::RegArg::Sysarg5 => Reg::Arg5,
            statx_rs::RegArg::Result => Reg::Result,
        };
        self.stage.regs.peek(original, reg)
    }

    fn read_string(&mut self, src: u64, max: usize) -> Result<Vec<u8>, i32> {
        let memory =
            crate::tracee_mem::LiveMemory::new(self.stage.pid, self.stage.regs.is_32on64_mode());
        let mut buffer = vec![0u8; max];
        let length = mem_rs::read_string(&memory, src, &mut buffer)?;
        buffer.truncate(length);
        Ok(buffer)
    }

    fn read_path(&mut self, src: u64) -> Result<Vec<u8>, i32> {
        let memory =
            crate::tracee_mem::LiveMemory::new(self.stage.pid, self.stage.regs.is_32on64_mode());
        let mut buffer = vec![0u8; 4096];
        let length = mem_rs::read_path(&memory, src, &mut buffer)?;
        buffer.truncate(length.saturating_sub(1));
        Ok(buffer)
    }

    fn translate_path(
        &mut self,
        dirfd: i32,
        guest_path: &[u8],
        deref_final: bool,
    ) -> Result<Vec<u8>, i32> {
        self.stage
            .fs
            .translate_path(self.stage.pid, dirfd, guest_path, deref_final)
    }

    fn readlink_proc_pid_fd(&mut self, fd: i32) -> Result<Vec<u8>, i32> {
        use std::os::unix::ffi::OsStrExt;
        std::fs::read_link(format!("/proc/{}/fd/{fd}", self.stage.pid))
            .map(|path| path.as_os_str().as_bytes().to_vec())
            .map_err(|error| -error.raw_os_error().unwrap_or(1))
    }

    fn tracee_pid(&self) -> i32 {
        self.stage.pid
    }

    fn read_data(&mut self, src: u64, size: usize) -> Result<Vec<u8>, i32> {
        let memory =
            crate::tracee_mem::LiveMemory::new(self.stage.pid, self.stage.regs.is_32on64_mode());
        let mut data = vec![0u8; size];
        mem_rs::read_data(&memory, src, &mut data)?;
        Ok(data)
    }

    fn write_data(&mut self, dst: u64, data: &[u8]) -> Result<(), i32> {
        let memory =
            crate::tracee_mem::LiveMemory::new(self.stage.pid, self.stage.regs.is_32on64_mode());
        mem_rs::write_data(&memory, dst, data)
    }

    fn notify_extensions(&mut self, state: &mut statx_rs::StatxState) -> Result<(), i32> {
        // As the exit stage's statx path: fake_id0 answers the ids from its
        // meta files, then link2symlink reports the count a name carries.
        let stage = &mut *self.stage;
        let status = {
            let mut context = crate::extension_ctx::StageContext {
                regs: &mut stage.regs,
                tracee: stage.tracee,
                fs: stage.fs,
                exec: Some(stage.exec),
                configs: stage.fake_id0,
                current_config: None,
                pid: stage.pid,
                arch: None,
                verbose: stage.verbose,
            };
            crate::extension_ctx::dispatch_statx(state, &mut context)
        };
        if status < 0 {
            return Err(status);
        }
        if let Some(handle) = stage.link2symlink.configs.get(&stage.pid).cloned() {
            link2symlink_rs::callback::statx(&mut handle.state.borrow_mut(), state);
        }
        Ok(())
    }
}

/// `handle_seccomp_event(tracee)`: the driver of `tracee/seccomp.c`.
/// Returns the signal to deliver (0 to swallow it, SIGSYS to deliver).
pub fn handle_seccomp_event(stage: &mut SeccompStage<'_, '_>) -> i32 {
    // Reset status so the next SIGTRAP | 0x80 is a syscall entry.
    stage.tracee.set_status(0);
    // Registers are never restored at this stage: they were not saved.
    stage.tracee.set_restore_original_regs(false);

    // ARM/ARM64: a synthesized sysexit poked SYSARG_RESULT, which aliases
    // SYSARG_1 there; restore the blocked syscall's first argument.
    #[cfg(any(target_arch = "arm", target_arch = "aarch64"))]
    if stage.tracee.restore_sysarg1_after_sigsys()
        && stage.regs.current_sysnum() == stage.regs.original_sysnum()
    {
        let arg1 = stage.regs.peek(true, Reg::Arg1);
        stage.regs.poke(Reg::Arg1, arg1);
    }
    stage.tracee.set_restore_sysarg1_after_sigsys(false);

    // Save the registers so they can be restored at the end of the
    // replaced call.
    stage
        .regs
        .tracee
        .save_current_regs(RegVersion::OriginalSeccompRewrite);

    // x86 uses orig_rax when selecting the syscall; at this point the syscall
    // was rejected and orig_rax was reset to -1.
    #[cfg(target_arch = "x86_64")]
    {
        let current = stage
            .regs
            .tracee
            .peek_reg(RegVersion::Current, reg_rs::Reg::Num);
        stage.regs.tracee.regs[RegVersion::Original.index()].poke_reg(reg_rs::Reg::Num, current);
    }

    let extension_status = stage.notify_extension_sigsys();
    let mut state = core::mem::take(&mut stage.state);
    let signal = seccomp::handle_seccomp_event_common_with_names(
        stage,
        &mut state,
        extension_status,
        cfg!(target_arch = "x86_64"),
        &ProotSysnumNames,
        &rewrite_of,
    );
    stage.state = state;
    signal
}

/// The C switch's PR_* names, in the port's own sysnum numbering.
struct ProotSysnumNames;

impl seccomp::SysnumNames for ProotSysnumNames {
    fn name_of(&self, sysnum: i32) -> Option<&'static str> {
        let name = sysnum_rs::sysnum::Sysnum::from_number(sysnum)?.name();
        // The C's default case answers -ENOSYS: only the switch's syscalls
        // have a name here.
        seccomp::REWRITTEN_SYSCALLS.contains(&name).then_some(name)
    }

    fn value_of(&self, name: &str) -> i32 {
        sysnum_rs::sysnum::ALL
            .iter()
            .find(|sysnum| sysnum.name() == name)
            .copied()
            .unwrap_or(sysnum_rs::sysnum::Sysnum::void) as i32
    }
}

/// The C switch's `set_sysnum` targets; every other case is emulated.
fn rewrite_of(name: &str) -> seccomp::Rewrite {
    let target = match name {
        "open" => Some("openat"),
        "accept" => Some("accept4"),
        "symlink" => Some("symlinkat"),
        "link" => Some("linkat"),
        "chmod" => Some("fchmodat"),
        "chown" | "lchown" | "chown32" | "lchown32" => Some("fchownat"),
        "unlink" | "rmdir" => Some("unlinkat"),
        "send" => Some("sendto"),
        "recv" => Some("recvfrom"),
        "waitpid" => Some("wait4"),
        "stat" | "lstat" => Some("newfstatat"),
        "pipe" => Some("pipe2"),
        "dup2" => Some("dup3"),
        "access" => Some("faccessat"),
        "mkdir" => Some("mkdirat"),
        "rename" => Some("renameat"),
        "epoll_wait" => Some("epoll_pwait"),
        "fork" => Some("clone"),
        _ => None,
    };
    match target {
        Some(target) => seccomp::Rewrite::Restart {
            target: ProotSysnumNames.value_of(target),
        },
        None => seccomp::Rewrite::Emulated,
    }
}

#[cfg(test)]
mod seccomp_rewrite_tests {
    use super::*;

    /// The C switch cases that restart as another syscall.
    const RESTARTS: &[(&str, &str)] = &[
        ("open", "openat"),
        ("accept", "accept4"),
        ("symlink", "symlinkat"),
        ("link", "linkat"),
        ("chmod", "fchmodat"),
        ("chown", "fchownat"),
        ("lchown", "fchownat"),
        ("chown32", "fchownat"),
        ("lchown32", "fchownat"),
        ("unlink", "unlinkat"),
        ("rmdir", "unlinkat"),
        ("send", "sendto"),
        ("recv", "recvfrom"),
        ("waitpid", "wait4"),
        ("stat", "newfstatat"),
        ("lstat", "newfstatat"),
        ("pipe", "pipe2"),
        ("dup2", "dup3"),
        ("access", "faccessat"),
        ("mkdir", "mkdirat"),
        ("rename", "renameat"),
        ("epoll_wait", "epoll_pwait"),
        ("fork", "clone"),
    ];

    #[test]
    fn every_rewritten_syscall_round_trips_through_its_name() {
        for name in seccomp::REWRITTEN_SYSCALLS {
            let number = ProotSysnumNames.value_of(name);
            assert_ne!(number, 0, "{name} has no PR_* number");
            assert_eq!(ProotSysnumNames.name_of(number), Some(*name), "{name}");
        }
    }

    #[test]
    fn a_syscall_the_switch_has_no_case_for_is_unknown() {
        // The C's default answers -ENOSYS: only the switch's names map.
        assert_eq!(
            ProotSysnumNames.name_of(sysnum_rs::sysnum::Sysnum::read as i32),
            None
        );
    }

    #[test]
    fn restart_cases_restart_as_the_c_target() {
        for (name, target) in RESTARTS {
            assert_eq!(
                rewrite_of(name),
                seccomp::Rewrite::Restart {
                    target: ProotSysnumNames.value_of(target)
                },
                "{name} -> {target}"
            );
        }
    }

    #[test]
    fn the_other_switch_cases_are_emulated() {
        for name in [
            "openat2",
            "mount",
            "chroot",
            "statfs",
            "utimes",
            "sendmmsg",
            "select",
            "poll",
            "ftruncate",
            "statx",
            "setgroups",
            "time",
        ] {
            assert_eq!(rewrite_of(name), seccomp::Rewrite::Emulated, "{name}");
        }
    }
}
