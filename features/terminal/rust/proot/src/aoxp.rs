//! Port of `execve/aoxp.c` and `execve/aoxp.h`: arrays of pointers living in
//! the tracee's address space, with locally cached pointees.

#![allow(dead_code, non_snake_case)]

use std::os::raw::{c_char, c_int, c_void};

use crate::abi::{is_32on64_mode, sizeof_word};
use crate::compat::Word;
use crate::mem::{
    alloc_mem, errno, peek_word, read_data, read_string, writev_data,
};
use crate::reg::{peek_reg, poke_reg, Reg, RegVersion};
use crate::talloc::{self, Ctx};
use crate::tracee::Tracee;

/// `ARG_MAX` of `<linux/limits.h>`.
const ARG_MAX: usize = 131072;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct XPointer {
    /// Pointer in the tracee's address space to the current object, if
    /// `local == NULL`.
    pub remote: Word,
    /// Pointer in the tracer's address space to the current object, if
    /// `local != NULL`.
    pub local: *mut c_void,
}

pub type ReadXpointee = unsafe fn(*mut ArrayOfXPointers, usize, *mut *mut c_void) -> c_int;
pub type WriteXpointee = unsafe fn(*mut ArrayOfXPointers, usize, *const c_void) -> c_int;
pub type CompareXpointee = unsafe fn(*mut ArrayOfXPointers, usize, *const c_void) -> c_int;
pub type SizeofXpointee = unsafe fn(*mut ArrayOfXPointers, usize) -> c_int;

pub struct ArrayOfXPointers {
    pub _xpointers: *mut XPointer,
    pub length: usize,
    pub read_xpointee: Option<ReadXpointee>,
    pub write_xpointee: Option<WriteXpointee>,
    pub compare_xpointee: Option<CompareXpointee>,
    pub sizeof_xpointee: Option<SizeofXpointee>,
}

/// `TRACEE(array)`.
fn array_tracee(array: *mut ArrayOfXPointers) -> *mut Tracee {
    Tracee::owning(array as Ctx) as *mut Tracee
}

pub unsafe fn read_xpointee(
    array: *mut ArrayOfXPointers,
    index: usize,
    object: *mut *mut c_void,
) -> c_int {
    ((*array).read_xpointee.unwrap())(array, index, object)
}

pub unsafe fn write_xpointee(
    array: *mut ArrayOfXPointers,
    index: usize,
    object: *const c_void,
) -> c_int {
    ((*array).write_xpointee.unwrap())(array, index, object)
}

pub unsafe fn compare_xpointee(
    array: *mut ArrayOfXPointers,
    index: usize,
    reference: *const c_void,
) -> c_int {
    ((*array).compare_xpointee.unwrap())(array, index, reference)
}

pub unsafe fn sizeof_xpointee(array: *mut ArrayOfXPointers, index: usize) -> c_int {
    ((*array).sizeof_xpointee.unwrap())(array, index)
}

/// Read object pointed to by `array[index]` from the tracee's memory, then
/// make `local_pointer` point to the locally cached version.
pub unsafe fn read_xpointee_as_object(
    array: *mut ArrayOfXPointers,
    index: usize,
    local_pointer: *mut *mut c_void,
) -> c_int {
    assert!(index < (*array).length);

    // Already cached locally?
    if !(*(*array)._xpointers.add(index)).local.is_null() {
        *local_pointer = (*(*array)._xpointers.add(index)).local;
        return 0;
    }

    // Remote NULL is mapped to local NULL.
    if (*(*array)._xpointers.add(index)).remote == 0 {
        (*(*array)._xpointers.add(index)).local = std::ptr::null_mut();
        *local_pointer = std::ptr::null_mut();
        return 0;
    }

    let size = sizeof_xpointee(array, index);
    if size < 0 {
        return size;
    }

    let local = talloc::talloc_size(array as Ctx, size as usize);
    (*(*array)._xpointers.add(index)).local = local as *mut c_void;
    if local.is_null() {
        return -libc::ENOMEM;
    }

    // Copy locally the remote object.
    let status = read_data(
        &*array_tracee(array),
        local,
        (*(*array)._xpointers.add(index)).remote,
        size as Word,
    );
    if status < 0 {
        (*(*array)._xpointers.add(index)).local = std::ptr::null_mut();
        return status;
    }

    *local_pointer = local as *mut c_void;
    0
}

/// Read string pointed to by `array[index]` from the tracee's memory, then
/// make `local_pointer` point to the locally cached version.
pub unsafe fn read_xpointee_as_string(
    array: *mut ArrayOfXPointers,
    index: usize,
    local_pointer: *mut *mut c_void,
) -> c_int {
    assert!(index < (*array).length);

    // Already cached locally?
    if !(*(*array)._xpointers.add(index)).local.is_null() {
        *local_pointer = (*(*array)._xpointers.add(index)).local;
        return 0;
    }

    // Remote NULL is mapped to local NULL.
    if (*(*array)._xpointers.add(index)).remote == 0 {
        (*(*array)._xpointers.add(index)).local = std::ptr::null_mut();
        *local_pointer = std::ptr::null_mut();
        return 0;
    }

    // Copy locally the remote string into a temporary buffer.
    let mut tmp = [0u8; ARG_MAX];
    let status = read_string(
        &*array_tracee(array),
        tmp.as_mut_ptr(),
        (*(*array)._xpointers.add(index)).remote,
        ARG_MAX as Word,
    );
    if status < 0 {
        return status;
    }
    if status as usize >= ARG_MAX {
        return -libc::ENOMEM;
    }

    // Save the local string in a "persistent" buffer.
    let local = talloc::talloc_strdup(array as Ctx, tmp.as_ptr() as *const c_char);
    (*(*array)._xpointers.add(index)).local = local as *mut c_void;
    if local.is_null() {
        return -libc::ENOMEM;
    }

    *local_pointer = local as *mut c_void;
    0
}

/// Number of bytes of the string pointed to by `array[index]`, or `-errno`.
pub unsafe fn sizeof_xpointee_as_string(array: *mut ArrayOfXPointers, index: usize) -> c_int {
    assert!(index < (*array).length);

    let mut string: *mut c_void = std::ptr::null_mut();
    let status = read_xpointee_as_string(array, index, &mut string);
    if status < 0 {
        return status;
    }

    if string.is_null() {
        return 0;
    }

    (libc::strlen(string as *const c_char) + 1) as c_int
}

/// Compare object pointed to by `array[index]` with `local_reference`.
/// Returns 1 if equivalent, 0 otherwise, `-errno` on error.
pub unsafe fn compare_xpointee_generic(
    array: *mut ArrayOfXPointers,
    index: usize,
    local_reference: *const c_void,
) -> c_int {
    assert!(index < (*array).length);

    let mut object: *mut c_void = std::ptr::null_mut();
    let status = read_xpointee(array, index, &mut object);
    if status < 0 {
        return status;
    }

    if object.is_null() && local_reference.is_null() {
        return 1;
    }
    if object.is_null() || local_reference.is_null() {
        return 0;
    }

    let status = sizeof_xpointee(array, index);
    if status < 0 {
        return status;
    }

    (libc::memcmp(object, local_reference, status as usize) == 0) as c_int
}

/// Index in `array` of the first pointee equivalent to `local_reference`,
/// or `-errno`.
pub unsafe fn find_xpointee(array: *mut ArrayOfXPointers, local_reference: *const c_void) -> c_int {
    let mut i = 0;
    while i < (*array).length {
        let status = compare_xpointee(array, i, local_reference);
        if status < 0 {
            return status;
        }
        if status != 0 {
            break;
        }
        i += 1;
    }

    i as c_int
}

/// Make `array[index]` point to a copy of `string`.
pub unsafe fn write_xpointee_as_string(
    array: *mut ArrayOfXPointers,
    index: usize,
    string: *const c_void,
) -> c_int {
    assert!(index < (*array).length);

    let local = talloc::talloc_strdup(array as Ctx, string as *const c_char);
    (*(*array)._xpointers.add(index)).local = local as *mut c_void;
    if local.is_null() {
        return -libc::ENOMEM;
    }

    0
}

/// Make `array[index .. index + nb_xpointees]` point to copies of `objects`.
pub unsafe fn write_xpointees(
    array: *mut ArrayOfXPointers,
    index: usize,
    nb_xpointees: usize,
    objects: &[*const c_void],
) -> c_int {
    let mut status = 0;
    for i in 0..nb_xpointees {
        status = write_xpointee(array, index + i, objects[i]);
        if status < 0 {
            break;
        }
    }
    status
}

/// Resize `array` at `index` by `delta_nb_entries`.
pub unsafe fn resize_array_of_xpointers(
    array: *mut ArrayOfXPointers,
    index: usize,
    delta_nb_entries: isize,
) -> c_int {
    assert!(index < (*array).length);

    if delta_nb_entries == 0 {
        return 0;
    }

    let new_length = (*array).length.wrapping_add_signed(delta_nb_entries);
    let nb_moved_entries = (*array).length - index;

    if delta_nb_entries > 0 {
        let tmp = talloc::talloc_realloc_size(
            array as Ctx,
            (*array)._xpointers as Ctx,
            new_length * std::mem::size_of::<XPointer>(),
        );
        if tmp.is_null() {
            return -libc::ENOMEM;
        }
        (*array)._xpointers = tmp as *mut XPointer;

        std::ptr::copy(
            (*array)._xpointers.add(index),
            (*array)._xpointers.add(index.wrapping_add_signed(delta_nb_entries)),
            nb_moved_entries,
        );

        std::ptr::write_bytes(
            (*array)._xpointers.add(index),
            0,
            delta_nb_entries as usize,
        );
    } else {
        assert!(index >= (-delta_nb_entries) as usize);

        std::ptr::copy(
            (*array)._xpointers.add(index),
            (*array)._xpointers.add(index.wrapping_add_signed(delta_nb_entries)),
            nb_moved_entries,
        );

        let tmp = talloc::talloc_realloc_size(
            array as Ctx,
            (*array)._xpointers as Ctx,
            new_length * std::mem::size_of::<XPointer>(),
        );
        if tmp.is_null() {
            return -libc::ENOMEM;
        }
        (*array)._xpointers = tmp as *mut XPointer;
    }

    (*array).length = new_length;
    0
}

/// Copy into `*array_` the pointer array pointed to by `reg` from `tracee`'s
/// memory space. Only the first `nb_entries` are copied, unless it is 0 then
/// all the entries up to the NULL pointer are copied.
pub unsafe fn fetch_array_of_xpointers(
    tracee: &mut Tracee,
    array_: &mut *mut ArrayOfXPointers,
    reg: Reg,
    nb_entries: usize,
) -> c_int {
    let mut pointer: Word = 1; // ie. != 0

    assert!(!array_.is_null());

    *array_ = talloc::talloc_zero_size(tracee.ctx, std::mem::size_of::<ArrayOfXPointers>())
        as *mut ArrayOfXPointers;
    if (*array_).is_null() {
        return -libc::ENOMEM;
    }
    let array = *array_;

    let address = peek_reg(tracee, RegVersion::Current, reg);

    let mut i = 0;
    while if nb_entries != 0 {
        i < nb_entries
    } else {
        pointer != 0
    } {
        let tmp = talloc::talloc_realloc_size(
            array as Ctx,
            (*array)._xpointers as Ctx,
            (i + 1) * std::mem::size_of::<XPointer>(),
        );
        if tmp.is_null() {
            return -libc::ENOMEM;
        }
        (*array)._xpointers = tmp as *mut XPointer;

        crate::mem::set_errno(0);
        pointer = peek_word(tracee, address + i as Word * sizeof_word(tracee) as Word);
        if errno() != 0 {
            return -errno();
        }

        (*(*array)._xpointers.add(i)).remote = pointer;
        (*(*array)._xpointers.add(i)).local = std::ptr::null_mut();

        i += 1;
    }
    (*array).length = i;

    // By default, assume it is an array of string pointers.
    (*array).read_xpointee = Some(read_xpointee_as_string);
    (*array).sizeof_xpointee = Some(sizeof_xpointee_as_string);
    (*array).write_xpointee = Some(write_xpointee_as_string);

    // By default, use generic callbacks: they rely on array.read_xpointee()
    // and array.sizeof_xpointee().
    (*array).compare_xpointee = Some(compare_xpointee_generic);

    0
}

/// Copy `array` into the tracee's memory space, then put in `reg` the address
/// where it was copied.
pub unsafe fn push_array_of_xpointers(array: *mut ArrayOfXPointers, reg: Reg) -> c_int {
    // Nothing to do, for sure.
    if array.is_null() {
        return 0;
    }

    let tracee = array_tracee(array);
    let word_size = sizeof_word(&*tracee);

    // The pointer table is a POD array in the tracee's memory.
    let pod_array = talloc::talloc_zero_size(tracee.cast::<u8>().cast(), (*array).length * word_size);
    if pod_array.is_null() {
        return -libc::ENOMEM;
    }

    // There's one vector per modified pointee + one vector for the pod array.
    let mut iovecs = talloc::talloc_zero_array_size(
        (*tracee).ctx,
        std::mem::size_of::<libc::iovec>(),
        (*array).length + 1,
    ) as *mut libc::iovec;
    if iovecs.is_null() {
        return -libc::ENOMEM;
    }

    // The pod array is expected to be at the beginning of the allocated
    // memory by the caller.
    let mut total_size = (*array).length * word_size;
    (*iovecs).iov_base = pod_array as *mut c_void;
    (*iovecs).iov_len = total_size;
    let mut local_count = 1;

    // Create one vector for each modified pointee.
    for i in 0..(*array).length {
        if (*(*array)._xpointers.add(i)).local.is_null() {
            continue;
        }

        // At this moment, we only know the offsets in the tracee's memory
        // block.
        (*(*array)._xpointers.add(i)).remote = total_size as Word;

        let size = sizeof_xpointee(array, i);
        if size < 0 {
            return size;
        }
        total_size += size as usize;

        let iov = iovecs.add(local_count);
        (*iov).iov_base = (*(*array)._xpointers.add(i)).local;
        (*iov).iov_len = size as usize;
        local_count += 1;
    }

    // Nothing has changed, don't update anything.
    if local_count == 1 {
        return 0;
    }
    assert!(local_count < (*array).length + 1);

    // Modified pointees and the pod array are stored in a tracee's memory
    // block.
    let tracee_ptr = alloc_mem(&mut *tracee, total_size as isize);
    if tracee_ptr == 0 {
        return -libc::E2BIG;
    }

    // Now, we know the absolute addresses in the tracee's memory.
    for i in 0..(*array).length {
        if !(*(*array)._xpointers.add(i)).local.is_null() {
            (*(*array)._xpointers.add(i)).remote += tracee_ptr;
        }

        if is_32on64_mode(&*tracee) {
            *(pod_array.add(i * std::mem::size_of::<u32>()) as *mut u32) =
                (*(*array)._xpointers.add(i)).remote as u32;
        } else {
            *(pod_array.add(i * word_size) as *mut Word) = (*(*array)._xpointers.add(i)).remote;
        }
    }

    // Write all the modified pointees and the pod array at once.
    let status = writev_data(
        &mut *tracee,
        tracee_ptr,
        std::slice::from_raw_parts(iovecs, local_count),
    );
    if status < 0 {
        return status;
    }

    poke_reg(&mut *tracee, reg, tracee_ptr);
    0
}
