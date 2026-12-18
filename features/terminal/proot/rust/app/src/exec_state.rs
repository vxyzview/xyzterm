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
    /// `tracee->seen_execve`.
    pub seen_execve: bool,
    /// `tracee->execfn_addr`: the argv[0] pointer of the initial stack,
    /// patched into AT_EXECFN (the kernel set it to the loader's path).
    pub execfn_addr: u64,
    /// `tracee->auxv_fd`: the descriptor of /proc/self/auxv, while open.
    pub auxv_fd: Option<i32>,
    /// `tracee->no_new_privs`: the guest asked for it.
    pub no_new_privs: bool,
    /// `tracee->qemu`: the emulator command, from the CLI.
    pub qemu: Option<Vec<String>>,
    /// `tracee->host_ldso_paths`: the LD_LIBRARY_PATH forged for the host
    /// program, as the C string without its NUL (`ldso-rs`'s model).
    pub host_ldso_paths: Option<Vec<u8>>,
    /// `tracee->guest_ldso_paths`: the guest LD_LIBRARY_PATH saved before
    /// the "guest -> host" transition, as the C string without its NUL.
    pub guest_ldso_paths: Option<Vec<u8>>,
    /// `tracee->heap->disabled`.
    pub heap_disabled: bool,
    /// `tracee->opening_with_openat2`: this openat is the one PRoot made of
    /// an openat2, so its descriptor is remembered too.
    pub opening_with_openat2: bool,
}
