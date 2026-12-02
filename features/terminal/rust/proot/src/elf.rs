//! Port of `execve/elf.c`: the minimal ELF reader used to check architectures.
//!
//! TASK AS OF THIS BLOCK: only the class check of `event.c`'s
//! `check_architecture()` is needed so far.
//! shortcut: reads the ELF identification bytes only; upgrade when
//! `execve/elf.c` is ported for the loader.

use std::os::raw::c_int;

/// The identification bytes of an ELF header.
#[derive(Clone, Copy, Default)]
pub struct ElfHeader {
    pub ident: [u8; 16],
}

impl ElfHeader {
    /// `IS_CLASS64()`.
    pub fn is_class64(&self) -> bool {
        self.ident[4] == 2
    }
}

/// `open_elf()`: open and read the ELF header of `path`, returning the fd.
pub fn open_elf(path: &[u8]) -> Result<(c_int, ElfHeader), c_int> {
    let path = std::ffi::CString::new(path).map_err(|_| -libc::EINVAL)?;
    let fd = unsafe { libc::open(path.as_ptr(), libc::O_RDONLY | libc::O_CLOEXEC) };
    if fd < 0 {
        return Err(-crate::mem::errno());
    }

    let mut header = ElfHeader::default();
    let size = unsafe {
        libc::read(
            fd,
            header.ident.as_mut_ptr() as *mut std::os::raw::c_void,
            header.ident.len(),
        )
    };
    if size != header.ident.len() as isize {
        let status = -crate::mem::errno();
        unsafe { libc::close(fd) };
        return Err(status);
    }

    Ok((fd, header))
}
