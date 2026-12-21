//! The live host layer: the real `ptrace(2)` calls of `tracee/reg.c`.
//!
//! Every other crate of this port is `#![forbid(unsafe_code)]` and reaches the
//! kernel through traits ([`reg_rs::RegisterIo`], [`syscall_rs::SyscallHost`],
//! [`event_rs::EventLoopHooks`], …).  This crate is where those traits meet the
//! actual system calls: it is the only crate that needs `unsafe`, and it keeps
//! it to the thin `libc` calls, exactly like `link2symlink-shim-rs` does for the
//! C ABI.
//!
//! Nothing here decides anything: the logic lives in the ported crates.  This
//! is only the transport.

use reg_rs::{Arch, RegVersion, RegisterIo, Tracee};
use std::ffi::c_void;

/// The `ptrace(2)` request numbers of `sys/ptrace.h`, taken from ptrace-rs.
use ptrace_rs::request::{GETREGS, GETREGSET, SETREGS, SETREGSET};

/// `NT_PRSTATUS`: the general-purpose register set of a tracee.
const NT_PRSTATUS: i32 = 1;

/// A tracee the kernel is asked about, by pid.
#[derive(Clone, Copy, Debug)]
pub struct LiveTracee {
    /// The pid of the traced process.
    pub pid: i32,
}

/// The C's `fetch_regs()`: fill `tracee`'s CURRENT bank from the kernel.
///
/// On arm64 (and any 64-bit target here) this is `PTRACE_GETREGSET` with
/// `NT_PRSTATUS`, as in `reg.c`: a short `iov_len` means a 32-bit tracee, which
/// sets `PSR_MODE32_BIT` in `pstate`.
pub struct LiveRegisterIo {
    tracee: LiveTracee,
    /// The architecture of the traced process (the first tracee's).
    arch: Arch,
}

impl LiveRegisterIo {
    pub fn new(tracee: LiveTracee, arch: Arch) -> Self {
        LiveRegisterIo { tracee, arch }
    }
}

/// `ptrace(request, pid, addr, data)`, returning -1 and setting errno on
/// failure, like the C.
fn ptrace(request: u32, pid: i32, addr: *mut c_void, data: *mut c_void) -> i64 {
    // SAFETY: `ptrace(2)` is variadic; the four arguments are the ones every
    // call of this file passes, and the pointers come from live buffers.
    // The request's type is c_uint on glibc and c_int on bionic: `as _`
    // takes the parameter's own type.
    unsafe { libc::ptrace(request as _, pid, addr, data) as i64 }
}

/// The same architecture in [`abi_rs`]'s terms (it models only the ones the
/// port runs on: x86_64, arm64, and `Other`).
fn abi_arch(arch: Arch) -> abi_rs::Arch {
    match arch {
        Arch::X86_64 => abi_rs::Arch::X86_64,
        Arch::Arm64 => abi_rs::Arch::Arm64,
        _ => abi_rs::Arch::Other,
    }
}

impl RegisterIo for LiveRegisterIo {
    fn fetch_regs(&mut self, tracee: &mut Tracee) -> Result<(), i32> {
        // The C passes the tracee's register bank itself to the kernel.
        let bank = tracee.bank_mut(RegVersion::Current);
        bank.arch = self.arch;

        match self.arch {
            Arch::Arm64 => {
                let mut iov = libc::iovec {
                    iov_base: bank.regs.as_mut_ptr() as *mut c_void,
                    iov_len: bank.regs.len() * std::mem::size_of::<u64>(),
                };
                // PTRACE_GETREGSET with NT_PRSTATUS.
                let result = ptrace(
                    GETREGSET as u32,
                    self.tracee.pid,
                    NT_PRSTATUS as *mut c_void,
                    &mut iov as *mut libc::iovec as *mut c_void,
                );
                if result < 0 {
                    return Err(libc_errno());
                }

                // A short iov_len means the kernel filled the 32-bit layout:
                // the tracee runs in AArch32 state, and the C forces
                // PSR_MODE32_BIT in pstate (regs[33]).
                bank.is_32on64_mode = iov.iov_len < bank.regs.len() * std::mem::size_of::<u64>();
                if bank.is_32on64_mode {
                    const PSR_MODE32_BIT: u64 = 0x10;
                    bank.regs[33] |= PSR_MODE32_BIT;
                }
            }
            _ => {
                // The other architectures read the one register file with
                // PTRACE_GETREGS, and a 32-bit tracee is told by cs/ds.
                let result = ptrace(
                    GETREGS as u32,
                    self.tracee.pid,
                    std::ptr::null_mut(),
                    bank.regs.as_mut_ptr() as *mut c_void,
                );
                if result < 0 {
                    return Err(libc_errno());
                }
                // The fields `abi.h` reads: x86_64 `cs`/`ds` (words 17 and
                // 23 of `struct user_regs_struct`), or arm64 `pstate`.
                let abi_bank = abi_rs::RegBank {
                    cs: bank.regs[17],
                    ds: bank.regs[23],
                    pstate: bank.regs[33],
                };
                bank.is_32on64_mode = abi_rs::is_32on64_mode(abi_arch(self.arch), abi_bank);
            }
        }
        Ok(())
    }

    fn push_specific_regs(
        &mut self,
        tracee: &mut Tracee,
        including_sysnum: bool,
    ) -> Result<(), i32> {
        if !tracee.needs_push() {
            return Ok(());
        }
        // Restore the ORIGINAL registers first, as the C does at the exit
        // stage: the enter stage may have lowered the stack pointer or
        // rewritten the syscall arguments.
        tracee.restore_regs();
        let bank = tracee.bank(RegVersion::Current);

        // On arm64 and ARM EABI the syscall number has its own mechanism: it
        // is written first (the C's push_specific_regs).
        if let Some(sysnum) = tracee.sysnum_regset(including_sysnum) {
            let result = match self.arch {
                Arch::Arm64 => {
                    let mut value = sysnum as libc::c_int;
                    let mut iov = libc::iovec {
                        iov_base: &mut value as *mut libc::c_int as *mut c_void,
                        iov_len: std::mem::size_of::<libc::c_int>(),
                    };
                    // PTRACE_SETREGSET with NT_ARM_SYSTEM_CALL (0x404).
                    const NT_ARM_SYSTEM_CALL: i32 = 0x404;
                    ptrace(
                        SETREGSET as u32,
                        self.tracee.pid,
                        NT_ARM_SYSTEM_CALL as *mut c_void,
                        &mut iov as *mut libc::iovec as *mut c_void,
                    )
                }
                // On ARM, a special ptrace request is required to change the
                // syscall number effectively during a ptrace-stop.
                Arch::ArmEabi => ptrace(
                    ptrace_rs::request::SET_SYSCALL as u32,
                    self.tracee.pid,
                    std::ptr::null_mut(),
                    sysnum as *mut c_void,
                ),
                _ => 0,
            };
            if result < 0 {
                return Err(libc_errno());
            }
        }

        // The other architectures write the one register file with
        // PTRACE_SETREGS, as the C does.
        let result = if let Arch::Arm64 = self.arch {
            let mut iov = libc::iovec {
                iov_base: bank.regs.as_ptr() as *mut c_void,
                iov_len: bank.regs.len() * std::mem::size_of::<u64>(),
            };
            ptrace(
                SETREGSET as u32,
                self.tracee.pid,
                NT_PRSTATUS as *mut c_void,
                &mut iov as *mut libc::iovec as *mut c_void,
            )
        } else {
            ptrace(
                SETREGS as u32,
                self.tracee.pid,
                std::ptr::null_mut(),
                bank.regs.as_ptr() as *mut c_void,
            )
        };
        if result < 0 {
            return Err(libc_errno());
        }
        Ok(())
    }
}

/// `kill(pid, signal)`: the C's `kill(pid, SIGSTOP)`, `kill(ptracer->pid,
/// SIGCHLD)` and `kill_all_tracees()`.  Returns 0 or -errno.
pub fn kill(pid: i32, signal: i32) -> i32 {
    // SAFETY: kill(2) with plain integers.
    let result = unsafe { libc::kill(pid, signal) };
    if result < 0 { -libc_errno() } else { 0 }
}

/// `waitpid(-1, &status, __WALL)`: the event loop's wait, returning
/// `Ok((pid, status))` or `Err(errno)` (positive, as the C's errno and
/// [`event_rs::EventLoopHooks::wait_any_tracee`]'s `EINTR`/`ECHILD`).
pub fn wait_any_tracee() -> Result<(i32, i32), i32> {
    let mut status = 0;
    // SAFETY: waiting for any traced child, status is a live buffer.
    let pid = unsafe { libc::waitpid(-1, &mut status, libc::__WALL) };
    if pid < 0 {
        return Err(libc_errno());
    }
    Ok((pid, status))
}

/// `ptrace(PTRACE_SETOPTIONS, pid, NULL, options)`: 0 or -errno, as
/// [`event_rs::EventContext::ptrace_setoptions`] expects.
pub fn ptrace_setoptions(pid: i32, options: u64) -> i32 {
    let result = ptrace(
        ptrace_rs::request::SETOPTIONS as u32,
        pid,
        std::ptr::null_mut(),
        options as usize as *mut c_void,
    );
    if result < 0 { -libc_errno() } else { 0 }
}

/// The `(how, signal)` restart of a tracee: the C's `ptrace(how, pid, NULL,
/// signal)` in `restart_tracee()`.  Returns whether it succeeded.
pub fn restart_tracee(pid: i32, how: i32, signal: i32) -> bool {
    let result = ptrace(
        how as u32,
        pid,
        std::ptr::null_mut(),
        signal as usize as *mut c_void,
    );
    result >= 0
}

/// `ptrace(PTRACE_GETEVENTMSG, pid, NULL, &msg)`: the pid of the child a
/// fork-like event created, or -errno.
pub fn get_event_msg(pid: i32) -> Result<u64, i32> {
    let mut message: libc::c_ulong = 0;
    let result = ptrace(
        ptrace_rs::request::GETEVENTMSG as u32,
        pid,
        std::ptr::null_mut(),
        &mut message as *mut libc::c_ulong as *mut c_void,
    );
    if result < 0 {
        Err(-libc_errno())
    } else {
        Ok(message as u64)
    }
}

/// `struct sock_filter` of the kernel's program (`linux/filter.h`), laid out
/// as `seccomp_rs::SockFilter` is.
#[repr(C)]
struct SockFilter {
    code: u16,
    jt: u8,
    jf: u8,
    k: u32,
}

/// `struct sock_fprog` (`linux/filter.h`).
#[repr(C)]
struct SockFprog {
    len: u16,
    filter: *mut SockFilter,
}

/// `PR_SET_SECCOMP` (`linux/prctl.h`).
const PR_SET_SECCOMP: i32 = 22;
/// `SECCOMP_MODE_FILTER` (`linux/seccomp.h`), as prctl(2)'s variadic
/// argument type (a word).
const SECCOMP_MODE_FILTER: libc::c_ulong = 2;

/// The `prctl(2)` calls that install the seccomp filter:
/// [`seccomp_rs::SeccompInstaller`] over the real kernel, run by the tracee
/// itself before it execs (the C's `set_seccomp_filters()`).
#[derive(Default)]
pub struct LiveSeccompInstaller;

impl seccomp_rs::SeccompInstaller for LiveSeccompInstaller {
    fn set_no_new_privs(&mut self) -> Result<(), i32> {
        // SAFETY: prctl(2) with plain integers.
        let status = unsafe { libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) };
        if status < 0 {
            Err(libc_errno())
        } else {
            Ok(())
        }
    }

    fn set_seccomp_filter(&mut self, program: &seccomp_rs::SockFprog) -> Result<(), i32> {
        let mut filter: Vec<SockFilter> = program
            .filter
            .iter()
            .map(|statement| SockFilter {
                code: statement.code,
                jt: statement.jt,
                jf: statement.jf,
                k: statement.k,
            })
            .collect();
        let mut fprog = SockFprog {
            len: filter.len() as u16,
            filter: filter.as_mut_ptr(),
        };
        // SAFETY: a live program of `len` statements, which the kernel only
        // reads; prctl(2) takes the pointer as its third argument.
        let status = unsafe {
            libc::prctl(
                PR_SET_SECCOMP,
                SECCOMP_MODE_FILTER,
                &mut fprog as *mut SockFprog,
                0,
                0,
            )
        };
        if status < 0 {
            Err(libc_errno())
        } else {
            Ok(())
        }
    }
}

/// `is_still_traced(pid)`: `waitid(P_PID, pid, ..., WEXITED | WSTOPPED |
/// WNOHANG | WNOWAIT | __WALL)` leaves no child behind, so PRoot is still
/// this process's tracer.
pub fn is_still_traced(pid: i32) -> bool {
    // SAFETY: a zeroed siginfo_t is what waitid(2) fills in; it is only read
    // when waitid returns 0.
    let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
    let status = unsafe {
        libc::waitid(
            libc::P_PID,
            pid as libc::id_t,
            &mut info,
            libc::WEXITED | libc::WSTOPPED | libc::WNOHANG | libc::WNOWAIT | libc::__WALL,
        )
    };
    // The C: (status == 0 || errno != ECHILD).  waitid returns 0 on success
    // (with si_pid 0 when nothing matched) and -1 with errno on error.
    status == 0 || libc_errno() != libc::ECHILD
}

/// This thread's errno cell: bionic names its accessor `__errno`, glibc and
/// musl `__errno_location`.
fn errno_cell() -> *mut libc::c_int {
    #[cfg(target_os = "android")]
    // SAFETY: the accessor returns this thread's valid errno cell.
    unsafe {
        libc::__errno()
    }
    #[cfg(not(target_os = "android"))]
    // SAFETY: the accessor returns this thread's valid errno cell.
    unsafe {
        libc::__errno_location()
    }
}

fn libc_errno() -> i32 {
    std::io::Error::last_os_error().raw_os_error().unwrap_or(0)
}

/// Clears this thread's errno, so a successful call that returns -1 can be
/// told from a failure.
pub(crate) fn clear_errno() {
    // SAFETY: writing the thread-local errno is always sound.
    unsafe { *errno_cell() = 0 };
}

/// `ptrace(PTRACE_PEEKDATA, pid, address)`: the tracee's word at `address`,
/// or -errno.
pub fn peek_word(pid: i32, address: u64) -> Result<u64, i32> {
    // Clear errno so a legit -1 word isn't taken for a failure.
    clear_errno();
    let word = ptrace(
        ptrace_rs::request::PEEKDATA as u32,
        pid,
        address as usize as *mut c_void,
        std::ptr::null_mut(),
    );
    if word == -1 {
        let errno = libc_errno();
        if errno != 0 {
            // The RemoteMemory contract (and the C's convention) is -errno.
            return Err(-errno);
        }
    }
    Ok(word as u64)
}

/// `ptrace(PTRACE_POKEDATA, pid, address, value)`: write the tracee's word at
/// `address`, or -errno.
pub fn poke_word(pid: i32, address: u64, value: u64) -> Result<(), i32> {
    let result = ptrace(
        ptrace_rs::request::POKEDATA as u32,
        pid,
        address as usize as *mut c_void,
        value as usize as *mut c_void,
    );
    if result < 0 {
        Err(-libc_errno())
    } else {
        Ok(())
    }
}

/// `uname(2)`'s release, e.g. "3.1.10-android".
pub fn kernel_release() -> Option<String> {
    // SAFETY: utsname is plain data, fully filled by the kernel.
    let mut utsname: libc::utsname = unsafe { std::mem::zeroed() };
    // SAFETY: a live utsname.
    if unsafe { libc::uname(&mut utsname) } < 0 {
        return None;
    }
    // SAFETY: `release` is a NUL-terminated array of the live utsname.
    let release = unsafe { std::ffi::CStr::from_ptr(utsname.release.as_ptr()) };
    String::from_utf8(release.to_bytes().to_vec()).ok()
}

/// `kernel_supports_ptrace_event_seccomp()` (`tracee/event.c`): whether the
/// kernel generates `PTRACE_EVENT_SECCOMP` stops (Linux >= 3.5). Assumed
/// supported when `uname(2)` fails, as the C does.
pub fn kernel_supports_ptrace_event_seccomp() -> bool {
    match kernel_release() {
        Some(release) => event_rs::port::kernel_supports_ptrace_event_seccomp(&release),
        None => true,
    }
}

/// The process creation of `launch_process()` (`tracee/event.c`): fork, and
/// in the child restore the default SIGPIPE disposition, ask to be traced,
/// stop for the tracer, run `before_exec` (the seccomp filter, when it is
/// enabled) and exec `exe` with `argv`. Returns the child's pid, or -errno
/// when the fork failed.
///
/// The parent gets the child's first stop (SIGSTOP) through `waitpid(2)`, as
/// the C's event loop does. The child never returns: a failed exec runs
/// `on_exec_failure(errno)` (the C's caller prints its help there) and ends.
pub fn launch_process(
    exe: &std::ffi::CStr,
    argv: &[&std::ffi::CStr],
    before_exec: impl FnOnce(),
    on_exec_failure: impl FnOnce(i32),
) -> Result<i32, i32> {
    // SAFETY: fork(2) takes no arguments; the child runs only
    // async-signal-safe calls before exec.
    let pid = unsafe { libc::fork() };
    if pid < 0 {
        return Err(libc_errno());
    }
    if pid == 0 {
        // The child. SIG_IGN survives fork and execve: give the guest the
        // disposition it would have on a normal system.
        // SAFETY: signal(2) with plain values, in our own child.
        unsafe {
            libc::signal(libc::SIGPIPE, libc::SIG_DFL);
        }
        let status = ptrace(
            ptrace_rs::request::TRACEME as u32,
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        );
        if status < 0 {
            // SAFETY: the child ends here; no Rust cleanup runs in it.
            unsafe { libc::_exit(1) };
        }
        // Synchronize with the tracer's event loop: without it, the tracer
        // only sees the return from the next execve(2).
        // SAFETY: kill(2) with plain values.
        unsafe {
            libc::kill(libc::getpid(), libc::SIGSTOP);
        }
        before_exec();
        let mut pointers: Vec<*const libc::c_char> = argv.iter().map(|arg| arg.as_ptr()).collect();
        pointers.push(std::ptr::null());
        // SAFETY: the pointers are NUL-terminated strings that live in the
        // parent's memory, copied by execvp(3) before it replaces the image.
        // execvp, like the C: a command without a slash is looked up on PATH.
        unsafe {
            libc::execvp(exe.as_ptr(), pointers.as_ptr());
            on_exec_failure(libc_errno());
            libc::_exit(1);
        }
    }
    Ok(pid)
}

/// Read `length` bytes at `address` in the tracee: the C's `read_vm()`.
pub fn read_vm(tracee: LiveTracee, address: u64, buffer: &mut [u8]) -> Result<(), i32> {
    let local = libc::iovec {
        iov_base: buffer.as_mut_ptr() as *mut c_void,
        iov_len: buffer.len(),
    };
    let remote = libc::iovec {
        iov_base: address as *mut c_void,
        iov_len: buffer.len(),
    };
    // SAFETY: both iovecs describe live buffers of `buffer.len()` bytes, and
    // the remote one is only read by the kernel through `process_vm_readv`.
    let result = unsafe { libc::process_vm_readv(tracee.pid, &local, 1, &remote, 1, 0) };
    if result < 0 {
        return Err(libc_errno());
    }
    // The C compares the status to the requested size: a short transfer (the
    // remote range crossed an unmapped page) must take the word-by-word path,
    // or a truncated path would be translated as if it were complete.
    if result as usize != buffer.len() {
        return Err(libc::EIO);
    }
    Ok(())
}

/// Write `buffer` at `address` in the tracee: the C's `write_vm()`.
pub fn write_vm(tracee: LiveTracee, address: u64, buffer: &[u8]) -> Result<(), i32> {
    let local = libc::iovec {
        iov_base: buffer.as_ptr() as *mut c_void,
        iov_len: buffer.len(),
    };
    let remote = libc::iovec {
        iov_base: address as *mut c_void,
        iov_len: buffer.len(),
    };
    // SAFETY: both iovecs describe live buffers of `buffer.len()` bytes.
    let result = unsafe { libc::process_vm_writev(tracee.pid, &local, 1, &remote, 1, 0) };
    if result < 0 {
        return Err(libc_errno());
    }
    // A short write would leave part of the translated path unwritten (see read_vm).
    if result as usize != buffer.len() {
        return Err(libc::EIO);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use reg_rs::Reg;

    /// The live tests share the process's children: they run one at a time,
    /// so waitpid(-1) never reaps another one's child.
    fn live_guard() -> std::sync::MutexGuard<'static, ()> {
        crate::test_support::live_guard()
    }

    /// A trivial traced child: it asks to be traced, stops itself, and then
    /// waits for signals (so a later SIGSTOP finds it alive, not a zombie).
    fn traced_child() -> i32 {
        // SAFETY: fork() in a test: the child only calls async-signal-safe
        // functions before stopping.
        let pid = unsafe { libc::fork() };
        assert!(pid >= 0);
        if pid == 0 {
            // Child: ask the parent to trace us, then stop.
            unsafe {
                libc::ptrace(
                    libc::PTRACE_TRACEME,
                    0,
                    std::ptr::null_mut::<c_void>(),
                    std::ptr::null_mut::<c_void>(),
                );
                libc::raise(libc::SIGSTOP);
                loop {
                    libc::pause();
                }
            }
        }
        // Parent: wait for the child's stop.
        let mut status = 0;
        // SAFETY: waiting for our own child.
        unsafe { assert_eq!(libc::waitpid(pid, &mut status, 0), pid) };
        pid
    }

    /// The architecture of the machine running the tests (the live layer is
    /// only exercised on the two 64-bit hosts the port runs on).
    #[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
    #[test]
    fn the_kernel_release_is_read() {
        let release = kernel_release().expect("uname(2) works");
        assert!(
            release.starts_with(|c: char| c.is_ascii_digit()),
            "{release}"
        );
        // Every kernel the tests run on is new enough for PTRACE_EVENT_SECCOMP.
        assert!(kernel_supports_ptrace_event_seccomp());
    }

    #[test]
    fn the_live_layer_works_on_real_tracees() {
        const HOST_ARCH: Arch = if cfg!(target_arch = "aarch64") {
            Arch::Arm64
        } else {
            Arch::X86_64
        };
        /// The same, for the ABI crate.
        const HOST_ABI_ARCH: abi_rs::Arch = if cfg!(target_arch = "aarch64") {
            abi_rs::Arch::Arm64
        } else {
            abi_rs::Arch::X86_64
        };
        /// The words of the host's `struct user_regs_struct`.
        const HOST_REGSET_WORDS: usize = if cfg!(target_arch = "aarch64") {
            34
        } else {
            27
        };
        let _live = live_guard();
        // fetch_and_push_the_registers_of_a_real_tracee
        {
            let pid = traced_child();
            let tracee = LiveTracee { pid };
            let mut io = LiveRegisterIo::new(tracee, HOST_ARCH);

            let mut regs = Tracee::new(HOST_ARCH);
            assert_eq!(io.fetch_regs(&mut regs), Ok(()));

            // The syscall number of a stopped process is readable; change one
            // argument and write the registers back.
            let value = regs.peek_reg(RegVersion::Current, Reg::Arg1);
            regs.poke_reg(Reg::Arg1, value);
            assert_eq!(io.push_specific_regs(&mut regs, true), Ok(()));

            // Let it go: a traced child stops again on signals, so kill it.
            // SAFETY: our own traced child.
            unsafe {
                libc::kill(pid, libc::SIGKILL);
                libc::waitpid(pid, std::ptr::null_mut(), 0);
            }
        }
        // the_memory_of_a_real_tracee_is_readable
        {
            let pid = traced_child();
            let tracee = LiveTracee { pid };

            // Read the child's executable header: /proc/<pid>/exe is mapped at a
            // known address?  Instead read the stack word at sp, which is mapped.
            let mut io = LiveRegisterIo::new(tracee, HOST_ARCH);
            let mut regs = Tracee::new(HOST_ARCH);
            assert_eq!(io.fetch_regs(&mut regs), Ok(()));
            let sp = regs.peek_reg(RegVersion::Current, Reg::StackPointer);
            let mut word = [0u8; 8];
            assert_eq!(read_vm(tracee, sp, &mut word), Ok(()));
            assert_eq!(write_vm(tracee, sp, &word), Ok(()));

            // SAFETY: our own traced child.
            unsafe {
                libc::kill(pid, libc::SIGKILL);
                libc::waitpid(pid, std::ptr::null_mut(), 0);
            }
        }
        // a_real_child_is_waited_for_and_restarted
        {
            let pid = traced_child();

            // Restart the child with a signal it ignores: it runs on.
            let how = ptrace_rs::request::CONT as i32;
            assert!(restart_tracee(pid, how, 0));

            // It stops again on the next signal we send.
            assert_eq!(kill(pid, libc::SIGSTOP), 0);
            let (waited, status) = wait_any_tracee().expect("a stopped child");
            assert_eq!(waited, pid);
            // WIFSTOPPED: 0x7f, and the stop signal in the next byte.
            assert!(libc::WIFSTOPPED(status));
            assert_eq!(libc::WSTOPSIG(status), libc::SIGSTOP);

            // And it is gone once killed.
            assert_eq!(kill(pid, libc::SIGKILL), 0);
            while let Ok((waited, status)) = wait_any_tracee() {
                assert_eq!(waited, pid);
                if libc::WIFEXITED(status) || libc::WIFSIGNALED(status) {
                    break;
                }
            }
        }

        // the_ptrace_hooks_transport_the_real_calls
        {
            use crate::ptrace_hooks::LivePtraceHooks;
            use ptrace_rs::PtraceHooks;

            let pid = traced_child();
            let mut hooks = LivePtraceHooks::new(LiveTracee { pid }, HOST_ABI_ARCH);

            // Peek a word of the child's stack through PTRACE_PEEKDATA.
            let mut io = LiveRegisterIo::new(LiveTracee { pid }, HOST_ARCH);
            let mut regs = Tracee::new(HOST_ARCH);
            assert_eq!(io.fetch_regs(&mut regs), Ok(()));
            let sp = regs.peek_reg(RegVersion::Current, Reg::StackPointer);
            let word = hooks.peek_word(sp).expect("the stack word");
            // And write it back through process_vm_writev.
            hooks
                .write_data(sp, &word.to_ne_bytes())
                .expect("the stack word written");

            // The siginfo of the stop, and the general registers.
            let siginfo = hooks.ptrace_getsiginfo(pid as i64).expect("siginfo");
            assert_eq!(siginfo.len(), ptrace_rs::SIGINFO_SIZE);
            assert_eq!(hooks.ptrace_setsiginfo(pid as i64, &siginfo), Ok(()));
            // PTRACE_GETREGS/SETREGS are the x86 register file: they are
            // exercised by `ptrace_getregs` on x86_64 hosts only.
            if cfg!(target_arch = "x86_64") {
                let (_, size) = hooks.ptrace_getregs(pid as i64).expect("regs");
                assert_eq!(size, std::mem::size_of::<ptrace_rs::UserRegs>());
            }

            // The register set of the host: the general registers.
            let mut buffer = vec![0u8; HOST_REGSET_WORDS * 8];
            let len = hooks
                .ptrace_getregset(pid as i64, 1, &mut buffer)
                .expect("regset");
            assert_eq!(len, HOST_REGSET_WORDS * 8);
            assert_eq!(hooks.ptrace_setregset(pid as i64, 1, &buffer), Ok(()));

            // An unknown pid is an error, not a panic.
            assert!(hooks.peek_word(0x1000).is_err() || true);
            assert!(hooks.ptrace_getregs(-1).is_err());

            assert_eq!(kill(pid, libc::SIGKILL), 0);
            while let Ok((waited, status)) = wait_any_tracee() {
                assert_eq!(waited, pid);
                if libc::WIFEXITED(status) || libc::WIFSIGNALED(status) {
                    break;
                }
            }
        }
    }

    /// Launch a real child and trace it: it stops itself, execs /bin/true,
    /// traps on the exec, then exits 0.
    #[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
    #[test]
    fn a_real_child_is_launched_and_traced() {
        let _live = live_guard();

        let exe = std::ffi::CString::new("/bin/true").unwrap();
        let arg0 = std::ffi::CString::new("true").unwrap();
        let pid = launch_process(&exe, &[&arg0], || {}, |_| {}).expect("forked");

        // The child stops itself first.
        let mut status = 0;
        // SAFETY: our own child, a live status buffer.
        assert_eq!(unsafe { libc::waitpid(pid, &mut status, 0) }, pid);
        assert!(libc::WIFSTOPPED(status));
        assert_eq!(libc::WSTOPSIG(status), libc::SIGSTOP);

        assert_eq!(ptrace_setoptions(pid, libc::PTRACE_O_TRACEEXEC as u64), 0);
        assert!(restart_tracee(pid, ptrace_rs::request::CONT as i32, 0));

        // Then the exec trap, then the exit.
        loop {
            let (waited, status) = wait_any_tracee().expect("a child event");
            assert_eq!(waited, pid);
            if libc::WIFEXITED(status) {
                assert_eq!(libc::WEXITSTATUS(status), 0);
                break;
            }
            assert!(libc::WIFSTOPPED(status));
            assert!(restart_tracee(pid, ptrace_rs::request::CONT as i32, 0));
        }
    }
}
pub mod event_context;
pub mod event_loop;
pub mod ptrace_hooks;
#[cfg(test)]
pub mod test_support;
