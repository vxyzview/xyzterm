//! Port of `syscall/pipe_shadow.c`: hold a read end of a freshly created
//! anonymous pipe so a child writer does not get EPIPE before it writes.

#![allow(dead_code, non_snake_case)]

use std::os::raw::c_int;
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

const MAX_SHADOW_PIPES: usize = 32;
const SHADOW_MAX_AGE_MS: u128 = 1000;
const SHADOW_TIMER_MS: u32 = 50;
const SHADOW_REAP_INTERVAL_MS: u128 = (SHADOW_TIMER_MS / 2) as u128;
const F_GETPIPE_SZ: c_int = 1032;
const FIONREAD: libc::c_ulong = 0x541B;
const PIPE_BUF: i32 = 4096;

struct Shadow {
    fd: c_int,
    birth: Instant,
}

struct State {
    shadows: Vec<Option<Shadow>>,
    last_reap: Instant,
}

static STATE: OnceLock<Mutex<State>> = OnceLock::new();
static HELD: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

fn state() -> &'static Mutex<State> {
    STATE.get_or_init(|| {
        Mutex::new(State {
            shadows: (0..MAX_SHADOW_PIPES).map(|_| None).collect(),
            last_reap: Instant::now(),
        })
    })
}

/// `shadow_new_pipe()`.
pub fn shadow_new_pipe(tracee_pid: i32, read_fd: c_int) {
    let path = format!("/proc/{}/fd/{}\0", tracee_pid, read_fd);
    let mut link = [0u8; 32];
    let len = unsafe {
        libc::readlink(
            path.as_ptr() as *const libc::c_char,
            link.as_mut_ptr() as *mut libc::c_char,
            link.len() - 1,
        )
    };
    if len < 0 {
        return;
    }
    if !link.starts_with(b"pipe:[") {
        return;
    }

    let mut guard = match state().lock() {
        Ok(g) => g,
        Err(_) => return,
    };
    let slot = match guard.shadows.iter().position(|s| s.is_none()) {
        Some(i) => i,
        None => return,
    };

    let shadow_fd = unsafe {
        libc::open(
            path.as_ptr() as *const libc::c_char,
            libc::O_RDONLY | libc::O_CLOEXEC,
        )
    };
    if shadow_fd < 0 {
        return;
    }
    guard.shadows[slot] = Some(Shadow {
        fd: shadow_fd,
        birth: Instant::now(),
    });
    HELD.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
}

fn release_shadow(guard: &mut State, slot: usize) {
    if let Some(shadow) = guard.shadows[slot].take() {
        unsafe { libc::close(shadow.fd) };
        HELD.fetch_sub(1, std::sync::atomic::Ordering::Relaxed);
    }
}

fn writer_would_block(fd: c_int) -> bool {
    let capacity = unsafe { libc::fcntl(fd, F_GETPIPE_SZ) };
    if capacity <= 0 {
        return false;
    }
    let mut buffered: c_int = 0;
    if unsafe { libc::ioctl(fd, FIONREAD, &mut buffered) } < 0 {
        return false;
    }
    buffered > (if capacity > PIPE_BUF { capacity - PIPE_BUF } else { 0 })
}

/// `shadow_pipes_reap()`.
pub fn shadow_pipes_reap() {
    if HELD.load(std::sync::atomic::Ordering::Relaxed) == 0 {
        return;
    }
    let mut guard = match state().lock() {
        Ok(g) => g,
        Err(_) => return,
    };
    if guard.last_reap.elapsed().as_millis() < SHADOW_REAP_INTERVAL_MS {
        return;
    }
    guard.last_reap = Instant::now();

    for i in 0..MAX_SHADOW_PIPES {
        let fd = match guard.shadows[i].as_ref() {
            Some(s) => s.fd,
            None => continue,
        };
        let mut pfd = libc::pollfd {
            fd,
            events: 0,
            revents: 0,
        };
        if unsafe { libc::poll(&mut pfd, 1, 0) } > 0 && (pfd.revents & libc::POLLHUP) != 0 {
            release_shadow(&mut guard, i);
            continue;
        }
        if writer_would_block(fd) {
            release_shadow(&mut guard, i);
            continue;
        }
        let age = guard.shadows[i]
            .as_ref()
            .map(|s| s.birth.elapsed().as_millis())
            .unwrap_or(0);
        if age >= SHADOW_MAX_AGE_MS {
            release_shadow(&mut guard, i);
        }
    }
}

/// `shadow_pipes_held()`.
pub fn held() -> bool {
    HELD.load(std::sync::atomic::Ordering::Relaxed) > 0
}

/// `shadow_pipes_set_timer()`.
pub fn set_timer(enabled: bool) {
    static ARMED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if !enabled && !ARMED.load(std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    let mut timer: libc::itimerval = unsafe { std::mem::zeroed() };
    if enabled {
        timer.it_value.tv_usec = (SHADOW_TIMER_MS * 1000) as libc::suseconds_t;
    }
    if unsafe { libc::setitimer(libc::ITIMER_REAL, &timer, std::ptr::null_mut()) } < 0 {
        return;
    }
    ARMED.store(enabled, std::sync::atomic::Ordering::Relaxed);
}
