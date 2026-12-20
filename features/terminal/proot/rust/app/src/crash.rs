//! A last-resort report when PRoot itself dies of a signal.
//!
//! On a phone there is no debugger and no log access: the app captures
//! PRoot's stderr, so a single line written before the process dies is the
//! only evidence a crash leaves behind. The guest dying of a signal is
//! reported by the event loop instead ("vpid N: terminated by signal M"), so
//! seeing this line at all tells the two apart.

use std::sync::atomic::{AtomicBool, Ordering};

/// Whether the handlers are installed (once per process).
static INSTALLED: AtomicBool = AtomicBool::new(false);

/// The signals a crash is reported for.
const SIGNALS: &[i32] = &[
    libc::SIGSEGV,
    libc::SIGBUS,
    libc::SIGILL,
    libc::SIGFPE,
    libc::SIGABRT,
];

/// The longest report: "proot crashed: signal 4294967295\n".
pub const REPORT_MAX: usize = 64;

/// Install the crash report handlers, once.
///
/// The handler only writes a fixed line to stderr and re-raises the signal,
/// so it stays async-signal-safe.
pub fn install() {
    if INSTALLED.swap(true, Ordering::Relaxed) {
        return;
    }
    for &signal in SIGNALS {
        // SAFETY: a zeroed sigaction is filled with the handler and the
        // siginfo flag before it is passed to sigaction(2); the handler only
        // touches static data and libc's write/raise.
        unsafe {
            let mut action: libc::sigaction = std::mem::zeroed();
            let handler: extern "C" fn(i32, *mut libc::siginfo_t, *mut libc::c_void) = report;
            action.sa_sigaction = handler as usize;
            action.sa_flags = libc::SA_SIGINFO;
            libc::sigemptyset(&mut action.sa_mask);
            libc::sigaction(signal, &action, std::ptr::null_mut());
        }
    }
}

/// The signal handler: report the signal, then let it kill the process.
extern "C" fn report(signal: i32, _info: *mut libc::siginfo_t, _context: *mut libc::c_void) {
    let mut buffer = [0u8; REPORT_MAX];
    let length = format_report(&mut buffer, signal);
    // SAFETY: write(2) on a live buffer, and raise(3) of a signal whose
    // default action is restored first; all async-signal-safe.
    unsafe {
        libc::write(
            libc::STDERR_FILENO,
            buffer.as_ptr() as *const libc::c_void,
            length,
        );
        libc::signal(signal, libc::SIG_DFL);
        libc::raise(signal);
    }
}

/// The line the handler writes: "proot crashed: signal N\n", its length.
pub fn format_report(buffer: &mut [u8; REPORT_MAX], signal: i32) -> usize {
    fn push(buffer: &mut [u8], at: &mut usize, bytes: &[u8]) {
        buffer[*at..*at + bytes.len()].copy_from_slice(bytes);
        *at += bytes.len();
    }

    let mut at = 0;
    push(buffer, &mut at, b"proot crashed: signal ");
    let mut value = signal.max(0) as usize;
    let mut digits = [0u8; 10];
    let mut count = 0;
    while value > 0 || count == 0 {
        digits[count] = b'0' + (value % 10) as u8;
        value /= 10;
        count += 1;
    }
    for index in (0..count).rev() {
        buffer[at] = digits[index];
        at += 1;
    }
    push(buffer, &mut at, b"\n");
    at
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_report_names_the_signal() {
        let mut buffer = [0u8; REPORT_MAX];
        let length = format_report(&mut buffer, libc::SIGBUS);
        assert_eq!(&buffer[..length], b"proot crashed: signal 7\n");
        let length = format_report(&mut buffer, libc::SIGSEGV);
        assert_eq!(&buffer[..length], b"proot crashed: signal 11\n");
    }
}
