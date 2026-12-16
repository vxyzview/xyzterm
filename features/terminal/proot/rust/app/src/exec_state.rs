//! The per-tracee state of execve(2) that outlives one translation: the
//! fields of the C's `Tracee` that `execve/enter.c` and `execve/exit.c`
//! read and write.
//!
//! The runtime keeps one per pid, beside the guest name-space: a fork
//! copies it, and an execve replaces the parts the new program owns.

use execve_enter_rs::EnterLoadInfo;

/// The C `Tracee` fields of the execve path.
#[derive(Clone, Default)]
pub struct ExecState {
    /// `tracee->host_exe`: the host path of the program being executed.
    pub host_exe: Option<Vec<u8>>,
    /// `tracee->new_exe`: the new "/proc/self/exe", a guest path.
    pub new_exe: Option<Vec<u8>>,
    /// `tracee->load_info`: what the loader has to load, between the
    /// enter and the exit of execve(2).
    pub load_info: Option<EnterLoadInfo>,
    /// `tracee->skip_proot_loader`: the loader is not used for this exec.
    pub skip_proot_loader: bool,
    /// `tracee->as_ptracee.ignore_loader_syscalls`.
    pub ignore_loader_syscalls: bool,
    /// `tracee->seen_execve`.
    pub seen_execve: bool,
    /// `tracee->qemu`: the emulator command, from the CLI.
    pub qemu: Option<Vec<String>>,
    /// `tracee->heap->disabled`.
    pub heap_disabled: bool,
}
