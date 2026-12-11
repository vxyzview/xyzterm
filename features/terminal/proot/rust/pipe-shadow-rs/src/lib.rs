//! The Rust port of `syscall/pipe_shadow.c`: PRoot's extra read ends on new
//! pipes, held just long enough to keep a racing writer from getting `EPIPE`,
//! in safe Rust.
//!
//! The C keeps a static table of shadow descriptors and talks to the system
//! through `readlink(2)`, `open(2)`, `poll(2)`, `fcntl(2)`, `ioctl(2)`,
//! `close(2)`, `clock_gettime(2)` and `setitimer(2)`. Here the table is
//! [`PipeShadows`], descriptors are plain `i32`s, and the outside world is the
//! [`Clock`] and [`PipeOs`] traits: tests inject a fake clock and fake pipes,
//! so nothing depends on real time or real file descriptors.

#![forbid(unsafe_code)]

/// The C `MAX_SHADOW_PIPES`: slots in the table.
pub const MAX_SHADOW_PIPES: usize = 32;

/// `SHADOW_MAX_AGE_MS`: past this age a shadow protects nothing.
pub const SHADOW_MAX_AGE_MS: i64 = 1000;

/// `SHADOW_TIMER_MS`: how often the event loop runs `shadow_pipes_reap()`.
pub const SHADOW_TIMER_MS: i64 = 50;

/// `SHADOW_REAP_INTERVAL_MS`: rate limit of the per-shadow probing.
pub const SHADOW_REAP_INTERVAL_MS: i64 = SHADOW_TIMER_MS / 2;

/// `PIPE_BUF` on Linux.
pub const PIPE_BUF: i32 = 4096;

/// The C `struct timespec`, in milliseconds-friendly integer fields.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Timespec {
    /// `tv_sec`.
    pub tv_sec: i64,
    /// `tv_nsec`.
    pub tv_nsec: i64,
}

/// `clock_gettime(CLOCK_MONOTONIC, ...)`: `None` when it fails.
pub trait Clock {
    /// The current monotonic time, or `None` on failure.
    fn now(&self) -> Option<Timespec>;
}

/// The system calls `pipe_shadow.c` makes on descriptors, injectable so the
/// table logic is testable without real pipes.
pub trait PipeOs {
    /// `readlink("/proc/<pid>/fd/<fd>")`: the link target, `None` on failure.
    fn read_link(&mut self, tracee_pid: i32, fd: i32) -> Option<String>;

    /// `open("/proc/<pid>/fd/<fd>", O_RDONLY | O_CLOEXEC)`: the new descriptor,
    /// `None` on failure.
    fn open_read_end(&mut self, tracee_pid: i32, fd: i32) -> Option<i32>;

    /// `close(fd)`.
    fn close(&mut self, fd: i32);

    /// `poll(fd, POLLHUP, 0) > 0 && (revents & POLLHUP)`: whether every write
    /// end is closed.
    fn poll_hup(&mut self, fd: i32) -> bool;

    /// `fcntl(fd, F_GETPIPE_SZ)`: the pipe capacity, `<= 0` on failure.
    fn pipe_capacity(&mut self, fd: i32) -> i32;

    /// `ioctl(fd, FIONREAD)`: the buffered bytes, `None` on failure.
    fn buffered(&mut self, fd: i32) -> Option<i32>;

    /// `setitimer(ITIMER_REAL, ...)`: whether it succeeded. `enabled` tells
    /// whether the timer is armed (`it_value.tv_usec = SHADOW_TIMER_MS *
    /// 1000`) or cleared.
    fn set_timer(&mut self, enabled: bool) -> bool;
}

/// One C `Shadow` slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shadow {
    /// The held descriptor, `-1` when the slot is free.
    pub fd: i32,
    /// When the shadow was taken.
    pub birth: Timespec,
}

impl Default for Shadow {
    fn default() -> Self {
        Shadow {
            fd: -1,
            birth: Timespec::default(),
        }
    }
}

/// The shadow table and its statics, over an injected clock and pipe layer.
#[derive(Debug)]
pub struct PipeShadows<C: Clock, O: PipeOs> {
    shadows: [Shadow; MAX_SHADOW_PIPES],
    shadows_initialised: bool,
    shadows_held: i32,
    /// `static struct timespec last_reap`.
    last_reap: Timespec,
    /// `static bool armed` of `shadow_pipes_set_timer()`.
    armed: bool,
    clock: C,
    os: O,
}

impl<C: Clock, O: PipeOs> PipeShadows<C, O> {
    /// A table with every slot free, as the C's zeroed statics before
    /// `ensure_init()`.
    pub fn new(clock: C, os: O) -> Self {
        PipeShadows {
            shadows: [Shadow::default(); MAX_SHADOW_PIPES],
            shadows_initialised: false,
            shadows_held: 0,
            last_reap: Timespec::default(),
            armed: false,
            clock,
            os,
        }
    }

    /// `ensure_init()`: free every slot, once.
    fn ensure_init(&mut self) {
        if self.shadows_initialised {
            return;
        }
        for shadow in &mut self.shadows {
            shadow.fd = -1;
        }
        self.shadows_initialised = true;
    }

    /// `release_shadow(slot)`: close the held descriptor and free the slot.
    fn release_shadow(&mut self, slot: usize) {
        self.os.close(self.shadows[slot].fd);
        self.shadows[slot].fd = -1;
        self.shadows_held -= 1;
    }

    /// `elapsed_ms(since)`: milliseconds since `since`, 0 when the clock
    /// fails. C `long` arithmetic, wrapping instead of overflowing.
    fn elapsed_ms(&self, since: &Timespec) -> i64 {
        let Some(now) = self.clock.now() else {
            return 0;
        };
        now.tv_sec
            .wrapping_sub(since.tv_sec)
            .wrapping_mul(1000)
            .wrapping_add(now.tv_nsec.wrapping_sub(since.tv_nsec) / 1_000_000)
    }

    /// `writer_would_block(fd)`: whether the pipe holds too much data for a
    /// writer to make progress.
    fn writer_would_block(&mut self, fd: i32) -> bool {
        let capacity = self.os.pipe_capacity(fd);
        if capacity <= 0 {
            return false;
        }

        let Some(buffered) = self.os.buffered(fd) else {
            return false;
        };

        // A pipe smaller than PIPE_BUF (the kernel falls back to a single
        // page once the user's pipe quota is exhausted) can only be reported
        // full. Requiring data to be buffered still keeps the shadow for the
        // whole window that matters: as long as the racing writer has not
        // written, the pipe is empty.
        buffered
            > if capacity > PIPE_BUF {
                capacity - PIPE_BUF
            } else {
                0
            }
    }

    /// `shadow_new_pipe(tracee_pid, read_fd)`: hold an extra read end of the
    /// tracee's pipe, if it still is an anonymous pipe and a slot is free.
    pub fn shadow_new_pipe(&mut self, tracee_pid: i32, read_fd: i32) {
        self.ensure_init();

        // Check the fd is still an anonymous pipe: another thread may have
        // reused it already. Opening it doesn't block then, unlike opening a
        // FIFO.
        let Some(link) = self.os.read_link(tracee_pid, read_fd) else {
            return;
        };
        if !link.starts_with("pipe:[") {
            return;
        }

        // Find a free slot.
        let Some(slot) = self.shadows.iter().position(|shadow| shadow.fd == -1) else {
            return; // No room; skip silently.
        };

        // We do NOT set O_NONBLOCK: we never read from this fd, we just hold
        // it open so the pipe's read-end reference count stays > 0.
        let Some(shadow_fd) = self.os.open_read_end(tracee_pid, read_fd) else {
            return;
        };

        self.shadows[slot].fd = shadow_fd;
        self.shadows[slot].birth = self.clock.now().unwrap_or_default();
        self.shadows_held += 1;
    }

    /// `shadow_pipes_reap()`: release the shadows that no longer help.
    pub fn shadow_pipes_reap(&mut self) {
        if self.shadows_held == 0 {
            return;
        }

        if self.elapsed_ms(&self.last_reap) < SHADOW_REAP_INTERVAL_MS {
            return;
        }
        self.last_reap = self.clock.now().unwrap_or_default();

        for slot in 0..MAX_SHADOW_PIPES {
            if self.shadows[slot].fd < 0 {
                continue;
            }

            // POLLHUP on a pipe read end fires when all write ends are
            // closed (no more writers).
            if self.os.poll_hup(self.shadows[slot].fd) {
                self.release_shadow(slot);
                continue;
            }

            // The pipe is full: a writer is blocked on it, or is about to
            // be. Nothing will ever drain this shadow, so keeping it would
            // hang that writer.
            if self.writer_would_block(self.shadows[slot].fd) {
                self.release_shadow(slot);
                continue;
            }

            // Backstop: the race is long over, and slots are few.
            if self.elapsed_ms(&self.shadows[slot].birth) >= SHADOW_MAX_AGE_MS {
                self.release_shadow(slot);
            }
        }
    }

    /// `shadow_pipes_held()`: whether any shadow is held.
    pub fn shadow_pipes_held(&self) -> bool {
        self.shadows_held > 0
    }

    /// `shadow_pipes_set_timer(enabled)`: arm or clear the reap timer.
    pub fn shadow_pipes_set_timer(&mut self, enabled: bool) {
        if !enabled && !self.armed {
            return;
        }

        if !self.os.set_timer(enabled) {
            return;
        }

        self.armed = enabled;
    }

    /// The descriptor of `slot`, for tests: `-1` when free.
    pub fn slot(&self, slot: usize) -> Shadow {
        self.shadows[slot]
    }

    /// `shadows_held`, for tests.
    pub fn held(&self) -> i32 {
        self.shadows_held
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};
    use std::collections::HashMap;

    /// A clock whose time the test moves.
    struct FakeClock {
        now: Cell<Option<Timespec>>,
    }

    impl FakeClock {
        fn new() -> Self {
            FakeClock {
                now: Cell::new(Some(Timespec::default())),
            }
        }

        fn set(&self, ms: i64) {
            self.now.set(Some(Timespec {
                tv_sec: ms / 1000,
                tv_nsec: (ms % 1000) * 1_000_000,
            }));
        }
    }

    impl Clock for &FakeClock {
        fn now(&self) -> Option<Timespec> {
            self.now.get()
        }
    }

    /// One fake pipe: the read-end target and its state.
    #[derive(Clone, Debug)]
    struct FakePipe {
        link: Option<String>,
        open_fd: Option<i32>,
        hup: bool,
        capacity: i32,
        buffered: Option<i32>,
    }

    /// The fake system: a pipe per read fd, and the calls it received.
    #[derive(Default)]
    struct FakeOs {
        pipes: HashMap<i32, FakePipe>,
        closed: Vec<i32>,
        timers: Vec<bool>,
        timer_succeeds: bool,
        next_fd: i32,
    }

    impl FakeOs {
        fn new() -> Self {
            FakeOs {
                timer_succeeds: true,
                next_fd: 10,
                ..FakeOs::default()
            }
        }

        fn add_pipe(&mut self, read_fd: i32, capacity: i32) {
            self.pipes.insert(
                read_fd,
                FakePipe {
                    link: Some(format!("pipe:[{read_fd}]")),
                    open_fd: Some(self.next_fd),
                    hup: false,
                    capacity,
                    buffered: Some(0),
                },
            );
            self.next_fd += 1;
        }

        fn pipe(&mut self, read_fd: i32) -> &mut FakePipe {
            self.pipes.get_mut(&read_fd).unwrap()
        }
    }

    /// `PipeOs` over shared state, so the test can inspect the fake system
    /// while the table holds it.
    struct SharedOs<'a>(&'a RefCell<FakeOs>);

    impl PipeOs for SharedOs<'_> {
        fn read_link(&mut self, _tracee_pid: i32, fd: i32) -> Option<String> {
            self.0
                .borrow()
                .pipes
                .get(&fd)
                .and_then(|pipe| pipe.link.clone())
        }

        fn open_read_end(&mut self, _tracee_pid: i32, fd: i32) -> Option<i32> {
            self.0.borrow().pipes.get(&fd).and_then(|pipe| pipe.open_fd)
        }

        fn close(&mut self, fd: i32) {
            self.0.borrow_mut().closed.push(fd);
        }

        fn poll_hup(&mut self, fd: i32) -> bool {
            self.0
                .borrow()
                .pipes
                .values()
                .find(|pipe| pipe.open_fd == Some(fd))
                .is_some_and(|pipe| pipe.hup)
        }

        fn pipe_capacity(&mut self, fd: i32) -> i32 {
            self.0
                .borrow()
                .pipes
                .values()
                .find(|pipe| pipe.open_fd == Some(fd))
                .map_or(0, |pipe| pipe.capacity)
        }

        fn buffered(&mut self, fd: i32) -> Option<i32> {
            self.0
                .borrow()
                .pipes
                .values()
                .find(|pipe| pipe.open_fd == Some(fd))
                .and_then(|pipe| pipe.buffered)
        }

        fn set_timer(&mut self, enabled: bool) -> bool {
            let mut os = self.0.borrow_mut();
            os.timers.push(enabled);
            os.timer_succeeds
        }
    }

    /// The table under test, plus the fake system it talks to.
    struct Fixture {
        clock: FakeClock,
        os: RefCell<FakeOs>,
    }

    impl Fixture {
        fn new() -> Self {
            Fixture {
                clock: FakeClock::new(),
                os: RefCell::new(FakeOs::new()),
            }
        }

        fn table(&self) -> PipeShadows<&FakeClock, SharedOs<'_>> {
            PipeShadows::new(&self.clock, SharedOs(&self.os))
        }

        fn pipe(&self, read_fd: i32) -> std::cell::RefMut<'_, FakePipe> {
            std::cell::RefMut::map(self.os.borrow_mut(), |os| os.pipe(read_fd))
        }

        fn timers(&self) -> Vec<bool> {
            self.os.borrow().timers.clone()
        }

        fn closed(&self) -> Vec<i32> {
            self.os.borrow().closed.clone()
        }
    }

    #[test]
    fn slots_are_reused_in_order() {
        let fixture = Fixture::new();
        fixture.os.borrow_mut().add_pipe(3, 65536);
        fixture.os.borrow_mut().add_pipe(4, 65536);
        let mut shadows = fixture.table();

        shadows.shadow_new_pipe(100, 3);
        shadows.shadow_new_pipe(100, 4);
        assert_eq!(shadows.held(), 2);
        assert_eq!(shadows.slot(0).fd, 10);
        assert_eq!(shadows.slot(1).fd, 11);
        assert_eq!(shadows.slot(2).fd, -1);

        // Slot 0 is released once its pipe has no writer left...
        fixture.pipe(3).hup = true;
        fixture.clock.set(SHADOW_REAP_INTERVAL_MS);
        shadows.shadow_pipes_reap();
        assert_eq!(shadows.held(), 1);
        assert_eq!(shadows.slot(0).fd, -1);

        // ...and the next pipe takes it.
        fixture.os.borrow_mut().add_pipe(5, 65536);
        shadows.shadow_new_pipe(100, 5);
        assert_eq!(shadows.slot(0).fd, 12);
    }

    #[test]
    fn only_pipe_links_are_shadowed() {
        let fixture = Fixture::new();
        fixture.os.borrow_mut().add_pipe(3, 65536);
        fixture.pipe(3).link = Some("/dev/null".to_string());
        let mut shadows = fixture.table();

        shadows.shadow_new_pipe(100, 3);
        assert_eq!(shadows.held(), 0);
        assert_eq!(shadows.slot(0).fd, -1);
    }

    #[test]
    fn a_failed_open_or_readlink_shadows_nothing() {
        let fixture = Fixture::new();
        fixture.os.borrow_mut().add_pipe(3, 65536);
        fixture.pipe(3).open_fd = None;
        let mut shadows = fixture.table();

        shadows.shadow_new_pipe(100, 3); // open fails
        shadows.shadow_new_pipe(100, 9); // readlink fails
        assert_eq!(shadows.held(), 0);
    }

    #[test]
    fn a_full_table_skips_silently() {
        let fixture = Fixture::new();
        for read_fd in 0..=MAX_SHADOW_PIPES as i32 {
            fixture.os.borrow_mut().add_pipe(read_fd, 65536);
        }
        let mut shadows = fixture.table();
        for read_fd in 0..=MAX_SHADOW_PIPES as i32 {
            shadows.shadow_new_pipe(100, read_fd);
        }
        assert_eq!(shadows.held() as usize, MAX_SHADOW_PIPES);
        assert!(shadows.shadow_pipes_held());
    }

    #[test]
    fn a_hung_up_pipe_is_reaped() {
        let fixture = Fixture::new();
        fixture.os.borrow_mut().add_pipe(3, 65536);
        let mut shadows = fixture.table();
        shadows.shadow_new_pipe(100, 3);

        fixture.clock.set(SHADOW_REAP_INTERVAL_MS);
        shadows.shadow_pipes_reap();
        assert_eq!(shadows.held(), 1);

        fixture.pipe(3).hup = true;
        fixture.clock.set(2 * SHADOW_REAP_INTERVAL_MS);
        shadows.shadow_pipes_reap();
        assert_eq!(shadows.held(), 0);
        assert_eq!(fixture.closed(), vec![10]);
    }

    #[test]
    fn a_full_pipe_is_reaped() {
        let fixture = Fixture::new();
        fixture.os.borrow_mut().add_pipe(3, 65536);
        let mut shadows = fixture.table();
        shadows.shadow_new_pipe(100, 3);

        // Exactly PIPE_BUF of room left: a writer can still make progress.
        fixture.pipe(3).buffered = Some(65536 - PIPE_BUF);
        fixture.clock.set(SHADOW_REAP_INTERVAL_MS);
        shadows.shadow_pipes_reap();
        assert_eq!(shadows.held(), 1);

        // One byte less: a PIPE_BUF write would block.
        fixture.pipe(3).buffered = Some(65536 - PIPE_BUF + 1);
        fixture.clock.set(2 * SHADOW_REAP_INTERVAL_MS);
        shadows.shadow_pipes_reap();
        assert_eq!(shadows.held(), 0);
    }

    #[test]
    fn a_small_pipe_counts_any_data_as_full() {
        let fixture = Fixture::new();
        fixture.os.borrow_mut().add_pipe(3, PIPE_BUF);
        let mut shadows = fixture.table();
        shadows.shadow_new_pipe(100, 3);

        fixture.pipe(3).buffered = Some(1);
        fixture.clock.set(SHADOW_REAP_INTERVAL_MS);
        shadows.shadow_pipes_reap();
        assert_eq!(shadows.held(), 0);
    }

    #[test]
    fn an_old_shadow_is_reaped() {
        let fixture = Fixture::new();
        fixture.os.borrow_mut().add_pipe(3, 65536);
        let mut shadows = fixture.table();
        shadows.shadow_new_pipe(100, 3);

        fixture.clock.set(SHADOW_MAX_AGE_MS - 1);
        shadows.shadow_pipes_reap();
        assert_eq!(shadows.held(), 1);

        // The age backstop only runs when the rate limit allows it: at
        // exactly SHADOW_MAX_AGE_MS the last reap is only 1 ms old.
        fixture.clock.set(SHADOW_MAX_AGE_MS);
        shadows.shadow_pipes_reap();
        assert_eq!(shadows.held(), 1);

        fixture
            .clock
            .set(SHADOW_MAX_AGE_MS + SHADOW_REAP_INTERVAL_MS);
        shadows.shadow_pipes_reap();
        assert_eq!(shadows.held(), 0);
    }

    #[test]
    fn reaping_is_rate_limited() {
        let fixture = Fixture::new();
        fixture.os.borrow_mut().add_pipe(3, 65536);
        let mut shadows = fixture.table();
        shadows.shadow_new_pipe(100, 3);
        fixture.pipe(3).hup = true;

        fixture.clock.set(SHADOW_REAP_INTERVAL_MS - 1);
        shadows.shadow_pipes_reap();
        assert_eq!(shadows.held(), 1);

        fixture.clock.set(SHADOW_REAP_INTERVAL_MS);
        shadows.shadow_pipes_reap();
        assert_eq!(shadows.held(), 0);
    }

    #[test]
    fn nothing_happens_without_shadows() {
        let fixture = Fixture::new();
        let mut shadows = fixture.table();
        fixture.clock.set(SHADOW_MAX_AGE_MS * 10);
        shadows.shadow_pipes_reap();
        assert_eq!(shadows.held(), 0);
        assert!(!shadows.shadow_pipes_held());
    }

    #[test]
    fn a_failing_clock_reads_as_zero() {
        let fixture = Fixture::new();
        fixture.os.borrow_mut().add_pipe(3, 65536);
        let mut shadows = fixture.table();

        fixture.clock.now.set(None);
        shadows.shadow_new_pipe(100, 3);
        assert_eq!(shadows.slot(0).birth, Timespec::default());

        // elapsed_ms() answers 0, so the rate limit holds.
        shadows.shadow_pipes_reap();
        assert_eq!(shadows.held(), 1);
    }

    #[test]
    fn elapsed_ms_is_the_c_arithmetic() {
        let fixture = Fixture::new();
        let shadows = fixture.table();

        let since = Timespec {
            tv_sec: 10,
            tv_nsec: 900_000_000,
        };
        fixture.clock.set(11_000); // 11 s, 0 ns
        assert_eq!(shadows.elapsed_ms(&since), 100);

        let since = Timespec {
            tv_sec: 10,
            tv_nsec: 100_000_000,
        };
        fixture.clock.set(10_050); // 10 s, 50 ms
        assert_eq!(shadows.elapsed_ms(&since), -50);
    }

    #[test]
    fn the_timer_is_armed_and_disarmed_once() {
        let fixture = Fixture::new();
        let mut shadows = fixture.table();

        // Disarming a timer that was never armed is a no-op.
        shadows.shadow_pipes_set_timer(false);
        assert!(fixture.timers().is_empty());

        shadows.shadow_pipes_set_timer(true);
        shadows.shadow_pipes_set_timer(false);
        shadows.shadow_pipes_set_timer(false);
        assert_eq!(fixture.timers(), vec![true, false]);
    }

    #[test]
    fn a_failed_setitimer_keeps_the_armed_state() {
        let fixture = Fixture::new();
        fixture.os.borrow_mut().timer_succeeds = false;
        let mut shadows = fixture.table();

        shadows.shadow_pipes_set_timer(true);
        assert_eq!(fixture.timers(), vec![true]);

        // Still considered unarmed, so disabling is a no-op.
        fixture.os.borrow_mut().timers.clear();
        shadows.shadow_pipes_set_timer(false);
        assert!(fixture.timers().is_empty());
    }
}
