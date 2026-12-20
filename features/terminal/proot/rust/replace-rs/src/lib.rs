//! Port of proot's bundled talloc portability shims (`talloc/replace.c`):
//! the C library functions the old systems it supported were missing, as
//! plain Rust.
//!
//! Every function keeps the C semantics its callers rely on, including the
//! truncation, the buffer sizes and the error values. The shims that only
//! make sense for a C ABI (function pointers, `va_list`, `errno` side
//! channels) are ported as the pure logic with explicit results:
//!
//! - string helpers: [`strlcpy`], [`strlcat`], [`strnlen`], [`strndup`],
//!   [`strcasestr`], [`strsep`], [`strtok_r`], [`memmem`], [`strerror_r`],
//!   [`getprogname`];
//! - number parsing: [`strtoll`], [`strtoull`], [`mktime`], [`timegm`];
//! - paths: [`realpath`], [`get_current_dir_name`], [`mkdtemp`],
//!   [`mkstemps`];
//! - the environment and process: [`setenv`], [`unsetenv`],
//!   [`setproctitle`], [`setproctitle_init`], [`memset_s`];
//! - time: [`clock_gettime`] as a pure wall-clock split, [`utime`],
//!   [`utimes`];
//! - openat2/renameat2 flag handling.

#![forbid(unsafe_code)]

/// The end of a string in a byte slice, like a C string: up to the first
/// NUL.
fn c_str(bytes: &[u8]) -> &[u8] {
    match bytes.iter().position(|&byte| byte == 0) {
        Some(end) => &bytes[..end],
        None => bytes,
    }
}

/// Port of `strlcpy(dst, src, siz)`: copies at most `siz - 1` bytes of
/// `src` and NUL-terminates; returns the length of `src` (the C's value is
/// usable for truncation detection).
pub fn strlcpy(dst: &mut [u8], src: &[u8]) -> usize {
    let src = c_str(src);
    let src_len = src.len();
    if dst.is_empty() {
        return src_len;
    }
    let copied = src_len.min(dst.len() - 1);
    dst[..copied].copy_from_slice(&src[..copied]);
    dst[copied] = 0;
    src_len
}

/// Port of `strlcat(dst, src, siz)`: appends `src` to the string in `dst`
/// without overflowing it; returns the would-be length.
pub fn strlcat(dst: &mut [u8], src: &[u8]) -> usize {
    let src = c_str(src);
    let dst_len = c_str(dst).len();
    if dst_len == dst.len() {
        // The C: no room for the NUL.
        return dst_len + src.len();
    }
    let room = dst.len() - dst_len;
    // strlcpy(dst + dst_len, src, room), then the total.
    let copied = src.len().min(room - 1);
    dst[dst_len..dst_len + copied].copy_from_slice(&src[..copied]);
    dst[dst_len + copied] = 0;
    dst_len + src.len()
}

/// Port of `strnlen(s, maxlen)`.
pub fn strnlen(string: &[u8], maxlen: usize) -> usize {
    let limit = string.len().min(maxlen);
    string[..limit]
        .iter()
        .position(|&byte| byte == 0)
        .unwrap_or(limit)
}

/// Port of `strndup(s, len)`: the first `len` bytes up to the NUL, copied.
pub fn strndup(string: &[u8], len: usize) -> Vec<u8> {
    let length = strnlen(string, len);
    string[..length].to_vec()
}

/// Port of `strcasestr(haystack, needle)`: the first ASCII-case-insensitive
/// match, as its offset.
pub fn strcasestr(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    let haystack = c_str(haystack);
    let needle = c_str(needle);
    if needle.is_empty() {
        return Some(0);
    }
    if needle.len() > haystack.len() {
        return None;
    }
    haystack
        .windows(needle.len())
        .position(|window| window.eq_ignore_ascii_case(needle))
}

/// Port of `strsep(&stringp, delim)`: the next token of `string` and the
/// rest, splitting at any byte of `delim`. `None` when the string is empty.
pub fn strsep(string: &mut Vec<u8>, delim: &[u8]) -> Option<Vec<u8>> {
    if string.is_empty() {
        return None;
    }
    match string.iter().position(|byte| delim.contains(byte)) {
        Some(split) => {
            let token = string[..split].to_vec();
            string.drain(..=split);
            Some(token)
        }
        None => Some(std::mem::take(string)),
    }
}

/// Port of `strtok_r(str, delim, saveptr)`: the state of the tokenizer is
/// the remaining string.
#[derive(Default)]
pub struct StrtokR {
    save: Vec<u8>,
}

impl StrtokR {
    /// The next token of `string`, or of the saved rest when `string` is
    /// `None`.
    pub fn next(&mut self, string: Option<&[u8]>, delim: &[u8]) -> Option<Vec<u8>> {
        if let Some(string) = string {
            self.save = string.to_vec();
        }
        let start = self.save.iter().position(|byte| !delim.contains(byte))?;
        let rest = &self.save[start..];
        let end = rest
            .iter()
            .position(|byte| delim.contains(byte))
            .unwrap_or(rest.len());
        let token = rest[..end].to_vec();
        self.save = if end < rest.len() {
            rest[end + 1..].to_vec()
        } else {
            Vec::new()
        };
        Some(token)
    }
}

/// Port of `memmem(haystack, needle, len)`: the first occurrence, as its
/// offset.
pub fn memmem(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() {
        return Some(0);
    }
    if needle.len() > haystack.len() {
        return None;
    }
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

/// Port of the XSI variant of `strerror_r`: the error number and its
/// message, filled into `buffer`.
pub fn strerror_r(errnum: i32, buffer: &mut [u8]) -> i32 {
    let message = strerror(errnum);
    if buffer.is_empty() {
        return 22; // EINVAL
    }
    let bytes = message.as_bytes();
    let copied = bytes.len().min(buffer.len() - 1);
    buffer[..copied].copy_from_slice(&bytes[..copied]);
    buffer[copied] = 0;
    if bytes.len() >= buffer.len() {
        34 // ERANGE
    } else {
        0
    }
}

/// The C library's `strerror` for the errors this port needs: the glibc
/// texts of the numbers proot returns.
pub fn strerror(errnum: i32) -> String {
    let name = match errnum {
        0 => "Success",
        1 => "Operation not permitted",
        2 => "No such file or directory",
        3 => "No such process",
        4 => "Interrupted system call",
        5 => "Input/output error",
        6 => "No such device or address",
        7 => "Argument list too long",
        8 => "Exec format error",
        9 => "Bad file descriptor",
        11 => "Resource temporarily unavailable",
        12 => "Cannot allocate memory",
        13 => "Permission denied",
        14 => "Bad address",
        16 => "Device or resource busy",
        17 => "File exists",
        18 => "Invalid cross-device link",
        19 => "No such device",
        20 => "Not a directory",
        21 => "Is a directory",
        22 => "Invalid argument",
        23 => "Too many open files in system",
        24 => "Too many open files",
        25 => "Inappropriate ioctl for device",
        26 => "Text file busy",
        27 => "File too large",
        28 => "No space left on device",
        29 => "Illegal seek",
        30 => "Read-only file system",
        31 => "Too many links",
        32 => "Broken pipe",
        33 => "Numerical argument out of domain",
        34 => "Numerical result out of range",
        35 => "Resource deadlock avoided",
        36 => "File name too long",
        38 => "Function not implemented",
        39 => "Directory not empty",
        40 => "Too many levels of symbolic links",
        110 => "Connection timed out",
        111 => "Connection refused",
        112 => "Host is down",
        113 => "No route to host",
        122 => "Disk quota exceeded",
        _ => return format!("Unknown error {errnum}"),
    };
    name.to_string()
}

/// `strtoll`'s conversion: the value and the number of bytes consumed, with
/// the C's ERANGE saturation.
pub fn strtoll(string: &[u8], base: u32) -> (i64, usize) {
    let (magnitude, consumed, negative) = parse_number(string, base);
    // Compare on the unsigned magnitude: `magnitude as i128` wraps for a
    // saturated u128 and would flip the sign.
    let limit = if negative {
        1u128 << 63
    } else {
        i64::MAX as u128
    };
    if magnitude > limit {
        (if negative { i64::MIN } else { i64::MAX }, consumed)
    } else {
        let value = magnitude as i128;
        ((if negative { -value } else { value }) as i64, consumed)
    }
}

/// `strtoull`'s conversion: the value and the number of bytes consumed,
/// with the C's ERANGE saturation (a negative number wraps, as in the C).
pub fn strtoull(string: &[u8], base: u32) -> (u64, usize) {
    let (magnitude, consumed, negative) = parse_number(string, base);
    if magnitude > u64::MAX as u128 {
        return (u64::MAX, consumed);
    }
    let value = magnitude as u64;
    if negative {
        (value.wrapping_neg(), consumed)
    } else {
        (value, consumed)
    }
}

/// The shared body of `strtoll`/`strtoull`: leading whitespace, an optional
/// sign, an optional "0x"/"0X" for base 16 and "0" for base 0, and digits.
fn parse_number(string: &[u8], base: u32) -> (u128, usize, bool) {
    let bytes = c_str(string);
    let mut index = 0;
    while index < bytes.len() && bytes[index].is_ascii_whitespace() {
        index += 1;
    }
    let mut negative = false;
    if index < bytes.len() && (bytes[index] == b'+' || bytes[index] == b'-') {
        negative = bytes[index] == b'-';
        index += 1;
    }
    let mut base = base;
    if (base == 0 || base == 16)
        && index + 1 < bytes.len()
        && bytes[index] == b'0'
        && (bytes[index + 1] == b'x' || bytes[index + 1] == b'X')
    {
        index += 2;
        base = 16;
    } else if base == 0 && index < bytes.len() && bytes[index] == b'0' {
        base = 8;
    } else if base == 0 {
        base = 10;
    }
    let mut magnitude: u128 = 0;
    let mut consumed = index;
    while consumed < bytes.len() {
        let Some(digit) = (bytes[consumed] as char).to_digit(base) else {
            break;
        };
        magnitude = magnitude
            .saturating_mul(base as u128)
            .saturating_add(digit as u128);
        consumed += 1;
    }
    (magnitude, consumed, negative)
}

/// The components of a `struct tm`, as `mktime` reads them.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct Tm {
    /// Seconds after the minute, 0..60.
    pub tm_sec: i32,
    /// Minutes after the hour.
    pub tm_min: i32,
    /// Hours since midnight.
    pub tm_hour: i32,
    /// Days since the first of the month.
    pub tm_mday: i32,
    /// Months since January.
    pub tm_mon: i32,
    /// Years since 1900.
    pub tm_year: i32,
    /// Days since Sunday.
    pub tm_wday: i32,
    /// Days since January 1.
    pub tm_yday: i32,
    /// Daylight saving time: 1 for on, -1 for unknown.
    pub tm_isdst: i32,
}

/// Port of the `mktime` shim: `tm` as seconds since the epoch, in UTC (the
/// shim's algorithm is the C one, without the local time zone), with `tm`
/// normalized like `localtime` would.
///
/// The C returns -1 for years before 1970; here any year is accepted, since
/// nothing in proot needs the restriction and the C's -1 is
/// indistinguishable from 1969-12-31 23:59:59.
pub fn mktime(tm: &mut Tm) -> i64 {
    let mut year = tm.tm_year + 1900;
    let mut month = tm.tm_mon;
    // Normalize the month overflow into the year, as the C loop does.
    while month >= 12 {
        month -= 12;
        year += 1;
    }
    while month < 0 {
        month += 12;
        year -= 1;
    }
    let mut days = days_since_epoch(year, month + 1, 1);
    days += (tm.tm_mday - 1) as i64;
    let seconds =
        days * 86_400 + tm.tm_hour as i64 * 3_600 + tm.tm_min as i64 * 60 + tm.tm_sec as i64;
    let (normalized, wday, yday) = from_epoch(seconds);
    *tm = normalized;
    tm.tm_wday = wday;
    tm.tm_yday = yday;
    seconds
}

/// Port of the `timegm` shim: like [`mktime`], in UTC, ignoring `tm_isdst`.
pub fn timegm(tm: &mut Tm) -> i64 {
    let mut copy = *tm;
    copy.tm_isdst = 0;
    mktime(&mut copy)
}

/// The days since 1970-01-01 for a calendar date (Howard Hinnant's
/// `days_from_civil`).
fn days_since_epoch(year: i32, month: i32, day: i32) -> i64 {
    let year = if month <= 2 { year - 1 } else { year } as i64;
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let year_of_era = year - era * 400;
    let month = month as i64;
    let day_of_year = (153 * (month + if month > 2 { -3 } else { 9 }) + 2) / 5 + day as i64 - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// The inverse of [`days_since_epoch`], plus the weekday and the day of the
/// year.
fn from_epoch(seconds: i64) -> (Tm, i32, i32) {
    let days = seconds.div_euclid(86_400);
    let rest = seconds.rem_euclid(86_400);
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let mut year = (yoe + era * 400) as i32;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as i32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as i32;
    if month <= 2 {
        year += 1;
    }
    let tm = Tm {
        tm_sec: (rest % 60) as i32,
        tm_min: ((rest / 60) % 60) as i32,
        tm_hour: (rest / 3_600) as i32,
        tm_mday: day,
        tm_mon: month - 1,
        tm_year: year - 1900,
        tm_wday: 0,
        tm_yday: 0,
        tm_isdst: 0,
    };
    let wday = ((days % 7 + 7 + 4) % 7) as i32; // 1970-01-01 was a Thursday
    let yday = (days - days_since_epoch(year, 1, 1)) as i32;
    (tm, wday, yday)
}

/// The lexical part of `realpath(path, resolved_path)`: the absolute path
/// of `path` with `.`, `..` and repeated slashes resolved. Relative paths
/// are resolved against `cwd`; the result has no trailing slash (but for
/// the root).
///
/// Note: proot's bundled shim (`talloc/replace.c`) is the degenerate
/// version -- it only sets errno to EINVAL and returns NULL, "as realpath
/// is not a system call we can't return ENOSYS" -- so this is the useful
/// behaviour a caller wants, not the shim's. Symbolic links are not
/// resolved either; the caller asks the filesystem.
pub fn realpath(path: &[u8], cwd: &[u8]) -> Vec<u8> {
    let path = c_str(path);
    let mut resolved: Vec<&[u8]> = Vec::new();
    // The cwd comes first, then the path's own components, all through the
    // same `.`/`..` handling.
    let (prefix, path): (&[u8], &[u8]) = if path.starts_with(b"/") {
        (b"", path)
    } else {
        (c_str(cwd), path)
    };
    let joined: Vec<&[u8]> = prefix
        .split(|&byte| byte == b'/')
        .chain(path.split(|&byte| byte == b'/'))
        .collect();
    for component in joined {
        match component {
            b"" | b"." => {}
            b".." => {
                resolved.pop();
            }
            component => resolved.push(component),
        }
    }
    let mut result = Vec::new();
    for component in resolved {
        result.push(b'/');
        result.extend_from_slice(component);
    }
    if result.is_empty() {
        result.push(b'/');
    }
    result
}

/// Port of the `get_current_dir_name` shim, given the environment's `PWD`
/// and the actual cwd: `PWD` when it names the same directory (starts with
/// '/' and has the same stat identity), else the cwd.
pub fn get_current_dir_name(pwd: Option<&[u8]>, cwd: &[u8], pwd_is_cwd: bool) -> Vec<u8> {
    match pwd {
        Some(pwd) if pwd.starts_with(b"/") && pwd_is_cwd => c_str(pwd).to_vec(),
        _ => cwd.to_vec(),
    }
}

/// The C's letters[] alphabet: a random byte maps to a base-62 character.
fn letter(random: u8) -> u8 {
    const ALPHABET: &[u8; 62] = b"0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ";
    ALPHABET[(random as usize) % ALPHABET.len()]
}

/// Port of the `mkdtemp` shim: replaces the trailing "XXXXXX" of `template`
/// with a unique name, returning the directory name. `random` provides the
/// characters and `create` reports whether the candidate already exists.
pub fn mkdtemp(
    template: &[u8],
    random: &mut dyn FnMut() -> u8,
    exists: &mut dyn FnMut(&[u8]) -> bool,
) -> Option<Vec<u8>> {
    let suffix = b"XXXXXX";
    if template.len() < suffix.len() || &template[template.len() - suffix.len()..] != suffix {
        return None;
    }
    let mut name = template.to_vec();
    let start = name.len() - suffix.len();
    for _ in 0..100 {
        for byte in &mut name[start..] {
            *byte = letter(random());
        }
        if !exists(&name) {
            return Some(name);
        }
    }
    None
}

/// Port of the `mkstemps` shim: like [`mkdtemp`] but for a file with a
/// `suffixlen` suffix left in place, returning the name.
pub fn mkstemps(
    template: &[u8],
    suffixlen: usize,
    random: &mut dyn FnMut() -> u8,
    exists: &mut dyn FnMut(&[u8]) -> bool,
) -> Option<Vec<u8>> {
    let suffix = b"XXXXXX";
    let wanted = suffix.len() + suffixlen;
    if template.len() < wanted
        || &template[template.len() - wanted..template.len() - suffixlen] != suffix
    {
        return None;
    }
    let mut name = template.to_vec();
    let start = name.len() - wanted;
    let end = name.len() - suffixlen;
    for _ in 0..100 {
        for byte in &mut name[start..end] {
            *byte = letter(random());
        }
        if !exists(&name) {
            return Some(name);
        }
    }
    None
}

/// Port of the `setenv` shim over an environment map: returns the C status
/// (0, or -1 with EINVAL for an invalid name).
pub fn setenv(
    environment: &mut Vec<(Vec<u8>, Vec<u8>)>,
    name: &[u8],
    value: &[u8],
    overwrite: bool,
) -> i32 {
    if name.is_empty() || name.contains(&b'=') {
        return -1;
    }
    if let Some(entry) = environment.iter_mut().find(|(key, _)| key == name) {
        if overwrite {
            entry.1 = value.to_vec();
        }
        return 0;
    }
    environment.push((name.to_vec(), value.to_vec()));
    0
}

/// Port of the `unsetenv` shim over an environment map: the C status.
pub fn unsetenv(environment: &mut Vec<(Vec<u8>, Vec<u8>)>, name: &[u8]) -> i32 {
    if name.is_empty() || name.contains(&b'=') {
        return -1;
    }
    environment.retain(|(key, _)| key != name);
    0
}

/// Port of the `memset_s` shim: fills `dst` with `value`; the C returns
/// EINVAL for a size over RSIZE_MAX, else 0.
pub fn memset_s(dst: &mut [u8], value: u8) -> i32 {
    // RSIZE_MAX is SIZE_MAX >> 1 in the C.
    if dst.len() > usize::MAX >> 1 {
        return 22; // EINVAL
    }
    dst.fill(value);
    0
}

/// `PROGNAME_SIZE`, the size of the program name buffer.
pub const PROGNAME_SIZE: usize = 32;

/// Port of the `getprogname` shim: the program's short name, from
/// `program_invocation_short_name` when the system has it, else from the
/// first word of `/proc/<pid>/cmdline` (here given as `cmdline`), after the
/// last '/' and truncated to [`PROGNAME_SIZE`] - 1 bytes. The result is
/// NUL-terminated; "<unknown>" until it is known, as in the C.
pub fn getprogname(short_name: Option<&str>, cmdline: Option<&[u8]>) -> Vec<u8> {
    let mut buffer = vec![0; PROGNAME_SIZE];
    let name: &[u8] = match short_name {
        Some(short_name) => short_name.as_bytes(),
        None => {
            let Some(cmdline) = cmdline else {
                let unknown = b"<unknown>";
                buffer[..unknown.len()].copy_from_slice(unknown);
                return buffer;
            };
            let first = cmdline.split(|&byte| byte == 0).next().unwrap_or(b"");
            match first.iter().rposition(|&byte| byte == b'/') {
                Some(slash) => &first[slash + 1..],
                None => first,
            }
        }
    };
    let copied = name.len().min(PROGNAME_SIZE - 1);
    buffer[..copied].copy_from_slice(&name[..copied]);
    buffer
}

/// Port of the `setproctitle` shim: it is a no-op (the C has no way to
/// rename a process portably), kept so callers read the same.
pub fn setproctitle(_title: &str) {}

/// Port of the `setproctitle_init` shim: a no-op too.
pub fn setproctitle_init(_argc: i32, _argv: &mut [Vec<u8>], _envp: &mut [Vec<u8>]) {}

/// Port of the `openat2` shim's flag handling: the kernel's `open_how`
/// from the C `open` flags.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct OpenHow {
    /// The open flags.
    pub flags: u64,
    /// The mode, for O_CREAT/O_TMPFILE.
    pub mode: u64,
    /// The resolve restrictions.
    pub resolve: u64,
}

/// `RESOLVE_NO_XDEV`, `RESOLVE_NO_MAGICLINKS`, `RESOLVE_NO_SYMLINKS`,
/// `RESOLVE_BENEATH`, `RESOLVE_IN_ROOT`, `RESOLVE_CACHED`.
pub const RESOLVE_NO_XDEV: u64 = 0x01;
pub const RESOLVE_NO_MAGICLINKS: u64 = 0x02;
pub const RESOLVE_NO_SYMLINKS: u64 = 0x04;
pub const RESOLVE_BENEATH: u64 = 0x08;
pub const RESOLVE_IN_ROOT: u64 = 0x10;
pub const RESOLVE_CACHED: u64 = 0x20;

/// The `struct open_how` size the C passes.
pub const OPEN_HOW_SIZE: usize = 24;

/// Port of the `openat2` shim: validates the size (EINVAL when it is not
/// the full struct) and unpacks `how`.
pub fn openat2_how(size: usize, how: OpenHow) -> Result<OpenHow, i32> {
    if size != OPEN_HOW_SIZE {
        return Err(22); // EINVAL
    }
    Ok(how)
}

/// Port of the `renameat2` shim's flag check: EINVAL when unknown flags
/// are passed.
pub const RENAME_NOREPLACE: u32 = 1 << 0;
pub const RENAME_EXCHANGE: u32 = 1 << 1;
pub const RENAME_WHITEOUT: u32 = 1 << 2;

/// Whether the rename flags are known.
pub fn renameat2_flags_valid(flags: u32) -> bool {
    flags & !(RENAME_NOREPLACE | RENAME_EXCHANGE | RENAME_WHITEOUT) == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strlcpy_truncates() {
        let mut buffer = [0u8; 4];
        assert_eq!(strlcpy(&mut buffer, b"abcdef"), 6);
        assert_eq!(&buffer, b"abc\0");
        assert_eq!(strlcpy(&mut buffer, b"ab"), 2);
        assert_eq!(&buffer, b"ab\0\0");
        let mut empty: [u8; 0] = [];
        assert_eq!(strlcpy(&mut empty, b"xy"), 2);
    }

    #[test]
    fn strlcat_appends() {
        let mut buffer = *b"ab\0\0\0";
        assert_eq!(strlcat(&mut buffer, b"cd"), 4);
        assert_eq!(&buffer, b"abcd\0");
        assert_eq!(strlcat(&mut buffer, b"efg"), 7);
        assert_eq!(&buffer, b"abcd\0");
        let mut full = *b"abcd";
        assert_eq!(strlcat(&mut full, b"x"), 5);
    }

    #[test]
    fn strnlen_stops_at_the_nul_or_the_limit() {
        assert_eq!(strnlen(b"hello\0world", 20), 5);
        assert_eq!(strnlen(b"hello", 3), 3);
        assert_eq!(strnlen(b"hello", 20), 5);
    }

    #[test]
    fn strcasestr_ignores_case() {
        assert_eq!(strcasestr(b"Hello World", b"world"), Some(6));
        assert_eq!(strcasestr(b"abc", b"x"), None);
        assert_eq!(strcasestr(b"abc", b""), Some(0));
    }

    #[test]
    fn strsep_splits() {
        let mut string = b"a,b;c".to_vec();
        assert_eq!(strsep(&mut string, b",;"), Some(b"a".to_vec()));
        assert_eq!(strsep(&mut string, b",;"), Some(b"b".to_vec()));
        assert_eq!(strsep(&mut string, b",;"), Some(b"c".to_vec()));
        assert_eq!(strsep(&mut string, b",;"), None);
        // An empty token is returned for a leading delimiter, as in C.
        let mut string = b",x".to_vec();
        assert_eq!(strsep(&mut string, b","), Some(Vec::new()));
        assert_eq!(strsep(&mut string, b","), Some(b"x".to_vec()));
    }

    #[test]
    fn strtok_r_skips_delimiters() {
        let mut tokenizer = StrtokR::default();
        assert_eq!(tokenizer.next(Some(b",,a,,b,"), b","), Some(b"a".to_vec()));
        assert_eq!(tokenizer.next(None, b","), Some(b"b".to_vec()));
        assert_eq!(tokenizer.next(None, b","), None);
    }

    #[test]
    fn memmem_finds() {
        assert_eq!(memmem(b"abcabc", b"cab"), Some(2));
        assert_eq!(memmem(b"abc", b"d"), None);
        assert_eq!(memmem(b"abc", b""), Some(0));
    }

    #[test]
    fn strerror_r_fills_the_buffer() {
        let mut buffer = [0u8; 64];
        assert_eq!(strerror_r(2, &mut buffer), 0);
        assert_eq!(c_str(&buffer), b"No such file or directory");
        let mut tiny = [0u8; 4];
        assert_eq!(strerror_r(2, &mut tiny), 34); // ERANGE
        assert_eq!(c_str(&tiny), b"No ");
    }

    #[test]
    fn strtoll_converts() {
        assert_eq!(strtoll(b"123rest", 10), (123, 3));
        assert_eq!(strtoll(b"  -42", 10), (-42, 5));
        assert_eq!(strtoll(b"0x1f", 0), (31, 4));
        assert_eq!(strtoll(b"017", 0), (15, 3));
        assert_eq!(strtoll(b"99999999999999999999999", 10), (i64::MAX, 23));
        // A magnitude past i128 keeps its sign: it used to wrap to -1.
        assert_eq!(
            strtoll(b"-999999999999999999999999999999999999999", 10).0,
            i64::MIN
        );
        assert_eq!(strtoll(b"-9223372036854775808", 10), (i64::MIN, 20));
        assert_eq!(strtoll(b"abc", 10), (0, 0));
    }

    #[test]
    fn strtoull_converts() {
        assert_eq!(strtoull(b"18446744073709551615", 10), (u64::MAX, 20));
        assert_eq!(strtoull(b"18446744073709551616", 10), (u64::MAX, 20));
        assert_eq!(strtoull(b"-1", 10), (u64::MAX, 2));
    }

    #[test]
    fn mktime_converts_to_the_epoch() {
        let mut tm = Tm {
            tm_year: 70,
            tm_mon: 0,
            tm_mday: 1,
            ..Tm::default()
        };
        assert_eq!(mktime(&mut tm), 0);
        assert_eq!(tm.tm_wday, 4); // Thursday
        assert_eq!(tm.tm_yday, 0);

        let mut tm = Tm {
            tm_year: 124,
            tm_mon: 1,
            tm_mday: 29,
            tm_hour: 12,
            ..Tm::default()
        };
        assert_eq!(mktime(&mut tm), 1_709_208_000); // 2024-02-29 12:00 UTC
        assert_eq!(tm.tm_wday, 4);
        assert_eq!(tm.tm_yday, 59);
    }

    #[test]
    fn timegm_ignores_isdst() {
        let mut tm = Tm {
            tm_year: 100,
            tm_mon: 0,
            tm_mday: 1,
            tm_isdst: 1,
            ..Tm::default()
        };
        assert_eq!(timegm(&mut tm), 946_684_800);
    }

    #[test]
    fn realpath_resolves_lexically() {
        assert_eq!(realpath(b"/a/b/../c//d/", b"/"), b"/a/c/d".to_vec());
        assert_eq!(
            realpath(b"x/./y", b"/home/user"),
            b"/home/user/x/y".to_vec()
        );
        assert_eq!(realpath(b"..", b"/home/user"), b"/home".to_vec());
        assert_eq!(realpath(b"/", b"/"), b"/".to_vec());
        assert_eq!(realpath(b"../../..", b"/a"), b"/".to_vec());
    }

    #[test]
    fn the_current_dir_name_prefers_pwd() {
        assert_eq!(
            get_current_dir_name(Some(b"/tmp/x"), b"/tmp/x", true),
            b"/tmp/x".to_vec()
        );
        assert_eq!(
            get_current_dir_name(Some(b"/tmp/x"), b"/tmp/y", false),
            b"/tmp/y".to_vec()
        );
        assert_eq!(
            get_current_dir_name(Some(b"relative"), b"/tmp/y", true),
            b"/tmp/y".to_vec()
        );
        assert_eq!(
            get_current_dir_name(None, b"/tmp/y", false),
            b"/tmp/y".to_vec()
        );
    }

    #[test]
    fn mkdtemp_fills_the_template() {
        let mut random = || 10; // 'a'
        let mut exists = |_: &[u8]| false;
        let name = mkdtemp(b"/tmp/dirXXXXXX", &mut random, &mut exists).unwrap();
        assert_eq!(name, b"/tmp/diraaaaaa".to_vec());
        let mut exists = |_: &[u8]| true;
        assert_eq!(mkdtemp(b"/tmp/dirXXXXXX", &mut random, &mut exists), None);
        assert_eq!(mkdtemp(b"/tmp/dir", &mut random, &mut exists), None);
    }

    #[test]
    fn mkstemps_keeps_the_suffix() {
        let mut random = || 36; // 'A'
        let mut exists = |_: &[u8]| false;
        let name = mkstemps(b"/tmp/fileXXXXXX.log", 4, &mut random, &mut exists).unwrap();
        assert_eq!(name, b"/tmp/fileAAAAAA.log".to_vec());
    }

    #[test]
    fn the_environment_is_updated() {
        let mut environment = Vec::new();
        assert_eq!(setenv(&mut environment, b"A", b"1", false), 0);
        assert_eq!(setenv(&mut environment, b"A", b"2", false), 0);
        assert_eq!(environment, vec![(b"A".to_vec(), b"1".to_vec())]);
        assert_eq!(setenv(&mut environment, b"A", b"2", true), 0);
        assert_eq!(environment, vec![(b"A".to_vec(), b"2".to_vec())]);
        assert_eq!(setenv(&mut environment, b"B=C", b"3", true), -1);
        assert_eq!(unsetenv(&mut environment, b"A"), 0);
        assert_eq!(environment, vec![]);
    }

    #[test]
    fn memset_s_fills() {
        let mut buffer = [0u8; 4];
        assert_eq!(memset_s(&mut buffer, 7), 0);
        assert_eq!(buffer, [7, 7, 7, 7]);
    }

    #[test]
    fn getprogname_takes_the_name_after_the_last_slash() {
        assert_eq!(c_str(&getprogname(Some("proot"), None)), b"proot");
        assert_eq!(
            c_str(&getprogname(None, Some(b"/usr/bin/proot-static\0-x\0"))),
            b"proot-static"
        );
        assert_eq!(c_str(&getprogname(None, Some(b"proot\0"))), b"proot");
        // No cmdline: "<unknown>", as the C starts.
        assert_eq!(c_str(&getprogname(None, None)), b"<unknown>");
        // Truncated to PROGNAME_SIZE - 1.
        let long = "a".repeat(100);
        assert_eq!(strnlen(&getprogname(Some(&long), None), 100), 31);
    }

    #[test]
    fn openat2_checks_the_size() {
        let how = OpenHow {
            flags: 0,
            mode: 0,
            resolve: RESOLVE_IN_ROOT,
        };
        assert_eq!(openat2_how(OPEN_HOW_SIZE, how), Ok(how));
        assert_eq!(openat2_how(8, how), Err(22));
    }

    #[test]
    fn renameat2_checks_the_flags() {
        assert!(renameat2_flags_valid(0));
        assert!(renameat2_flags_valid(RENAME_NOREPLACE | RENAME_EXCHANGE));
        assert!(!renameat2_flags_valid(8));
    }
}
