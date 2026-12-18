//! The ashmem-memfd extension (--ashmem-memfd) in the Rust runtime: the
//! adapter that lends one syscall stage to its handlers, and the register
//! helpers the C keeps on the whole `Tracee`.
//!
//! The C extension works on `Tracee *` (registers, tracee memory, the chain
//! of chained syscalls); here those are separate borrows of a stage, so
//! [`AshmemStage`] gathers them and writes the chain view back when the
//! handler is done with it.

use ashmem_memfd_rs::{AshmemMemfdState, AshmemTracee, Event};
use chain_rs::Tracee as ChainTracee;
use reg_rs::Arch;
use syscall_rs::{Reg, SyscallRegs, TraceeState};

/// The C's `Tracee` for the ashmem-memfd handlers: one syscall stage.
pub struct AshmemStage<'a> {
    /// The registers (`tracee->_regs`).
    pub regs: &'a mut dyn SyscallRegs,
    /// The tracee fields (`restart_how`, `restore_original_regs*`).
    pub tracee: &'a mut dyn TraceeState,
    /// `tracee->pid`.
    pub pid: i32,
    /// The chain view (`tracee->chain`).
    pub chain: ChainTracee,
}

impl AshmemStage<'_> {
    /// Runs the extension's callback for `event` on one tracee's state,
    /// lending it the stage and its chain view.
    pub fn run(
        regs: &mut dyn SyscallRegs,
        tracee: &mut dyn TraceeState,
        pid: i32,
        chain: &mut chain_rs::Chain,
        state: &mut AshmemMemfdState,
        event: Event,
    ) -> i32 {
        let mut stage = AshmemStage {
            regs,
            tracee,
            pid,
            chain: ChainTracee::new(0),
        };
        stage.chain.chain = std::mem::take(chain);
        // The environment and the probe are read at INITIALIZATION only
        // (Runtime::initialize_extension): these events never look at them.
        let vars = std::collections::BTreeMap::new();
        let mut probe = crate::memfd_probe::MemfdProbe;
        let status = ashmem_memfd_rs::callback(state, &mut stage, event, None, &vars, &mut probe);
        *chain = std::mem::take(&mut stage.chain.chain);
        status
    }
}

/// The register a `SYSARG_*` number names: 0 is the result, 1 to 6 the
/// arguments.
fn sysarg_reg(arg: u32) -> Option<Reg> {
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

impl AshmemTracee for AshmemStage<'_> {
    fn peek_reg(&mut self, arg: u32) -> u64 {
        match sysarg_reg(arg) {
            Some(reg) => self.regs.peek(false, reg),
            None => 0,
        }
    }

    fn poke_reg(&mut self, arg: u32, value: u64) {
        if let Some(reg) = sysarg_reg(arg) {
            self.regs.poke(reg, value);
        }
    }

    fn get_sysnum(&mut self) -> i32 {
        self.regs.current_sysnum()
    }

    fn set_sysnum(&mut self, sysnum: i32) {
        self.regs.set_sysnum(sysnum);
    }

    fn peek_word(&mut self, addr: u64) -> u64 {
        let memory = crate::tracee_mem::LiveMemory::new(self.pid, self.regs.is_32on64_mode());
        mem_rs::peek_word(&memory, addr).unwrap_or(0)
    }

    fn poke_uint32(&mut self, addr: u64, value: u32) {
        let memory = crate::tracee_mem::LiveMemory::new(self.pid, self.regs.is_32on64_mode());
        let _ = mem_rs::write_data(&memory, addr, &value.to_ne_bytes());
    }

    fn set_sysarg_data(&mut self, arg: u32, data: &[u8]) {
        // set_sysarg_data(tracee, data, size, arg): write the buffer on the
        // tracee's stack and point the argument at it.
        let address = crate::tracee_mem::alloc_on_stack(
            self.regs,
            self.tracee,
            crate::runtime::HOST_ARCH,
            data.len(),
        );
        if address == 0 {
            return;
        }
        let memory = crate::tracee_mem::LiveMemory::new(self.pid, self.regs.is_32on64_mode());
        if mem_rs::write_data(&memory, address, data).is_ok()
            && let Some(reg) = sysarg_reg(arg)
        {
            self.regs.poke(reg, address);
        }
    }

    fn readlink_proc_pid_fd(&mut self, fd: i32) -> Result<Vec<u8>, i32> {
        use std::os::unix::ffi::OsStrExt;
        std::fs::read_link(format!("/proc/{}/fd/{fd}", self.pid))
            .map(|path| path.as_os_str().as_bytes().to_vec())
            .map_err(|error| -error.raw_os_error().unwrap_or(1))
    }

    fn restart_with_syscall(&mut self) {
        self.tracee.set_restart_how(libc::PTRACE_SYSCALL as i32);
    }

    fn restart_syscall_after_seccomp(&mut self) {
        restart_syscall_after_seccomp(self.regs, self.tracee);
    }

    fn chain_state(&mut self) -> &mut ChainTracee {
        &mut self.chain
    }
}

/// `restart_syscall_after_seccomp(tracee)` (`tracee/seccomp.c`): the syscall
/// that raised SIGSYS is restarted from its original trap instruction, with
/// the registers pushed so the kernel runs it again.
pub(crate) fn restart_syscall_after_seccomp(
    regs: &mut dyn SyscallRegs,
    tracee: &mut dyn TraceeState,
) {
    tracee.set_restart_how(libc::PTRACE_SYSCALL as i32);
    // Move the instruction pointer back to the original trap. The bank knows
    // the Thumb bit (a 2-byte trap), so prefer it over the arch default.
    let systrap_size = regs
        .systrap_size()
        .unwrap_or(match crate::runtime::HOST_ARCH {
            Arch::Arm64 => reg_rs::SYSTRAP_SIZE_ARM64,
            _ => reg_rs::SYSTRAP_SIZE_X86_64,
        });
    let instr_pointer = regs.peek(false, Reg::InstructionPointer);
    regs.poke(Reg::InstructionPointer, instr_pointer - systrap_size);
    // X86 usually selects the syscall from orig_rax outside the syscall
    // handler, so copy it back to rax.
    if cfg!(target_arch = "x86_64") {
        let original = regs.peek(true, Reg::Num);
        regs.poke(Reg::Num, original);
    }
    tracee.set_restore_original_regs_after_seccomp_event(true);
    let original = tracee.restore_original_regs();
    regs.set_restore_flags(original, true);
    let _ = regs.push_specific(false);
}
