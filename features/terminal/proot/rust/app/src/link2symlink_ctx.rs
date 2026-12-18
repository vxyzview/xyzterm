//! The link2symlink extension (-l) in the Rust runtime: the per-tracee
//! configuration (the C's `Link2SymlinkConfig`), the process-wide state (the
//! C statics), and the adapter that lends one syscall stage to its handlers.
//!
//! The extension works on `Tracee *` in the C; here the stage is
//! [`Link2SymlinkStage`], and the path events of the canonicalization reach
//! the configuration through [`Link2SymlinkFs`], which each `GuestFs` holds.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use extension_rs::{ExtensionEvent, ExtensionRegistry, HostPathAccess};
use link2symlink_rs::callback::{self, Config, State, SyscallTracee};
use reg_rs::{Reg, RegVersion};
use syscall_rs::{SyscallRegs, TraceeState};
use sysnum_rs::sysnum::Sysnum;

/// What one tracee's path events reach: its configuration and the
/// process-wide state, shared with the runtime's [`Link2SymlinkState`].
#[derive(Clone)]
pub struct Link2SymlinkFs {
    /// The C's `extension->config`.
    pub config: Rc<RefCell<Config>>,
    /// The C's statics of `link2symlink.c`.
    pub state: Rc<RefCell<State>>,
    /// The f2fs case-insensitivity workaround, probed at the first translated
    /// path (the C's statics in `should_skip_file_access_due_to_f2fs_bug()`),
    /// shared by every tracee.
    pub f2fs: Rc<RefCell<Option<f2fs_bug_rs::F2fsWorkaround>>>,
}

impl Link2SymlinkFs {
    /// The GUEST_PATH event: a guest path is about to be canonicalized.
    pub fn guest_path(&self, _result: &mut String, _user_path: &str) -> i32 {
        callback::guest_path(&mut self.config.borrow_mut(), &mut self.state.borrow_mut());
        0
    }

    /// The HOST_PATH event: a canonicalized host path is being accessed.
    pub fn host_path(&self, host_path: &str, access: &HostPathAccess) -> i32 {
        // S_ISLNK(access.lstat->st_mode), when lstat(2) succeeded.
        let lstat_is_symlink = access.mode.map(|mode| mode & 0o170000 == 0o120000);
        callback::host_path(
            &mut self.state.borrow_mut(),
            host_path.as_bytes(),
            access.is_final,
            lstat_is_symlink,
        );
        0
    }

    /// The SYMLINK_DEREFERENCED event: the link's content may be repaired in
    /// place.
    pub fn symlink_dereferenced(&self, host_path: &str, content: &mut String) -> i32 {
        let mut bytes = content.as_bytes().to_vec();
        callback::symlink_dereferenced(
            &mut self.config.borrow_mut(),
            &mut self.state.borrow_mut(),
            host_path.as_bytes(),
            &mut bytes,
        );
        *content = String::from_utf8_lossy(&bytes).into_owned();
        0
    }

    /// `should_skip_file_access_due_to_f2fs_bug(tracee, path)`: the f2fs
    /// case-insensitivity workaround, probed once (the C's statics).
    fn skip_due_to_f2fs_bug(&self, path: &[u8], sysnum: Sysnum) -> bool {
        // The C checks the sysnum before calling the workaround: these
        // syscalls manipulate the chain names themselves.
        if matches!(
            sysnum,
            Sysnum::unlink
                | Sysnum::unlinkat
                | Sysnum::link
                | Sysnum::linkat
                | Sysnum::rename
                | Sysnum::renameat
                | Sysnum::renameat2
        ) {
            return false;
        }
        let mut f2fs = self.f2fs.borrow_mut();
        let workaround = f2fs.get_or_insert_with(|| {
            let base = path_temp_rs::get_temp_directory();
            f2fs_bug_rs::F2fsWorkaround::detect(&base).0
        });
        if !workaround.is_enabled() {
            return false;
        }
        use std::os::unix::ffi::OsStrExt;
        f2fs_bug_rs::should_skip_file_access_due_to_f2fs_bug(
            workaround,
            std::path::Path::new(std::ffi::OsStr::from_bytes(path)),
        )
    }

    /// The TRANSLATED_PATH event: the path is rewritten in place when it is
    /// a faked hard link.
    pub fn translated_path(&self, path: &mut String) -> i32 {
        let mut config = self.config.borrow_mut();
        let sysnum = Sysnum::from_number(config.current_sysnum).unwrap_or(Sysnum::void);
        let skip_due_to_f2fs_bug = self.skip_due_to_f2fs_bug(path.as_bytes(), sysnum);
        let translated = callback::translated_path(
            &mut config,
            &mut self.state.borrow_mut(),
            path.as_bytes(),
            sysnum,
            skip_due_to_f2fs_bug,
        );
        *path = String::from_utf8_lossy(&translated.path).into_owned();
        if let Some(pending) = translated.pending_link {
            config.pending_link = pending;
        }
        0
    }
}

/// The link2symlink extension of the runtime: one configuration per tracee
/// (the C's per-tracee `Extension`) over the process-wide statics.
#[derive(Default)]
pub struct Link2SymlinkState {
    /// The configuration of each tracee, by pid.
    pub configs: HashMap<i32, Link2SymlinkFs>,
    /// The C's statics, shared by every tracee.
    pub state: Rc<RefCell<State>>,
    /// The f2fs workaround, shared like the other statics.
    f2fs: Rc<RefCell<Option<f2fs_bug_rs::F2fsWorkaround>>>,
}

impl Link2SymlinkState {
    /// The extension's INITIALIZATION for `pid`: a fresh configuration, also
    /// held by the tracee's name-space for its path events.
    pub fn initialize(&mut self, pid: i32, fs: &mut crate::guest_fs::GuestFs) {
        let handle = Link2SymlinkFs {
            config: Rc::new(RefCell::new(Config::default())),
            state: Rc::clone(&self.state),
            f2fs: Rc::clone(&self.f2fs),
        };
        fs.link2symlink = Some(handle.clone());
        self.configs.insert(pid, handle);
    }

    /// The C's INHERIT_CHILD (returns 0): the child gets a fresh
    /// configuration, the process-wide statics stay shared.
    pub fn inherit(&mut self, child: i32, fs: &mut crate::guest_fs::GuestFs) {
        if self.configs.contains_key(&child) {
            return;
        }
        let handle = Link2SymlinkFs {
            config: Rc::new(RefCell::new(Config::default())),
            state: Rc::clone(&self.state),
            f2fs: Rc::clone(&self.f2fs),
        };
        fs.link2symlink = Some(handle.clone());
        self.configs.insert(child, handle);
    }

    /// TALLOC_FREE(extension): the tracee's configuration goes away.
    pub fn forget(&mut self, pid: i32) {
        self.configs.remove(&pid);
    }

    /// The extension list follows the tracee to its new pid.
    pub fn rename(&mut self, from: i32, to: i32) {
        if let Some(handle) = self.configs.remove(&from) {
            self.configs.insert(to, handle);
        }
    }

    /// Runs the SYSCALL_ENTER_START event on `pid`'s configuration, if the
    /// extension is attached: the sysnum is kept for the path events.
    pub fn enter_start(&mut self, pid: i32, sysnum: i32) {
        if let Some(handle) = self.configs.get(&pid) {
            let mut config = handle.config.borrow_mut();
            config.current_sysnum = sysnum;
            callback::syscall_enter_start(&mut config);
        }
    }
}

/// The C's `Tracee *` for one link2symlink syscall event.
pub struct Link2SymlinkStage<'a> {
    /// The register banks.
    pub regs: &'a mut dyn SyscallRegs,
    /// The tracee fields (`restart_how`, `sysexit_pending`, ...).
    pub tracee: &'a mut dyn TraceeState,
    /// `tracee->chain`.
    pub chain: &'a mut chain_rs::Chain,
    /// `tracee->extensions`, for the LINK2SYMLINK_* notifications.
    pub extensions: &'a mut ExtensionRegistry,
    /// `tracee->pid`.
    pub pid: i32,
    /// `tracee->verbose`.
    pub verbose: i32,
}

/// The register both sides name: the link2symlink handlers use the C's
/// `SYSARG_*` and `SYSARG_RESULT` only.
fn stage_reg(reg: Reg) -> Option<syscall_rs::Reg> {
    match reg {
        Reg::Num => Some(syscall_rs::Reg::Num),
        Reg::Arg1 => Some(syscall_rs::Reg::Arg1),
        Reg::Arg2 => Some(syscall_rs::Reg::Arg2),
        Reg::Arg3 => Some(syscall_rs::Reg::Arg3),
        Reg::Arg4 => Some(syscall_rs::Reg::Arg4),
        Reg::Arg5 => Some(syscall_rs::Reg::Arg5),
        Reg::Arg6 => Some(syscall_rs::Reg::Arg6),
        Reg::Result => Some(syscall_rs::Reg::Result),
        Reg::StackPointer => Some(syscall_rs::Reg::StackPointer),
        Reg::InstrPointer => Some(syscall_rs::Reg::InstructionPointer),
        // Not modelled by the syscall stage; link2symlink never reads them.
        Reg::RtldFini | Reg::StateFlags | Reg::UserArg1 => None,
    }
}

impl SyscallTracee for Link2SymlinkStage<'_> {
    fn peek_reg(&mut self, version: RegVersion, reg: Reg) -> u64 {
        let Some(reg) = stage_reg(reg) else {
            return 0;
        };
        match version {
            RegVersion::Original => self.regs.peek(true, reg),
            RegVersion::Current => self.regs.peek(false, reg),
            RegVersion::Modified => self.regs.peek_modified(reg),
            // Only the seccomp rewrite saves this bank; link2symlink never
            // asks for it.
            RegVersion::OriginalSeccompRewrite => self.regs.peek(true, reg),
        }
    }

    fn poke_reg(&mut self, reg: Reg, value: u64) {
        if let Some(reg) = stage_reg(reg) {
            self.regs.poke(reg, value);
        }
    }

    fn get_sysnum(&mut self, version: RegVersion) -> i32 {
        match version {
            RegVersion::Original => self.regs.original_sysnum(),
            RegVersion::Current => self.regs.current_sysnum(),
            RegVersion::Modified => self.regs.peek_modified(syscall_rs::Reg::Num) as i32,
            RegVersion::OriginalSeccompRewrite => self.regs.original_sysnum(),
        }
    }

    fn set_sysnum_void(&mut self) {
        self.regs.set_sysnum(syscall_rs::PR_VOID);
    }

    fn read_string(&mut self, address: u64, max: usize) -> Result<Vec<u8>, i32> {
        let memory = crate::tracee_mem::LiveMemory::new(self.pid, self.regs.is_32on64_mode());
        let mut buffer = vec![0u8; max];
        let length = mem_rs::read_string(&memory, address, &mut buffer)?;
        buffer.truncate(length);
        Ok(buffer)
    }

    fn read_path(&mut self, address: u64) -> Result<Vec<u8>, i32> {
        let memory = crate::tracee_mem::LiveMemory::new(self.pid, self.regs.is_32on64_mode());
        let mut buffer = vec![0u8; 4096];
        let length = mem_rs::read_path(&memory, address, &mut buffer)?;
        // read_path counts the terminator; a path argument does not hold it.
        buffer.truncate(length.saturating_sub(1));
        Ok(buffer)
    }

    fn read_data(&mut self, address: u64, size: usize) -> Result<Vec<u8>, i32> {
        let memory = crate::tracee_mem::LiveMemory::new(self.pid, self.regs.is_32on64_mode());
        let mut data = vec![0u8; size];
        mem_rs::read_data(&memory, address, &mut data)?;
        Ok(data)
    }

    fn write_data(&mut self, address: u64, data: &[u8]) -> Result<(), i32> {
        let memory = crate::tracee_mem::LiveMemory::new(self.pid, self.regs.is_32on64_mode());
        mem_rs::write_data(&memory, address, data)
    }

    fn pid(&self) -> i32 {
        self.pid
    }

    fn is_32on64_mode(&self) -> bool {
        self.regs.is_32on64_mode()
    }

    fn verbose(&mut self, level: i32, message: &str) {
        if self.verbose >= level {
            eprintln!("proot info: vpid 1: {message}");
        }
    }

    fn has_chained_syscalls(&mut self) -> bool {
        crate::chain_bridge::has_chained_syscalls(self.chain)
    }

    fn register_chained_syscall(&mut self, sysnum: i32, args: [u64; 6]) -> i32 {
        crate::chain_bridge::register_chained_syscall(self.chain, sysnum, args);
        0
    }

    fn restart_to_sysexit(&mut self) {
        self.tracee.set_sysexit_pending(true);
        self.tracee.set_restart_how(syscall_rs::PTRACE_SYSCALL);
    }

    fn notify_rename(&mut self, from: &[u8], to: &[u8]) -> i32 {
        let pid = self.pid;
        let Some(extensions) = self.extensions.get(pid, false) else {
            return 0;
        };
        let from = extensions.intern_string(&String::from_utf8_lossy(from));
        let to = extensions.intern_string(&String::from_utf8_lossy(to));
        extensions.notify(ExtensionEvent::Link2symlinkRename, from, to)
    }

    fn notify_unlink(&mut self, path: &[u8]) -> i32 {
        let pid = self.pid;
        let Some(extensions) = self.extensions.get(pid, false) else {
            return 0;
        };
        let path = extensions.intern_string(&String::from_utf8_lossy(path));
        extensions.notify(ExtensionEvent::Link2symlinkUnlink, path, 0)
    }
}
