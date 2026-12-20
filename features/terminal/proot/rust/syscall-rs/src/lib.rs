//! Port of `syscall/syscall.c`: the generic syscall translation stage.
//!
//! Ported: `get_sysarg_path()`, `set_sysarg_data()`, `set_sysarg_path()`,
//! `is_voided_syscall()`, `kernel_cancels_voided_syscall()` and
//! `translate_syscall()`.
//!
//! `translate_syscall()` drives everything else: the chained syscalls of
//! `syscall/chain.c` ([`Chain`] of chain-rs), the extensions
//! ([`Extension`]), the enter and exit translations
//! ([`translate_syscall_enter`], [`translate_syscall_exit`]) and the register
//! bank of `tracee/reg.c` ([`Regs`] of reg-rs). They are behind the
//! [`SyscallHost`] trait, and the registers behind [`SyscallRegs`], so this
//! state machine can be read and tested on its own.

use chain_rs::{Chain, SysnumWorkaroundState};

pub mod regs;

/// `PATH_MAX`.
pub const PATH_MAX: usize = 4096;

/// `SYSCALL_AVOIDER`, as the guest ABI sees it: the syscall PRoot replaces
/// the ones it answers itself with. `-1` on AArch64 ("Syscall -2 appears to
/// cause some odd side effects"), `222` (tuxcall) on ARM EABI, `-2`
/// elsewhere (`arch.h`).
#[cfg(target_arch = "aarch64")]
pub const SYSCALL_AVOIDER: i64 = -1;
#[cfg(target_arch = "arm")]
pub const SYSCALL_AVOIDER: i64 = 222;
#[cfg(not(any(target_arch = "aarch64", target_arch = "arm")))]
pub const SYSCALL_AVOIDER: i64 = -2;

/// The syscall PRoot uses to void a syscall (`PR_void`), as `set_sysnum()`
/// takes it.
pub const PR_VOID: i32 = -1;

/// `PR_brk`: the syscall whose first argument is zeroed when a syscall can't
/// be avoided, so that it only queries the break value.
pub const PR_BRK: i32 = sysnum_rs::sysnum::Sysnum::brk as i32;

/// `PTRACE_SYSCALL`, the restart mode that stops at the syscall exit: the
/// kernel's request number, from the one place that defines it.
pub const PTRACE_SYSCALL: i32 = ptrace_rs::request::SYSCALL as i32;
/// `PTRACE_CONT`, the restart mode that never stops at the syscall exit.
pub const PTRACE_CONT: i32 = ptrace_rs::request::CONT as i32;

/// `SYSNUM_WORKAROUND_INACTIVE`.
pub const SYSNUM_WORKAROUND_INACTIVE: i32 = 0;
/// `SYSNUM_WORKAROUND_PROCESS_FAULTY_CALL`.
pub const SYSNUM_WORKAROUND_PROCESS_FAULTY_CALL: i32 = 1;
/// `SYSNUM_WORKAROUND_PROCESS_REPLACED_CALL`.
pub const SYSNUM_WORKAROUND_PROCESS_REPLACED_CALL: i32 = 2;

/// The registers `get_sysarg_path()` and `translate_syscall()` read and
/// write.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Reg {
    /// `SYSARG_NUM`.
    Num,
    /// `SYSARG_1` .. `SYSARG_6`.
    Arg1,
    Arg2,
    Arg3,
    Arg4,
    Arg5,
    Arg6,
    /// `SYSARG_RESULT`.
    Result,
    /// `STACK_POINTER`.
    StackPointer,
    /// `INSTR_POINTER`.
    InstructionPointer,
}

/// The register bank of the tracee: `peek_reg()` and `poke_reg()` of
/// `tracee/reg.c`.
pub trait SyscallRegs {
    /// `peek_reg(tracee, version, reg)`, `original` selecting the ORIGINAL
    /// bank.
    fn peek(&self, original: bool, reg: Reg) -> u64;
    /// `poke_reg(tracee, reg, value)`: writes the CURRENT bank.
    fn poke(&mut self, reg: Reg, value: u64);
    /// `peek_reg(tracee, MODIFIED, reg)`: the bank the enter stage left.
    fn peek_modified(&self, reg: Reg) -> u64;
    /// `save_current_regs(tracee, version)`, `original` selecting ORIGINAL.
    fn save_current(&mut self, original: bool);
    /// `tracee->_regs_were_changed = true`: the CURRENT bank must be pushed
    /// even though [`SyscallRegs::save_current`] just cleared the flag (the C
    /// re-marks it after saving ORIGINAL, in `execve/exit.c`).
    fn mark_changed(&mut self);
    /// `set_sysnum(tracee, sysnum)`.
    fn set_sysnum(&mut self, sysnum: i32);
    /// `get_sysnum(tracee, ORIGINAL)`.
    fn original_sysnum(&self) -> i32;
    /// `get_sysnum(tracee, CURRENT)`: the number the tracee runs, as the
    /// enter stage may have changed it.
    fn current_sysnum(&self) -> i32;
    /// `push_specific_regs(tracee, override_sysnum)`: `Ok(())` when the
    /// registers were pushed, the C's negative status otherwise.
    fn push_specific(&mut self, override_sysnum: bool) -> Result<(), i32>;
    /// Carry `tracee->restore_original_regs` and
    /// `tracee->restore_original_regs_after_seccomp_event` to the register
    /// cache, which `push_specific()` reads: the C keeps them on the one
    /// tracee.
    fn set_restore_flags(&mut self, original: bool, after_seccomp: bool);
    /// `is_32on64_mode(tracee)`: a 32-bit ABI on a 64-bit kernel, where the
    /// avoider and every register value is truncated to 32 bits.
    fn is_32on64_mode(&self) -> bool;
    /// `sizeof_word(tracee)`: half the host word for a 32-bit tracee on a
    /// 64-bit kernel, the host word otherwise (the C inline over
    /// `is_32on64_mode()`).
    fn sizeof_word(&self) -> usize {
        let word = std::mem::size_of::<usize>();
        if self.is_32on64_mode() {
            word / 2
        } else {
            word
        }
    }
    /// `get_systrap_size(tracee)`: the size of the trapped instruction, 2 on
    /// ARM Thumb, the architecture's `SYSTRAP_SIZE` otherwise. `None` when the
    /// register source has no such notion.
    fn systrap_size(&self) -> Option<u64> {
        None
    }
    /// `get_abi(tracee)`: the ABI of the syscall being translated.
    fn abi(&self) -> abi_rs::Abi;
    /// `tracee->is_aarch32 = is_aarch32_regs(tracee, CURRENT)`, which the
    /// execve exit does before reading the ABI of the new program.
    fn update_is_aarch32(&mut self);
}

/// The tracee fields the syscall stages share with the event loop: the C
/// keeps them on the one `Tracee` both sides use.
pub trait TraceeState {
    /// `tracee->exe != NULL`: the tracee runs a program.
    fn has_exe(&self) -> bool;
    /// `IS_IN_SYSENTER(tracee)`.
    fn is_enter_stage(&self) -> bool;
    /// `tracee->restart_how`, which the event loop reads after the call.
    fn restart_how(&self) -> i32;
    /// Sets `tracee->restart_how`.
    fn set_restart_how(&mut self, how: i32);
    /// `tracee->status`, the status the exit stage takes over.
    fn status(&self) -> i32;
    /// Sets `tracee->status`.
    fn set_status(&mut self, status: i32);
    /// `tracee->sysexit_pending`, whether the event loop has to wait for the
    /// syscall exit.
    fn set_sysexit_pending(&mut self, pending: bool);
    /// `tracee->restore_original_regs`.
    fn set_restore_original_regs(&mut self, restore: bool);
    /// `tracee->restore_original_regs`.
    fn restore_original_regs(&self) -> bool;
    /// `tracee->restore_original_regs_after_seccomp_event`.
    fn restore_original_regs_after_seccomp_event(&self) -> bool;
    /// Sets `tracee->restore_original_regs_after_seccomp_event`.
    fn set_restore_original_regs_after_seccomp_event(&mut self, restore: bool);
    /// `tracee->voided_syscall_cancelled`.
    fn set_voided_syscall_cancelled(&mut self, cancelled: bool);
    /// `tracee->restore_sysarg1_after_sigsys`.
    fn restore_sysarg1_after_sigsys(&self) -> bool;
    /// Sets `tracee->restore_sysarg1_after_sigsys`.
    fn set_restore_sysarg1_after_sigsys(&mut self, restore: bool);

    // The ptrace emulation (`ptrace/ptrace.c`, `ptrace/wait.c`): the fields
    // of the C's `Tracee` under `as_ptracer` and `as_ptracee`, and the
    // operations the C does on the tracee list.  The pid names the tracee, as
    // the C reaches any of them through its global list: @pid is the one this
    // translation runs for, or another one (a ptracee).  The default methods
    // are the zeroed fields of a fresh `Tracee`: a translation that involves
    // no ptrace sees exactly that.  The live tracee state overrides them all.

    /// `tracee->as_ptracer.waits_in`: `DOESNT_WAIT` (0), `WAITS_IN_KERNEL`
    /// (1) or `WAITS_IN_PROOT` (2).
    fn waits_in(&self, _pid: i32) -> i32 {
        0
    }
    /// Sets `as_ptracer.waits_in`.
    fn set_waits_in(&mut self, _pid: i32, _waits_in: i32) {}
    /// `as_ptracer.nb_ptracees`.
    fn nb_ptracees(&self, _pid: i32) -> usize {
        0
    }
    /// `as_ptracer.wait_pid`.
    fn wait_pid(&self, _pid: i32) -> i32 {
        0
    }
    /// Sets `as_ptracer.wait_pid`.
    fn set_wait_pid(&mut self, _pid: i32, _wait_pid: i32) {}
    /// `as_ptracer.wait_options`.
    fn wait_options(&self, _pid: i32) -> u64 {
        0
    }
    /// Sets `as_ptracer.wait_options`.
    fn set_wait_options(&mut self, _pid: i32, _wait_options: u64) {}
    /// `as_ptracee.ptracer`, by pid.
    fn ptracer_of(&self, _pid: i32) -> Option<i32> {
        None
    }
    /// `as_ptracee.options`.
    fn options_of(&self, _pid: i32) -> u64 {
        0
    }
    /// Sets `as_ptracee.options`.
    fn set_options_of(&mut self, _pid: i32, _options: u64) {}
    /// `as_ptracee.ignore_syscalls`.
    fn ignore_syscalls_of(&self, _pid: i32) -> bool {
        false
    }
    /// Sets `as_ptracee.ignore_syscalls`.
    fn set_ignore_syscalls_of(&mut self, _pid: i32, _ignore: bool) {}
    /// `as_ptracee.ignore_loader_syscalls`.
    fn ignore_loader_syscalls_of(&self, _pid: i32) -> bool {
        false
    }
    /// Sets `as_ptracee.ignore_loader_syscalls`.
    fn set_ignore_loader_syscalls_of(&mut self, _pid: i32, _ignore: bool) {}
    /// `as_ptracee.event4.proot`: the last event PRoot has to handle.
    fn proot_event_of(&self, _pid: i32) -> (i32, bool) {
        (0, false)
    }
    /// Sets `as_ptracee.event4.proot`.
    fn set_proot_event_of(&mut self, _pid: i32, _value: i32, _pending: bool) {}
    /// `as_ptracee.event4.ptracer`: the last event the ptracer has to see.
    fn ptracer_event_of(&self, _pid: i32) -> (i32, bool) {
        (0, false)
    }
    /// Sets `as_ptracee.event4.ptracer`.
    fn set_ptracer_event_of(&mut self, _pid: i32, _value: i32, _pending: bool) {}
    /// `as_ptracee.is_zombie`.
    fn is_zombie_of(&self, _pid: i32) -> bool {
        false
    }
    /// `if (tracee->seccomp == ENABLED) tracee->seccomp = DISABLING`: a
    /// ptracer can no longer be accelerated.
    fn disable_seccomp(&mut self, _pid: i32) {}
    /// `get_tracee(current, pid, false)`: the pid of a known tracee.
    fn tracee(&self, _pid: i32) -> Option<i32> {
        None
    }
    /// `get_tracee(current, pid, false)->exe == NULL`.
    fn tracee_has_no_exe(&self, _pid: i32) -> bool {
        false
    }
    /// `get_stopped_ptracee(current, pid, only_with_pevent, options)`.
    fn stopped_ptracee(
        &self,
        _pid: i32,
        _only_with_pevent: bool,
        _wait_options: u64,
    ) -> Option<i32> {
        None
    }
    /// `has_ptracees(current, pid, options)`.
    fn has_ptracees(&self, _pid: i32, _wait_options: u64) -> bool {
        false
    }
    /// `attach_to_ptracer(ptracee, ptracer)`.
    fn attach_to_ptracer(&mut self, _ptracee: i32, _ptracer: i32) {}
    /// `detach_from_ptracer(ptracee)`.
    fn detach_from_ptracer(&mut self, _ptracee: i32) {}
    /// `TALLOC_FREE(zombie)`: a notified zombie is gone.
    fn free_zombie(&mut self, _pid: i32) {}
    /// `tracee->parent`, by pid.
    fn parent_of(&self, _pid: i32) -> Option<i32> {
        None
    }
    /// `tracee->clone`.
    fn is_clone(&self, _pid: i32) -> bool {
        false
    }
    /// `kill(pid, SIGSTOP)`: 0 or -errno.
    fn kill_stop(&mut self, _pid: i32) -> i32 {
        0
    }
    /// The tracee-list part of `update_wait_status(ptracer, ptracee)`: the
    /// register and memory side (restarting the original syscall, poking the
    /// event) is the caller's.
    fn update_wait_status(
        &mut self,
        _ptracer: i32,
        _ptracee: i32,
    ) -> Option<tracee_registry_rs::WaitStatusUpdate> {
        None
    }
    /// The rest of `update_wait_status()`: the ptracee's event is not
    /// pending anymore and a notified zombie is freed.
    fn finish_wait_status(&mut self, _ptracee: i32) {}
    /// Queue an operation on another tracee that only the event loop can do
    /// (it owns the other tracees' registers and restart state).
    fn queue_ptrace_request(&mut self, _request: PtraceRequest) {}
}

/// An operation the ptrace emulation asks for on another tracee, done by the
/// event loop after the current translation (the C does it right there, on
/// the one `Tracee` struct it has).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PtraceRequest {
    /// `handle_tracee_event(ptracee, event)` when an event is pending, then
    /// `restart_tracee(ptracee, signal)`.  The restarting signal is the
    /// computed one, or the ptracer's forced one.
    TraceeEvent {
        /// The ptracee to handle and restart.
        ptracee: i32,
        /// The ptracee's pending PRoot event (`PTRACEE.event4.proot`).
        event: Option<i32>,
        /// The signal to restart with when no event is handled
        /// (`PTRACEE.event4.proot.value`).
        signal: i32,
        /// The signal the ptracer passed to `PTRACE_CONT`/`PTRACE_SYSCALL`/
        /// ... (`None` for the C's -1, no forced signal).
        forced_signal: Option<i32>,
        /// `ptracee->restart_how`, set before the event is handled for
        /// `PTRACE_SINGLESTEP`/`PTRACE_SINGLEBLOCK`.
        restart_how: Option<i32>,
    },
    /// `tracee->sigstop = sigstop` (the `SIGSTOP_IGNORED` of a woken
    /// ptracer).
    SetSigstop {
        /// The tracee whose stop disposition changes.
        tracee: i32,
        /// The `SIGSTOP_*` value.
        sigstop: i32,
    },
}

/// Everything `translate_syscall()` drives besides the registers and the
/// tracee state.
pub trait SyscallHost {
    /// `tracee->pid`: the process the stage reads memory from.
    fn pid(&self) -> i32;
    /// `tracee->regs_fetched_at_stop`, and then `fetch_regs(tracee)`:
    /// `Ok(())` if the registers are there.
    fn fetch_regs_if_needed(&mut self) -> Result<(), i32>;
    /// `tracee->chain`, the chained syscalls: each tracee has its own.
    fn chain(&mut self, pid: i32) -> &mut Chain;
    /// `notify_extensions(tracee, event, ...)`: the C's status, with the
    /// tracee, its registers and its pid at hand for the events that need
    /// them (the chained syscalls).
    fn notify_extensions(
        &mut self,
        pid: i32,
        event: ExtensionEvent,
        tracee: &mut dyn TraceeState,
        regs: &mut dyn SyscallRegs,
    ) -> i32;
    /// `translate_syscall_enter(tracee)`: the C's status.
    fn translate_syscall_enter(
        &mut self,
        pid: i32,
        tracee: &mut dyn TraceeState,
        regs: &mut dyn SyscallRegs,
    ) -> i32;
    /// `translate_syscall_exit(tracee)`.
    fn translate_syscall_exit(
        &mut self,
        pid: i32,
        tracee: &mut dyn TraceeState,
        regs: &mut dyn SyscallRegs,
    );
    /// `chain_next_syscall(tracee)`.
    fn chain_next_syscall(
        &mut self,
        pid: i32,
        tracee: &mut dyn TraceeState,
        regs: &mut dyn SyscallRegs,
    );
    /// `restart_current_syscall_as_chained(tracee)`: the C's status.
    fn restart_current_syscall_as_chained(
        &mut self,
        pid: i32,
        tracee: &mut dyn TraceeState,
        regs: &mut dyn SyscallRegs,
    ) -> i32;
    /// `print_current_regs(tracee, verbose_level, message)`.
    fn print_current_regs(&mut self, verbose_level: i32, message: &str);
    /// Whether the host kernel cancels a voided syscall, that is whether
    /// `SYSCALL_AVOIDER` is negative for this architecture (see
    /// [`kernel_cancels_voided_syscall`]).
    fn kernel_cancels_voided_syscall(&self) -> bool;
}

/// The extension notification events of `translate_syscall()`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ExtensionEvent {
    /// `SYSCALL_CHAINED_ENTER`.
    SyscallChainedEnter,
    /// `SYSCALL_CHAINED_EXIT`.
    SyscallChainedExit,
}

/// `get_sysarg_path()`: copies the NUL-terminated path of at most `PATH_MAX`
/// bytes at the address held in `reg` into `path`. Returns its size, or
/// `-errno`.
pub fn get_sysarg_path<R: SyscallRegs, M>(
    regs: &R,
    memory: &mut M,
    reg: Reg,
) -> Result<Vec<u8>, i32>
where
    M: FnMut(u64, usize) -> Result<Vec<u8>, i32> + ?Sized,
{
    let src = regs.peek(false, reg);
    // The parameter may be NULL, which some syscalls allow (utimensat(2)).
    if src == 0 {
        return Ok(Vec::new());
    }

    let path = memory(src, PATH_MAX)?;
    let length = match path.iter().position(|&byte| byte == 0) {
        Some(length) => length,
        // read_string() fills at most PATH_MAX bytes and needs the NUL.
        None => return Err(-36), // -ENAMETOOLONG
    };
    Ok(path[..length].to_vec())
}

/// `set_sysarg_data()`: writes `data` to a new block of the tracee memory
/// and makes `reg` point to it. `Ok(address)` or `-errno`.
pub fn set_sysarg_data<
    R: SyscallRegs,
    A: FnMut(usize) -> u64,
    W: FnMut(u64, &[u8]) -> Result<(), i32>,
>(
    regs: &mut R,
    alloc: &mut A,
    write: &mut W,
    data: &[u8],
    reg: Reg,
) -> Result<u64, i32> {
    let tracee_ptr = alloc(data.len());
    if tracee_ptr == 0 {
        return Err(-14); // -EFAULT
    }
    write(tracee_ptr, data)?;
    regs.poke(reg, tracee_ptr);
    Ok(tracee_ptr)
}

/// `set_sysarg_path()`: `set_sysarg_data()` of the NUL-terminated `path`.
pub fn set_sysarg_path<
    R: SyscallRegs,
    A: FnMut(usize) -> u64,
    W: FnMut(u64, &[u8]) -> Result<(), i32>,
>(
    regs: &mut R,
    alloc: &mut A,
    write: &mut W,
    path: &[u8],
    reg: Reg,
) -> Result<u64, i32> {
    let length = path
        .iter()
        .position(|&byte| byte == 0)
        .unwrap_or(path.len());
    let mut data = path[..length].to_vec();
    data.push(0);
    set_sysarg_data(regs, alloc, write, &data, reg)
}

/// `translate_path2()` of `syscall/enter.c`: translate the path `reg` of the
/// current syscall holds, for an argument of `type` (a symlink's target is
/// not dereferenced), and put the result back in the tracee's memory.
///
/// `translate` is `translate_path(tracee, new_path, dir_fd, path,
/// type != SYMLINK)` and `set_sysarg_path` the one above. An empty path (a
/// NULL argument) is left alone. Returns -errno or 0.
pub fn translate_path2<R, T>(
    regs: &mut R,
    memory: &mut SysargMemory,
    dir_fd: i32,
    path: &[u8],
    reg: Reg,
    is_symlink_target: bool,
    translate: T,
) -> i32
where
    R: SyscallRegs,
    T: FnOnce(i32, &[u8], bool) -> Result<Vec<u8>, i32>,
{
    // Special case where the argument was NULL.
    if path.is_empty() {
        return 0;
    }

    // Translate the original path.
    let new_path = match translate(dir_fd, path, !is_symlink_target) {
        Ok(new_path) => new_path,
        Err(status) => return status,
    };

    match set_sysarg_path(regs, &mut memory.alloc, &mut memory.write, &new_path, reg) {
        Ok(_) => 0,
        Err(status) => status,
    }
}

/// The tracee's memory, as the path translation functions need it: a way to
/// read a path, and to write a new one.
pub struct SysargMemory<'a> {
    /// `read_string(tracee, dst, src, max)`.
    pub read: &'a mut MemoryRead<'a>,
    /// `alloc_mem(tracee, size)`.
    pub alloc: &'a mut (dyn FnMut(usize) -> u64 + 'a),
    /// `write_data(tracee, dest, src, size)`.
    pub write: &'a mut MemoryWrite<'a>,
}

/// Reading the tracee's memory: an address and a size in, the bytes out.
pub type MemoryRead<'a> = dyn FnMut(u64, usize) -> Result<Vec<u8>, i32> + 'a;

/// Writing the tracee's memory: an address and the bytes in.
pub type MemoryWrite<'a> = dyn FnMut(u64, &[u8]) -> Result<(), i32> + 'a;

/// `translate_sysarg()` of `syscall/enter.c`: read the path `reg` of the
/// current syscall holds, with `get_sysarg_path`, and translate it relative
/// to the working directory with [`translate_path2`].
pub fn translate_sysarg<R, T>(
    regs: &mut R,
    memory: &mut SysargMemory,
    get_sysarg_path_reg: Reg,
    reg: Reg,
    is_symlink_target: bool,
    translate: T,
) -> i32
where
    R: SyscallRegs,
    T: FnOnce(i32, &[u8], bool) -> Result<Vec<u8>, i32>,
{
    const AT_FDCWD: i32 = -100;

    // Extract the original path.
    let read = &mut *memory.read;
    let old_path = match get_sysarg_path(regs, read, get_sysarg_path_reg) {
        Ok(path) => path,
        Err(status) => return status,
    };

    translate_path2(
        regs,
        memory,
        AT_FDCWD,
        &old_path,
        reg,
        is_symlink_target,
        translate,
    )
}

/// When [`translate_unlinked_path`] should look for a binding to the file
/// it removes: `keep` is the C's argument, `bind_mount_emulated` its global.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct KeepBoundFile {
    pub keep: bool,
    pub bind_mount_emulated: bool,
}

/// What [`translate_unlinked_path`] did with the paths.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct UnlinkedPath {
    /// -errno or 0.
    pub status: i32,
    /// The host path of the file, when looked for.
    pub host_path: Vec<u8>,
    /// The guest path of the file, when looked for.
    pub guest_path: Vec<u8>,
}

/// `translate_unlinked_path()` of `syscall/enter.c`: translate the path
/// `reg` of unlink(2) or unlinkat(2), relative to `dir_fd`, as
/// [`translate_path2`] does. If `keep` is true, the host and guest paths of
/// the file to remove may be reported, for `keep_bound_file()`; the guest
/// path is left as is, or emptied, otherwise.
///
/// `bind_mount_emulated` is the C's global of that name (whether the guest
/// made a bind mount), `translate_path_guest` the C's, and `set_sysarg_path`
/// the one above.
pub fn translate_unlinked_path<R, T, G>(
    regs: &mut R,
    memory: &mut SysargMemory,
    dir_fd: i32,
    reg: Reg,
    keep: KeepBoundFile,
    translate_path2_fn: T,
    translate_path_guest: G,
) -> UnlinkedPath
where
    R: SyscallRegs,
    T: FnOnce(&mut R, &mut SysargMemory, i32, &[u8], Reg) -> i32,
    G: FnOnce(i32, &[u8], bool) -> Result<(Vec<u8>, Vec<u8>), i32>,
{
    let read = &mut *memory.read;
    let user_path = match get_sysarg_path(regs, read, reg) {
        Ok(path) => path,
        Err(status) => {
            return UnlinkedPath {
                status,
                ..UnlinkedPath::default()
            };
        }
    };

    // Bind mounts are rare, unlinks are not: look for a binding to the file
    // only once the guest made one. The bindings of the command line are
    // left out until then.
    if !keep.keep || !keep.bind_mount_emulated || user_path.is_empty() {
        let status = translate_path2_fn(regs, memory, dir_fd, &user_path, reg);
        let _ = status;
        return UnlinkedPath {
            status,
            ..UnlinkedPath::default()
        };
    }

    let (host_path, guest_path) = match translate_path_guest(dir_fd, &user_path, false) {
        Ok(paths) => paths,
        Err(status) => {
            return UnlinkedPath {
                status,
                host_path: Vec::new(),
                guest_path: Vec::new(),
            };
        }
    };

    match set_sysarg_path(regs, &mut memory.alloc, &mut memory.write, &host_path, reg) {
        Ok(_) => UnlinkedPath {
            status: 0,
            host_path,
            guest_path,
        },
        Err(status) => UnlinkedPath {
            status,
            host_path: Vec::new(),
            guest_path: Vec::new(),
        },
    }
}

/// `force_fork_sysexit()`, `keep_pushed_args()` and `request_sysexit()` of
/// `syscall/enter.c`: force PRoot to intercept the exit stage of the syscall
/// the tracee is entering (see [`SyscallHost::set_sysexit_pending`] and
/// [`SyscallHost::set_restart_how`]).
///
/// - `force_fork_sysexit`: for fork(2)-like syscalls.
/// - `keep_pushed_args`: the arguments now point below the stack pointer;
///   on the seccomp PTRACE_CONT fast path the stack pointer is given back
///   before the syscall runs, so a signal handler interrupting a blocking
///   syscall could overwrite them, and the syscall would be restarted with
///   garbage arguments. The exit stage keeps it lowered until the syscall is
///   over.
/// - `request_sysexit`: the syscall is filtered without FILTER_SYSEXIT
///   because its exit stage only has work for some arguments.
pub fn request_sysexit(tracee: &mut dyn TraceeState) {
    tracee.set_sysexit_pending(true);
    tracee.set_restart_how(PTRACE_SYSCALL);
}

/// `is_voided_syscall()`: whether the syscall number `version` holds is the
/// avoider, ie. whether PRoot replaced the syscall the tracee asked for with
/// a no-op in order to answer it itself.
pub fn is_voided_syscall<R: SyscallRegs>(
    regs: &R,
    original: bool,
    avoider: i64,
    is_32on64_mode: bool,
) -> bool {
    let mut avoider = avoider as u64;
    if is_32on64_mode {
        avoider &= 0xFFFF_FFFF;
    }
    regs.peek(original, Reg::Num) == avoider && regs.peek(true, Reg::Num) != avoider
}

/// `kernel_cancels_voided_syscall()`: whether the host kernel cancels a
/// syscall PRoot voided instead of letting the avoider it was replaced with
/// run. A tracer that turns a syscall number negative cancels the call: the
/// kernel neither executes it (the result PRoot poked at the enter stage
/// stays untouched) nor, on kernels which evaluate seccomp before the ptrace
/// sysenter stop, reports that stop. ARM's avoider is tuxcall(2), number 222,
/// which is neither negative nor out of range: it really reaches the kernel.
pub fn kernel_cancels_voided_syscall(avoider: i64) -> bool {
    // A 32-bit tracee running on a 64-bit kernel needs no special case: the
    // avoider reaches that kernel truncated to its 32 least significant bits,
    // which are read back as a negative syscall number just the same.
    avoider < 0
}

/// `AF_NETLINK`, as a socket domain.
pub const AF_NETLINK_DOMAIN: u32 = 16;
/// `NETLINK_ROUTE`, the only netlink protocol PRoot emulates.
pub const NETLINK_ROUTE: u32 = 0;
/// `SOCK_DGRAM`.
pub const SOCK_DGRAM: u32 = 2;
/// `SOCK_CLOEXEC`.
pub const SOCK_CLOEXEC: u32 = 0o2000000;
/// `SOCK_NONBLOCK`.
pub const SOCK_NONBLOCK: u32 = 0o4000;
/// `AF_UNIX`, the domain of the socket that substitutes a netlink one.
pub const AF_UNIX_DOMAIN: u32 = 1;

/// The result of [`substitute_netlink_socket`]: the socket the tracee asked
/// for, as the enter stage of socket(2) then makes it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct NetlinkSocketSubstitution {
    /// Whether the socket is the one PRoot substitutes.
    pub substituted: bool,
    /// Whether the socket is a NETLINK_ROUTE one at all (either way, its
    /// descriptor is recorded at the exit stage).
    pub netlink_route: bool,
    /// The type the socket is made with: `*type` of the C.
    pub r#type: u32,
    /// The domain the socket is made with: AF_UNIX instead of AF_NETLINK
    /// when substituted.
    pub domain: u32,
    /// The protocol the socket is made with: 0 instead of NETLINK_ROUTE
    /// when substituted.
    pub protocol: u32,
    /// `tracee->pending_fake_netlink_socket` at the exit stage.
    pub pending_fake: bool,
    /// `tracee->pending_real_netlink_socket` at the exit stage.
    pub pending_real: bool,
}

/// Port of `substitute_netlink_socket()` (`syscall/enter.c`): tell whether
/// the socket(`domain`, `r#type`, `protocol`) the tracee is about to make is
/// a NETLINK_ROUTE socket PRoot has to substitute, then `r#type` is the type
/// of the AF_UNIX socket to make instead. Either way the NETLINK_ROUTE
/// sockets are recorded at the exit stage (see [`record_netlink_socket`]):
/// even a real one needs the ack emulation when the tracee thinks it
/// configures a namespace of its own.
///
/// The C also asks the exit stage for the socket (`sysexit_pending = true`,
/// `restart_how = PTRACE_SYSCALL`): the caller does that when `netlink_route`.
pub fn substitute_netlink_socket(
    domain: u32,
    r#type: u32,
    protocol: u32,
    host_blocks: bool,
) -> NetlinkSocketSubstitution {
    let mut substitution = NetlinkSocketSubstitution {
        substituted: false,
        netlink_route: false,
        r#type,
        domain,
        protocol,
        pending_fake: false,
        pending_real: false,
    };

    if domain != AF_NETLINK_DOMAIN || protocol != NETLINK_ROUTE {
        return substitution;
    }
    substitution.netlink_route = true;

    if !host_blocks {
        substitution.pending_real = true;
        return substitution;
    }

    // A non-blocking socket has to report EAGAIN once the reply is read:
    // event loops count on it, systemd's sd-netlink for one.
    substitution.r#type = SOCK_DGRAM | (r#type & (SOCK_CLOEXEC | SOCK_NONBLOCK));
    substitution.domain = AF_UNIX_DOMAIN;
    substitution.protocol = 0;
    substitution.substituted = true;
    substitution.pending_fake = true;
    substitution
}

/// What [`record_netlink_socket`] asks the caller to do: record the
/// descriptor of the socket that was made, if any.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct NetlinkSocketRecord {
    /// The descriptor to record, `None` when the socket failed.
    pub fd: Option<i32>,
    /// Whether PRoot substitutes the socket (`fake` of
    /// `add_netlink_socket()`).
    pub fake: bool,
    /// Whether the descriptor couldn't be tracked: the C warns
    /// "can't track netlink socket %d".
    pub untracked: bool,
}

/// Port of `record_netlink_socket()` (`syscall/enter.c`): the exit stage of
/// the socket(2) that returned `result`, see [`substitute_netlink_socket`].
/// `add` records the descriptor and answers whether it was tracked (the C's
/// `add_netlink_socket()`).
pub fn record_netlink_socket(
    pending_fake: bool,
    pending_real: bool,
    result: i32,
    add: impl FnOnce(i32, bool) -> bool,
) -> Option<NetlinkSocketRecord> {
    if !pending_fake && !pending_real {
        return None;
    }

    let mut record = NetlinkSocketRecord {
        fd: None,
        fake: pending_fake,
        untracked: false,
    };
    if result >= 0 {
        record.fd = Some(result);
        if !add(result, pending_fake) {
            record.untracked = true;
        }
    }
    Some(record)
}

/// Port of `translate_syscall()`: translate the syscall the tracee stopped in, at
/// its enter or exit stage.
pub fn translate_syscall<R, H>(regs: &mut R, tracee: &mut dyn TraceeState, host: &mut H)
where
    R: SyscallRegs,
    H: SyscallHost,
{
    let is_enter_stage = tracee.is_enter_stage();

    // The C asserts that the tracee runs a program.
    if !tracee.has_exe() {
        return;
    }

    if host.fetch_regs_if_needed().is_err() {
        return;
    }

    let mut suppressed_syscall_status = 0;

    if is_enter_stage {
        // Never restore original register values at the end of this stage.
        tracee.set_restore_original_regs(false);
        tracee.set_voided_syscall_cancelled(false);

        host.print_current_regs(3, "sysenter start");

        // Translate the syscall only if it was actually requested by the
        // tracee, it is not a syscall chained by PRoot.
        let status = if !chain_is_allocated(host.chain(host.pid())) {
            regs.save_current(true);
            let pid = host.pid();
            let status = host.translate_syscall_enter(pid, tracee, regs);
            regs.save_current(false);
            status
        } else {
            if host.chain(host.pid()).sysnum_workaround_state
                != SysnumWorkaroundState::ProcessReplacedCall
            {
                let _ = host.notify_extensions(
                    host.pid(),
                    ExtensionEvent::SyscallChainedEnter,
                    tracee,
                    regs,
                );
            }
            tracee.set_restart_how(PTRACE_SYSCALL);
            0
        };

        // Remember the tracee status for the "exit" stage and avoid the
        // actual syscall if an error was reported by the translation or an
        // extension.
        if status < 0 {
            regs.set_sysnum(PR_VOID);
            regs.poke(Reg::Result, status as i64 as u64);
            tracee.set_status(status);
            // ARM EABI: the error is restored at the exit stage, so make
            // sure that stage is reached (syscall.c).
            #[cfg(target_arch = "arm")]
            tracee.set_restart_how(PTRACE_SYSCALL);
        } else {
            tracee.set_status(1);

            // PRoot answers some syscalls itself: their number was replaced
            // with the avoider and their result poked just now, at the enter
            // stage. Whenever that avoider syscall reaches the host kernel,
            // the kernel is free to overwrite the result register -- with
            // -ENOSYS when it doesn't implement the number, or with the
            // syscall's own first argument when an outer seccomp policy traps
            // it, since SECCOMP_RET_TRAP rolls the registers back to their
            // pre-syscall values (Android sandboxes do exactly that to the
            // in-range number ARM uses as the avoider). Only
            // translate_syscall_exit() puts the faked result back, so make
            // sure the exit stage is reached; syscalls whose seccomp filter
            // entry already asks for it just keep what they had. An avoider
            // the kernel cancels needs none of this, and asking for a stop the
            // kernel doesn't report there would desynchronize the event loop.
            let avoider = SYSCALL_AVOIDER;
            if is_voided_syscall(regs, false, avoider, regs.is_32on64_mode())
                && !host.kernel_cancels_voided_syscall()
            {
                tracee.set_sysexit_pending(true);
                tracee.set_restart_how(PTRACE_SYSCALL);
            }
        }

        // Restore tracee's stack pointer now if it won't hit the sysexit
        // stage (i.e. when seccomp is enabled and there's nothing else to
        // do).
        if tracee.restart_how() == PTRACE_CONT {
            suppressed_syscall_status = tracee.status();
            tracee.set_status(0);
            let stack_pointer = regs.peek(true, Reg::StackPointer);
            regs.poke(Reg::StackPointer, stack_pointer);
        }
    } else {
        // By default, restore original register values at the end of this
        // stage.
        tracee.set_restore_original_regs(true);

        host.print_current_regs(5, "sysexit start");

        // Translate the syscall only if it was actually requested by the
        // tracee, it is not a syscall chained by PRoot.
        let chain = host.chain(host.pid());
        if !chain_is_allocated(chain)
            || chain.sysnum_workaround_state == SysnumWorkaroundState::ProcessReplacedCall
        {
            chain.sysnum_workaround_state = SysnumWorkaroundState::Inactive;
            let pid = host.pid();
            host.translate_syscall_exit(pid, tracee, regs);
        } else if host.chain(host.pid()).sysnum_workaround_state
            == SysnumWorkaroundState::ProcessFaultyCall
        {
            host.chain(host.pid()).sysnum_workaround_state =
                SysnumWorkaroundState::ProcessReplacedCall;
        } else {
            let _ = host.notify_extensions(
                host.pid(),
                ExtensionEvent::SyscallChainedExit,
                tracee,
                regs,
            );
        }

        // Reset the tracee's status.
        tracee.set_status(0);

        // Insert the next chained syscall, if any.
        if chain_is_allocated(host.chain(host.pid())) {
            host.chain_next_syscall(host.pid(), tracee, regs);
        }
    }

    let override_sysnum = is_enter_stage && !chain_is_allocated(host.chain(host.pid()));
    sync_restore_flags(regs, tracee);
    let mut push_regs_status = host_push_specific(regs, host, override_sysnum);

    // Whether the syscall number PRoot chose is the one the tracee is really
    // going to enter the kernel with.
    let sysnum_pushed = override_sysnum && push_regs_status.is_ok();

    // Handle inability to change syscall number.
    if push_regs_status.is_err() && override_sysnum {
        let orig_sysnum = regs.peek(true, Reg::Num);
        let current_sysnum = regs.peek(false, Reg::Num);
        host.print_current_regs(4, "pre_push");
        if orig_sysnum != current_sysnum {
            // Restart current syscall as chained.
            if current_sysnum != SYSCALL_AVOIDER as u64 {
                let _ = host.restart_current_syscall_as_chained(host.pid(), tracee, regs);
            } else if suppressed_syscall_status != 0 {
                // If we've decided to fail this syscall by setting it to
                // no-op and continuing, but turns out that we can't just make
                // syscall nop, restore tracee->status and intercept syscall
                // exit.
                tracee.set_status(suppressed_syscall_status);
                tracee.set_restart_how(PTRACE_SYSCALL);
            }

            // Set syscall arguments to make it fail: for most syscalls all
            // args are set to -1, hoping there is among them an invalid
            // request/address/fd/value that will make the syscall fail.
            for reg in [
                Reg::Arg1,
                Reg::Arg2,
                Reg::Arg3,
                Reg::Arg4,
                Reg::Arg5,
                Reg::Arg6,
            ] {
                regs.poke(reg, u64::MAX);
            }

            // For brk() the first argument is zeroed: it is used to query
            // the value without changing it.
            if regs.original_sysnum() == PR_BRK {
                regs.poke(Reg::Arg1, 0);
            }

            // Push regs again without changing syscall.
            sync_restore_flags(regs, tracee);
            push_regs_status = host_push_specific(regs, host, false);
            if push_regs_status.is_err() {
                // The C warns: "can't set tracee registers in workaround".
            }
        }
    }

    if is_enter_stage {
        // Tell the event loop that the host kernel is about to drop this
        // syscall on the floor, hence that it reports no sysenter stop for
        // it. The avoider must have made it to the tracee for that: when the
        // syscall number can't be changed, the fallback above lets the
        // original syscall run with invalid arguments instead.
        let cancelled = sysnum_pushed
            && host.kernel_cancels_voided_syscall()
            && is_voided_syscall(regs, false, SYSCALL_AVOIDER, regs.is_32on64_mode());
        tracee.set_voided_syscall_cancelled(cancelled);

        host.print_current_regs(5, "sysenter end");
    } else {
        host.print_current_regs(4, "sysexit end");
    }
}

/// Give the register cache the restore flags of the tracee state, which
/// `push_specific()` reads (the C reads them from the same tracee).
fn sync_restore_flags(regs: &mut dyn SyscallRegs, tracee: &mut dyn TraceeState) {
    regs.set_restore_flags(
        tracee.restore_original_regs(),
        tracee.restore_original_regs_after_seccomp_event(),
    );
}

/// `tracee->chain.syscalls != NULL`: the C tests the list's allocation, not
/// whether it still holds syscalls. An emptied list is finalized at the next
/// exit stop, which applies the forced result and frees it.
fn chain_is_allocated(chain: &Chain) -> bool {
    chain.syscalls.is_some()
}

/// `push_specific_regs(regs, tracee, override_sysnum)`: pushes the registers,
/// with the syscall number PRoot chose when `override_sysnum`.
fn host_push_specific<R: SyscallRegs, H: SyscallHost>(
    regs: &mut R,
    _host: &mut H,
    override_sysnum: bool,
) -> Result<(), i32> {
    regs.push_specific(override_sysnum)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct FakeRegs {
        current: std::collections::BTreeMap<u8, u64>,
        original: std::collections::BTreeMap<u8, u64>,
        pushed: Vec<bool>,
        push_fails: bool,
        restore_flags: (bool, bool),
    }

    impl FakeRegs {
        fn set(&mut self, reg: Reg, value: u64) {
            self.current.insert(reg as u8, value);
        }
        fn original_of(&self, reg: Reg) -> u64 {
            *self.original.get(&(reg as u8)).unwrap_or(&0)
        }
    }

    impl SyscallRegs for FakeRegs {
        fn current_sysnum(&self) -> i32 {
            // The CURRENT SYSARG_NUM, as set_sysnum writes it.
            *self.current.get(&(Reg::Num as u8)).unwrap_or(&0) as i64 as i32
        }
        fn peek(&self, original: bool, reg: Reg) -> u64 {
            if original {
                self.original_of(reg)
            } else {
                *self.current.get(&(reg as u8)).unwrap_or(&0)
            }
        }
        fn poke(&mut self, reg: Reg, value: u64) {
            self.current.insert(reg as u8, value);
        }
        fn peek_modified(&self, reg: Reg) -> u64 {
            *self.current.get(&(reg as u8)).unwrap_or(&0)
        }
        fn save_current(&mut self, original: bool) {
            if original {
                self.original = self.current.clone();
            }
        }
        fn mark_changed(&mut self) {
            // The fake has no push flag: nothing to mark.
        }
        fn set_sysnum(&mut self, sysnum: i32) {
            self.current.insert(Reg::Num as u8, sysnum as i64 as u64);
        }
        fn original_sysnum(&self) -> i32 {
            self.original_of(Reg::Num) as i64 as i32
        }
        fn push_specific(&mut self, override_sysnum: bool) -> Result<(), i32> {
            self.pushed.push(override_sysnum);
            if self.push_fails {
                return Err(-1);
            }
            Ok(())
        }
        fn set_restore_flags(&mut self, original: bool, after_seccomp: bool) {
            self.restore_flags = (original, after_seccomp);
        }
        fn is_32on64_mode(&self) -> bool {
            // The fake has no register bank: the native ABI.
            false
        }
        fn abi(&self) -> abi_rs::Abi {
            abi_rs::Abi::Default
        }
        fn update_is_aarch32(&mut self) {}
    }

    #[derive(Default)]
    struct FakeTracee {
        has_exe: bool,
        enter: bool,
        restart_how: i32,
        status: i32,
        sysexit_pending: bool,
        restore_original_regs: bool,
        voided_cancelled: bool,
    }

    impl TraceeState for FakeTracee {
        fn has_exe(&self) -> bool {
            self.has_exe
        }
        fn is_enter_stage(&self) -> bool {
            self.enter
        }
        fn restart_how(&self) -> i32 {
            self.restart_how
        }
        fn set_restart_how(&mut self, how: i32) {
            self.restart_how = how;
        }
        fn status(&self) -> i32 {
            self.status
        }
        fn set_status(&mut self, status: i32) {
            self.status = status;
        }
        fn set_sysexit_pending(&mut self, pending: bool) {
            self.sysexit_pending = pending;
        }
        fn set_restore_original_regs(&mut self, restore: bool) {
            self.restore_original_regs = restore;
        }
        fn set_restore_original_regs_after_seccomp_event(&mut self, _restore: bool) {}
        fn restore_sysarg1_after_sigsys(&self) -> bool {
            false
        }
        fn set_restore_sysarg1_after_sigsys(&mut self, _restore: bool) {}
        fn restore_original_regs(&self) -> bool {
            self.restore_original_regs
        }
        fn restore_original_regs_after_seccomp_event(&self) -> bool {
            false
        }
        fn set_voided_syscall_cancelled(&mut self, cancelled: bool) {
            self.voided_cancelled = cancelled;
        }
    }

    #[derive(Default)]
    struct FakeHost {
        pid: i32,
        chain: Chain,
        events: Vec<ExtensionEvent>,
        enter_status: i32,
        prints: Vec<(i32, String)>,
        exited: bool,
    }

    impl SyscallHost for FakeHost {
        fn pid(&self) -> i32 {
            self.pid
        }
        fn fetch_regs_if_needed(&mut self) -> Result<(), i32> {
            Ok(())
        }
        fn chain(&mut self, _pid: i32) -> &mut Chain {
            &mut self.chain
        }
        fn notify_extensions(
            &mut self,
            _pid: i32,
            event: ExtensionEvent,
            _tracee: &mut dyn TraceeState,
            _regs: &mut dyn SyscallRegs,
        ) -> i32 {
            self.events.push(event);
            0
        }
        fn translate_syscall_enter(
            &mut self,
            _pid: i32,
            _tracee: &mut dyn TraceeState,
            _regs: &mut dyn SyscallRegs,
        ) -> i32 {
            self.enter_status
        }
        fn translate_syscall_exit(
            &mut self,
            _pid: i32,
            _tracee: &mut dyn TraceeState,
            _regs: &mut dyn SyscallRegs,
        ) {
            self.exited = true;
        }
        fn chain_next_syscall(
            &mut self,
            _pid: i32,
            _tracee: &mut dyn TraceeState,
            _regs: &mut dyn SyscallRegs,
        ) {
        }
        fn restart_current_syscall_as_chained(
            &mut self,
            _pid: i32,
            _tracee: &mut dyn TraceeState,
            _regs: &mut dyn SyscallRegs,
        ) -> i32 {
            0
        }
        fn print_current_regs(&mut self, level: i32, message: &str) {
            self.prints.push((level, message.to_string()));
        }
        fn kernel_cancels_voided_syscall(&self) -> bool {
            kernel_cancels_voided_syscall(SYSCALL_AVOIDER)
        }
    }

    #[test]
    fn a_netlink_route_socket_is_substituted_when_the_host_blocks_it() {
        // Another domain or protocol is left to the kernel.
        let other = substitute_netlink_socket(1, SOCK_DGRAM, 0, true);
        assert_eq!(
            other,
            NetlinkSocketSubstitution {
                substituted: false,
                netlink_route: false,
                r#type: SOCK_DGRAM,
                domain: 1,
                protocol: 0,
                pending_fake: false,
                pending_real: false,
            }
        );
        let other = substitute_netlink_socket(AF_NETLINK_DOMAIN, SOCK_DGRAM, 9, true);
        assert!(!other.netlink_route);

        // A NETLINK_ROUTE socket the host accepts is made for real, but
        // recorded: the ack emulation needs it.
        let real = substitute_netlink_socket(AF_NETLINK_DOMAIN, SOCK_DGRAM, NETLINK_ROUTE, false);
        assert!(real.netlink_route);
        assert!(!real.substituted);
        assert!(real.pending_real);
        assert_eq!(
            (real.domain, real.r#type, real.protocol),
            (AF_NETLINK_DOMAIN, SOCK_DGRAM, NETLINK_ROUTE)
        );

        // A blocked one is made AF_UNIX/SOCK_DGRAM, keeping the flags.
        let fake = substitute_netlink_socket(
            AF_NETLINK_DOMAIN,
            SOCK_DGRAM | SOCK_CLOEXEC | SOCK_NONBLOCK,
            NETLINK_ROUTE,
            true,
        );
        assert!(fake.substituted);
        assert!(fake.pending_fake);
        assert!(!fake.pending_real);
        assert_eq!(fake.domain, AF_UNIX_DOMAIN);
        assert_eq!(fake.protocol, 0);
        assert_eq!(fake.r#type, SOCK_DGRAM | SOCK_CLOEXEC | SOCK_NONBLOCK);
    }

    #[test]
    fn only_a_netlink_route_socket_is_recorded() {
        // Nothing was substituted: nothing to record.
        assert_eq!(record_netlink_socket(false, false, 3, |_, _| true), None);

        // A socket that failed is not recorded either.
        let record = record_netlink_socket(true, false, -1, |_, _| panic!("nothing to add"));
        assert_eq!(
            record,
            Some(NetlinkSocketRecord {
                fd: None,
                fake: true,
                untracked: false
            })
        );

        // A made one is added, with whether PRoot substitutes it.
        let record = record_netlink_socket(false, true, 7, |fd, fake| {
            assert_eq!((fd, fake), (7, false));
            true
        });
        assert_eq!(
            record,
            Some(NetlinkSocketRecord {
                fd: Some(7),
                fake: false,
                untracked: false
            })
        );

        // A descriptor the table doesn't take is reported untracked.
        let record = record_netlink_socket(true, false, 8, |_, _| false);
        assert!(record.unwrap().untracked);
    }

    #[test]
    fn the_voided_syscall_is_recognised() {
        let mut regs = FakeRegs::default();
        // ORIGINAL holds the syscall the tracee asked for, 5...
        regs.set(Reg::Num, 5);
        regs.save_current(true);
        // ... and PRoot replaced it with the avoider in CURRENT.
        regs.set(Reg::Num, (-1i64) as u64);
        assert!(is_voided_syscall(&regs, false, -1, false));
        // With the avoider in ORIGINAL too, PRoot voided nothing.
        regs.original.insert(Reg::Num as u8, (-1i64) as u64);
        assert!(!is_voided_syscall(&regs, false, -1, false));
    }

    #[test]
    fn a_negative_avoider_is_cancelled() {
        assert!(kernel_cancels_voided_syscall(-1));
        assert!(!kernel_cancels_voided_syscall(222));
    }

    #[test]
    fn a_failed_enter_is_voided() {
        let mut regs = FakeRegs::default();
        regs.set(Reg::Num, 5);
        let mut tracee = FakeTracee {
            has_exe: true,
            enter: true,
            ..FakeTracee::default()
        };
        let mut host = FakeHost {
            enter_status: -2,
            ..FakeHost::default()
        };
        translate_syscall(&mut regs, &mut tracee, &mut host);
        // PR_void replaced the number and the result holds the error.
        assert_eq!(regs.peek(false, Reg::Num), (-1i64) as u64);
        assert_eq!(regs.peek(false, Reg::Result), (-2i64) as u64);
        // The exit stage reads the status saved for it: the C resets
        // tracee->status to 0 at the exit stage, so only the bypassed
        // syscall keeps it, and push_specific_regs() succeeds here.
        assert!(regs.pushed.contains(&true));
    }

    #[test]
    fn the_exit_stage_is_translated() {
        let mut regs = FakeRegs::default();
        let mut tracee = FakeTracee {
            has_exe: true,
            enter: false,
            ..FakeTracee::default()
        };
        let mut host = FakeHost::default();
        translate_syscall(&mut regs, &mut tracee, &mut host);
        assert!(host.exited);
        assert!(tracee.restore_original_regs);
        assert_eq!(tracee.status, 0);
        assert_eq!(host.prints.last().unwrap().1, "sysexit end");
    }

    #[test]
    fn a_sysexit_is_requested() {
        let mut tracee = FakeTracee::default();
        request_sysexit(&mut tracee);
        assert!(tracee.sysexit_pending);
        assert_eq!(tracee.restart_how, PTRACE_SYSCALL);
    }

    #[test]
    fn the_restart_requests_are_the_kernel_ones() {
        // A wrong value here restarted the tracee with another ptrace
        // request (1 is PEEKTEXT) and the tracee stayed stopped forever.
        assert_eq!(PTRACE_SYSCALL, 24);
        assert_eq!(PTRACE_CONT, 7);
    }

    #[test]
    fn a_path_argument_is_translated_in_place() {
        let mut regs = FakeRegs::default();
        regs.set(Reg::Arg1, 0x1000);
        let mut read =
            |_address: u64, _size: usize| -> Result<Vec<u8>, i32> { Ok(b"/guest/a\0".to_vec()) };
        let mut alloc = |size: usize| {
            assert_eq!(size, b"/host/a\0".len());
            0x2000
        };
        let written = std::cell::RefCell::new(Vec::new());
        let mut write = |address: u64, data: &[u8]| {
            assert_eq!(address, 0x2000);
            written.borrow_mut().extend_from_slice(data);
            Ok(())
        };
        let status = {
            let mut memory = SysargMemory {
                read: &mut read,
                alloc: &mut alloc,
                write: &mut write,
            };
            translate_sysarg(
                &mut regs,
                &mut memory,
                Reg::Arg1,
                Reg::Arg1,
                false,
                |dir_fd, path, deref_final| {
                    assert_eq!(dir_fd, -100);
                    assert_eq!(path, b"/guest/a");
                    assert!(deref_final);
                    Ok(b"/host/a".to_vec())
                },
            )
        };
        assert_eq!(status, 0);
        assert_eq!(*written.borrow(), b"/host/a\0".to_vec());
        assert_eq!(regs.peek(false, Reg::Arg1), 0x2000);

        // A symlink target is not dereferenced.
        let mut regs = FakeRegs::default();
        regs.set(Reg::Arg2, 0x1000);
        let mut read =
            |_address: u64, _size: usize| -> Result<Vec<u8>, i32> { Ok(b"/guest/b\0".to_vec()) };
        let mut alloc = |_size: usize| 0x2000;
        let mut write = |_address: u64, _data: &[u8]| Ok(());
        let mut memory = SysargMemory {
            read: &mut read,
            alloc: &mut alloc,
            write: &mut write,
        };
        assert_eq!(
            translate_sysarg(
                &mut regs,
                &mut memory,
                Reg::Arg2,
                Reg::Arg2,
                true,
                |_, _, deref_final| {
                    assert!(!deref_final);
                    Ok(b"/host/b".to_vec())
                },
            ),
            0
        );

        // A translation error is the C's.
        let mut regs = FakeRegs::default();
        regs.set(Reg::Arg1, 0x1000);
        let mut read =
            |_address: u64, _size: usize| -> Result<Vec<u8>, i32> { Ok(b"/guest/c\0".to_vec()) };
        let mut alloc = |_size: usize| panic!("nothing is written");
        let mut write = |_address: u64, _data: &[u8]| panic!("nothing is written");
        let mut memory = SysargMemory {
            read: &mut read,
            alloc: &mut alloc,
            write: &mut write,
        };
        assert_eq!(
            translate_sysarg(
                &mut regs,
                &mut memory,
                Reg::Arg1,
                Reg::Arg1,
                false,
                |_, _, _| Err(-2),
            ),
            -2
        );
    }

    #[test]
    fn an_unlinked_path_is_kept_only_for_bind_mounts() {
        let mut regs = FakeRegs::default();
        regs.set(Reg::Arg1, 0x1000);
        let mut read =
            |_address: u64, _size: usize| -> Result<Vec<u8>, i32> { Ok(b"/guest/gone\0".to_vec()) };
        let mut alloc = |_size: usize| 0x2000;
        let mut write = |_address: u64, _data: &[u8]| Ok(());
        let mut memory = SysargMemory {
            read: &mut read,
            alloc: &mut alloc,
            write: &mut write,
        };

        // No bind mount was emulated: the plain translation is enough.
        let mut translated = None;
        let result = translate_unlinked_path(
            &mut regs,
            &mut memory,
            -100,
            Reg::Arg1,
            KeepBoundFile {
                keep: true,
                bind_mount_emulated: false,
            },
            |_regs, _memory, dir_fd, path, _reg| {
                translated = Some((dir_fd, path.to_vec()));
                0
            },
            |_, _, _| panic!("no binding is looked for"),
        );
        assert_eq!(result.status, 0);
        assert_eq!(translated, Some((-100, b"/guest/gone".to_vec())));

        // A bind mount was emulated: the host path is set, and both are
        // reported.
        let mut regs = FakeRegs::default();
        regs.set(Reg::Arg1, 0x1000);
        let mut alloc = |_size: usize| 0x2000;
        let written = std::cell::RefCell::new(Vec::new());
        let mut write = |_address: u64, data: &[u8]| {
            written.borrow_mut().extend_from_slice(data);
            Ok(())
        };
        let result = {
            let mut memory = SysargMemory {
                read: &mut read,
                alloc: &mut alloc,
                write: &mut write,
            };
            translate_unlinked_path(
                &mut regs,
                &mut memory,
                -100,
                Reg::Arg1,
                KeepBoundFile {
                    keep: true,
                    bind_mount_emulated: true,
                },
                |_, _, _, _, _| panic!("the paths are looked for"),
                |dir_fd, path, deref_final| {
                    assert_eq!(dir_fd, -100);
                    assert_eq!(path, b"/guest/gone");
                    assert!(!deref_final);
                    Ok((b"/host/gone".to_vec(), b"/guest/gone".to_vec()))
                },
            )
        };
        assert_eq!(
            result,
            UnlinkedPath {
                status: 0,
                host_path: b"/host/gone".to_vec(),
                guest_path: b"/guest/gone".to_vec()
            }
        );
        assert_eq!(*written.borrow(), b"/host/gone\0".to_vec());

        // An error empties both paths.
        let mut regs = FakeRegs::default();
        regs.set(Reg::Arg1, 0x1000);
        let mut memory = SysargMemory {
            read: &mut read,
            alloc: &mut alloc,
            write: &mut write,
        };
        let result = translate_unlinked_path(
            &mut regs,
            &mut memory,
            -100,
            Reg::Arg1,
            KeepBoundFile {
                keep: true,
                bind_mount_emulated: true,
            },
            |_, _, _, _, _| 0,
            |_, _, _| Err(-5),
        );
        assert_eq!(result.status, -5);
        assert!(result.host_path.is_empty());
        assert!(result.guest_path.is_empty());
    }

    #[test]
    fn the_path_of_a_null_argument_is_empty() {
        let regs = FakeRegs::default();
        let mut memory = |_address: u64, _size: usize| -> Result<Vec<u8>, i32> {
            panic!("no memory is read for a NULL argument")
        };
        assert_eq!(get_sysarg_path(&regs, &mut memory, Reg::Arg1), Ok(vec![]));
    }

    #[test]
    fn a_path_is_read_up_to_its_nul() {
        let mut regs = FakeRegs::default();
        regs.set(Reg::Arg2, 0x1000);
        let mut memory = |address: u64, _size: usize| -> Result<Vec<u8>, i32> {
            assert_eq!(address, 0x1000);
            let mut path = b"/tmp/a".to_vec();
            path.resize(PATH_MAX, 0);
            Ok(path)
        };
        assert_eq!(
            get_sysarg_path(&regs, &mut memory, Reg::Arg2),
            Ok(b"/tmp/a".to_vec())
        );
    }

    #[test]
    fn a_path_without_its_nul_is_too_long() {
        let mut regs = FakeRegs::default();
        regs.set(Reg::Arg1, 0x2000);
        let mut memory = |_address: u64, _size: usize| -> Result<Vec<u8>, i32> {
            // PATH_MAX non-NUL bytes: read_string() fills the buffer.
            Ok(vec![b'a'; PATH_MAX])
        };
        assert_eq!(get_sysarg_path(&regs, &mut memory, Reg::Arg1), Err(-36));
    }
}
