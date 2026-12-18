//! Replays `oracle-cases.jsonl`, one JSON object per case, recorded by running
//! the real C helpers of link2symlink.c (see rust/HANDOFF.md for the harness):
//! `{"fn": ..., "args": [...], "ok": ..., "out": ...}`.

use link2symlink_rs::*;
use std::ffi::c_int;

#[derive(Debug, PartialEq)]
enum Value {
    Null,
    Bool(bool),
    Int(i64),
    Str(String),
    List(Vec<Value>),
}

struct Parser<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Parser<'_> {
    fn peek(&self) -> u8 {
        self.bytes[self.at]
    }

    fn ws(&mut self) {
        while self.at < self.bytes.len() && matches!(self.peek(), b' ' | b'\t' | b'\n' | b'\r') {
            self.at += 1;
        }
    }

    fn value(&mut self) -> Value {
        self.ws();
        match self.peek() {
            b'n' => {
                self.at += 4;
                Value::Null
            }
            b't' => {
                self.at += 4;
                Value::Bool(true)
            }
            b'f' => {
                self.at += 5;
                Value::Bool(false)
            }
            b'"' => Value::Str(self.string()),
            b'[' => {
                self.at += 1;
                let mut items = Vec::new();
                loop {
                    self.ws();
                    if self.peek() == b']' {
                        self.at += 1;
                        return Value::List(items);
                    }
                    items.push(self.value());
                    self.ws();
                    if self.peek() == b',' {
                        self.at += 1;
                    }
                }
            }
            _ => {
                let start = self.at;
                while self.at < self.bytes.len() && matches!(self.peek(), b'-' | b'0'..=b'9') {
                    self.at += 1;
                }
                let text = std::str::from_utf8(&self.bytes[start..self.at]).unwrap();
                Value::Int(text.parse().unwrap())
            }
        }
    }

    /// One flat JSON object as key/value pairs.
    fn object(&mut self) -> Vec<(String, Value)> {
        self.ws();
        assert_eq!(self.peek(), b'{');
        self.at += 1;
        let mut pairs = Vec::new();
        loop {
            self.ws();
            if self.peek() == b'}' {
                self.at += 1;
                return pairs;
            }
            let key = self.string();
            self.ws();
            assert_eq!(self.peek(), b':');
            self.at += 1;
            pairs.push((key, self.value()));
            self.ws();
            if self.peek() == b',' {
                self.at += 1;
            }
        }
    }

    fn string(&mut self) -> String {
        self.at += 1;
        let mut out = Vec::new();
        while self.peek() != b'"' {
            if self.peek() == b'\\' {
                self.at += 1;
                let escaped = self.peek();
                self.at += 1;
                match escaped {
                    b'u' => {
                        let hex = std::str::from_utf8(&self.bytes[self.at..self.at + 4]).unwrap();
                        let code = u32::from_str_radix(hex, 16).unwrap();
                        self.at += 4;
                        out.push(u8::try_from(code).unwrap());
                    }
                    b'n' => out.push(b'\n'),
                    b't' => out.push(b'\t'),
                    other => out.push(other),
                }
            } else {
                out.push(self.peek());
                self.at += 1;
            }
        }
        self.at += 1;
        String::from_utf8(out).unwrap()
    }
}

fn field<'v>(fields: &'v [(String, Value)], name: &str) -> &'v Value {
    &fields
        .iter()
        .find(|(k, _)| k == name)
        .unwrap_or_else(|| panic!("missing {name} in {fields:?}"))
        .1
}

fn as_str(v: &Value) -> &[u8] {
    match v {
        Value::Str(s) => s.as_bytes(),
        other => panic!("expected a string, got {other:?}"),
    }
}

#[test]
#[ignore = "the oracle cases were recorded from the C on the recording host (its paths, /proc and temp dir); without the C they cannot be re-recorded elsewhere"]
fn every_oracle_case_matches() {
    // The oracle ran in a temporary tree: rebuild it here, and map its base
    // path onto ours so the same scenarios are replayed.
    // Under target/, not /tmp: some sandboxes drop symlinks in /tmp.
    let base = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("l2s-sd-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(base.join("d1")).unwrap();
    std::fs::create_dir_all(base.join("d2")).unwrap();
    std::os::unix::fs::symlink("d1", base.join("d1x")).unwrap();
    std::fs::write(base.join("reg.0001"), b"").unwrap();
    std::os::unix::fs::symlink("reg.0001", base.join("lnk.0001")).unwrap();
    // For find_moved_intermediate: a chain whose directory was renamed.
    std::fs::create_dir_all(base.join("old")).unwrap();
    std::fs::create_dir_all(base.join("new")).unwrap();
    std::fs::write(base.join("old/.l2s.y1234.0005"), b"").unwrap();
    std::os::unix::fs::symlink(
        base.join("old/.l2s.y1234.0005"),
        base.join("new/.l2s.y1234"),
    )
    .unwrap();
    std::os::unix::fs::symlink(base.join("old/.l2s.y1234"), base.join("new/.l2s.link5678"))
        .unwrap();
    std::fs::write(base.join("new/.l2s.zzz9999"), b"").unwrap();
    // For find_intermediate / read_intermediate: a good chain, a broken one,
    // and an intermediate that is missing.
    std::fs::write(base.join(".l2s.good1234.0001"), b"").unwrap();
    std::os::unix::fs::symlink(base.join(".l2s.good1234.0001"), base.join(".l2s.good1234"))
        .unwrap();
    std::fs::write(base.join(".l2s.bad1234.0002"), b"").unwrap();
    std::fs::write(base.join(".l2s.other1234.0002"), b"").unwrap();
    std::os::unix::fs::symlink(base.join(".l2s.other1234.0002"), base.join(".l2s.bad1234"))
        .unwrap();
    std::fs::write(base.join(".l2s.gone1234.0003"), b"").unwrap();

    // The C lost_intermediates table persists across its cases.
    let mut table = link2symlink_rs::LostIntermediates::default();

    let mut checked = 0;
    for line in include_str!("oracle-cases.jsonl")
        .lines()
        .filter(|l| !l.trim().is_empty())
    {
        let fields = Parser {
            bytes: line.as_bytes(),
            at: 0,
        }
        .object();
        compare_case(&fields, &base, &mut table);
        checked += 1;
    }
    std::fs::remove_dir_all(&base).unwrap();
    assert_eq!(checked, 115, "every oracle case was replayed");
}

fn compare_case(
    fields: &[(String, Value)],
    base: &std::path::Path,
    table: &mut link2symlink_rs::LostIntermediates,
) {
    let name = match field(fields, "fn") {
        Value::Str(s) => s.as_str(),
        _ => panic!("fn is not a string"),
    };
    let args = match field(fields, "args") {
        Value::List(items) => items.as_slice(),
        _ => panic!("args is not a list"),
    };
    // lost_intermediate cases carry before/after instead of ok.
    let expected = fields
        .iter()
        .find(|(k, _)| k == "ok")
        .map(|(_, v)| v)
        .unwrap_or(&Value::Null);
    // The cases that ran in a temporary tree name the oracle's base: replay
    // them on ours, which the test rebuilt with the same shape.
    let remap = |arg: &Value| -> Vec<u8> {
        let text = String::from_utf8(as_str(arg).to_vec()).unwrap();
        match field(fields, "base") {
            Value::Str(oracle_base) => text.replace(oracle_base.as_str(), base.to_str().unwrap()),
            _ => text,
        }
        .into_bytes()
    };
    match name {
        "in_same_directory" => {
            let got = Value::Bool(in_same_directory(&remap(&args[0]), &remap(&args[1])));
            assert_eq!(&got, expected, "{fields:?}");
        }
        "is_same_entry" => {
            let got = Value::Bool(is_same_entry(&remap(&args[0]), &remap(&args[1])));
            assert_eq!(&got, expected, "{fields:?}");
        }
        "lost_intermediate" => {
            // The C table lives across the cases: replay them in order.
            let argument = as_str(&args[0]);
            assert_eq!(
                Value::Bool(table.contains(argument)),
                *field(fields, "before"),
                "{fields:?}"
            );
            table.remember(argument);
            assert_eq!(
                Value::Bool(table.contains(argument)),
                *field(fields, "after"),
                "{fields:?}"
            );
        }
        "find_moved_intermediate" => {
            let got = find_moved_intermediate(&remap(&args[0]), &remap(&args[1]));
            match (got, field(fields, "out")) {
                (Some(out), Value::Str(want)) => assert_eq!(
                    String::from_utf8(out).unwrap(),
                    String::from_utf8(remap(&Value::Str(want.clone()))).unwrap(),
                    "{fields:?}"
                ),
                (None, Value::Null) => {}
                (got, out) => panic!("unexpected result {got:?} for {out:?} in {fields:?}"),
            }
        }
        "find_moved_final" => {
            let got = find_moved_final(&remap(&args[0]), &remap(&args[1]));
            match (got, field(fields, "out")) {
                (Some(out), Value::Str(want)) => assert_eq!(
                    String::from_utf8(out).unwrap(),
                    remap(&Value::Str(want.clone()))
                        .iter()
                        .map(|&b| char::from(b))
                        .collect::<String>(),
                    "{fields:?}"
                ),
                (None, Value::Null) => {}
                (got, out) => panic!("unexpected result {got:?} for {out:?} in {fields:?}"),
            }
            assert_eq!(
                expected,
                &Value::Bool(field(fields, "out") != &Value::Null),
                "{fields:?}"
            );
        }
        "get_link_count" => {
            let got = Value::Int(get_link_count(as_str(&args[0])).into());
            assert_eq!(&got, expected, "{fields:?}");
        }
        "is_intermediate_of" => {
            let got = Value::Bool(is_intermediate_of(as_str(&args[0]), as_str(&args[1])));
            assert_eq!(&got, expected, "{fields:?}");
        }
        "have_same_directory_name" => {
            let got = Value::Bool(have_same_directory_name(as_str(&args[0]), as_str(&args[1])));
            assert_eq!(&got, expected, "{fields:?}");
        }
        "is_name_of_chain" => {
            let got = Value::Bool(is_name_of_chain(as_str(&args[0]), as_str(&args[1])));
            assert_eq!(&got, expected, "{fields:?}");
        }
        "is_final_name_of" => {
            let got = Value::Bool(is_final_name_of(as_str(&args[0]), as_str(&args[1])));
            assert_eq!(&got, expected, "{fields:?}");
        }
        "hash_lost_intermediate" => {
            let got = Value::Int(hash_lost_intermediate(as_str(&args[0])) as i64);
            assert_eq!(&got, expected, "{fields:?}");
        }
        "replace_symlink" => {
            // The oracle's paths are machine-specific: replay the same
            // scenario in a fresh directory of our own.
            let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"))
                .join(format!("l2s-replay-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir(&dir).unwrap();
            let link = dir.join("chain-link");
            let gone = dir.join("gone");
            let target = dir.join("plain-target");
            std::fs::write(&target, b"").unwrap();
            std::os::unix::fs::symlink(&gone, &link).unwrap();

            let got = replace_symlink(&link, target.as_os_str().as_encoded_bytes());
            let now = std::fs::read_link(&link).unwrap();
            assert_eq!(Value::Int(got.into()), *expected, "{fields:?}");
            assert_eq!(now, target, "{fields:?}");
            std::fs::remove_dir_all(&dir).unwrap();
        }
        "name_link_count" => {
            let Value::Int(count) = args[1] else {
                panic!("count is not an int")
            };
            match (
                name_link_count(as_str(&args[0]), count as c_int),
                field(fields, "out"),
            ) {
                (Ok(out), Value::Str(want)) => assert_eq!(out, want.as_bytes(), "{fields:?}"),
                (Err(code), Value::Null) => {
                    assert_eq!(Value::Int(code.into()), *expected, "{fields:?}")
                }
                (got, out) => panic!("unexpected result {got:?} for {out:?} in {fields:?}"),
            }
        }
        "read_intermediate" => {
            let got = read_intermediate(&remap(&args[0]), table);
            match (got, field(fields, "out")) {
                (Ok(out), Value::Str(want)) => {
                    assert_eq!(out, remap(&Value::Str(want.clone())), "{fields:?}")
                }
                (Err(code), Value::Null) => {
                    assert_eq!(Value::Int(code.into()), *expected, "{fields:?}")
                }
                (got, out) => panic!("unexpected result {got:?} for {out:?} in {fields:?}"),
            }
        }
        "find_intermediate" => {
            let got = find_intermediate(&remap(&args[0]), table);
            match (got, field(fields, "out")) {
                (Ok(out), Value::Str(want)) => {
                    assert_eq!(out, remap(&Value::Str(want.clone())), "{fields:?}")
                }
                (Err(code), Value::Null) => {
                    assert_eq!(Value::Int(code.into()), *expected, "{fields:?}")
                }
                (got, out) => panic!("unexpected result {got:?} for {out:?} in {fields:?}"),
            }
        }
        other => panic!("case for an unknown function {other}"),
    }
}
