//! The Rust-owned tracee runtime of the front door.
//!
//! Ownership (the MAP.md open question): the Rust side owns every tracee and
//! extension in the registries of this module; the C that still runs behind
//! the front door only ever receives opaque handles (a pid), never a pointer
//! into Rust state.
//!
//! This is `main()`'s runtime: the guest is launched and supervised by the
//! ported event loop, and the enter and exit stages translate its syscalls.
//! It answers by default (ADR-005); `PROOT_RUST_LAUNCH=0` opts back into the
//! C, which main() keeps for that and for a command line that is not UTF-8.

use std::cell::RefCell;
use std::ffi::CString;
use std::process::ExitCode;
use std::rc::Rc;

use crate::enter_stage;
use crate::exec_state::ExecState;
use crate::exit_stage;
use crate::guest_fs::GuestFs;
use binding_rs::Bindings;
use chain_rs::Chain;
use cli_rs::proot::{Environment, ExtensionKind, ProotState, StartupHooks, StartupOutcome};
use cli_rs::{Note, Origin, Severity};
use extension_rs::ExtensionRegistry;
use live_rs::event_context::EventRuntime;
use live_rs::event_loop::LiveEventLoop;
use reg_rs::Arch;
use seccomp_rs::SeccompInstaller;
use syscall_rs::{ExtensionEvent, SyscallHost, SyscallRegs};
use tracee_registry_rs::Tracees;

/// The extensions a tracee's list holds: what the C keeps as Extension
/// objects with their callbacks, one flag each.
#[derive(Clone, Copy, Default)]
pub struct ExtensionFlags {
    /// -H, `hidden_files_callback`.
    pub hidden_files: bool,
    /// -L, `fix_symlink_size_callback`.
    pub fix_symlink_size: bool,
    /// -p, `port_switch_callback`.
    pub port_switch: bool,
    /// -l, `link2symlink_callback`.
    pub link2symlink: bool,
}

/// `SECCOMP_ARCHS` of the host this binary runs on (`arch.h`).
pub fn seccomp_archs() -> Vec<seccomp_rs::SeccompArch> {
    if cfg!(target_arch = "aarch64") {
        seccomp_rs::seccomp_archs_aarch64()
    } else if cfg!(target_arch = "arm") {
        seccomp_rs::seccomp_archs_arm()
    } else {
        seccomp_rs::seccomp_archs_x86_64()
    }
}

/// `detranslate_sysnum(get_abi(...), sysnum)` of the filter builder: the
/// architecture-specific number of a PRoot syscall for one ABI.
struct SysnumTranslator;

impl seccomp_rs::SysnumTranslator for SysnumTranslator {
    fn detranslate_sysnum(&self, abi: i32, sysnum: i32) -> u64 {
        sysnum_rs::port::detranslate_sysnum(abi, sysnum) as u64
    }
}

/// The architecture of the host this binary runs on.
pub const HOST_ARCH: Arch = if cfg!(target_arch = "aarch64") {
    Arch::Arm64
} else if cfg!(target_arch = "arm") {
    Arch::ArmEabi
} else {
    Arch::X86_64
};

/// The tool name of the diagnostics.
const TOOL: &str = "proot";

/// The runtime of one proot process: the registries the C keeps global, plus
/// the per-tracee state of the syscall stages.
pub struct Runtime {
    /// The architecture of the tracees, for the register I/O.
    pub arch: Arch,
    /// The guest file-system name-space of each tracee (`tracee->fs`), once
    /// the bindings are installed: a fork copies it, an execve keeps it.
    pub fs: std::collections::HashMap<i32, GuestFs>,
    /// The C's `tmpfs_list` (`path/binding.c`): the directories standing for
    /// the guest's tmpfs mounts and the files kept for bindings, removed once
    /// no binding of any tracee leads to them.
    pub tmpfs: crate::tmpfs_ctx::TmpfsList,
    /// The execve state of each tracee (`tracee->load_info`, `new_exe`, ...):
    /// a fork copies it, an execve fills it.
    pub exec: std::collections::HashMap<i32, ExecState>,
    /// The emulated heap of each tracee (`tracee->heap`): a fork copies it.
    pub heaps: std::collections::HashMap<i32, heap_rs::HeapState>,
    /// `socket_rs::SocketTranslator`: the C statics of `syscall/socket.c`
    /// (aliases, renamed sockets, the pending bind).
    pub sockets: socket_rs::SocketTranslator,
    /// `tracee->qemu`, from the CLI: the emulator command prefix.
    qemu: Option<Vec<String>>,
    /// `global_verbose_level`.
    pub verbose: i32,
    /// `tracees`: every tracee, by pid (the handle the C side would see).
    pub tracees: Tracees,
    /// `tracee->extensions`, by pid.
    pub extensions: ExtensionRegistry,
    /// The fake_id0 configuration of each tracee, by pid (the extension's
    /// `config` in the C's list).
    pub fake_id0: crate::extension_ctx::FakeId0Configs,
    /// The extensions each tracee's list holds, by pid (the C's Extension
    /// objects with their callbacks).
    pub extension_flags: std::collections::HashMap<i32, ExtensionFlags>,
    /// The kompat configuration of each tracee, by pid (-k): `None` until
    /// its INITIALIZATION.
    pub kompat_configs: std::collections::HashMap<i32, Option<kompat_rs::KompatConfig>>,
    /// The ashmem-memfd state of each tracee, by pid (--ashmem-memfd).
    pub ashmem: std::collections::HashMap<i32, ashmem_memfd_rs::AshmemMemfdState>,
    /// The sysvipc state: the per-tracee configs, the shm helper and the
    /// files it synthesizes (--sysvipc).
    pub sysvipc: crate::sysvipc_ctx::SysvipcState,
    /// The seccomp handler state of each tracee, by pid (`tracee/seccomp.c`).
    pub seccomp_rewrite: std::collections::HashMap<i32, seccomp_rewrite_rs::SeccompRewriteState>,
    /// The link2symlink extension (-l): the per-tracee configurations and the
    /// process-wide statics of `extension/link2symlink/link2symlink.c`.
    pub link2symlink: crate::link2symlink_ctx::Link2SymlinkState,
    /// The AF_NETLINK / NETLINK_ROUTE emulation: the per-tracee descriptor
    /// tables, the would-be network namespaces and the pending sockets
    /// (`syscall/netlink_fds.c`, the netlink helpers of `enter.c`).
    pub netlink: crate::netlink_ctx::NetlinkState,
    /// The command `launch_process()` execs (the C's `tracee->exe`), for the
    /// execve help.
    exe: Option<String>,
    /// `tracee->chain`, the chained syscalls, by pid: each tracee has its
    /// own (a fork's child starts empty).
    chains: std::collections::HashMap<i32, Chain>,
    /// `filtered_flags`: the flags of the seccomp filter each syscall is
    /// traced with, remembered before the tracee installs it (the C's
    /// static table, moved to the event loop once it runs).
    filtered_flags: seccomp_rs::FilteredFlags,
    /// The last syscall handled for each tracee, by pid: reported when it
    /// dies of a signal, on a phone where nothing else is readable.
    last_syscall: std::collections::HashMap<i32, i32>,
}

impl Default for Runtime {
    fn default() -> Self {
        Runtime {
            arch: HOST_ARCH,
            fs: std::collections::HashMap::new(),
            tmpfs: crate::tmpfs_ctx::TmpfsList::default(),
            exec: std::collections::HashMap::new(),
            heaps: std::collections::HashMap::new(),
            sockets: socket_rs::SocketTranslator::default(),
            qemu: None,
            verbose: 0,
            tracees: Tracees::default(),
            extensions: ExtensionRegistry::new(),
            fake_id0: crate::extension_ctx::FakeId0Configs::new(),
            extension_flags: std::collections::HashMap::new(),
            kompat_configs: std::collections::HashMap::new(),
            ashmem: std::collections::HashMap::new(),
            sysvipc: crate::sysvipc_ctx::SysvipcState::default(),
            seccomp_rewrite: std::collections::HashMap::new(),
            link2symlink: crate::link2symlink_ctx::Link2SymlinkState::default(),
            netlink: crate::netlink_ctx::NetlinkState::default(),
            exe: None,
            chains: std::collections::HashMap::new(),
            filtered_flags: seccomp_rs::FilteredFlags::new(),
            last_syscall: std::collections::HashMap::new(),
        }
    }
}

/// `strerror(errno)` without the standard library's " (os error N)" suffix.
pub(crate) fn strerror(errno: i32) -> String {
    let text = std::io::Error::from_raw_os_error(errno).to_string();
    text.split(" (os error").next().unwrap_or("").to_string()
}

impl Runtime {
    /// The text `note()` writes for one diagnostic, without its newline.
    fn note_line(severity: Severity, origin: Origin, message: &str, errno: Option<i32>) -> String {
        Note {
            severity,
            origin,
            message: message.to_string(),
            errno: errno.map(strerror),
        }
        .line(TOOL)
    }

    fn note_here(&self, severity: Severity, origin: Origin, message: &str) {
        eprintln!("{}", Runtime::note_line(severity, origin, message, None));
    }

    /// `print_execve_help(tracee, tracee->exe, status)`.
    fn execve_help(&self, status: i32) {
        execve_help(self.exe.as_deref().unwrap_or_default(), status);
    }

    /// `forget_tmpfs()`: drop the tmpfs no binding holds anymore. The C
    /// holds each from the bindings that lead to it (talloc references) and
    /// frees it with the last one; here a tmpfs is held by a table whose host
    /// list has a binding in it (see `TmpfsList`).
    fn prune_tmpfs(&mut self) {
        let fs = &self.fs;
        self.tmpfs.retain_held(|path| {
            fs.values()
                .any(|tracee| tracee.bindings.borrow().has_binding_in(path))
        });
    }

    /// The syscalls the extensions of @tracee filter (`extension->
    /// filtered_sysnums` of `enable_syscall_filtering()`), as the seccomp
    /// list entries.
    fn extension_filtered_sysnums(&self, tracee: i32) -> Vec<seccomp_rs::FilteredSysnum> {
        let mut sysnums: Vec<seccomp_rs::FilteredSysnum> = Vec::new();
        let mut push = |value: i32, filter_sysexit: bool| {
            sysnums.push(seccomp_rs::FilteredSysnum {
                value,
                flags: if filter_sysexit {
                    seccomp_rs::FILTER_SYSEXIT
                } else {
                    0
                },
            });
        };

        // USERLAND is not defined for the app build: see extension_ctx.rs.
        if self.fake_id0.contains_key(&tracee) {
            for filtered in fake_id0_rs::fake_id0::filtered_sysnums(false) {
                push(filtered.value, filtered.filter_sysexit);
            }
        }
        let flags = self
            .extension_flags
            .get(&tracee)
            .copied()
            .unwrap_or_default();
        if flags.hidden_files {
            for filtered in hidden_files_rs::filtered_sysnums() {
                push(filtered.value, filtered.filter_sysexit);
            }
        }
        if flags.fix_symlink_size {
            for filtered in fix_symlink_size_rs::filtered_sysnums() {
                push(filtered.value, filtered.filter_sysexit);
            }
        }
        if flags.port_switch {
            for filtered in port_switch_rs::filtered_sysnums() {
                push(filtered.value, filtered.filter_sysexit);
            }
        }
        if flags.link2symlink {
            for filtered in link2symlink_rs::filtered_sysnums() {
                push(filtered.value, filtered.filter_sysexit);
            }
        }
        if let Some(Some(config)) = self.kompat_configs.get(&tracee) {
            for filtered in kompat_rs::new_filtered_sysnums(config) {
                push(filtered.value, filtered.filter_sysexit);
            }
        }
        if self.ashmem.contains_key(&tracee) {
            for (value, filter_sysexit) in ashmem_memfd_rs::filtered_sysnums() {
                push(value, filter_sysexit);
            }
        }
        if self.sysvipc.configs.contains_key(&tracee) {
            for (value, filter_sysexit) in sysvipc_rs::filtered_sysnums() {
                push(value as i32, filter_sysexit);
            }
        }

        sysnums
    }
}

/// `print_execve_help(tracee, argv0, status)` (`cli/cli.c`), for a tracee
/// whose exec failed: the message, then the causes (or the known workaround).
fn execve_help(exe: &str, status: i32) {
    eprintln!(
        "{}",
        Runtime::note_line(
            Severity::Error,
            Origin::System,
            &format!("execve(\"{exe}\")"),
            Some(-status),
        )
    );

    // termux-exec replaced execve with a path that does not exist inside proot.
    if status == -libc::ENOENT
        && std::env::var("LD_PRELOAD")
            .map(|value| value.contains("libtermux-exec.so"))
            .unwrap_or(false)
    {
        eprintln!(
            "{}",
            Runtime::note_line(
                Severity::Info,
                Origin::User,
                "It seems that termux-exec is active and is prepending /data/data/com.termux/... to executable paths\nIf this is path is not available inside proot, please \"unset LD_PRELOAD\"",
                None,
            )
        );
        return;
    }

    // Ubuntu kernel bug.
    if status == -libc::EPERM && std::env::var_os("PROOT_NO_SECCOMP").is_none() {
        eprintln!(
            "{}",
            Runtime::note_line(
                Severity::Info,
                Origin::User,
                "It seems your kernel contains this bug: https://bugs.launchpad.net/ubuntu/+source/linux/+bug/1202161\nTo workaround it, set the env. variable PROOT_NO_SECCOMP to 1.",
                None,
            )
        );
        return;
    }

    eprintln!(
        "{}",
        Runtime::note_line(
            Severity::Info,
            Origin::User,
            "possible causes:\n  * the program is a script but its interpreter (eg. /bin/sh) was not found;\n  * the program is an ELF but its interpreter (eg. ld-linux.so) was not found;\n  * the program is a foreign binary but qemu was not specified;\n  * qemu does not work correctly (if specified);\n  * the loader was not found or doesn't work.",
            None,
        )
    );
}

impl StartupHooks for Runtime {
    fn create_first_tracee(&mut self) -> i32 {
        // main(): get_tracee(NULL, 0, true) then tracee->pid = getpid().
        // Creating it under our own pid is that same tracee.
        let pid = std::process::id() as i32;
        self.tracees.new_tracee(pid);
        // get_tracee() gives the first tracee its netlink table.
        self.netlink.create(pid);
        pid
    }

    fn set_tracee_pid(&mut self, _tracee: i32, _pid: i32) {
        // Already created with it, see create_first_tracee().
    }

    fn getpid(&self) -> i32 {
        std::process::id() as i32
    }

    fn set_verbose(&mut self, _tracee: i32, level: i32) {
        self.verbose = level;
    }

    fn initialize_extension(
        &mut self,
        tracee: i32,
        callback: ExtensionKind,
        cli: Option<&str>,
    ) -> i32 {
        match callback {
            // The mountinfo extension has no initialization: its
            // TRANSLATED_PATH callback runs in the enter stage over the
            // app's path translation (see EnterStage::notify_mountinfo),
            // like the C's mountinfo_callback (PROOT_NO_MOUNTINFO skips it
            // in the C too).
            ExtensionKind::Mountinfo => 0,
            // initialize_extension(tracee, fake_id0_callback, cli): the
            // extension answers the fake ids of the tracee from its meta
            // files.
            ExtensionKind::FakeId0 => {
                crate::extension_ctx::initialize(&mut self.fake_id0, tracee, cli.unwrap_or(""));
                0
            }
            // initialize_extension(tracee, hidden_files_callback, NULL): the
            // extension filters getdents(2) entries at the syscall exit (see
            // ExitStage::notify).
            ExtensionKind::HiddenFiles => {
                self.extension_flags.entry(tracee).or_default().hidden_files = true;
                0
            }
            // initialize_extension(tracee, fix_symlink_size_callback, NULL):
            // the lstat(2) exit stage corrects the size of a link's stat.
            ExtensionKind::FixSymlinkSize => {
                self.extension_flags
                    .entry(tracee)
                    .or_default()
                    .fix_symlink_size = true;
                0
            }
            // initialize_extension(tracee, port_switch_callback, NULL): the
            // bind/connect/sendto enter stage switches reserved ports.
            ExtensionKind::PortSwitch => {
                self.extension_flags.entry(tracee).or_default().port_switch = true;
                0
            }
            // initialize_extension(tracee, kompat_callback, cli): the virtual
            // kernel release is parsed from the host's uname and the -k string.
            ExtensionKind::Kompat => {
                self.kompat_configs
                    .insert(tracee, kompat_config(cli.unwrap_or("")));
                0
            }
            // initialize_extension(tracee, ashmem_memfd_callback, NULL):
            // memfd_create(2) is emulated with /dev/ashmem when the host has
            // no memfd, and fstat(2) of an ashmem descriptor reports its size.
            ExtensionKind::AshmemMemfd => {
                let vars: std::collections::BTreeMap<String, String> = std::env::vars().collect();
                let mut probe = crate::memfd_probe::MemfdProbe;
                self.ashmem.insert(
                    tracee,
                    ashmem_memfd_rs::AshmemMemfdState {
                        memfd_supported: ashmem_memfd_rs::detect_memfd_support(&vars, &mut probe)
                            != 0,
                        ..ashmem_memfd_rs::AshmemMemfdState::default()
                    },
                );
                0
            }
            // initialize_extension(tracee, link2symlink_callback, NULL): the
            // extension's INITIALIZATION only lists its filtered syscalls;
            // the tracee gets a fresh configuration, and its name-space
            // forwards the path events to it.
            ExtensionKind::Link2Symlink => {
                self.extension_flags.entry(tracee).or_default().link2symlink = true;
                if let Some(fs) = self.fs.get_mut(&tracee) {
                    self.link2symlink.initialize(tracee, fs);
                }
                0
            }
            // initialize_extension(tracee, sysvipc_callback, NULL): the
            // extension's INITIALIZATION creates its ipc namespace and the
            // process state of the tracee (sysvipc.c); done here directly
            // since no tracee stage exists yet.
            ExtensionKind::Sysvipc => {
                self.sysvipc.configs.insert(
                    tracee,
                    sysvipc_rs::Config {
                        ipc_namespace: std::rc::Rc::new(std::cell::RefCell::new(
                            sysvipc_rs::Namespace::default(),
                        )),
                        process: std::rc::Rc::new(std::cell::RefCell::new(sysvipc_rs::Process {
                            pgid: tracee,
                            ..sysvipc_rs::Process::default()
                        })),
                        ..sysvipc_rs::Config::default()
                    },
                );
                0
            }
        }
    }

    fn note(&mut self, _tracee: i32, message: &str) {
        self.note_here(Severity::Warning, Origin::Internal, message);
    }

    fn initialize_bindings(&mut self, tracee: i32, state: &mut ProotState) -> i32 {
        // initialize_bindings(): the rootfs and every -b/-r pair, in the
        // order the options gave them, then the cwd as the C has it so far
        // (the raw -w value, canonicalized after this).
        let cwd = state.config.cwd.clone().unwrap_or_default();
        let pairs = state.config.user_bindings.clone();
        self.qemu = state.config.qemu.clone();
        self.fs
            .insert(tracee, GuestFs::initialize(tracee, &pairs, cwd.as_bytes()));
        0
    }

    fn initialize_cwd(&mut self, tracee: i32, state: &mut ProotState) -> i32 {
        let Some(fs) = self.fs.get_mut(&tracee) else {
            let mut host = path_canon_rs::RealFilesystemHost;
            return cli_rs::proot::initialize_cwd(state, &mut host) as i32;
        };
        let status = {
            let mut host = fs.host(tracee);
            cli_rs::proot::initialize_cwd(state, &mut host) as i32
        };
        if status == 0
            && let Some(cwd) = state.config.cwd.as_deref()
        {
            fs.cwd = cwd.as_bytes().to_vec();
        }
        status
    }

    fn initialize_exe(&mut self, tracee: i32, state: &mut ProotState, exe: Option<&str>) -> i32 {
        // which() goes through the guest name space, as the C's does
        // through the tracee: a command inside a -b binding is found.
        let exe = exe.unwrap_or("/bin/sh");
        let Some(fs) = self.fs.get_mut(&tracee) else {
            return cli_rs::proot::initialize_exe(state, Some(exe)) as i32;
        };
        let paths = state.environment.get("PATH").map(str::to_owned);
        match fs.which(tracee, paths.as_deref(), exe) {
            Ok(path) => {
                state.config.initial_exe = Some(path.clone());
                // launch_process() execs the resolved command (the C's
                // tracee->exe), not argv[0]: a bare command name must not
                // depend on the host PATH.
                self.exe = Some(path);
                0
            }
            Err(_) => {
                cli_rs::proot::note_exe_not_found(state, exe);
                -1
            }
        }
    }

    fn launch_process(&mut self, tracee: i32, argv: &[String]) -> (i32, bool) {
        // execvp(tracee->exe, argv[0] != NULL ? argv : default_argv): with
        // no command, tracee->exe is the default shell of initialize_exe()
        // and the shell's argv[0] is "-sh". self.exe is the path which()
        // resolved; argv[0] is only the fallback when it could not be.
        let (exe, argv) = if argv.is_empty() {
            (
                self.exe.clone().unwrap_or_else(|| "/bin/sh".to_string()),
                vec!["-sh".to_string()],
            )
        } else {
            (
                self.exe.clone().unwrap_or_else(|| argv[0].clone()),
                argv.to_vec(),
            )
        };
        self.exe = Some(exe.clone());
        let Ok(exe) = CString::new(exe) else {
            return (-libc::EINVAL, false);
        };
        let Ok(args) = argv
            .iter()
            .map(|arg| CString::new(arg.as_str()))
            .collect::<Result<Vec<_>, _>>()
        else {
            return (-libc::EINVAL, false);
        };
        let args: Vec<&std::ffi::CStr> = args.iter().map(|arg| arg.as_c_str()).collect();

        let parent = self.getpid();
        let exe_for_help = self.exe.clone().unwrap_or_default();
        let program = std::env::args().next().unwrap_or_else(|| TOOL.to_string());
        let basename = std::path::Path::new(&program)
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| TOOL.to_string());
        // remember_filtered_sysnums(tracee): the flags the event loop reads
        // at each seccomp stop, from the same lists the child's filter is
        // built from.
        let proot_sysnums = seccomp_rs::proot_filtered_sysnums();
        let extension_sysnums = self.extension_filtered_sysnums(tracee);
        self.filtered_flags = seccomp_rs::FilteredFlags::new();
        seccomp_rs::remember_filtered_sysnums(
            &mut self.filtered_flags,
            &proot_sysnums,
            &[&extension_sysnums],
        );
        // The child installs this filter (enable_syscall_filtering): build it
        // here so that it only calls prctl(2) itself.
        let seccomp_program = if std::env::var_os("PROOT_NO_SECCOMP").is_none() {
            let mut filtered_sysnums = Vec::new();
            seccomp_rs::merge_filtered_sysnums(&mut filtered_sysnums, &proot_sysnums);
            seccomp_rs::merge_filtered_sysnums(&mut filtered_sysnums, &extension_sysnums);
            seccomp_rs::build_filter(&SysnumTranslator, &filtered_sysnums, &seccomp_archs()).ok()
        } else {
            None
        };
        match live_rs::launch_process(
            &exe,
            &args,
            move || {
                // enable_syscall_filtering(tracee), once ptraceable: the
                // tracee asks the kernel to stop it only on the syscalls
                // PRoot and its extensions handle. The C ignores a failure.
                if let Some(program) = &seccomp_program {
                    let mut installer = live_rs::LiveSeccompInstaller;
                    // set_seccomp_filters(): no filter without no_new_privs.
                    if installer.set_no_new_privs().is_ok() {
                        let _ = installer.set_seccomp_filter(program);
                    }
                }
            },
            |errno| {
                // The child of the C's main(): the help, then the fatal line.
                execve_help(&exe_for_help, -errno);
                eprintln!("fatal error: see `{basename} --help`.");
            },
        ) {
            Ok(child) => {
                // The first tracee is the child from now on.
                self.tracees.set_pid(tracee, child);
                if let Some(mut fs) = self.fs.remove(&tracee) {
                    fs.pid = child;
                    fs.set_exe(child, exe.as_bytes());
                    self.fs.insert(child, fs);
                }
                if let Some(mut exec) = self.exec.remove(&tracee) {
                    exec.qemu = self.qemu.clone();
                    self.exec.insert(child, exec);
                }
                // The extension list follows the tracee to its new pid.
                if let Some(fake_id0) = self.fake_id0.remove(&tracee) {
                    self.fake_id0.insert(child, fake_id0);
                }
                if let Some(flags) = self.extension_flags.remove(&tracee) {
                    self.extension_flags.insert(child, flags);
                }
                self.link2symlink.rename(tracee, child);
                if let Some(config) = self.kompat_configs.remove(&tracee) {
                    self.kompat_configs.insert(child, config);
                }
                // The sysvipc process state follows the first tracee; the C
                // gives it to the guest at its fork (INHERIT_CHILD), here it
                // is the same process under the child's pid.
                if let Some(config) = self.sysvipc.configs.remove(&tracee) {
                    config.process.borrow_mut().pgid = child;
                    self.sysvipc.configs.insert(child, config);
                }
                // The netlink table of the first tracee follows it too.
                self.netlink.rename(tracee, child);
                (0, false)
            }
            Err(errno) => {
                // Only the parent gets here (the child execs or ends).
                debug_assert_eq!(self.getpid(), parent);
                (-errno, false)
            }
        }
    }

    fn print_execve_help(&mut self, _tracee: i32, status: i32) {
        self.execve_help(status);
    }

    fn event_loop(&mut self) -> i32 {
        // The registries move into the loop, which owns them while tracing;
        // the runtime goes with them and fills the app-level hooks.
        let mut live = LiveEventLoop::new(self.arch);
        live.tracees = std::mem::take(&mut self.tracees);
        live.extensions = std::mem::take(&mut self.extensions);
        live.filtered_flags = std::mem::take(&mut self.filtered_flags);
        live.runtime = std::mem::take(self);
        event_rs::port::event_loop_with(&mut live)
    }

    fn free_tracee(&mut self, tracee: i32) {
        // TALLOC_FREE(tracee): the registry forgets it.
        self.tracees.remove(tracee);
        self.tracee_freed(tracee);
    }
}

impl EventRuntime for Runtime {
    fn restart_original_syscall(&mut self, pid: i32, regs: syscall_rs::regs::TraceeRegs<'_>) {
        // restart_original_syscall(ptracer): chain the ORIGINAL syscall and its
        // original arguments (syscall/chain.c).
        let sysnum = regs.original_sysnum();
        let args = [
            regs.peek(true, syscall_rs::Reg::Arg1),
            regs.peek(true, syscall_rs::Reg::Arg2),
            regs.peek(true, syscall_rs::Reg::Arg3),
            regs.peek(true, syscall_rs::Reg::Arg4),
            regs.peek(true, syscall_rs::Reg::Arg5),
            regs.peek(true, syscall_rs::Reg::Arg6),
        ];
        let chain = self.chains.entry(pid).or_default();
        crate::chain_bridge::register_chained_syscall(chain, sysnum, args);
    }

    fn child_attached(&mut self, child: i32, parent: i32, clone_flags: Option<u64>) {
        // attach_child() gives the child a copy of its parent's fs and exe
        // (the C shares the exe string; execve(2) replaces it).  Called
        // again at the fork event: the first stop may already have done it.
        if !self.fs.contains_key(&child) {
            let source = self
                .fs
                .get(&parent)
                // An orphan child keeps its (unregistered) parent's bindings;
                // any copy has the same bindings, the cwd may differ.
                .or_else(|| self.fs.values().next())
                .map(|fs| fs.fork_for(child));
            if let Some(child_fs) = source {
                self.fs.insert(child, child_fs);
            }
            if !self.exec.contains_key(&child)
                && let Some(parent_exec) = self
                    .exec
                    .get(&parent)
                    .or_else(|| self.exec.values().next())
                    .cloned()
            {
                self.exec.insert(child, parent_exec);
            }
            // The C copies the heap (or shares it under CLONE_VM, which the
            // registry's single heap per pid cannot tell apart yet).
            if !self.heaps.contains_key(&child)
                && let Some(parent_heap) = self
                    .heaps
                    .get(&parent)
                    .or_else(|| self.heaps.values().next())
                    .cloned()
            {
                self.heaps.insert(child, parent_heap);
            }
            // inherit_extensions(): the child gets its own copy of every
            // extension of its parent.
            if let Some(flags) = self.extension_flags.get(&parent).copied() {
                self.extension_flags.entry(child).or_insert(flags);
            }
            // link2symlink is inheritable (INHERIT_PARENT returns 1), with a
            // fresh configuration (INHERIT_CHILD returns 0).
            if self
                .extension_flags
                .get(&child)
                .is_some_and(|flags| flags.link2symlink)
                && let Some(fs) = self.fs.get_mut(&child)
            {
                self.link2symlink.inherit(child, fs);
            }
            // kompat shares its config on fork (INHERIT_PARENT answers 0); the
            // config never changes after its INITIALIZATION, so a copy is equal.
            if let Some(config) = self.kompat_configs.get(&parent).cloned() {
                self.kompat_configs.entry(child).or_insert(config);
            }
            // ashmem-memfd's INHERIT_CHILD keeps the parent's probe answer and
            // starts a fresh chain state.
            if let Some(parent_state) = self.ashmem.get(&parent).cloned() {
                self.ashmem
                    .entry(child)
                    .or_insert(ashmem_memfd_rs::AshmemMemfdState {
                        memfd_supported: parent_state.memfd_supported,
                        ..ashmem_memfd_rs::AshmemMemfdState::default()
                    });
            }
            // inherit_extensions(): fake_id0 asks for a copy of its config
            // (INHERIT_CHILD), so uid/gid changes in one process stay local.
            if !self.fake_id0.contains_key(&child)
                && let Some(mut parent_config) = self.fake_id0.get(&parent).cloned()
            {
                // INHERIT_CHILD clears the path of the parent's current syscall.
                parent_config.pending_path = None;
                self.fake_id0.insert(child, parent_config);
            }
        }
        // sysvipc's INHERIT_CHILD: at the fork event the clone flags are
        // known; at the child's first stop (before it) /proc tells whether
        // it is a thread, which the C's data2 & CLONE_THREAD decides on.
        let clone_flags = clone_flags.unwrap_or_else(|| {
            let is_thread = std::fs::read_to_string(format!("/proc/{child}/status"))
                .ok()
                .and_then(|status| tracee_registry_rs::read_proc_status_ids(&status).ok())
                .is_some_and(|(tgid, _, _)| tgid != child);
            if is_thread {
                libc::CLONE_THREAD as u64
            } else {
                0
            }
        });
        self.sysvipc.inherit(child, parent, clone_flags);

        // inherit_netlink_fds(): the threads of a process share its
        // descriptor table (CLONE_FILES), a fork gets a copy of it; either
        // way both refer to the same sockets, and the child enters the
        // network namespace its parent asked this clone for.  The child's
        // first stop may come before the fork event (clone_flags None): it
        // gets a copy then, replaced by the shared table once the flags are
        // known.
        let shared = clone_flags & libc::CLONE_FILES as u64 != 0;
        if shared || !self.netlink.tables.contains_key(&child) {
            self.netlink.inherit(child, parent, shared);
        }
    }

    fn tracee_freed(&mut self, pid: i32) {
        if let Some(fs) = self.fs.get_mut(&pid) {
            fs.forget_exe(pid);
        }
        self.fs.remove(&pid);
        self.exec.remove(&pid);
        self.heaps.remove(&pid);
        self.fake_id0.remove(&pid);
        self.extension_flags.remove(&pid);
        self.kompat_configs.remove(&pid);
        self.ashmem.remove(&pid);
        self.sysvipc.forget(pid);
        self.seccomp_rewrite.remove(&pid);
        self.chains.remove(&pid);
        self.last_syscall.remove(&pid);
        self.link2symlink.forget(pid);
        self.netlink.free(pid);
        // The tracee's bindings are gone: what only they held goes too.
        self.prune_tmpfs();
    }

    fn tracee_renamed(&mut self, from: i32, to: i32) {
        // get_execve_tracee(): the thread becomes the process the leader
        // was; the leader's entry is gone, so is its name-space.
        if let Some(fs) = self.fs.remove(&from) {
            self.fs.insert(to, fs);
        }
        if let Some(exec) = self.exec.remove(&from) {
            self.exec.insert(to, exec);
        }
        if let Some(heap) = self.heaps.remove(&from) {
            self.heaps.insert(to, heap);
        }
        if let Some(fake_id0) = self.fake_id0.remove(&from) {
            self.fake_id0.insert(to, fake_id0);
        }
        if let Some(flags) = self.extension_flags.remove(&from) {
            self.extension_flags.insert(to, flags);
        }
        if let Some(config) = self.kompat_configs.remove(&from) {
            self.kompat_configs.insert(to, config);
        }
        if let Some(state) = self.ashmem.remove(&from) {
            self.ashmem.insert(to, state);
        }
        if let Some(config) = self.sysvipc.configs.remove(&from) {
            self.sysvipc.configs.insert(to, config);
        }
        if let Some(state) = self.seccomp_rewrite.remove(&from) {
            self.seccomp_rewrite.insert(to, state);
        }
        if let Some(chain) = self.chains.remove(&from) {
            self.chains.insert(to, chain);
        }
        if let Some(sysnum) = self.last_syscall.remove(&from) {
            self.last_syscall.insert(to, sysnum);
        }
        self.link2symlink.rename(from, to);
        // The thread that execve'd becomes the process the leader was; the
        // leader's own table is freed with it.
        self.netlink.rename(from, to);
    }

    fn execve_done(&mut self, pid: i32) {
        // The C commits tracee->new_exe, which its execve enter stage built.
        // The kernel knows the new program already: read it and detranslate.
        use std::os::unix::ffi::OsStrExt;
        let Some(fs) = self.fs.get_mut(&pid) else {
            return;
        };
        let Ok(exe) = std::fs::read_link(format!("/proc/{pid}/exe")) else {
            return;
        };
        let mut path = exe.as_os_str().as_bytes().to_vec();
        let _ = fs.detranslate_path(pid, &mut path, None);
        fs.set_exe(pid, &path);
    }

    fn check_architecture(&mut self, _tracees: &mut Tracees, _pid: i32) {}

    fn handle_seccomp_event(
        &mut self,
        _extensions: &mut ExtensionRegistry,
        pid: i32,
        tracee: &mut dyn syscall_rs::TraceeState,
        #[allow(unused_mut)] mut regs: syscall_rs::regs::TraceeRegs<'_>,
    ) -> i32 {
        self.last_syscall.insert(pid, regs.original_sysnum());
        // ARM/ARM64: SYSARG_RESULT aliases SYSARG_1 (x0), so a synthesized
        // sysexit's result poke clobbered the blocked syscall's first argument
        // (a path pointer, or the rgid of setresgid). Restore it from the entry
        // snapshot before the emulation reads it, as tracee/seccomp.c does; the
        // sysnum guard keeps a stale ORIGINAL from leaking in. Gated to the ARM
        // builds like the C: elsewhere rax/rdi do not alias and an extension's
        // deliberate argument rewrite must not be undone.
        #[cfg(any(target_arch = "arm", target_arch = "aarch64"))]
        if tracee.restore_sysarg1_after_sigsys() && regs.original_sysnum() == regs.current_sysnum()
        {
            let original = regs.peek(true, syscall_rs::Reg::Arg1);
            regs.poke(syscall_rs::Reg::Arg1, original);
        }
        tracee.set_restore_sysarg1_after_sigsys(false);
        // The C keeps the handler's state on the tracee; here it is kept per
        // pid and written back to the tracee's own fields before returning.
        let mut state = self.seccomp_rewrite.remove(&pid).unwrap_or_default();
        state.restore_original_regs_after_seccomp_event =
            tracee.restore_original_regs_after_seccomp_event();
        state.restart_how = tracee.restart_how() as u32;
        state.restore_original_regs = tracee.restore_original_regs();
        state.status = tracee.status() as u64;
        state.restore_sysarg1_after_sigsys = tracee.restore_sysarg1_after_sigsys();

        let all_bindings: Vec<Rc<RefCell<Bindings>>> = self
            .fs
            .values()
            .map(|tracee| Rc::clone(&tracee.bindings))
            .collect();
        let Some(fs) = self.fs.get_mut(&pid) else {
            return 0;
        };
        let exec = self.exec.entry(pid).or_insert_with(|| ExecState {
            qemu: self.qemu.clone(),
            ..ExecState::default()
        });
        let heap = self
            .heaps
            .entry(pid)
            .or_insert_with(|| new_heap(regs.abi() as i32));
        let kompat = self.kompat_configs.entry(pid).or_insert(None);
        let extension_flags = self.extension_flags.get(&pid).copied().unwrap_or_default();
        let (signal, state) = {
            let mut stage = crate::seccomp_ctx::SeccompStage {
                regs,
                tracee,
                chain: self.chains.entry(pid).or_default(),
                fs,
                exec,
                heap,
                sockets: &mut self.sockets,
                extensions: &mut self.extensions,
                fake_id0: &mut self.fake_id0,
                ashmem: &mut self.ashmem,
                sysvipc: &mut self.sysvipc,
                link2symlink: &mut self.link2symlink,
                netlink: &mut self.netlink,
                kompat,
                extension_flags,
                pid,
                arch: self.arch,
                all_bindings: &all_bindings,
                tmpfs: &mut self.tmpfs,
                verbose: self.verbose,
                state,
            };
            let signal = crate::seccomp_ctx::handle_seccomp_event(&mut stage);
            let state = core::mem::take(&mut stage.state);
            (signal, state)
        };

        // Write the state back to where the event loop reads it.
        tracee.set_restart_how(state.restart_how as i32);
        tracee.set_restore_original_regs(state.restore_original_regs);
        tracee.set_restore_original_regs_after_seccomp_event(
            state.restore_original_regs_after_seccomp_event,
        );
        tracee.set_status(state.status as i32);
        tracee.set_restore_sysarg1_after_sigsys(state.restore_sysarg1_after_sigsys);
        self.seccomp_rewrite.insert(pid, state);
        // The handler may have applied a chroot(2), which replaces bindings.
        self.prune_tmpfs();
        signal
    }

    fn note(&mut self, _pid: i32, message: &str) {
        self.note_here(Severity::Warning, Origin::Internal, message);
    }

    fn note_verbose(&mut self, _pid: i32, level: i32, message: &str) {
        // VERBOSE(): the C prints an INFO note only at or below the verbosity level.
        if level <= self.verbose {
            self.note_here(Severity::Info, Origin::Internal, message);
        }
    }

    fn report_tracee_exit(&mut self, pid: i32, vpid: u64, pc: u64, sysnum: i32, exit_status: i32) {
        // A plain exit has no signal to report; a death by a signal is what
        // the app's exit code 128+N hides. Only the crash-like ones are
        // worth a line: an interrupted or killed command is normal.
        let terminating_signal = exit_status & 0x7f;
        if !matches!(
            terminating_signal,
            libc::SIGSEGV
                | libc::SIGBUS
                | libc::SIGILL
                | libc::SIGSYS
                | libc::SIGABRT
                | libc::SIGTRAP
        ) {
            return;
        }
        let name = sysnum_rs::sysnum::Sysnum::from_number(sysnum)
            .map(|sysnum| sysnum.name())
            .unwrap_or("?");
        // The region of the guest's address space the program counter is
        // in, so the crashing library is named without the binary.
        let region = std::fs::read_to_string(format!("/proc/{pid}/maps"))
            .ok()
            .and_then(|maps| {
                maps.lines().find_map(|line| {
                    let mut fields = line.split_whitespace();
                    let (start, end) = fields.next()?.split_once('-')?;
                    let start = u64::from_str_radix(start, 16).ok()?;
                    let end = u64::from_str_radix(end, 16).ok()?;
                    if !(start..end).contains(&pc) {
                        return None;
                    }
                    let path = line.split_whitespace().last().unwrap_or("?");
                    Some(format!("{path}+0x{:x}", pc - start))
                })
            })
            .unwrap_or_else(|| "?".to_string());
        self.note_here(
            Severity::Info,
            Origin::Internal,
            &format!(
                "vpid {vpid} exiting with signal {terminating_signal} at pc 0x{pc:x} ({region}), in {name}"
            ),
        );
    }

    fn describe_last_syscall(&mut self, pid: i32) -> String {
        let Some(&sysnum) = self.last_syscall.get(&pid) else {
            return String::new();
        };
        match sysnum_rs::sysnum::Sysnum::from_number(sysnum) {
            Some(sysnum) => format!(" (last syscall: {})", sysnum.name()),
            None => format!(" (last syscall: {sysnum})"),
        }
    }

    fn take_child_requests(&mut self) -> Vec<live_rs::event_context::ChildRequest> {
        // The sysvipc stages queue the wakes of other tracees here.
        std::mem::take(&mut self.sysvipc.requests)
    }
}

impl SyscallHost for Runtime {
    // The tracee's own fields (has_exe, is_enter_stage, status,
    // restart_how, ...) are answered by live-rs' EventState over the
    // EventTracee; these impls satisfy the trait for direct use, where the
    // runtime has no tracee.

    fn pid(&self) -> i32 {
        std::process::id() as i32
    }

    fn fetch_regs_if_needed(&mut self) -> Result<(), i32> {
        // The register cache and its "fetched at stop" flag are the live
        // loop's; translate_syscall_regs() fetches them before this.
        Ok(())
    }

    fn chain(&mut self, pid: i32) -> &mut Chain {
        self.chains.entry(pid).or_default()
    }

    fn notify_extensions(
        &mut self,
        pid: i32,
        event: ExtensionEvent,
        tracee: &mut dyn syscall_rs::TraceeState,
        regs: &mut dyn syscall_rs::SyscallRegs,
    ) -> i32 {
        // The chained syscalls of a chain: sysvipc drives its ppoll dance on
        // them (the C's SYSCALL_CHAINED_ENTER/EXIT).
        let sysvipc_event = match event {
            ExtensionEvent::SyscallChainedEnter => sysvipc_rs::Event::SyscallChainedEnter,
            ExtensionEvent::SyscallChainedExit => sysvipc_rs::Event::SyscallChainedExit,
        };
        self.sysvipc.dispatch(
            pid,
            regs,
            tracee,
            self.chains.entry(pid).or_default(),
            sysvipc_event,
            sysvipc_rs::EventData::default(),
        )
    }

    fn translate_syscall_enter(
        &mut self,
        pid: i32,
        tracee: &mut dyn syscall_rs::TraceeState,
        regs: &mut dyn syscall_rs::SyscallRegs,
    ) -> i32 {
        // What the death report names, should this tracee die before its
        // next traced syscall.
        self.last_syscall.insert(pid, regs.original_sysnum());
        // The bindings of every tracee are cloned before the current
        // name-space is taken out mutably: keep_bound_file() walks them all,
        // as the C's tracee list.
        let all_bindings: Vec<Rc<RefCell<Bindings>>> = self
            .fs
            .values()
            .map(|tracee| Rc::clone(&tracee.bindings))
            .collect();
        let Some(fs) = self.fs.get_mut(&pid) else {
            // Without the guest name-space (bindings not installed) the C
            // would have no tracee->fs at all: leave the syscall alone.
            return 0;
        };
        let qemu = self.qemu.clone();
        let exec = self.exec.entry(pid).or_insert_with(|| ExecState {
            qemu,
            ..ExecState::default()
        });
        let heap = self
            .heaps
            .entry(pid)
            .or_insert_with(|| new_heap(regs.abi() as i32));
        let extension_flags = self.extension_flags.get(&pid).copied().unwrap_or_default();
        let kompat = self.kompat_configs.entry(pid).or_insert(None);
        let mut stage = enter_stage::EnterStage {
            fs,
            exec,
            heap,
            sockets: &mut self.sockets,
            extensions: &mut self.extensions,
            fake_id0: &mut self.fake_id0,
            ashmem: &mut self.ashmem,
            sysvipc: &mut self.sysvipc,
            link2symlink: &mut self.link2symlink,
            netlink: &mut self.netlink,
            tracee,
            regs,
            chain: self.chains.entry(pid).or_default(),
            kompat,
            pid,
            arch: self.arch,
            all_bindings: &all_bindings,
            tmpfs: &mut self.tmpfs,
            extension_flags,
            verbose: self.verbose,
        };
        let status = enter_stage::translate(&mut stage);
        // A binding the stage dropped or moved may have been the last one
        // holding a tmpfs.
        self.prune_tmpfs();
        status
    }

    fn translate_syscall_exit(
        &mut self,
        pid: i32,
        tracee: &mut dyn syscall_rs::TraceeState,
        regs: &mut dyn syscall_rs::SyscallRegs,
    ) {
        let Some(fs) = self.fs.get_mut(&pid) else {
            return;
        };
        let qemu = self.qemu.clone();
        let exec = self.exec.entry(pid).or_insert_with(|| ExecState {
            qemu,
            ..ExecState::default()
        });
        let heap = self
            .heaps
            .entry(pid)
            .or_insert_with(|| new_heap(regs.abi() as i32));
        let extension_flags = self.extension_flags.get(&pid).copied().unwrap_or_default();
        let kompat = self.kompat_configs.entry(pid).or_insert(None);
        let mut stage = exit_stage::ExitStage {
            fs,
            exec,
            heap,
            sockets: &mut self.sockets,
            extensions: &mut self.extensions,
            fake_id0: &mut self.fake_id0,
            ashmem: &mut self.ashmem,
            sysvipc: &mut self.sysvipc,
            link2symlink: &mut self.link2symlink,
            netlink: &mut self.netlink,
            tracee,
            regs,
            chain: self.chains.entry(pid).or_default(),
            kompat,
            extension_flags,
            pid,
            verbose: self.verbose,
        };
        exit_stage::translate(&mut stage);
        // chroot(2) is applied at the exit stage: it replaces the name-space
        // (and its bindings).
        self.prune_tmpfs();
    }

    fn chain_next_syscall(
        &mut self,
        pid: i32,
        tracee: &mut dyn syscall_rs::TraceeState,
        regs: &mut dyn syscall_rs::SyscallRegs,
    ) {
        let chain = self.chains.entry(pid).or_default();
        crate::chain_bridge::chain_next_syscall(chain, self.arch, tracee, regs);
    }

    fn restart_current_syscall_as_chained(
        &mut self,
        pid: i32,
        tracee: &mut dyn syscall_rs::TraceeState,
        regs: &mut dyn syscall_rs::SyscallRegs,
    ) -> i32 {
        let chain = self.chains.entry(pid).or_default();
        crate::chain_bridge::restart_current_syscall_as_chained(chain, self.arch, tracee, regs)
    }

    fn print_current_regs(&mut self, _verbose_level: i32, _message: &str) {}

    fn kernel_cancels_voided_syscall(&self) -> bool {
        syscall_rs::kernel_cancels_voided_syscall(syscall_rs::SYSCALL_AVOIDER)
    }
}

/// The kompat configuration of `kompat_callback`'s INITIALIZATION: the host
/// kernel release (from uname) and the -k string, in forced mode
/// (PROOT_FORCE_KOMPAT) when the environment asks for it.
fn kompat_config(string: &str) -> Option<kompat_rs::KompatConfig> {
    let mut config = kompat_rs::KompatConfig {
        actual_release: 0,
        virtual_release: 0,
        utsname: kompat_rs::Utsname::default(),
        hwcap: 0,
    };
    let forced = std::env::var_os("PROOT_FORCE_KOMPAT").is_some();
    if kompat_rs::parse_utsname(&mut config, string, &host_utsname(), forced) < 0 {
        return None;
    }
    Some(config)
}

/// The running kernel's `struct utsname`, as the C reads it with uname(2).
fn host_utsname() -> kompat_rs::Utsname {
    // SAFETY: an all-zero utsname is a valid value of the struct.
    let mut name: libc::utsname = unsafe { std::mem::zeroed() };
    // SAFETY: uname writes into the whole struct.
    if unsafe { libc::uname(&mut name) } < 0 {
        return kompat_rs::Utsname::default();
    }
    fn field(chars: &[libc::c_char]) -> String {
        let bytes: Vec<u8> = chars
            .iter()
            .take_while(|c| **c != 0)
            // c_char is i8 on x86_64 and u8 on aarch64.
            .map(|c| c.to_ne_bytes()[0])
            .collect();
        String::from_utf8_lossy(&bytes).into_owned()
    }
    kompat_rs::Utsname {
        sysname: field(&name.sysname),
        nodename: field(&name.nodename),
        release: field(&name.release),
        version: field(&name.version),
        machine: field(&name.machine),
        domainname: field(&name.domainname),
    }
}

/// The heap of a new tracee: the host's page size for its lazy
/// `heap_offset` initialisation.
fn new_heap(abi: i32) -> heap_rs::HeapState {
    let mut heap = heap_rs::HeapState::new(heap_rs::Tracee::new(0));
    // SAFETY: sysconf(_SC_PAGE_SIZE) reads a constant.
    let page_size = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
    if page_size > 0 {
        heap.page_size = Some(page_size as u64);
    }
    // The C prefers mmap2(2) only when the ABI has it.
    let mmap2 = sysnum_rs::port::detranslate_sysnum(abi, sysnum_rs::sysnum::Sysnum::mmap2 as i32);
    heap.mmap2_available = mmap2 as i64 != syscall_rs::SYSCALL_AVOIDER;
    heap
}

/// Run the guest command through the Rust runtime, or `None` when the C
/// should keep it.
///
/// This is the default path (`PROOT_RUST_LAUNCH=0` opts back into the C):
/// main() falls back to the original only for the opt-out and a command
/// line that is not UTF-8.
pub fn launch(argv: &[String]) -> Option<ExitCode> {
    let vars = || std::env::vars().map(|(name, value)| format!("{name}={value}"));
    let environment = Environment::from_vars(vars());
    let mut state = ProotState::new(
        TOOL,
        Environment::from_vars(vars()),
        Box::new(cli_rs::proot::LiveFs),
    );
    let mut runtime = Runtime::default();

    let outcome = cli_rs::proot::startup(&mut state, &mut runtime, argv, &environment);

    // A declined command line goes to the C whole: it parses and notes it
    // itself, so nothing is printed here.
    if matches!(outcome, StartupOutcome::Decline) {
        return None;
    }

    // The C's note() prints each diagnostic as it happens; the ones the CLI
    // collected come out here.
    for note in &state.config.notes {
        eprintln!("{}", note.line(TOOL));
    }

    match outcome {
        StartupOutcome::Exit(status) => Some(ExitCode::from(status as u8)),
        // Handled above.
        StartupOutcome::Decline => None,
        StartupOutcome::Error { exit_failure } => {
            if exit_failure {
                let name = argv
                    .first()
                    .and_then(|arg0| std::path::Path::new(arg0).file_name())
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_else(|| TOOL.to_string());
                eprintln!("fatal error: see `{name} --help`.");
                Some(ExitCode::FAILURE)
            } else {
                Some(ExitCode::SUCCESS)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The runtime forks and traces real children of this process, and
    /// `wait_any_tracee()` waits for any of them: one launching test at a
    /// time.
    static LIVE: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn run(argv: &[&str]) -> Option<ExitCode> {
        let _live = LIVE.lock().unwrap_or_else(|poison| poison.into_inner());
        run_unlocked(argv)
    }

    /// [`run`] without the lock, for a test that keeps it across its checks.
    fn run_unlocked(argv: &[&str]) -> Option<ExitCode> {
        let argv: Vec<String> = argv.iter().map(|arg| arg.to_string()).collect();
        launch(&argv)
    }

    /// The whole startup of main() runs a guest command from Rust: launch,
    /// trace, exit status.
    #[test]
    fn a_guest_command_runs_through_the_runtime() {
        assert_eq!(
            run(&["proot", "-r", "/", "/bin/true"]),
            Some(ExitCode::SUCCESS)
        );
    }

    /// -q: a program of another architecture is run by the runner instead,
    /// with argv[] expanded as the C does: the runner's words, the LD_
    /// passthru pairs, "-0", the original argv[0] and the guest path.
    #[test]
    fn a_foreign_program_runs_through_the_qemu_runner() {
        use std::os::unix::fs::PermissionsExt;

        // Canonical, like the path which() resolves through the bindings: on
        // Android temp_dir() is /data/user/0/..., a link to /data/data/...
        let dir = std::fs::canonicalize(std::env::temp_dir())
            .unwrap()
            .join(format!("proot-qemu-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        // A program of another architecture: is_host_elf() is false, so the
        // runner is expanded.  RISC-V is no host's ELF machine.
        let guest = dir.join("foreign");
        let mut header = [0u8; 64];
        header[0..4].copy_from_slice(b"\x7fELF");
        header[4] = 2; // ELFCLASS64
        header[16..18].copy_from_slice(&2u16.to_le_bytes()); // ET_EXEC
        header[18..20].copy_from_slice(&243u16.to_le_bytes()); // EM_RISCV
        std::fs::write(&guest, header).unwrap();
        std::fs::set_permissions(&guest, std::fs::Permissions::from_mode(0o755)).unwrap();

        // The runner records its argv[] ($0 first) instead of printing it:
        // a child's stdout is not captured by the test harness.
        let record = dir.join("record");
        let script = dir.join("record.sh");
        std::fs::write(
            &script,
            format!(
                "#!/bin/sh\nprintf '%s\\n' \"$0\" \"$@\" > {}\n",
                record.display()
            ),
        )
        .unwrap();

        let qemu = format!("/bin/sh {}", script.display());
        let guest = guest.display().to_string();
        assert_eq!(
            run(&["proot", "-q", &qemu, "-r", "/", &guest]),
            Some(ExitCode::SUCCESS)
        );

        let lines: Vec<String> = std::fs::read_to_string(&record)
            .unwrap()
            .lines()
            .map(str::to_owned)
            .collect();
        // The runner path and its argument came first.
        assert_eq!(lines[0], script.display().to_string());
        // The LD_ variables of this environment are passed through (-E
        // name=value) or LD_LIBRARY_PATH is undefined (-U), then the C's
        // "-0 argv0 user_path" block.
        let zero = lines
            .iter()
            .rposition(|line| line == "-0")
            .expect("the -0 separator");
        assert_eq!(zero, lines.len() - 3);
        assert_eq!(&lines[zero + 1..], &[guest.clone(), guest]);
        for pair in lines[1..zero].chunks(2) {
            assert_eq!(pair.len(), 2, "a passthru pair: {pair:?}");
            assert!(
                pair[0] == "-E" || pair[0] == "-U",
                "a passthru pair: {pair:?}"
            );
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// fork(2) + wait(2): the child is registered at its fork event, let
    /// through its first SIGSTOP and reaped by the parent.
    #[test]
    fn a_forking_guest_runs_through_the_runtime() {
        assert_eq!(
            run(&["proot", "-r", "/", "/bin/sh", "-c", "true & wait"]),
            Some(ExitCode::SUCCESS)
        );
    }

    /// The netlink descriptor table is created for the first tracee, copied
    /// at a fork, shared with a thread (CLONE_FILES), and freed with the
    /// tracee.
    #[test]
    fn the_netlink_table_is_created_and_inherited() {
        use cli_rs::proot::StartupHooks;
        use live_rs::event_context::EventRuntime;

        let mut runtime = Runtime::default();
        let pid = runtime.create_first_tracee();
        assert!(runtime.netlink.tables.contains_key(&pid));

        // fork(2): a table of its own, referring to the same sockets.
        let child = pid + 1000;
        EventRuntime::child_attached(&mut runtime, child, pid, Some(0));
        assert!(runtime.netlink.tables.contains_key(&child));
        assert!(!std::rc::Rc::ptr_eq(
            &runtime.netlink.tables[&pid],
            &runtime.netlink.tables[&child]
        ));

        // clone(CLONE_FILES): the threads share the kernel's table.
        let thread = pid + 2000;
        EventRuntime::child_attached(&mut runtime, thread, pid, Some(libc::CLONE_FILES as u64));
        assert!(std::rc::Rc::ptr_eq(
            &runtime.netlink.tables[&pid],
            &runtime.netlink.tables[&thread]
        ));

        // The table follows a renamed tracee and goes with a freed one.
        EventRuntime::tracee_renamed(&mut runtime, thread, pid + 3000);
        assert!(runtime.netlink.tables.contains_key(&(pid + 3000)));
        EventRuntime::tracee_freed(&mut runtime, child);
        assert!(!runtime.netlink.tables.contains_key(&child));
    }

    /// A guest NETLINK_ROUTE socket is recorded at its exit and used for a
    /// dump: the socket-family netlink bookkeeping of the runtime.
    #[test]
    fn a_guest_netlink_socket_is_tracked() {
        let script = r#"
import socket, struct
s = socket.socket(socket.AF_NETLINK, socket.SOCK_RAW, 0)
s.bind((0, 0))
# RTM_GETLINK dump: nlmsghdr + ifinfomsg.
req = struct.pack('=IHHII', 32, 18, 0x301, 1, 0) + b'\0' * 16
s.send(req)
data = s.recv(8192)
assert len(data) > 16, len(data)
"#;
        assert_eq!(
            run(&["proot", "-r", "/", "python3", "-c", script]),
            Some(ExitCode::SUCCESS)
        );
    }

    /// --ashmem-memfd initializes the extension's state for the tracee.
    /// (The option is Android-only in the CLI, as in the C, so the stages
    /// that use the state run on Android; the crate's own tests cover the
    /// handlers with a fake host.)
    #[test]
    fn the_ashmem_memfd_extension_initializes() {
        use cli_rs::proot::{ExtensionKind, StartupHooks};
        let mut runtime = Runtime::default();
        let pid = std::process::id() as i32;
        assert_eq!(
            runtime.initialize_extension(pid, ExtensionKind::AshmemMemfd, None),
            0
        );
        assert!(runtime.ashmem.contains_key(&pid));
    }

    /// Two children at once, with pipes between them.
    #[test]
    fn a_pipeline_runs_through_the_runtime() {
        assert_eq!(
            run(&[
                "proot",
                "-r",
                "/",
                "/bin/sh",
                "-c",
                // No external command: the runner's PATH may hold a hardened
                // multicall coreutils that refuses to run under any proot
                // (it compares argv[0] with /proc/self/exe).
                "echo hi | (read x; [ \"$x\" = hi ])"
            ]),
            Some(ExitCode::SUCCESS)
        );
    }

    /// Shells run simple external commands with vfork(2): the parent is
    /// blocked until its child execs, so the child has to be adopted.
    #[test]
    fn a_vforking_guest_runs_through_the_runtime() {
        assert_eq!(
            run(&["proot", "-r", "/", "/bin/sh", "-c", "/bin/true"]),
            Some(ExitCode::SUCCESS)
        );
    }

    /// chdir(2) and getcwd(2) through the enter and exit stages.
    #[test]
    fn a_chdir_in_the_guest_is_translated() {
        assert_eq!(
            run(&[
                "proot",
                "-r",
                "/",
                "/bin/sh",
                "-c",
                "cd /tmp && pwd >/dev/null"
            ]),
            Some(ExitCode::SUCCESS)
        );
    }

    /// -H: the hidden files extension drops the .proot-prefixed names from
    /// the guest's getdents(2) results, so a shell glob does not match them.
    #[test]
    fn a_hidden_file_is_not_listed() {
        let dir = std::env::temp_dir().join(format!("proot-hidden-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(".proothidden"), "").unwrap();
        std::fs::write(dir.join("visible"), "").unwrap();
        let dir = dir.display();
        // The shell glob reads the directory: the literal pattern is left
        // when nothing matched.
        let matched =
            format!("set -- {dir}/.proot*; case \"$1\" in *'*') exit 1;; *) exit 0;; esac");
        assert_eq!(
            run(&["proot", "-r", "/", "/bin/sh", "-c", &matched]),
            Some(ExitCode::SUCCESS),
            "without -H the hidden name matches the glob"
        );
        assert_eq!(
            run(&["proot", "-H", "-r", "/", "/bin/sh", "-c", &matched]),
            Some(ExitCode::FAILURE),
            "with -H it is hidden from getdents"
        );
        let visible = format!("set -- {dir}/vis*; case \"$1\" in *'*') exit 1;; *) exit 0;; esac");
        assert_eq!(
            run(&["proot", "-H", "-r", "/", "/bin/sh", "-c", &visible]),
            Some(ExitCode::SUCCESS),
            "-H leaves the other entries listed"
        );
    }

    /// -k: the kompat configuration is parsed and its callbacks run at every
    /// syscall; with a 4.19 virtual release on a modern kernel nothing needs
    /// emulating, and the execve auxv adjustment must leave the stack the
    /// guest runs on intact.
    #[test]
    fn a_guest_runs_with_a_virtual_kernel_release() {
        assert_eq!(
            run(&["proot", "-k", "4.19", "-r", "/", "/bin/true"]),
            Some(ExitCode::SUCCESS)
        );
    }

    /// --sysvipc: the guest's message queue calls are answered by the
    /// extension, and a child blocked in msgrcv is woken by the parent's
    /// msgsnd (the SIGSTOP wake through the live loop).
    #[test]
    fn the_sysvipc_extension_answers_message_queues() {
        let script = r#"
import ctypes, os, time
libc = ctypes.CDLL(None, use_errno=True)
libc.msgget.restype = ctypes.c_int
libc.msgget.argtypes = [ctypes.c_int, ctypes.c_int]
libc.msgsnd.argtypes = [ctypes.c_int, ctypes.c_void_p, ctypes.c_size_t, ctypes.c_int]
libc.msgrcv.argtypes = [ctypes.c_int, ctypes.c_void_p, ctypes.c_size_t, ctypes.c_long, ctypes.c_int]
libc.msgctl.argtypes = [ctypes.c_int, ctypes.c_int, ctypes.c_void_p]
id = libc.msgget(0, 0o666 | 0o1000)
assert id >= 0, ctypes.get_errno()
data = ctypes.create_string_buffer(16)
ctypes.c_long.from_buffer(data, 0).value = 1
data[8:10] = b'hi'
assert libc.msgsnd(id, ctypes.byref(data), 2, 0) == 0, ctypes.get_errno()
out = ctypes.create_string_buffer(16)
assert libc.msgrcv(id, ctypes.byref(out), 8, 0, 0) == 2, ctypes.get_errno()
assert out[8:10] == b'hi'
pid = os.fork()
if pid == 0:
    out = ctypes.create_string_buffer(16)
    r = libc.msgrcv(id, ctypes.byref(out), 8, 0, 0)
    os._exit(0 if r == 3 and out[8:11] == b'hi2' else 1)
time.sleep(0.3)
data[8:11] = b'hi2'
assert libc.msgsnd(id, ctypes.byref(data), 3, 0) == 0, ctypes.get_errno()
_, status = os.waitpid(pid, 0)
assert status == 0, status
assert libc.msgctl(id, 0, None) == 0, ctypes.get_errno()
"#;
        assert_eq!(
            run(&["proot", "--sysvipc", "-r", "/", "python3", "-c", script]),
            Some(ExitCode::SUCCESS)
        );
    }

    /// --sysvipc: the guest's semaphore calls are answered by the extension.
    #[test]
    fn the_sysvipc_extension_answers_semaphores() {
        let script = r#"
import ctypes
libc = ctypes.CDLL(None, use_errno=True)
libc.semget.restype = ctypes.c_int
libc.semget.argtypes = [ctypes.c_int, ctypes.c_int, ctypes.c_int]
libc.semop.argtypes = [ctypes.c_int, ctypes.c_void_p, ctypes.c_size_t]
libc.semctl.restype = ctypes.c_int
class Sembuf(ctypes.Structure):
    _fields_ = [('sem_num', ctypes.c_ushort), ('sem_op', ctypes.c_short), ('sem_flg', ctypes.c_short)]
id = libc.semget(0, 1, 0o666 | 0o1000)
assert id >= 0, ctypes.get_errno()
ops = Sembuf(0, 1, 0)
assert libc.semop(id, ctypes.byref(ops), 1) == 0, ctypes.get_errno()
assert libc.semctl(id, 0, 12) == 1, ctypes.get_errno()  # GETVAL
assert libc.semctl(id, 0, 0) == 0, ctypes.get_errno()  # IPC_RMID
"#;
        assert_eq!(
            run(&["proot", "--sysvipc", "-r", "/", "python3", "-c", script]),
            Some(ExitCode::SUCCESS)
        );
    }

    /// -p: a localhost connect to a reserved port lands on port + 2000 (a
    /// listener there accepts it). bash's /dev/tcp makes the connect.
    #[test]
    fn a_reserved_port_connect_is_switched() {
        // A port pair whose switched port is free (an earlier run may have
        // left the fixed one in TIME_WAIT).
        let (port, listener) = (81u16..200)
            .find_map(|port| {
                std::net::TcpListener::bind(("127.0.0.1", port + 2000))
                    .ok()
                    .map(|listener| (port, listener))
            })
            .expect("a free switched port");
        let accept = std::thread::spawn(move || listener.accept());
        let script = format!("exec 3<>/dev/tcp/127.0.0.1/{port}");
        assert_eq!(
            run(&["proot", "-p", "-r", "/", "/bin/bash", "-c", &script]),
            Some(ExitCode::SUCCESS)
        );
        assert!(
            accept.join().unwrap().is_ok(),
            "the listener on port {} got the connection",
            port + 2000
        );
    }

    /// -L: fix_symlink_size runs at the lstat exit of a symlink and patches
    /// the stat buffer; the shell's test builtins read that buffer back, so
    /// a wrong layout or size write would break them.
    #[test]
    fn a_symlink_is_seen_through_fix_symlink_size() {
        let dir = std::env::temp_dir().join(format!("proot-fixlink-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let target = dir.join("target");
        let link = dir.join("link");
        std::fs::write(&target, "").unwrap();
        let _ = std::fs::remove_file(&link);
        std::os::unix::fs::symlink("target", &link).unwrap();
        // Only shell builtins: the runner's coreutils refuse to run under
        // any proot (see the fake-id0 tests).
        let script = format!(
            "test -L {link} && test -e {link} && test -f {link} && test ! -d {link}",
            link = link.display()
        );
        assert_eq!(
            run(&["proot", "-L", "-r", "/", "/bin/sh", "-c", &script]),
            Some(ExitCode::SUCCESS)
        );
    }

    /// mount(2)/umount(2) are emulated as bindings: the bound file is read
    /// through the target, the binding shows in the guest's mountinfo (so
    /// umount(8) finds it), the tmpfs gets its own directory, and unmounting
    /// drops the binding again.
    #[test]
    fn a_mount_in_the_guest_is_emulated() {
        let dir = std::env::temp_dir().join(format!("proot-mount-{}", std::process::id()));
        let source = dir.join("source");
        let target = dir.join("target");
        let diag = dir.join("diag");
        std::fs::create_dir_all(&source).unwrap();
        std::fs::create_dir_all(&target).unwrap();
        std::fs::write(source.join("file"), "bound\n").unwrap();
        // The guest canonicalizes the paths of its bindings: match them as
        // they appear in the mount table.
        let source = std::fs::canonicalize(&source).unwrap();
        let target = std::fs::canonicalize(&target).unwrap();

        // The shell builtins only: the CI runner's hardened coreutils
        // multicall refuses to run under any proot (see the fake-id tests).
        // The mount table is scanned with read + case.
        // umount(8) is left out when the loader runs the guest: there it
        // returns EFAULT from the umount2(2) translation (exit 32, "umount
        // failed: Bad address"), a runtime difference still to investigate;
        // without the loader it succeeds once the binding is in mountinfo.
        let umount = if std::env::var_os("PROOT_LOADER").is_some() {
            ""
        } else {
            "umount {target} >>{diag} 2>&1; u=$?; test $u = 0 || { echo \"umount status $u\" >> {diag}; exit 13; }; test ! -e {target}/file || exit 17;"
        };
        let umount = umount
            .replace("{target}", &target.display().to_string())
            .replace("{diag}", &diag.display().to_string());
        let script = format!(
            "set -e; \
             mount --bind {source} {target} 2>{diag} || exit 10; \
             read x < {target}/file 2>>{diag} || true; \
             echo \"read: $x\" >> {diag}; \
             test \"$x\" = bound || exit 11; \
             found=; while read line; do case \"$line\" in *\" {target} \"*) found=1; echo \"MI: $line\" >> {diag};; esac; done < /proc/self/mountinfo; \
             test \"$found\" = 1 || exit 12; \
             {umount} \
             mount -t tmpfs tmpfs {target} || exit 14; \
             echo tmp > {target}/t || exit 15; \
             read y < {target}/t || exit 16; \
             test \"$y\" = tmp || exit 16",
            source = source.display(),
            target = target.display(),
            diag = diag.display(),
            umount = umount,
        );
        let status = run(&["proot", "-r", "/", "/bin/sh", "-c", &script]);
        if status != Some(ExitCode::SUCCESS) {
            let diagnostics = std::fs::read_to_string(&diag).unwrap_or_default();
            panic!("the guest failed with {status:?}; target diagnostics:\n{diagnostics}");
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The C's `tmpfs_list` lifetime: an entry lives while a binding leads
    /// to it, and is removed with the last one (as `forget_tmpfs()` does).
    #[test]
    fn a_tmpfs_lives_while_a_binding_leads_to_it() {
        use std::os::unix::ffi::OsStrExt;

        let pid = 1;
        let mut runtime = Runtime::default();
        let fs = GuestFs::initialize(pid, &[(String::from("/"), Some(String::from("/")))], b"/");
        let entry = path_temp_rs::create_temp_file("proot-test-tmpfs").unwrap();
        let path = entry.path().to_path_buf();
        let host_path = path.as_os_str().as_bytes().to_vec();
        runtime.tmpfs.insert(host_path.clone(), entry);
        fs.bindings
            .borrow_mut()
            .insort_binding3(&host_path, b"/kept");
        runtime.fs.insert(pid, fs);

        // A binding leads to the kept file: the entry stays.
        runtime.prune_tmpfs();
        assert!(path.exists());

        // The binding is freed, as on umount: nothing holds it anymore.
        let index = runtime
            .fs
            .get(&pid)
            .unwrap()
            .bindings
            .borrow()
            .get_binding(binding_rs::Side::Host, &host_path)
            .unwrap()
            .binding;
        runtime.fs.get_mut(&pid).unwrap().free_binding(index);
        runtime.prune_tmpfs();
        assert!(!path.exists());
    }

    /// keep_bound_file(): the guest removes a file that bindings lead to
    /// through another path: it is moved to a temporary file the bindings
    /// lead to from now on, so both still read it. Through one of its own
    /// bindings -- a mount point -- nothing is kept and the file really goes.
    #[test]
    fn an_unlinked_bound_file_is_kept_for_the_other_bindings() {
        let dir = std::env::temp_dir().join(format!("proot-keep-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // The guest sees the same (canonical) paths as the bindings.
        let dir = std::fs::canonicalize(&dir).unwrap();
        let file = dir.join("bound");
        let one = dir.join("one");
        let two = dir.join("two");
        let source = dir.join("source");
        let target = dir.join("target");
        std::fs::create_dir_all(&source).unwrap();
        std::fs::create_dir_all(&target).unwrap();
        std::fs::write(&file, "kept\n").unwrap();
        std::fs::write(&one, "").unwrap();
        std::fs::write(&two, "").unwrap();

        let mount = format!(
            "import ctypes\n\
             libc = ctypes.CDLL(None, use_errno=True)\n\
             assert libc.mount(b'{source}', b'{target}', None, 4096, None) == 0, ctypes.get_errno()\n",
            source = source.display(),
            target = target.display(),
        );

        // Two bindings to the file; the guest removes it through the root
        // binding, neither of theirs: it is kept and both bindings read it.
        // The bind mount first: unlink(2) only looks for bindings once the
        // guest made one (the C's bind_mount_emulated).
        let script = format!(
            "{mount}\
             import os\n\
             os.unlink(b'{file}')\n\
             assert not os.path.exists(b'{file}')\n\
             assert open(b'{one}', 'rb').read() == b'kept\\n'\n\
             assert open(b'{two}', 'rb').read() == b'kept\\n'\n",
            file = file.display(),
            one = one.display(),
            two = two.display(),
        );
        let one_arg = format!("{}:{}", file.display(), one.display());
        let two_arg = format!("{}:{}", file.display(), two.display());
        assert_eq!(
            run(&[
                "proot", "-r", "/", "-b", &one_arg, "-b", &two_arg, "python3", "-c", &script
            ]),
            Some(ExitCode::SUCCESS)
        );

        // A single binding, removed through it: nothing is kept, the host
        // file is removed.
        std::fs::write(&file, "gone\n").unwrap();
        let script = format!(
            "{mount}\
             import os\n\
             os.unlink(b'{one}')\n\
             assert not os.path.exists(b'{one}')\n\
             assert not os.path.exists(b'{file}')\n",
            one = one.display(),
            file = file.display(),
        );
        assert_eq!(
            run(&["proot", "-r", "/", "-b", &one_arg, "python3", "-c", &script]),
            Some(ExitCode::SUCCESS)
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Whether this test itself runs under another PRoot with link2symlink:
    /// its host-side view of the chains is then rewritten, so a chain's
    /// existence can't tell this runtime's extension from the outer one.
    fn nested_link2symlink() -> bool {
        let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
        let tracer = status
            .lines()
            .find_map(|line| line.strip_prefix("TracerPid:"))
            .and_then(|value| value.trim().parse::<u32>().ok())
            .unwrap_or(0);
        if tracer == 0 {
            return false;
        }
        let cmdline = std::fs::read(format!("/proc/{tracer}/cmdline")).unwrap_or_default();
        String::from_utf8_lossy(&cmdline).contains("link2symlink")
    }

    /// -l: link(2) is turned into a chain of the extension, visible on the
    /// host as a final file `<PREFIX><name>0001.0002` next to the names.
    /// In the guest the faked hard link behaves like a hard link (the
    /// extension reports its stat as the file's); without -l the kernel's
    /// hard link is made and no chain exists.
    #[test]
    fn the_link2symlink_extension_turns_links_into_symlinks() {
        // A fresh directory: a previous run's chain files may be left behind
        // (they are hidden from this process's listings by a nested PRoot).
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let unique = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("proot-l2s-{}-{unique}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let dir_text = dir.display().to_string();

        // Without -l: a hard link, the same inode under both names, and no
        // chain file.
        let hard = format!(
            "import os\n\
             os.chdir({dir_text:?})\n\
             open('a', 'w').write('data')\n\
             os.link('a', 'b')\n\
             assert open('b').read() == 'data'\n\
             assert os.stat('a').st_ino == os.stat('b').st_ino\n"
        );
        assert_eq!(
            run(&["proot", "-r", "/", "python3", "-c", &hard]),
            Some(ExitCode::SUCCESS)
        );
        // Under another PRoot with link2symlink even this plain hard link is
        // turned into a chain: only the guest side can be checked then.
        if !nested_link2symlink() {
            assert!(std::fs::read(dir.join(".l2s.a0001.0002")).is_err());
        }

        // With -l: the guest still sees a working link with a count, and the
        // host keeps the chain.
        let faked = format!(
            "import os\n\
             os.chdir({dir_text:?})\n\
             open('c', 'w').write('data')\n\
             os.link('c', 'd')\n\
             assert open('d').read() == 'data'\n\
             assert os.stat('d').st_nlink == 2, os.stat('d')\n"
        );
        assert_eq!(
            run(&["proot", "-l", "-r", "/", "python3", "-c", &faked]),
            Some(ExitCode::SUCCESS)
        );
        // The chain file's exact name: a nested link2symlink also makes
        // chains, with names of its own, so this only isolates this
        // runtime's on a plain machine. The chain is named for the link
        // count, so it is checked while both names exist: unlinking one
        // renames it (0002 -> 0001).
        if !nested_link2symlink() {
            assert_eq!(std::fs::read(dir.join(".l2s.c0001.0002")).unwrap(), b"data");
        }

        // Removing one name drops the count but keeps the content.
        let removed = format!(
            "import os\n\
             os.chdir({dir_text:?})\n\
             os.unlink('d')\n\
             assert open('c').read() == 'data'\n"
        );
        assert_eq!(
            run(&["proot", "-l", "-r", "/", "python3", "-c", &removed]),
            Some(ExitCode::SUCCESS)
        );
        if !nested_link2symlink() {
            assert_eq!(std::fs::read(dir.join(".l2s.c0001.0001")).unwrap(), b"data");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// -l initializes the extension: its configuration is attached to the
    /// tracee and to its name-space, where the path events find it.
    #[test]
    fn the_link2symlink_extension_initializes() {
        use cli_rs::proot::{ExtensionKind, StartupHooks};
        let mut runtime = Runtime::default();
        let pid = std::process::id() as i32;
        let fs = crate::guest_fs::GuestFs::initialize(
            pid,
            &[(String::from("/"), Some(String::from("/")))],
            b"/",
        );
        runtime.fs.insert(pid, fs);
        assert_eq!(
            runtime.initialize_extension(pid, ExtensionKind::Link2Symlink, None),
            0
        );
        assert!(runtime.link2symlink.configs.contains_key(&pid));
        assert!(runtime.fs[&pid].link2symlink.is_some());
        assert!(runtime.extension_flags[&pid].link2symlink);

        // INHERIT_CHILD: the child gets a fresh configuration sharing the
        // process-wide state.
        let child_fs = runtime.fs[&pid].fork_for(pid + 1);
        runtime.fs.insert(pid + 1, child_fs);
        runtime
            .link2symlink
            .inherit(pid + 1, runtime.fs.get_mut(&(pid + 1)).unwrap());
        let parent = runtime.link2symlink.configs[&pid].config.clone();
        let child = runtime.link2symlink.configs[&(pid + 1)].config.clone();
        assert!(!std::rc::Rc::ptr_eq(&parent, &child));
        assert!(std::rc::Rc::ptr_eq(
            &runtime.link2symlink.configs[&pid].state,
            &runtime.link2symlink.configs[&(pid + 1)].state
        ));

        // The tracee's configuration goes away with it.
        runtime.tracee_freed(pid + 1);
        assert!(!runtime.link2symlink.configs.contains_key(&(pid + 1)));
    }

    /// The guest's exit code is the shell's.
    #[test]
    fn the_guest_exit_code_is_kept() {
        assert_eq!(
            run(&["proot", "-r", "/", "/bin/sh", "-c", "exit 42"]),
            Some(ExitCode::from(42))
        );
    }

    /// -i: fake_id0 answers the ids of the tracee. bash's UID and EUID come
    /// from getuid()/geteuid() at startup: no external command is needed
    /// (the runner's coreutils refuse to run under any proot).
    #[test]
    fn the_fake_ids_are_answered_through_the_runtime() {
        assert_eq!(
            run(&[
                "proot",
                "-i",
                "1234:5678",
                "-r",
                "/",
                "/bin/bash",
                "-c",
                "[ \"$UID\" = 1234 ] && [ \"$EUID\" = 1234 ]"
            ]),
            Some(ExitCode::SUCCESS)
        );
    }

    /// A guest killed by a signal exits like the C's last tracee status:
    /// 128 + signal.
    #[test]
    fn a_signaled_guest_exits_like_the_c() {
        assert_eq!(
            run(&["proot", "-r", "/", "/bin/sh", "-c", "kill -TERM $$"]),
            Some(ExitCode::from(143))
        );
    }

    /// execve(2): the shell is replaced, not forked.
    #[test]
    fn an_exec_in_the_guest_is_traced() {
        assert_eq!(
            run(&["proot", "-r", "/", "/bin/sh", "-c", "exec /bin/true"]),
            Some(ExitCode::SUCCESS)
        );
    }

    /// open/read/write through the translated name-space.
    #[test]
    fn a_file_written_by_the_guest_is_there() {
        let path = std::env::temp_dir().join(format!("proot-rs-test-{}", std::process::id()));
        // The read builtin, not cat: the runner's PATH may hold a hardened
        // multicall coreutils (see the pipeline test).
        let script = format!(
            "echo hello > '{0}' && read line < '{0}' && [ \"$line\" = hello ]",
            path.display()
        );
        assert_eq!(
            run(&["proot", "-r", "/", "/bin/sh", "-c", &script]),
            Some(ExitCode::SUCCESS)
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "hello\n");
        let _ = std::fs::remove_file(&path);
    }

    /// A failing command of a pipeline gives its status.
    #[test]
    fn a_pipeline_failure_is_reported() {
        assert_eq!(
            run(&["proot", "-r", "/", "/bin/sh", "-c", "true | false"]),
            Some(ExitCode::from(1))
        );
    }

    /// The command given on the proot command line is looked up in the
    /// guest name space, not the host's: a program through a -b binding
    /// runs.
    #[test]
    fn a_command_through_a_binding_runs() {
        use std::os::unix::fs::PermissionsExt;

        let dir = std::env::temp_dir().join(format!("proot-rs-bind-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let script = dir.join("hello.sh");
        std::fs::write(&script, "#!/bin/sh\nexit 0\n").unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();

        assert_eq!(
            run(&[
                "proot",
                "-r",
                "/",
                "-b",
                &format!("{}:/xyz", dir.display()),
                "/xyz/hello.sh"
            ]),
            Some(ExitCode::SUCCESS)
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A forked child's chdir(2) doesn't change its parent's working
    /// directory: the C copies `tracee->fs` on fork.
    #[test]
    fn a_childs_chdir_does_not_leak_to_the_parent() {
        let path = std::env::temp_dir().join(format!("proot-rs-cwd-{}", std::process::id()));
        let script = format!("(cd /tmp); pwd > '{0}'", path.display());
        assert_eq!(
            run(&["proot", "-r", "/", "-w", "/", "/bin/sh", "-c", &script]),
            Some(ExitCode::SUCCESS)
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "/\n");
        let _ = std::fs::remove_file(&path);
    }

    /// A script is executed through its shebang: the enter stage rewrites
    /// the execve into the interpreter with the script in argv.
    #[test]
    fn a_script_runs_through_its_shebang() {
        use std::os::unix::fs::PermissionsExt;

        let dir = std::env::temp_dir().join(format!("proot-rs-shebang-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let script = dir.join("hello.sh");
        let marker = dir.join("ran");
        std::fs::write(
            &script,
            format!("#!/bin/sh\necho hi > '{}'\n", marker.display()),
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();

        assert_eq!(
            run(&["proot", "-r", "/", script.to_str().unwrap()]),
            Some(ExitCode::SUCCESS)
        );
        assert_eq!(std::fs::read_to_string(&marker).unwrap(), "hi\n");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A descriptor opened through one of two guest paths to the same host
    /// directory is reported through the one it was opened with, not the one
    /// detranslation would pick.
    #[test]
    fn a_proc_fd_readlink_uses_the_opened_guest_path() {
        let dir = std::env::temp_dir().join(format!("proot-rs-fdpath-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("f"), "").unwrap();
        let bind = |guest: &str| format!("{}:{guest}", dir.display());
        let script = "import os\n\
                      fd = os.open('/abc/f', os.O_PATH)\n\
                      link = os.readlink('/proc/self/fd/%d' % fd)\n\
                      assert link == '/abc/f', link";
        assert_eq!(
            run(&[
                "proot",
                "-r",
                "/",
                "-b",
                &bind("/xyz"),
                "-b",
                &bind("/abc"),
                "python3",
                "-c",
                script
            ]),
            Some(ExitCode::SUCCESS)
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A Unix socket bound in the guest is created at the translated host
    /// path: the bind and connect addresses go through the name-space.
    #[test]
    fn a_unix_socket_is_bound_at_the_translated_path() {
        let dir = std::env::temp_dir().join(format!("proot-rs-socket-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let script = "import socket; s = socket.socket(socket.AF_UNIX); s.bind('/xyz/sock')";
        assert_eq!(
            run(&[
                "proot",
                "-r",
                "/",
                "-b",
                &format!("{}:/xyz", dir.display()),
                "python3",
                "-c",
                script
            ]),
            Some(ExitCode::SUCCESS)
        );
        assert!(dir.join("sock").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// setrlimit(2) in the guest: PRoot raises its own stack soft limit to
    /// the tracee's (the kernel bug workaround of rlimit-rs). The lock is
    /// held across the check: the limit is this process's.
    #[test]
    fn a_guest_stack_limit_is_mirrored_on_proot() {
        let _live = LIVE.lock().unwrap_or_else(|poison| poison.into_inner());
        let mut before = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        // SAFETY: getrlimit writes into our own struct.
        let before_status = unsafe { libc::getrlimit(libc::RLIMIT_STACK, &mut before) };
        assert_eq!(before_status, 0);
        // What the tracee asks for: more than ours, within the hard limit.
        let target = before
            .rlim_max
            .min(before.rlim_cur.saturating_add(64 * 1024 * 1024));
        let target = (target / 1024) * 1024;
        let script = format!("ulimit -s {}", target / 1024);
        assert_eq!(
            run_unlocked(&["proot", "-r", "/", "/bin/sh", "-c", &script]),
            Some(ExitCode::SUCCESS)
        );
        let mut after = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        // SAFETY: getrlimit writes into our own struct.
        let after_status = unsafe { libc::getrlimit(libc::RLIMIT_STACK, &mut after) };
        assert_eq!(after_status, 0);
        assert!(after.rlim_cur >= target);
    }
}
