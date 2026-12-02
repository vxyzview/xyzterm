//! The tracee object: everything PRoot knows about one traced process.
//!
//! This mirrors `tracee/tracee.h`; the fields keep their C names because the
//! syscall translators refer to them by name in the upstream sources.

#![allow(non_snake_case, dead_code)]

use std::os::raw::{c_char, c_int};

use crate::compat::*;
use crate::talloc::{self, Ctx};

/// `struct user_regs_struct` (AArch64) / `struct user_regs` (ARM EABI).
#[cfg(target_arch = "aarch64")]
#[repr(C)]
#[derive(Clone, Copy)]
pub struct UserRegs {
    pub regs: [u64; 31],
    pub sp: u64,
    pub pc: u64,
    pub pstate: u64,
}

#[cfg(target_arch = "aarch64")]
impl UserRegs {
    pub const COUNT: usize = 34;
}

#[cfg(target_arch = "arm")]
#[repr(C)]
#[derive(Clone, Copy)]
pub struct UserRegs {
    pub uregs: [u32; 18],
}

#[cfg(target_arch = "arm")]
impl UserRegs {
    pub const COUNT: usize = 18;
}

#[cfg(not(any(target_arch = "aarch64", target_arch = "arm")))]
#[repr(C)]
#[derive(Clone, Copy)]
pub struct UserRegs {
    pub uregs: [u64; 27],
}

#[cfg(not(any(target_arch = "aarch64", target_arch = "arm")))]
impl UserRegs {
    pub const COUNT: usize = 27;
}

#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(usize)]
pub enum RegVersion {
    Current = 0,
    Original = 1,
    Modified = 2,
    OriginalSeccompRewrite = 3,
}

pub const NB_REG_VERSION: usize = 4;

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub struct StructEvent {
    pub value: i32,
    pub pending: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum WaitsIn {
    DoesntWait = 0,
    WaitsInKernel,
    WaitsInProot,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Sigstop {
    Ignored = 0,
    Allowed,
    Pending,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SeccompState {
    Disabled = 0,
    Disabling,
    Enabled,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SysnumWorkaround {
    Inactive = 0,
    ProcessFaultyCall,
    ProcessReplacedCall,
}

/// Not-yet-ported shared objects; held by pointer, as in C.
pub enum NetlinkFds {}
pub enum PendingBind {}
pub enum ChainedSyscalls {}
pub enum LoadInfo {}
pub enum Extensions {}

/// One side of a tracee's bindings (`struct bindings` in `path/binding.h`).
#[derive(Clone)]
pub struct Bindings {
    pub list: Vec<*mut crate::path::binding::Binding>,
}

pub struct FileSystemNameSpace {
    pub bindings: BindingsList,
    pub cwd: Vec<u8>,
    pub covered_cwd: Vec<u8>,
}

/// List of bindings as specified by the user but not canonicalized yet, plus
/// the two canonicalized orders.
pub struct BindingsList {
    pub pending: Bindings,
    pub guest: Bindings,
    pub host: Bindings,
}

pub struct Heap {
    pub base: Word,
    pub size: usize,
    pub disabled: bool,
}

pub struct AsPtracer {
    pub nb_ptracees: usize,
    pub zombies: Vec<*mut Tracee>,
    pub wait_pid: i32,
    pub wait_options: Word,
    pub waits_in: WaitsIn,
}

impl Default for WaitsIn {
    fn default() -> Self {
        WaitsIn::DoesntWait
    }
}

impl Default for Bindings {
    fn default() -> Self {
        Bindings { list: Vec::new() }
    }
}

impl Default for BindingsList {
    fn default() -> Self {
        BindingsList {
            pending: Bindings::default(),
            guest: Bindings::default(),
            host: Bindings::default(),
        }
    }
}

impl Default for AsPtracer {
    fn default() -> Self {
        AsPtracer {
            nb_ptracees: 0,
            zombies: Vec::new(),
            wait_pid: 0,
            wait_options: 0,
            waits_in: WaitsIn::DoesntWait,
        }
    }
}

pub struct AsPtracee {
    pub ptracer: *mut Tracee,
    pub event4_proot: StructEvent,
    pub event4_ptracer: StructEvent,
    pub tracing_started: bool,
    pub ignore_loader_syscalls: bool,
    pub ignore_syscalls: bool,
    pub options: Word,
    pub is_zombie: bool,
}

impl Default for AsPtracee {
    fn default() -> Self {
        AsPtracee {
            ptracer: std::ptr::null_mut(),
            event4_proot: StructEvent::default(),
            event4_ptracer: StructEvent::default(),
            tracing_started: false,
            ignore_loader_syscalls: false,
            ignore_syscalls: false,
            options: 0,
            is_zombie: false,
        }
    }
}

pub struct Reconf {
    pub tracee: *mut Tracee,
    pub paths: *const c_char,
}

pub struct Chain {
    pub syscalls: *mut ChainedSyscalls,
    pub force_final_result: bool,
    pub final_result: Word,
    pub sysnum_workaround_state: SysnumWorkaround,
    pub suppressed_signal: i32,
}

impl Default for SysnumWorkaround {
    fn default() -> Self {
        SysnumWorkaround::Inactive
    }
}

/// `struct tracee`, field for field.
pub struct Tracee {
    // Private resources.
    pub pid: i32,
    pub vpid: u64,
    pub running: bool,
    pub terminated: bool,
    pub killall_on_exit: bool,
    pub parent: *mut Tracee,
    pub clone: bool,
    pub clone_stripped_newns: bool,
    pub clone_stripped_newnet: bool,
    pub fake_netns: bool,
    pub netlink_fds: *mut NetlinkFds,
    pub pending_fake_netlink_socket: bool,
    pub pending_real_netlink_socket: bool,
    pub pending_netlink_connect: bool,
    pub pending_bind: *mut PendingBind,
    pub recv_name_sizes: *mut u32,
    pub as_ptracer: AsPtracer,
    pub as_ptracee: AsPtracee,
    /// 0: enter syscall, 1: exit syscall, -errno: exit with error.
    pub status: i32,
    pub restart_how: c_int,
    pub last_restart_how: c_int,
    pub _regs: [UserRegs; NB_REG_VERSION],
    pub _regs_were_changed: bool,
    pub restore_original_regs: bool,
    pub restore_original_regs_after_seccomp_event: bool,
    pub regs_fetched_at_stop: bool,
    pub fork_rewritten_after_seccomp: bool,
    pub restore_regs_at_first_stop: bool,
    pub sigstop: Sigstop,
    pub skip_next_seccomp_signal: bool,
    pub voided_syscall_cancelled: bool,
    pub restore_sysarg1_after_sigsys: bool,
    pub ctx: Ctx,
    pub life_context: Ctx,
    pub glue_type: u32,
    pub reconf: Reconf,
    pub chain: Chain,
    pub load_info: *mut LoadInfo,
    pub execfn_addr: Word,
    pub auxv_fd: i32,
    pub opened_guest_path: *mut c_char,
    pub opening_with_openat2: bool,
    pub pokedata_workaround_stub_addr: Word,
    pub pokedata_workaround_cancelled_syscall: bool,
    pub pokedata_workaround_relaunched_syscall: bool,
    /// Whether the syscalls follow the ARM EABI (AArch32).
    pub is_aarch32: bool,

    // Private but inherited.
    pub verbose: i32,
    pub seccomp: SeccompState,
    pub sysexit_pending: bool,
    pub pending_child: bool,
    pub pending_clone_flags: Word,
    pub pending_child_sp: Word,
    pub seccomp_already_handled_enter: bool,
    pub no_new_privs: bool,
    pub seen_execve: bool,

    // Shared or private, depending on CLONE_FS/CLONE_VM.
    pub fs: *mut FileSystemNameSpace,
    pub heap: *mut Heap,

    // Shared until execve().
    pub exe: Vec<u8>,
    pub new_exe: Vec<u8>,
    pub host_exe: Vec<u8>,

    // Shared or private, depending on the configuration.
    pub qemu: *mut *mut c_char,
    pub skip_proot_loader: bool,
    pub glue: Vec<u8>,
    pub extensions: *mut Extensions,

    // Shared but read-only.
    pub host_ldso_paths: *const c_char,
    pub guest_ldso_paths: *const c_char,
    pub tool_name: *const c_char,
}

impl Tracee {
    /// A zeroed tracee, owned by `context`. The caller fills in the fields.
    pub fn allocate(context: Ctx) -> *mut Tracee {
        let tracee = talloc::talloc_zero_size(context, std::mem::size_of::<Tracee>()) as *mut Tracee;
        if tracee.is_null() {
            return tracee;
        }
        unsafe {
            (*tracee).sigstop = Sigstop::Ignored;
            (*tracee).seccomp = SeccompState::Disabled;
            (*tracee).chain.sysnum_workaround_state = SysnumWorkaround::Inactive;
            (*tracee).as_ptracer.waits_in = WaitsIn::DoesntWait;
            (*tracee).auxv_fd = -1;
        }
        tracee
    }

    /// The tracee owning the temporary allocations of `ptr`
    /// (`TRACEE(a)` in the C sources: the grandparent of any `ctx` child).
    pub fn owning(ptr: Ctx) -> *mut Tracee {
        talloc::talloc_parent(talloc::talloc_parent(ptr)) as *mut Tracee
    }
}

impl Default for SeccompState {
    fn default() -> Self {
        SeccompState::Disabled
    }
}

impl Default for Sigstop {
    fn default() -> Self {
        Sigstop::Ignored
    }
}

impl Default for Reconf {
    fn default() -> Self {
        Reconf {
            tracee: std::ptr::null_mut(),
            paths: std::ptr::null(),
        }
    }
}

impl Default for Chain {
    fn default() -> Self {
        Chain {
            syscalls: std::ptr::null_mut(),
            force_final_result: false,
            final_result: 0,
            sysnum_workaround_state: SysnumWorkaround::Inactive,
            suppressed_signal: 0,
        }
    }
}

/// `get_tracee()` of `tracee/tracee.c`: the tracee of `pid` in the ptrace group
/// of `tracee`. The registry is ported together with `tracee.c`.
pub unsafe fn get_tracee(tracee: &Tracee, pid: i32, only_stopped: bool) -> *mut Tracee {
    let _ = (tracee, pid, only_stopped);
    std::ptr::null_mut()
}
