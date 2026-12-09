//! `strip_root` replayed against `strip-cases.jsonl`, recorded by running the
//! root-stripping tail of the C `detranslate_path()` with the real
//! `compare_paths()` (see rust/HANDOFF.md for the harness).

use path_string_rs::strip_root;

#[test]
fn the_c_answers_are_kept() {
    let mut checked = 0;
    for line in include_str!("strip-cases.jsonl")
        .lines()
        .filter(|l| !l.trim().is_empty())
    {
        let (root, path, sanity, ok, out) = parse_case(line);
        let mut buffer = path.as_bytes().to_vec();
        match strip_root(&mut buffer, root.as_bytes(), sanity) {
            Ok(length) => {
                assert_eq!(length as i64, ok, "{line}");
                match out {
                    // The path was not under the root and nothing was written.
                    None => assert_eq!(length, 0, "{line}"),
                    Some(out) => assert_eq!(String::from_utf8(buffer).unwrap(), out, "{line}"),
                }
            }
            Err(code) => {
                assert_eq!(i64::from(code), ok, "{line}");
                assert_eq!(out, None, "{line}");
            }
        }
        checked += 1;
    }
    assert_eq!(checked, 10, "every recorded case was replayed");
}

/// `{"fn":"strip_root","args":["<root>","<path>",<sanity>],"ok":<int>,"out":<str|null>}`
fn parse_case(line: &str) -> (String, String, bool, i64, Option<String>) {
    let args = between(line, "\"args\":[", "],").unwrap();
    let mut parts = split_args(args);
    let root = take(&mut parts);
    let path = take(&mut parts);
    let sanity = parts.remove(0).trim() == "1";
    let ok: i64 = between(line, "\"ok\":", ",\"out\"")
        .unwrap()
        .parse()
        .unwrap();
    let raw = line.split("\"out\":").nth(1).unwrap().trim_end_matches('}');
    let out = if raw == "null" {
        None
    } else {
        Some(raw.trim_matches('"').to_string())
    };
    (root, path, sanity, ok, out)
}

fn between<'a>(text: &'a str, start: &str, end: &str) -> Option<&'a str> {
    let from = text.find(start)? + start.len();
    let to = text[from..].find(end)? + from;
    Some(&text[from..to])
}

fn split_args(text: &str) -> Vec<String> {
    let mut items = Vec::new();
    let mut quoted = false;
    let mut current = String::new();
    for c in text.chars() {
        match c {
            '"' => {
                quoted = !quoted;
                current.push(c);
            }
            ',' if !quoted => items.push(std::mem::take(&mut current)),
            _ => current.push(c),
        }
    }
    if !current.trim().is_empty() {
        items.push(current);
    }
    items
}

fn take(parts: &mut Vec<String>) -> String {
    parts.remove(0).trim().trim_matches('"').to_string()
}
