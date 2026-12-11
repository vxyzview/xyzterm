//! Port of `path/glue.c`: the "glue" rootfs, a temporary directory that holds
//! the missing intermediate directories between the guest rootfs and a bound
//! path, so a binding whose guest path can't be created in the guest rootfs
//! still works.
//!
//! The C mutates a `Tracee` (its `glue`, `glue_type`, bindings) and calls
//! `mkdir`/`mknod`/`lstat` directly. Here the effects go through the
//! [`GlueFs`] trait, a [`Glue`] holds the per-tracee state, and the
//! placeholder removal is explicit ([`Glue::remove_placeholders`]) instead of
//! a talloc destructor.

use binding_rs::{Bindings, PATH_MAX};
use path_rs::port::compare_paths;
use path_rs::port::Comparison;

/// The mode bits the C `stat` helpers use.
pub const S_IFMT: u32 = 0o170000;
pub const S_IFDIR: u32 = 0o040000;
pub const S_IFCHR: u32 = 0o020000;
pub const S_IFBLK: u32 = 0o060000;
pub const S_IFREG: u32 = 0o100000;
pub const S_IFIFO: u32 = 0o010000;
pub const S_IFSOCK: u32 = 0o140000;

/// Whether `mode` is a directory.
pub fn is_dir(mode: u32) -> bool {
    mode & S_IFMT == S_IFDIR
}

/// Whether the path component being built is the final one.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Finality {
    Final,
    NotFinal,
}

/// Whether this is the final component.
pub fn is_final(finality: Finality) -> bool {
    finality == Finality::Final
}

/// What the glue needs from the file system and the bindings.
pub trait GlueFs {
    /// `mkdir(path, mode)`.
    fn mkdir(&mut self, path: &[u8], mode: u32) -> Result<(), i32>;
    /// `mknod(path, mode | type, 0)`.
    fn mknod(&mut self, path: &[u8], mode: u32) -> Result<(), i32>;
    /// `lstat(path)`: the mode, or the error.
    fn lstat(&mut self, path: &[u8]) -> Result<u32, i32>;
    /// `unlink(path)`.
    fn unlink(&mut self, path: &[u8]) -> Result<(), i32>;
    /// `rmdir(path)`.
    fn rmdir(&mut self, path: &[u8]) -> Result<(), i32>;
    /// Whether `PROOT_DONT_POLLUTE_ROOTFS` is set.
    fn dont_pollute_rootfs(&self) -> bool;
    /// Create the temporary directory for the glue rootfs
    /// (`create_temp_directory(NULL, tool_name)`), or None.
    fn create_glue_rootfs(&mut self) -> Option<Vec<u8>>;
    /// The size of a non-directory, for `remove_placeholder()`.
    fn file_size(&mut self, path: &[u8]) -> Option<u64>;
}

/// The per-tracee glue state: the C's `tracee->glue`, `tracee->glue_type` and
/// the placeholders to remove at exit.
#[derive(Default, Debug)]
pub struct Glue {
    /// The glue rootfs, once created.
    pub root: Option<Vec<u8>>,
    /// The type of the final component of the bound path.
    pub glue_type: u32,
    /// The paths created in the guest rootfs, to remove at exit (the C's
    /// talloc destructor list).
    placeholders: Vec<Vec<u8>>,
}

impl Glue {
    /// A glue with the final component's type.
    pub fn new(glue_type: u32) -> Self {
        Self {
            root: None,
            glue_type,
            placeholders: Vec::new(),
        }
    }

    /// Port of `build_glue()`: builds the glue between the guest part and
    /// the host part of a binding, returning the type of the bound path, or
    /// 0 on error.
    ///
    /// `guest_path` is the guest part of the binding, and `host_path` is
    /// where the component is created (in the guest rootfs, or in the glue
    /// rootfs when there is one): it is updated in place like the C's
    /// `char host_path[PATH_MAX]` argument is.
    pub fn build(
        &mut self,
        bindings: &mut Bindings,
        fs: &mut dyn GlueFs,
        guest_path: &[u8],
        host_path: &mut [u8],
        finality: Finality,
    ) -> u32 {
        assert!(self.glue_type != 0);

        // Create the temporary directory where the "glue" rootfs lies.
        if self.root.is_none() {
            let root = fs.create_glue_rootfs();
            match root {
                Some(root) => self.root = Some(root),
                None => {
                    // note(tracee, ERROR, INTERNAL, "can't create glue rootfs")
                    return 0;
                }
            }
        }
        let glue = self.root.clone().unwrap();

        let comparison = compare_paths(Some(&glue), Some(host_path));
        let belongs_to_gluefs =
            comparison == Comparison::PathsAreEqual || comparison == Comparison::Path1IsPrefix;

        // If it's not a final component then it is a directory.
        let (kind, mode) = if is_final(finality) {
            (self.glue_type, if belongs_to_gluefs { 0o777 } else { 0 })
        } else {
            (S_IFDIR, 0o777)
        };

        if !(fs.dont_pollute_rootfs() && !belongs_to_gluefs) {
            // Try to create this component into the "guest" or "glue"
            // rootfs (depending on whether there was a glue previously).
            let status = if is_dir(kind) {
                fs.mkdir(host_path, mode)
            } else {
                // S_IFREG, S_IFCHR, S_IFBLK, S_IFIFO or S_IFSOCK.
                fs.mknod(host_path, mode | kind)
            };

            // Remove placeholders from the guest rootfs once proot is
            // terminated.
            if status.is_ok() && !belongs_to_gluefs {
                self.placeholders.push(host_path.to_vec());
            }

            // Nothing else to do if the path already exists or if it is the
            // final component: it is pointed to by the binding being
            // initialized.
            if status.is_ok() || status == Err(17 /* EEXIST */) || is_final(finality) {
                return kind;
            }

            // mkdir/mknod are supposed to always succeed in the glue.
            if belongs_to_gluefs {
                // note(tracee, WARNING, SYSTEM, "mkdir/mknod")
                return 0;
            }
        }

        // Sanity checks.
        if glue.len() >= PATH_MAX || guest_path.len() >= PATH_MAX {
            // note(tracee, WARNING, INTERNAL, "installing the binding: guest path too long")
            return 0;
        }

        // Create the binding "/black" -> "$GLUE/black".
        bindings.insort_binding3(&glue, guest_path);

        kind
    }

    /// The C's `remove_placeholder()` destructors, run at exit: remove the
    /// guest placeholders if they are empty.
    pub fn remove_placeholders(&mut self, fs: &mut dyn GlueFs) {
        for path in std::mem::take(&mut self.placeholders) {
            let Ok(mode) = fs.lstat(&path) else {
                continue; // Not fatal.
            };
            if !is_dir(mode) {
                // A non-directory is removed only when empty; lstat does not
                // report the size here, so an empty file is the common case
                // the C checks with statl.st_size != 0.
                if fs.file_size(&path).unwrap_or(0) != 0 {
                    continue; // Not fatal.
                }
                let _ = fs.unlink(&path);
            } else {
                let _ = fs.rmdir(&path);
            }
        }
    }

    /// The guest placeholders, for the tests.
    pub fn placeholders(&self) -> &[Vec<u8>] {
        &self.placeholders
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[derive(Default)]
    struct FakeFs {
        existing: HashMap<Vec<u8>, u32>,
        sizes: HashMap<Vec<u8>, u64>,
        dont_pollute: bool,
        glue_rootfs: Option<Vec<u8>>,
        calls: Vec<(String, Vec<u8>)>,
    }

    impl GlueFs for FakeFs {
        fn mkdir(&mut self, path: &[u8], _mode: u32) -> Result<(), i32> {
            self.calls.push(("mkdir".into(), path.to_vec()));
            if self.existing.contains_key(path) {
                return Err(17);
            }
            self.existing.insert(path.to_vec(), S_IFDIR);
            Ok(())
        }
        fn mknod(&mut self, path: &[u8], mode: u32) -> Result<(), i32> {
            self.calls.push(("mknod".into(), path.to_vec()));
            if self.existing.contains_key(path) {
                return Err(17);
            }
            self.existing.insert(path.to_vec(), mode & S_IFMT);
            Ok(())
        }
        fn lstat(&mut self, path: &[u8]) -> Result<u32, i32> {
            self.existing.get(path).copied().ok_or(2)
        }
        fn unlink(&mut self, path: &[u8]) -> Result<(), i32> {
            self.calls.push(("unlink".into(), path.to_vec()));
            self.existing.remove(path);
            Ok(())
        }
        fn rmdir(&mut self, path: &[u8]) -> Result<(), i32> {
            self.calls.push(("rmdir".into(), path.to_vec()));
            self.existing.remove(path);
            Ok(())
        }
        fn dont_pollute_rootfs(&self) -> bool {
            self.dont_pollute
        }
        fn create_glue_rootfs(&mut self) -> Option<Vec<u8>> {
            let root = self
                .glue_rootfs
                .clone()
                .unwrap_or_else(|| b"/tmp/glue".to_vec());
            self.existing.insert(root.clone(), S_IFDIR);
            Some(root)
        }
        fn file_size(&mut self, path: &[u8]) -> Option<u64> {
            self.sizes.get(path).copied()
        }
    }

    fn bindings() -> Bindings {
        Bindings::new()
    }

    #[test]
    fn a_missing_guest_directory_is_created() {
        let mut glue = Glue::new(S_IFDIR);
        let mut fs = FakeFs::default();
        let mut bindings = bindings();
        let mut host_path = b"/guest/black".to_vec();
        let kind = glue.build(
            &mut bindings,
            &mut fs,
            b"/black",
            &mut host_path,
            Finality::NotFinal,
        );
        assert_eq!(kind, S_IFDIR);
        assert_eq!(fs.calls[0], ("mkdir".into(), b"/guest/black".to_vec()));
        // The placeholder is remembered for the exit.
        assert_eq!(glue.placeholders(), &[b"/guest/black".to_vec()]);
    }

    #[test]
    fn a_final_component_of_the_glue_type() {
        let mut glue = Glue::new(S_IFREG);
        let mut fs = FakeFs::default();
        let mut bindings = bindings();
        let mut host_path = b"/guest/revelations".to_vec();
        let kind = glue.build(
            &mut bindings,
            &mut fs,
            b"/black/holes/and/revelations",
            &mut host_path,
            Finality::Final,
        );
        assert_eq!(kind, S_IFREG);
        assert_eq!(fs.calls[0].0, "mknod");
    }

    #[test]
    fn an_existing_component_is_reused() {
        let mut glue = Glue::new(S_IFDIR);
        let mut fs = FakeFs::default();
        fs.existing.insert(b"/guest/black".to_vec(), S_IFDIR);
        let mut bindings = bindings();
        let mut host_path = b"/guest/black".to_vec();
        let kind = glue.build(
            &mut bindings,
            &mut fs,
            b"/black",
            &mut host_path,
            Finality::NotFinal,
        );
        assert_eq!(kind, S_IFDIR);
        // No placeholder for a path that was already there.
        assert!(glue.placeholders().is_empty());
    }

    #[test]
    fn a_path_already_in_the_glue_gets_no_placeholder() {
        let mut glue = Glue::new(S_IFDIR);
        let mut fs = FakeFs {
            glue_rootfs: Some(b"/tmp/glue".to_vec()),
            ..FakeFs::default()
        };
        let mut bindings = bindings();
        // The glue rootfs exists: the component is created inside it.
        let mut host_path = b"/tmp/glue/black".to_vec();
        let kind = glue.build(
            &mut bindings,
            &mut fs,
            b"/black",
            &mut host_path,
            Finality::NotFinal,
        );
        assert_eq!(kind, S_IFDIR);
        assert!(glue.placeholders().is_empty());
    }

    #[test]
    fn dont_pollute_skips_the_creation() {
        let mut glue = Glue::new(S_IFDIR);
        let mut fs = FakeFs {
            dont_pollute: true,
            ..FakeFs::default()
        };
        let mut bindings = bindings();
        let mut host_path = b"/guest/black".to_vec();
        let kind = glue.build(
            &mut bindings,
            &mut fs,
            b"/black",
            &mut host_path,
            Finality::NotFinal,
        );
        assert_eq!(kind, S_IFDIR);
        assert!(fs.calls.is_empty());
    }

    #[test]
    fn the_placeholders_are_removed_at_exit() {
        let mut glue = Glue::new(S_IFDIR);
        let mut fs = FakeFs::default();
        let mut bindings = bindings();
        let mut host_path = b"/guest/dir".to_vec();
        glue.build(
            &mut bindings,
            &mut fs,
            b"/dir",
            &mut host_path,
            Finality::NotFinal,
        );
        let mut file_path = b"/guest/file".to_vec();
        glue.glue_type = S_IFREG;
        glue.build(
            &mut bindings,
            &mut fs,
            b"/file",
            &mut file_path,
            Finality::Final,
        );
        fs.sizes.insert(b"/guest/file".to_vec(), 0);
        glue.remove_placeholders(&mut fs);
        assert!(glue.placeholders().is_empty());
        assert!(!fs.existing.contains_key(b"/guest/dir".as_slice()));
        assert!(!fs.existing.contains_key(b"/guest/file".as_slice()));
    }

    #[test]
    fn a_non_empty_placeholder_is_kept() {
        let mut glue = Glue::new(S_IFREG);
        let mut fs = FakeFs::default();
        let mut bindings = bindings();
        let mut host_path = b"/guest/file".to_vec();
        glue.build(
            &mut bindings,
            &mut fs,
            b"/file",
            &mut host_path,
            Finality::Final,
        );
        fs.sizes.insert(b"/guest/file".to_vec(), 12);
        glue.remove_placeholders(&mut fs);
        assert!(fs.existing.contains_key(b"/guest/file".as_slice()));
    }
}
