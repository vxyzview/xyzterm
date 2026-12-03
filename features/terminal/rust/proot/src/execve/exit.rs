//! Port of `execve/exit.c` and `loader/script.h`: transcript the load
//! information into a loader script and hand it over to the tracee.

#![allow(dead_code, non_snake_case)]

use std::os::raw::{c_char, c_int, c_void};

use crate::abi::{is_32on64_mode, sizeof_word};
use crate::auxv::{fetch_elf_aux_vectors, get_elf_aux_vectors_address, ElfAuxVector};
use crate::compat::{Word, AT_NULL, PTRACE_O_TRACEEXEC};
use crate::elf::{elf_phnum, elf_phoff, elf_phentsize, is_class32, ElfHeader};
use crate::execve::{
    is_notification_ptraced_load_done, mem_prepare_after_execve, path_bytes, talloc_path,
    LoadInfo, Mapping,
};
use crate::mem::{peek_word, write_data};
use crate::note::{note, ERROR, INTERNAL};
use crate::path::binding::{free_binding, get_binding, insort_binding3};
use crate::path::temp::create_temp_file;
use crate::path::{compare_paths, Comparison, Side};
use crate::reg::{
    peek_reg, poke_reg, save_current_regs, Reg, RegVersion, INSTR_POINTER, STACK_POINTER,
    SYSARG_RESULT, USERARG_1,
};
use crate::sysnum::{set_sysnum, PR_execve};
use crate::talloc::{self, Ctx};
use crate::tracee::{Heap, Tracee};

// Loader script actions, see `loader/script.h`.
const LOAD_ACTION_OPEN_NEXT: Word = 0;
const LOAD_ACTION_OPEN: Word = 1;
const LOAD_ACTION_MMAP_FILE: Word = 2;
const LOAD_ACTION_MMAP_ANON: Word = 3;
const LOAD_ACTION_MAKE_STACK_EXEC: Word = 4;
const LOAD_ACTION_START_TRACED: Word = 5;
const LOAD_ACTION_START: Word = 6;

// Size of the `action` field plus the action-specific payload.
const OPEN_STATEMENT_SIZE: usize = 16;
const MMAP_STATEMENT_SIZE: usize = 48;
const MAKE_STACK_EXEC_STATEMENT_SIZE: usize = 16;
const START_STATEMENT_SIZE: usize = 64;

fn set_word(buffer: &mut [u8], offset: usize, value: Word) {
    let bytes = value.to_ne_bytes();
    buffer[offset..offset + bytes.len()].copy_from_slice(&bytes);
}

/// Fill `path` with the content of `vectors`, formatted according to
/// `ptracee`'s current ABI.
fn fill_file_with_auxv(ptracee: &Tracee, path: &[u8], vectors: *const ElfAuxVector) -> c_int {
    let current_sizeof_word = sizeof_word(ptracee) as isize;

    let mut name = path.to_vec();
    name.push(0);
    let fd = unsafe { libc::open(name.as_ptr() as *const c_char, libc::O_WRONLY) };
    if fd < 0 {
        return -1;
    }

    let mut i = 0usize;
    let status;
    loop {
        let vector = unsafe { &*vectors.add(i) };
        let mut value = vector.r#type;

        let mut written = unsafe {
            libc::write(
                fd,
                &value as *const Word as *const c_void,
                current_sizeof_word as usize,
            )
        };
        if written < current_sizeof_word {
            status = -1;
            break;
        }

        value = vector.value;
        written = unsafe {
            libc::write(
                fd,
                &value as *const Word as *const c_void,
                current_sizeof_word as usize,
            )
        };
        if written < current_sizeof_word {
            status = -1;
            break;
        }

        let last = vector.r#type == AT_NULL;
        i += 1;
        if last {
            status = 0;
            break;
        }
    }

    unsafe { libc::close(fd) };
    status
}

/// Bind the content of `vectors` over /proc/{ptracee->pid}/auxv.  This
/// function returns -1 if an error occurred, otherwise 0.
fn bind_proc_pid_auxv(ptracee: &Tracee) -> c_int {
    let vectors_address = get_elf_aux_vectors_address(ptracee);
    if vectors_address == 0 {
        return -1;
    }

    let vectors = fetch_elf_aux_vectors(ptracee, vectors_address);
    if vectors.is_null() {
        return -1;
    }

    // Path to these ELF auxiliary vectors.
    let mut guest = format!("/proc/{}/auxv", ptracee.pid).into_bytes();
    guest.push(0);
    let guest_path = talloc_path(ptracee.ctx, &guest);
    if guest_path.is_null() {
        return -1;
    }

    // Remove binding to this path, if any.  It contains ELF auxiliary
    // vectors of the previous execve(2).
    if let Some(binding) = get_binding(ptracee, Side::Guest, &guest) {
        if compare_paths(unsafe { &(*binding).guest }, &guest[..guest.len() - 1]) == Comparison::PathsAreEqual {
            free_binding(ptracee, binding);
        }
    }

    let host_path = match create_temp_file(ptracee.ctx, "auxv") {
        Some(path) => path,
        None => return -1,
    };

    let status = fill_file_with_auxv(ptracee, &host_path, vectors);
    if status < 0 {
        return -1;
    }

    // Note: this binding will be removed once ptracee gets freed.
    let binding = insort_binding3(
        ptracee,
        ptracee.life_context,
        &host_path,
        &guest,
    );
    if binding.is_null() {
        return -1;
    }

    // This temporary file (host_path) will be removed once the binding is
    // freed.
    let host_owner = talloc_path(ptracee.ctx, &host_path);
    if !host_owner.is_null() {
        talloc::talloc_reparent(ptracee.ctx, binding as Ctx, host_owner as Ctx);
    }

    0
}

/// Convert `mappings` into load script statements at `cursor` (`offset`),
/// returning the new cursor offset.
fn transcript_mappings(
    buffer: &mut [u8],
    mut offset: usize,
    mappings: *const Mapping,
    nb_mappings: usize,
) -> usize {
    for i in 0..nb_mappings {
        let mapping = unsafe { &*mappings.add(i) };

        set_word(
            buffer,
            offset,
            if mapping.flags & (libc::MAP_ANONYMOUS as Word) != 0 {
                LOAD_ACTION_MMAP_ANON
            } else {
                LOAD_ACTION_MMAP_FILE
            },
        );
        set_word(buffer, offset + 8, mapping.addr);
        set_word(buffer, offset + 16, mapping.length);
        set_word(buffer, offset + 24, mapping.prot);
        set_word(buffer, offset + 32, mapping.offset);
        set_word(buffer, offset + 40, mapping.clear_length);

        offset += MMAP_STATEMENT_SIZE;
    }
    offset
}

unsafe fn elf_entry(header: &ElfHeader) -> Word {
    if is_class32(header) {
        header.class32.e_entry as Word
    } else {
        header.class64.e_entry as Word
    }
}

unsafe fn mapping_count(load_info: &LoadInfo) -> usize {
    load_info.nb_mappings
}

/// Convert `tracee->load_info` into a load script, then transfer this latter
/// into `tracee`'s memory.
fn transfer_load_script(tracee: &mut Tracee) -> c_int {
    static mut PAGE: Option<(Word, Word)> = None;

    let stack_pointer = peek_reg(tracee, RegVersion::Current, STACK_POINTER);
    let sizeof_word = sizeof_word(tracee) as Word;

    let page = unsafe { std::ptr::read(std::ptr::addr_of!(PAGE)) };
    let (_page_size, page_mask) = match page {
        Some(page) => page,
        None => {
            let size = unsafe { libc::sysconf(libc::_SC_PAGE_SIZE) };
            let size = if size <= 0 { 0x1000 } else { size as Word };
            let page = (size, !(size - 1));
            unsafe { std::ptr::write(std::ptr::addr_of_mut!(PAGE), Some(page)) };
            page
        }
    };

    // Capture argv[0]'s address from the initial stack as the correct
    // AT_EXECFN value.  The kernel sets AT_EXECFN to the loader temp file
    // path; argv[0] holds the actual program name.  This is stored so that
    // prctl(PR_GET_AUXV) can be fixed up later in the syscall exit handler,
    // since PR_GET_AUXV reads from kernel memory and bypasses the loader's
    // in-memory auxv patch.
    tracee.execfn_addr = peek_word(tracee, stack_pointer + sizeof_word);

    let load_info = unsafe { &*tracee.load_info };
    let interp = load_info.interp;

    let needs_executable_stack = load_info.needs_executable_stack
        || (!interp.is_null() && unsafe { (*interp).needs_executable_stack });

    let user_path1 = unsafe { path_bytes(load_info.user_path) };
    let user_path2 = unsafe {
        if interp.is_null() {
            Vec::new()
        } else {
            path_bytes((*interp).user_path)
        }
    };

    let string1_size = user_path1.len() + 1;
    let string2_size = if interp.is_null() { 0 } else { user_path2.len() + 1 };
    let raw_path = load_info.raw_path;
    let raw_is_user = raw_path.is_null() || raw_path == load_info.user_path;
    let string3_size = if raw_is_user { 0 } else { unsafe { path_bytes(raw_path).len() + 1 } };

    // A padding will be appended at the end of the load script
    // (a.k.a "strings area") to ensure this latter is aligned to a word
    // boundary, for the sake of performance (or 16 bytes, since AArch64
    // needs SP 16-bytes-aligned).
    #[cfg(target_arch = "aarch64")]
    let padding_alignment = 16usize;
    #[cfg(not(target_arch = "aarch64"))]
    let padding_alignment = sizeof_word as usize;
    let padding_size = (stack_pointer as usize - string1_size - string2_size - string3_size)
        % padding_alignment;

    let strings_size = string1_size + string2_size + string3_size + padding_size;
    let string1_address = stack_pointer - strings_size as Word;
    let string2_address = stack_pointer - strings_size as Word + string1_size as Word;
    let string3_address = if string3_size == 0 {
        string1_address
    } else {
        stack_pointer - strings_size as Word + string1_size as Word + string2_size as Word
    };

    // Compute the size of the load script.
    let mut script_size = OPEN_STATEMENT_SIZE
        + MMAP_STATEMENT_SIZE * unsafe { mapping_count(&load_info) };
    if !interp.is_null() {
        script_size += OPEN_STATEMENT_SIZE + MMAP_STATEMENT_SIZE * unsafe { mapping_count(&*interp) };
    }
    if needs_executable_stack {
        script_size += MAKE_STACK_EXEC_STATEMENT_SIZE;
    }
    script_size += START_STATEMENT_SIZE;

    // Allocate enough room for both the load script and the strings area.
    let buffer_size = script_size + strings_size;
    let mut buffer = vec![0u8; buffer_size];
    let mut cursor = 0usize;

    // Load script statement: open.
    set_word(&mut buffer, cursor, LOAD_ACTION_OPEN);
    set_word(&mut buffer, cursor + 8, string1_address);
    cursor += OPEN_STATEMENT_SIZE;

    // Load script statements: mmap.
    cursor = transcript_mappings(
        &mut buffer,
        cursor,
        load_info.mappings,
        unsafe { mapping_count(&load_info) },
    );

    let entry_point;
    if !interp.is_null() {
        // Load script statement: open next.
        set_word(&mut buffer, cursor, LOAD_ACTION_OPEN_NEXT);
        set_word(&mut buffer, cursor + 8, string2_address);
        cursor += OPEN_STATEMENT_SIZE;

        // Load script statements: mmap.
        cursor = transcript_mappings(
            &mut buffer,
            cursor,
            unsafe { (*interp).mappings },
            unsafe { mapping_count(&*interp) },
        );

        entry_point = unsafe { elf_entry(&(*interp).elf_header) };
    } else {
        entry_point = unsafe { elf_entry(&load_info.elf_header) };
    }

    if needs_executable_stack {
        // Load script statement: stack_exec.
        set_word(&mut buffer, cursor, LOAD_ACTION_MAKE_STACK_EXEC);
        set_word(&mut buffer, cursor + 8, stack_pointer & page_mask);
        cursor += MAKE_STACK_EXEC_STATEMENT_SIZE;
    }

    // Load script statement: start.
    set_word(
        &mut buffer,
        cursor,
        if tracee.as_ptracee.ptracer.is_null() {
            LOAD_ACTION_START
        } else {
            LOAD_ACTION_START_TRACED
        },
    );
    // START statement, in the field order of `loader/script.h`:
    // stack_pointer, entry_point, at_phdr, at_phent, at_phnum, at_entry,
    // at_execfn.  at_phdr is the runtime address of the main program's
    // program headers, not their file offset.
    set_word(&mut buffer, cursor + 8, stack_pointer);
    set_word(&mut buffer, cursor + 16, entry_point);
    set_word(
        &mut buffer,
        cursor + 24,
        elf_phoff(&load_info.elf_header) as Word + unsafe { (*load_info.mappings).addr },
    );
    set_word(&mut buffer, cursor + 32, elf_phentsize(&load_info.elf_header) as Word);
    set_word(&mut buffer, cursor + 40, elf_phnum(&load_info.elf_header) as Word);
    set_word(&mut buffer, cursor + 48, unsafe { elf_entry(&load_info.elf_header) });
    set_word(&mut buffer, cursor + 56, string3_address);
    cursor += START_STATEMENT_SIZE;

    // Sanity check.
    debug_assert_eq!(cursor, script_size);

    // Convert the load script to the expected format.
    if is_32on64_mode(tracee) {
        let mut i = 0usize;
        while i * 8 < cursor {
            let value = unsafe {
                std::ptr::read_unaligned(buffer.as_ptr().add(i * 8) as *const u64)
            };
            unsafe {
                std::ptr::write_unaligned(
                    buffer.as_mut_ptr().add(i * 4) as *mut u32,
                    value as u32,
                );
            }
            i += 1;
        }
    }

    // Concatenate the load script and the strings.
    cursor = script_size;
    buffer[cursor..cursor + user_path1.len()].copy_from_slice(&user_path1);
    buffer[cursor + user_path1.len()] = 0;
    cursor += string1_size;

    if string2_size != 0 {
        buffer[cursor..cursor + user_path2.len()].copy_from_slice(&user_path2);
        buffer[cursor + user_path2.len()] = 0;
        cursor += string2_size;
    }

    if string3_size != 0 {
        let raw = unsafe { path_bytes(raw_path) };
        buffer[cursor..cursor + raw.len()].copy_from_slice(&raw);
        buffer[cursor + raw.len()] = 0;
        cursor += string3_size;
    }

    // Sanity check.
    cursor += padding_size;
    debug_assert_eq!(cursor, buffer_size);

    // Allocate enough room in tracee's memory for the load script, and make
    // the first user argument points to this location.  Note that it is safe
    // to update the stack pointer manually since we are in execve sysexit.
    // However it should be done before transfering data since the kernel
    // might not allow page faults below the stack pointer.
    poke_reg(tracee, STACK_POINTER, stack_pointer - buffer_size as Word);
    poke_reg(tracee, USERARG_1, stack_pointer - buffer_size as Word);

    // Copy everything in the tracee's memory at once.
    let status = write_data(
        tracee,
        stack_pointer - buffer_size as Word,
        buffer.as_ptr(),
        buffer_size as Word,
    );
    if status < 0 {
        return status;
    }

    // Remember we are in the sysexit stage, so be sure the current register
    // values will be used as-is at the end.
    save_current_regs(tracee, RegVersion::Original);
    tracee._regs_were_changed = true;

    0
}

/// Start the loading of `tracee`.  This function returns no error since it's
/// either too late to do anything useful (the calling process is already
/// replaced) or the error reported by the kernel (syscall_result < 0) will be
/// propagated as-is.
pub fn translate_execve_exit(tracee: &mut Tracee) {
    tracee.auxv_fd = -1;

    #[cfg(target_arch = "aarch64")]
    {
        // The syscalls of the new program follow its ABI from now on.  The
        // registers tell the mode the process actually runs in, the one of
        // the loader or of the runner, which matches the program, or the
        // former one if execve(2) failed.
        tracee.is_aarch32 = crate::abi::is_aarch32_regs(tracee, RegVersion::Current);
    }

    if tracee.skip_proot_loader {
        tracee.restore_original_regs = false;
        tracee.seen_execve = true;
        return;
    }

    if is_notification_ptraced_load_done(tracee) {
        // Be sure not to confuse the ptracer with an unexpected
        // syscall/returned value.
        poke_reg(tracee, SYSARG_RESULT, 0);
        set_sysnum(tracee, PR_execve);

        // According to most ABIs, all registers have undefined values at
        // program startup except: the stack pointer, the instruction
        // pointer, the rtld_fini pointer and the state flags.
        poke_reg(
            tracee,
            STACK_POINTER,
            peek_reg(tracee, RegVersion::Original, crate::reg::SYSARG_2),
        );
        poke_reg(
            tracee,
            INSTR_POINTER,
            peek_reg(tracee, RegVersion::Original, crate::reg::SYSARG_3),
        );
        poke_reg(tracee, Reg::RtldFini, 0);
        poke_reg(tracee, Reg::StateFlags, 0);

        // Restore registers to their current values.
        save_current_regs(tracee, RegVersion::Original);
        tracee._regs_were_changed = true;

        // This is required to make GDB work correctly under PRoot, however
        // it deserves to be used unconditionally.
        bind_proc_pid_auxv(tracee);

        // If the PTRACE_O_TRACEEXEC option is *not* in effect for the
        // execing tracee, the kernel delivers an extra SIGTRAP to the tracee
        // after execve(2) *returns*.  This signal is delayed so far since
        // the program was not fully loaded yet; GDB would get "invalid
        // adress" errors otherwise.
        if tracee.as_ptracee.options & PTRACE_O_TRACEEXEC == 0 {
            unsafe { libc::kill(tracee.pid, libc::SIGTRAP) };
        }

        return;
    }

    let syscall_result = peek_reg(tracee, RegVersion::Current, SYSARG_RESULT);
    if (syscall_result as i32) < 0 {
        return;
    }

    // The guest program is now running; PR_SET_NO_NEW_PRIVS calls from here
    // on belong to the guest, not to PRoot's own pre-execve setup.
    tracee.seen_execve = true;

    // Its descriptors opened with O_CLOEXEC were closed without close(2),
    // see remember_fd_path().
    crate::path::forget_fd_path(tracee.pid, -1);
    crate::netlink_fds::unshare_netlink_fds_after_execve(tracee);

    // Execve happened; commit the new "/proc/self/exe".
    if !tracee.new_exe.is_empty() {
        tracee.exe = tracee.new_exe.clone();
    }

    // New processes have no heap.
    if talloc::talloc_reference_count(tracee.heap as Ctx) >= 1 {
        talloc::talloc_unlink(tracee as *mut Tracee as Ctx, tracee.heap as *mut u8);
        tracee.heap = talloc::talloc_zero_size(
            tracee.ctx,
            std::mem::size_of::<Heap>(),
        ) as *mut Heap;
        if tracee.heap.is_null() {
            note(Some(tracee), ERROR, INTERNAL, "can't alloc heap after execve");
        }
    } else {
        unsafe { std::ptr::write_bytes(tracee.heap, 0, 1) };
    }

    // Transfer the load script to the loader.
    mem_prepare_after_execve(tracee);
    let status = transfer_load_script(tracee);
    if status < 0 {
        note(
            Some(tracee),
            ERROR,
            INTERNAL,
            &format!(
                "can't transfer load script: {}",
                std::io::Error::from_raw_os_error(-status)
            ),
        );
    }
}

