//! Replays `oracle-cases.jsonl`, recorded by running the real C
//! `parse_kernel_release()` and `hasprefix()` (see rust/HANDOFF.md).

use proot_util_rs::{hasprefix, parse_kernel_release};

#[test]
fn the_c_answers_are_kept() {
    let mut checked = 0;
    for line in include_str!("oracle-cases.jsonl")
        .lines()
        .filter(|l| !l.trim().is_empty())
    {
        let name = field(line, "fn");
        let args = field(line, "args");
        let expected: i64 = field(line, "ok").parse().unwrap();
        let first = first_arg(args);
        let got: i64 = match name {
            "parse_kernel_release" => parse_kernel_release(first).into(),
            "hasprefix" => {
                let second = args.trim_start_matches('[').trim_end_matches(']');
                let (_, second) = second.split_once(',').unwrap();
                i64::from(hasprefix(first, unquote(second)))
            }
            other => panic!("unknown function {other}"),
        };
        assert_eq!(got, expected, "{line}");
        checked += 1;
    }
    assert_eq!(checked, 21, "every oracle case was replayed");
}

/// The value of one flat key in a JSON object line.
fn field<'a>(line: &'a str, name: &str) -> &'a str {
    let key = format!("\"{name}\":");
    let start = line.find(&key).unwrap() + key.len();
    let rest = &line[start..];
    if let Some(stripped) = rest.strip_prefix('"') {
        &stripped[..stripped.find('"').unwrap()]
    } else if rest.starts_with('[') {
        &rest[..=rest.find(']').unwrap()]
    } else {
        let end = rest.find([',', '}']).unwrap_or(rest.len());
        &rest[..end]
    }
}

/// The first string of an array like `["a","b"]`.
fn first_arg(array: &str) -> &str {
    let inner = array.trim_start_matches('[');
    unquote(inner.split(',').next().unwrap())
}

fn unquote(text: &str) -> &str {
    text.trim_start()
        .trim_start_matches('"')
        .trim_end()
        .trim_end_matches('"')
}
