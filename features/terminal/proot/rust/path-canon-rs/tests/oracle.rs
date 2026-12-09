//! Replays `oracle-cases.jsonl`, recorded by running the real C
//! `pop_component()` and `next_component()` of path/canon.c (see
//! rust/HANDOFF.md for the harness). `next_component` cases are one step
//! each, in order, for the same input path.

use path_canon_rs::{next_component, pop_component, Finality};

#[test]
fn every_oracle_case_matches() {
    let mut cursors: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    let mut checked = 0;
    for line in include_str!("oracle-cases.jsonl")
        .lines()
        .filter(|l| !l.trim().is_empty())
    {
        let fields = parse_object(line);
        let get = |name: &str| fields.iter().find(|(k, _)| k == name).unwrap().1.clone();
        let arg = get("args");
        match get("fn").as_str() {
            "pop_component" => {
                // The C asserts path[0] == '/'; every recorded path is absolute.
                let mut path = arg;
                pop_component(&mut path);
                assert_eq!(path, get("ok"), "{line}");
            }
            "next_component" => {
                // Each case continues where the previous one for this input stopped.
                let cursor: String = cursors.get(&arg).cloned().unwrap_or_else(|| arg.clone());
                let mut view = cursor.as_str();
                let (component, finality) = next_component(&mut view).unwrap();
                let component = component.to_string();
                let rest = view.to_string();
                let code = match finality {
                    Finality::NotFinal => 0,
                    Finality::FinalSlash => 2,
                    Finality::FinalNormal => 1,
                    Finality::FinalDot => 3,
                };
                assert_eq!(component, get("component").as_str(), "{line}");
                assert_eq!(code.to_string(), get("ok"), "{line}");
                assert_eq!(rest, get("rest"), "{line}");
                cursors.insert(arg, rest);
            }
            other => panic!("unknown function {other}"),
        }
        checked += 1;
    }
    assert_eq!(checked, 26, "every oracle case was replayed");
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
            // A one-element array of strings: keep its element.
            let end = rest.find(']').unwrap();
            let inner = rest[1..end].trim();
            let value = inner
                .trim_start_matches('"')
                .trim_end_matches('"')
                .to_string();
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
