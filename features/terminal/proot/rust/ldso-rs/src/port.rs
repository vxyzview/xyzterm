//! The Rust port of `execve/ldso.c`: safe Rust; `lib.rs` exports each function under its C name.
//!
//! Replace each `unimplemented!` with the port of the C function. C has no error channel:
//! return what the C code returns, and never panic (a panic aborts at the C boundary).

#![forbid(unsafe_code)]

/// Port of `bool is_env_name(const char *variable, const char *name)` (`execve/ldso.c:40`).
///
/// `variable`: the bytes of the C string, without its NUL; `None` for `NULL`.
///
/// `name`: the bytes of the C string, without its NUL; `None` for `NULL`.
pub fn is_env_name(variable: Option<&[u8]>, name: Option<&[u8]>) -> bool {
    // C dereferences both strings; a NULL there is a crash, which is recorded
    // as `crash:` and passes any result. Treat NULL as "no match".
    let (Some(variable), Some(name)) = (variable, name) else {
        return false;
    };
    let length = name.len();
    variable.first() == name.first()
        && length < variable.len()
        && variable.get(length) == Some(&b'=')
        && variable[..length] == *name
}

/// The size of the C `ARG_MAX` buffers (`linux/limits.h`).
pub const ARG_MAX: usize = 131072;

/// The C `HOST_ROOTFS` binding (`tracee/tracee.h`).
pub const HOST_ROOTFS: &str = "/host-rootfs";

/// Port of `static int add_host_ldso_paths(char host_ldso_paths[ARG_MAX],
/// const char *paths)` (`execve/ldso.c:188`): each `:`-separated entry of
/// `paths`, its absolute ones prefixed with `HOST_ROOTFS`, appended to
/// `host_ldso_paths`, or `-ENOEXEC` when the result would not fit.
pub fn add_host_ldso_paths(host_ldso_paths: &mut String, paths: &str) -> Result<(), i32> {
    let mut cursor2 = paths;
    loop {
        let length2 = cursor2.find(':').unwrap_or(cursor2.len());
        let entry = &cursor2[..length2];
        let is_absolute = entry.starts_with('/');

        let mut length1 = 1 + length2;
        if is_absolute {
            length1 += HOST_ROOTFS.len();
        }

        // Check there's enough room.
        if host_ldso_paths.len() + length1 >= ARG_MAX {
            return Err(-8); // -ENOEXEC
        }

        if !host_ldso_paths.is_empty() {
            host_ldso_paths.push(':');
        }

        // Since we are executing a host binary under a QEMUlated
        // environment, we have to access its library paths through the
        // "host-rootfs" binding.
        if is_absolute {
            host_ldso_paths.push_str(HOST_ROOTFS);
        }
        host_ldso_paths.push_str(entry);

        if length2 >= cursor2.len() {
            break;
        }
        cursor2 = &cursor2[length2 + 1..];
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn append(paths: &str) -> String {
        let mut out = String::new();
        add_host_ldso_paths(&mut out, paths).unwrap();
        out
    }

    #[test]
    fn absolute_entries_get_the_host_rootfs() {
        assert_eq!(
            append("/lib:/usr/lib"),
            "/host-rootfs/lib:/host-rootfs/usr/lib"
        );
        assert_eq!(append("/lib"), "/host-rootfs/lib");
    }

    #[test]
    fn relative_entries_are_kept() {
        assert_eq!(append("lib:./x"), "lib:./x");
        // Like the C do-while: the empty entry after ':' is added too.
        assert_eq!(append("/lib:"), "/host-rootfs/lib:");
    }

    #[test]
    fn it_appends_to_what_is_there() {
        let mut out = String::from("/a");
        add_host_ldso_paths(&mut out, "/b").unwrap();
        assert_eq!(out, "/a:/host-rootfs/b");
    }

    #[test]
    fn it_refuses_what_does_not_fit() {
        let entry = format!("/{}", "a".repeat(ARG_MAX - 2));
        let mut out = String::new();
        assert_eq!(add_host_ldso_paths(&mut out, &entry), Err(-8));

        // The C check is >=: the longest entry that fits leaves one byte.
        let entry = format!("/{}", "a".repeat(ARG_MAX - 3 - HOST_ROOTFS.len()));
        let mut out = String::new();
        assert_eq!(add_host_ldso_paths(&mut out, &entry), Ok(()));
        assert_eq!(out.len(), ARG_MAX - 2);
        assert_eq!(add_host_ldso_paths(&mut out, "x"), Err(-8));
    }
}
