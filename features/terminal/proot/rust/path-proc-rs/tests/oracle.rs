//! Replays `oracle-cases.jsonl`, recorded by running the real C `readlink_proc()`
//! of path/proc.c with a tracee whose pid is the oracle's own pid (see
//! rust/HANDOFF.md for the harness).

use path_proc_rs::{readlink_proc, Action, Comparison};

#[test]
fn every_oracle_case_matches() {
    // The oracle recorded its own pid (its "pid" field and /proc/<pid>
    // paths): it was masked to 0 and @PID@; replay with this process's pid.
    let pid: u32 = std::process::id();
    let cases = include_str!("oracle-cases.jsonl");
    let mut checked = 0;
    for line in cases.lines().filter(|l| !l.trim().is_empty()) {
        let fields = parse_object(line);
        let get = |name: &str| fields.iter().find(|(k, _)| k == name).unwrap().1.as_str();
        if get("fn") == "readlink_proc2" {
            // The wrapper: referer in, the emulated target (NUL included) out.
            let referer = get("args")
                .trim_start_matches('[')
                .trim_end_matches(']')
                .trim_matches('"')
                .replace("@PID@", &pid.to_string());
            let expected_code: i64 = get("ok").parse().unwrap();
            let expected_out = if get("out") == "null" {
                None
            } else {
                Some(get("out").replace("@PID@", &pid.to_string()))
            };
            match path_proc_rs::readlink_proc2(pid, referer.as_bytes(), None) {
                Ok(out) => {
                    let text = out
                        .map(|bytes| String::from_utf8(bytes[..bytes.len() - 1].to_vec()).unwrap());
                    let code = text.as_ref().map_or(0, |t| t.len() as i64);
                    assert_eq!(code, expected_code, "{line}");
                    assert_eq!(text.as_deref(), expected_out.as_deref(), "{line}");
                }
                Err(code) => {
                    assert_eq!(i64::from(code), expected_code, "{line}");
                    assert_eq!(expected_out, None, "{line}");
                }
            }
            checked += 1;
            continue;
        }
        assert_eq!(get("fn"), "readlink_proc", "{line}");

        let args = parse_list(get("args"));
        // The oracle wrote @PID@ where it passed its own pid in base.
        let base = args[0].replace("@PID@", &pid.to_string());
        let base = base.as_bytes();
        let component = args[1].as_bytes();
        let comparison = match args[2].as_str() {
            "0" => Comparison::PathsAreEqual,
            "1" => Comparison::Path1IsPrefix,
            "2" => Comparison::Path2IsPrefix,
            _ => Comparison::PathsAreNotComparable,
        };
        let expected_code: i64 = get("ok").parse().unwrap();
        let expected_out = if get("out") == "null" {
            None
        } else {
            Some(get("out").replace("@PID@", &pid.to_string()))
        };

        let (code, out_text) = match readlink_proc(pid, base, component, comparison, None) {
            Ok((action, out)) => {
                let action_code = match action {
                    Action::Default => 0,
                    Action::Canonicalize => 1,
                    Action::DontCanonicalize => 2,
                };
                // The port keeps the C NUL terminator; the case stores the text.
                let text =
                    out.map(|bytes| String::from_utf8(bytes[..bytes.len() - 1].to_vec()).unwrap());
                (i64::from(action_code), text)
            }
            Err(code) => (i64::from(code), None),
        };
        assert_eq!(code, expected_code, "{line}");
        assert_eq!(out_text.as_deref(), expected_out.as_deref(), "{line}");
        checked += 1;
    }
    assert_eq!(checked, 17, "every oracle case was replayed");
}

/// The oracle writes one flat JSON object per line: strings and numbers.
fn parse_object(line: &str) -> Vec<(String, String)> {
    let body = line.trim().trim_start_matches('{').trim_end_matches('}');
    let mut fields = Vec::new();
    let mut rest = body;
    while let Some(colon) = rest.find(':') {
        let key = rest[..colon].trim().trim_matches('"').to_string();
        rest = rest[colon + 1..].trim_start();
        let (value, after) = if let Some(stripped) = rest.strip_prefix('"') {
            let end = stripped.find('"').unwrap();
            (stripped[..end].to_string(), &stripped[end + 1..])
        } else if rest.starts_with('[') {
            let end = rest.find(']').unwrap();
            (rest[..=end].to_string(), &rest[end + 1..])
        } else {
            let end = rest.find(',').unwrap_or(rest.len());
            (rest[..end].trim().to_string(), &rest[end..])
        };
        fields.push((key, value));
        rest = after.trim_start().trim_start_matches(',');
    }
    fields
}

fn parse_list(list: &str) -> Vec<String> {
    let inner = list.trim().trim_start_matches('[').trim_end_matches(']');
    let mut items = Vec::new();
    let mut rest = inner;
    while !rest.trim().is_empty() {
        rest = rest.trim_start();
        if let Some(stripped) = rest.strip_prefix('"') {
            let end = stripped.find('"').unwrap();
            items.push(stripped[..end].to_string());
            rest = &stripped[end + 1..];
        } else {
            let end = rest.find(',').unwrap_or(rest.len());
            items.push(rest[..end].trim().to_string());
            rest = &rest[end..];
        }
        rest = rest.trim_start_matches(',').trim_start();
    }
    items
}
