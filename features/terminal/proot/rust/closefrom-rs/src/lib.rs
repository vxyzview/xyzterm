//! Port of `talloc/closefrom.c`: `rep_closefrom()`, closing every file
//! descriptor from `lower` on.
//!
//! Ported: [`closefrom`], [`fds_to_close`] (the `/proc/self/fd` scan) and
//! [`fd_range`] (the `sysconf(_SC_OPEN_MAX)` fallback), over the [`CloseFrom`]
//! trait instead of `opendir`/`readdir`/`close`.

/// `INT_MAX`.
pub const INT_MAX: u64 = i32::MAX as u64;

/// `ULLONG_MAX`.
pub const ULLONG_MAX: u64 = u64::MAX;

/// The system calls `rep_closefrom()` makes.
pub trait CloseFrom {
    /// The names in `/proc/self/fd`, or -errno when it can't be opened.
    fn proc_self_fd_entries(&mut self) -> Result<Vec<String>, i32>;

    /// The file descriptor of the `/proc/self/fd` directory itself.
    fn proc_self_fd_dirfd(&mut self) -> Result<i32, i32>;

    /// `close(fd)`.
    fn close(&mut self, fd: i32);

    /// `sysconf(_SC_OPEN_MAX)`, or -1 when unknown.
    fn open_max(&mut self) -> i64;
}

/// `strtoull(name, &endptr, 10)` on a `/proc/self/fd` entry name, with the
/// C's `errno` set to EINVAL (an empty name) or ERANGE (an overflow).
pub fn parse_fd(name: &str) -> Option<u64> {
    // The C skips '.' and '..' with the EINVAL check: fd == 0 and no digits.
    if name.is_empty() {
        return None;
    }
    let digits_end = name
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(name.len());
    if digits_end == 0 {
        // "0" parses as 0, but ".", ".." and other names don't: only a
        // leading digit can start a number.
        return None;
    }
    if digits_end != name.len() {
        // *endptr != '\0'
        return None;
    }
    let value = name.parse::<u64>().ok()?;
    if value == ULLONG_MAX {
        // errno == ERANGE
        return None;
    }
    Some(value)
}

/// The collection loop of `closefrom_procfs()`: the fds of `entries`, in
/// order, that should be closed.
pub fn fds_to_close(entries: &[String], dir_fd: i32, lower: i32) -> Vec<i32> {
    let mut fds = Vec::new();
    for name in entries {
        let Some(fd) = parse_fd(name) else {
            continue;
        };
        if fd == dir_fd as u64 {
            continue;
        }
        if fd > INT_MAX {
            continue;
        }
        if fd < lower as u64 {
            continue;
        }
        fds.push(fd as i32);
    }
    fds
}

/// `closefrom_procfs()`: returns 0 on success, otherwise an errno.
pub fn closefrom_procfs(close: &mut dyn CloseFrom, lower: i32) -> i32 {
    let entries = match close.proc_self_fd_entries() {
        Ok(entries) => entries,
        Err(errno) => return -errno,
    };

    let dir_fd = match close.proc_self_fd_dirfd() {
        Ok(dir_fd) => dir_fd,
        Err(errno) => return -errno,
    };

    for fd in fds_to_close(&entries, dir_fd, lower) {
        close.close(fd);
    }

    0
}

/// The `for` loop of `closefrom_sysconf()`: the fds from `lower` up to
/// `max_files`, giving up past [`INT_MAX`] (the C's `fd` is a `long`).
pub fn fd_range(lower: i32, max_files: i64) -> impl Iterator<Item = i32> {
    (lower as i64..max_files.min(INT_MAX as i64)).map(|fd| fd as i32)
}

/// `closefrom_sysconf()`: always 0.
pub fn closefrom_sysconf(close: &mut dyn CloseFrom, lower: i32) -> i32 {
    let max_files = match close.open_max() {
        -1 => 65536,
        max_files => max_files,
    };

    for fd in fd_range(lower, max_files) {
        close.close(fd);
    }

    0
}

/// Port of `rep_closefrom()`: close every fd from `lower` on, through
/// `/proc/self/fd` when possible, else by brute force up to `_SC_OPEN_MAX`.
///
/// Note: the C's `closefrom_procfs()` returns positive errnos and
/// `rep_closefrom()` tests `ret == 0`; this port keeps the same shape.
pub fn closefrom(close: &mut dyn CloseFrom, lower: i32) -> i32 {
    let ret = closefrom_procfs(close, lower);
    if ret == 0 {
        return 0;
    }

    closefrom_sysconf(close, lower)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct FakeClose {
        entries: Option<Vec<String>>,
        dir_fd: Option<i32>,
        open_max: i64,
        closed: Vec<i32>,
    }

    impl CloseFrom for FakeClose {
        fn proc_self_fd_entries(&mut self) -> Result<Vec<String>, i32> {
            self.entries.clone().ok_or(13) // EACCES
        }

        fn proc_self_fd_dirfd(&mut self) -> Result<i32, i32> {
            self.dir_fd.ok_or(9) // EBADF
        }

        fn close(&mut self, fd: i32) {
            self.closed.push(fd);
        }

        fn open_max(&mut self) -> i64 {
            self.open_max
        }
    }

    fn entries(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| name.to_string()).collect()
    }

    #[test]
    fn parses_only_plain_numbers() {
        assert_eq!(parse_fd("0"), Some(0));
        assert_eq!(parse_fd("42"), Some(42));
        assert_eq!(parse_fd(""), None);
        assert_eq!(parse_fd("."), None);
        assert_eq!(parse_fd(".."), None);
        assert_eq!(parse_fd("12x"), None);
        assert_eq!(parse_fd("18446744073709551615"), None); // ULLONG_MAX
        assert_eq!(parse_fd("18446744073709551614"), Some(u64::MAX - 1));
    }

    #[test]
    fn filters_the_entries() {
        let entries = entries(&[".", "..", "0", "3", "7", "9"]);
        // dir fd 7, lower 3: only 3 and 9.
        assert_eq!(fds_to_close(&entries, 7, 3), vec![3, 9]);
    }

    #[test]
    fn closes_through_procfs() {
        let mut close = FakeClose {
            entries: Some(entries(&["0", "1", "2", "3", "4"])),
            dir_fd: Some(4),
            open_max: 10,
            closed: Vec::new(),
        };
        assert_eq!(closefrom(&mut close, 2), 0);
        assert_eq!(close.closed, vec![2, 3]);
    }

    #[test]
    fn falls_back_to_sysconf() {
        let mut close = FakeClose {
            entries: None,
            open_max: 6,
            ..FakeClose::default()
        };
        assert_eq!(closefrom(&mut close, 2), 0);
        assert_eq!(close.closed, vec![2, 3, 4, 5]);
    }

    #[test]
    fn an_unknown_open_max_uses_65536() {
        let mut close = FakeClose {
            entries: None,
            open_max: -1,
            ..FakeClose::default()
        };
        closefrom(&mut close, 65530);
        assert_eq!(close.closed, (65530..65536).collect::<Vec<i32>>());
    }

    #[test]
    fn a_missing_dirfd_still_falls_back() {
        let mut close = FakeClose {
            entries: Some(entries(&["1", "2"])),
            dir_fd: None,
            open_max: 3,
            ..FakeClose::default()
        };
        assert_eq!(closefrom(&mut close, 1), 0);
        assert_eq!(close.closed, vec![1, 2]);
    }
}
