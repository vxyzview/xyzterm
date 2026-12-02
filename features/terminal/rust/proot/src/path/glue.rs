//! The glue rootfs: placeholder paths for bindings that cannot be created in
//! the guest rootfs, as in `path/glue.c`.

#![allow(dead_code)]

use std::ffi::CString;
use std::os::raw::c_int;

use crate::compat::{PATH_MAX, S_IFBLK, S_IFCHR, S_IFDIR, S_IFIFO, S_IFLNK, S_IFMT, S_IFREG, S_IFSOCK};
use crate::note::{self, ERROR, INTERNAL, SYSTEM, WARNING};
use crate::path::binding::insort_binding3;
use crate::path::temp::{self, create_temp_directory, remember_temp_object, TempKind};
use crate::path::{compare_paths, tracee_fs, Comparison, Finality, Tracee};

const EEXIST: i32 = libc::EEXIST;

/// `build_glue()`: create the glue component `host_path` for
/// `guest_path` and return its type, or 0 on error.
pub fn build_glue(
    tracee: &mut Tracee,
    guest_path: &[u8],
    host_path: &mut Vec<u8>,
    finality: Finality,
) -> u32 {
    debug_assert!(tracee.glue_type != 0);

    // Create the temporary directory where the glue rootfs will lie.
    if tracee.glue.is_empty() {
        let tool_name = crate::path::bytes(tracee.tool_name);
        let tool_name = String::from_utf8_lossy(&tool_name).into_owned();
        let directory = create_temp_directory(std::ptr::null_mut(), &tool_name);
        let Some(directory) = directory else {
            note::note(Some(tracee), ERROR, INTERNAL, "can't create glue rootfs");
            return 0;
        };
        tracee.glue = directory;
    }
    let glue_directory = tracee.glue.clone();
    let fs = tracee_fs(tracee);

    let comparison = compare_paths(&glue_directory, host_path);
    let belongs_to_gluefs =
        comparison == Comparison::PathsAreEqual || comparison == Comparison::Path1IsPrefix;

    // If it is not a final component then it is a directory.
    let (r#type, mode) = if finality.is_final() {
        (tracee.glue_type, if belongs_to_gluefs { 0o777 } else { 0 })
    } else {
        (S_IFDIR, 0o777)
    };

    let dont_pollute = std::env::var_os("PROOT_DONT_POLLUTE_ROOTFS").is_some();
    if !dont_pollute || belongs_to_gluefs {
        let c_host = CString::new(host_path.clone()).unwrap_or_default();
        let status = if r#type == S_IFDIR {
            unsafe { libc::mkdir(c_host.as_ptr(), mode) }
        } else {
            // S_IFREG, S_IFCHR, S_IFBLK, S_IFIFO or S_IFSOCK.
            unsafe { libc::mknod(c_host.as_ptr(), (mode as u32 | r#type) as libc::mode_t, 0) }
        };

        // Remove placeholders from the guest rootfs once PRoot is terminated.
        if status >= 0 && !belongs_to_gluefs {
            remember_temp_object(host_path, TempKind::Placeholder);
        }

        // Nothing else to do if the path already exists or if it is the final
        // component, since it is pointed to by the binding being initialized.
        if status >= 0 || unsafe { *crate::compat::errno_location() } == EEXIST || finality.is_final() {
            return r#type;
        }

        // mkdir/mknod are supposed to always succeed in tracee->glue.
        if belongs_to_gluefs {
            note::note(Some(tracee), WARNING, SYSTEM, "mkdir/mknod");
            return 0;
        }
    }

    // Sanity checks.
    if tracee.glue.len() >= PATH_MAX as usize || guest_path.len() >= PATH_MAX as usize {
        note::note(
            Some(tracee),
            WARNING,
            INTERNAL,
            "installing the binding: guest path too long",
        );
        return 0;
    }

    // From the example, create the binding "/black" -> "$GLUE/black".
    let glue = tracee.glue.clone();
    let binding = insort_binding3(tracee, tracee.ctx, &glue, guest_path);
    if binding.is_null() {
        return 0;
    }

    let _ = fs;
    let _ = (S_IFREG, S_IFLNK, S_IFIFO, S_IFSOCK, S_IFCHR, S_IFBLK, S_IFMT, temp::get_temp_directory(), c_int::default);
    r#type
}
