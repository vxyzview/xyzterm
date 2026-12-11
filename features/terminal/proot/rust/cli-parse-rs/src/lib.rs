//! proot's command-line option matching (`parse_config()` in `cli/cli.c`), the
//! part that decides what each argument is: an option with no value, an option
//! whose value is coalesced (`-r/tmp`), a short option whose value is the next
//! argument (`-r /tmp`), the end of the options (the command), or an error.
//!
//! The handlers themselves (what `-r` does to the tracee) stay in C.

/// One alias of an option, as the C `Argument` table holds it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Argument {
    /// `-r` or `--rootfs`, as written.
    pub name: &'static str,
    /// The separator between the name and its value (`' '` or `'='`), or
    /// `'\0'` when the option takes no value.
    pub separator: char,
    /// Whether the option takes a value at all.
    pub takes_value: bool,
}

/// What `parse_config()` decided for one argument.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Match {
    /// The option takes no value: call its handler now.
    NoValue,
    /// The value is coalesced with the name (`-r/tmp`, `--rootfs=/tmp`); the
    /// handler gets the rest of the argument.
    Value(Argument),
    /// The option takes the next argument as its value (`-r /tmp`).
    NextArgument,
}

/// The errors the C code reports while matching, with its messages.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParseError {
    /// "option '%s' and its value must be separated by '%c'."
    Separator(Argument),
    /// "unknown option '%s'."
    Unknown,
    /// "missing value for option '%s'."
    MissingValue,
}

/// Match `arg` against the options, one option's aliases at a time in their
/// table order, as the C loops do. Returns the first alias that matches.
pub fn match_argument(arg: &str, options: &[&[Argument]]) -> Result<Match, ParseError> {
    for aliases in options {
        for &argument in *aliases {
            let length = argument.name.len();
            if !arg.starts_with(argument.name) {
                continue;
            }

            // Avoid ambiguities: the rest must be the separator.
            let rest = &arg[length..];
            if !rest.is_empty() && !rest.starts_with(argument.separator) {
                return Err(ParseError::Separator(argument));
            }

            // No option value.
            if !argument.takes_value {
                return Ok(Match::NoValue);
            }

            // Value coalesced with its option.
            if rest.starts_with(argument.separator) {
                return Ok(Match::Value(argument));
            }

            // Avoid ambiguities.
            if argument.separator != ' ' {
                return Err(ParseError::Separator(argument));
            }

            // Short option with a separated value.
            return Ok(Match::NextArgument);
        }
    }

    Err(ParseError::Unknown)
}

/// Parse C's `strtol(value, &end, 10)` the way `parse_integer_option()` uses
/// it: an error when strtol sets errno (out of range) or reads nothing.
pub fn parse_integer(value: &str) -> Option<i64> {
    // strtol skips leading white space, then an optional sign, then digits.
    let trimmed = value.trim_start_matches([' ', '\t', '\n', '\u{b}', '\u{c}', '\r']);
    let sign_len = usize::from(trimmed.starts_with(['+', '-']));
    let digit_count = trimmed[sign_len..]
        .chars()
        .take_while(char::is_ascii_digit)
        .count();
    if digit_count == 0 {
        return None; // end_ptr == value: nothing was read
    }
    let end = sign_len + digit_count;
    trimmed[..end].parse().ok() // Err is ERANGE
}

/// Port of `expand_front_variable()`: expand the environment variable in
/// front of `string`, if any, e.g. `$HOME` or `$HOME/.config`; anything else,
/// or a variable that is not set, is returned unchanged. `getenv` is the
/// caller's environment lookup (the C code reads the process environment).
pub fn expand_front_variable(string: &str, getenv: impl Fn(&str) -> Option<String>) -> String {
    if !string.starts_with('$') {
        return string.to_string();
    }

    let Some(suffix) = string.find('/') else {
        return getenv(&string[1..]).unwrap_or_else(|| string.to_string());
    };

    if suffix <= 1 {
        return string.to_string();
    }

    let Some(expanded) = getenv(&string[1..suffix]) else {
        return string.to_string();
    };

    format!("{expanded}{}", &string[suffix..])
}
