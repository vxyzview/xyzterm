//! Replays `cases.jsonl`, recorded from the real C `compare_paths()` of
//! path/path.c by rust-anything, and the boundary cases below, whose expected
//! answers are the C ones read from the source (the recorded file itself is
//! left as rust-anything wrote it, so its recorded-from.json checksum holds).
//!
//! The recorded crashes are the C asserts on empty paths: the C aborts there,
//! this port just answers `PathsAreNotComparable`.

use path_rs::port::{Comparison, compare_paths};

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

/// Replays `tests/pathpath-cases.jsonl`, recorded from the real C `which()`,
/// `realpath2()` and `getcwd2()` (path/path.c) in the nominal case, with no
/// tracee: the guest file-system is the host one. The tree the oracle made is
/// made again below this machine's temporary directory, and the test runs
/// inside it, as the oracle did.
#[test]
fn the_path_helpers_match_the_c() {
    // The C works relatively to its current directory: this test changes it,
    // so no other test may run at the same time.
    static LOCK: std::sync::OnceLock<std::sync::Mutex<()>> = std::sync::OnceLock::new();
    let _guard = LOCK
        .get_or_init(|| std::sync::Mutex::new(()))
        .lock()
        .unwrap_or_else(|error| error.into_inner());

    // A fresh tree per run: realpath2() canonicalizes what it returns, so
    // the replay must not reuse a path whose old form is still cached.
    let dir = std::env::temp_dir().join(format!("pp-fi-replay-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("dir")).unwrap();
    std::fs::write(dir.join("plain"), b"").unwrap();
    std::fs::write(dir.join("exec"), b"").unwrap();
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir.join("plain"), std::fs::Permissions::from_mode(0o644)).unwrap();
        std::fs::set_permissions(dir.join("exec"), std::fs::Permissions::from_mode(0o755))
            .unwrap();
    }
    std::os::unix::fs::symlink("exec", dir.join("link")).unwrap();
    std::os::unix::fs::symlink("missing", dir.join("broken")).unwrap();
    let base = std::fs::canonicalize(&dir).unwrap();
    let base = base.to_string_lossy().into_owned();

    /// Put the environment back when the test ends.
    struct Restore {
        cwd: std::path::PathBuf,
        path: Option<std::ffi::OsString>,
    }
    impl Drop for Restore {
        fn drop(&mut self) {
            let _ = std::env::set_current_dir(&self.cwd);
            // SAFETY: the lock above keeps this the only test touching the
            // environment while it runs.
            unsafe {
                match self.path.take() {
                    Some(path) => std::env::set_var("PATH", path),
                    None => std::env::remove_var("PATH"),
                }
            }
        }
    }
    let _restore = Restore {
        cwd: std::env::current_dir().unwrap(),
        path: std::env::var_os("PATH"),
    };
    std::env::set_current_dir(&base).unwrap();
    // The oracle searched in the tree it made; so does this replay.
    // SAFETY: the lock above keeps this the only test touching the environment.
    unsafe { std::env::set_var("PATH", &base) };

    let mut checked = 0;
    for line in include_str!("pathpath-cases.jsonl")
        .lines()
        .filter(|l| !l.trim().is_empty())
    {
        let fields = parse_object(line);
        let get = |name: &str| fields.iter().find(|(k, _)| k == name).unwrap().1.clone();
        let Json::Arr(args) = get("args") else {
            panic!("no args in {line}")
        };
        let text = |value: &Json| match value {
            Json::Str(text) => text.clone(),
            Json::Null => String::new(),
            other => panic!("unexpected arg {other:?} in {line}"),
        };
        let want = match get("ok") {
            Json::Num(ok) if ok == "0" => Ok(remap(&text(&get("out")), &base)),
            Json::Num(ok) => Err(ok.parse::<i32>().unwrap()),
            other => panic!("unexpected ok {other:?} in {line}"),
        };
        let got = match get("fn") {
            Json::Str(function) if function == "which" => {
                // The command may name the oracle's tree: replay it in ours.
                let command = remap(&text(&args[0]), &base);
                let paths = match &args[1] {
                    Json::Null => None,
                    other => Some(remap(&text(other), &base)),
                };
                match path_rs::port::which(paths.as_deref(), &command) {
                    Ok(guest) => Ok(remap(&guest, &base)),
                    Err((code, _guest)) => Err(code),
                }
            }
            Json::Str(function) if function == "realpath2" => {
                let deref = matches!(&args[1], Json::Bool(true));
                path_rs::port::realpath2(text(&args[0]).as_bytes(), deref)
                    .map(|out| String::from_utf8_lossy(&out).into_owned())
            }
            Json::Str(function) if function == "getcwd2" => {
                path_rs::port::getcwd2().map(|out| String::from_utf8_lossy(&out).into_owned())
            }
            other => panic!("unknown function {other:?}"),
        };
        assert_eq!(got, want, "{line}");
        checked += 1;
    }
    assert_eq!(checked, 61, "every recorded case was replayed");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The temporary directory the oracle ran in, recorded verbatim in the cases.
const ORACLE_TMP: &str = "/data/user/0/com.xyzterm.app/tmp";

/// A recorded path with the oracle's temporary directory (and its random
/// `pp-fi-XXXXXX` tree) replaced by `base`, this replay's.
fn remap(path: &str, base: &str) -> String {
    let Some(rest) = path.strip_prefix(ORACLE_TMP) else {
        return path.to_string();
    };
    // The temporary directory itself maps to base's parent, since base is the
    // oracle's `pp-fi-XXXXXX` tree.
    let parent = std::path::Path::new(base)
        .parent()
        .unwrap()
        .to_string_lossy();
    if rest.is_empty() {
        return parent.into_owned();
    }
    let Some(rest) = rest.strip_prefix('/') else {
        return path.to_string();
    };
    let below = rest.split_once('/').map(|(_, below)| format!("/{below}"));
    format!("{base}{}", below.unwrap_or_default())
}
