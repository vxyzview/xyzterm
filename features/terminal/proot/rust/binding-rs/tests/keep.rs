//! Tests of keep_bound_file().

use binding_rs::keep_bound_file::{get_tmpfs, hold_tmpfs, keep_bound_file, KeepHost, Tmpfs};
use binding_rs::{Bindings, Side};

#[derive(Default)]
struct Host {
    bindings: Bindings,
    /// The bindings of the other tracees.
    others: Vec<Bindings>,
    /// Whether lstat(2) succeeds, and whether it is a directory.
    exists: bool,
    directory: bool,
    /// The name of the temporary file, when it can be created.
    temp: Option<&'static str>,
    renamed: Vec<(Vec<u8>, Vec<u8>)>,
    rename_fails: bool,
    tmpfs: Vec<Tmpfs>,
    verbose: Vec<(i32, String)>,
}

impl KeepHost for Host {
    fn bindings(&mut self) -> &mut Bindings {
        &mut self.bindings
    }

    fn tracee_bindings(&mut self) -> Vec<&mut Bindings> {
        let mut all: Vec<&mut Bindings> = vec![&mut self.bindings];
        all.extend(self.others.iter_mut());
        all
    }

    fn lstat(&mut self, _path: &[u8]) -> Option<std::fs::Metadata> {
        if !self.exists {
            return None;
        }
        // A real path of the right kind, to get real Metadata.
        let path = if self.directory {
            "/tmp"
        } else {
            "/etc/hostname"
        };
        std::fs::metadata(path).ok()
    }

    fn create_temp_file(&mut self, _prefix: &str) -> std::io::Result<std::path::PathBuf> {
        match self.temp {
            Some(name) => Ok(std::path::PathBuf::from(name)),
            None => Err(std::io::Error::from_raw_os_error(28)),
        }
    }

    fn rename(&mut self, from: &[u8], to: &[u8]) -> std::io::Result<()> {
        if self.rename_fails {
            return Err(std::io::Error::from_raw_os_error(13));
        }
        self.renamed.push((from.to_vec(), to.to_vec()));
        Ok(())
    }

    fn insert_tmpfs(&mut self, tmpfs: Tmpfs) -> usize {
        self.tmpfs.push(tmpfs);
        self.tmpfs.len() - 1
    }

    fn verbose(&mut self, level: i32, message: &str) {
        self.verbose.push((level, message.to_string()));
    }
}

fn bindings_of(pairs: &[(&[u8], &[u8])]) -> Bindings {
    let mut bindings = Bindings::default();
    for (host, guest) in pairs {
        bindings.insort_binding3(host, guest);
    }
    bindings
}

fn host_with_binding() -> Host {
    Host {
        bindings: bindings_of(&[(b"/data", b"/mnt")]),
        exists: true,
        temp: Some("/tmp/proot-unlinked-1"),
        ..Host::default()
    }
}

#[test]
fn a_bound_file_is_kept() {
    let mut host = host_with_binding();

    assert_eq!(keep_bound_file(&mut host, b"/data", b"/other"), 1);
    assert_eq!(
        host.renamed,
        [(b"/data".to_vec(), b"/tmp/proot-unlinked-1".to_vec())]
    );
    assert_eq!(host.tmpfs, [Tmpfs::new(b"/tmp/proot-unlinked-1")]);

    // The bindings lead to the kept file now.
    let entry = host.bindings.entries(Side::Host)[0];
    assert_eq!(entry.host.path, b"/tmp/proot-unlinked-1");
}

#[test]
fn nothing_changes_without_a_binding() {
    let mut host = Host {
        exists: true,
        temp: Some("/tmp/proot-unlinked-1"),
        ..Host::default()
    };

    assert_eq!(keep_bound_file(&mut host, b"/data", b"/other"), 0);
    assert!(host.renamed.is_empty());
}

#[test]
fn nothing_changes_when_removed_through_its_own_binding() {
    let mut host = host_with_binding();

    assert_eq!(keep_bound_file(&mut host, b"/data", b"/mnt"), 0);
    assert!(host.renamed.is_empty());
}

#[test]
fn a_missing_file_or_a_directory_is_not_kept() {
    let mut host = Host {
        bindings: bindings_of(&[(b"/data", b"/mnt")]),
        exists: false,
        temp: Some("/tmp/proot-unlinked-1"),
        ..Host::default()
    };
    assert_eq!(keep_bound_file(&mut host, b"/data", b"/other"), 0);

    host.exists = true;
    host.directory = true;
    assert_eq!(keep_bound_file(&mut host, b"/data", b"/other"), 0);
    assert!(host.renamed.is_empty());
}

#[test]
fn a_file_that_cannot_be_moved_is_not_kept() {
    // No temporary file.
    let mut host = Host {
        temp: None,
        ..host_with_binding()
    };
    assert_eq!(keep_bound_file(&mut host, b"/data", b"/other"), 0);

    // rename(2) fails: it is reported.
    let mut host = Host {
        rename_fails: true,
        ..host_with_binding()
    };
    assert_eq!(keep_bound_file(&mut host, b"/data", b"/other"), 0);
    assert_eq!(host.verbose.len(), 1);
    assert_eq!(host.verbose[0].0, 1);
    assert!(host.verbose[0].1.contains("can't keep '/data'"));
    assert!(host.tmpfs.is_empty());
}

#[test]
fn a_binding_of_another_tracee_is_enough() {
    let mut host = Host {
        others: vec![bindings_of(&[(b"/data", b"/mnt")])],
        exists: true,
        temp: Some("/tmp/proot-unlinked-1"),
        ..Host::default()
    };

    assert_eq!(keep_bound_file(&mut host, b"/data", b"/other"), 1);
    // Every tracee's bindings were moved.
    let moved = host.others[0].entries(Side::Host)[0];
    assert_eq!(moved.host.path, b"/tmp/proot-unlinked-1");
}

#[test]
fn a_tmpfs_is_found_by_prefix() {
    let tmpfs = Tmpfs::new(b"/tmp/kept");

    assert_eq!(
        get_tmpfs(std::slice::from_ref(&tmpfs), b"/tmp/kept"),
        Some(&tmpfs)
    );
    assert_eq!(
        get_tmpfs(std::slice::from_ref(&tmpfs), b"/tmp/kept/file"),
        Some(&tmpfs)
    );
    assert_eq!(
        get_tmpfs(std::slice::from_ref(&tmpfs), b"/tmp/kept-other"),
        None
    );
    assert_eq!(get_tmpfs(&[], b"/tmp/kept"), None);

    // A binding whose host path lies in a tmpfs holds it.
    let bindings = bindings_of(&[(b"/tmp/kept/file", b"/guest")]);
    assert_eq!(
        hold_tmpfs(&bindings, 0, std::slice::from_ref(&tmpfs)),
        Some(tmpfs)
    );
    assert_eq!(hold_tmpfs(&bindings, 0, &[]), None);
}
