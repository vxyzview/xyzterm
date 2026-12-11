//! Port of `path/glue.c`: the "glue" rootfs, a temporary directory that
//! mirrors the guest part of a binding so paths which can not be created in
//! the guest rootfs still resolve, and the binding that points it at the
//! host part.
//!
//! Ported: [`build_glue`] for one path, and the placeholder cleanup
//! ([`Placeholders`]) the C attaches to talloc's autofree context.
//!
//! Not ported: the parts that need a `Tracee` (its `glue`, `glue_type` and
//! `tool_name` fields), the real filesystem creation of the path components
//! and `note()`: they are passed in as plain values instead.

use binding_rs::Bindings;
use path_canon_rs::Finality;
use path_rs::port::{compare_paths, Comparison, PATH_MAX};

/// The `S_IF*` file type bits, as the C `mode_t` uses them.
pub const S_IFMT: u32 = 0o170000;
pub const S_IFDIR: u32 = 0o040000;
pub const S_IFREG: u32 = 0o100000;
pub const S_IFCHR: u32 = 0o020000;
pub const S_IFBLK: u32 = 0o060000;
pub const S_IFIFO: u32 = 0o010000;
pub const S_IFSOCK: u32 = 0o140000;

/// What the C reads from the tracee for one `build_glue()` call.
pub struct Glue<'a> {
    /// `tracee->glue`: the temporary directory, created on first use.
    pub glue: Option<&'a [u8]>,
    /// `tracee->glue_type`: the file type of the final component.
    pub glue_type: u32,
    /// `tracee->tool_name`, the prefix of the temporary directory.
    pub tool_name: &'a str,
    /// `getenv("PROOT_DONT_POLLUTE_ROOTFS") != NULL`.
    pub dont_pollute_rootfs: bool,
}

/// What creating one path component did, the C `mkdir()`/`mknod()` status
/// plus the `errno` it may leave.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ComponentStatus {
    /// The C return value: 0 or more on success, negative or -1 on error.
    pub status: i64,
    /// The `errno` after the call.
    pub errno: i32,
}

/// The filesystem operations of `build_glue()`: the C calls `mkdir()` or
/// `mknod()` on the host path, and creates the temporary glue directory.
pub trait GlueFileSystem {
    /// `mkdir(path, mode)`, 0 or -1 with `errno` as the C returns them.
    fn mkdir(&mut self, path: &[u8], mode: u32) -> ComponentStatus;

    /// `mknod(path, mode, 0)`.
    fn mknod(&mut self, path: &[u8], mode: u32) -> ComponentStatus;

    /// `create_temp_directory(NULL, tool_name)`: a new temporary directory.
    fn create_temp_directory(&mut self, tool_name: &str) -> std::io::Result<Vec<u8>>;

    /// `talloc_strdup(autofree_context, path)` + the destructor that removes
    /// the placeholder when proot terminates: registers `path`.
    fn register_placeholder(&mut self, path: &[u8]);
}

/// Why `build_glue()` returned 0.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GlueError {
    /// `assert(tracee->glue_type != 0)`.
    NoGlueType,
    /// "can't create glue rootfs".
    CantCreateGlueRootfs,
    /// "mkdir/mknod" failed in the glue rootfs.
    MkdirMknod(i32),
    /// "installing the binding: guest path too long".
    GuestPathTooLong,
    /// `insort_binding3()` returned NULL.
    BindingFailed,
}

/// The result of a successful `build_glue()`.
pub struct Glued {
    /// The type of the bound path, as the C returns it.
    pub glue_type: u32,
    /// The glue rootfs now in use.
    pub glue: Vec<u8>,
}

/// Port of `build_glue()`: build in a temporary filesystem the glue between
/// the guest part and the host part of a binding.
///
/// `host_path` is the path to create, `guest_path` the guest part of the
/// binding. On success the new glue (if it was just created) and the bound
/// type are returned; `bindings` receives the binding from the glue rootfs to
/// the guest path.
pub fn build_glue(
    fs: &mut dyn GlueFileSystem,
    bindings: &mut Bindings,
    state: &mut Glue<'_>,
    guest_path: &[u8],
    host_path: &[u8],
    finality: Finality,
) -> Result<Glued, GlueError> {
    if state.glue_type == 0 {
        return Err(GlueError::NoGlueType);
    }

    // Create the temporary directory where the "glue" rootfs will lie.
    let glue = match state.glue {
        Some(glue) => glue.to_vec(),
        None => fs
            .create_temp_directory(state.tool_name)
            .map_err(|_| GlueError::CantCreateGlueRootfs)?,
    };

    let belongs_to_gluefs = matches!(
        compare_paths(Some(&glue), Some(host_path)),
        Comparison::PathsAreEqual | Comparison::Path1IsPrefix
    );

    // If it's not a final component then it is a directory.
    let (file_type, mode) = if finality.is_final() {
        (state.glue_type, if belongs_to_gluefs { 0o777 } else { 0 })
    } else {
        (S_IFDIR, 0o777)
    };

    if state.dont_pollute_rootfs && !belongs_to_gluefs {
        return create_binding(bindings, &glue, guest_path, file_type);
    }

    // Try to create this component into the "guest" or "glue" rootfs
    // (depending if there were a glue previously).
    let status = if file_type & S_IFMT == S_IFDIR {
        fs.mkdir(host_path, mode)
    } else {
        fs.mknod(host_path, mode | file_type)
    };

    // Remove placeholders from the guest rootfs once PRoot is terminated.
    if status.status >= 0 && !belongs_to_gluefs {
        fs.register_placeholder(host_path);
    }

    // Nothing else to do if the path already exists or if it is the final
    // component since it will be pointed to by the binding being initialized.
    if status.status >= 0 || status.errno == 17 /* EEXIST */ || finality.is_final() {
        return Ok(Glued {
            glue_type: file_type,
            glue,
        });
    }

    // mkdir/mknod are supposed to always succeed in the glue rootfs.
    if belongs_to_gluefs {
        return Err(GlueError::MkdirMknod(status.errno));
    }

    create_binding(bindings, &glue, guest_path, file_type)
}

/// The `create_binding:` label of the C.
fn create_binding(
    bindings: &mut Bindings,
    glue: &[u8],
    guest_path: &[u8],
    file_type: u32,
) -> Result<Glued, GlueError> {
    // Sanity checks.
    if strnlen(glue, PATH_MAX) >= PATH_MAX || strnlen(guest_path, PATH_MAX) >= PATH_MAX {
        return Err(GlueError::GuestPathTooLong);
    }

    // From the example, create the binding "/black" -> "$GLUE/black".
    // insort_binding3() returns the index of the new binding, never NULL.
    let _index = bindings.insort_binding3(glue, guest_path);

    Ok(Glued {
        glue_type: file_type,
        glue: glue.to_vec(),
    })
}

/// The C `strnlen()`: the length of `s`, at most `max`.
pub fn strnlen(s: &[u8], max: usize) -> usize {
    s.iter()
        .take(max)
        .position(|&c| c == 0)
        .unwrap_or(max.min(s.len()))
}

/// The `remove_placeholder()` destructor of the C: removes a path set by
/// `set_placeholder_destructor()` if it is an empty file or a directory.
///
/// The C runs it when talloc's autofree context is freed, at exit; here the
/// placeholders are registered and removed explicitly, oldest first.
#[derive(Default)]
pub struct Placeholders {
    paths: Vec<Vec<u8>>,
}

impl Placeholders {
    /// Registers a path, as `set_placeholder_destructor()` does.
    pub fn register(&mut self, path: &[u8]) {
        self.paths.push(path.to_vec());
    }

    /// Runs every destructor, best effort, as the C does at exit: any error
    /// is ignored ("Not fatal").
    pub fn remove_all(&mut self) {
        for path in self.paths.iter().rev() {
            remove_placeholder(path);
        }
        self.paths.clear();
    }

    /// The registered paths, in registration order.
    pub fn paths(&self) -> &[Vec<u8>] {
        &self.paths
    }
}

/// `remove_placeholder()`: removes `path` if it is an empty file or a
/// directory; errors are not fatal.
fn remove_placeholder(path: &[u8]) {
    use std::os::unix::ffi::OsStrExt;
    let path = std::path::Path::new(std::ffi::OsStr::from_bytes(path));

    // lstat() first: no error if it does not exist.
    let Ok(metadata) = std::fs::symlink_metadata(path) else {
        return;
    };
    let file_type = metadata.file_type();
    if file_type.is_dir() {
        let _ = std::fs::remove_dir(path);
    } else if !file_type.is_symlink() && metadata.len() == 0 {
        let _ = std::fs::remove_file(path);
    }
}

/// Re-exports so a caller only needs this crate.
pub use binding_rs;
pub use path_canon_rs;
pub use path_rs;
pub use path_temp_rs;

#[cfg(test)]
mod tests {
    use super::*;

    /// A fake filesystem recording what build_glue() asks for.
    struct FakeFs {
        created: Vec<Vec<u8>>,
        placeholders: Vec<Vec<u8>>,
        mode: u32,
        status: ComponentStatus,
        temp: Vec<u8>,
    }

    impl FakeFs {
        fn new() -> Self {
            FakeFs {
                created: Vec::new(),
                placeholders: Vec::new(),
                mode: 0,
                status: ComponentStatus {
                    status: 0,
                    errno: 0,
                },
                temp: b"/tmp/glue-1".to_vec(),
            }
        }
    }

    impl GlueFileSystem for FakeFs {
        fn mkdir(&mut self, path: &[u8], mode: u32) -> ComponentStatus {
            self.created.push(path.to_vec());
            self.mode = mode;
            self.status
        }

        fn mknod(&mut self, path: &[u8], mode: u32) -> ComponentStatus {
            self.created.push(path.to_vec());
            self.mode = mode;
            self.status
        }

        fn create_temp_directory(&mut self, _tool_name: &str) -> std::io::Result<Vec<u8>> {
            Ok(self.temp.clone())
        }

        fn register_placeholder(&mut self, path: &[u8]) {
            self.placeholders.push(path.to_vec());
        }
    }

    fn state<'a>(glue: Option<&'a [u8]>, glue_type: u32) -> Glue<'a> {
        Glue {
            glue,
            glue_type,
            tool_name: "proot",
            dont_pollute_rootfs: false,
        }
    }

    #[test]
    fn builds_the_glue_directory_then_the_binding() {
        let mut fs = FakeFs::new();
        let mut bindings = Bindings::default();
        let mut state = state(None, S_IFDIR);

        // Not the final component: a directory is created in the glue rootfs.
        let glued = build_glue(
            &mut fs,
            &mut bindings,
            &mut state,
            b"/black/holes",
            b"/tmp/glue-1/black/holes",
            Finality::NotFinal,
        )
        .unwrap();
        assert_eq!(glued.glue, b"/tmp/glue-1");
        assert_eq!(glued.glue_type, S_IFDIR);
        assert_eq!(fs.created, vec![b"/tmp/glue-1/black/holes".to_vec()]);
        // Inside the glue rootfs, 0777 and no placeholder.
        assert_eq!(fs.mode, 0o777);
        assert!(fs.placeholders.is_empty());
        // No binding yet: the path was created.
        assert_eq!(bindings.len(binding_rs::Side::Guest), 0);
    }

    #[test]
    fn an_existing_path_is_not_created_again() {
        let mut fs = FakeFs::new();
        fs.status = ComponentStatus {
            status: -1,
            errno: 17, // EEXIST
        };
        let mut bindings = Bindings::default();
        let mut state = state(None, S_IFDIR);
        let glued = build_glue(
            &mut fs,
            &mut bindings,
            &mut state,
            b"/dev",
            b"/tmp/glue-1/dev",
            Finality::NotFinal,
        )
        .unwrap();
        assert_eq!(glued.glue_type, S_IFDIR);
        assert_eq!(bindings.len(binding_rs::Side::Guest), 0);
    }

    #[test]
    fn the_final_component_gets_the_glue_type() {
        let mut fs = FakeFs::new();
        let mut bindings = Bindings::default();
        let mut state = state(None, S_IFCHR);
        let glued = build_glue(
            &mut fs,
            &mut bindings,
            &mut state,
            b"/dev/null",
            b"/tmp/glue-1/dev/null",
            Finality::FinalNormal,
        )
        .unwrap();
        assert_eq!(glued.glue_type, S_IFCHR);
        // mknod() with the type bits, 0777 in the glue rootfs.
        assert_eq!(fs.mode, 0o777 | S_IFCHR);
        assert_eq!(bindings.len(binding_rs::Side::Guest), 0);
    }

    #[test]
    fn a_failed_creation_installs_the_binding() {
        let mut fs = FakeFs::new();
        fs.status = ComponentStatus {
            status: -1,
            errno: 13, // EACCES
        };
        let mut bindings = Bindings::default();
        let mut state = state(None, S_IFDIR);
        // Outside the glue rootfs: the guest path can not be created, so the
        // glue path is bound to it.
        let glued = build_glue(
            &mut fs,
            &mut bindings,
            &mut state,
            b"/black",
            b"/guest/black",
            Finality::NotFinal,
        )
        .unwrap();
        assert_eq!(glued.glue_type, S_IFDIR);
        assert_eq!(bindings.len(binding_rs::Side::Guest), 1);
        // insort_binding3(glue, guest) records glue as the host path and the
        // guest path as the guest one.
        let binding = bindings.binding(binding_rs::Side::Guest, 0);
        assert_eq!(binding.host.path, b"/tmp/glue-1");
        assert_eq!(binding.guest.path, b"/black");
    }

    #[test]
    fn a_failed_creation_inside_the_glue_rootfs_is_an_error() {
        let mut fs = FakeFs::new();
        fs.status = ComponentStatus {
            status: -1,
            errno: 30, // EROFS
        };
        let mut bindings = Bindings::default();
        let mut state = state(None, S_IFDIR);
        assert_eq!(
            build_glue(
                &mut fs,
                &mut bindings,
                &mut state,
                b"/black",
                b"/tmp/glue-1/black",
                Finality::NotFinal,
            )
            .map(|glued| glued.glue_type),
            Err(GlueError::MkdirMknod(30))
        );
    }

    #[test]
    fn no_glue_type_is_an_error() {
        let mut fs = FakeFs::new();
        let mut bindings = Bindings::default();
        let mut state = state(None, 0);
        assert_eq!(
            build_glue(
                &mut fs,
                &mut bindings,
                &mut state,
                b"/x",
                b"/tmp/glue-1/x",
                Finality::NotFinal,
            )
            .map(|glued| glued.glue_type),
            Err(GlueError::NoGlueType)
        );
    }

    #[test]
    fn an_existing_glue_is_reused() {
        let mut fs = FakeFs::new();
        let mut bindings = Bindings::default();
        let mut state = state(Some(b"/tmp/glue-1"), S_IFDIR);
        let glued = build_glue(
            &mut fs,
            &mut bindings,
            &mut state,
            b"/x",
            b"/tmp/glue-1/x",
            Finality::NotFinal,
        )
        .unwrap();
        assert_eq!(glued.glue, b"/tmp/glue-1");
    }

    #[test]
    fn dont_pollute_rootfs_skips_creation() {
        let mut fs = FakeFs::new();
        let mut bindings = Bindings::default();
        let mut state = state(None, S_IFDIR);
        state.dont_pollute_rootfs = true;
        build_glue(
            &mut fs,
            &mut bindings,
            &mut state,
            b"/black",
            b"/guest/black",
            Finality::NotFinal,
        )
        .unwrap();
        assert!(fs.created.is_empty());
        assert_eq!(bindings.len(binding_rs::Side::Guest), 1);
    }

    #[test]
    fn placeholders_are_removed_when_empty() {
        let dir = std::env::temp_dir().join(format!("glue-rs-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let empty = dir.join("empty");
        let full = dir.join("full");
        std::fs::write(&empty, b"").unwrap();
        std::fs::write(&full, b"x").unwrap();

        let mut placeholders = Placeholders::default();
        placeholders.register(empty.as_os_str().as_encoded_bytes());
        placeholders.register(full.as_os_str().as_encoded_bytes());
        placeholders.remove_all();

        assert!(!empty.exists());
        assert!(full.exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn strnlen_stops_at_the_terminator_or_max() {
        assert_eq!(strnlen(b"abc", 10), 3);
        assert_eq!(strnlen(b"abc", 2), 2);
        assert_eq!(strnlen(b"abcdef", 6), 6);
    }
}
