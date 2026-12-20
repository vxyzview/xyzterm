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
use crate::tracee_mem::{LiveMemory, SocketMemory, alloc_on_stack};
use binding_rs::Bindings;
use execve_enter_rs::ExecuteeEnterTracee;
use extension_rs::{ExtensionEvent, ExtensionRegistry};
use reg_rs::Arch;
use std::cell::RefCell;
use std::os::unix::ffi::OsStrExt;
use std::rc::Rc;
use syscall_enter_rs::{EnterEvent, EnterHost, translate_syscall_enter};
use syscall_rs::{Reg, SyscallRegs, TraceeState};

/// `PATH_MAX`.
const PATH_MAX: usize = 4096;
/// `O_ACCMODE`, `O_RDONLY`.
const O_ACCMODE: u64 = 3;
const O_RDONLY: u64 = 0;

/// The enter stage of one translation.
pub struct EnterStage<'a> {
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
    /// The event state of the tracee.
    pub tracee: &'a mut dyn TraceeState,
    /// The registers.
    pub regs: &'a mut dyn SyscallRegs,
    /// `tracee->pid`.
    pub pid: i32,
    /// `tracee->chain`, the chained syscalls (kompat reissues some).
    pub chain: &'a mut chain_rs::Chain,
    /// The kompat configuration of this tracee (`None` when -k was not
    /// given, or before its INITIALIZATION).
    pub kompat: &'a mut Option<kompat_rs::KompatConfig>,
    /// The architecture of the tracee, for the stack red zone.
    pub arch: Arch,
    /// The bindings of every tracee (`tracee->fs->bindings`), for
    /// `keep_bound_file()`: the C walks its tracee list, and the name-spaces
    /// share their bindings, so these are the handles cloned out of the
    /// runtime before the current name-space was taken from it.
    pub all_bindings: &'a [Rc<RefCell<Bindings>>],
    /// The C's `tmpfs_list` (`path/binding.c`), whichever the tracee.
    pub tmpfs: &'a mut crate::tmpfs_ctx::TmpfsList,
    /// The extensions of this tracee's list (see [`ExtensionFlags`]).
    pub extension_flags: crate::runtime::ExtensionFlags,
    /// `tracee->verbose`.
    pub verbose: i32,
}

impl EnterStage<'_> {
    fn memory(&self) -> LiveMemory {
        LiveMemory::new(self.pid, self.regs.is_32on64_mode())
    }

    /// `notify_extensions(tracee, TRANSLATED_PATH, path, 0)` for the
    /// mountinfo extension (`extension/mountinfo/mountinfo.c`): an
    /// open(2)/openat(2) of `/proc/<pid>/mountinfo` is redirected to a
    /// synthesized table. The registry's TRANSLATED_PATH event is not wired,
    /// so the extension's callback runs here.
    fn notify_mountinfo(&mut self, path: &mut Vec<u8>) {
        // PROOT_NO_MOUNTINFO skips the extension, as the C's cli.c does.
        static MOUNTINFO: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        if !*MOUNTINFO.get_or_init(|| std::env::var_os("PROOT_NO_MOUNTINFO").is_none()) {
            return;
        }
        let sysnum = self.regs.original_sysnum();
        let name = sysnum_rs::sysnum::Sysnum::from_number(sysnum).map(|sysnum| sysnum.name());
        if !matches!(name, Some("open" | "openat")) {
            return;
        }
        let mut host = MountinfoHost {
            fs: &mut *self.fs,
            pid: self.pid,
            bindings: None,
        };
        mountinfo_rs::check_open_path(&mut host, path, self.pid);
    }

    /// `deref_fd_link(tracee, guest_path, NULL)`: the guest path, rewritten
    /// when it named a descriptor, or `None` when the C's call failed.
    fn deref_fd_link(&mut self, mut guest_path: Vec<u8>) -> Option<Vec<u8>> {
        match self.deref_fd_link_host(&mut guest_path, None) {
            status if status >= 0 => Some(guest_path),
            _ => None,
        }
    }

    /// `deref_fd_link(tracee, guest_path, host_path)`: 1 when `guest_path`
    /// named a descriptor (its guest path and, when given, the host path are
    /// updated), 0 otherwise, -errno on error.
    fn deref_fd_link_host(
        &mut self,
        guest_path: &mut Vec<u8>,
        host_path: Option<&mut Vec<u8>>,
    ) -> i32 {
        use path_string_rs::FdPathHost;

        let fs = std::cell::RefCell::new(&mut *self.fs);
        let pid = self.pid;
        let substitute = |path: &mut Vec<u8>| -> Result<(), i32> {
            fs.borrow_mut()
                .host(pid)
                .substitute_binding_guest(path)
                .map(|_| ())
        };
        let detranslate = |referee: &mut Vec<u8>, link: &[u8]| -> Result<(), i32> {
            fs.borrow_mut()
                .detranslate_path(pid, referee, Some(link))
                .map(|_| ())
        };
        match path_string_rs::deref_fd_link(guest_path, host_path, substitute, detranslate) {
            Ok(status) => status,
            Err(status) => status,
        }
    }

    /// `canonicalize_mount_target(tracee, user_path, guest_path)`: the
    /// canonicalized guest path of a mount(2)-like target, dereferenced when
    /// it names a descriptor.
    fn canonicalize_mount_target(&mut self, user_path: &[u8]) -> Result<Vec<u8>, i32> {
        let mut guest_path = self.fs.guest_canonicalize(self.pid, user_path)?;
        match self.deref_fd_link_host(&mut guest_path, None) {
            status if status >= 0 => Ok(guest_path),
            status => Err(status),
        }
    }

    /// `emulate_mount()`: emulate the mount(2) the tracee made by adding a
    /// binding from the source to the canonicalized target.
    fn emulate_mount(&mut self, src_user: &[u8], target_user: &[u8], fstype: &[u8], flags: u64) {
        // MS_REMOUNT, MS_BIND (linux/mount.h).
        const MS_REMOUNT: u64 = 32;
        const MS_BIND: u64 = 4096;

        if flags & MS_REMOUNT != 0 {
            return;
        }

        let mut tmpfs = false;
        let mut host_path: Vec<u8>;
        if flags & MS_BIND != 0 {
            let Ok(mut guest_path) = self.fs.guest_canonicalize(self.pid, src_user) else {
                return;
            };
            let mut deref_host = Vec::new();
            let status = self.deref_fd_link_host(&mut guest_path, Some(&mut deref_host));
            if status < 0 {
                return;
            }
            if status == 0 {
                match self
                    .fs
                    .translate_path(self.pid, -100 /* AT_FDCWD */, src_user, true)
                {
                    Ok(path) => host_path = path,
                    Err(_) => return,
                }
            } else {
                host_path = deref_host;
            }
        } else if fstype == b"proc" {
            host_path = b"/proc".to_vec();
        } else if fstype == b"sysfs" {
            host_path = b"/sys".to_vec();
        } else if fstype == b"devtmpfs" {
            host_path = b"/dev".to_vec();
        } else if fstype == b"devpts" {
            host_path = b"/dev/pts".to_vec();
        } else if fstype == b"tmpfs" {
            tmpfs = true;
            host_path = Vec::new();
        } else {
            return;
        }

        let Ok(guest_path) = self.canonicalize_mount_target(target_user) else {
            return;
        };

        self.fs.cover_cwd(self.pid, &guest_path);

        if tmpfs {
            // A fresh empty directory stands for the tmpfs, as the C's
            // tmpfs_list keeps it: it lives while a binding leads to it.
            if let Ok(entry) = path_temp_rs::create_temp_directory("proot-tmpfs-") {
                let host = entry.path().as_os_str().as_bytes().to_vec();
                self.tmpfs.insert(host.clone(), entry);
                self.fs.insort_binding3(&host, &guest_path);
            }
            return;
        }

        let chopped = path_string_rs::chop_finality(&String::from_utf8_lossy(&host_path));
        host_path = chopped.into_bytes();

        if self.fs.insort_binding3(&host_path, &guest_path) && (flags & MS_BIND) != 0 {
            self.fs.bind_mount_emulated = true;
        }
    }

    /// `emulate_umount()`: remove the binding the tracee unmounted.
    fn emulate_umount(&mut self, target_user: &[u8]) {
        let Ok(guest_path) = self.canonicalize_mount_target(target_user) else {
            return;
        };

        // Never drop the root binding, but the old root pivot_root(".",
        // ".") stacked over it.
        if guest_path == b"/" {
            self.fs.free_host_only_bindings();
            return;
        }

        let Some(binding) = self.fs.get_guest_binding(&guest_path) else {
            return;
        };
        // Only drop the binding if its guest path is exactly the target;
        // otherwise something the tracee didn't ask to unmount (its
        // containing rootfs, say) would be unbound.
        if self.fs.binding_guest_path(binding) != guest_path {
            return;
        }
        self.fs.free_binding(binding);
    }

    /// `emulate_pivot_root()`: switch the root binding to the new root and
    /// re-expose the previous root at `put_old`, so that sandbox helpers like
    /// bubblewrap can keep accessing the prior file-system through the agreed
    /// "oldroot" path. The planning is in fix-symlink-size-rs; this applies
    /// its plan to the live binding tree.
    fn emulate_pivot_root(&mut self, new_root_user: &[u8], put_old_user: &[u8]) {
        let cwd = self.fs.cwd.clone();
        let bindings: Vec<fix_symlink_size_rs::Binding> = self
            .fs
            .bindings
            .borrow()
            .entries(binding_rs::Side::Guest)
            .iter()
            .map(|binding| fix_symlink_size_rs::Binding {
                host_path: binding.host.path.clone(),
                guest_path: binding.guest.path.clone(),
            })
            .collect();

        // The first two translations do not depend on each other: run them
        // before the planning so that only the put_old one borrows the
        // name-space (it needs the base path the plan computes).
        let pid = self.pid;
        let new_root_host =
            self.fs
                .translate_path(pid, -100 /* AT_FDCWD */, new_root_user, true);
        let new_root_guest = self.fs.guest_canonicalize(pid, new_root_user);
        let fs = &mut *self.fs;
        let plan = fix_symlink_size_rs::emulate_pivot_root(
            new_root_user,
            put_old_user,
            &cwd,
            &bindings,
            |_| new_root_host.clone(),
            |_| new_root_guest.clone(),
            |path, base| {
                let user_path = String::from_utf8_lossy(path).into_owned();
                let mut guest_path = String::from_utf8_lossy(base).into_owned();
                let mut host = fs.host(pid);
                path_canon_rs::canonicalize(&mut host, &user_path, true, &mut guest_path, 0)
                    .map(|()| guest_path.into_bytes())
            },
        );
        let Some(plan) = plan else {
            return;
        };
        apply_pivot_root_plan(fs, &plan);
    }

    /// `alloc_mem(tracee, size)`: a block below the stack pointer, which is
    /// lowered (0 on error, as the C).
    fn alloc(&mut self, size: usize) -> u64 {
        alloc_on_stack(self.regs, self.tracee, self.arch, size)
    }

    /// `push_array_of_xpointers(array, reg)`: the block of the table and the
    /// modified pointees is allocated on the tracee's stack, written, then
    /// the register is poked.
    fn push_xpointer_array(
        &mut self,
        array: &mut aoxp_rs::ArrayOfXPointers,
        reg: Reg,
    ) -> Result<(), i32> {
        // With no local copy the table would hold exactly the pointers the
        // old one does: the C copies it anyway, so skip the copy.
        if array
            .xpointers
            .iter()
            .all(|xpointer| xpointer.local.is_none())
        {
            return Ok(());
        }
        let memory = self.memory();
        let size = aoxp_rs::sizeof_array_of_xpointers(array, &memory)?;
        let address = self.alloc(size);
        if address == 0 {
            // The C's push_array_of_xpointers() answers -E2BIG.
            return Err(-7);
        }
        let pid = self.pid;
        let is_32on64 = memory.is_32on64;
        aoxp_rs::push_array_of_xpointers(
            array,
            &memory,
            &mut |_memory, address, data| {
                mem_rs::write_data(&LiveMemory::new(pid, is_32on64), address, data)
            },
            address,
        )?;
        // The C pokes the register only once the block is written.
        self.regs.poke(reg, address);
        Ok(())
    }

    /// `notify_extensions(tracee, GUEST_PATH, ...)` for sysvipc: the guest
    /// path `/proc/sysvipc/shm` is replaced by a synthesized file.
    fn sysvipc_guest_path(&mut self, path: &[u8]) -> Result<Option<Vec<u8>>, i32> {
        self.sysvipc.guest_path(
            self.pid,
            &mut *self.regs,
            &mut *self.tracee,
            &mut *self.chain,
            path,
        )
    }
}

/// Applies a [`fix_symlink_size_rs::PivotRootPlan`] to the live name-space:
/// the second half of the C's `emulate_pivot_root()`, where it mutates the
/// binding lists.
fn apply_pivot_root_plan(fs: &mut GuestFs, plan: &fix_symlink_size_rs::PivotRootPlan) {
    // free_binding(tracee, root_binding); insort_binding3(new_root, "/")
    if let Some(index) = fs.get_guest_binding(b"/") {
        fs.free_binding(index);
    }
    fs.insort_binding3(&plan.new_root_host, b"/");
    if let Some(put_old_after) = &plan.put_old_after {
        fs.insort_binding3(&plan.old_root_host, put_old_after);
    } else if plan.stack_old_root {
        // The old root is stacked over the new one: the guest reaches it
        // through its descriptors only, until it unmounts "/".
        fs.free_host_only_bindings();
        fs.insort_host_only_binding(&plan.old_root_host, b"/");
    }
    if let Some(rebased_cwd) = &plan.rebased_cwd {
        fs.cwd = rebased_cwd.clone();
        fs.covered_cwd = None;
    }
    for action in &plan.actions {
        match action {
            fix_symlink_size_rs::BindingAction::Insert {
                host_path,
                guest_path,
            } => {
                fs.insort_binding3(host_path, guest_path);
            }
            // The C frees the binding the plan snapshotted; the guest path
            // identifies it, unless an earlier insert replaced it.
            fix_symlink_size_rs::BindingAction::Remove { guest_path } => {
                if let Some(index) = fs.get_guest_binding(guest_path)
                    && fs.binding_guest_path(index) == *guest_path
                {
                    fs.free_binding(index);
                }
            }
        }
    }
}

impl kompat_rs::KompatTracee for EnterStage<'_> {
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
            // get_sysnum(tracee, MODIFIED): the neutral number of the bank
            // the enter stage left.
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
        let memory = self.memory();
        let mut data = vec![0u8; size];
        mem_rs::read_data(&memory, src, &mut data)?;
        Ok(data)
    }

    fn write_data(&mut self, dst: u64, src: &[u8]) -> Result<(), i32> {
        let memory = self.memory();
        mem_rs::write_data(&memory, dst, src)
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

impl port_switch_rs::PortTracee for EnterStage<'_> {
    fn peek_reg(&mut self, original: bool, arg: u32) -> u64 {
        match enter_reg(arg) {
            Some(reg) => self.regs.peek(original, reg),
            None => 0,
        }
    }

    fn write_data(&mut self, dst: u64, data: &[u8]) -> Result<(), i32> {
        let memory = self.memory();
        mem_rs::write_data(&memory, dst, data)
    }

    fn read_data(&mut self, src: u64, size: usize) -> Result<Vec<u8>, i32> {
        let memory = self.memory();
        let mut data = vec![0u8; size];
        mem_rs::read_data(&memory, src, &mut data)?;
        Ok(data)
    }
}

/// `SYSARG_<n>`: 0 is the result, 1..6 the arguments.
fn enter_reg(arg: u32) -> Option<Reg> {
    match arg {
        0 => Some(Reg::Result),
        1 => Some(Reg::Arg1),
        2 => Some(Reg::Arg2),
        3 => Some(Reg::Arg3),
        4 => Some(Reg::Arg4),
        5 => Some(Reg::Arg5),
        6 => Some(Reg::Arg6),
        _ => None,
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
    fn mark_changed(&mut self) {
        self.regs.mark_changed()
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
    fn is_32on64_mode(&self) -> bool {
        self.regs.is_32on64_mode()
    }
    fn abi(&self) -> abi_rs::Abi {
        self.regs.abi()
    }
    fn update_is_aarch32(&mut self) {
        self.regs.update_is_aarch32()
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
        // close(2) isn't watched: this is only the shortcut for the stop
        // PRoot happens to see, so the number isn't reused for an
        // unrelated file while its netlink socket is still tracked.
        let tracee = self.netlink.tracee(self.pid);
        netlink_rs::forget_netlink_fd(&tracee, fd);
    }

    fn notify_extensions(&mut self, event: EnterEvent, status: i32) -> i32 {
        let (event, data1) = match event {
            EnterEvent::Start => (ExtensionEvent::SyscallEnterStart, 0),
            EnterEvent::End => (ExtensionEvent::SyscallEnterEnd, status as i64),
        };
        // link2symlink_callback: at SYSCALL_ENTER_START it forgets the
        // leftovers of the last translation and keeps the syscall number for
        // the path events; at SYSCALL_ENTER_END it handles link/unlink/rename.
        if event == ExtensionEvent::SyscallEnterStart {
            let sysnum = self.regs.original_sysnum();
            self.link2symlink.enter_start(self.pid, sysnum);
            // The C's filter asks for the exit stop of these syscalls
            // (FILTER_SYSEXIT); the runtime's filter table is empty, so ask
            // here.
            if self.extension_flags.link2symlink
                && link2symlink_rs::callback::is_filtered_sysnum(sysnum)
            {
                self.request_sysexit();
            }
        } else if event == ExtensionEvent::SyscallEnterEnd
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
            let status = link2symlink_rs::callback::syscall_enter_end(
                &mut stage,
                &mut config,
                &mut state,
                data1 as i32,
            );
            if status != 0 {
                return status;
            }
        }
        // The C walks the extension list: fake_id0 is dispatched here with
        // the stage state, the others through the registry.
        let fake_status = {
            let mut context = crate::extension_ctx::StageContext {
                regs: &mut *self.regs,
                tracee: &mut *self.tracee,
                fs: &mut *self.fs,
                exec: Some(&mut *self.exec),
                configs: &mut *self.fake_id0,
                current_config: None,
                pid: self.pid,
                arch: Some(self.arch),
                verbose: self.verbose,
            };
            crate::extension_ctx::dispatch(event, &mut context)
        };
        if fake_status != 0 {
            return fake_status;
        }
        // port_switch_callback at SYSCALL_ENTER_END: a reserved port of a
        // bind, or of a localhost connect/sendto, moves by PORT_ADDITION.
        if self.extension_flags.port_switch && event == ExtensionEvent::SyscallEnterEnd {
            let sysnum = self.regs.original_sysnum();
            let status = port_switch_rs::handle_sysenter_end(self, sysnum);
            if status != 0 {
                return status;
            }
        }
        // kompat_callback at SYSCALL_ENTER_END: a syscall of a newer kernel
        // is replaced with one the virtual release supports.
        if event == ExtensionEvent::SyscallEnterEnd && self.kompat.is_some() {
            let mut config = self.kompat.take();
            let status = kompat_rs::kompat_callback(
                &mut config,
                kompat_rs::KompatEvent::SyscallEnterEnd,
                data1,
                self,
            );
            *self.kompat = config;
            if status < 0 {
                return status;
            }
        }
        // ashmem_memfd_callback at SYSCALL_ENTER_END: memfd_create(2) is
        // emulated with /dev/ashmem when the host has no memfd, ftruncate(2)
        // of an ashmem descriptor becomes ioctl(ASHMEM_SET_SIZE), and the
        // stat(2) of one is prepared (its size is read at the exit).
        if event == ExtensionEvent::SyscallEnterEnd {
            let pid = self.pid;
            if let Some(mut state) = self.ashmem.remove(&pid) {
                // INITIALIZATION ran at startup (Runtime::initialize_extension):
                // these events never read the environment or the probe.
                let status = crate::ashmem_ctx::AshmemStage::run(
                    self.regs,
                    self.tracee,
                    pid,
                    self.chain,
                    &mut state,
                    ashmem_memfd_rs::Event::SyscallEnterEnd,
                );
                self.ashmem.insert(pid, state);
                if status != 0 {
                    return status;
                }
            }
        }
        // sysvipc_callback at SYSCALL_ENTER_START/END: the wait-state machine
        // around the ipc syscalls, and the execve mapping clean-up.
        let sysvipc_event = match event {
            ExtensionEvent::SyscallEnterStart => Some(sysvipc_rs::Event::SyscallEnterStart),
            ExtensionEvent::SyscallEnterEnd => Some(sysvipc_rs::Event::SyscallEnterEnd),
            _ => None,
        };
        if let Some(sysvipc_event) = sysvipc_event {
            let status = self.sysvipc.dispatch(
                self.pid,
                &mut *self.regs,
                &mut *self.tracee,
                &mut *self.chain,
                sysvipc_event,
                sysvipc_rs::EventData { data1, data2: 0 },
            );
            if status != 0 {
                return status;
            }
        }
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
        if let Some(path) = self.sysvipc_guest_path(path)? {
            return Ok(path);
        }
        let mut translated = self
            .fs
            .translate_path(self.pid, dir_fd, path, deref_final)?;
        self.notify_mountinfo(&mut translated);
        Ok(translated)
    }

    fn keep_bound_file(&mut self, host_path: &[u8], guest_path: &[u8]) -> i32 {
        let mut host = KeptFileHost {
            fs: &mut *self.fs,
            all_bindings: self.all_bindings,
            tmpfs: &mut *self.tmpfs,
            pid: self.pid,
            verbose: self.verbose,
            pending: None,
        };
        binding_rs::keep_bound_file::keep_bound_file(&mut host, host_path, guest_path)
    }

    fn translate_path_guest(
        &mut self,
        dir_fd: i32,
        path: &[u8],
        deref_final: bool,
    ) -> Result<(Vec<u8>, Vec<u8>), i32> {
        if let Some(path) = self.sysvipc_guest_path(path)? {
            // The C's skip: the extension translated the path by itself,
            // so there is no canonicalized guest path.
            return Ok((path, Vec::new()));
        }
        let translated = self
            .fs
            .translate_path_guest(self.pid, dir_fd, path, deref_final)?;
        Ok((
            translated.host_path.into_bytes(),
            translated.guest_path.into_bytes(),
        ))
    }

    fn apply_emulated_mount(&mut self) {
        // get_sysarg_path(tracee, src_user, SYSARG_1), SYSARG_2, the fstype
        // string at SYSARG_3 and the flags at SYSARG_4.
        let Ok(src_user) = self.get_sysarg_path(Reg::Arg1) else {
            return;
        };
        let Ok(target_user) = self.get_sysarg_path(Reg::Arg2) else {
            return;
        };
        let fstype_address = self.regs.peek(false, Reg::Arg3);
        let fstype = if fstype_address == 0 {
            Vec::new()
        } else {
            self.read_string(fstype_address, 255).unwrap_or_default()
        };
        let flags = self.regs.peek(false, Reg::Arg4);
        self.emulate_mount(&src_user, &target_user, &fstype, flags);
    }

    fn apply_emulated_umount(&mut self) {
        let Ok(target_user) = self.get_sysarg_path(Reg::Arg1) else {
            return;
        };
        self.emulate_umount(&target_user);
    }

    fn apply_emulated_pivot_root(&mut self) {
        // get_sysarg_path(tracee, new_root_user, SYSARG_1), SYSARG_2.
        let Ok(new_root_user) = self.get_sysarg_path(Reg::Arg1) else {
            return;
        };
        let Ok(put_old_user) = self.get_sysarg_path(Reg::Arg2) else {
            return;
        };
        self.emulate_pivot_root(&new_root_user, &put_old_user);
    }

    fn bind_mount_emulated(&self) -> bool {
        // A bind mount was emulated as a binding, so unlink(2) has to keep
        // the file it removes (see keep_bound_file()).
        self.fs.bind_mount_emulated
    }

    fn handle_specific(&mut self, sysnum: i32) -> Option<i32> {
        // The file-descriptor based mount API has no emulation. Letting it
        // reach the kernel would either fail (no CAP_SYS_ADMIN) or, when
        // PRoot runs as root, really mount behind the bindings' back: report
        // it as missing, like kernels before 5.2 do, so libmount falls back
        // to mount(2), which is emulated. This is the C's case list.
        let name = sysnum_rs::sysnum::Sysnum::from_number(sysnum).map(|sysnum| sysnum.name());
        if matches!(
            name,
            Some(
                "fsopen"
                    | "fsconfig"
                    | "fsmount"
                    | "fspick"
                    | "move_mount"
                    | "mount_setattr"
                    | "open_tree_attr"
            )
        ) {
            return Some(-38); // -ENOSYS
        }
        // The socket family's AF_NETLINK emulation (the netlink part of
        // `syscall/enter.c`'s cases), see `netlink_ctx`.
        match name {
            Some("socket") => Some(self.netlink_socket_case()),
            Some("sendto") => Some(self.netlink_sendto_case()),
            Some("sendmsg") => Some(self.netlink_sendmsg_case()),
            Some("sendmmsg") => Some(self.netlink_sendmmsg_case()),
            Some("recvfrom") => Some(self.netlink_recvfrom_case()),
            Some("recvmsg") => Some(self.netlink_recvmsg_case()),
            Some("recvmmsg" | "recvmmsg_time64") => Some(self.netlink_recvmmsg_case()),
            Some("socketcall") => Some(self.netlink_socketcall_case()),
            _ => {
                // The remaining specific cases (ptrace, wait, ...) are not
                // wired yet.
                None
            }
        }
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
        remember: bool,
    ) -> i32 {
        self.fs.opened_guest_path = None;
        let deref_final = path_string_rs::open_derefs_final(flags);

        if !remember {
            let new_path = match EnterHost::translate_path(self, dirfd, path, deref_final) {
                Ok(path) => path,
                Err(status) => return status,
            };
            return match EnterHost::set_sysarg_path(self, &new_path, reg) {
                Ok(()) => 0,
                Err(status) => status,
            };
        }

        // Special case where the argument was NULL.
        if path.is_empty() {
            return 0;
        }

        // The C's GUEST_PATH notification inside translate_path_guest():
        // the sysvipc extension may translate the path by itself.
        match self.sysvipc_guest_path(path) {
            Ok(Some(new_path)) => {
                return match EnterHost::set_sysarg_path(self, &new_path, reg) {
                    Ok(()) => 0,
                    Err(status) => status,
                };
            }
            Ok(None) => {}
            Err(status) => return status,
        }

        let translated = match self
            .fs
            .translate_path_guest(self.pid, dirfd, path, deref_final)
        {
            Ok(translated) => translated,
            Err(status) => return status,
        };
        let mut host_path = translated.host_path.into_bytes();
        self.notify_mountinfo(&mut host_path);
        if let Err(status) = EnterHost::set_sysarg_path(self, &host_path, reg) {
            return status;
        }

        // Not remembering a descriptor is harmless.
        if translated.guest_path.is_empty() {
            return 0;
        }

        // Opened through "/proc/self/fd/<FD>", it refers to the same file as
        // the descriptor <FD>.
        let Some(guest_path) = self.deref_fd_link(translated.guest_path.into_bytes()) else {
            return 0;
        };

        self.fs.opened_guest_path = Some(guest_path);
        // The descriptor is only known at the exit stage.
        self.request_sysexit();
        0
    }

    fn is_open_path(&self, flags: u64) -> bool {
        path_string_rs::is_open_path(flags)
    }

    fn take_opening_with_openat2(&mut self, flags: u64) -> bool {
        // is_opening_with_openat2(flags, tracee->opening_with_openat2), then
        // the flag is cleared: the C does this at each openat.
        let opening =
            path_string_rs::is_opening_with_openat2(flags, self.exec.opening_with_openat2);
        self.exec.opening_with_openat2 = false;
        opening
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

    fn note_clone_namespaces(&mut self, _newns: bool, newnet: bool) {
        // A clone(2) that asked for CLONE_NEWNET gets rtnetlink answers for
        // the namespace it believes it made: the child inherits it at its
        // attachment (see NetlinkState::inherit).  The CLONE_NEWNS flag's
        // isolated bindings are not reachable from the enter stage yet.
        if newnet {
            self.netlink.clone_stripped_newnet.insert(self.pid);
        }
    }

    fn note_auxv_open(&mut self, path: &[u8]) {
        // The C: only once the guest program runs, and only for its own auxv,
        // so the read result can be patched at exit (AT_EXECFN).
        if self.exec.execfn_addr != 0 && path == b"/proc/self/auxv" {
            self.request_sysexit();
        }
    }

    fn resolve_openat2_in_root(&mut self, flags: u64, resolve: u64) -> i32 {
        const RESOLVE_IN_ROOT: u64 = 0x10;
        const RESOLVE_NO_MAGICLINKS: u64 = 0x02;
        const AT_FDCWD: i32 = -100;
        if resolve & RESOLVE_IN_ROOT == 0 {
            return 0;
        }
        let user_path = match self.get_sysarg_path(Reg::Arg2) {
            Ok(path) => path,
            Err(status) => return status,
        };
        // Let the kernel reject an empty path.
        if user_path.is_empty() {
            return 0;
        }
        let dir_fd = self.regs.peek(false, Reg::Arg1) as i32;
        let root = if dir_fd == AT_FDCWD {
            self.fs.cwd.clone()
        } else {
            match self.fs.fd_guest_path(self.pid, dir_fd) {
                Ok(path) => path,
                Err(status) => return status,
            }
        };
        let root = String::from_utf8_lossy(&root).into_owned();
        let user_path = String::from_utf8_lossy(&user_path).into_owned();
        let mut guest_path = String::new();
        let status = {
            let mut host = self.fs.host(self.pid);
            path_canon_rs::canonicalize_in_root(
                &mut host,
                &root,
                &user_path,
                path_string_rs::open_derefs_final(flags),
                &mut guest_path,
            )
        };
        // As the kernel, RESOLVE_NO_MAGICLINKS is checked first.
        let status = match status {
            Err(-18) if resolve & RESOLVE_NO_MAGICLINKS != 0 => Err(-40), // EXDEV -> ELOOP
            other => other,
        };
        if let Err(status) = status {
            return status;
        }
        match EnterHost::set_sysarg_path(self, guest_path.as_bytes(), Reg::Arg2) {
            Ok(()) => 0,
            Err(status) => status,
        }
    }

    fn no_new_privs(&self) -> bool {
        // The guest's own request, recorded at the exit of PR_SET_NO_NEW_PRIVS.
        self.exec.no_new_privs
    }

    fn apply_emulated_unshare(&mut self) -> i32 {
        // As for the kernel, a new mount or user name-space implies a
        // file-system name-space of its own.
        let mut flags = self.regs.peek(false, Reg::Arg1);
        if flags & (syscall_enter_rs::CLONE_NEWNS | syscall_enter_rs::CLONE_NEWUSER) != 0 {
            flags |= syscall_enter_rs::CLONE_FS;
        }
        if flags & syscall_enter_rs::CLONE_FS != 0
            && let Err(status) = self
                .fs
                .unshare_fs(flags & syscall_enter_rs::CLONE_NEWNS != 0)
        {
            return status;
        }
        // unshare(CLONE_NEWNET): the tracee now believes it owns a network
        // name-space, so its real netlink requests are noted as such.
        if flags & syscall_enter_rs::CLONE_NEWNET != 0 {
            self.netlink.fake_netns.insert(self.pid);
        }
        0
    }

    fn fake_netlink_socket(&mut self, fd: i32) -> Option<u32> {
        self.netlink_fake_socket(fd)
            .map(|socket| socket.borrow().port_id)
    }

    fn write_fake_netlink_sockname(
        &mut self,
        address: u64,
        size_address: u64,
        port_id: u32,
    ) -> i32 {
        self.netlink_write_sockname(address, size_address, port_id)
    }

    fn connect_fake_netlink_socket(&mut self, fd: i32, socketcall: bool) {
        self.netlink_connect_fake(fd, socketcall);
    }

    fn maybe_fake_siocgifindex(&mut self, cmd: u64, arg: u64) -> bool {
        // SIOCGIFINDEX is denied for real interfaces when the caller lacks
        // CAP_NET_ADMIN (Android), so the index is resolved in the tracer.
        if arg == 0 {
            return false;
        }
        let name = match EnterHost::read_data(self, arg, netlink_msg_rs::IFNAMSIZ) {
            Ok(name) => name,
            Err(_) => return false,
        };
        let Some(ifindex) = netlink_msg_rs::maybe_fake_siocgifindex(cmd, &name, |name| {
            crate::netlink_ctx::interface_index(name)
        }) else {
            return false;
        };
        // struct ifreq: ifr_name then the union, whose first member is the
        // index.  Only these two fields are touched: sizeof(struct ifreq)
        // differs between ABIs.
        let memory = self.memory();
        mem_rs::write_data(
            &memory,
            arg + netlink_msg_rs::IFNAMSIZ as u64,
            &ifindex.to_ne_bytes(),
        )
        .is_ok()
    }

    fn forget_auxv_fd(&mut self, fd: i32) {
        // The closed descriptor is no longer the auxv one, if it was.
        if self.exec.auxv_fd == Some(fd) {
            self.exec.auxv_fd = None;
        }
    }

    fn execve_enter(&mut self) -> i32 {
        // A loader that is named but missing is a deployment problem: say so
        // once instead of silently running without it.
        static LOADER_WARNED: std::sync::Once = std::sync::Once::new();
        for name in ["PROOT_LOADER", "PROOT_LOADER_32"] {
            if let Some(path) = std::env::var_os(name)
                && !std::path::Path::new(&path).is_file()
            {
                LOADER_WARNED.call_once(|| {
                    eprintln!(
                        "proot warning: cannot use the loader {}: no such file, running without it",
                        path.to_string_lossy()
                    )
                });
            }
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

    fn socketcall_enter(&mut self, address: u64, size: u64, is_bind: bool) -> (i32, u64, u64) {
        let temp_directory = path_temp_rs::get_temp_directory();
        let temp_directory = temp_directory.to_string_lossy().into_owned();
        let translated = {
            let mut memory = SocketMemory {
                pid: self.pid,
                fs: &mut *self.fs,
                regs: &mut *self.regs,
                tracee: &mut *self.tracee,
                arch: self.arch,
            };
            self.sockets.translate_socketcall_enter(
                &mut memory,
                address,
                size as usize,
                is_bind,
                &temp_directory,
            )
        };
        match translated {
            // The C's 1: the address and size were rewritten.
            Ok(Some(address)) => (1, address, socket_rs::SIZEOF_SOCKADDR_UN as u64),
            Ok(None) => (0, address, size),
            Err(status) => (status, address, size),
        }
    }

    fn note_long_bind(&mut self) {
        // The exit stage finishes this bind(2), see prepare_long_bind().
        if self.sockets.pending_bind().is_some() {
            self.request_sysexit();
        }
    }

    fn ptrace_enter(&mut self) -> i32 {
        // translate_ptrace_enter(): the ptrace syscall is emulated since it
        // cannot be nested.
        crate::ptrace_ctx::translate_ptrace_enter(
            &mut *self.regs,
            &mut *self.tracee,
            self.pid,
            self.arch,
            &mut *self.chain,
        )
    }

    fn wait_enter(&mut self) -> i32 {
        // translate_wait_enter(): cancel the wait when it is for a ptracee.
        crate::ptrace_ctx::translate_wait_enter(
            &mut *self.regs,
            &mut *self.tracee,
            self.pid,
            self.arch,
            &mut *self.chain,
        )
    }

    fn brk_enter(&mut self) {
        self.heap.tracee.abi = self.regs.abi() as i32;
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

/// The [`binding_rs::keep_bound_file::KeepHost`] of the runtime: the
/// tracee's name-space, the bindings of every tracee and the tmpfs list.
struct KeptFileHost<'a> {
    fs: &'a mut GuestFs,
    all_bindings: &'a [Rc<RefCell<Bindings>>],
    tmpfs: &'a mut crate::tmpfs_ctx::TmpfsList,
    /// `tracee->pid`, for the messages.
    pid: i32,
    verbose: i32,
    /// The temporary file `create_temp_file()` made, until `insert_tmpfs()`
    /// hands it to the tmpfs list; dropped (and the file removed) otherwise,
    /// as the C frees the kept tmpfs on its error paths.
    pending: Option<path_temp_rs::TempEntry>,
}

impl binding_rs::keep_bound_file::KeepHost for KeptFileHost<'_> {
    fn with_bindings<R>(&mut self, f: impl FnOnce(&mut Bindings) -> R) -> R {
        f(&mut self.fs.bindings.borrow_mut())
    }

    fn for_each_tracee_bindings(&mut self, mut f: impl FnMut(&mut Bindings)) {
        // One borrow at a time: the name-spaces may share a table.
        for bindings in self.all_bindings {
            f(&mut bindings.borrow_mut());
        }
    }

    fn lstat(&mut self, path: &[u8]) -> Option<std::fs::Metadata> {
        std::fs::symlink_metadata(std::ffi::OsStr::from_bytes(path)).ok()
    }

    fn create_temp_file(&mut self, prefix: &str) -> std::io::Result<std::path::PathBuf> {
        let entry = path_temp_rs::create_temp_file(prefix)?;
        let path = entry.path().to_path_buf();
        self.pending = Some(entry);
        Ok(path)
    }

    fn rename(&mut self, from: &[u8], to: &[u8]) -> std::io::Result<()> {
        std::fs::rename(
            std::ffi::OsStr::from_bytes(from),
            std::ffi::OsStr::from_bytes(to),
        )
    }

    fn insert_tmpfs(&mut self, tmpfs: binding_rs::keep_bound_file::Tmpfs) {
        // INFALLIBLE: keep_bound_file() registers the file that
        // create_temp_file() just made, and nothing else.
        if let Some(entry) = self.pending.take() {
            self.tmpfs.insert(tmpfs.path, entry);
        }
    }

    fn verbose(&mut self, level: i32, message: &str) {
        if self.verbose >= level {
            eprintln!("proot info: vpid {}: {message}", self.pid);
        }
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

/// The C's `target_tracee->fs` for the mountinfo extension
/// (`mountinfo_rs::MountinfoHost`): the guest name-space of one tracee.
struct MountinfoHost<'a> {
    fs: &'a mut GuestFs,
    /// `target_tracee->pid`.
    pid: i32,
    /// `target_tracee->fs->bindings.guest`, cloned on first use: the trait
    /// returns a reference while `fs` is borrowed mutably as well.
    bindings: Option<Bindings>,
}

impl mountinfo_rs::MountinfoHost for MountinfoHost<'_> {
    fn translate_root(&mut self, target_pid: i32) -> Result<Vec<u8>, i32> {
        // The C looks any tracee up by pid; this stage only has its own
        // name-space, and /proc/self translates to this tracee's host pid.
        // shortcut: another tracee's /proc/<pid>/mountinfo is not synthesized.
        if target_pid != self.pid {
            return Err(-1); // -EPERM
        }
        self.fs
            .translate_path(self.pid, -100 /* AT_FDCWD */, b"/", true)
    }

    fn read_lines(&mut self, path: &[u8]) -> Option<Vec<String>> {
        use std::os::unix::ffi::OsStrExt;
        let data = std::fs::read(std::ffi::OsStr::from_bytes(path)).ok()?;
        // getline() keeps the newlines the table writers rely on.
        Some(
            data.split_inclusive(|&byte| byte == b'\n')
                .map(|line| String::from_utf8_lossy(line).into_owned())
                .collect(),
        )
    }

    fn create_temp_file(&mut self, template: &str) -> Option<Vec<u8>> {
        use std::os::unix::ffi::OsStrExt;
        let entry = path_temp_rs::create_temp_file(template).ok()?;
        let path = entry.path().as_os_str().as_bytes().to_vec();
        // The guest opens the file after this returns: keep it alive with
        // the name-space, as the C's talloc context does.
        self.fs.mountinfo_files.borrow_mut().push(entry);
        Some(path)
    }

    fn write_file(&mut self, path: &[u8], content: &[u8]) -> bool {
        use std::os::unix::ffi::OsStrExt;
        std::fs::write(std::ffi::OsStr::from_bytes(path), content).is_ok()
    }

    fn guest_bindings(&mut self, _target_pid: i32) -> Option<&Bindings> {
        if self.bindings.is_none() {
            self.bindings = Some(self.fs.bindings.borrow().clone());
        }
        self.bindings.as_ref()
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

/// `HAS_LOADER_32BIT`: the C defines a 32-bit loader build for x86_64 and
/// arm64 hosts (arch.h), not for ARM EABI.
fn has_loader_32bit() -> bool {
    cfg!(any(target_arch = "aarch64", target_arch = "x86_64"))
}

/// The loader the C extracts from its own binary: here `PROOT_LOADER` (or
/// `PROOT_LOADER_32` for a 32-bit guest), when it names a file.  Without
/// one, exec runs the translated program directly.
fn loader_available() -> bool {
    ["PROOT_LOADER", "PROOT_LOADER_32"].iter().any(|name| {
        std::env::var_os(name).is_some_and(|path| std::path::Path::new(&path).is_file())
    })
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

    fn translate_and_check_exec(&mut self, user_path: &str) -> Result<String, i32> {
        let mut fs = GuestFileSystem {
            fs: self.fs,
            pid: self.pid,
        };
        execve_enter_rs::translate_and_check_exec(&mut fs, user_path)
    }
}

impl execve_enter_rs::ExecuteeEnterTracee for EnterStage<'_> {
    fn is_notification_ptraced_load_done(&self) -> bool {
        crate::ptrace_ctx::is_notification_ptraced_load_done(&*self.tracee, &*self.regs, self.pid)
    }

    fn set_ignore_loader_syscalls(&mut self, value: bool) {
        self.tracee.set_ignore_loader_syscalls_of(self.pid, value);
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
            let is_32on64 = memory.is_32on64;
            aoxp_rs::push_array_of_xpointers(
                &mut argv,
                &memory,
                &mut |_memory, address, data| {
                    mem_rs::write_data(&LiveMemory::new(pid, is_32on64), address, data)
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
        host_path: &[u8],
        guest_path: &mut Vec<u8>,
    ) -> Result<bool, i32> {
        // execve_proc_exe(extension, &proc_exe): the faked hard link the
        // program was reached through is reported rather than the l2s file.
        let Some(handle) = self.fs.link2symlink.clone() else {
            return Ok(false);
        };
        let pid = self.pid;
        let config = handle.config.borrow();
        let mut state = handle.state.borrow_mut();
        let dereferenced =
            (!config.dereferenced_link.is_empty()).then_some(config.dereferenced_link.as_slice());
        let result =
            link2symlink_rs::execve_proc_exe(host_path, dereferenced, &mut state.lost, |path| {
                self.fs.detranslate_path(pid, path, None).map(|_| ())
            });
        if !result.substituted {
            return Ok(false);
        }
        *guest_path = result.guest_path;
        Ok(true)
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

    fn expand_runner(&mut self, host_path: &mut [u8], user_path: &mut Vec<u8>) -> Result<i32, i32> {
        let memory = self.memory();

        // Execution of host programs when QEMU is in use relies on LD_
        // environment variables.
        let envp_address = self.regs.peek(false, Reg::Arg3);
        let mut envp = aoxp_rs::fetch_array_of_xpointers(&memory, envp_address, 0)?;
        let mut envp_strings = read_string_array(&mut envp, &memory)?;

        // (The C sets envp->compare_xpointee = compare_xpointee_env here;
        // rebuild_host_ldso_paths() compares the variable names itself.)

        let mut ldso_tracee = ldso_rs::port::Tracee {
            host_ldso_paths: self.exec.host_ldso_paths.clone(),
            guest_ldso_paths: self.exec.guest_ldso_paths.clone(),
        };

        // No need to adjust argv[] if it's a host binary (a.k.a. mixed-mode).
        if !elf_rs::port::is_host_elf(true, c_string(host_path), host_elf_machine()) {
            if std::env::var_os("PROOT_USE_LOADER_FOR_QEMU").is_none() {
                self.exec.skip_proot_loader = true;
            }

            let argv_address = self.regs.peek(false, Reg::Arg2);
            let mut argv = aoxp_rs::fetch_array_of_xpointers(&memory, argv_address, 0)?;

            // INFALLIBLE: expand_runner() is only called when has_qemu().
            let Some(qemu) = self.exec.qemu.clone() else {
                return Err(-38); // -ENOSYS
            };
            expand_runner_argv(
                &mut argv,
                &memory,
                &qemu,
                user_path.as_slice(),
                &ldso_tracee,
                &mut envp_strings,
            )?;
            self.push_xpointer_array(&mut argv, Reg::Arg2)?;

            // Launch the runner in lieu of the initial program.  An empty
            // runner has no path to run (the C asserts on qemu[0] here).
            let Some(runner) = qemu.first() else {
                return Err(-2); // -ENOENT
            };
            let runner = runner.as_bytes();
            // The C asserts strlen(qemu[0]) + strlen(HOST_ROOTFS) < PATH_MAX.
            if runner.len() + ldso_rs::port::HOST_ROOTFS.len() >= host_path.len() {
                return Err(-36); // -ENAMETOOLONG
            }
            host_path[..runner.len()].copy_from_slice(runner);
            host_path[runner.len()] = 0;

            if self.exec.skip_proot_loader {
                *user_path = runner.to_vec();
            } else {
                *user_path = ldso_rs::port::HOST_ROOTFS.as_bytes().to_vec();
                user_path.extend_from_slice(runner);
            }
        }

        // Provide information to the host dynamic linker to find host
        // libraries (remember the guest root file-system contains libraries
        // for the guest architecture only).  The C caches
        // getenv("LD_LIBRARY_PATH") on its first call; this environment does
        // not change, so each call reads the same value.
        let status = ldso_rs::port::rebuild_host_ldso_paths(
            &mut ldso_tracee,
            c_string(host_path),
            &mut envp_strings,
            None,
        );
        self.exec.host_ldso_paths = ldso_tracee.host_ldso_paths;
        self.exec.guest_ldso_paths = ldso_tracee.guest_ldso_paths;
        if status < 0 {
            return Err(status);
        }

        write_string_array(&mut envp, &envp_strings)?;
        self.push_xpointer_array(&mut envp, Reg::Arg3)?;

        Ok(0)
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
            has_loader_32bit(),
        );
    }

    fn loader_path(&mut self, is_class32: bool) -> Option<Vec<u8>> {
        // get_loader_path(): PROOT_LOADER, else the loader the C extracts
        // from its own binary. The Rust app ships no embedded loader: the
        // Android build sets PROOT_LOADER to the libloader.so it installs,
        // and PROOT_LOADER_32 to the libloader32.so for 32-bit guests.
        let name = if is_class32 && has_loader_32bit() {
            "PROOT_LOADER_32"
        } else {
            "PROOT_LOADER"
        };
        std::env::var_os(name).map(|path| path.as_encoded_bytes().to_vec())
    }
}

/// The bytes of a C string buffer: up to its NUL.
fn c_string(buffer: &[u8]) -> &[u8] {
    let length = buffer
        .iter()
        .position(|&byte| byte == 0)
        .unwrap_or(buffer.len());
    &buffer[..length]
}

/// `HOST_ELF_MACHINE` (`arch.h`): the ELF `e_machine` values of this host's
/// binaries (the C list is 0-terminated).
fn host_elf_machine() -> &'static [u32] {
    if cfg!(target_arch = "aarch64") {
        &[183] // EM_AARCH64
    } else if cfg!(target_arch = "arm") {
        &[40] // EM_ARM
    } else if cfg!(target_arch = "x86") {
        &[3, 6] // EM_386, EM_486
    } else {
        &[62, 3, 6] // EM_X86_64, EM_386, EM_486
    }
}

/// Reads every entry of a string xpointer array into the `StringArray` model
/// of `ldso-rs`: the C string without its NUL, `None` for a remote NULL.
/// The local copies are cached in `array`, as the C does.
fn read_string_array(
    array: &mut aoxp_rs::ArrayOfXPointers,
    memory: &dyn aoxp_rs::RemoteMemory,
) -> Result<ldso_rs::port::StringArray, i32> {
    let mut entries = Vec::with_capacity(array.length());
    for index in 0..array.length() {
        let entry = array.read_xpointee(memory, index)?;
        entries.push(entry.map(|string| string.strip_suffix(&[0]).unwrap_or(string).to_vec()));
    }
    Ok(ldso_rs::port::StringArray::new(entries))
}

/// Writes a `StringArray` back into its xpointer array: an entry inserted in
/// the middle (the C inserts the new LD_LIBRARY_PATH before the NULL
/// terminator) is inserted at the same place, and every non-NULL string
/// becomes the entry's local copy.
fn write_string_array(
    array: &mut aoxp_rs::ArrayOfXPointers,
    strings: &ldso_rs::port::StringArray,
) -> Result<(), i32> {
    if strings.length() != array.length() {
        let index = array.length().saturating_sub(1);
        array.resize(index, strings.length() as isize - array.length() as isize)?;
    }
    for (index, string) in strings.0.iter().enumerate() {
        if let Some(string) = string {
            array.write_xpointee(index, string)?;
        }
    }
    Ok(())
}

/// The argv[] half of `expand_runner()` (`execve/enter.c:395-425`), over the
/// xpointer array the C edits in place: the runner's words replace argv[0..],
/// `-0 argv0 user_path` follows them, and the LD_ pairs inserted by
/// `ldso_env_passthru()` go between the two.
fn expand_runner_argv(
    argv: &mut aoxp_rs::ArrayOfXPointers,
    memory: &dyn aoxp_rs::RemoteMemory,
    qemu: &[String],
    user_path: &[u8],
    ldso_tracee: &ldso_rs::port::Tracee,
    envp: &mut ldso_rs::port::StringArray,
) -> Result<(), i32> {
    // read_xpointee_as_string(argv, 0, &argv0)
    let argv0 = match argv.read_xpointee(memory, 0)? {
        Some(string) => string.strip_suffix(&[0]).unwrap_or(string).to_vec(),
        // The C keeps argv0 = NULL and fails to duplicate it
        // (talloc_strdup(NULL)) with -ENOMEM when writing it back.
        None => return Err(-12),
    };

    // Assuming PRoot was invoked this way:
    //
    //     proot -q 'qemu-arm -cpu cortex-a9' ...
    //
    // a call to:
    //
    //     execve("/bin/true", { "true", NULL }, ...)
    //
    // becomes:
    //
    //     execve("/usr/bin/qemu",
    //           { "qemu", "-cpu", "cortex-a9", "-0", "true", "/bin/true", NULL }, ...)

    // talloc_array_length(tracee->qemu) - 1: the C array also ends with a
    // NULL pointer.
    let nb_qemu_args = qemu.len();
    argv.resize(1, nb_qemu_args as isize + 2)?;

    for (index, argument) in qemu.iter().enumerate() {
        argv.write_xpointee(index, argument.as_bytes())?;
    }

    let offset = nb_qemu_args;
    aoxp_rs::write_xpointees(argv, offset, &[b"-0", argv0.as_slice(), user_path])?;

    // Ensure LD_ features should not be applied to QEMU itself.  Only the
    // pairs ldso_env_passthru() inserts matter, so it writes into an array
    // of empty entries of argv's length.
    let mut pairs = ldso_rs::port::StringArray::new(vec![None; argv.length()]);
    let status =
        ldso_rs::port::ldso_env_passthru(ldso_tracee, envp, &mut pairs, b"-E", b"-U", offset);
    if status < 0 {
        return Err(status);
    }

    // The C passes the real argv[]: the pairs it inserted at offset are
    // written back at the same place.
    let inserted = pairs.length() - argv.length();
    if inserted > 0 {
        argv.resize(offset, inserted as isize)?;
        for (index, string) in pairs.0.iter().enumerate().skip(offset).take(inserted) {
            if let Some(string) = string {
                argv.write_xpointee(index, string)?;
            }
        }
    }

    Ok(())
}

/// Drive the ported enter stage over `stage` and return the C's status.
pub fn translate(stage: &mut EnterStage<'_>) -> i32 {
    translate_syscall_enter(stage)
}

#[cfg(test)]
mod tests {
    use super::*;
    use aoxp_rs::MemoryImage;

    /// A pivot_root: the root binding moves to the new root, the old root is
    /// re-exposed at put_old, the bindings below the new root are rebased and
    /// the working directory follows.
    #[test]
    fn a_pivot_root_plan_moves_the_root_and_its_bindings() {
        use std::os::unix::ffi::OsStrExt;

        let dir = std::env::temp_dir().join(format!("proot-pivot-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (old_root, new_root, usr) = (dir.join("old"), dir.join("new"), dir.join("usr"));
        for path in [&old_root, &new_root, &usr] {
            std::fs::create_dir_all(path).unwrap();
        }
        let bytes = |path: &std::path::Path| path.as_os_str().as_bytes().to_vec();
        let (old, new, usr) = (bytes(&old_root), bytes(&new_root), bytes(&usr));

        let mut fs = GuestFs::initialize(
            1,
            &[(
                String::from_utf8(old.clone()).unwrap(),
                Some(String::from("/")),
            )],
            b"/new/sub",
        );
        fs.insort_binding3(&usr, b"/new/usr");

        let bindings: Vec<fix_symlink_size_rs::Binding> = fs
            .bindings
            .borrow()
            .entries(binding_rs::Side::Guest)
            .iter()
            .map(|binding| fix_symlink_size_rs::Binding {
                host_path: binding.host.path.clone(),
                guest_path: binding.guest.path.clone(),
            })
            .collect();
        let plan = fix_symlink_size_rs::emulate_pivot_root(
            b"/new",
            b"/new/oldroot",
            b"/new/sub",
            &bindings,
            |_| Ok(new.clone()),
            |_| Ok(b"/new".to_vec()),
            |path, base| {
                let mut joined = base.to_vec();
                if joined != b"/" {
                    joined.push(b'/');
                }
                joined.extend_from_slice(path.strip_prefix(b"/").unwrap_or(path));
                Ok(joined)
            },
        )
        .unwrap();

        apply_pivot_root_plan(&mut fs, &plan);

        // The old root is now the root, and the previous one sits at put_old.
        assert_eq!(fs.root(), new);
        let oldroot = fs.get_guest_binding(b"/oldroot").unwrap();
        assert_eq!(fs.bindings.borrow().binding_at(oldroot).host.path, old);
        // "/new/usr" moved with the pivot, the stale one is gone.
        let rebased = fs.get_guest_binding(b"/usr").unwrap();
        assert_eq!(fs.bindings.borrow().binding_at(rebased).host.path, usr);
        assert!(
            !fs.bindings
                .borrow()
                .entries(binding_rs::Side::Guest)
                .iter()
                .any(|binding| binding.guest.path == b"/new/usr")
        );
        // The working directory followed the new root.
        assert_eq!(fs.cwd, b"/sub".to_vec());

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A NUL-terminated string at `address`.
    fn put_string(image: &MemoryImage, address: u64, string: &[u8]) {
        let mut bytes = string.to_vec();
        bytes.push(0);
        image.write(address, &bytes);
    }

    #[test]
    fn runner_argv_is_expanded() {
        let image = MemoryImage::new(4096);
        // argv[] at 0x100: "one" at 0x200, "two" at 0x208, NULL.
        put_string(&image, 0x200, b"one");
        put_string(&image, 0x208, b"two");
        image.write(0x100, &0x200u64.to_ne_bytes());
        image.write(0x108, &0x208u64.to_ne_bytes());
        image.write(0x110, &0u64.to_ne_bytes());

        let mut argv = aoxp_rs::fetch_array_of_xpointers(&image, 0x100, 0).unwrap();
        let mut envp = ldso_rs::port::StringArray::new(vec![
            Some(b"PATH=/bin".to_vec()),
            Some(b"LD_PRELOAD=libx.so".to_vec()),
            None,
        ]);
        expand_runner_argv(
            &mut argv,
            &image,
            &[String::from("/bin/echo"), String::from("-cpu")],
            b"/guest/prog",
            &ldso_rs::port::Tracee::default(),
            &mut envp,
        )
        .unwrap();

        let locals: Vec<Option<&[u8]>> =
            argv.xpointers.iter().map(|x| x.local.as_deref()).collect();
        assert_eq!(
            locals,
            vec![
                Some(b"/bin/echo\0".as_slice()),
                Some(b"-cpu\0".as_slice()),
                // The passthru pairs: the final undefine is inserted last,
                // so it comes first.
                Some(b"-U\0".as_slice()),
                Some(b"LD_LIBRARY_PATH\0".as_slice()),
                Some(b"-E\0".as_slice()),
                Some(b"LD_PRELOAD=libx.so\0".as_slice()),
                Some(b"-0\0".as_slice()),
                Some(b"one\0".as_slice()),
                Some(b"/guest/prog\0".as_slice()),
                // The untouched tail keeps its remote pointer.
                None,
                None,
            ]
        );
        assert_eq!(argv.xpointers[9].remote, 0x208);
        assert_eq!(argv.xpointers[10].remote, 0);
        // The LD_PRELOAD variable was emptied in envp.
        assert_eq!(envp.0[0], Some(b"PATH=/bin".to_vec()));
        assert_eq!(envp.0[1], Some(Vec::new()));
    }

    #[test]
    fn string_arrays_bridge_to_xpointer_arrays() {
        let image = MemoryImage::new(8192);
        put_string(&image, 0x200, b"one");
        image.write(0x100, &0x200u64.to_ne_bytes());
        image.write(0x108, &0u64.to_ne_bytes());

        let mut array = aoxp_rs::fetch_array_of_xpointers(&image, 0x100, 0).unwrap();
        let mut strings = read_string_array(&mut array, &image).unwrap();
        assert_eq!(strings.0, vec![Some(b"one".to_vec()), None]);

        // A modified entry, and one inserted before the NULL terminator.
        strings.write_xpointee_as_string(0, b"changed");
        strings.resize_array_of_xpointers(1, 1).unwrap();
        strings.write_xpointee_as_string(1, b"added");
        write_string_array(&mut array, &strings).unwrap();

        let mut write_data = |_memory: &dyn aoxp_rs::RemoteMemory, address: u64, data: &[u8]| {
            image.write(address, data);
            Ok(())
        };
        aoxp_rs::push_array_of_xpointers(&mut array, &image, &mut write_data, 0x1000).unwrap();

        // The table: the two local strings after it, then the NULL.
        let table = image.read(0x1000, 24);
        let word = |bytes: &[u8]| u64::from_ne_bytes(bytes.try_into().unwrap());
        assert_eq!(word(&table[0..8]), 0x1018);
        assert_eq!(word(&table[8..16]), 0x1020);
        assert_eq!(word(&table[16..24]), 0);
        assert_eq!(image.read(0x1018, 8), b"changed\0");
        assert_eq!(image.read(0x1020, 6), b"added\0");
    }
}
