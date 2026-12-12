//! Port of `cli/note.c`: PRoot's diagnostics.
//!
//! ```text
//! <tool name> warning: <message>
//! <tool name> error: <message>: <strerror(errno)>
//! <tool name> info: <message>
//! ```
//!
//! `note()` writes to stderr and never fails; here the line is built by
//! [`Note::render`] and written by the caller (the C's `fprintf`/`perror`),
//! so the formatting is testable.

#![forbid(unsafe_code)]

/// `Severity`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Severity {
    /// `WARNING`.
    Warning,
    /// `ERROR`.
    Error,
    /// `INFO`.
    Info,
}

/// `Origin`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Origin {
    /// `USER`: the message ends with a newline.
    User,
    /// `SYSTEM`: the message is followed by `": "` and `strerror(errno)`.
    System,
    /// `INTERNAL`: like USER.
    Internal,
    /// `TALLOC`: the message is prefixed with `talloc: ` and ends without a
    /// newline (the talloc library prints the rest).
    Talloc,
}

/// One `note()` call: the arguments, plus the global state the C reads when
/// there is no tracee.
#[derive(Clone, Debug)]
pub struct Note<'a> {
    /// `severity`.
    pub severity: Severity,
    /// `origin`.
    pub origin: Origin,
    /// The formatted `message` (`vfprintf`).
    pub message: String,
    /// `tracee->verbose` or `global_verbose_level`.
    pub verbose_level: i32,
    /// `tracee->tool_name` or `global_tool_name`.
    pub tool_name: &'a str,
    /// `errno` for `Origin::System`.
    pub errno: i32,
}

impl<'a> Note<'a> {
    /// A note about a tracee-less message with `global_tool_name = ""`.
    pub fn new(severity: Severity, origin: Origin, message: impl Into<String>) -> Self {
        Note {
            severity,
            origin,
            message: message.into(),
            verbose_level: 0,
            tool_name: "",
            errno: 0,
        }
    }

    /// Whether `note()` would print anything: `verbose_level < 0` silences
    /// everything but errors.
    pub fn is_printed(&self) -> bool {
        !(self.verbose_level < 0 && self.severity != Severity::Error)
    }

    /// The text `note()` writes, or None when it returns early.
    ///
    /// For `Origin::System` the `strerror(self.errno)` part is left to the
    /// caller (it owns errno's description), rendered as `: ` plus `error`.
    pub fn render(&self, error: Option<&str>) -> Option<String> {
        if !self.is_printed() {
            return None;
        }

        let mut line = String::new();
        line.push_str(self.tool_name);
        line.push_str(match self.severity {
            Severity::Warning => " warning: ",
            Severity::Error => " error: ",
            Severity::Info => " info: ",
        });
        if self.origin == Origin::Talloc {
            line.push_str("talloc: ");
        }
        line.push_str(&self.message);

        match self.origin {
            Origin::System => {
                line.push_str(": ");
                line.push_str(error.unwrap_or(""));
                line.push('\n');
            }
            Origin::Talloc => {}
            Origin::Internal | Origin::User => line.push('\n'),
        }
        Some(line)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_like_the_c() {
        let warning = Note::new(Severity::Warning, Origin::User, "careful");
        assert_eq!(warning.render(None).unwrap(), " warning: careful\n");

        let mut error = Note::new(Severity::Error, Origin::System, "open(\"/x\")");
        error.tool_name = "proot";
        error.errno = 2;
        assert_eq!(
            error.render(Some("No such file or directory")).unwrap(),
            "proot error: open(\"/x\"): No such file or directory\n"
        );

        let info = Note::new(Severity::Info, Origin::Internal, "hmm");
        assert_eq!(info.render(None).unwrap(), " info: hmm\n");

        let mut talloc = Note::new(Severity::Error, Origin::Talloc, "out of memory");
        talloc.tool_name = "proot";
        assert_eq!(
            talloc.render(None).unwrap(),
            "proot error: talloc: out of memory"
        );
    }

    #[test]
    fn negative_verbosity_only_keeps_errors() {
        let mut note = Note::new(Severity::Info, Origin::User, "x");
        note.verbose_level = -1;
        assert_eq!(note.render(None), None);

        let mut note = Note::new(Severity::Warning, Origin::User, "x");
        note.verbose_level = -1;
        assert_eq!(note.render(None), None);

        let mut note = Note::new(Severity::Error, Origin::User, "x");
        note.verbose_level = -1;
        assert_eq!(note.render(None).unwrap(), " error: x\n");
    }
}
