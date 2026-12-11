//! Replays `cases.jsonl`, recorded from the real C `compare_paths()` of
//! path/path.c by rust-anything, and the boundary cases below, whose expected
//! answers are the C ones read from the source (the recorded file itself is
//! left as rust-anything wrote it, so its recorded-from.json checksum holds).
//!
//! The recorded crashes are the C asserts on empty paths: the C aborts there,
//! this port just answers `PathsAreNotComparable`.

use path_rs::port::{Comparison, compare_paths};

/// One flat JSON object: string, number, array and null values.
#[derive(Clone, Debug, PartialEq)]
enum Json {
    Str(String),
    Num(String),
    Arr(Vec<Json>),
    Null,
    Bool(bool),
}

fn parse(text: &str) -> Json {
    let text = text.trim();
    if text == "null" {
        Json::Null
    } else if text == "true" || text == "false" {
        Json::Bool(text == "true")
    } else if let Some(rest) = text.strip_prefix('"') {
        let mut out = String::new();
        let mut chars = rest.chars();
        while let Some(c) = chars.next() {
            match c {
                '"' => break,
                '\\' => match chars.next().unwrap() {
                    'n' => out.push('\n'),
                    't' => out.push('\t'),
                    'r' => out.push('\r'),
                    'b' => out.push('\u{8}'),
                    'f' => out.push('\u{c}'),
                    'u' => {
                        let hex: String = chars.by_ref().take(4).collect();
                        out.push(char::from_u32(u32::from_str_radix(&hex, 16).unwrap()).unwrap())
                    }
                    other => out.push(other),
                },
                c => out.push(c),
            }
        }
        Json::Str(out)
    } else if text.starts_with('[') {
        let inner = &text[1..text.len() - 1];
        let mut items = Vec::new();
        let mut depth = 0;
        let mut quoted = false;
        let mut escaped = false;
        let mut start = 0;
        for (i, c) in inner.char_indices() {
            match c {
                '\\' if quoted => escaped = !escaped,
                '"' if !escaped => quoted = !quoted,
                '[' if !quoted => depth += 1,
                ']' if !quoted => depth -= 1,
                ',' if !quoted && depth == 0 => {
                    items.push(parse(&inner[start..i]));
                    start = i + 1;
                }
                _ => escaped = false,
            }
            if c != '\\' {
                escaped = false;
            }
        }
        if !inner[start..].trim().is_empty() {
            items.push(parse(&inner[start..]));
        }
        Json::Arr(items)
    } else {
        Json::Num(text.to_string())
    }
}

fn field<'a>(fields: &'a [(String, Json)], name: &str) -> Option<&'a Json> {
    fields.iter().find(|(key, _)| key == name).map(|(_, value)| value)
}

/// Split a JSON object into its top-level fields.
fn parse_object(line: &str) -> Vec<(String, Json)> {
    let inner = line.trim().trim_start_matches('{').trim_end_matches('}');
    let mut fields = Vec::new();
    let mut depth = 0;
    let mut quoted = false;
    let mut escaped = false;
    let mut start = 0;
    let mut pieces = Vec::new();
    for (i, c) in inner.char_indices() {
        match c {
            '\\' if quoted => escaped = !escaped,
            '"' if !escaped => quoted = !quoted,
            '{' | '[' if !quoted => depth += 1,
            '}' | ']' if !quoted => depth -= 1,
            ',' if !quoted && depth == 0 => {
                pieces.push(&inner[start..i]);
                start = i + 1;
            }
            _ => {}
        }
        if c != '\\' {
            escaped = false;
        }
    }
    pieces.push(&inner[start..]);
    for piece in pieces {
        let (key, value) = piece.split_once(':').unwrap();
        let key = key.trim().trim_matches('"').to_string();
        fields.push((key, parse(value)));
    }
    fields
}

#[test]
fn every_recorded_case_matches() {
    let mut checked = 0;
    for line in include_str!("../cases.jsonl")
        .lines()
        .filter(|l| !l.trim().is_empty())
    {
        let fields = parse_object(line);
        let Json::Str(function) = field(&fields, "fn").unwrap() else {
            panic!("no function in {line}")
        };
        let Json::Arr(args) = field(&fields, "args").unwrap() else {
            panic!("no args in {line}")
        };
        let args: Vec<&str> = args
            .iter()
            .map(|arg| match arg {
                Json::Str(s) => s.as_str(),
                other => panic!("unexpected argument {other:?} in {line}"),
            })
            .collect();
        match function.as_str() {
            "compare_paths" => {
                let got = compare_paths(Some(args[0].as_bytes()), Some(args[1].as_bytes()));
                if let Some(Json::Num(want)) = field(&fields, "ok") {
                    assert_eq!(format!("{}", got as i32), *want, "{line}");
                } else {
                    // A recorded crash: the C aborts on empty paths.
                    assert!(
                        args[0].is_empty() || args[1].is_empty(),
                        "unexpected crash case {line}"
                    );
                    assert_eq!(got, Comparison::PathsAreNotComparable, "{line}");
                }
            }
            other => panic!("unknown function {other}"),
        }
        checked += 1;
    }
    assert_eq!(checked, 432, "every recorded case was replayed");
}

/// `compare_paths()` on the cases the recorded file lacks: the prefix answers
/// the C also has (it only recorded equal and not-comparable ones) and the
/// trailing slash it removes.
#[test]
fn the_prefix_answers_match_the_c() {
    let cases: &[(&str, &str, Comparison)] = &[
        ("/", "/", Comparison::PathsAreEqual),
        ("/", "/etc", Comparison::Path1IsPrefix),
        ("/etc", "/", Comparison::Path2IsPrefix),
        ("/etc", "/etc/passwd", Comparison::Path1IsPrefix),
        ("/etc/passwd", "/etc", Comparison::Path2IsPrefix),
        ("/etc/", "/etc", Comparison::PathsAreEqual),
        ("/etc", "/etc/", Comparison::PathsAreEqual),
        ("/etc", "/lib", Comparison::PathsAreNotComparable),
        ("/etc2", "/etc", Comparison::PathsAreNotComparable),
        ("/etc", "/etc2", Comparison::PathsAreNotComparable),
        ("/rootfs", "/rootfs/etc", Comparison::Path1IsPrefix),
        ("/proc", "/proc/self/fd/3", Comparison::Path1IsPrefix),
        ("/", "/rootfs", Comparison::Path1IsPrefix),
        ("/rootfs", "/", Comparison::Path2IsPrefix),
    ];
    for (path1, path2, want) in cases {
        assert_eq!(
            compare_paths(Some(path1.as_bytes()), Some(path2.as_bytes())),
            *want,
            "compare_paths({path1:?}, {path2:?})"
        );
    }
}
