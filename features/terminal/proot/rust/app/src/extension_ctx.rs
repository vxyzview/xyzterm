//! The fake_id0 extension in the Rust runtime: the stage state its handlers
//! reach, the real host beside it, and the dispatch of its events.
//!
//! The C attaches fake_id0 to a tracee's extension list and finds the tracee
//! back from the `Extension` through `talloc_parent()`. Here the extension's
//! configurations live in a [`FakeId0Configs`] map owned by the runtime, and
//! each stage builds the [`StageContext`] its handlers reach the tracee
//! through; the two are borrowed together, so nothing has to be recovered.

use std::collections::HashMap;
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, PermissionsExt};

use extension_rs::ExtensionEvent;
use fake_id0_rs::fake_id0::{self, ExtensionEvent as FakeEvent};
use fake_id0_rs::{Abi, Config, Host, Reg as FakeReg, RegVersion, Stat, Tracee};
use reg_rs::Arch;
use syscall_rs::{Reg, SyscallRegs, TraceeState};

use crate::exec_state::ExecState;
use crate::guest_fs::GuestFs;
use crate::tracee_mem::LiveMemory;

/// The fake_id0 configuration of each tracee, by pid: the C's
/// `extension->config`, one per attached extension.
pub type FakeId0Configs = HashMap<i32, Config>;

/// The tracee state an extension callback reaches during one stage.
pub struct StageContext<'a> {
    /// The registers of the tracee.
    pub regs: &'a mut dyn SyscallRegs,
    /// The event state of the tracee.
    pub tracee: &'a mut dyn TraceeState,
    /// The guest name-space.
    pub fs: &'a mut GuestFs,
    /// The execve state, for `host_exe` and `skip_proot_loader`.
    pub exec: Option<&'a mut ExecState>,
    /// The configurations of every tracee, by pid: the current one is taken
    /// out of the map while its handlers run, the others are what
    /// `config_for_pid` reads.
    pub configs: &'a mut FakeId0Configs,
    /// The configuration of the tracee being handled, kept beside the map
    /// while it is taken out: `config_for_pid(pid)` answers it, as the C's
    /// lookup finds the tracee's own extension.
    pub current_config: Option<Config>,
    /// `tracee->pid`.
    pub pid: i32,
    /// The architecture, when the stage knows it (the enter stage does):
    /// `alloc_mem` needs it for the stack red zone.
    pub arch: Option<Arch>,
    /// `tracee->verbose`.
    pub verbose: i32,
}

/// The register of the bank that fake_id0's `Reg` names, if it names one.
fn bank_reg(reg: FakeReg) -> Option<Reg> {
    match reg.0 {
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

impl Tracee for StageContext<'_> {
    fn peek_reg(&mut self, version: RegVersion, reg: FakeReg) -> u64 {
        let Some(reg) = bank_reg(reg) else {
            return 0;
        };
        match version {
            RegVersion::Original => self.regs.peek(true, reg),
            RegVersion::Current => self.regs.peek(false, reg),
            RegVersion::Modified => self.regs.peek_modified(reg),
        }
    }

    fn poke_reg(&mut self, reg: FakeReg, value: u64) {
        if let Some(reg) = bank_reg(reg) {
            self.regs.poke(reg, value);
        }
    }

    fn get_sysnum(&mut self, version: RegVersion) -> i32 {
        match version {
            RegVersion::Original => self.regs.original_sysnum(),
            RegVersion::Current => self.regs.current_sysnum(),
            RegVersion::Modified => self.regs.peek_modified(Reg::Num) as i32,
        }
    }

    fn set_sysnum(&mut self, sysnum: i32) {
        self.regs.set_sysnum(sysnum);
    }

    fn get_abi(&self) -> Abi {
        // fake-id0-rs keeps its own copy of the C `Abi` enum.
        match self.regs.abi() {
            abi_rs::Abi::Default => Abi::Default,
            abi_rs::Abi::Abi2 => Abi::Abi2,
            abi_rs::Abi::Abi3 => Abi::Abi3,
        }
    }

    fn is_32on64_mode(&self) -> bool {
        // The C reads the CURRENT registers, not the ABI.
        self.regs.is_32on64_mode()
    }

    fn sizeof_word(&self) -> usize {
        self.regs.sizeof_word()
    }

    fn read_string(&mut self, src: u64, max_size: usize) -> Result<Vec<u8>, i32> {
        let memory = LiveMemory::new(self.pid, self.regs.is_32on64_mode());
        let mut string = vec![0u8; max_size];
        let length = mem_rs::read_string(&memory, src, &mut string)?;
        string.truncate(length);
        Ok(string)
    }

    fn read_data(&mut self, src: u64, size: usize) -> Result<Vec<u8>, i32> {
        let memory = LiveMemory::new(self.pid, self.regs.is_32on64_mode());
        let mut data = vec![0u8; size];
        mem_rs::read_data(&memory, src, &mut data)?;
        Ok(data)
    }

    fn write_data(&mut self, dst: u64, data: &[u8]) -> Result<(), i32> {
        let memory = LiveMemory::new(self.pid, self.regs.is_32on64_mode());
        mem_rs::write_data(&memory, dst, data)
    }

    fn alloc_mem(&mut self, size: usize) -> u64 {
        match self.arch {
            Some(arch) => crate::tracee_mem::alloc_on_stack(self.regs, self.tracee, arch, size),
            // The C's fake_id0 allocates from the enter stage only.
            None => 0,
        }
    }

    fn pid(&self) -> i32 {
        self.pid
    }

    fn getcwd(&mut self) -> Result<Vec<u8>, i32> {
        Ok(self.fs.cwd.clone())
    }

    fn readlink_proc_pid_fd(&mut self, pid: i32, fd: i32) -> Result<Vec<u8>, i32> {
        std::fs::read_link(format!("/proc/{pid}/fd/{fd}"))
            .map(|path| path.as_os_str().as_bytes().to_vec())
            .map_err(|error| -error.raw_os_error().unwrap_or(2))
    }

    fn translate_path(&mut self, dirfd: i32, path: &[u8], follow: bool) -> Result<Vec<u8>, i32> {
        self.fs.translate_path(self.pid, dirfd, path, follow)
    }

    fn belongs_to_guestfs(&mut self, path: &[u8]) -> bool {
        let root = self.fs.root();
        path_string_rs::belongs_to_guestfs(&root, path)
    }

    fn host_exe(&self) -> Vec<u8> {
        self.exec
            .as_ref()
            .and_then(|exec| exec.host_exe.clone())
            .unwrap_or_default()
    }

    fn status(&self) -> i32 {
        self.tracee.status()
    }

    fn skip_proot_loader(&self) -> bool {
        self.exec
            .as_ref()
            .is_some_and(|exec| exec.skip_proot_loader)
    }

    fn request_sysexit(&mut self) {
        syscall_rs::request_sysexit(self.tracee);
    }

    fn apply_emulated_chroot(&mut self, address: u64, permitted: bool) -> i32 {
        let memory = LiveMemory::new(self.pid, self.regs.is_32on64_mode());
        let mut path = vec![0u8; fake_id0_rs::PATH_MAX];
        let length = match mem_rs::read_path(&memory, address, &mut path) {
            Ok(length) => length,
            Err(status) => return status,
        };
        // read_path counts the terminator; the C string is the path.
        path.truncate(length.saturating_sub(1));
        match self.fs.apply_chroot(&path, permitted) {
            Ok(()) => 0,
            Err(status) => status,
        }
    }

    fn config_for_pid(&mut self, pid: i32) -> Option<Config> {
        if pid == self.pid {
            // Its own config is out of the map while its handlers run.
            return self.current_config.clone();
        }
        self.configs.get(&pid).cloned()
    }

    fn verbose(&mut self, level: u8, message: &str) {
        if self.verbose >= level as i32 {
            eprintln!("proot info: {message}");
        }
    }
}

/// The real host: the process's file system and ids, as fake_id0's `Host`.
pub struct RealHost;

/// The errno of a failed `std::io::Error`.
fn errno(error: &std::io::Error) -> i32 {
    -error.raw_os_error().unwrap_or(5)
}

impl Host for RealHost {
    fn path_exists(&mut self, path: &[u8]) -> bool {
        std::path::Path::new(OsStr::from_bytes(path)).exists()
    }

    fn lstat(&mut self, path: &[u8]) -> Result<Stat, i32> {
        std::fs::symlink_metadata(OsStr::from_bytes(path))
            .map(|metadata| Stat {
                mode: metadata.mode(),
            })
            .map_err(|error| errno(&error))
    }

    fn stat(&mut self, path: &[u8]) -> Result<Stat, i32> {
        std::fs::metadata(OsStr::from_bytes(path))
            .map(|metadata| Stat {
                mode: metadata.mode(),
            })
            .map_err(|error| errno(&error))
    }

    fn chmod(&mut self, path: &[u8], mode: u32) -> i32 {
        match std::fs::set_permissions(
            OsStr::from_bytes(path),
            std::fs::Permissions::from_mode(mode),
        ) {
            Ok(()) => 0,
            Err(_) => -1,
        }
    }

    fn unlink(&mut self, path: &[u8]) -> i32 {
        match std::fs::remove_file(OsStr::from_bytes(path)) {
            Ok(()) => 0,
            Err(_) => -1,
        }
    }

    fn rename(&mut self, old: &[u8], new: &[u8]) -> i32 {
        match std::fs::rename(OsStr::from_bytes(old), OsStr::from_bytes(new)) {
            Ok(()) => 0,
            Err(_) => -1,
        }
    }

    fn read_dir(&mut self, path: &[u8]) -> Result<Vec<Vec<u8>>, i32> {
        let entries = std::fs::read_dir(OsStr::from_bytes(path)).map_err(|error| errno(&error))?;
        let mut names = Vec::new();
        for entry in entries {
            let entry = entry.map_err(|error| errno(&error))?;
            names.push(entry.file_name().as_bytes().to_vec());
        }
        Ok(names)
    }

    fn read_file(&mut self, path: &[u8]) -> Result<Vec<u8>, i32> {
        std::fs::read(OsStr::from_bytes(path)).map_err(|error| errno(&error))
    }

    fn write_file(&mut self, path: &[u8], data: &[u8]) -> Result<(), i32> {
        std::fs::write(OsStr::from_bytes(path), data).map_err(|error| errno(&error))
    }

    fn getuid(&self) -> u32 {
        // SAFETY: getuid() takes no arguments and cannot fail.
        unsafe { libc::getuid() }
    }

    fn getgid(&self) -> u32 {
        // SAFETY: getgid() takes no arguments and cannot fail.
        unsafe { libc::getgid() }
    }
}

/// The event fake_id0 handles for an extension event, when the runtime
/// carries enough data for it.
fn fake_event(event: ExtensionEvent) -> Option<FakeEvent<'static>> {
    match event {
        ExtensionEvent::SyscallEnterEnd => Some(FakeEvent::SyscallEnterEnd),
        ExtensionEvent::SyscallExitStart => Some(FakeEvent::SyscallExitStart),
        ExtensionEvent::SyscallExitEnd => Some(FakeEvent::SyscallExitEnd),
        ExtensionEvent::SyscallChainedExit => Some(FakeEvent::SyscallChainedExit),
        ExtensionEvent::SigsysOcc => Some(FakeEvent::SigsysOcc),
        // HOST_PATH carries a path and its access through the caller's own
        // data, LINK2SYMLINK_* carry interned strings, STATX_SYSCALL a statx
        // state: the runtime does not pass those yet.
        _ => None,
    }
}

/// `fake_id0_callback(extension, event, data1, data2)`: run the handlers of
/// one event, with the tracee's configuration taken out of its map.
///
/// The configuration is taken out for the call and put back after, because
/// the handlers hold it mutably while the context holds the rest.
pub fn dispatch(event: ExtensionEvent, context: &mut StageContext<'_>) -> i32 {
    let Some(event) = fake_event(event) else {
        return 0;
    };
    run_fake_id0(context, |config, context| {
        fake_id0::fake_id0_callback(config, event, context, &mut RealHost, USERLAND)
    })
}

/// The STATX_SYSCALL event: fake_id0 rewrites the statx buffer from the meta
/// files and the emulated ids.
///
/// The two ports split the C's `struct statx_syscall_state`: statx-rs keeps
/// the whole buffer, fake_id0 only the fields it rewrites. They are copied
/// in, and the rewritten ones back out.
pub fn dispatch_statx(state: &mut statx_rs::StatxState, context: &mut StageContext<'_>) -> i32 {
    let mut fake_state = fake_id0_rs::stat::StatxState {
        host_path: state.host_path.clone(),
        statx_buf: fake_id0_rs::stat::Statx {
            stx_mask: state.statx_buf.stx_mask,
            stx_uid: state.statx_buf.stx_uid,
            stx_gid: state.statx_buf.stx_gid,
            stx_mode: state.statx_buf.stx_mode,
        },
        updated_stats: state.updated_stats,
    };
    let status = run_fake_id0(context, |config, context| {
        fake_id0::fake_id0_callback(
            config,
            FakeEvent::StatxSyscall {
                state: &mut fake_state,
            },
            context,
            &mut RealHost,
            USERLAND,
        )
    });
    state.statx_buf.stx_mask = fake_state.statx_buf.stx_mask;
    state.statx_buf.stx_uid = fake_state.statx_buf.stx_uid;
    state.statx_buf.stx_gid = fake_state.statx_buf.stx_gid;
    state.statx_buf.stx_mode = fake_state.statx_buf.stx_mode;
    state.updated_stats |= fake_state.updated_stats;
    status
}

/// Whether the C build defines USERLAND: the Android CMakeLists does not,
/// so the non-userland branches are the ones compiled.
const USERLAND: bool = false;

/// Runs one fake_id0 handler with the tracee's configuration taken out of
/// the map (the handler holds it mutably while the context holds the rest).
fn run_fake_id0(
    context: &mut StageContext<'_>,
    handler: impl FnOnce(&mut Option<Config>, &mut StageContext<'_>) -> i32,
) -> i32 {
    let Some(config) = context.configs.remove(&context.pid) else {
        return 0;
    };
    let mut config = Some(config);
    context.current_config = config.clone();
    let status = handler(&mut config, context);
    context.current_config = config.clone();
    if let Some(config) = config {
        context.configs.insert(context.pid, config);
    }
    status
}

/// `initialize_extension(tracee, fake_id0_callback, cli)`: attach fake_id0
/// to a tracee. The C's INITIALIZATION event only fills the configuration
/// from the CLI string and the host ids, so it is done directly.
pub fn initialize(configs: &mut FakeId0Configs, pid: i32, cli: &str) {
    let host = RealHost;
    configs.insert(
        pid,
        fake_id0::init_config(cli.as_bytes(), host.getuid(), host.getgid()),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fake_registers_map_to_the_banks() {
        assert_eq!(bank_reg(FakeReg(0)), Some(Reg::Result));
        assert_eq!(bank_reg(FakeReg(1)), Some(Reg::Arg1));
        assert_eq!(bank_reg(FakeReg(6)), Some(Reg::Arg6));
        assert_eq!(bank_reg(FakeReg(7)), None);
    }

    #[test]
    fn only_the_events_with_data_are_mapped() {
        assert!(matches!(
            fake_event(ExtensionEvent::SyscallExitEnd),
            Some(FakeEvent::SyscallExitEnd)
        ));
        assert!(fake_event(ExtensionEvent::HostPath).is_none());
    }

    #[test]
    fn the_initialization_parses_the_ids() {
        let mut configs = FakeId0Configs::new();
        initialize(&mut configs, 10, "1234:5678");
        let config = &configs[&10];
        assert_eq!((config.ruid, config.rgid), (1234, 5678));
    }
}
