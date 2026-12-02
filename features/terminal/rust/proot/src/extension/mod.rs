//! Port of `extension/extension.c` (dispatch part).
//!
//! TASK AS OF THIS BLOCK: the extension registry and its event dispatch are not
//! ported yet; only the hooks used by the path layer and `tracee.c` exist.
//! shortcut: extensions are never inherited and no event is ever dispatched, so
//! `--link2symlink` and the other extensions do nothing yet; upgrade when
//! `extension/extension.c` and `extension/*/*.c` are ported.

use std::os::raw::c_int;

use crate::compat::Word;
use crate::path::canon::HostPathAccess;
use crate::tracee::Tracee;

/// The events `extension.c` dispatches to the extensions.
#[allow(dead_code)]
pub enum Event<'a> {
    /// `NEW_STATUS`.
    NewStatus(c_int),
    /// `HOST_PATH`.
    HostPath {
        path: &'a mut Vec<u8>,
        access: &'a mut HostPathAccess,
    },
    /// `SYMLINK_DEREFERENCED`.
    SymlinkDereferenced {
        host_path: &'a [u8],
        guest_path: &'a [u8],
    },
    /// Any other event, not dispatched yet.
    Other(Word),
}

/// `notify_extensions()`: notify the extensions of `tracee` about `event`.
#[allow(unused_variables)]
pub fn notify_extensions(tracee: &mut Tracee, event: Event) -> c_int {
    0
}

/// `inherit_extensions()`: make `child` inherit the extensions of `parent`.
#[allow(unused_variables)]
pub fn inherit_extensions(child: &mut Tracee, parent: &mut Tracee, clone_flags: Word) {}
