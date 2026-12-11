//! The shim against a real directory: `link` and `linkat` make symlinks.

#![cfg(not(feature = "shadow"))]

use std::ffi::CString;
use std::fs;
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use link2symlink_shim_rs::{link, linkat};

/// A temporary directory removed on drop.
struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "link2symlink-shim-rs-{}-{name}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create the temporary directory");
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn cstr(path: &Path) -> CString {
    CString::new(path.as_os_str().as_bytes()).expect("no NUL in a path")
}

/// The errno of the call that just failed, as the C reads it.
fn errno() -> i32 {
    std::io::Error::last_os_error()
        .raw_os_error()
        .expect("an errno")
}

#[test]
fn link_makes_a_symlink_to_the_absolute_source() {
    let dir = TempDir::new("link");
    let source = dir.path().join("source");
    fs::write(&source, b"data").unwrap();
    let dest = dir.path().join("dest");

    let (source_c, dest_c) = (cstr(&source), cstr(&dest));
    assert_eq!(link(source_c.as_ptr(), dest_c.as_ptr()), 0);

    assert!(fs::symlink_metadata(&dest)
        .unwrap()
        .file_type()
        .is_symlink());
    assert_eq!(fs::read_link(&dest).unwrap(), source);
    assert_eq!(fs::metadata(&dest).unwrap().len(), 4);
    // A symlink, not a hard link: the source keeps its single link.
    assert_eq!(fs::metadata(&source).unwrap().nlink(), 1);
}

#[test]
fn linkat_resolves_a_relative_old_path_against_the_dirfd() {
    let dir = TempDir::new("linkat");
    let source = dir.path().join("source");
    fs::write(&source, b"data").unwrap();
    let dest = dir.path().join("dest");
    let dirfd = fs::File::open(dir.path()).unwrap();

    let old = CString::new("source").unwrap();
    let new = cstr(&dest);
    assert_eq!(
        linkat(
            dirfd.as_raw_fd(),
            old.as_ptr(),
            libc::AT_FDCWD,
            new.as_ptr(),
            0
        ),
        0
    );

    assert!(fs::symlink_metadata(&dest)
        .unwrap()
        .file_type()
        .is_symlink());
    assert_eq!(
        fs::canonicalize(&dest).unwrap(),
        fs::canonicalize(&source).unwrap()
    );
}

#[test]
fn linkat_at_empty_path_links_the_open_descriptor() {
    let dir = TempDir::new("empty-path");
    let source = dir.path().join("source");
    fs::write(&source, b"data").unwrap();
    let dest = dir.path().join("dest");
    let file = fs::File::open(&source).unwrap();

    let empty = CString::new("").unwrap();
    let new = cstr(&dest);
    assert_eq!(
        linkat(
            file.as_raw_fd(),
            empty.as_ptr(),
            libc::AT_FDCWD,
            new.as_ptr(),
            libc::AT_EMPTY_PATH
        ),
        0
    );

    let expected = fs::read_link(format!("/proc/self/fd/{}", file.as_raw_fd())).unwrap();
    assert_eq!(fs::read_link(&dest).unwrap(), expected);
    assert_eq!(
        fs::canonicalize(&dest).unwrap(),
        fs::canonicalize(&source).unwrap()
    );
}

#[test]
fn linkat_follows_the_source_with_at_symlink_follow() {
    let dir = TempDir::new("follow");
    let source = dir.path().join("source");
    fs::write(&source, b"data").unwrap();
    let alias = dir.path().join("alias");
    std::os::unix::fs::symlink(&source, &alias).unwrap();
    let dest = dir.path().join("dest");

    let old = cstr(&alias);
    let new = cstr(&dest);
    assert_eq!(
        linkat(
            libc::AT_FDCWD,
            old.as_ptr(),
            libc::AT_FDCWD,
            new.as_ptr(),
            libc::AT_SYMLINK_FOLLOW
        ),
        0
    );
    assert_eq!(
        fs::read_link(&dest).unwrap(),
        fs::canonicalize(&source).unwrap()
    );
}

#[test]
fn linkat_without_follow_links_the_symlink_itself() {
    let dir = TempDir::new("nofollow");
    let source = dir.path().join("source");
    fs::write(&source, b"data").unwrap();
    let alias = dir.path().join("alias");
    std::os::unix::fs::symlink(&source, &alias).unwrap();
    let dest = dir.path().join("dest");

    let old = cstr(&alias);
    let new = cstr(&dest);
    assert_eq!(
        linkat(
            libc::AT_FDCWD,
            old.as_ptr(),
            libc::AT_FDCWD,
            new.as_ptr(),
            0
        ),
        0
    );
    assert_eq!(fs::read_link(&dest).unwrap(), alias);
}

#[test]
fn link_of_a_directory_makes_a_symlink_where_a_hard_link_would_fail_with_eperm() {
    let dir = TempDir::new("directory");
    let sub = dir.path().join("sub");
    fs::create_dir(&sub).unwrap();
    let dest = dir.path().join("dest");

    let (sub_c, dest_c) = (cstr(&sub), cstr(&dest));
    // link(2) on a directory fails with EPERM; the shim falls back to a symlink.
    assert_eq!(link(sub_c.as_ptr(), dest_c.as_ptr()), 0);
    assert_eq!(fs::read_link(&dest).unwrap(), sub);
    assert!(fs::metadata(&dest).unwrap().is_dir());
}

#[test]
fn link_of_a_missing_source_fails_with_enoent() {
    let dir = TempDir::new("missing");
    let source = dir.path().join("missing");
    let dest = dir.path().join("dest");

    let (source_c, dest_c) = (cstr(&source), cstr(&dest));
    assert_eq!(link(source_c.as_ptr(), dest_c.as_ptr()), -1);
    assert_eq!(errno(), libc::ENOENT);
    assert!(fs::symlink_metadata(&dest).is_err());
}

#[test]
fn link_fails_when_the_destination_exists() {
    let dir = TempDir::new("exists");
    let source = dir.path().join("source");
    fs::write(&source, b"data").unwrap();
    let dest = dir.path().join("dest");
    fs::write(&dest, b"other").unwrap();

    let (source_c, dest_c) = (cstr(&source), cstr(&dest));
    assert_eq!(link(source_c.as_ptr(), dest_c.as_ptr()), -1);
    assert_eq!(errno(), libc::EEXIST);
}
