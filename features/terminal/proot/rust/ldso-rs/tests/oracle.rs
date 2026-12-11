//! Replays `oracle-cases.jsonl`, recorded from the real C `execve/ldso.c` by
//! `oracle-harness/run.sh` with `ldso_harness.c`:
//! `{"fn": ..., "args": [...], "ok": ..., "out": ...}` per case.

use ldso_rs::port::{
    ARG_MAX, StringArray, Tracee, add_host_ldso_paths, add_xpaths, is_env_name, ldso_env_passthru,
};
use std::io::{Cursor, Read, Seek, SeekFrom};

/// A reader whose seek fails the way lseek(2) does on a pipe.
struct FailingSeek<R>(R);

impl<R: Read> Read for FailingSeek<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.0.read(buf)
    }
}

impl<R> Seek for FailingSeek<R> {
    fn seek(&mut self, _: SeekFrom) -> std::io::Result<u64> {
        Err(std::io::Error::from_raw_os_error(29)) // ESPIPE
    }
}

/// A reader whose read fails the way read(2) does on a write-only file.
struct FailingRead<R>(R);

impl<R: Read> Read for FailingRead<R> {
    fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
        Err(std::io::Error::from_raw_os_error(9)) // EBADF
    }
}

impl<R: Seek> Seek for FailingRead<R> {
    fn seek(&mut self, position: SeekFrom) -> std::io::Result<u64> {
        self.0.seek(position)
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Json {
    Null,
    Bool(bool),
    Num(i64),
    Str(String),
    Arr(Vec<Json>),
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

    fn string(&mut self) -> String {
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
        String::from_utf8(out).unwrap()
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

/// One JSON object line as its fields, in order.
fn parse_object(line: &str) -> Vec<(String, Json)> {
    let mut parser = Parser {
        bytes: line.as_bytes(),
        at: 0,
    };
    parser.eat(b'{');
    let mut fields = Vec::new();
    loop {
        let key = parser.string();
        parser.eat(b':');
        fields.push((key, parser.value()));
        parser.ws();
        match parser.bytes[parser.at] {
            b',' => parser.at += 1,
            b'}' => break,
            other => panic!("unexpected {other} at {}", parser.at),
        }
    }
    fields
}

fn field<'a>(fields: &'a [(String, Json)], name: &str) -> &'a Json {
    &fields.iter().find(|(key, _)| key == name).unwrap().1
}

fn opt_field<'a>(fields: &'a [(String, Json)], name: &str) -> Option<&'a Json> {
    fields
        .iter()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value)
}

fn num(fields: &[(String, Json)], name: &str) -> i64 {
    match field(fields, name) {
        Json::Num(n) => *n,
        other => panic!("not a number: {other:?}"),
    }
}

/// A JSON string as the C bytes: the recorded strings are UTF-8.
fn bytes(value: &Json) -> Vec<u8> {
    match value {
        Json::Str(s) => s.clone().into_bytes(),
        other => panic!("not a string: {other:?}"),
    }
}

fn opt_bytes(value: &Json) -> Option<Vec<u8>> {
    match value {
        Json::Null => None,
        other => Some(bytes(other)),
    }
}

fn array(value: &Json) -> Vec<Option<Vec<u8>>> {
    match value {
        Json::Arr(items) => items.iter().map(opt_bytes).collect(),
        other => panic!("not an array: {other:?}"),
    }
}

fn json_opt(value: Option<Vec<u8>>) -> Json {
    match value {
        None => Json::Null,
        Some(bytes) => Json::Str(String::from_utf8(bytes).unwrap()),
    }
}

/// Expands the tokens `ldso_harness.c` printed instead of huge arguments.
fn expand(text: &[u8]) -> Vec<u8> {
    match text {
        b"<huge-abs>" => [b"/".as_slice(), &vec![b'a'; ARG_MAX - 1]].concat(),
        b"<huge-rel>" => vec![b'a'; ARG_MAX - 1],
        b"<huge-init>" => vec![b'a'; ARG_MAX - 2],
        b"<huge-list>" => {
            let mut out = Vec::new();
            for i in 0..200 {
                if i > 0 {
                    out.push(b':');
                }
                out.extend_from_slice(&[b'a'; 1000]);
            }
            out
        }
        other => other.to_vec(),
    }
}

#[test]
fn the_recorded_cases_match() {
    let mut checked = 0;

    for line in include_str!("oracle-cases.jsonl")
        .lines()
        .filter(|line| !line.trim().is_empty())
    {
        let case = parse_object(line);
        match field(&case, "fn") {
            Json::Str(fn_name) if fn_name == "is_env_name" => {
                let Json::Arr(args) = field(&case, "args") else {
                    panic!("no args: {line}")
                };
                let got = is_env_name(Some(&bytes(&args[0])), Some(&bytes(&args[1])));
                assert_eq!(Json::Bool(got), *field(&case, "ok"), "{line}");
            }
            Json::Str(fn_name) if fn_name == "ldso_env_passthru" => {
                let tracee = Tracee {
                    host_ldso_paths: opt_bytes(field(&case, "host")),
                    guest_ldso_paths: opt_bytes(field(&case, "guest")),
                };
                let mut envp = StringArray(array(field(&case, "envp")));
                let mut argv = StringArray(array(field(&case, "argv")));
                let define = bytes(field(&case, "define"));
                let undefine = bytes(field(&case, "undefine"));
                let offset = num(&case, "offset") as usize;

                let status =
                    ldso_env_passthru(&tracee, &mut envp, &mut argv, &define, &undefine, offset);
                assert_eq!(status as i64, num(&case, "ok"), "{line}");
                assert_eq!(
                    Json::Arr(envp.0.iter().cloned().map(json_opt).collect()),
                    *field(&case, "out_envp"),
                    "{line}"
                );
                assert_eq!(
                    Json::Arr(argv.0.iter().cloned().map(json_opt).collect()),
                    *field(&case, "out_argv"),
                    "{line}"
                );
            }
            Json::Str(fn_name) if fn_name == "add_host_ldso_paths" => {
                let mut out = expand(&bytes(field(&case, "init")));
                let status = add_host_ldso_paths(&mut out, &expand(&bytes(field(&case, "paths"))));
                let expected = num(&case, "ok");
                match status {
                    Ok(()) => {
                        assert_eq!(expected, 0, "{line}");
                        if let Some(Json::Str(text)) = opt_field(&case, "out") {
                            assert_eq!(out, text.clone().into_bytes(), "{line}");
                        }
                        if let Some(wanted) = opt_field(&case, "outlen") {
                            assert_eq!(Json::Num(out.len() as i64), *wanted, "{line}");
                        }
                    }
                    Err(code) => assert_eq!(code as i64, expected, "{line}"),
                }
            }
            Json::Str(fn_name) if fn_name == "add_xpaths" => {
                let mut xpaths = opt_bytes(field(&case, "init"));
                let content = match opt_field(&case, "content") {
                    Some(Json::Str(text)) => text.clone().into_bytes(),
                    _ => Vec::new(),
                };
                let Json::Arr(calls) = field(&case, "calls") else {
                    panic!("no calls: {line}")
                };
                let mut status = 0;
                for call in calls {
                    let Json::Num(offset) = call else {
                        panic!("not an offset: {call:?}")
                    };
                    // A pipe or a write-only file is not seekable/readable, so
                    // replay it with the errno the C lseek(2)/read(2) gave.
                    let mut reader = Cursor::new(content.clone());
                    match opt_field(&case, "fd") {
                        Some(Json::Str(kind)) if kind == "pipe" => {
                            // lseek on a pipe fails with ESPIPE.
                            assert_eq!(
                                add_xpaths(
                                    &mut FailingSeek(&mut reader),
                                    *offset as u64,
                                    &mut xpaths
                                ),
                                Err(-29)
                            );
                            status = -29;
                            break;
                        }
                        Some(Json::Str(kind)) if kind == "write-only" => {
                            // read on a write-only descriptor fails with EBADF.
                            assert_eq!(
                                add_xpaths(
                                    &mut FailingRead(&mut reader),
                                    *offset as u64,
                                    &mut xpaths
                                ),
                                Err(-1)
                            );
                            status = -1;
                            break;
                        }
                        _ => {}
                    }
                    match add_xpaths(&mut reader, *offset as u64, &mut xpaths) {
                        Ok(()) => status = 0,
                        Err(code) => {
                            status = code;
                            break;
                        }
                    }
                }
                assert_eq!(status as i64, num(&case, "ok"), "{line}");
                if status == 0 {
                    assert_eq!(
                        xpaths.map(|out| Json::Str(String::from_utf8(out).unwrap())),
                        opt_field(&case, "out").cloned(),
                        "{line}"
                    );
                }
            }
            other => panic!("unknown function {other:?}"),
        }
        checked += 1;
    }

    assert_eq!(checked, 46);
}
