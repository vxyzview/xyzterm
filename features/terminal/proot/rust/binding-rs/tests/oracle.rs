//! Replays `oracle-cases.jsonl`, recorded from the real C `path/binding.c` by
//! `oracle-harness/run.sh` with `binding_test.c`: one JSON line per scenario,
//! either the table after each insertion (`"fn": "insert"`) or the answers of
//! `get_binding()`, `get_path_binding()`, `get_root()` and
//! `substitute_binding()` for a path (`"fn": "lookup"`).
//!
//! The cases are parsed as bytes, not `str`: the C's `get_root()` on a table
//! with no binding reads past the empty list head (its asserts are compiled
//! out in the Release build), so that one field holds uninitialized memory.

use binding_rs::{Bindings, Side};

#[derive(Clone, Debug, PartialEq)]
enum Json {
    Null,
    Bool(bool),
    Num(i64),
    Str(Vec<u8>),
    Arr(Vec<Json>),
    Obj(Vec<(Vec<u8>, Json)>),
}

struct Parser<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Parser<'_> {
    fn ws(&mut self) {
        while self.at < self.bytes.len() && self.bytes[self.at].is_ascii_whitespace() {
            self.at += 1;
        }
    }

    fn eat(&mut self, byte: u8) {
        self.ws();
        assert_eq!(self.bytes[self.at], byte, "at {}", self.at);
        self.at += 1;
    }

    fn string(&mut self) -> Vec<u8> {
        self.eat(b'"');
        let mut out = Vec::new();
        loop {
            match self.bytes[self.at] {
                b'"' => {
                    self.at += 1;
                    break;
                }
                b'\\' => {
                    self.at += 1;
                    match self.bytes[self.at] {
                        b'n' => out.push(b'\n'),
                        b't' => out.push(b'\t'),
                        b'r' => out.push(b'\r'),
                        b'b' => out.push(8),
                        b'f' => out.push(12),
                        b'u' => {
                            let hex =
                                std::str::from_utf8(&self.bytes[self.at + 1..self.at + 5]).unwrap();
                            let code = u32::from_str_radix(hex, 16).unwrap();
                            let mut buf = [0u8; 4];
                            out.extend_from_slice(
                                char::from_u32(code)
                                    .unwrap()
                                    .encode_utf8(&mut buf)
                                    .as_bytes(),
                            );
                            self.at += 4;
                        }
                        other => out.push(other),
                    }
                    self.at += 1;
                }
                byte => {
                    out.push(byte);
                    self.at += 1;
                }
            }
        }
        out
    }

    fn value(&mut self) -> Json {
        self.ws();
        match self.bytes[self.at] {
            b'n' => {
                self.at += 4;
                Json::Null
            }
            b't' => {
                self.at += 4;
                Json::Bool(true)
            }
            b'f' => {
                self.at += 5;
                Json::Bool(false)
            }
            b'"' => Json::Str(self.string()),
            b'[' => {
                self.eat(b'[');
                let mut items = Vec::new();
                self.ws();
                if self.bytes[self.at] == b']' {
                    self.at += 1;
                    return Json::Arr(items);
                }
                loop {
                    items.push(self.value());
                    self.ws();
                    match self.bytes[self.at] {
                        b',' => self.at += 1,
                        b']' => {
                            self.at += 1;
                            break;
                        }
                        other => panic!("unexpected {other} at {}", self.at),
                    }
                }
                Json::Arr(items)
            }
            b'{' => {
                self.eat(b'{');
                let mut fields = Vec::new();
                self.ws();
                if self.bytes[self.at] == b'}' {
                    self.at += 1;
                    return Json::Obj(fields);
                }
                loop {
                    let key = self.string();
                    self.eat(b':');
                    fields.push((key, self.value()));
                    self.ws();
                    match self.bytes[self.at] {
                        b',' => self.at += 1,
                        b'}' => {
                            self.at += 1;
                            break;
                        }
                        other => panic!("unexpected {other} at {}", self.at),
                    }
                }
                Json::Obj(fields)
            }
            _ => {
                let start = self.at;
                while self.at < self.bytes.len() && !b",}] \n".contains(&self.bytes[self.at]) {
                    self.at += 1;
                }
                Json::Num(
                    std::str::from_utf8(&self.bytes[start..self.at])
                        .unwrap()
                        .parse()
                        .unwrap(),
                )
            }
        }
    }
}

fn parse_line(line: &[u8]) -> Vec<(Vec<u8>, Json)> {
    match (Parser { bytes: line, at: 0 }).value() {
        Json::Obj(fields) => fields,
        other => panic!("not an object: {other:?}"),
    }
}

fn field<'a>(fields: &'a [(Vec<u8>, Json)], name: &str) -> &'a Json {
    &fields
        .iter()
        .find(|(key, _)| key == name.as_bytes())
        .unwrap()
        .1
}

fn bytes(value: &Json) -> Vec<u8> {
    match value {
        Json::Str(s) => s.clone(),
        other => panic!("not a string: {other:?}"),
    }
}

fn opt_bytes(value: &Json) -> Option<Vec<u8>> {
    match value {
        Json::Null => None,
        other => Some(bytes(other)),
    }
}

fn num(fields: &[(Vec<u8>, Json)], name: &str) -> i64 {
    match field(fields, name) {
        Json::Num(n) => *n,
        other => panic!("not a number: {other:?}"),
    }
}

fn arr(value: &Json) -> &[Json] {
    match value {
        Json::Arr(items) => items,
        other => panic!("not an array: {other:?}"),
    }
}

/// A binding of a list as `binding_test.c`'s `jbindings()` prints it.
fn list_entries(bindings: &Bindings, side: Side) -> Vec<Json> {
    bindings
        .entries(side)
        .iter()
        .map(|b| {
            Json::Obj(vec![
                (b"host".to_vec(), Json::Str(b.host.path.clone())),
                (b"guest".to_vec(), Json::Str(b.guest.path.clone())),
                (b"subst".to_vec(), Json::Bool(b.need_substitution)),
            ])
        })
        .collect()
}

/// The `lists` object: the guest and host lists in order.
fn lists(bindings: &Bindings) -> Json {
    Json::Obj(vec![
        (
            b"guest".to_vec(),
            Json::Arr(list_entries(bindings, Side::Guest)),
        ),
        (
            b"host".to_vec(),
            Json::Arr(list_entries(bindings, Side::Host)),
        ),
    ])
}

/// The path of the binding `get_binding()` found, as the C prints it.
fn binding_path(bindings: &Bindings, side: Side, path: &[u8]) -> Option<Vec<u8>> {
    let found = bindings.get_binding(side, path)?;
    let binding = bindings.binding(side, found.position);
    Some(match side {
        Side::Guest => binding.guest.path.clone(),
        Side::Host => binding.host.path.clone(),
        Side::Pending => unreachable!(),
    })
}

/// The C status as the Rust result: 0, 1 or -errno.
fn status(result: Result<i32, i32>) -> i64 {
    match result {
        Ok(n) => n as i64,
        Err(errno) => errno as i64,
    }
}

#[test]
fn the_recorded_cases_match() {
    let mut checked = 0;

    for line in include_bytes!("oracle-cases.jsonl")
        .split(|&byte| byte == b'\n')
        .filter(|line| !line.iter().all(u8::is_ascii_whitespace))
    {
        let case = parse_line(line);
        let name = String::from_utf8_lossy(&bytes(field(&case, "name"))).into_owned();
        let mut bindings = Bindings::new();

        match field(&case, "fn") {
            Json::Str(fn_name) if fn_name == b"insert" => {
                for step in arr(field(&case, "steps")) {
                    let Json::Obj(step) = step else {
                        panic!("not an object: {step:?}")
                    };
                    let host = bytes(field(step, "host"));
                    let guest = bytes(field(step, "guest"));
                    bindings.insort_binding3(&host, &guest);
                    assert_eq!(lists(&bindings), *field(step, "lists"), "{name}");
                }
            }
            Json::Str(fn_name) if fn_name == b"lookup" => {
                for binding in arr(field(&case, "bindings")) {
                    let Json::Obj(binding) = binding else {
                        panic!("not an object: {binding:?}")
                    };
                    bindings.insort_binding3(
                        &bytes(field(binding, "host")),
                        &bytes(field(binding, "guest")),
                    );
                }
                assert_eq!(lists(&bindings), *field(&case, "lists"), "{name}");

                let path = bytes(field(&case, "path"));

                assert_eq!(
                    bindings.root().map(<[u8]>::to_vec),
                    opt_bytes(field(&case, "root")),
                    "{name}"
                );

                assert_eq!(
                    binding_path(&bindings, Side::Guest, &path),
                    opt_bytes(field(&case, "guest_binding")),
                    "{name}"
                );
                assert_eq!(
                    bindings
                        .get_path_binding(Side::Guest, &path)
                        .map(<[u8]>::to_vec),
                    opt_bytes(field(&case, "guest_path_binding")),
                    "{name}"
                );
                assert_eq!(
                    binding_path(&bindings, Side::Host, &path),
                    opt_bytes(field(&case, "host_binding")),
                    "{name}"
                );
                assert_eq!(
                    bindings
                        .get_path_binding(Side::Host, &path)
                        .map(<[u8]>::to_vec),
                    opt_bytes(field(&case, "host_path_binding")),
                    "{name}"
                );

                for (side, prefix) in [(Side::Guest, "guest"), (Side::Host, "host")] {
                    let mut buffer = path.clone();
                    let result = bindings.substitute_binding(side, &mut buffer);
                    assert_eq!(
                        status(result),
                        num(&case, &format!("{prefix}_subst_status")),
                        "{name}"
                    );
                    assert_eq!(
                        result.is_ok().then_some(buffer),
                        opt_bytes(field(&case, &format!("{prefix}_subst"))),
                        "{name}"
                    );
                }
            }
            other => panic!("unknown function {other:?}"),
        }
        checked += 1;
    }

    assert_eq!(checked, 21);
}
