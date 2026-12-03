//! Port of `execve/execve.h` and `execve/enter.c`: extract the load
//! information of the program to execute, and translate `execve`.

#![allow(dead_code, non_snake_case)]

pub mod exit;
pub mod ldso;
pub mod shebang;

pub use exit::translate_execve_exit;

use std::ffi::CString;
use std::os::raw::{c_char, c_int};

use crate::aoxp::{read_xpointee_as_string, ArrayOfXPointers};
use crate::compat::{Word, HOST_ROOTFS};
use crate::elf::{
    elf_type, is_class32, is_class64, iterate_program_headers, open_elf,
    program_filesz, program_flags, program_memsz, program_offset, program_type,
    program_vaddr, ElfHeader, ProgramHeader, ET_DYN, ET_EXEC, PF_R, PF_W, PF_X,
    PT_GNU_STACK, PT_INTERP, PT_LOAD,
};
use crate::extension::{notify_extensions, Event};
use crate::execve::ldso::rebuild_host_ldso_paths;
use crate::path::{detranslate_path, translate_path};
use crate::reg::{peek_reg, SYSARG_1, SYSARG_2, SYSARG_3, SYSARG_4, SYSARG_5, SYSARG_6};
use crate::execve::shebang::expand_shebang;
use crate::syscall::syscall::{get_sysarg_path, set_sysarg_path};
use crate::sysnum::{set_sysnum, PR_void};
use crate::talloc::{self, Ctx};
use crate::tracee::Tracee;

// Load bases of position independent objects, from PRoot's `arch.h`.
//
// The executable and its ELF interpreter (ld.so) are both mapped with
// MAP_FIXED, so their bases MUST differ and their images must not overlap:
// otherwise the interpreter is mapped over the program, AT_PHDR then points
// at ld.so's own program headers (which have no PT_INTERP), and glibc aborts
// with "rtld.c: rtld_setup_main_map: Assertion `_dl_rtld_map.l_libname'
// failed!".  The `_32` variants apply to 32-bit programs run on a 64-bit
// kernel (see `is_class32()` in `compute_load_addresses()`).

// aarch64 bases are 64 KiB aligned (upstream: 0x5555555000 / 0x7777777000),
// because MAP_FIXED fails on 16 KiB-page kernels at a merely 4 KiB-aligned
// address.

/// `EXEC_PIC_ADDRESS` of `arch.h`.
#[cfg(target_arch = "x86_64")]
pub const EXEC_PIC_ADDRESS: Word = 0x0000_5555_5555_4000;
#[cfg(target_arch = "x86_64")]
pub const EXEC_PIC_ADDRESS_32: Word = 0x0000_0000_0f00_0000;
#[cfg(target_arch = "aarch64")]
pub const EXEC_PIC_ADDRESS: Word = 0x0000_0055_5555_0000;
#[cfg(target_arch = "aarch64")]
pub const EXEC_PIC_ADDRESS_32: Word = 0x0000_0000_0f00_0000;
#[cfg(any(target_arch = "arm", target_arch = "x86"))]
pub const EXEC_PIC_ADDRESS: Word = 0x0f00_0000;
#[cfg(any(target_arch = "arm", target_arch = "x86"))]
pub const EXEC_PIC_ADDRESS_32: Word = 0x0f00_0000;

/// `INTERP_PIC_ADDRESS` of `arch.h`.
#[cfg(target_arch = "x86_64")]
pub const INTERP_PIC_ADDRESS: Word = 0x0000_7fff_f7dd_7000;
#[cfg(target_arch = "x86_64")]
pub const INTERP_PIC_ADDRESS_32: Word = 0x0000_0000_af00_0000;
#[cfg(target_arch = "aarch64")]
pub const INTERP_PIC_ADDRESS: Word = 0x0000_0077_7777_0000;
#[cfg(target_arch = "aarch64")]
pub const INTERP_PIC_ADDRESS_32: Word = 0x0000_0000_1f00_0000;
#[cfg(target_arch = "arm")]
pub const INTERP_PIC_ADDRESS: Word = 0x1f00_0000;
#[cfg(target_arch = "arm")]
pub const INTERP_PIC_ADDRESS_32: Word = 0x1f00_0000;
#[cfg(target_arch = "x86")]
pub const INTERP_PIC_ADDRESS: Word = 0xaf00_0000;
#[cfg(target_arch = "x86")]
pub const INTERP_PIC_ADDRESS_32: Word = 0xaf00_0000;

/// State passed along with the `EXECVE_PROC_EXE` event.
pub struct ExecveProcExeState {
    pub host_path: Vec<u8>,
    pub guest_path: Vec<u8>,
    pub substituted: bool,
}

/// `struct mapping`.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Mapping {
    pub addr: Word,
    pub length: Word,
    pub clear_length: Word,
    pub prot: Word,
    pub flags: Word,
    pub fd: Word,
    pub offset: Word,
}

/// `struct load_info`.
#[repr(C)]
pub struct LoadInfo {
    pub host_path: *mut c_char,
    pub user_path: *mut c_char,
    pub raw_path: *mut c_char,
    pub mappings: *mut Mapping,
    pub nb_mappings: usize,
    pub elf_header: ElfHeader,
    pub needs_executable_stack: bool,
    pub interp: *mut LoadInfo,
}

/// `IS_NOTIFICATION_PTRACED_LOAD_DONE(tracee)`.
pub fn is_notification_ptraced_load_done(tracee: &Tracee) -> bool {
    !tracee.as_ptracee.ptracer.is_null()
        && peek_reg(tracee, crate::tracee::RegVersion::Original, SYSARG_1) == 1
        && peek_reg(tracee, crate::tracee::RegVersion::Original, SYSARG_4) == 2
        && peek_reg(tracee, crate::tracee::RegVersion::Original, SYSARG_5) == 3
        && peek_reg(tracee, crate::tracee::RegVersion::Original, SYSARG_6) == 4
}

pub fn to_cstring(bytes: &[u8]) -> Option<CString> {
    CString::new(bytes.iter().copied().take_while(|&c| c != 0).collect::<Vec<u8>>()).ok()
}

/// Copy `bytes` into a new talloc'd C string.
pub fn talloc_path(ctx: Ctx, bytes: &[u8]) -> *mut c_char {
    let mut data = bytes.to_vec();
    data.push(0);
    let ptr = talloc::talloc_size(ctx, data.len());
    if ptr.is_null() {
        return std::ptr::null_mut();
    }
    unsafe { std::ptr::copy_nonoverlapping(data.as_ptr(), ptr, data.len()) };
    ptr as *mut c_char
}

/// The bytes of a talloc'd C path, without the terminator.
pub unsafe fn path_bytes(path: *const c_char) -> Vec<u8> {
    if path.is_null() {
        return Vec::new();
    }
    let mut length = 0;
    while *path.add(length) != 0 {
        length += 1;
    }
    std::slice::from_raw_parts(path as *const u8, length).to_vec()
}

/// Add `program_header` (type `PT_LOAD`) to `load_info->mappings`.
fn add_mapping(_tracee: &Tracee, load_info: &mut LoadInfo, program_header: &ProgramHeader) -> c_int {
    use std::sync::OnceLock;
    static PAGE: OnceLock<(Word, Word)> = OnceLock::new();

    let elf_header = &load_info.elf_header;
    let (page_size, page_mask) = *PAGE.get_or_init(|| {
        let page_size = unsafe { libc::sysconf(libc::_SC_PAGE_SIZE) };
        let page_size = if page_size <= 0 { 0x1000 } else { page_size as Word };
        (page_size, !(page_size - 1))
    });

    let vaddr = program_vaddr(elf_header, program_header) as Word;
    let filesz = program_filesz(elf_header, program_header) as Word;
    let memsz = program_memsz(elf_header, program_header) as Word;
    let offset = program_offset(elf_header, program_header) as Word;
    let flags = program_flags(elf_header, program_header);

    let index = load_info.nb_mappings;
    let tmp = talloc::talloc_realloc_size(
        load_info as *mut LoadInfo as Ctx,
        load_info.mappings as Ctx,
        (index + 1) * std::mem::size_of::<Mapping>(),
    );
    if tmp.is_null() {
        return -libc::ENOMEM;
    }
    load_info.mappings = tmp as *mut Mapping;
    load_info.nb_mappings = index + 1;

    let mut start_address = vaddr & page_mask;
    let mut end_address = (vaddr + filesz + page_size) & page_mask;

    unsafe {
        let mapping = &mut *load_info.mappings.add(index);
        mapping.fd = -1isize as Word;
        mapping.offset = offset & page_mask;
        mapping.addr = start_address;
        mapping.length = end_address - start_address;
        mapping.flags = (libc::MAP_PRIVATE | libc::MAP_FIXED) as Word;
        mapping.prot = ((if flags & PF_R != 0 { libc::PROT_READ } else { 0 })
            | (if flags & PF_W != 0 { libc::PROT_WRITE } else { 0 })
            | (if flags & PF_X != 0 { libc::PROT_EXEC } else { 0 })) as Word;
    }

    if memsz > filesz {
        // How many extra bytes in the current page?
        unsafe {
            (*load_info.mappings.add(index)).clear_length = end_address - vaddr - filesz;
        }

        // Create new pages for the remaining extra bytes.
        start_address = end_address;
        end_address = (vaddr + memsz + page_size) & page_mask;
        if end_address > start_address {
            let index = index + 1;
            let tmp = talloc::talloc_realloc_size(
                load_info as *mut LoadInfo as Ctx,
                load_info.mappings as Ctx,
                (index + 1) * std::mem::size_of::<Mapping>(),
            );
            if tmp.is_null() {
                return -libc::ENOMEM;
            }
            load_info.mappings = tmp as *mut Mapping;
            load_info.nb_mappings = index + 1;

            unsafe {
                let mapping = &mut *load_info.mappings.add(index);
                mapping.fd = -1isize as Word;
                mapping.offset = 0;
                mapping.addr = start_address;
                mapping.length = end_address - start_address;
                mapping.clear_length = 0;
                mapping.flags =
                    (libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_FIXED) as Word;
                mapping.prot = (*load_info.mappings.add(index - 1)).prot;
            }
        }
    } else {
        unsafe {
            (*load_info.mappings.add(index)).clear_length = 0;
        }
    }

    0
}

/// Translate `user_path` into `host_path` and check that this latter exists,
/// is executable and is a regular file.
pub fn translate_and_check_exec(
    tracee: &mut Tracee,
    host_path: &mut Vec<u8>,
    user_path: &[u8],
) -> c_int {
    if user_path.is_empty() || user_path[0] == 0 {
        return -libc::ENOEXEC;
    }

    let host = match translate_path(tracee, crate::compat::AT_FDCWD, user_path, true) {
        Ok(host) => host,
        Err(status) => return status,
    };
    *host_path = host;

    let Some(c_host) = to_cstring(host_path) else {
        return -libc::ENAMETOOLONG;
    };

    let c_host = c_host.as_ptr();

    if unsafe { libc::access(c_host, libc::F_OK) } < 0 {
        return -libc::ENOENT;
    }
    if unsafe { libc::access(c_host, libc::X_OK) } < 0 {
        return -libc::EACCES;
    }

    let mut statl: libc::stat = unsafe { std::mem::zeroed() };
    if unsafe { libc::lstat(c_host, &mut statl) } < 0 {
        return -libc::EPERM;
    }

    0
}

/// Add `program_header` (type `PT_INTERP`) to `load_info->interp`.
fn add_interp(tracee: &mut Tracee, fd: c_int, load_info: &mut LoadInfo, program_header: &ProgramHeader) -> c_int {
    // Only one PT_INTERP segment is allowed.
    if !load_info.interp.is_null() {
        return -libc::EINVAL;
    }

    let interp = talloc::talloc_zero_size(
        load_info as *mut LoadInfo as Ctx,
        std::mem::size_of::<LoadInfo>(),
    ) as *mut LoadInfo;
    if interp.is_null() {
        return -libc::ENOMEM;
    }
    load_info.interp = interp;

    let filesz = program_filesz(&load_info.elf_header, program_header) as usize;
    let offset = program_offset(&load_info.elf_header, program_header);

    let mut user_path = match talloc::talloc_size(tracee.ctx, filesz + 1) {
        ptr if ptr.is_null() => return -libc::ENOMEM,
        ptr => unsafe { std::slice::from_raw_parts_mut(ptr, filesz + 1).to_vec() },
    };
    user_path.truncate(filesz);

    let status = unsafe {
        libc::pread(
            fd,
            user_path.as_mut_ptr() as *mut libc::c_void,
            filesz,
            offset as libc::off_t,
        )
    };
    let status = if status as usize != filesz {
        -libc::EACCES
    } else {
        0
    };
    if status < 0 {
        return status;
    }

    // When a QEMU command was specified, the ELF interpreter of QEMU lies in
    // "/host-rootfs" from a guest point of view.
    if !tracee.qemu.is_null() && user_path.first() == Some(&b'/') {
        let mut rooted = HOST_ROOTFS.as_bytes().to_vec();
        rooted.extend_from_slice(&user_path);
        user_path = rooted;
    }

    let mut host_path = Vec::new();
    let status = translate_and_check_exec(tracee, &mut host_path, &user_path);
    if status < 0 {
        return status;
    }

    unsafe {
        (*interp).host_path = talloc_path(interp as Ctx, &host_path);
        if (*interp).host_path.is_null() {
            return -libc::ENOMEM;
        }
        (*interp).user_path = talloc_path(interp as Ctx, &user_path);
        if (*interp).user_path.is_null() {
            return -libc::ENOMEM;
        }
    }

    0
}

/// Extract the load info from `load_info->host_path`.
fn extract_load_info(tracee: &mut Tracee, load_info: &mut LoadInfo) -> c_int {
    assert!(!load_info.host_path.is_null());

    let host_path = unsafe { path_bytes(load_info.host_path) };
    let (fd, elf_header) = match open_elf(&host_path) {
        Ok(result) => result,
        Err(status) => return status,
    };
    load_info.elf_header = elf_header;

    // Sanity check.
    match elf_type(&load_info.elf_header) {
        ET_EXEC | ET_DYN => {}
        _ => {
            unsafe { libc::close(fd) };
            return -libc::EINVAL;
        }
    }

    let status;
    {
        let elf_header = load_info.elf_header;
        let tracee_ptr = tracee as *mut Tracee;
        let load_info_ptr = load_info as *mut LoadInfo;
        let mut callback = |elf_header: &ElfHeader, program_header: &ProgramHeader| -> c_int {
            match program_type(elf_header, program_header) {
                PT_LOAD => add_mapping(unsafe { &*tracee_ptr }, unsafe { &mut *load_info_ptr }, program_header),
                PT_INTERP => add_interp(unsafe { &mut *tracee_ptr }, fd, unsafe { &mut *load_info_ptr }, program_header),
                PT_GNU_STACK => {
                    unsafe {
                        (*load_info_ptr).needs_executable_stack |=
                            (program_flags(elf_header, program_header) & PF_X) != 0;
                    }
                    0
                }
                _ => 0,
            }
        };
        status = iterate_program_headers(Some(tracee), fd, &elf_header, &mut callback);
    }

    unsafe { libc::close(fd) };
    status
}

/// Add `load_base` to each address of `load_info`.
fn add_load_base(load_info: &mut LoadInfo, load_base: Word) {
    for i in 0..load_info.nb_mappings {
        unsafe {
            (*load_info.mappings.add(i)).addr += load_base;
        }
    }

    unsafe {
        if is_class64(&load_info.elf_header) {
            load_info.elf_header.class64.e_entry += load_base as u64;
        } else {
            load_info.elf_header.class32.e_entry += load_base as u32;
        }
    }
}

/// `IS_POSITION_INDENPENDANT(elf_header)`.
fn is_position_independent(elf_header: &ElfHeader) -> bool {
    elf_type(elf_header) == ET_DYN
}

/// Compute the final load address for each position independent object of
/// `tracee`.
fn compute_load_addresses(tracee: &mut Tracee) {
    unsafe {
        if is_position_independent(&(*tracee.load_info).elf_header)
            && (*tracee.load_info).nb_mappings > 0
            && (*((*tracee.load_info).mappings)).addr == 0
        {
            if is_class32(&(*tracee.load_info).elf_header) {
                add_load_base(&mut *tracee.load_info, EXEC_PIC_ADDRESS_32);
            } else {
                add_load_base(&mut *tracee.load_info, EXEC_PIC_ADDRESS);
            }
        }

        if (*tracee.load_info).interp.is_null() {
            return;
        }

        if is_position_independent(&(*(*tracee.load_info).interp).elf_header)
            && (*(*tracee.load_info).interp).nb_mappings > 0
            && (*((*(*tracee.load_info).interp).mappings)).addr == 0
        {
            if is_class32(&(*tracee.load_info).elf_header) {
                add_load_base(&mut *(*tracee.load_info).interp, INTERP_PIC_ADDRESS_32);
            } else {
                add_load_base(&mut *(*tracee.load_info).interp, INTERP_PIC_ADDRESS);
            }
        }
    }
}

/// Number of entries of `tracee->qemu`, including the sentinel.
fn qemu_length(tracee: &Tracee) -> usize {
    if tracee.qemu.is_null() {
        return 0;
    }
    let mut length = 0;
    unsafe {
        while !(*tracee.qemu.add(length)).is_null() {
            length += 1;
        }
    }
    length
}

/// Expand in `argv[]` and `envp[]` the runner for `user_path`.
fn expand_runner(tracee: &mut Tracee, host_path: &mut Vec<u8>, user_path: &mut Vec<u8>) -> c_int {
    let mut envp: *mut ArrayOfXPointers = std::ptr::null_mut();
    let status = unsafe { crate::aoxp::fetch_array_of_xpointers(tracee, &mut envp, SYSARG_3, 0) };
    if status < 0 {
        return status;
    }

    // Environment variables are compared with the "name" part of the
    // "name=value" string format.
    unsafe {
        (*envp).compare_xpointee = Some(crate::execve::ldso::compare_xpointee_env);
    }

    if !crate::elf::is_host_elf(tracee, host_path) {
        let mut argv: *mut ArrayOfXPointers = std::ptr::null_mut();

        if std::env::var_os("PROOT_USE_LOADER_FOR_QEMU").is_none() {
            tracee.skip_proot_loader = true;
        }

        let status = unsafe { crate::aoxp::fetch_array_of_xpointers(tracee, &mut argv, SYSARG_2, 0) };
        if status < 0 {
            return status;
        }

        let mut argv0: *mut std::ffi::c_void = std::ptr::null_mut();
        let status = unsafe { read_xpointee_as_string(argv, 0, &mut argv0) };
        if status < 0 {
            return status;
        }

        // Assuming PRoot was invoked this way:
        //
        //     proot -q 'qemu-arm -cpu cortex-a9' ...
        //
        // a call to:
        //
        //     execve("/bin/true", { "true", NULL }, ...)
        //
        // becomes:
        //
        //     execve("/usr/bin/qemu", { "qemu", "-cpu", "cortex-a9",
        //           "-0", "true", "/bin/true", NULL }, ...)
        let nb_qemu_args = qemu_length(tracee) - 1;
        let status = unsafe {
            crate::aoxp::resize_array_of_xpointers(
                argv,
                1,
                nb_qemu_args as isize + 2,
            )
        };
        if status < 0 {
            return status;
        }

        for i in 0..nb_qemu_args {
            let status = unsafe {
                crate::aoxp::write_xpointee(argv, i, *tracee.qemu.add(i) as *const libc::c_void)
            };
            if status < 0 {
                return status;
            }
        }

        let objects: [*const libc::c_void; 3] = [
            b"-0\0".as_ptr() as *const libc::c_void,
            argv0 as *const libc::c_void,
            {
                let mut p = user_path.clone();
                p.push(0);
                Box::leak(p.into_boxed_slice()).as_ptr() as *const libc::c_void
            },
        ];
        let status = unsafe {
            crate::aoxp::write_xpointees(argv, nb_qemu_args, 3, &objects)
        };
        if status < 0 {
            return status;
        }

        // Ensure LD_ features should not be applied to QEMU itself.
        let status = unsafe {
            crate::execve::ldso::ldso_env_passthru(tracee, envp, argv, b"-E\0", b"-U\0", nb_qemu_args)
        };
        if status < 0 {
            return status;
        }

        let status = unsafe { crate::aoxp::push_array_of_xpointers(argv, SYSARG_2) };
        if status < 0 {
            return status;
        }

        // Launch the runner in lieu of the initial program.
        assert!(!tracee.qemu.is_null());
        assert!(!unsafe { (*tracee.qemu).is_null() });

        let qemu0 = unsafe { path_bytes(*tracee.qemu) };
        assert!(qemu0.first() == Some(&b'/'));
        *host_path = qemu0.clone();

        if tracee.skip_proot_loader {
            *user_path = host_path.clone();
        } else {
            let mut rooted = HOST_ROOTFS.as_bytes().to_vec();
            rooted.extend_from_slice(host_path);
            *user_path = rooted;
        }
    }

    // Provide information to the host dynamic linker to find host libraries.
    let status = unsafe { rebuild_host_ldso_paths(tracee, host_path, envp) };
    if status < 0 {
        return status;
    }

    unsafe { crate::aoxp::push_array_of_xpointers(envp, SYSARG_3) }
}

/// Get the path to the loader for `tracee`.
fn get_loader_path(tracee: &Tracee) -> Option<Vec<u8>> {
    if !tracee.load_info.is_null() && is_class32(unsafe { &(*tracee.load_info).elf_header }) {
        return std::env::var_os("PROOT_LOADER_32")
            .map(|v| std::os::unix::ffi::OsStrExt::as_bytes(v.as_os_str()).to_vec())
            .or_else(|| Some(b"libloader32.so".to_vec()));
    }

    std::env::var_os("PROOT_LOADER")
        .map(|v| std::os::unix::ffi::OsStrExt::as_bytes(v.as_os_str()).to_vec())
        .or_else(|| Some(b"libloader.so".to_vec()))
}

/// `translate_execve_enter()`: extract all the information that will be
/// required by `translate_execve_exit()`.
pub fn translate_execve_enter(tracee: &mut Tracee) -> c_int {
    if is_notification_ptraced_load_done(tracee) {
        // Syscalls can now be reported to its ptracer.
        tracee.as_ptracee.ignore_loader_syscalls = false;

        // Cancel this spurious execve, it was only used as a notification.
        set_sysnum(tracee, PR_void);
        return 0;
    }

    let mut user_path = Vec::new();
    let status = get_sysarg_path(tracee, &mut user_path, SYSARG_1);
    if status < 0 {
        return status;
    }

    // Remember the user path before it is overwritten by expand_shebang().
    let mut raw_path: Option<Vec<u8>> = Some(user_path.clone());

    let mut host_path = Vec::new();
    let status = expand_shebang(tracee, &mut host_path, &mut user_path);
    if status < 0 {
        // The Linux kernel actually returns -EACCES when trying to execute a
        // directory.
        return if status == -libc::EISDIR {
            -libc::EACCES
        } else {
            status
        };
    }

    // user_path is modified only if there's an interpreter (ie. for a script
    // or with qemu).
    if status == 0 && tracee.qemu.is_null() {
        raw_path = None;
    }

    // Remember the new value for "/proc/self/exe".
    tracee.host_exe = host_path.clone();

    let mut proc_exe = ExecveProcExeState {
        host_path: host_path.clone(),
        guest_path: Vec::new(),
        substituted: false,
    };
    let status = notify_extensions(tracee, Event::ExecveProcExe(&mut proc_exe));
    let mut new_exe;
    let status = if status >= 0 && proc_exe.substituted {
        new_exe = proc_exe.guest_path.clone();
        0
    } else {
        new_exe = host_path.clone();
        detranslate_path(tracee, &mut new_exe, None)
    };
    if status >= 0 {
        tracee.new_exe = new_exe;
    } else {
        tracee.new_exe = Vec::new();
    }

    tracee.skip_proot_loader = false;
    if !tracee.qemu.is_null() {
        let status = expand_runner(tracee, &mut host_path, &mut user_path);
        if status < 0 {
            return status;
        }
    }

    if !tracee.load_info.is_null() {
        talloc::talloc_free(tracee.load_info as Ctx);
        tracee.load_info = std::ptr::null_mut();
    }

    if tracee.skip_proot_loader {
        tracee.load_info = std::ptr::null_mut();
        unsafe {
            (*tracee.heap).disabled = true;
        }

        return set_sysarg_path(tracee, &host_path, SYSARG_1);
    }

    let load_info = talloc::talloc_zero_size(
        tracee as *mut Tracee as Ctx,
        std::mem::size_of::<LoadInfo>(),
    ) as *mut LoadInfo;
    if load_info.is_null() {
        return -libc::ENOMEM;
    }
    tracee.load_info = load_info;

    unsafe {
        (*load_info).host_path = talloc_path(load_info as Ctx, &host_path);
        if (*load_info).host_path.is_null() {
            return -libc::ENOMEM;
        }

        (*load_info).user_path = talloc_path(load_info as Ctx, &user_path);
        if (*load_info).user_path.is_null() {
            return -libc::ENOMEM;
        }

        (*load_info).raw_path = match raw_path {
            Some(raw) => talloc_path(load_info as Ctx, &raw),
            None => {
                // talloc_reference() of the load info's own user path.
                (*load_info).user_path
            }
        };
        if (*load_info).raw_path.is_null() {
            return -libc::ENOMEM;
        }

        let status = extract_load_info(tracee, &mut *load_info);
        if status < 0 {
            return status;
        }

        if !(*load_info).interp.is_null() {
            let status = extract_load_info(tracee, &mut *(*load_info).interp);
            if status < 0 {
                return status;
            }

            // An ELF interpreter is supposed to be standalone.
            if !(*(*load_info).interp).interp.is_null() {
                talloc::talloc_free((*(*load_info).interp).interp as Ctx);
                (*(*load_info).interp).interp = std::ptr::null_mut();
            }
        }
    }

    compute_load_addresses(tracee);

    // Execute the loader instead of the program.
    let Some(loader_path) = get_loader_path(tracee) else {
        return -libc::ENOENT;
    };

    let status = set_sysarg_path(tracee, &loader_path, SYSARG_1);
    if status < 0 {
        return status;
    }

    // Mask to its ptracer syscalls performed by the loader.
    tracee.as_ptracee.ignore_loader_syscalls = true;

    0
}

/// `mem_prepare_after_execve()`: nothing to do, kept for the C shape.
pub fn mem_prepare_after_execve(_tracee: &mut Tracee) {}

#[cfg(test)]
mod tests {
    use super::*;

    /// Regression test: the program and its interpreter were once given the
    /// same load base, so ld.so overwrote the program image at startup.
    #[test]
    fn exec_and_interp_load_bases_differ() {
        assert_ne!(EXEC_PIC_ADDRESS, INTERP_PIC_ADDRESS);
        assert_ne!(EXEC_PIC_ADDRESS_32, INTERP_PIC_ADDRESS_32);
    }

    #[test]
    fn load_bases_are_page_aligned() {
        // aarch64 needs 64 KiB: that covers 16 KiB-page kernels and the
        // segment alignment of aarch64 glibc objects.
        #[cfg(target_arch = "aarch64")]
        let alignment: Word = 0x10000;
        #[cfg(not(target_arch = "aarch64"))]
        let alignment: Word = 0x1000;

        for base in [
            EXEC_PIC_ADDRESS,
            EXEC_PIC_ADDRESS_32,
            INTERP_PIC_ADDRESS,
            INTERP_PIC_ADDRESS_32,
        ] {
            assert_eq!(base % alignment, 0, "{base:#x} is misaligned");
        }
    }
}
