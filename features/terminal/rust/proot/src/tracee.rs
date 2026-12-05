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
pub use crate::chain::ChainedSyscalls;
pub use crate::execve::LoadInfo;
pub use crate::extension::Extensions;

/// One side of a tracee's bindings (`struct bindings` in `path/binding.h`).
#[derive(Clone)]
pub struct Bindings {
    pub list: Vec<*mut crate::path::binding::Binding>,
}

pub struct FileSystemNameSpace {
    pub bindings: BindingsList,
    pub cwd: Vec<u8>,
    pub covered_cwd: Vec<u8>,
    /// Guest cwd computed by a chdir/fchdir enter stage, committed at its exit
    /// stage once the kernel accepted the directory.
    pub pending_cwd: Vec<u8>,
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
    pub paths: Option<Vec<Vec<u8>>>,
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
    pub netlink_fds: *mut crate::netlink_fds::NetlinkFds,
    pub pending_fake_netlink_socket: bool,
    pub pending_real_netlink_socket: bool,
    pub pending_netlink_connect: bool,
    pub pending_bind: *mut crate::syscall::socket::PendingBind,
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
    pub recv_name_sizes_count: usize,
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
            // All-zero bytes are NOT `None` for `Option<Vec<_>>` (its niche
            // lives in the capacity field), so zeroed memory reads back as
            // `Some(vec![])`. `which()` would then search an empty list and
            // never fall back to $PATH, failing every bare command name
            // ("'true' not found ... $PATH="). Write a real default instead.
            std::ptr::write(std::ptr::addr_of_mut!((*tracee).reconf), Reconf::default());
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
            paths: None,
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

// ---------------------------------------------------------------------------
// Port of `tracee/tracee.c`: the registry of tracees.
// ---------------------------------------------------------------------------

use std::sync::Mutex;

use crate::note;

/// The list of tracees, newest first (`LIST_INSERT_HEAD`).
struct TraceeList(Vec<*mut Tracee>);
unsafe impl Send for TraceeList {}
impl std::ops::Deref for TraceeList {
    type Target = Vec<*mut Tracee>;
    fn deref(&self) -> &Self::Target { &self.0 }
}
impl std::ops::DerefMut for TraceeList {
    fn deref_mut(&mut self) -> &mut Self::Target { &mut self.0 }
}
static TRACEES: Mutex<TraceeList> = Mutex::new(TraceeList(Vec::new()));
/// Snapshot of the tracee registry, newest first.
///
/// Iterate over this, never over `tracee_list().clone()`: a temporary in the head of a `for` loop lives until the loop
/// ends, so the registry mutex stayed locked while the body ran, and any body that freed a tracee (its destructor,
/// `remove_tracee`, locks the registry again) deadlocked. That froze PRoot as soon as the first tracee terminated.
pub fn tracees_snapshot() -> Vec<*mut Tracee> {
    TRACEES.lock().unwrap_or_else(|error| error.into_inner()).clone()
}

static NEXT_VPID: Mutex<u64> = Mutex::new(1);
static ALL_TRACEES_KILLED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

fn tracee_list() -> std::sync::MutexGuard<'static, TraceeList> {
    TRACEES.lock().unwrap_or_else(|error| error.into_inner())
}

/// Remove `zombie` from its parent's list of zombies (`remove_zombie`).
pub unsafe fn remove_zombie(zombie: Ctx) -> c_int {
    let zombie = zombie as *mut Tracee;
    let ptracer = (*zombie).as_ptracee.ptracer;
    if !ptracer.is_null() {
        (*ptracer)
            .as_ptracer
            .zombies
            .retain(|entry| *entry != zombie);
    }
    0
}

/// `clean_life_span_object()`: perform some specific treatments against the
/// objects linked to a tracee's life span. So far, only bindings need one.
unsafe fn clean_life_span_object(tracee: *mut Tracee) {
    let life_context = (*tracee).life_context;
    if life_context.is_null() {
        return;
    }
    let mut objects = Vec::new();
    talloc::talloc_hierarchy(life_context, &mut objects);

    let fs = (*tracee).fs;
    if fs.is_null() {
        return;
    }
    for side in [
        crate::path::Side::Pending,
        crate::path::Side::Guest,
        crate::path::Side::Host,
    ] {
        let list = crate::path::binding::list_mut(&mut *fs, side);
        for binding in list.clone() {
            if !binding.is_null() && talloc::talloc_is_parent(life_context, binding as Ctx) {
                crate::path::binding::remove_binding_from_all_lists(&*tracee, binding);
            }
        }
    }
}

/// `remove_tracee()`: remove `tracee` from the list of tracees and update all of
/// its children & ptracees, and its ptracer.
pub unsafe fn remove_tracee(tracee: Ctx) -> c_int {
    let tracee = tracee as *mut Tracee;

    tracee_list().retain(|entry| *entry != tracee);
    clean_life_span_object(tracee);

    let children: Vec<*mut Tracee> = tracees_snapshot();
    for relative in children {
        if relative.is_null() {
            continue;
        }
        if (*relative).parent == tracee {
            (*relative).parent = std::ptr::null_mut();
        }

        if (*relative).as_ptracee.ptracer == tracee {
            (*relative).as_ptracee.ptracer = std::ptr::null_mut();

            if (*relative).as_ptracee.event4_proot.pending {
                let event = crate::event::handle_tracee_event(
                    &mut *relative,
                    (*relative).as_ptracee.event4_proot.value,
                );
                crate::event::restart_tracee(&mut *relative, event);
            } else if (*relative).as_ptracee.event4_ptracer.pending {
                let event = (*relative).as_ptracee.event4_proot.value;
                crate::event::restart_tracee(&mut *relative, event);
            }

            (*relative).as_ptracee = AsPtracee::default();
        }
    }

    let ptracer = (*tracee).as_ptracee.ptracer;
    if ptracer.is_null() {
        return 0;
    }

    let event = (*tracee).as_ptracee.event4_ptracer.value;
    if (*tracee).as_ptracee.event4_ptracer.pending
        && (crate::wait::wifexited(event) || crate::wait::wifsignaled(event))
    {
        let zombie = new_dummy_tracee(ptracer as Ctx);
        if !zombie.is_null() {
            (*ptracer).as_ptracer.zombies.insert(0, zombie);
            talloc::talloc_set_destructor(zombie as Ctx, remove_zombie);

            (*zombie).parent = (*tracee).parent;
            (*zombie).clone = (*tracee).clone;
            (*zombie).pid = (*tracee).pid;

            crate::ptrace::detach_from_ptracer(&mut *tracee);
            crate::ptrace::attach_to_ptracer(&mut *zombie, &mut *ptracer);

            (*zombie).as_ptracee.event4_ptracer.pending = true;
            (*zombie).as_ptracee.event4_ptracer.value = event;
            (*zombie).as_ptracee.is_zombie = true;

            return 0;
        }
    }

    crate::ptrace::detach_from_ptracer(&mut *tracee);

    if (*ptracer).as_ptracer.nb_ptracees == 0 && (*ptracer).as_ptracer.wait_pid != 0 {
        crate::reg::poke_reg(&mut *ptracer, crate::reg::Reg::SysargResult, -libc::ECHILD as Word);
        crate::reg::push_regs(&mut *ptracer);
        (*ptracer).as_ptracer.wait_pid = 0;
        crate::event::restart_tracee(&mut *ptracer, 0);
    }

    0
}

/// `new_dummy_tracee()`: an entry for a dummy tracee, attached to `context`.
pub unsafe fn new_dummy_tracee(context: Ctx) -> *mut Tracee {
    let tracee = Tracee::allocate(context);
    if tracee.is_null() {
        return tracee;
    }

    (*tracee).ctx = talloc::talloc_new(tracee as Ctx);

    (*tracee).fs = talloc::talloc_zero_size(tracee as Ctx, std::mem::size_of::<FileSystemNameSpace>())
        as *mut FileSystemNameSpace;
    (*tracee).heap =
        talloc::talloc_zero_size(tracee as Ctx, std::mem::size_of::<Heap>()) as *mut Heap;
    (*tracee).netlink_fds = crate::netlink_fds::new_netlink_fds(&mut *tracee);

    if (*tracee).ctx.is_null() || (*tracee).fs.is_null() || (*tracee).heap.is_null() {
        talloc::talloc_free(tracee as Ctx);
        return std::ptr::null_mut();
    }
    if (*tracee).netlink_fds.is_null() {
        talloc::talloc_free(tracee as Ctx);
        return std::ptr::null_mut();
    }

    (*(*tracee).fs).bindings = BindingsList::default();
    (*(*tracee).fs).cwd = Vec::new();
    (*(*tracee).fs).covered_cwd = Vec::new();
    (*(*tracee).fs).pending_cwd = Vec::new();
    tracee
}

/// `new_tracee()`: an entry for the tracee `pid`, added to the list of tracees.
unsafe fn new_tracee(pid: i32) -> *mut Tracee {
    let tracee = new_dummy_tracee(std::ptr::null_mut());
    if tracee.is_null() {
        return tracee;
    }

    talloc::talloc_set_destructor(tracee as Ctx, remove_tracee);
    (*tracee).pid = pid;
    {
        let mut next = NEXT_VPID.lock().unwrap_or_else(|error| error.into_inner());
        (*tracee).vpid = *next;
        *next += 1;
    }
    tracee_list().insert(0, tracee);
    (*tracee).life_context = talloc::talloc_new(tracee as Ctx);

    tracee
}

/// `get_ptracee()`: the first tracee with the given `pid` (-1 for any) which has
/// the given `ptracer`.
fn get_ptracee(
    ptracer: *mut Tracee,
    pid: i32,
    only_stopped: bool,
    only_with_pevent: bool,
    wait_options: Word,
) -> *mut Tracee {
    unsafe {
        let zombies = (*ptracer).as_ptracer.zombies.clone();
        for ptracee in zombies {
            if pid != (*ptracee).pid && pid != -1 {
                continue;
            }
            if !expected_wait_clone(wait_options, &*ptracee) {
                continue;
            }
            return ptracee;
        }

        for ptracee in tracees_snapshot() {
            if (*ptracee).as_ptracee.ptracer != ptracer {
                continue;
            }
            if pid != (*ptracee).pid && pid != -1 {
                continue;
            }
            if !expected_wait_clone(wait_options, &*ptracee) {
                continue;
            }
            if !only_stopped {
                return ptracee;
            }
            if (*ptracee).running {
                continue;
            }
            if (*ptracee).as_ptracee.event4_ptracer.pending || !only_with_pevent {
                return ptracee;
            }
            if pid == (*ptracee).pid {
                return std::ptr::null_mut();
            }
        }
    }
    std::ptr::null_mut()
}

/// `EXPECTED_WAIT_CLONE()`.
fn expected_wait_clone(wait_options: Word, tracee: &Tracee) -> bool {
    (wait_options & (crate::compat::__WALL as Word)) != 0
        || ((wait_options & (crate::compat::__WCLONE as Word)) != 0 && tracee.clone)
        || ((wait_options & (crate::compat::__WCLONE as Word)) == 0 && !tracee.clone)
}

/// `get_stopped_ptracee()`.
pub fn get_stopped_ptracee(
    ptracer: &mut Tracee,
    pid: i32,
    only_with_pevent: bool,
    wait_options: Word,
) -> *mut Tracee {
    get_ptracee(ptracer, pid, true, only_with_pevent, wait_options)
}

/// `has_ptracees()`.
pub fn has_ptracees(ptracer: &mut Tracee, pid: i32, wait_options: Word) -> bool {
    !get_ptracee(ptracer, pid, false, false, wait_options).is_null()
}

/// `get_tracee()`: the entry related to the tracee `pid`.
pub unsafe fn get_tracee(current_tracee: *const Tracee, pid: i32, create: bool) -> *mut Tracee {
    if !current_tracee.is_null() && (*current_tracee).pid == pid {
        return current_tracee as *mut Tracee;
    }

    for tracee in tracees_snapshot() {
        if (*tracee).pid == pid {
            talloc::talloc_free((*tracee).ctx);
            (*tracee).ctx = talloc::talloc_new(tracee as Ctx);
            return tracee;
        }
    }

    if create {
        new_tracee(pid)
    } else {
        std::ptr::null_mut()
    }
}

/// `get_first_tracee()`.
pub fn get_first_tracee() -> *mut Tracee {
    tracee_list().first().copied().unwrap_or(std::ptr::null_mut())
}

/// `terminate_tracee()`.
pub unsafe fn terminate_tracee(tracee: &mut Tracee) {
    tracee.terminated = true;

    if tracee.killall_on_exit {
        note::verbose(tracee, 1, "terminating all tracees on exit");
        kill_all_tracees();
    }
}

/// `free_terminated_tracees()`.
pub unsafe fn free_terminated_tracees() {
    for tracee in tracees_snapshot() {
        if (*tracee).terminated {
            talloc::talloc_free(tracee as Ctx);
        }
    }
}

/// `get_execve_tracee()`: the tracee which did the `execve` reported by the
/// `PTRACE_EVENT_EXEC` stop of `leader`.
pub unsafe fn get_execve_tracee(leader: *mut Tracee) -> *mut Tracee {
    let mut former_pid: libc::c_ulong = 0;
    let status = crate::compat::ptrace(
        crate::compat::PTRACE_GETEVENTMSG as u32,
        (*leader).pid,
        std::ptr::null_mut(),
        &mut former_pid as *mut libc::c_ulong as *mut std::os::raw::c_void,
    );
    if status < 0 || former_pid == 0 || former_pid as i32 == (*leader).pid {
        return leader;
    }

    let thread = get_tracee(leader, former_pid as i32, false);
    if thread.is_null() {
        return leader;
    }

    note::verbose(
        &*thread,
        1,
        &format!(
            "vpid {}: execve(2) from thread {} of pid {}",
            (*thread).vpid,
            (*thread).pid,
            (*leader).pid
        ),
    );

    for relative in tracees_snapshot() {
        if (*relative).parent == leader {
            (*relative).parent = thread;
        }
    }

    (*thread).pid = (*leader).pid;
    (*thread).vpid = (*leader).vpid;
    (*thread).parent = (*leader).parent;
    (*thread).clone = (*leader).clone;
    (*thread).killall_on_exit = (*leader).killall_on_exit;

    talloc::talloc_free(leader as Ctx);

    thread
}

/// `is_still_traced()`: tell whether PRoot is still the tracer of `pid`.
fn is_still_traced(pid: i32) -> bool {
    let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
    let status = unsafe {
        libc::waitid(
            libc::P_PID,
            pid as libc::id_t,
            &mut info,
            libc::WEXITED
                | libc::WSTOPPED
                | libc::WNOHANG
                | libc::WNOWAIT
                | crate::compat::__WALL_PTRACE,
        )
    };
    status == 0 || crate::compat::errno_location_errno() != libc::ECHILD
}

/// `read_proc_status_ids()`: the Tgid, PPid and TracerPid fields of
/// `/proc/<pid>/status`.
pub fn read_proc_status_ids(
    pid: i32,
    tgid: &mut i32,
    ppid: &mut i32,
    tracer: &mut i32,
) -> c_int {
    let path = format!("/proc/{pid}/status");
    let file = unsafe { libc::fopen(std::ffi::CString::new(path).unwrap_or_default().as_ptr(), c"r".as_ptr()) };
    if file.is_null() {
        return -1;
    }

    let mut found = 0;
    let mut line = [0 as c_char; 128];
    while found != 7 {
        let read = unsafe { libc::fgets(line.as_mut_ptr(), line.len() as c_int, file) };
        if read.is_null() {
            break;
        }
        let text = unsafe { std::ffi::CStr::from_ptr(line.as_ptr()) }
            .to_string_lossy()
            .to_string();
        if let Some(value) = parse_field(&text, "Tgid:") {
            *tgid = value;
            found |= 1;
        } else if let Some(value) = parse_field(&text, "PPid:") {
            *ppid = value;
            found |= 2;
        } else if let Some(value) = parse_field(&text, "TracerPid:") {
            *tracer = value;
            found |= 4;
        }
    }
    unsafe { libc::fclose(file) };

    if found == 7 { 0 } else { -1 }
}

fn parse_field(line: &str, prefix: &str) -> Option<i32> {
    let rest = line.trim_start().strip_prefix(prefix)?;
    rest.split_whitespace().next()?.parse().ok()
}

/// `new_child_stack()`: the stack pointer the child of the fork-like syscall
/// `parent` is stopped in starts with.
pub unsafe fn new_child_stack(parent: &mut Tracee) -> Word {
    let mut stack: Word = 0;

    match crate::sysnum::get_sysnum(parent, RegVersion::Current) {
        crate::sysnum::PR_clone => {
            stack = crate::reg::peek_reg(parent, RegVersion::Current, crate::reg::Reg::Sysarg2);
        }
        crate::sysnum::PR_clone3 => {
            let args = crate::reg::peek_reg(parent, RegVersion::Current, crate::reg::Reg::Sysarg1);
            crate::mem::set_errno(0);
            stack = crate::mem::peek_word(&*parent, args + 5 * 8);
            let size = crate::mem::peek_word(&*parent, args + 6 * 8);
            stack = if crate::mem::errno() != 0 || stack == 0 { 0 } else { stack + size };
        }
        _ => {}
    }

    if stack != 0 {
        stack
    } else {
        crate::reg::peek_reg(parent, RegVersion::Current, crate::reg::Reg::StackPointer)
    }
}

/// `is_pending_child_of()`: whether `child`, stopped but unknown to PRoot yet,
/// was created by the fork-like syscall of `parent`.
unsafe fn is_pending_child_of(parent: &mut Tracee, child: &mut Tracee) -> bool {
    let flags = parent.pending_clone_flags;
    let (mut child_tgid, mut child_ppid, mut tracer) = (0, 0, 0);
    let (mut parent_tgid, mut parent_ppid, mut tracer2) = (0, 0, 0);

    if read_proc_status_ids(child.pid, &mut child_tgid, &mut child_ppid, &mut tracer) < 0
        || read_proc_status_ids(parent.pid, &mut parent_tgid, &mut parent_ppid, &mut tracer2) < 0
    {
        return false;
    }

    let related = if (flags & crate::compat::CLONE_THREAD as Word) != 0 {
        child_tgid == parent_tgid
    } else if (flags & crate::compat::CLONE_PARENT as Word) != 0 {
        child_ppid == parent_ppid
    } else {
        child_ppid == parent_tgid
    };
    if !related {
        return false;
    }

    #[cfg(target_arch = "aarch64")]
    {
        child.is_aarch32 = parent.is_aarch32;
    }
    if crate::reg::fetch_regs(child) < 0 {
        return false;
    }

    crate::reg::peek_reg(child, RegVersion::Current, crate::reg::Reg::StackPointer)
        == parent.pending_child_sp
}

/// `adopt_held_children()`: register the stopped tracees PRoot doesn't know yet
/// whose parent is blocked in a vfork-like syscall.
pub unsafe fn adopt_held_children() {
    let mut vfork_pending = false;
    for parent in tracees_snapshot() {
        if (*parent).pending_child
            && ((*parent).pending_clone_flags & crate::compat::CLONE_VFORK as Word) != 0
        {
            vfork_pending = true;
        }
    }
    if !vfork_pending {
        return;
    }

    for child in tracees_snapshot() {
        if !(*child).exe.is_empty()
            || (*child).sigstop != Sigstop::Pending
            || (*child).terminated
        {
            continue;
        }

        for parent in tracees_snapshot() {
            if !(*parent).pending_child
                || ((*parent).pending_clone_flags & crate::compat::CLONE_VFORK as Word) == 0
                || (*parent).exe.is_empty()
                || (*parent).terminated
                || !is_pending_child_of(&mut *parent, &mut *child)
            {
                continue;
            }

            (*parent).pending_child = false;
            attach_child(&mut *parent, (*parent).pending_clone_flags, (*child).pid);
            break;
        }
    }
}

/// `resolve_pending_child()`: register the child `parent` created with a
/// fork-like syscall that was reported without the new child's PID.
pub unsafe fn resolve_pending_child(parent: &mut Tracee) {
    match crate::sysnum::get_sysnum(parent, RegVersion::Original) {
        crate::sysnum::PR_clone | crate::sysnum::PR_clone3 | crate::sysnum::PR_fork
        | crate::sysnum::PR_vfork => {}
        _ => return,
    }

    parent.pending_child = false;
    let pid = crate::reg::peek_reg(parent, RegVersion::Current, crate::reg::Reg::SysargResult) as i32;

    let child = if pid > 0 { get_tracee(parent, pid, false) } else { std::ptr::null_mut() };
    if !child.is_null() && !(*child).exe.is_empty() {
        return;
    }

    let (mut tgid, mut ppid, mut tracer) = (0, 0, 0);
    if pid <= 0
        || read_proc_status_ids(pid, &mut tgid, &mut ppid, &mut tracer) < 0
        || tracer != std::process::id() as i32
    {
        note::note(
            Some(parent),
            note::WARNING,
            note::INTERNAL,
            &format!(
                "vpid {}: can't find the child of a fork reported without its pid",
                parent.vpid
            ),
        );
        parent.clone_stripped_newns = false;
        parent.clone_stripped_newnet = false;
        return;
    }

    attach_child(parent, parent.pending_clone_flags, pid);
}

/// `new_child()`: make `parent`'s new child inherit from it.
pub unsafe fn new_child(parent: &mut Tracee, clone_flags: Word) -> c_int {
    let mut clone_flags = clone_flags;
    let mut pid: libc::c_ulong = 0;

    let status = crate::reg::fetch_regs(parent);
    if status >= 0 && crate::sysnum::get_sysnum(parent, RegVersion::Current) == crate::sysnum::PR_clone
    {
        clone_flags = crate::reg::peek_reg(parent, RegVersion::Current, crate::reg::Reg::Sysarg1);
    } else if status >= 0
        && crate::sysnum::get_sysnum(parent, RegVersion::Current) == crate::sysnum::PR_clone3
    {
        clone_flags = crate::mem::peek_word(
            &*parent,
            crate::reg::peek_reg(parent, RegVersion::Current, crate::reg::Reg::Sysarg1),
        );
    }

    parent.fork_rewritten_after_seccomp = parent.restore_original_regs_after_seccomp_event;

    let status = crate::compat::ptrace(
        crate::compat::PTRACE_GETEVENTMSG as u32,
        parent.pid,
        std::ptr::null_mut(),
        &mut pid as *mut libc::c_ulong as *mut std::os::raw::c_void,
    );
    if status < 0 || pid == 0 {
        note::verbose(
            parent,
            1,
            &format!("vpid {}: fork event without the child's pid", parent.vpid),
        );
        parent.pending_child = true;
        parent.pending_clone_flags = clone_flags;
        parent.pending_child_sp = new_child_stack(parent);
        adopt_held_children();
        return 0;
    }

    attach_child(parent, clone_flags, pid as i32)
}


/// `attach_child()`: register `pid` as the new child of `parent`.
unsafe fn attach_child(parent: &mut Tracee, clone_flags: Word, pid: i32) -> c_int {
    let mut child = get_tracee(parent, pid, false);

    if child.is_null() && !is_still_traced(pid) {
        note::verbose(
            parent,
            1,
            &format!("vpid {}: child {} is gone already", parent.vpid, pid),
        );
        parent.fork_rewritten_after_seccomp = false;
        parent.clone_stripped_newns = false;
        parent.clone_stripped_newnet = false;
        return 0;
    }

    if !child.is_null() && !(*child).exe.is_empty() {
        note::verbose(
            parent,
            1,
            &format!(
                "vpid {}: pid {} reused, dropping vpid {}",
                parent.vpid,
                pid,
                (*child).vpid
            ),
        );
        terminate_tracee(&mut *child);
        child = std::ptr::null_mut();
    }

    if child.is_null() {
        child = new_tracee(pid);
    }
    if child.is_null() {
        note::note(
            Some(parent),
            note::WARNING,
            note::SYSTEM,
            "running out of memory",
        );
        return -libc::ENOMEM;
    }

    (*child).verbose = parent.verbose;
    (*child).seccomp = parent.seccomp;
    (*child).sysexit_pending = parent.sysexit_pending;
    (*child).execfn_addr = parent.execfn_addr;
    (*child).auxv_fd = parent.auxv_fd;
    (*child).no_new_privs = parent.no_new_privs;
    (*child).seen_execve = parent.seen_execve;
    #[cfg(target_arch = "aarch64")]
    {
        (*child).pokedata_workaround_stub_addr = parent.pokedata_workaround_stub_addr;
        (*child).is_aarch32 = parent.is_aarch32;
    }

    if parent.fork_rewritten_after_seccomp {
        parent.fork_rewritten_after_seccomp = false;
        (*child)._regs[RegVersion::OriginalSeccompRewrite as usize] =
            parent._regs[RegVersion::OriginalSeccompRewrite as usize];
        (*child).restore_regs_at_first_stop = true;
    }

    talloc::talloc_free((*child).heap as Ctx);
    (*child).heap = if (clone_flags & crate::compat::CLONE_VM as Word) != 0 {
        talloc::talloc_reference(child as Ctx, parent.heap as Ctx) as *mut Heap
    } else {
        talloc::talloc_memdup(
            child as Ctx,
            parent.heap as *const u8,
            std::mem::size_of::<Heap>(),
        ) as *mut Heap
    };
    if (*child).heap.is_null() {
        return -libc::ENOMEM;
    }

    (*child).load_info = talloc::talloc_reference(child as Ctx, parent.load_info as Ctx) as *mut LoadInfo;

    if (clone_flags & crate::compat::CLONE_PARENT as Word) != 0 {
        (*child).parent = parent.parent;
    } else {
        (*child).parent = parent;
    }

    (*child).clone = (clone_flags & crate::compat::CLONE_THREAD as Word) != 0;

    let ptrace_options = if clone_flags == 0 {
        libc::PTRACE_O_TRACEFORK
    } else if (clone_flags & 0xFF) == libc::SIGCHLD as Word {
        libc::PTRACE_O_TRACEFORK
    } else if (clone_flags & crate::compat::CLONE_VFORK as Word) != 0 {
        libc::PTRACE_O_TRACEVFORK
    } else {
        libc::PTRACE_O_TRACECLONE
    };

    if !parent.as_ptracee.ptracer.is_null()
        && ((ptrace_options & parent.as_ptracee.options as i32) != 0
            || (clone_flags & crate::compat::CLONE_PTRACE as Word) != 0)
    {
        crate::ptrace::attach_to_ptracer(&mut *child, &mut *parent.as_ptracee.ptracer);
        (*child).as_ptracee.options |= parent.as_ptracee.options
            & (libc::PTRACE_O_TRACECLONE
                | libc::PTRACE_O_TRACEEXEC
                | libc::PTRACE_O_TRACEEXIT
                | libc::PTRACE_O_TRACEFORK
                | libc::PTRACE_O_TRACESYSGOOD
                | libc::PTRACE_O_TRACEVFORK
                | libc::PTRACE_O_TRACEVFORKDONE) as Word;
    }

    talloc::talloc_free((*child).fs as Ctx);
    if (clone_flags & crate::compat::CLONE_FS as Word) != 0 {
        (*child).fs = talloc::talloc_reference(child as Ctx, parent.fs as Ctx) as *mut FileSystemNameSpace;
    } else {
        (*child).fs = talloc::talloc_zero_size(
            child as Ctx,
            std::mem::size_of::<FileSystemNameSpace>(),
        ) as *mut FileSystemNameSpace;
        if (*child).fs.is_null() {
            return -libc::ENOMEM;
        }
        (*(*child).fs).cwd = (*(*parent).fs).cwd.clone();
        (*(*child).fs).covered_cwd = (*(*parent).fs).covered_cwd.clone();
        (*(*child).fs).pending_cwd = Vec::new();
        (*(*child).fs).bindings = BindingsList::default();

        if parent.clone_stripped_newns && !(*(*parent).fs).bindings.guest.list.is_empty() {
            let status = crate::path::binding::copy_bindings(&mut *child, (*parent).fs);
            if status < 0 {
                return status;
            }
        } else {
            (*(*child).fs).bindings.guest.list = (*(*parent).fs).bindings.guest.list.clone();
            (*(*child).fs).bindings.host.list = (*(*parent).fs).bindings.host.list.clone();
        }
    }

    parent.clone_stripped_newns = false;

    (*child).fake_netns = parent.fake_netns || parent.clone_stripped_newnet;
    parent.clone_stripped_newnet = false;

    let status = crate::netlink_fds::inherit_netlink_fds(
        &mut *child,
        &*parent,
        (clone_flags & crate::compat::CLONE_FILES as Word) != 0,
    );
    if status < 0 {
        return status;
    }

    (*child).exe = parent.exe.clone();
    (*child).qemu = parent.qemu;
    (*child).glue = parent.glue.clone();
    (*child).host_ldso_paths = parent.host_ldso_paths;
    (*child).guest_ldso_paths = parent.guest_ldso_paths;
    (*child).tool_name = parent.tool_name;

    crate::extension::inherit_extensions(&mut *child, parent, clone_flags);

    if (*child).sigstop == Sigstop::Pending && !(*child).running {
        let mut keep_stopped = false;

        (*child).sigstop = Sigstop::Allowed;
        crate::reg::restore_child_regs_after_seccomp(&mut *child);

        if !(*child).as_ptracee.ptracer.is_null() {
            keep_stopped = crate::wait::handle_ptracee_event(
                &mut *child,
                __w_stopcode(libc::SIGSTOP),
            );
            (*child).as_ptracee.event4_proot.pending = false;
            (*child).as_ptracee.event4_proot.value = 0;
        }

        if !keep_stopped {
            crate::event::restart_tracee(&mut *child, 0);
        }
    }

    note::verbose(
        &*child,
        1,
        &format!("vpid {}: pid {}", (*child).vpid, (*child).pid),
    );

    0
}

/// `__W_STOPCODE()`.
pub fn __w_stopcode(signal: c_int) -> c_int {
    (signal << 8) | 0x7f
}

/// `unshare_fs()`: stop sharing the file-system name-space of `tracee` with the
/// tracees it shares it with since a clone(CLONE_FS).
pub unsafe fn unshare_fs(tracee: &mut Tracee, new_mount_ns: bool) -> c_int {
    let previous = tracee.fs;

    if talloc::talloc_reference_count(previous as Ctx) == 0 {
        if !new_mount_ns {
            return 0;
        }
        if talloc::talloc_reference_count((*previous).bindings.guest.list.as_ptr() as Ctx) == 0
            && talloc::talloc_reference_count((*previous).bindings.host.list.as_ptr() as Ctx) == 0
        {
            return 0;
        }
        return crate::path::binding::copy_bindings(tracee, previous);
    }

    let fs = talloc::talloc_zero_size(tracee as *mut Tracee as Ctx, std::mem::size_of::<FileSystemNameSpace>())
        as *mut FileSystemNameSpace;
    if fs.is_null() {
        return -libc::ENOMEM;
    }

    (*fs).cwd = (*previous).cwd.clone();
    (*fs).covered_cwd = (*previous).covered_cwd.clone();
    (*fs).pending_cwd = Vec::new();
    (*fs).bindings = BindingsList::default();

    tracee.fs = fs;

    let status = if new_mount_ns {
        crate::path::binding::copy_bindings(tracee, previous)
    } else {
        (*fs).bindings.guest.list = (*previous).bindings.guest.list.clone();
        (*fs).bindings.host.list = (*previous).bindings.host.list.clone();
        if fs.is_null() { -libc::ENOMEM } else { 0 }
    };

    if status < 0 {
        tracee.fs = previous;
        talloc::talloc_free(fs as Ctx);
        return status;
    }

    talloc::talloc_unlink(tracee as *mut Tracee as Ctx, previous as Ctx);
    0
}

/// `reparent_config()`: helper for `swap_config()`.
unsafe fn reparent_config(new_parent: &mut Tracee, old_parent: &mut Tracee) {
    new_parent.verbose = old_parent.verbose;

    let pairs: [(*mut Ctx, *mut Ctx); 5] = [
        (&mut old_parent.fs as *mut *mut FileSystemNameSpace as *mut Ctx,
         &mut new_parent.fs as *mut *mut FileSystemNameSpace as *mut Ctx),
        (&mut old_parent.exe as *mut Vec<u8> as *mut Ctx, std::ptr::null_mut()),
        (&mut old_parent.qemu as *mut *mut *mut c_char as *mut Ctx, std::ptr::null_mut()),
        (&mut old_parent.glue as *mut Vec<u8> as *mut Ctx, std::ptr::null_mut()),
        (&mut old_parent.extensions as *mut *mut Extensions as *mut Ctx, std::ptr::null_mut()),
    ];
    let _ = pairs;

    talloc::talloc_reparent(
        old_parent as *mut Tracee as Ctx,
        new_parent as *mut Tracee as Ctx,
        old_parent.fs as Ctx,
    );
    new_parent.fs = old_parent.fs;

    talloc::talloc_reparent(
        old_parent as *mut Tracee as Ctx,
        new_parent as *mut Tracee as Ctx,
        old_parent.extensions as *mut Extensions as Ctx,
    );
    new_parent.extensions = old_parent.extensions;

    talloc::talloc_reparent(
        old_parent as *mut Tracee as Ctx,
        new_parent as *mut Tracee as Ctx,
        old_parent.ctx,
    );
}

/// `swap_config()`: swap configuration between `tracee1` and `tracee2`.
pub unsafe fn swap_config(tracee1: &mut Tracee, tracee2: &mut Tracee) -> c_int {
    let tmp = talloc::talloc_zero_size(tracee1.ctx, std::mem::size_of::<Tracee>()) as *mut Tracee;
    if tmp.is_null() {
        return -libc::ENOMEM;
    }
    (*tmp).fs = std::ptr::null_mut();
    (*tmp).extensions = std::ptr::null_mut();
    (*tmp).ctx = std::ptr::null_mut();

    reparent_config(&mut *tmp, tracee1);
    reparent_config(tracee1, tracee2);
    reparent_config(tracee2, &mut *tmp);
    0
}

/// `kill_all_tracees()`: send the KILL signal to all tracees.
pub unsafe fn kill_all_tracees() {
    ALL_TRACEES_KILLED.store(true, std::sync::atomic::Ordering::SeqCst);
    for tracee in tracees_snapshot() {
        libc::kill((*tracee).pid, libc::SIGKILL);
    }
}

/// `were_all_tracees_killed()`.
pub fn were_all_tracees_killed() -> bool {
    ALL_TRACEES_KILLED.load(std::sync::atomic::Ordering::SeqCst)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Regression: freeing a terminated tracee while iterating over the registry deadlocked on the registry mutex,
    /// which hung PRoot right after the first tracee exited.
    #[test]
    fn free_terminated_tracees_does_not_deadlock() {
        let tracee = unsafe { new_tracee(i32::MAX - 1) };
        assert!(!tracee.is_null());
        unsafe { (*tracee).terminated = true };

        let (done, finished) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            unsafe { free_terminated_tracees() };
            let _ = done.send(());
        });
        finished
            .recv_timeout(std::time::Duration::from_secs(10))
            .expect("free_terminated_tracees() deadlocked on the tracee registry");
        assert!(!tracees_snapshot().contains(&tracee));
    }

    /// Regression: a zero-filled `Option<Vec<_>>` is `Some(vec![])`, which made
    /// `which()` skip $PATH and reject every bare command name.
    #[test]
    fn new_tracee_has_no_explicit_path_list() {
        unsafe {
            let tracee = new_dummy_tracee(std::ptr::null_mut());
            assert!(!tracee.is_null());
            assert!((*tracee).reconf.paths.is_none());
            assert!((*tracee).reconf.tracee.is_null());
        }
    }
}
