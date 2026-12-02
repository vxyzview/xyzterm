//! Port of `syscall/pipe_shadow.c`.
//!
//! TASK AS OF THIS BLOCK: the shadow-pipe emulation is not ported yet.
//! shortcut: no shadow pipe is ever held, so there is nothing to reap and no
//! timer to arm; upgrade when `pipe_shadow.c` is ported.

/// `shadow_pipes_reap()`.
pub fn shadow_pipes_reap() {}

/// `shadow_pipes_set_timer(_on: bool)`.
pub fn set_timer(_on: bool) {}

/// `shadow_pipes_held()`.
pub fn held() -> bool {
    false
}
