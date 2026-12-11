//! Replays `oracle-cases.jsonl`, recorded by running the real C
//! `chop_finality()` and `substitute_path_prefix()` of path/path.c (see
//! rust/HANDOFF.md for the harness).

#[test]
fn every_oracle_case_matches() {
    let mut checked = 0;
    for line in include_str!("oracle-cases.jsonl")
        .lines()
        .filter(|l| !l.trim().is_empty())
    {
        let fields = parse_object(line);
        let get = |name: &str| fields.iter().find(|(k, _)| k == name).unwrap().1.clone();
        match get("fn").as_str() {
            "chop_finality" => {
                let args = get("args");
                let inner = args.trim().trim_start_matches('[').trim_end_matches(']');
                let path = take_string(&mut split_top_level(inner));
                assert_eq!(path_string_rs::chop_finality(&path), get("ok"), "{line}");
            }
            "substitute_path_prefix" => {
                let (path, old_length, new_prefix) = parse_args(&get("args"));
                // The oracle printed a 4095-byte prefix as <huge>.
                let new_prefix = if new_prefix == "<huge>" {
                    let mut huge = vec![b'a'; path_string_rs::PATH_MAX - 1];
                    huge[0] = b'/';
                    huge
                } else {
                    new_prefix.into_bytes()
                };
                let got = path_string_rs::substitute_path_prefix(
                    path.as_bytes(),
                    old_length.parse().unwrap(),
                    &new_prefix,
                );
                match (got, get("out")) {
                    (Ok(out), out_expected) => {
                        assert_eq!(String::from_utf8(out).unwrap(), out_expected, "{line}")
                    }
                    (Err(code), _) => assert_eq!(code.to_string(), get("ok"), "{line}"),
                }
            }
            "join_paths" => {
                let inner = get("args")
                    .trim()
                    .trim_start_matches('[')
                    .trim_end_matches(']')
                    .to_string();
                let mut parts = split_top_level(&inner);
                let number: usize = parts.remove(0).trim().parse().unwrap();
                let huge = "a".repeat(path_string_rs::PATH_MAX - 1);
                let paths: Vec<Option<String>> = parts
                    .into_iter()
                    .take(number)
                    .map(|part| {
                        let part = part.trim();
                        if part == "null" {
                            None
                        } else {
                            let text = part.trim_start_matches('"').trim_end_matches('"');
                            Some(if text == "<huge>" {
                                huge.clone()
                            } else {
                                text.to_string()
                            })
                        }
                    })
                    .collect();
                let paths: Vec<Option<&str>> = paths.iter().map(|p| p.as_deref()).collect();
                match path_string_rs::join_paths(&paths) {
                    Ok(out) => assert_eq!(out, get("out"), "{line}"),
                    Err(code) => assert_eq!(code.to_string(), get("ok"), "{line}"),
                }
            }
            "strip_root" => {
                let inner = get("args")
                    .trim()
                    .trim_start_matches('[')
                    .trim_end_matches(']')
                    .to_string();
                let mut parts = split_top_level(&inner);
                let root = take_string(&mut parts);
                let path = take_string(&mut parts);
                let sanity_check: bool = parts.remove(0).trim().parse().unwrap();
                let mut got = path.into_bytes();
                match path_string_rs::strip_root(&mut got, root.as_bytes(), sanity_check) {
                    Ok(length) => {
                        assert_eq!(length.to_string(), get("ok"), "{line}");
                        assert_eq!(String::from_utf8(got).unwrap(), get("out"), "{line}");
                    }
                    Err(code) => assert_eq!(code.to_string(), get("ok"), "{line}"),
                }
            }
            other => panic!("unknown function {other}"),
        }
        checked += 1;
    }
    assert_eq!(checked, 61, "every oracle case was replayed");
}

/// `args` is `["<path>", <old length>, "<new prefix>"]`.
fn parse_args(args: &str) -> (String, String, String) {
    let inner = args.trim().trim_start_matches('[').trim_end_matches(']');
    let mut parts = split_top_level(inner);
    let path = take_string(&mut parts);
    if parts.is_empty() {
        return (path, String::new(), String::new());
    }
    let old_length = parts.remove(0).trim().to_string();
    let new_prefix = take_string(&mut parts);
    (path, old_length, new_prefix)
}

fn take_string(parts: &mut Vec<String>) -> String {
    let item = parts.remove(0);
    item.trim()
        .trim_start_matches('"')
        .trim_end_matches('"')
        .to_string()
}

/// Split on commas that are outside quotes.
fn split_top_level(text: &str) -> Vec<String> {
    let mut items = Vec::new();
    let mut current = String::new();
    let mut quoted = false;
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

/// One flat JSON object: string and number values.
fn parse_object(line: &str) -> Vec<(String, String)> {
    let mut rest = line
        .trim()
        .trim_start_matches('{')
        .trim_end_matches('}')
        .trim_start();
    let mut fields = Vec::new();
    while !rest.is_empty() {
        let key_end = rest[1..].find('"').unwrap() + 1;
        let key = &rest[1..key_end];
        rest = rest[key_end + 1..]
            .trim_start()
            .trim_start_matches(':')
            .trim_start();
        let value = if let Some(stripped) = rest.strip_prefix('"') {
            let end = stripped.find('"').unwrap();
            rest = stripped[end + 1..]
                .trim_start()
                .trim_start_matches(',')
                .trim_start();
            stripped[..end].to_string()
        } else if rest.starts_with('[') {
            let end = rest.find(']').unwrap();
            let value = rest[..=end].to_string();
            rest = rest[end + 1..]
                .trim_start()
                .trim_start_matches(',')
                .trim_start();
            value
        } else {
            let end = rest.find(',').unwrap_or(rest.len());
            let value = rest[..end].trim().to_string();
            rest = rest[end..]
                .trim_start()
                .trim_start_matches(',')
                .trim_start();
            value
        };
        fields.push((key.to_string(), value));
    }
    fields
}
