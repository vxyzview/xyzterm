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
    assert_eq!(match_argument("-r", &opts), Ok(Match::NextArgument));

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
    assert_eq!(match_argument("-v", &opts), Ok(Match::NextArgument));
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
