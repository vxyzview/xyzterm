//! Port of `execve/ldso.c`: rebuild `LD_LIBRARY_PATH` for host (QEMU)
//! programs, and pass the `LD_` variables through to the emulated program.

#![allow(dead_code, non_snake_case)]

use std::os::raw::{c_char, c_int, c_void};

use crate::aoxp::{
    find_xpointee, read_xpointee_as_string, resize_array_of_xpointers,
    write_xpointee, write_xpointees, ArrayOfXPointers,
};
use crate::compat::HOST_ROOTFS;
use crate::elf::{
    dynamic_tag, dynamic_val, elf_phnum, iterate_program_headers, open_elf,
    program_filesz, program_memsz, program_offset, program_type, program_vaddr,
    DynamicEntry, ElfHeader, ProgramHeader, DT_RPATH, DT_RUNPATH, DT_STRTAB,
    PT_DYNAMIC, PT_LOAD,
};
use crate::talloc::{self, Ctx};
use crate::tracee::Tracee;

const ARG_MAX: usize = 131072;

/// The bytes of a C string.
unsafe fn cstr_bytes(s: *const c_char) -> Vec<u8> {
    if s.is_null() {
        return Vec::new();
    }
    let mut length = 0;
    while *s.add(length) != 0 {
        length += 1;
    }
    std::slice::from_raw_parts(s as *const u8, length).to_vec()
}

/// Check if the environment `variable` has the given `name`.
pub fn is_env_name(variable: &[u8], name: &[u8]) -> bool {
    variable.first() == name.first()
        && name.len() < variable.len()
        && variable[name.len()] == b'='
        && &variable[..name.len()] == name
}

/// Compare the `reference` environment variable name with the one pointed to
/// by the entry in `envp` at `index`.
pub unsafe fn compare_xpointee_env(
    envp: *mut ArrayOfXPointers,
    index: usize,
    reference: *const c_void,
) -> c_int {
    assert!(index < (*envp).length);

    let mut value: *mut c_void = std::ptr::null_mut();
    let status = read_xpointee_as_string(envp, index, &mut value);
    if status < 0 {
        return status;
    }

    if value.is_null() {
        return 0;
    }

    is_env_name(&cstr_bytes(value as *const c_char), &cstr_bytes(reference as *const c_char))
        as c_int
}

/// Ensure that environment variables related to the dynamic linker are
/// applied to the emulated program, not to QEMU itself.
pub unsafe fn ldso_env_passthru(
    tracee: &Tracee,
    envp: *mut ArrayOfXPointers,
    argv: *mut ArrayOfXPointers,
    define: &[u8],
    undefine: &[u8],
    offset: usize,
) -> c_int {
    let mut has_seen_library_path = false;

    let mut i = 0;
    while i < (*envp).length {
        let mut env: *mut c_char = std::ptr::null_mut();

        let status = read_xpointee_as_string(envp, i, &mut env as *mut *mut c_char as *mut *mut c_void);
        if status < 0 {
            return status;
        }

        // Skip variables that do not start with "LD_".
        if env.is_null() || cstr_bytes(env).starts_with(b"LD_") == false {
            i += 1;
            continue;
        }

        // When a host program executes a guest program, use the value of
        // LD_LIBRARY_PATH as it was before being swapped by the mixed-mode
        // support.
        if !tracee.host_ldso_paths.is_null()
            && !tracee.guest_ldso_paths.is_null()
            && is_env_name(&cstr_bytes(env), b"LD_LIBRARY_PATH")
            && cstr_bytes(env) == cstr_bytes(tracee.host_ldso_paths)
        {
            env = tracee.guest_ldso_paths as *mut c_char;
        }

        let env_bytes = cstr_bytes(env);
        let mut matched = false;
        let names: &[&[u8]] = &[
            b"LD_PRELOAD",
            b"LD_BIND_NOW",
            b"LD_TRACE_LOADED_OBJECTS",
            b"LD_AOUT_LIBRARY_PATH",
            b"LD_AOUT_PRELOAD",
            b"LD_AUDIT",
            b"LD_BIND_NOT",
            b"LD_DEBUG",
            b"LD_DEBUG_OUTPUT",
            b"LD_DYNAMIC_WEAK",
            b"LD_HWCAP_MASK",
            b"LD_KEEPDIR",
            b"LD_NOWARN",
            b"LD_ORIGIN_PATH",
            b"LD_POINTER_GUARD",
            b"LD_PROFILE",
            b"LD_PROFILE_OUTPUT",
            b"LD_SHOW_AUXV",
            b"LD_USE_LOAD_BIAS",
            b"LD_VERBOSE",
            b"LD_WARN",
        ];

        let mut was_library_path = false;
        if is_env_name(&env_bytes, b"LD_LIBRARY_PATH") {
            has_seen_library_path = true;
            was_library_path = true;
            matched = true;
        } else {
            for name in names {
                if is_env_name(&env_bytes, name) {
                    matched = true;
                    break;
                }
            }
        }
        let _ = was_library_path;

        if matched {
            // Errors are not fatal here.
            let status = resize_array_of_xpointers(argv, offset, 2);
            if status >= 0 {
                let mut define_owner = define.to_vec();
                define_owner.push(0);
                let status = write_xpointees(
                    argv,
                    offset,
                    2,
                    &[
                        define_owner.as_ptr() as *const c_void,
                        env as *const c_void,
                    ],
                );
                if status < 0 {
                    return status;
                }
            }
            write_xpointee(envp, i, b"\0".as_ptr() as *const c_void);
            i += 1;
            continue;
        }

        i += 1;
    }

    if !has_seen_library_path {
        // Errors are not fatal here.
        let status = resize_array_of_xpointers(argv, offset, 2);
        if status >= 0 {
            let mut undefine_owner = undefine.to_vec();
            undefine_owner.push(0);
            let status = write_xpointees(
                argv,
                offset,
                2,
                &[
                    undefine_owner.as_ptr() as *const c_void,
                    b"LD_LIBRARY_PATH\0".as_ptr() as *const c_void,
                ],
            );
            if status < 0 {
                return status;
            }
        }
    }

    0
}

/// Add to `host_ldso_paths` the list of `paths` prefixed with the path to the
/// host rootfs.
fn add_host_ldso_paths(host_ldso_paths: &mut Vec<u8>, paths: &[u8]) -> c_int {
    let mut cursor2 = 0usize;

    loop {
        let length2 = paths[cursor2..]
            .iter()
            .position(|&c| c == b':')
            .unwrap_or(paths.len() - cursor2);
        let is_absolute = paths.get(cursor2) == Some(&b'/');

        let length1 = 1 + length2 + if is_absolute { HOST_ROOTFS.len() } else { 0 };

        // Check there's enough room.
        if host_ldso_paths.len() + length1 >= ARG_MAX {
            return -libc::ENOEXEC;
        }

        if !host_ldso_paths.is_empty() {
            host_ldso_paths.push(b':');
        }

        // Since we are executing a host binary under a QEMUlated
        // environment, its library paths are accessed through the
        // "host-rootfs" binding.
        if is_absolute {
            host_ldso_paths.extend_from_slice(HOST_ROOTFS.as_bytes());
        }

        host_ldso_paths.extend_from_slice(&paths[cursor2..cursor2 + length2]);

        cursor2 += length2 + 1;
        if cursor2 == 0 || cursor2 > paths.len() || paths[cursor2 - 1] == 0 {
            break;
        }
    }

    0
}

struct FindProgramHeaderData {
    program_header: ProgramHeader,
    r#type: u32,
    address: u64,
}

/// Add to `xpaths` the paths (':'-separated list) from the file at the given
/// `offset`.
fn add_xpaths(tracee: &mut Tracee, fd: c_int, offset: u64, xpaths: &mut Vec<u8>) -> c_int {
    // Read the complete list of paths.
    let mut paths: Vec<u8> = Vec::new();
    let mut length: usize;
    loop {
        let size = paths.len() + 1024;
        paths.resize(size, 0);

        let status = unsafe {
            libc::pread(
                fd,
                paths.as_mut_ptr().add(length_or(&paths)) as *mut c_void,
                size - length_or(&paths),
                (offset + length_or(&paths) as u64) as libc::off_t,
            )
        };
        if status < 0 {
            return -unsafe { *crate::compat::errno_location() };
        }
        if status == 0 {
            break;
        }

        // strnlen() over the freshly read chunk.
        let chunk = &paths[length_or(&paths)..length_or(&paths) + status as usize];
        length = chunk.iter().position(|&c| c == 0).unwrap_or(chunk.len());
        let new_length = length_or(&paths) + length;
        paths.truncate(new_length);
        if length < status as usize {
            break;
        }
    }
    paths.truncate(paths.iter().position(|&c| c == 0).unwrap_or(paths.len()));

    // Concatenate this list of paths to xpaths.
    if xpaths.is_empty() {
        *xpaths = paths;
    } else {
        xpaths.push(b':');
        xpaths.extend_from_slice(&paths);
    }

    // Keep `tracee` used, as in C where it is the talloc context.
    let _ = tracee;
    0
}

/// The length of `paths`, as the C code tracks it separately from the buffer
/// size (the buffer is always the current length plus 1024).
fn length_or(paths: &Vec<u8>) -> usize {
    paths.len()
}

/// Put the RPATH and RUNPATH dynamic entries from the file `fd` in `rpaths`
/// and `runpaths` respectively.
fn read_ldso_rpaths(
    tracee: &mut Tracee,
    fd: c_int,
    elf_header: &ElfHeader,
    rpaths: &mut Vec<u8>,
    runpaths: &mut Vec<u8>,
) -> c_int {
    let mut data = FindProgramHeaderData {
        program_header: ProgramHeader {
            class64: crate::elf::ProgramHeader64 {
                p_type: 0,
                p_flags: 0,
                p_offset: 0,
                p_vaddr: 0,
                p_paddr: 0,
                p_filesz: 0,
                p_memsz: 0,
                p_align: 0,
            },
        },
        r#type: PT_DYNAMIC,
        address: u64::MAX,
    };

    let status = {
        let mut callback = |eh: &ElfHeader, ph: &ProgramHeader| -> c_int {
            if program_type(eh, ph) != data.r#type {
                return 0;
            }
            data.program_header = *ph;
            if data.address == u64::MAX {
                return 1;
            }
            let start = program_vaddr(eh, ph);
            let end = start + program_memsz(eh, ph);
            if start < end && data.address >= start && data.address <= end {
                return 1;
            }
            0
        };
        iterate_program_headers(Some(tracee), fd, elf_header, &mut callback)
    };
    if status <= 0 {
        return status;
    }
    let dynamic_segment = data.program_header;

    let offsetof_dynamic_segment = program_offset(elf_header, &dynamic_segment);
    let sizeof_dynamic_segment = program_filesz(elf_header, &dynamic_segment);
    let sizeof_dynamic_entry = std::mem::size_of::<DynamicEntry>() as u64;

    if sizeof_dynamic_segment % sizeof_dynamic_entry != 0 {
        return -libc::ENOEXEC;
    }

    let nb_entries = (sizeof_dynamic_segment / sizeof_dynamic_entry) as usize;

    let read_entry = |i: usize| -> Result<DynamicEntry, c_int> {
        let mut entry = DynamicEntry {
            class64: crate::elf::DynamicEntry64 { d_tag: 0, d_val: 0 },
        };
        let status = unsafe {
            libc::pread(
                fd,
                &mut entry as *mut DynamicEntry as *mut c_void,
                std::mem::size_of::<DynamicEntry>(),
                (offsetof_dynamic_segment + (i as u64) * sizeof_dynamic_entry) as libc::off_t,
            )
        };
        if status < 0 {
            return Err(-unsafe { *crate::compat::errno_location() });
        }
        if status != std::mem::size_of::<DynamicEntry>() as isize {
            return Err(-libc::ENOEXEC);
        }
        Ok(entry)
    };

    // Get the address of the *first* string table.
    let mut strtab_address = u64::MAX;
    for i in 0..nb_entries {
        let entry = match read_entry(i) {
            Ok(entry) => entry,
            Err(status) => return status,
        };
        if dynamic_tag(elf_header, &entry) == DT_STRTAB {
            strtab_address = dynamic_val(elf_header, &entry);
            break;
        }
    }

    if strtab_address == u64::MAX {
        return 0;
    }

    data.program_header = ProgramHeader {
        class64: crate::elf::ProgramHeader64 {
            p_type: 0,
            p_flags: 0,
            p_offset: 0,
            p_vaddr: 0,
            p_paddr: 0,
            p_filesz: 0,
            p_memsz: 0,
            p_align: 0,
        },
    };
    data.r#type = PT_LOAD;
    data.address = strtab_address;

    // Search the program header that contains the given string table.
    let status = {
        let mut callback = |eh: &ElfHeader, ph: &ProgramHeader| -> c_int {
            if program_type(eh, ph) != data.r#type {
                return 0;
            }
            data.program_header = *ph;
            if data.address == u64::MAX {
                return 1;
            }
            let start = program_vaddr(eh, ph);
            let end = start + program_memsz(eh, ph);
            if start < end && data.address >= start && data.address <= end {
                return 1;
            }
            0
        };
        iterate_program_headers(Some(tracee), fd, elf_header, &mut callback)
    };
    if status < 0 {
        return status;
    }
    let strtab_segment = data.program_header;

    let strtab_offset = program_offset(elf_header, &strtab_segment) as u64
        + (strtab_address - program_vaddr(elf_header, &strtab_segment));

    for i in 0..nb_entries {
        let entry = match read_entry(i) {
            Ok(entry) => entry,
            Err(status) => return status,
        };
        if dynamic_tag(elf_header, &entry) != DT_RPATH {
            continue;
        }
        let value = dynamic_val(elf_header, &entry);
        if strtab_offset > u64::MAX - value {
            return -libc::ENOEXEC;
        }
        let status = add_xpaths(tracee, fd, strtab_offset + value, rpaths);
        if status < 0 {
            return status;
        }
    }

    for i in 0..nb_entries {
        let entry = match read_entry(i) {
            Ok(entry) => entry,
            Err(status) => return status,
        };
        if dynamic_tag(elf_header, &entry) != DT_RUNPATH {
            continue;
        }
        let value = dynamic_val(elf_header, &entry);
        if strtab_offset > u64::MAX - value {
            return -libc::ENOEXEC;
        }
        let status = add_xpaths(tracee, fd, strtab_offset + value, runpaths);
        if status < 0 {
            return status;
        }
    }

    let _ = elf_phnum(elf_header);
    0
}

/// Rebuild the variable LD_LIBRARY_PATH in `envp` for the program `host_path`
/// according to its RPATH, RUNPATH, and the initial LD_LIBRARY_PATH.
pub unsafe fn rebuild_host_ldso_paths(
    tracee: &mut Tracee,
    host_path: &[u8],
    envp: *mut ArrayOfXPointers,
) -> c_int {
    static INITIAL_LDSO_PATHS: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();

    let mut host_ldso_paths: Vec<u8> = Vec::new();
    let mut rpath_found = false;

    let mut rpaths: Vec<u8> = Vec::new();
    let mut runpaths: Vec<u8> = Vec::new();

    let (fd, elf_header) = match open_elf(host_path) {
        Ok(result) => result,
        Err(status) => return status,
    };

    let status = read_ldso_rpaths(tracee, fd, &elf_header, &mut rpaths, &mut runpaths);
    libc::close(fd);
    if status < 0 {
        return status;
    }

    // 1. DT_RPATH
    if !rpaths.is_empty() && runpaths.is_empty() {
        let status = add_host_ldso_paths(&mut host_ldso_paths, &rpaths);
        if status < 0 {
            return 0; // Not fatal.
        }
        rpath_found = true;
    }

    // 2. LD_LIBRARY_PATH
    let initial = INITIAL_LDSO_PATHS.get_or_init(|| {
        std::env::var_os("LD_LIBRARY_PATH")
            .map(|v| std::os::unix::ffi::OsStrExt::as_bytes(v.as_os_str()).to_vec())
            .unwrap_or_else(|| b"/".to_vec())
    });
    if !initial.is_empty() {
        let status = add_host_ldso_paths(&mut host_ldso_paths, initial);
        if status < 0 {
            return 0; // Not fatal.
        }
    }

    // 3. DT_RUNPATH
    if !runpaths.is_empty() {
        let status = add_host_ldso_paths(&mut host_ldso_paths, &runpaths);
        if status < 0 {
            return 0; // Not fatal.
        }
        rpath_found = true;
    }

    // 4. /etc/ld.so.cache NYI.

    // 5./6. /lib[32|64], /usr/lib[32|64], /usr/local/lib[32|64], then the
    // unprefixed variants.
    let defaults: &[u8] = if crate::elf::is_class32(&elf_header) {
        #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
        {
            b"/lib/i386-linux-gnu:/usr/lib/i386-linux-gnu:/lib32:/usr/lib32:/usr/local/lib32:/lib:/usr/lib:/usr/local/lib"
        }
        #[cfg(not(any(target_arch = "x86", target_arch = "x86_64")))]
        {
            b"/lib32:/usr/lib32:/usr/local/lib32:/lib:/usr/lib:/usr/local/lib"
        }
    } else {
        #[cfg(target_arch = "x86_64")]
        {
            b"/lib/x86_64-linux-gnu:/usr/lib/x86_64-linux-gnu:/lib64:/usr/lib64:/usr/local/lib64:/lib:/usr/lib:/usr/local/lib"
        }
        #[cfg(target_arch = "aarch64")]
        {
            b"/lib/aarch64-linux-gnu:/usr/lib/aarch64-linux-gnu:/lib64:/usr/lib64:/usr/local/lib64:/lib:/usr/lib:/usr/local/lib"
        }
        #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
        {
            b"/lib64:/usr/lib64:/usr/local/lib64:/lib:/usr/lib:/usr/local/lib"
        }
    };
    let status = add_host_ldso_paths(&mut host_ldso_paths, defaults);
    if status < 0 {
        return 0; // Not fatal.
    }

    let index = find_xpointee(envp, b"LD_LIBRARY_PATH\0".as_ptr() as *const c_void);
    if index < 0 {
        return 0; // Not fatal.
    }
    let mut index = index as usize;

    if index == (*envp).length {
        // Allocate a new entry at the end of envp[] when LD_LIBRARY_PATH was
        // not found.
        index = if (*envp).length > 0 {
            (*envp).length - 1
        } else {
            0
        };
        let status = resize_array_of_xpointers(envp, index, 1);
        if status < 0 {
            return 0; // Not fatal.
        }
    } else if tracee.guest_ldso_paths.is_null() {
        // Remember guest LD_LIBRARY_PATH in order to restore it when a host
        // program will execute a guest program.
        let mut env: *mut c_void = std::ptr::null_mut();
        let status = read_xpointee_as_string(envp, index, &mut env);
        if status >= 0 {
            let mut value = cstr_bytes(env as *const c_char);
            value.push(0);
            let ptr = talloc::talloc_size(tracee as *mut Tracee as Ctx, value.len());
            if !ptr.is_null() {
                std::ptr::copy_nonoverlapping(value.as_ptr(), ptr, value.len());
                tracee.guest_ldso_paths = ptr as *const c_char;
            }
        }
    }

    // Forge the new LD_LIBRARY_PATH variable from host_ldso_paths.
    let length1 = "LD_LIBRARY_PATH=".len();
    let length2 = host_ldso_paths.len();
    if ARG_MAX - length2 - 1 < length1 {
        return 0; // Not fatal.
    }
    let mut value = b"LD_LIBRARY_PATH=".to_vec();
    value.extend_from_slice(&host_ldso_paths);
    value.push(0);

    write_xpointee(envp, index, value.as_ptr() as *const c_void);

    // The guest LD_LIBRARY_PATH will be restored only if the host program
    // didn't change it explicitly, so remember its initial value.
    if tracee.host_ldso_paths.is_null() {
        let ptr = talloc::talloc_size(tracee as *mut Tracee as Ctx, value.len());
        if !ptr.is_null() {
            std::ptr::copy_nonoverlapping(value.as_ptr(), ptr, value.len());
            tracee.host_ldso_paths = ptr as *const c_char;
        }
    }

    rpath_found as c_int
}
