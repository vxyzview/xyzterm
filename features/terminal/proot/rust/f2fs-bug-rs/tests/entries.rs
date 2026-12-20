//! Tests of the f2fs probe against real temporary directories, and of its
//! error paths with an injected `open(2)`.

use f2fs_bug_rs::{
    F2fsWorkaround, OpenMode, ProbeOutcome, TempDirectory, basename, dirname, probe_f2fs_bug,
    probe_f2fs_bug_with, should_skip_file_access_due_to_f2fs_bug,
};
use std::path::{Path, PathBuf};

/// A temporary directory under the system's, removed on drop.
struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        let mut path = std::env::temp_dir();
        for attempt in 0..1000 {
            let candidate = path.join(format!(
                "f2fs-rs-test-{label}-{}-{attempt}",
                std::process::id()
            ));
            if std::fs::create_dir(&candidate).is_ok() {
                path = candidate;
                return TempDir { path };
            }
        }
        panic!("no temporary directory");
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

#[test]
fn a_case_sensitive_filesystem_is_clean() {
    let base = TempDir::new("clean");
    let outcome = probe_f2fs_bug(base.path());
    // The test filesystem is case-sensitive: aa, Aa and aA are distinct.
    assert_eq!(outcome, ProbeOutcome::Clean);
    assert!(!outcome.is_bug());
    // The probe directory is removed.
    assert_eq!(std::fs::read_dir(base.path()).unwrap().count(), 0);
}

#[test]
fn a_case_insensitive_filesystem_detects_the_bug() {
    let base = TempDir::new("insensitive");
    // Simulate the f2fs bug: the exclusive creates see distinct names (so the
    // probe goes past the plain case-insensitivity check), but a later
    // O_CREAT of another case of an existing name fails with EEXIST.
    let mut names: Vec<String> = Vec::new();
    let mut open = |path: &Path, mode: OpenMode| -> Result<(), i32> {
        let name = path.file_name().unwrap().to_str().unwrap().to_string();
        let lower = name.to_ascii_lowercase();
        match mode {
            OpenMode::Exclusive => {
                names.push(name);
                Ok(())
            }
            OpenMode::Create if names.iter().any(|n| n.to_ascii_lowercase() == lower) => {
                Err(17) // EEXIST
            }
            OpenMode::Create => {
                names.push(name);
                Ok(())
            }
        }
    };
    let outcome = probe_f2fs_bug_with(base.path(), &mut open);
    // The second file succeeded (different case is tolerated), so the third
    // found an existing name under another case.
    assert_eq!(outcome, ProbeOutcome::BugDetected);
    assert!(outcome.is_bug());
}

#[test]
fn the_first_file_failure_is_reported() {
    let base = TempDir::new("first");
    let mut open = |_: &Path, _: OpenMode| -> Result<(), i32> { Err(13) }; // EACCES
    let outcome = probe_f2fs_bug_with(base.path(), &mut open);
    assert_eq!(
        outcome,
        ProbeOutcome::Diagnostics(vec![
            "Unable to create first file for f2fs bug probe".to_string()
        ])
    );
}

#[test]
fn the_second_file_failure_reports_case_insensitivity() {
    let base = TempDir::new("second");
    let mut count = 0;
    let mut open = |_: &Path, _: OpenMode| -> Result<(), i32> {
        count += 1;
        if count == 2 { Err(17) } else { Ok(()) } // EEXIST
    };
    let outcome = probe_f2fs_bug_with(base.path(), &mut open);
    let ProbeOutcome::Diagnostics(messages) = outcome else {
        panic!("expected diagnostics");
    };
    assert_eq!(messages.len(), 1);
    assert!(messages[0].starts_with("Looks like there is case-insensitive file system in "));
}

#[test]
fn an_unexpected_third_file_errno_is_reported() {
    let base = TempDir::new("third");
    let mut count = 0;
    let mut open = |_: &Path, _: OpenMode| -> Result<(), i32> {
        count += 1;
        if count == 3 { Err(13) } else { Ok(()) } // EACCES
    };
    let outcome = probe_f2fs_bug_with(base.path(), &mut open);
    assert_eq!(
        outcome,
        ProbeOutcome::Diagnostics(vec![
            "f2fs bug probe failed to open third file with different errno than expected (errno=13)"
                .to_string()
        ])
    );
}

#[test]
fn a_missing_base_directory_is_reported() {
    let base = Path::new("/nonexistent-f2fs-base-xyz");
    let outcome = probe_f2fs_bug(base);
    assert_eq!(
        outcome,
        ProbeOutcome::Diagnostics(vec![
            "Unable to create temp directory for f2fs bug probe".to_string()
        ])
    );
}

#[test]
fn a_file_as_base_directory_is_reported() {
    let base = TempDir::new("file-base");
    let file = base.path().join("file");
    std::fs::write(&file, b"").unwrap();
    let outcome = probe_f2fs_bug(&file);
    assert_eq!(
        outcome,
        ProbeOutcome::Diagnostics(vec![
            "Unable to create temp directory for f2fs bug probe".to_string()
        ])
    );
}

#[test]
fn an_unwritable_base_directory_is_reported() {
    use std::os::unix::fs::PermissionsExt;

    let base = TempDir::new("readonly-base");
    let locked = base.path().join("locked");
    std::fs::create_dir(&locked).unwrap();
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o500)).unwrap();
    let outcome = probe_f2fs_bug(&locked);
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o700)).unwrap();

    if nix_is_root() {
        // root ignores the directory mode: nothing failed, note it.
        assert_ne!(outcome, ProbeOutcome::BugDetected);
    } else {
        assert_eq!(
            outcome,
            ProbeOutcome::Diagnostics(vec![
                "Unable to create temp directory for f2fs bug probe".to_string()
            ])
        );
    }
}

fn nix_is_root() -> bool {
    std::process::Command::new("id")
        .arg("-u")
        .output()
        .map(|out| String::from_utf8_lossy(&out.stdout).trim() == "0")
        .unwrap_or(false)
}

#[test]
fn the_workaround_skips_only_unlisted_names() {
    // The environment is process-wide: this is the one test using it.
    let base = TempDir::new("workaround");
    let existing = base.path().join("listed");
    std::fs::write(&existing, b"").unwrap();

    // Without the workaround nothing is skipped.
    let disabled = F2fsWorkaround::detect(base.path()).0;
    assert!(!disabled.is_enabled());
    assert!(!should_skip_file_access_due_to_f2fs_bug(
        &disabled, &existing
    ));

    // PROOT_F2FS_WORKAROUND=1 forces it on, without a probe.
    // SAFETY: no other test of this binary reads or writes the variable.
    unsafe {
        std::env::set_var("PROOT_F2FS_WORKAROUND", "1");
    }
    let (enabled, outcome) = F2fsWorkaround::detect(base.path());
    // SAFETY: as above.
    unsafe {
        std::env::remove_var("PROOT_F2FS_WORKAROUND");
    }
    assert!(enabled.is_enabled());
    assert_eq!(outcome, None);
    // A listed name is passed to the kernel.
    assert!(!should_skip_file_access_due_to_f2fs_bug(
        &enabled, &existing
    ));
    // An unlisted one is not.
    assert!(should_skip_file_access_due_to_f2fs_bug(
        &enabled,
        &base.path().join("missing")
    ));
    // An unlistable directory is not skipped either.
    assert!(!should_skip_file_access_due_to_f2fs_bug(
        &enabled,
        Path::new("/nonexistent-f2fs-base-xyz/missing")
    ));
}

#[test]
fn temp_directory_removes_itself() {
    let base = TempDir::new("guard");
    let temp = TempDirectory::create(base.path()).unwrap();
    assert!(temp.path().is_dir());
    let path = temp.path().to_path_buf();
    drop(temp);
    assert!(!path.exists());
}

#[test]
fn dirname_and_basename_match_libc() {
    // The values of musl/glibc's dirname()/basename() on these inputs.
    let cases: &[(&str, &str, &str)] = &[
        ("/a/b/c", "/a/b", "c"),
        ("/a/b/", "/a", "b"),
        ("/a", "/", "a"),
        ("/", "/", "/"),
        ("", ".", "."),
        ("a", ".", "a"),
        ("//a//b//", "//a", "b"),
        ("a/b", "a", "b"),
        ("a//b", "a", "b"),
    ];
    for (path, directory, name) in cases {
        assert_eq!(dirname(Path::new(path)), Path::new(directory), "{path}");
        assert_eq!(basename(Path::new(path)), *name, "{path}");
    }
}
