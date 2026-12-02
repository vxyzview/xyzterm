//! Extension dispatch (`extension/extension.c`), reduced to the events the path
//! layer needs so far.
//!
//! Extensions are ported Rust modules in this crate, not shared objects, so no
//! C ABI is involved: an event carries mutable access to the values an
//! extension may change.

use std::os::raw::c_int;

use crate::path::canon::HostPathAccess;
use crate::tracee::Tracee;

#[allow(dead_code)]
pub enum Event<'a> {
    HostPath {
        path: &'a mut Vec<u8>,
        access: &'a mut HostPathAccess,
    },
    SymlinkDereferenced {
        host_path: &'a [u8],
        guest_path: &'a [u8],
    },
}

/// `notify_extensions()`: no extension is ported yet, so nothing handles the
/// event.
#[allow(unused_variables)]
pub fn notify_extensions(tracee: &mut Tracee, event: Event) -> c_int {
    0
}
