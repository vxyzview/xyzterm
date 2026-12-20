//! Replays `temp-entries.jsonl`, the profile the real C helpers of path/temp.c
//! produced (see rust/HANDOFF.md): each line is one helper and what it did.

use std::os::unix::fs::MetadataExt;

#[test]
fn the_c_profile_is_kept() {
    // One test: PROOT_TMP_DIR is process-wide.
    // Canonical like the crate's PROOT_TMP_DIR handling: on Android temp_dir()
    // is /data/user/0/..., a link to /data/data/...
    let base = std::fs::canonicalize(std::env::temp_dir())
        .unwrap()
        .join(format!("tcreate-replay-{}", std::process::id()));
    std::fs::create_dir_all(&base).unwrap();
    // SAFETY: the one test of this binary, so no other thread reads the
    // environment while it changes.
    unsafe { std::env::set_var("PROOT_TMP_DIR", &base) };

    let cases = include_str!("temp-entries.jsonl");
    let mut checked = 0;
    for line in cases.lines().filter(|l| !l.trim().is_empty()) {
        let name = line
            .split("\"fn\":\"")
            .nth(1)
            .unwrap()
            .split('"')
            .next()
            .unwrap();
        match name {
            "create_temp_name" => {
                // A template: the XXXXXX stays for mkdtemp/mkstemp to fill in.
                let template = path_temp_rs::create_temp_name("name");
                assert_eq!(
                    template,
                    format!("{}/name-{}-XXXXXX", base.display(), std::process::id())
                );
                assert!(
                    !std::path::Path::new(&template).exists(),
                    "nothing is created"
                );
            }
            "create_temp_directory" => {
                let entry = path_temp_rs::create_temp_directory("dir").unwrap();
                assert_shape(entry.path().to_str().unwrap(), &base, "dir");
                let metadata = std::fs::metadata(entry.path()).unwrap();
                assert!(metadata.is_dir());
                assert_eq!(metadata.mode() & 0o7777, 0o700);
                let path = entry.path().to_path_buf();
                drop(entry);
                assert!(!path.exists(), "removed on drop");
            }
            "create_temp_file" => {
                let entry = path_temp_rs::create_temp_file("file").unwrap();
                assert_shape(entry.path().to_str().unwrap(), &base, "file");
                let metadata = std::fs::metadata(entry.path()).unwrap();
                assert!(metadata.is_file());
                assert_eq!(metadata.mode() & 0o7777, 0o600);
                let path = entry.path().to_path_buf();
                drop(entry);
                assert!(!path.exists(), "removed on drop");
            }
            "open_temp_file" => {
                use std::io::Write;
                let (entry, mut file) = path_temp_rs::open_temp_file("open").unwrap();
                assert_shape(entry.path().to_str().unwrap(), &base, "open");
                file.write_all(b"stream-data").unwrap();
                file.flush().unwrap();
                assert_eq!(
                    std::fs::read_to_string(entry.path()).unwrap(),
                    "stream-data"
                );
            }
            other => panic!("unknown helper {other}"),
        }
        checked += 1;
    }

    // SAFETY: as above.
    unsafe { std::env::remove_var("PROOT_TMP_DIR") };
    std::fs::remove_dir_all(&base).unwrap();
    assert_eq!(checked, 4, "every recorded helper was replayed");
}

/// `"<base>/<prefix>-<pid>-XXXXXX"`: the C shape, normalized.
fn assert_shape(path: &str, base: &std::path::Path, prefix: &str) {
    let rest = path.strip_prefix(base.to_str().unwrap()).unwrap();
    let rest = rest.strip_prefix('/').unwrap();
    // The pid is the one the name was made with: this test binary's.
    let pid = std::path::Path::new(path)
        .file_name()
        .unwrap()
        .to_str()
        .unwrap()
        .split('-')
        .nth(1)
        .unwrap()
        .to_string();
    let stem = format!("{prefix}-{pid}-");
    let suffix = rest.strip_prefix(&stem).unwrap_or_else(|| panic!("{path}"));
    assert_eq!(suffix.len(), 6, "XXXXXX is six characters: {path}");
    assert!(suffix.chars().all(|c| c.is_ascii_hexdigit()), "{path}");
}
