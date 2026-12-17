//! The `memfd_create(2)` probe of ashmem-memfd (`detect_memfd_support()` in
//! `ashmem_memfd.c`): a forked child tries the syscall, so a seccomp policy
//! that raises SIGSYS on it kills the child, not proot.
//!
//! The C's child writes one byte to a pipe when the memfd was created and
//! closes it; the parent only learns whether it was. Here the same: the
//! descriptor never crosses the fork, so [`MemfdProbe::close`] gets `-1` and
//! closing that is a harmless `EBADF`.

use ashmem_memfd_rs::AttemptMemfd;

/// The C's child process, as an [`AttemptMemfd`].
pub struct MemfdProbe;

impl AttemptMemfd for MemfdProbe {
    fn attempt_memfd_create(&mut self, name: &str, flags: u64) -> Result<i32, i32> {
        let Ok(name) = std::ffi::CString::new(name) else {
            return Err(-libc::EINVAL);
        };
        let mut fds = [0i32; 2];
        // SAFETY: fds is a valid array of two integers.
        if unsafe { libc::pipe(fds.as_mut_ptr()) } < 0 {
            return Err(-std::io::Error::last_os_error().raw_os_error().unwrap_or(1));
        }
        // SAFETY: fork takes no memory arguments; the child below only uses
        // the pipe, the syscall and _exit, all of which are async-signal-safe.
        let pid = unsafe { libc::fork() };
        match pid {
            -1 => {
                let errno = std::io::Error::last_os_error().raw_os_error().unwrap_or(1);
                // SAFETY: both ends are ours and open.
                unsafe {
                    libc::close(fds[0]);
                    libc::close(fds[1]);
                }
                Err(-errno)
            }
            0 => {
                // The child: the C sets SIGSYS to its default, tries the
                // memfd and reports it, then exits.
                // SAFETY: the child only touches the pipe, the syscall and
                // _exit; no Rust state is used after the fork.
                unsafe {
                    libc::close(fds[0]);
                    libc::signal(libc::SIGSYS, libc::SIG_DFL);
                    let fd =
                        libc::syscall(libc::SYS_memfd_create, name.as_ptr(), flags as libc::c_uint);
                    if fd >= 0 {
                        let reply = 1u8;
                        libc::write(fds[1], (&raw const reply).cast(), 1);
                        libc::close(fd as i32);
                    }
                    libc::close(fds[1]);
                    libc::_exit(0);
                }
            }
            _ => {
                // SAFETY: the write end is ours in the parent.
                unsafe { libc::close(fds[1]) };
                let mut reply = 0u8;
                // SAFETY: reading one byte into our own buffer from our pipe.
                unsafe { libc::read(fds[0], (&raw mut reply).cast(), 1) };
                // SAFETY: the read end is ours in the parent.
                unsafe { libc::close(fds[0]) };
                let mut status = 0;
                // SAFETY: reaping the child we just forked.
                unsafe { libc::waitpid(pid, &mut status, 0) };
                if reply == 1 {
                    // The descriptor was closed in the child: -1 tells the
                    // caller there is nothing to close here.
                    Ok(-1)
                } else {
                    Err(-libc::ENOSYS)
                }
            }
        }
    }

    fn close(&mut self, fd: i32) {
        // The probe's descriptor lives and dies in the child; the parent got
        // -1, whose close is a harmless EBADF.
        // SAFETY: closing a descriptor number is always sound.
        unsafe { libc::close(fd) };
    }
}
