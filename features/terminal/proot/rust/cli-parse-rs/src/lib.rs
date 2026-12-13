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

impl ParseError {
    /// The C message of `print_error_separator()` and of the unknown/missing
    /// option errors, without the `note()` prefix.
    pub fn message(&self, arg: &str) -> String {
        match self {
            ParseError::Separator(argument) => format!(
                "option '{}' and its value must be separated by '{}'.",
                argument.name, argument.separator
            ),
            ParseError::Unknown => format!("unknown option '{arg}'."),
            ParseError::MissingValue => format!("missing value for option '{arg}'."),
        }
    }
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
            if !rest.is_empty() && rest.starts_with(argument.separator) {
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

/// The C's `known_option:` outcome for one argument: the handler call the
/// main loop of `parse_config()` does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// The option takes no value: `handler(tracee, cli, NULL)`, at `index`.
    NoValue { index: usize },
    /// The value is coalesced with the option: `handler(tracee, cli,
    /// &arg[length + 1])`, at `index`.
    Coalesced { arg: Argument, index: usize },
    /// A short option: `handler = option->handler`, and the next argument is
    /// its value (`handler(tracee, cli, arg)` on the next iteration).
    Separated { arg: Argument, index: usize },
    /// The value of the previous `Separated` option, at `index`.
    SeparatedValue { arg: Argument, index: usize },
    /// The first argument that is not an option: `argc_offset`, the command
    /// starts at `index`.
    Command { index: usize },
}

/// An error at one argument, as the C's `note()` then `return -1`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StepError {
    /// The argv index the error is about.
    pub index: usize,
    /// The error.
    pub error: ParseError,
}

/// `for (i = 1; i < argc; i++)` of `parse_config()` up to the first
/// non-option argument (the C's `argc_offset`).
///
/// `argv` is the whole command line, `argv[0]` the program name.  The C's
/// `handler != NULL` state is represented by a `Step::Separated` followed by
/// a `Step::SeparatedValue` for the next argument.  A short option as the last
/// argument is the C's "missing value" error.
pub fn parse_arguments(argv: &[String], options: &[&[Argument]]) -> Result<Vec<Step>, StepError> {
    let mut steps = Vec::new();
    let mut pending: Option<(Argument, usize)> = None;
    let mut i = 1;
    while i < argv.len() {
        let arg = &argv[i];

        // The current argument is the value of a short option.
        if let Some((argument, _)) = pending.take() {
            steps.push(Step::SeparatedValue {
                arg: argument,
                index: i,
            });
            i += 1;
            continue;
        }

        if !arg.starts_with('-') {
            steps.push(Step::Command { index: i });
            return Ok(steps);
        }

        match match_argument(arg, options) {
            Ok(Match::NoValue) => steps.push(Step::NoValue { index: i }),
            Ok(Match::Value(argument)) => steps.push(Step::Coalesced {
                arg: argument,
                index: i,
            }),
            Ok(Match::NextArgument) => {
                // The alias that matched: the ' '-separated one.
                let argument = options
                    .iter()
                    .flat_map(|aliases| aliases.iter())
                    .find(|argument| {
                        argument.takes_value
                            && argument.separator == ' '
                            && arg.starts_with(argument.name)
                            && arg.len() == argument.name.len()
                    })
                    .copied()
                    .expect("a NextArgument match implies a ' '-separated alias");
                steps.push(Step::Separated {
                    arg: argument,
                    index: i,
                });
                pending = Some((argument, i));
            }
            Err(error) => return Err(StepError { index: i, error }),
        }

        // known_option:
        if pending.is_some() && i == argv.len() - 1 {
            return Err(StepError {
                index: i,
                error: ParseError::MissingValue,
            });
        }
        i += 1;
    }
    Ok(steps)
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

/// `parse_integer_option(tracee, variable, value, option)`: the value the C
/// stores in `*variable` (an `int`, so `strtol`'s `long` is truncated), or
/// None after the C's "option `%s` expects an integer value." error.
pub fn parse_integer_option(value: &str) -> Option<i32> {
    parse_integer(value).map(|number| number as i32)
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

#[cfg(test)]
mod tests {
    use super::*;

    const ROOTFS: Argument = Argument {
        name: "-r",
        separator: ' ',
        takes_value: true,
    };
    const ROOTFS_LONG: Argument = Argument {
        name: "--rootfs",
        separator: '=',
        takes_value: true,
    };
    const VERBOSE: Argument = Argument {
        name: "-v",
        separator: '\0',
        takes_value: false,
    };
    const BIND: Argument = Argument {
        name: "-b",
        separator: ' ',
        takes_value: true,
    };
    const BIND_LONG: Argument = Argument {
        name: "--bind",
        separator: '=',
        takes_value: true,
    };

    fn options() -> Vec<&'static [Argument]> {
        vec![
            &[ROOTFS, ROOTFS_LONG],
            &[VERBOSE],
            &[BIND, BIND_LONG],
        ]
    }

    fn argv(args: &[&str]) -> Vec<String> {
        args.iter().map(|arg| arg.to_string()).collect()
    }

    #[test]
    fn matches_the_first_alias_in_table_order() {
        assert_eq!(match_argument("-r", &options()), Ok(Match::NextArgument));
        assert_eq!(match_argument("-v", &options()), Ok(Match::NoValue));
        assert_eq!(
            match_argument("--rootfs=/tmp", &options()),
            Ok(Match::Value(ROOTFS_LONG))
        );
        // Coalesced: the value follows the separator itself.
        assert_eq!(
            match_argument("-r /tmp", &options()),
            Ok(Match::Value(ROOTFS))
        );
        // A bare name of a valued option takes the next argument.
        assert_eq!(match_argument("-r", &options()), Ok(Match::NextArgument));
        // But a short option's value cannot be glued without its ' '.
        assert_eq!(
            match_argument("-r/tmp", &options()),
            Err(ParseError::Separator(ROOTFS))
        );
    }

    #[test]
    fn rejects_a_missing_separator_and_unknown_options() {
        // "-v" takes no value: "-vx" is an ambiguity error, not "-v".
        assert_eq!(
            match_argument("-vx", &options()),
            Err(ParseError::Separator(VERBOSE))
        );
        // A '='-separated option needs its '='.
        assert_eq!(
            match_argument("--rootfs /tmp", &options()),
            Err(ParseError::Separator(ROOTFS_LONG))
        );
        assert_eq!(match_argument("-x", &options()), Err(ParseError::Unknown));
        assert_eq!(match_argument("", &options()), Err(ParseError::Unknown));
    }

    #[test]
    fn a_space_separated_option_takes_the_next_argument() {
        let steps = parse_arguments(&argv(&["proot", "-r", "/tmp", "-v", "ls"]), &options())
            .expect("valid command line");
        assert_eq!(
            steps,
            vec![
                Step::Separated {
                    arg: ROOTFS,
                    index: 1
                },
                Step::SeparatedValue {
                    arg: ROOTFS,
                    index: 2
                },
                Step::NoValue { index: 3 },
                Step::Command { index: 4 },
            ]
        );
    }

    #[test]
    fn coalesced_and_no_value_options_need_no_next_argument() {
        let steps = parse_arguments(&argv(&["proot", "--bind=/tmp", "-v"]), &options())
            .expect("valid command line");
        assert_eq!(
            steps,
            vec![
                Step::Coalesced {
                    arg: BIND_LONG,
                    index: 1
                },
                Step::NoValue { index: 2 },
            ]
        );
    }

    #[test]
    fn a_short_option_as_last_argument_misses_its_value() {
        assert_eq!(
            parse_arguments(&argv(&["proot", "-r"]), &options()),
            Err(StepError {
                index: 1,
                error: ParseError::MissingValue
            })
        );
    }

    #[test]
    fn the_first_non_option_is_the_command() {
        let steps = parse_arguments(&argv(&["proot", "ls", "-r"]), &options())
            .expect("valid command line");
        assert_eq!(steps, vec![Step::Command { index: 1 }]);
    }

    #[test]
    fn errors_carry_their_argument_index() {
        assert_eq!(
            parse_arguments(&argv(&["proot", "-v", "-x"]), &options()),
            Err(StepError {
                index: 2,
                error: ParseError::Unknown
            })
        );
    }

    #[test]
    fn error_messages_follow_the_c_text() {
        assert_eq!(
            ParseError::Separator(ROOTFS_LONG).message("--rootfs /tmp"),
            "option '--rootfs' and its value must be separated by '='."
        );
        assert_eq!(ParseError::Unknown.message("-x"), "unknown option '-x'.");
        assert_eq!(
            ParseError::MissingValue.message("-r"),
            "missing value for option '-r'."
        );
    }

    #[test]
    fn integers_follow_strtol() {
        assert_eq!(parse_integer("42"), Some(42));
        assert_eq!(parse_integer(" -7"), Some(-7));
        assert_eq!(parse_integer("+3x"), Some(3));
        assert_eq!(parse_integer("x3"), None);
        assert_eq!(parse_integer(""), None);
        assert_eq!(parse_integer("99999999999999999999"), None);
        // An int truncates the long, as the C assignment does.
        assert_eq!(parse_integer_option("4294967298"), Some(2));
    }

    #[test]
    fn front_variables_expand() {
        let env = |name: &str| (name == "HOME").then(|| "/home/ced".to_string());
        assert_eq!(expand_front_variable("$HOME", env), "/home/ced");
        assert_eq!(expand_front_variable("$HOME/x", env), "/home/ced/x");
        assert_eq!(expand_front_variable("$NOPE/x", env), "$NOPE/x");
        assert_eq!(expand_front_variable("/x", env), "/x");
        assert_eq!(expand_front_variable("$", env), "$");
    }
}
