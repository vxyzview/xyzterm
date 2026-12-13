//! The arguments the host-built proot was run on (see rust/HANDOFF.md), with
//! the errors it printed, checked against the ported matching.

use cli_parse_rs::{
    expand_front_variable, match_argument, parse_integer, Argument, Match, ParseError,
};

const ROOTFS: &[Argument] = &[
    Argument {
        name: "-r",
        separator: ' ',
        takes_value: true,
    },
    Argument {
        name: "--rootfs",
        separator: '=',
        takes_value: true,
    },
];
const BIND: &[Argument] = &[
    Argument {
        name: "-b",
        separator: ' ',
        takes_value: true,
    },
    Argument {
        name: "--bind",
        separator: '=',
        takes_value: true,
    },
];
const VERBOSE: &[Argument] = &[
    Argument {
        name: "-v",
        separator: ' ',
        takes_value: true,
    },
    Argument {
        name: "--verbose",
        separator: '=',
        takes_value: true,
    },
];
// -h takes no value.
const HELP: &[Argument] = &[
    Argument {
        name: "-h",
        separator: '\0',
        takes_value: false,
    },
    Argument {
        name: "--help",
        separator: '\0',
        takes_value: false,
    },
];

fn options() -> Vec<&'static [Argument]> {
    vec![ROOTFS, BIND, VERBOSE, HELP]
}

#[test]
fn the_c_answers_are_kept() {
    let opts = options();

    // proot --bad-option: unknown option '--bad-option'.
    assert_eq!(
        match_argument("--bad-option", &opts),
        Err(ParseError::Unknown)
    );

    // proot -r: missing value for option '-r' (decided after the loop: the
    // match itself is a short option expecting the next argument).
    assert_eq!(
        match_argument("-r", &opts),
        Ok(Match::NextArgument {
            argument: ROOTFS[0]
        })
    );

    // proot --bind /tmp:/x: option '--bind' and its value must be separated by '='.
    // A bare --bind is that error: its separator is '=', not ' '.
    assert_eq!(
        match_argument("--bind", &opts),
        Err(ParseError::Separator(BIND[1]))
    );
    assert_eq!(
        match_argument("--bind=/tmp:/x", &opts),
        Ok(Match::Value(BIND[1]))
    );
    // --bind is '='-separated: a coalesced space is the separator error.
    assert_eq!(
        match_argument("--bindx", &opts),
        Err(ParseError::Separator(BIND[1]))
    );

    // -r is ' '-separated: a coalesced value is the separator error...
    assert_eq!(
        match_argument("-r/tmp", &opts),
        Err(ParseError::Separator(ROOTFS[0]))
    );
    // ...while --rootfs takes '=' and coalesces.

    assert_eq!(
        match_argument("--rootfs=/tmp", &opts),
        Ok(Match::Value(ROOTFS[1]))
    );

    // proot -h: no value.
    assert_eq!(match_argument("-h", &opts), Ok(Match::NoValue));

    // proot -v abc: option `-v` expects an integer value.
    assert_eq!(
        match_argument("-v", &opts),
        Ok(Match::NextArgument {
            argument: VERBOSE[0]
        })
    );
    assert_eq!(parse_integer("abc"), None);
    assert_eq!(parse_integer(""), None);
    // strtol reads a number prefix and stops at the first non-digit.
    assert_eq!(parse_integer("3x"), Some(3));
    assert_eq!(parse_integer(" -2"), Some(-2));
    // Out of range sets ERANGE, an error.
    assert_eq!(parse_integer("99999999999999999999"), None);
}

#[test]
fn front_variables_expand_like_c() {
    let env = |name: &str| match name {
        "HOME" => Some("/home/u".to_string()),
        "EMPTY" => Some(String::new()),
        _ => None,
    };
    // No leading '$': unchanged.
    assert_eq!(expand_front_variable("plain/path", env), "plain/path");
    // A bare variable, with or without a set value.
    assert_eq!(expand_front_variable("$HOME", env), "/home/u");
    assert_eq!(expand_front_variable("$NOPE", env), "$NOPE");
    // A variable in front of a suffix.
    assert_eq!(
        expand_front_variable("$HOME/.config", env),
        "/home/u/.config"
    );
    assert_eq!(expand_front_variable("$NOPE/x", env), "$NOPE/x");
    // "$/x": size <= 1, unchanged.
    assert_eq!(expand_front_variable("$/x", env), "$/x");
    // A set but empty variable expands to nothing in front of the suffix.
    assert_eq!(expand_front_variable("$EMPTY/x", env), "/x");
}

use cli_parse_rs::{parse_arguments, parse_integer_option, Step, StepError};

#[test]
fn the_argument_loop_walks_like_parse_config() {
    let opts = options();

    // proot -r /tmp -v 2 -h ls -l
    let argv: Vec<String> = ["proot", "-r", "/tmp", "-v", "2", "-h", "ls", "-l"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    assert_eq!(
        parse_arguments(&argv, &opts),
        Ok(vec![
            Step::Separated {
                arg: ROOTFS[0],
                index: 1
            },
            Step::SeparatedValue {
                arg: ROOTFS[0],
                index: 2
            },
            Step::Separated {
                arg: VERBOSE[0],
                index: 3
            },
            Step::SeparatedValue {
                arg: VERBOSE[0],
                index: 4
            },
            Step::NoValue { index: 5 },
            // The command starts here: the rest is not parsed as options.
            Step::Command { index: 6 },
        ])
    );

    // --rootfs=/tmp is coalesced.
    let argv: Vec<String> = ["proot", "--rootfs=/tmp", "true"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    assert_eq!(
        parse_arguments(&argv, &opts),
        Ok(vec![
            Step::Coalesced {
                arg: ROOTFS[1],
                index: 1
            },
            Step::Command { index: 2 },
        ])
    );

    // proot -r: the last argument is a short option without a value.
    let argv: Vec<String> = ["proot", "-r"].iter().map(|s| s.to_string()).collect();
    assert_eq!(
        parse_arguments(&argv, &opts),
        Err(StepError {
            index: 1,
            error: cli_parse_rs::ParseError::MissingValue
        })
    );

    // proot --bad: unknown option.
    let argv: Vec<String> = ["proot", "--bad"].iter().map(|s| s.to_string()).collect();
    assert_eq!(
        parse_arguments(&argv, &opts),
        Err(StepError {
            index: 1,
            error: cli_parse_rs::ParseError::Unknown
        })
    );

    // No arguments at all: argc == 1, the C prints the usage and fails;
    // here, no steps and no command.
    let argv: Vec<String> = ["proot"].iter().map(|s| s.to_string()).collect();
    assert_eq!(parse_arguments(&argv, &opts), Ok(vec![]));
}

#[test]
fn integer_options_truncate_into_an_int() {
    // parse_integer_option stores strtol's long into an int.
    assert_eq!(parse_integer_option("42"), Some(42));
    assert_eq!(parse_integer_option("-1"), Some(-1));
    // 2^32 fits a long but not an int: the C keeps the low bits.
    assert_eq!(parse_integer_option("4294967297"), Some(1));
    assert_eq!(parse_integer_option("abc"), None);
}
