//! The Rust port of `execve/ldso.c`: safe Rust; `lib.rs` exports the C ABI.

#![forbid(unsafe_code)]

use std::io::{Read, Seek, SeekFrom};

/// Port of `bool is_env_name(const char *variable, const char *name)`
/// (`execve/ldso.c:40`).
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

/// The C `EIO`, the fallback when a seek error carries no errno.
const EIO: i32 = 5;

/// The subset of the C `Tracee` that `ldso_env_passthru()` reads.
///
/// `host_ldso_paths` and `guest_ldso_paths` are `const char *` in C, hence
/// `None` for `NULL`; they hold C strings, hence byte vectors.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Tracee {
    /// The LD_LIBRARY_PATH forged for the host program.
    pub host_ldso_paths: Option<Vec<u8>>,
    /// The guest LD_LIBRARY_PATH saved before the "guest -> host" transition.
    pub guest_ldso_paths: Option<Vec<u8>>,
}

/// The C `ArrayOfXPointers` of strings, as `envp`/`argv` are: one entry per
/// pointer, `None` for the remote `NULL` pointer, and the local copy of the
/// string once read or written.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StringArray(pub Vec<Option<Vec<u8>>>);

impl StringArray {
    /// An array of the given entries.
    pub fn new(entries: Vec<Option<Vec<u8>>>) -> Self {
        StringArray(entries)
    }

    /// `array->length`.
    pub fn length(&self) -> usize {
        self.0.len()
    }

    /// `read_xpointee_as_string(array, index, &string)`: the local copy of
    /// entry `index`, or `None` for a `NULL` pointee. Entries are already
    /// local here, so this cannot fail.
    pub fn read_xpointee_as_string(&self, index: usize) -> Option<&[u8]> {
        assert!(index < self.length());
        self.0[index].as_deref()
    }

    /// `write_xpointee_as_string(array, index, string)`: makes entry `index`
    /// a copy of `string`.
    pub fn write_xpointee_as_string(&mut self, index: usize, string: &[u8]) {
        assert!(index < self.length());
        self.0[index] = Some(string.to_vec());
    }

    /// `write_xpointees(array, index, nb_xpointees, ...)`: writes each object
    /// at `index`, `index + 1`, ...
    pub fn write_xpointees(&mut self, index: usize, objects: &[&[u8]]) -> Result<(), i32> {
        for (offset, object) in objects.iter().enumerate() {
            self.write_xpointee_as_string(index + offset, object);
        }
        Ok(())
    }

    /// `resize_array_of_xpointers(array, index, delta_nb_entries)`: inserts
    /// (`delta > 0`) or removes (`delta < 0`) entries at `index`.
    pub fn resize_array_of_xpointers(&mut self, index: usize, delta: isize) -> Result<(), i32> {
        assert!(index < self.length());
        if delta == 0 {
            return Ok(());
        }
        if delta > 0 {
            for _ in 0..delta {
                self.0.insert(index, None);
            }
        } else {
            let count = (-delta) as usize;
            assert!(index >= count);
            for _ in 0..count {
                self.0.remove(index);
            }
        }
        Ok(())
    }

    /// `compare_xpointee_generic(array, index, reference)`: 1 when entry
    /// `index` is equivalent to `reference` (both `NULL`, or equal strings),
    /// 0 otherwise.
    pub fn compare_xpointee_generic(
        &self,
        index: usize,
        reference: Option<&[u8]>,
    ) -> Result<i32, i32> {
        let object = self.read_xpointee_as_string(index);
        match (object, reference) {
            (None, None) => Ok(1),
            (None, Some(_)) | (Some(_), None) => Ok(0),
            // sizeof_xpointee() is strlen(object) + 1, and memcmp() over
            // that many bytes compares the NUL terminators too: equality.
            (Some(object), Some(reference)) => Ok(i32::from(object == reference)),
        }
    }

    /// `find_xpointee(array, reference)`: the index of the first equivalent
    /// entry, or the length when none is.
    pub fn find_xpointee(&self, reference: Option<&[u8]>) -> Result<usize, i32> {
        for index in 0..self.length() {
            if self.compare_xpointee_generic(index, reference)? != 0 {
                return Ok(index);
            }
        }
        Ok(self.length())
    }
}

impl From<Vec<Option<Vec<u8>>>> for StringArray {
    fn from(entries: Vec<Option<Vec<u8>>>) -> Self {
        StringArray(entries)
    }
}

/// Port of `int ldso_env_passthru(const Tracee *tracee, ArrayOfXPointers *envp,
/// ArrayOfXPointers *argv, const char *define, const char *undefine,
/// size_t offset)` (`execve/ldso.c:100`): moves the `LD_*` variables of the
/// environment to the runner's command line, and undefines LD_LIBRARY_PATH
/// for the runner when the environment had no such variable.
///
/// Returns -errno when writing the runner's arguments failed, 0 otherwise;
/// a failed resize is not fatal, as in the C.
pub fn ldso_env_passthru(
    tracee: &Tracee,
    envp: &mut StringArray,
    argv: &mut StringArray,
    define: &[u8],
    undefine: &[u8],
    offset: usize,
) -> i32 {
    const LD_: &[u8] = b"LD_";
    const LD_LIBRARY_PATH: &[u8] = b"LD_LIBRARY_PATH";

    let mut has_seen_library_path = false;
    let mut is_known = false;

    for i in 0..envp.length() {
        // read_xpointee_as_string() cannot fail on a local array.
        let Some(mut env) = envp.read_xpointee_as_string(i).map(<[u8]>::to_vec) else {
            continue;
        };

        // Skip variables that do not start with "LD_".
        if !env.starts_with(LD_) {
            continue;
        }

        // When a host program executes a guest program, use the value of
        // LD_LIBRARY_PATH as it was before being swapped by the mixed-mode
        // support.
        if let (Some(host), Some(guest)) = (&tracee.host_ldso_paths, &tracee.guest_ldso_paths)
            && is_env_name(Some(env.as_slice()), Some(LD_LIBRARY_PATH))
            && env == *host
        {
            env = guest.clone();
        }

        macro_rules! passthru {
            ($check:ident, $name:expr) => {
                if is_env_name(Some(env.as_slice()), Some(&$name[..])) {
                    $check = true;
                    // Errors are not fatal here.
                    if argv.resize_array_of_xpointers(offset, 2).is_ok() {
                        if let Err(status) = argv.write_xpointees(offset, &[define, env.as_slice()])
                        {
                            return status;
                        }
                    }
                    envp.write_xpointee_as_string(i, b"");
                    continue;
                }
            };
        }

        passthru!(has_seen_library_path, LD_LIBRARY_PATH);
        passthru!(is_known, b"LD_PRELOAD");
        passthru!(is_known, b"LD_BIND_NOW");
        passthru!(is_known, b"LD_TRACE_LOADED_OBJECTS");
        passthru!(is_known, b"LD_AOUT_LIBRARY_PATH");
        passthru!(is_known, b"LD_AOUT_PRELOAD");
        passthru!(is_known, b"LD_AUDIT");
        passthru!(is_known, b"LD_BIND_NOT");
        passthru!(is_known, b"LD_DEBUG");
        passthru!(is_known, b"LD_DEBUG_OUTPUT");
        passthru!(is_known, b"LD_DYNAMIC_WEAK");
        passthru!(is_known, b"LD_HWCAP_MASK");
        passthru!(is_known, b"LD_KEEPDIR");
        passthru!(is_known, b"LD_NOWARN");
        passthru!(is_known, b"LD_ORIGIN_PATH");
        passthru!(is_known, b"LD_POINTER_GUARD");
        passthru!(is_known, b"LD_PROFILE");
        passthru!(is_known, b"LD_PROFILE_OUTPUT");
        passthru!(is_known, b"LD_SHOW_AUXV");
        passthru!(is_known, b"LD_USE_LOAD_BIAS");
        passthru!(is_known, b"LD_VERBOSE");
        passthru!(is_known, b"LD_WARN");

        // The C keeps these flags but never reads is_known.
        let _ = is_known;
    }

    if !has_seen_library_path {
        // Errors are not fatal here.
        if argv.resize_array_of_xpointers(offset, 2).is_ok()
            && let Err(status) = argv.write_xpointees(offset, &[undefine, LD_LIBRARY_PATH])
        {
            return status;
        }
    }

    0
}

/// Port of `static int add_host_ldso_paths(char host_ldso_paths[ARG_MAX],
/// const char *paths)` (`execve/ldso.c:188`): each `:`-separated entry of
/// `paths`, its absolute ones prefixed with `HOST_ROOTFS`, appended to
/// `host_ldso_paths`, or `-ENOEXEC` when the result would not fit.
pub fn add_host_ldso_paths(host_ldso_paths: &mut Vec<u8>, paths: &[u8]) -> Result<(), i32> {
    let mut cursor2 = paths;
    loop {
        let length2 = cursor2
            .iter()
            .position(|&byte| byte == b':')
            .unwrap_or(cursor2.len());
        let entry = &cursor2[..length2];
        let is_absolute = entry.first() == Some(&b'/');

        let mut length1 = 1 + length2;
        if is_absolute {
            length1 += HOST_ROOTFS.len();
        }

        // Check there's enough room.
        if host_ldso_paths.len() + length1 >= ARG_MAX {
            return Err(-8); // -ENOEXEC
        }

        if !host_ldso_paths.is_empty() {
            host_ldso_paths.push(b':');
        }

        // Since we are executing a host binary under a QEMUlated
        // environment, we have to access its library paths through the
        // "host-rootfs" binding.
        if is_absolute {
            host_ldso_paths.extend_from_slice(HOST_ROOTFS.as_bytes());
        }
        host_ldso_paths.extend_from_slice(entry);

        if length2 >= cursor2.len() {
            break;
        }
        cursor2 = &cursor2[length2 + 1..];
    }

    Ok(())
}

/// Port of `static int add_xpaths(const Tracee *tracee, int fd, uint64_t
/// offset, char **xpaths)` (`execve/ldso.c:294`): reads the `:`-separated
/// path list at `offset` from `reader`, and concatenates it to `xpaths`.
///
/// `xpaths` is the C `char **`: `None` for a `NULL` pointer, `Some` for an
/// allocated C string (possibly empty). Returns -errno when the seek failed,
/// and the raw -1 of a failed read as the C does, otherwise 0.
pub fn add_xpaths<R: Read + Seek>(
    reader: &mut R,
    offset: u64,
    xpaths: &mut Option<Vec<u8>>,
) -> Result<(), i32> {
    reader
        .seek(SeekFrom::Start(offset))
        .map_err(|error| -error.raw_os_error().unwrap_or(EIO))?;

    // Read the complete list of paths, 1024 bytes at a time, up to the
    // first NUL as strnlen() does in the C.
    let mut paths = Vec::new();
    loop {
        let mut chunk = [0u8; 1024];
        // The C returns read(2)'s status, that is -1, not -errno.
        reader.read(&mut chunk).map_err(|_| -1)?;
        let length = chunk
            .iter()
            .position(|&byte| byte == 0)
            .unwrap_or(chunk.len());
        paths.extend_from_slice(&chunk[..length]);
        if length != chunk.len() {
            break;
        }
    }

    // Concatene this list of paths to xpaths. The C only checks that
    // *xpaths is non-NULL, not that it is non-empty, so an allocated empty
    // string still gets the ':' separator.
    match xpaths {
        Some(existing) => {
            existing.push(b':');
            existing.extend_from_slice(&paths);
        }
        None => *xpaths = Some(paths),
    }

    // I don't know if DT_R*PATH entries are unique. In doubt I support
    // multiple entries.
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn append(paths: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        add_host_ldso_paths(&mut out, paths).unwrap();
        out
    }

    #[test]
    fn absolute_entries_get_the_host_rootfs() {
        assert_eq!(
            append(b"/lib:/usr/lib"),
            b"/host-rootfs/lib:/host-rootfs/usr/lib"
        );
        assert_eq!(append(b"/lib"), b"/host-rootfs/lib");
    }

    #[test]
    fn relative_entries_are_kept() {
        assert_eq!(append(b"lib:./x"), b"lib:./x");
        // Like the C do-while: the empty entry after ':' is added too.
        assert_eq!(append(b"/lib:"), b"/host-rootfs/lib:");
        assert_eq!(append(b""), b"");
        // Empty entries do not make the buffer non-empty, so no separator.
        assert_eq!(append(b":::"), b"");
    }

    #[test]
    fn it_appends_to_what_is_there() {
        let mut out = b"/a".to_vec();
        add_host_ldso_paths(&mut out, b"/b").unwrap();
        assert_eq!(out, b"/a:/host-rootfs/b");
    }

    #[test]
    fn it_refuses_what_does_not_fit() {
        let entry = [b"/".as_slice(), &b"a".repeat(ARG_MAX - 2)].concat();
        let mut out = Vec::new();
        assert_eq!(add_host_ldso_paths(&mut out, &entry), Err(-8));

        // The C check is >=: the longest entry that fits leaves one byte.
        let entry = [
            b"/".as_slice(),
            &b"a".repeat(ARG_MAX - 3 - HOST_ROOTFS.len()),
        ]
        .concat();
        let mut out = Vec::new();
        assert_eq!(add_host_ldso_paths(&mut out, &entry), Ok(()));
        assert_eq!(out.len(), ARG_MAX - 2);
        assert_eq!(add_host_ldso_paths(&mut out, b"x"), Err(-8));
    }

    fn env(entries: &[Option<&[u8]>]) -> StringArray {
        StringArray::new(
            entries
                .iter()
                .map(|entry| entry.map(<[u8]>::to_vec))
                .collect(),
        )
    }

    fn argv(entries: &[&[u8]]) -> StringArray {
        StringArray::new(entries.iter().map(|entry| Some(entry.to_vec())).collect())
    }

    #[test]
    fn passthru_moves_ld_variables_to_argv() {
        let tracee = Tracee::default();
        let mut envp = env(&[Some(b"PATH=/bin"), Some(b"LD_PRELOAD=libx.so")]);
        let mut args = argv(&[b"qemu", b"tail"]);
        assert_eq!(
            ldso_env_passthru(&tracee, &mut envp, &mut args, b"-E", b"-U", 1),
            0
        );
        // The final undefine is inserted before the passthru pair.
        assert_eq!(
            args.0,
            vec![
                Some(b"qemu".to_vec()),
                Some(b"-U".to_vec()),
                Some(b"LD_LIBRARY_PATH".to_vec()),
                Some(b"-E".to_vec()),
                Some(b"LD_PRELOAD=libx.so".to_vec()),
                Some(b"tail".to_vec()),
            ]
        );
        assert_eq!(envp.0[0], Some(b"PATH=/bin".to_vec()));
        assert_eq!(envp.0[1], Some(Vec::new()));
    }

    #[test]
    fn passthru_does_not_undefine_a_seen_library_path() {
        let tracee = Tracee::default();
        let mut envp = env(&[Some(b"LD_LIBRARY_PATH=/guest/lib")]);
        let mut args = argv(&[b"qemu", b"-cpu", b"x"]);
        assert_eq!(
            ldso_env_passthru(&tracee, &mut envp, &mut args, b"-E", b"-U", 0),
            0
        );
        assert_eq!(
            args.0,
            vec![
                Some(b"-E".to_vec()),
                Some(b"LD_LIBRARY_PATH=/guest/lib".to_vec()),
                Some(b"qemu".to_vec()),
                Some(b"-cpu".to_vec()),
                Some(b"x".to_vec()),
            ]
        );
    }

    #[test]
    fn passthru_restores_the_guest_library_path() {
        // Both are the whole variable, "LD_LIBRARY_PATH=...": the guest one
        // is saved from envp, the host one is forged by
        // rebuild_host_ldso_paths().
        let tracee = Tracee {
            host_ldso_paths: Some(b"LD_LIBRARY_PATH=/host/lib".to_vec()),
            guest_ldso_paths: Some(b"LD_LIBRARY_PATH=/guest/lib".to_vec()),
        };
        let mut envp = env(&[Some(b"LD_LIBRARY_PATH=/host/lib")]);
        let mut args = argv(&[b"qemu"]);
        assert_eq!(
            ldso_env_passthru(&tracee, &mut envp, &mut args, b"-E", b"-U", 0),
            0
        );
        assert_eq!(
            args.0,
            vec![
                Some(b"-E".to_vec()),
                Some(b"LD_LIBRARY_PATH=/guest/lib".to_vec()),
                Some(b"qemu".to_vec()),
            ]
        );
        assert_eq!(envp.0[0], Some(Vec::new()));
    }

    #[test]
    fn passthru_skips_null_and_non_ld_entries() {
        let tracee = Tracee::default();
        let mut envp = env(&[None, Some(b"HOME=/"), Some(b"LD_"), Some(b"LD_PRELOAD")]);
        let mut args = argv(&[b"qemu"]);
        assert_eq!(
            ldso_env_passthru(&tracee, &mut envp, &mut args, b"-E", b"-U", 0),
            0
        );
        assert_eq!(
            args.0,
            vec![
                Some(b"-U".to_vec()),
                Some(b"LD_LIBRARY_PATH".to_vec()),
                Some(b"qemu".to_vec()),
            ]
        );
        assert_eq!(envp.0[2], Some(b"LD_".to_vec()));
        assert_eq!(envp.0[3], Some(b"LD_PRELOAD".to_vec()));
    }

    fn read_xpaths(content: &[u8], offset: u64, init: Option<&[u8]>) -> (i32, Option<Vec<u8>>) {
        let mut reader = Cursor::new(content.to_vec());
        let mut xpaths = init.map(<[u8]>::to_vec);
        match add_xpaths(&mut reader, offset, &mut xpaths) {
            Ok(()) => (0, xpaths),
            Err(status) => (status, xpaths),
        }
    }

    #[test]
    fn xpaths_concatenate_with_colons() {
        assert_eq!(
            read_xpaths(b"a:b\0c:d\0", 0, None),
            (0, Some(b"a:b".to_vec()))
        );
        let mut reader = Cursor::new(b"a:b\0c:d\0".to_vec());
        let mut xpaths = None;
        add_xpaths(&mut reader, 0, &mut xpaths).unwrap();
        add_xpaths(&mut reader, 4, &mut xpaths).unwrap();
        assert_eq!(xpaths, Some(b"a:b:c:d".to_vec()));
    }

    #[test]
    fn xpaths_append_even_to_an_empty_xpaths() {
        // The C checks the pointer, not the string: an allocated empty
        // xpaths gets the separator too.
        assert_eq!(
            read_xpaths(b"a:b\0", 0, Some(b"")),
            (0, Some(b":a:b".to_vec()))
        );
        assert_eq!(
            read_xpaths(b"a:b\0", 0, Some(b"x:y")),
            (0, Some(b"x:y:a:b".to_vec()))
        );
        assert_eq!(read_xpaths(b"a:b\0", 0, None), (0, Some(b"a:b".to_vec())));
        // An empty list still adds the separator to a non-empty xpaths.
        assert_eq!(read_xpaths(b"\0", 0, Some(b"x")), (0, Some(b"x:".to_vec())));
    }

    #[test]
    fn xpaths_read_past_the_end_and_in_chunks() {
        assert_eq!(read_xpaths(b"a:b\0", 100, None), (0, Some(Vec::new())));
        let long = [b"a".repeat(2000), vec![0]].concat();
        assert_eq!(read_xpaths(&long, 0, None), (0, Some(b"a".repeat(2000))));
    }

    #[test]
    fn xpaths_seek_errors_are_errno() {
        let mut xpaths = None;
        // Cursor accepts any offset, so force the failure with a reader.
        struct NoSeek(Cursor<Vec<u8>>);
        impl Read for NoSeek {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                self.0.read(buf)
            }
        }
        impl Seek for NoSeek {
            fn seek(&mut self, _: SeekFrom) -> std::io::Result<u64> {
                Err(std::io::Error::from_raw_os_error(29)) // ESPIPE
            }
        }
        let mut no_seek = NoSeek(Cursor::new(Vec::new()));
        assert_eq!(add_xpaths(&mut no_seek, 0, &mut xpaths), Err(-29));
    }
}
