//! Replays the cases the real C recorded (`tests/oracle-cases.jsonl`, made by
//! `oracle-harness/run.sh` with `elfo.c`) against the Rust port.

use elf_rs::elf;
use elf_rs::port;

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
    fields
        .iter()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value)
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

/// Writes the temporary ELF file in the state the case names, byte for byte
/// as `elfo.c`'s `write_setup()` does.
fn write_setup(path: &std::path::Path, setup: &str) {
    fn header64(kind: u16, machine: u16, phoff: u64, phentsize: u16, phnum: u16) -> Vec<u8> {
        let mut bytes = vec![0u8; elf::ELF_HEADER64_SIZE];
        bytes[0] = 0x7f;
        bytes[1..4].copy_from_slice(b"ELF");
        bytes[4] = elf::ELFCLASS64;
        bytes[16..18].copy_from_slice(&kind.to_le_bytes());
        bytes[18..20].copy_from_slice(&machine.to_le_bytes());
        bytes[32..40].copy_from_slice(&phoff.to_le_bytes());
        bytes[54..56].copy_from_slice(&phentsize.to_le_bytes());
        bytes[56..58].copy_from_slice(&phnum.to_le_bytes());
        bytes
    }
    fn program_header64(kind: u32, flags: u32, offset: u64) -> Vec<u8> {
        let mut bytes = vec![0u8; elf::PROGRAM_HEADER64_SIZE];
        bytes[0..4].copy_from_slice(&kind.to_le_bytes());
        bytes[4..8].copy_from_slice(&flags.to_le_bytes());
        bytes[8..16].copy_from_slice(&offset.to_le_bytes());
        bytes
    }

    let bytes = match setup {
        "two-headers" => {
            let mut bytes = header64(3, 183, 64, 56, 2);
            bytes.extend(program_header64(1, 5, 0));
            bytes.extend(program_header64(3, 4, 4096));
            bytes
        }
        "one-header" => {
            let mut bytes = header64(3, 183, 64, 56, 2);
            bytes.extend(program_header64(1, 5, 0));
            bytes
        }
        "bad-phentsize" => {
            let mut bytes = header64(3, 183, 64, 7, 2);
            bytes.extend(program_header64(1, 5, 0));
            bytes
        }
        "big-phnum" => {
            // Not refused by the C's `>= 0xffff` check, but the file is short.
            let mut bytes = header64(3, 183, 64, 56, 0xfffe);
            bytes.extend(program_header64(1, 5, 0));
            bytes
        }
        "many-headers" => {
            let mut bytes = header64(3, 183, 64, 56, 17);
            for i in 0..17u32 {
                bytes.extend(program_header64(
                    1,
                    if i % 2 == 1 { 4 } else { 5 },
                    u64::from(i) * 8,
                ));
            }
            bytes
        }
        "phoff-past-end" => header64(3, 183, 1 << 20, 56, 2),
        "no-headers" => header64(3, 183, 64, 56, 0),
        "class32" => {
            let mut bytes = vec![0u8; elf::ELF_HEADER32_SIZE];
            bytes[0] = 0x7f;
            bytes[1..4].copy_from_slice(b"ELF");
            bytes[4] = elf::ELFCLASS32;
            bytes[16..18].copy_from_slice(&2u16.to_le_bytes());
            bytes[18..20].copy_from_slice(&3u16.to_le_bytes());
            bytes[28..32].copy_from_slice(&52u32.to_le_bytes());
            bytes[42..44].copy_from_slice(&32u16.to_le_bytes());
            bytes[44..46].copy_from_slice(&1u16.to_le_bytes());
            let mut ph = vec![0u8; elf::PROGRAM_HEADER32_SIZE];
            ph[0..4].copy_from_slice(&1u32.to_le_bytes());
            ph[24..28].copy_from_slice(&6u32.to_le_bytes());
            ph[4..8].copy_from_slice(&8u32.to_le_bytes());
            bytes.extend(ph);
            bytes
        }
        "unknown-class" => {
            let mut bytes = header64(0, 0, 0, 0, 0);
            bytes[4] = 9;
            bytes
        }
        "script" => b"#!/bin/sh\necho hi\n".to_vec(),
        "truncated" => header64(0, 0, 0, 0, 0)[..16].to_vec(),
        other => panic!("unknown setup {other}"),
    };
    std::fs::write(path, bytes).unwrap();
}

/// One answer of the C: the exit status and the program headers it printed.
fn run(case: &[(String, Json)], path: &std::path::Path) -> (i32, Vec<(u32, u32, u64)>) {
    let stop_at = match field(case, "args") {
        Some(Json::Arr(args)) if args.len() > 1 => match &args[1] {
            Json::Num(n) => n.parse::<usize>().unwrap(),
            _ => 0,
        },
        _ => 0,
    };
    let mut elf_header = elf::ElfHeader::default();
    match port::open_elf(path.as_os_str().as_encoded_bytes(), &mut elf_header) {
        Ok(mut file) => {
            let mut seen = Vec::new();
            let ok = match port::iterate_program_headers(&mut file, &elf_header, |_, header| {
                // The oracle keeps the first 8, as its C array does.
                if seen.len() < 8 {
                    seen.push((header.p_type, header.p_flags, header.p_offset));
                }
                if seen.len() == stop_at { 42 } else { 0 }
            }) {
                Ok(status) => status,
                Err(status) => status,
            };
            if field(case, "fn") == Some(&Json::Str("open_elf".to_string())) {
                assert_num(case, "class", u64::from(elf_header.e_ident[elf::EI_CLASS]));
                assert_num(case, "type", u64::from(elf_header.e_type));
                assert_num(case, "machine", u64::from(elf_header.e_machine));
                assert_num(case, "phnum", u64::from(elf_header.e_phnum));
                assert_num(case, "phentsize", u64::from(elf_header.e_phentsize));
                // The open case's answer is the descriptor (0 if it worked).
                return (0, seen);
            }
            (ok, seen)
        }
        Err(status) => (status, Vec::new()),
    }
}

fn assert_num(case: &[(String, Json)], name: &str, got: u64) {
    if let Some(Json::Num(wanted)) = field(case, name) {
        assert_eq!(got.to_string(), *wanted, "{case:?}");
    }
}

fn num(case: &[(String, Json)], name: &str) -> i64 {
    match field(case, name) {
        Some(Json::Num(n)) => n.parse().unwrap(),
        other => panic!("no number {name}: {other:?}"),
    }
}

fn strings(case: &[(String, Json)], name: &str) -> Vec<String> {
    match field(case, name) {
        Some(Json::Arr(items)) => items
            .iter()
            .map(|item| match item {
                Json::Num(n) => n.clone(),
                Json::Str(s) => s.clone(),
                other => panic!("not a number: {other:?}"),
            })
            .collect(),
        other => panic!("no array {name}: {other:?}"),
    }
}

#[test]
fn the_recorded_cases_match() {
    let cases = include_str!("oracle-cases.jsonl");
    let dir = std::env::temp_dir().join(format!("elf-rs-replay-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("elf-fi-NNNN");
    let mut checked = 0;

    for line in cases.lines().filter(|line| !line.trim().is_empty()) {
        let case = parse_object(line);
        let Some(Json::Arr(args)) = field(&case, "args") else {
            panic!("no args in {line}")
        };
        let Json::Str(wanted) = &args[0] else {
            panic!("no path in {line}")
        };
        let target = if wanted.contains("elf-fi-NNNN") {
            if let Some(Json::Str(setup)) = field(&case, "setup") {
                write_setup(&path, setup);
            }
            path.clone()
        } else if wanted == "/nonexistent-elf-xyz" {
            // The same answer everywhere.
            std::path::PathBuf::from(wanted)
        } else if wanted == "/etc/passwd" || wanted == "/tmp" {
            // Same answer for a file that is not ELF (or a directory), if it
            // is there at all.
            if !std::path::Path::new(wanted).exists() {
                continue;
            }
            std::path::PathBuf::from(wanted)
        } else {
            // A binary of the machine the C ran on: not the same file here.
            continue;
        };

        let (ok, seen) = run(&case, &target);
        assert_eq!(ok as i64, num(&case, "ok"), "{line}");
        if field(&case, "fn") == Some(&Json::Str("iterate".to_string())) {
            assert_eq!(seen.len() as i64, num(&case, "count"), "{line}");
            if field(&case, "types").is_some() {
                let types: Vec<String> = seen.iter().map(|entry| entry.0.to_string()).collect();
                let flags: Vec<String> = seen.iter().map(|entry| entry.1.to_string()).collect();
                let offsets: Vec<String> = seen.iter().map(|entry| entry.2.to_string()).collect();
                assert_eq!(types, strings(&case, "types"), "{line}");
                assert_eq!(flags, strings(&case, "flags"), "{line}");
                assert_eq!(offsets, strings(&case, "offsets"), "{line}");
            }
        }
        checked += 1;
    }

    std::fs::remove_dir_all(&dir).unwrap();
    assert!(checked > 0);
}
