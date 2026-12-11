//! Port of `cli/note.c`: proot's notices on the standard error stream,
//! prefixed by the tool name and filtered by the verbose level.

use std::fmt::Write as _;

/// `Origin` (`cli/note.h`): where a notice comes from.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Origin {
    System,
    Internal,
    User,
    Talloc,
}

/// `Severity` (`cli/note.h`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Severity {
    Error,
    Warning,
    Info,
}

/// What `note()` reads from the tracee (or the globals when it is NULL).
#[derive(Clone, Copy, Debug, Default)]
pub struct NoteContext<'a> {
    /// `tracee->verbose`, or `global_verbose_level`.
    pub verbose_level: i32,
    /// `tracee->tool_name`, or `global_tool_name ?: ""`.
    pub tool_name: &'a str,
}

/// The globals of `note.c`: `global_verbose_level` and `global_tool_name`.
#[derive(Debug, Default)]
pub struct GlobalNote {
    pub verbose_level: i32,
    pub tool_name: Option<String>,
}

impl GlobalNote {
    /// The context a NULL tracee gives.
    pub fn context(&self) -> NoteContext<'_> {
        NoteContext {
            verbose_level: self.verbose_level,
            tool_name: self.tool_name.as_deref().unwrap_or(""),
        }
    }
}

/// Port of `note()`: format the notice as the C prints it, without the
/// `stderr` write itself.
///
/// Returns `None` when the C returns early: a negative verbose level
/// silences everything but errors.
///
/// `errno_text` is used for a [`Origin::System`] notice: the C calls
/// `perror(NULL)` there, which appends ": " and `strerror(errno)`.
pub fn note(
    context: NoteContext<'_>,
    severity: Severity,
    origin: Origin,
    message: &str,
    errno_text: Option<&str>,
) -> Option<String> {
    let NoteContext {
        verbose_level,
        tool_name,
    } = context;

    if verbose_level < 0 && severity != Severity::Error {
        return None;
    }

    let mut out = String::new();
    match severity {
        Severity::Warning => {
            let _ = write!(out, "{tool_name} warning: ");
        }
        Severity::Error => {
            let _ = write!(out, "{tool_name} error: ");
        }
        Severity::Info => {
            let _ = write!(out, "{tool_name} info: ");
        }
    }

    if origin == Origin::Talloc {
        out.push_str("talloc: ");
    }

    out.push_str(message);

    match origin {
        Origin::System => {
            out.push_str(": ");
            if let Some(text) = errno_text {
                out.push_str(text);
            }
        }
        Origin::Talloc => {}
        Origin::Internal | Origin::User => out.push('\n'),
    }

    Some(out)
}

/// The C `VERBOSE()` macro: an info notice when the level is reached.
pub fn verbose(context: NoteContext<'_>, level: i32, message: &str) -> Option<String> {
    if context.verbose_level >= level {
        note(context, Severity::Info, Origin::Internal, message, None)
    } else {
        None
    }
}

/// `strerror()` for the errno values proot notes, so a [`Origin::System`]
/// notice can be formatted without libc. Unknown values give "Unknown error".
pub fn strerror(errno: i32) -> &'static str {
    match errno {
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
        34 => "Numerical result out of range",
        36 => "File name too long",
        38 => "Function not implemented",
        39 => "Directory not empty",
        40 => "Too many levels of symbolic links",
        95 => "Operation not supported",
        110 => "Connection timed out",
        111 => "Connection refused",
        _ => "Unknown error",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn context(verbose_level: i32) -> NoteContext<'static> {
        NoteContext {
            verbose_level,
            tool_name: "proot",
        }
    }

    #[test]
    fn warning_is_prefixed() {
        assert_eq!(
            note(
                context(0),
                Severity::Warning,
                Origin::Internal,
                "oops",
                None
            )
            .as_deref(),
            Some("proot warning: oops\n")
        );
    }

    #[test]
    fn error_always_shows() {
        assert_eq!(
            note(context(-1), Severity::Error, Origin::Internal, "boom", None).as_deref(),
            Some("proot error: boom\n")
        );
    }

    #[test]
    fn negative_level_silences_info_and_warnings() {
        assert_eq!(
            note(
                context(-1),
                Severity::Warning,
                Origin::Internal,
                "oops",
                None
            ),
            None
        );
        assert_eq!(
            note(context(-1), Severity::Info, Origin::User, "fyi", None),
            None
        );
    }

    #[test]
    fn system_origin_appends_perror() {
        assert_eq!(
            note(
                context(0),
                Severity::Warning,
                Origin::System,
                "ptrace(POKEDATA)",
                Some(strerror(14)),
            )
            .as_deref(),
            Some("proot warning: ptrace(POKEDATA): Bad address")
        );
    }

    #[test]
    fn talloc_origin_has_no_trailing_newline() {
        assert_eq!(
            note(context(0), Severity::Error, Origin::Talloc, "leak", None).as_deref(),
            Some("proot error: talloc: leak")
        );
    }

    #[test]
    fn empty_tool_name_when_global_is_unset() {
        assert_eq!(GlobalNote::default().context().tool_name, "");
        let global = GlobalNote {
            verbose_level: 2,
            tool_name: Some("proot".to_string()),
        };
        assert_eq!(global.context().tool_name, "proot");
        assert_eq!(global.context().verbose_level, 2);
    }

    #[test]
    fn verbose_shows_at_or_above_the_level() {
        assert_eq!(verbose(context(1), 2, "trace"), None);
        assert_eq!(
            verbose(context(2), 2, "trace").as_deref(),
            Some("proot info: trace\n")
        );
    }

    #[test]
    fn common_errnos_are_known() {
        assert_eq!(strerror(2), "No such file or directory");
        assert_eq!(strerror(13), "Permission denied");
        assert_eq!(strerror(9999), "Unknown error");
    }
}
