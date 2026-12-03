//! Port of `extension/mountinfo/mountinfo.c`: rewrite
//! `/proc/<pid>/mountinfo` for an Android-style root and for runtime bindings.

#![allow(dead_code)]

use std::ffi::{CString, OsStr};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::os::raw::c_int;

use crate::compat::PATH_MAX;
use crate::extension::{Event, Extension};
use crate::path::binding::{get_root, Binding};
use crate::path::temp::create_temp_file;
use crate::path::{compare_paths, translate_path, Comparison};
use crate::tracee::{get_tracee, Tracee};

/// `append_runtime_binding_lines()`.
fn append_runtime_binding_lines(target_tracee: &Tracee, output: &mut Vec<u8>) {
    let fs = crate::path::tracee_fs(target_tracee);
    let mut next_id = 1000000u32;
    let parent_id = 1u32;

    for &binding in fs.bindings.guest.list.iter() {
        let binding: &Binding = unsafe { &*binding };
        if binding.guest.as_slice() == b"/" {
            continue;
        }
        output.extend_from_slice(
            format!(
                "{} {} 0:1 / {} rw,relatime - bind {} rw,relatime\n",
                next_id,
                parent_id,
                String::from_utf8_lossy(&binding.guest),
                String::from_utf8_lossy(&binding.host)
            )
            .as_bytes(),
        );
        next_id += 1;
    }
}

/// `mountinfo_check_open_path()`.
unsafe fn mountinfo_check_open_path(tracee: &mut Tracee, path: &mut Vec<u8>) {
    let bytes = path.as_slice();
    if bytes.len() <= 16 || !bytes.starts_with(b"/proc/") || !bytes.ends_with(b"/mountinfo") {
        return;
    }
    let pid_text = &bytes[6..bytes.len() - 10];
    let Ok(pid_str) = std::str::from_utf8(pid_text) else {
        return;
    };
    let Ok(target_pid) = pid_str.parse::<i32>() else {
        return;
    };
    if target_pid <= 0 {
        return;
    }
    let target_tracee = get_tracee(tracee as *const Tracee, target_pid, false);
    if target_tracee.is_null() {
        return;
    }
    let target = &mut *target_tracee;

    // Is our root under "/data"?
    let Ok(root_path) = translate_path(target, crate::path::AT_FDCWD, b"/", true) else {
        return;
    };
    let compare_result = compare_paths(&root_path, b"/data");
    let is_android_data = compare_result == Comparison::PathsAreEqual
        || compare_result == Comparison::Path2IsPrefix;

    let mut has_extra_bindings = false;
    let fs = crate::path::tracee_fs(target);
    for &binding in fs.bindings.guest.list.iter() {
        let binding: &Binding = unsafe { &*binding };
        if binding.guest.as_slice() != b"/" {
            has_extra_bindings = true;
            break;
        }
    }
    if !is_android_data && !has_extra_bindings {
        return;
    }

    let Ok(real) = std::fs::read(Path::new(OsStr::from_bytes(path))) else {
        return;
    };

    let mut new_mountinfo = Vec::new();
    let mut found_line = false;

    if is_android_data {
        let mut replaced_root: Option<Vec<u8>> = None;
        for line in real.split_inclusive(|&byte| byte == b'\n') {
            if let Some((prefix_end, chunk_start, chunk_end)) = mount_field(line, 4) {
                if &line[chunk_start..chunk_end] == b"/data" {
                    let mut rewritten = line[..prefix_end + 1].to_vec();
                    rewritten.extend_from_slice(&line[chunk_end..]);
                    replaced_root = Some(rewritten);
                    found_line = true;
                    break;
                }
            }
        }
        if let Some(rewritten) = replaced_root {
            new_mountinfo.extend_from_slice(&rewritten);

            // Rescan and add the standard mounts.
            for line in real.split_inclusive(|&byte| byte == b'\n') {
                let Some((_, chunk_start, chunk_end)) = mount_field(line, 4) else {
                    continue;
                };
                let mount = &line[chunk_start..chunk_end];
                let keep = mount == b"/dev"
                    || mount.starts_with(b"/dev/")
                    || mount == b"/proc"
                    || mount == b"/sys"
                    || mount.starts_with(b"/sys/")
                    || mount == b"/tmp";
                if keep {
                    new_mountinfo.extend_from_slice(line);
                }
            }
        }
    } else {
        new_mountinfo.extend_from_slice(&real);
        found_line = true;
    }

    append_runtime_binding_lines(target, &mut new_mountinfo);

    if found_line {
        if let Some(temp_path) = create_temp_file(tracee.ctx, "mountinfo") {
            if std::fs::write(Path::new(OsStr::from_bytes(&temp_path)), &new_mountinfo).is_ok() {
                *path = temp_path;
            }
        }
    }
}

/// Locate the `index`-th (0-based) space-delimited field in `line`.
fn mount_field(line: &[u8], index: usize) -> Option<(usize, usize, usize)> {
    let mut chunk_start = 0usize;
    let mut field = 0usize;
    loop {
        let chunk_end = line[chunk_start..]
            .iter()
            .position(|&byte| byte == b' ')
            .map(|offset| chunk_start + offset)?;
        if field == index {
            return Some((chunk_end, chunk_start, chunk_end));
        }
        chunk_start = chunk_end + 1;
        field += 1;
    }
}

/// `mountinfo_callback()`.
pub unsafe fn callback(extension: &mut Extension, event: &mut Event) -> c_int {
    match event {
        Event::TranslatedPath { path } => {
            let tracee = crate::extension::tracee(extension);
            let sysnum = crate::sysnum::get_sysnum(tracee, crate::tracee::RegVersion::Original);
            if sysnum == crate::sysnum::PR_open || sysnum == crate::sysnum::PR_openat {
                mountinfo_check_open_path(tracee, &mut **path);
            }
            0
        }
        _ => 0,
    }
}
