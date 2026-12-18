//! The C's `tmpfs_list` (`path/binding.c`): the directories standing for
//! the tmpfs the guest mounted, and the files standing for ones the guest
//! removed while bindings lead to them.
//!
//! The C attaches each `Tmpfs` to the bindings that lead to it (talloc
//! references) and frees it with the last one: its path is then removed or
//! unlinked.  The Rust bindings don't own talloc references, so this list
//! keeps the temporary entry while some binding's host path lies in it (see
//! [`crate::runtime::Runtime::prune_tmpfs`]), and the entry removes the path
//! when dropped.  A file removed while a tracee still has it open or mapped
//! stays reachable through its descriptor or mapping (the kernel holds the
//! inode), as the C relies on, so dropping the entry never loses data a
//! tracee can still reach.

use path_temp_rs::TempEntry;

/// One `Tmpfs`: its host path, and the temporary entry that removes it.
struct TmpfsEntry {
    path: Vec<u8>,
    /// Removed with the entry, as the C's talloc destructor does; held, not
    /// read.
    _entry: TempEntry,
}

/// The tmpfs in use, whichever their tracees and name-spaces.
#[derive(Default)]
pub struct TmpfsList {
    entries: Vec<TmpfsEntry>,
}

impl TmpfsList {
    /// `LIST_INSERT_HEAD(&tmpfs_list, tmpfs, link)`: keep `entry` under
    /// `path` until no binding leads to it anymore.
    pub fn insert(&mut self, path: Vec<u8>, entry: TempEntry) {
        self.entries.insert(
            0,
            TmpfsEntry {
                path,
                _entry: entry,
            },
        );
    }

    /// `forget_tmpfs()` for the entries `held` doesn't hold anymore: their
    /// path is removed or unlinked as they are dropped.
    pub fn retain_held(&mut self, mut held: impl FnMut(&[u8]) -> bool) {
        self.entries.retain(|tmpfs| held(&tmpfs.path));
    }
}
