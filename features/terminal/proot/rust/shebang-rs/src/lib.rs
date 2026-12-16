//! Port of `execve/shebang.c`: reading a script's `#!` line and expanding it
//! in argv, so `execve("./script", {"script.sh", NULL})` becomes
//! `execve("/bin/sh", {"/bin/sh", "-x", "./script", NULL})`.
//!
//! Ported: [`extract_shebang`] (the parsing) and [`expand_shebang`] (the
//! argv rewriting loop over [`ExecContext`]).
//!
//! Not ported: `translate_and_check_exec()` (it needs the path translation
//! machinery of a `Tracee`), `note()` and the `Tracee`'s talloc context: the
//! caller provides translated paths and errors instead.

use aoxp_rs::ArrayOfXPointers;

/// `PATH_MAX`, the size of proot's path buffers.
pub const PATH_MAX: usize = 4096;

/// `BINPRM_BUF_SIZE`: the kernel's limit on the `#!` line.
pub const BINPRM_BUF_SIZE: usize = 256;

/// `MAXSYMLINKS` (`sys/param.h`): how many shebangs are followed.
pub const MAXSYMLINKS: usize = 40;

/// The file operations of `extract_shebang()`: the C opens the host path and
/// reads it byte by byte.
pub trait ShebangFile {
    /// `open(host_path, O_RDONLY)`: a handle, or -errno.
    fn open(&mut self, host_path: &[u8]) -> Result<u64, i32>;

    /// `read(fd, buf, len)`: the number of bytes read (0 at EOF), or -errno.
    fn read(&mut self, fd: u64, buf: &mut [u8]) -> Result<usize, i32>;

    /// `close(fd)`.
    fn close(&mut self, fd: u64);
}

/// The shebang of a script.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shebang {
    /// The interpreter path, as written.
    pub user_path: Vec<u8>,
    /// The optional argument, empty if none.
    pub argument: Vec<u8>,
}

/// Port of `extract_shebang()`: the shebang of `host_path`, `Ok(None)` when
/// the file has none, or -errno.
///
/// On Linux the entire string following the interpreter name is passed as a
/// single argument to the interpreter (man 2 execve), spaces included.
pub fn extract_shebang(
    file: &mut dyn ShebangFile,
    host_path: &[u8],
) -> Result<Option<Shebang>, i32> {
    // Assumption: BINPRM_BUF_SIZE < PATH_MAX, both constants.

    let fd = file.open(host_path)?;
    let result = extract_shebang_from(file, fd);
    file.close(fd);
    result
}

fn extract_shebang_from(file: &mut dyn ShebangFile, fd: u64) -> Result<Option<Shebang>, i32> {
    let mut tmp2 = [0u8; 2];
    let status = file.read(fd, &mut tmp2)?;
    if status < 2 {
        return Ok(None); // EOF
    }

    // Check if it really is a script text.
    if tmp2 != *b"#!" {
        return Ok(None);
    }
    let mut current_length = 2;
    let mut user_path = [0u8; PATH_MAX];
    let mut argument = [0u8; BINPRM_BUF_SIZE];

    // Skip leading spaces.
    let mut tmp = 0u8;
    loop {
        let status = file.read(fd, std::slice::from_mut(&mut tmp))?;
        if status < 1 {
            return Err(-8); // -ENOEXEC
        }
        current_length += 1;
        if !(tmp == b' ' || tmp == b'\t') || current_length >= BINPRM_BUF_SIZE {
            break;
        }
    }

    // Slurp the interpreter path until the first space or end-of-line.
    let mut i = 0;
    while current_length < BINPRM_BUF_SIZE {
        match tmp {
            b' ' | b'\t' => {
                // Remove spaces in between the interpreter and the
                // hypothetical argument.
                user_path[i] = 0;
            }
            b'\n' | b'\r' => {
                // There is no argument.
                user_path[i] = 0;
                argument[0] = 0;
                return Ok(Some(finish(&user_path, &argument)));
            }
            _ => {
                // There is an argument if the previous character in
                // user_path[] is '\0'.
                if i > 1 && user_path[i - 1] == 0 {
                    return slurp_argument(
                        file,
                        fd,
                        tmp,
                        current_length,
                        &user_path,
                        &mut argument,
                    );
                }
                user_path[i] = tmp;
            }
        }

        current_length += 1;
        i += 1;
        let status = file.read(fd, std::slice::from_mut(&mut tmp))?;
        if status < 1 {
            // EOF
            user_path[i] = 0;
            argument[0] = 0;
            return Ok(Some(finish(&user_path, &argument)));
        }
    }

    // The interpreter path is too long, truncate it.
    user_path[i] = 0;
    argument[0] = 0;
    Ok(Some(finish(&user_path, &argument)))
}

/// The `argument:` label: slurp the argument until the end-of-line.
fn slurp_argument(
    file: &mut dyn ShebangFile,
    fd: u64,
    mut tmp: u8,
    mut current_length: usize,
    user_path: &[u8],
    argument: &mut [u8],
) -> Result<Option<Shebang>, i32> {
    let mut i = 0;
    while current_length < BINPRM_BUF_SIZE {
        match tmp {
            b'\n' | b'\r' => {
                argument[i] = 0;

                // Remove trailing spaces (the C starts at i - 1; at 0 it
                // would read out of bounds, the argument is then empty).
                if i > 0 {
                    i -= 1;
                    while i > 0 && (argument[i] == b' ' || argument[i] == b'\t') {
                        argument[i] = 0;
                        i -= 1;
                    }
                }

                return Ok(Some(finish(user_path, argument)));
            }
            _ => argument[i] = tmp,
        }

        current_length += 1;
        i += 1;
        let status = file.read(fd, std::slice::from_mut(&mut tmp))?;
        if status < 1 {
            // EOF
            argument[0] = 0;
            return Ok(Some(finish(user_path, argument)));
        }
    }

    // The argument is too long, truncate it.
    argument[i] = 0;
    Ok(Some(finish(user_path, argument)))
}

/// Builds the result from the C buffers, read as NUL-terminated strings.
fn finish(user_path: &[u8], argument: &[u8]) -> Shebang {
    let string = |buffer: &[u8]| {
        let length = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
        buffer[..length].to_vec()
    };
    Shebang {
        user_path: string(user_path),
        argument: string(argument),
    }
}

/// What `expand_shebang()` does to the tracee: translate a path and check it
/// is executable, a stand-in for `translate_and_check_exec()`.
pub trait ExecContext {
    /// Translate `user_path` (user -> host) into `host_path`, then check it
    /// is executable. Returns 0 or -errno.
    fn translate_and_check_exec(
        &mut self,
        host_path: &mut [u8],
        user_path: &[u8],
    ) -> Result<(), i32>;

    /// The file operations, for `extract_shebang()`.
    fn file(&mut self) -> &mut dyn ShebangFile;
}

/// The bytes of a C string buffer: up to its NUL.
fn c_str(buffer: &[u8]) -> &[u8] {
    &buffer[..buffer
        .iter()
        .position(|&byte| byte == 0)
        .unwrap_or(buffer.len())]
}

/// Port of `expand_shebang()`: expand in argv the shebang of `user_path`, if
/// any.
///
/// Returns 1 if a shebang was found and extracted, 0 otherwise, or -errno. On
/// success `host_path` and `user_path` hold the program to execute (host
/// side and as-is), and `argv` is updated.
pub fn expand_shebang(
    context: &mut dyn ExecContext,
    host_path: &mut [u8],
    user_path: &mut Vec<u8>,
    argv: &mut Option<ArrayOfXPointers>,
) -> Result<i32, i32> {
    let mut has_shebang = false;
    let mut i = 0;
    while i < MAXSYMLINKS {
        // Translate this path (user -> host), then check it is executable.
        context.translate_and_check_exec(host_path, user_path)?;

        // Remember the initial user path.
        let old_user_path = user_path.clone();

        // Extract into user_path and argument the shebang from host_path.
        // The C buffer is a C string: open(2) stops at its NUL.
        let shebang = extract_shebang(context.file(), c_str(host_path))?;
        let Some(shebang) = shebang else {
            break; // No more shebang.
        };
        has_shebang = true;
        *user_path = shebang.user_path.clone();

        // Translate new path (user -> host), then check it is executable.
        context.translate_and_check_exec(host_path, user_path)?;

        // Fetch argv[] only on demand.
        if argv.is_none() {
            return Err(-38); // the caller fetches it: see expand_shebang_with
        }

        let array = argv.as_mut().unwrap();
        // Assuming the shebang of "script" is "#!/bin/sh -x", a call to
        // execve("./script", {"script.sh", NULL}, ...) becomes
        // execve("/bin/sh", {"/bin/sh", "-x", "./script", NULL}, ...).
        if !shebang.argument.is_empty() {
            array.resize(0, 2 + isize::from(array.length() == 1))?;
            array.write_xpointee(0, user_path)?;
            array.write_xpointee(1, &shebang.argument)?;
            array.write_xpointee(2, &old_user_path)?;
        } else {
            array.resize(0, 1 + isize::from(array.length() == 1))?;
            array.write_xpointee(0, user_path)?;
            array.write_xpointee(1, &old_user_path)?;
        }

        i += 1;
    }

    if i == MAXSYMLINKS {
        return Err(-40); // -ELOOP
    }

    Ok(i32::from(has_shebang))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    /// In-memory files, the C's open()/read()/close().
    #[derive(Default)]
    struct Files {
        contents: HashMap<Vec<u8>, Vec<u8>>,
        /// Per open fd: the file content and the read offset.
        open: Vec<Option<(Vec<u8>, usize)>>,
    }

    impl Files {
        fn add(&mut self, path: &[u8], content: &[u8]) {
            self.contents.insert(path.to_vec(), content.to_vec());
        }
    }

    impl ShebangFile for Files {
        fn open(&mut self, host_path: &[u8]) -> Result<u64, i32> {
            let content = self.contents.get(host_path).ok_or(-2)?; // -ENOENT
            self.open.push(Some((content.clone(), 0)));
            Ok((self.open.len() - 1) as u64)
        }

        fn read(&mut self, fd: u64, buf: &mut [u8]) -> Result<usize, i32> {
            let (content, offset) = self.open[fd as usize].as_mut().ok_or(-9)?; // -EBADF
            let available = content.len() - *offset;
            let count = available.min(buf.len());
            buf[..count].copy_from_slice(&content[*offset..*offset + count]);
            *offset += count;
            Ok(count)
        }

        fn close(&mut self, fd: u64) {
            self.open[fd as usize] = None;
        }
    }

    fn extract(content: &[u8]) -> Result<Option<Shebang>, i32> {
        let mut files = Files::default();
        files.add(b"/host/script", content);
        extract_shebang(&mut files, b"/host/script")
    }

    #[test]
    fn a_plain_interpreter() {
        assert_eq!(
            extract(b"#!/bin/sh\necho hi\n"),
            Ok(Some(Shebang {
                user_path: b"/bin/sh".to_vec(),
                argument: b"".to_vec(),
            }))
        );
    }

    #[test]
    fn an_interpreter_with_an_argument() {
        assert_eq!(
            extract(b"#!/bin/sh -x\necho hi\n"),
            Ok(Some(Shebang {
                user_path: b"/bin/sh".to_vec(),
                argument: b"-x".to_vec(),
            }))
        );
    }

    #[test]
    fn the_argument_keeps_its_spaces_and_loses_trailing_ones() {
        assert_eq!(
            extract(b"#!/usr/bin/env python3  \r\n"),
            Ok(Some(Shebang {
                user_path: b"/usr/bin/env".to_vec(),
                argument: b"python3".to_vec(),
            }))
        );
        assert_eq!(
            extract(b"#!/bin/sh -e -x\n"),
            Ok(Some(Shebang {
                user_path: b"/bin/sh".to_vec(),
                argument: b"-e -x".to_vec(),
            }))
        );
    }

    #[test]
    fn leading_spaces_are_skipped() {
        assert_eq!(
            extract(b"#!   /bin/sh\n"),
            Ok(Some(Shebang {
                user_path: b"/bin/sh".to_vec(),
                argument: b"".to_vec(),
            }))
        );
    }

    #[test]
    fn spaces_between_interpreter_and_argument_are_removed() {
        assert_eq!(
            extract(b"#!/bin/sh   -x\n"),
            Ok(Some(Shebang {
                user_path: b"/bin/sh".to_vec(),
                argument: b"-x".to_vec(),
            }))
        );
    }

    #[test]
    fn no_shebang() {
        assert_eq!(extract(b"echo hi\n"), Ok(None));
        assert_eq!(extract(b"#"), Ok(None));
        assert_eq!(
            extract(b"#!/bin/sh"),
            Ok(Some(Shebang {
                user_path: b"/bin/sh".to_vec(),
                argument: b"".to_vec(),
            }))
        );
    }

    #[test]
    fn a_missing_file_is_enoent() {
        let mut files = Files::default();
        assert_eq!(extract_shebang(&mut files, b"/host/none"), Err(-2));
    }

    #[test]
    fn a_long_interpreter_path_is_truncated() {
        let mut content = b"#!".to_vec();
        content.extend(std::iter::repeat_n(b'a', BINPRM_BUF_SIZE + 10));
        content.push(b'\n');
        let shebang = extract(&content).unwrap().unwrap();
        assert_eq!(shebang.user_path.len(), BINPRM_BUF_SIZE - 3);
        assert_eq!(shebang.argument, b"");
    }

    /// The `ExecContext` of the app: translate to "/host" + path and write it
    /// into the caller's buffer, NUL-terminated, as the C's char[] is.
    struct Context {
        files: Files,
    }

    impl ExecContext for Context {
        fn translate_and_check_exec(
            &mut self,
            host_path: &mut [u8],
            user_path: &[u8],
        ) -> Result<(), i32> {
            // A rootfs join: "/host" is the root, the path is from it.
            let mut host = b"/host".to_vec();
            if !user_path.starts_with(b"/") {
                host.push(b'/');
            }
            host.extend_from_slice(user_path);
            host_path[..host.len()].copy_from_slice(&host);
            host_path[host.len()] = 0;
            Ok(())
        }

        fn file(&mut self) -> &mut dyn ShebangFile {
            &mut self.files
        }
    }

    /// The C's host_path is a PATH_MAX buffer: the bytes after the NUL are
    /// stale, and open(2) stops at the NUL.
    #[test]
    fn a_shebang_is_expanded_over_a_buffer_bigger_than_the_path() {
        use aoxp_rs::{StringPointee, XPointer};

        let mut files = Files::default();
        files.add(b"/host/script", b"#!/bin/sh -x\necho hi\n");
        files.add(b"/host/bin/sh", b"");
        let mut context = Context { files };

        let mut array = ArrayOfXPointers::new();
        array.xpointers.push(XPointer {
            remote: 0x1000,
            local: None,
        });
        array.xpointers.push(XPointer {
            remote: 0,
            local: None,
        });
        array.set_pointee(std::rc::Rc::new(StringPointee));
        let mut argv = Some(array);

        let mut host_path = vec![0u8; 4096];
        let mut user_path = b"script".to_vec();
        assert_eq!(
            expand_shebang(&mut context, &mut host_path, &mut user_path, &mut argv),
            Ok(1)
        );
        assert_eq!(user_path, b"/bin/sh");
        let argv = argv.unwrap();
        assert_eq!(argv.xpointers.len(), 4);
        assert_eq!(
            argv.xpointers[0].local.as_deref(),
            Some(b"/bin/sh\0".as_slice())
        );
        assert_eq!(argv.xpointers[1].local.as_deref(), Some(b"-x\0".as_slice()));
        assert_eq!(
            argv.xpointers[2].local.as_deref(),
            Some(b"script\0".as_slice())
        );
    }
}
