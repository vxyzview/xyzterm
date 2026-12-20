//! The Rust port of `execve/aoxp.c`: an array of pointers into the tracee's
//! memory, each with an optional local copy, in safe Rust.
//!
//! The C `ArrayOfXPointers` holds a `Tracee *` (through `TRACEE(array)`) and
//! dispatch callbacks. Here the tracee's memory is a [`RemoteMemory`] the
//! caller provides, and the callbacks are the [`XPointee`] trait of each
//! entry: strings by default, as in the C.

use std::cell::RefCell;
use std::rc::Rc;

/// The tracee's address space, as `read_data()`, `read_string()`,
/// `peek_word()` and friends reach it. The C implementations use
/// `process_vm_readv` and `ptrace`; a caller decides how.
pub trait RemoteMemory {
    /// `read_data(tracee, dest, src, size)`: copies `size` bytes from
    /// `address` in the tracee to `dest`, or -errno.
    fn read_data(&self, dest: &mut [u8], address: u64) -> Result<(), i32>;

    /// `read_string(tracee, dest, src, max_size)`: copies the NUL-terminated
    /// string at `address` into `dest`, and returns its length with the
    /// terminator, or -errno.
    fn read_string(&self, dest: &mut [u8], address: u64) -> Result<usize, i32>;

    /// `peek_word(tracee, address)`: the word at `address`, or -errno.
    fn peek_word(&self, address: u64) -> Result<u64, i32>;

    /// `sizeof_word(tracee)`: 4 for a 32-bit tracee on a 64-bit kernel, 8
    /// otherwise.
    fn sizeof_word(&self) -> usize;

    /// `is_32on64_mode(tracee)`.
    fn is_32on64_mode(&self) -> bool;
}

/// One pointee: how a remote pointer's object is read, its size known and
/// written, the `read_xpointee_t` / `sizeof_xpointee_t` / `write_xpointee_t`
/// callbacks of the C.
pub trait XPointee: std::fmt::Debug {
    /// `read_xpointee(array, index, &object)`: the local copy of the object
    /// at `remote`, cached in `local`, or -errno.
    fn read(
        &self,
        memory: &dyn RemoteMemory,
        remote: u64,
        local: &mut Option<Vec<u8>>,
    ) -> Result<(), i32>;

    /// `sizeof_xpointee(array, index)`: the size of the local object, or
    /// -errno.
    fn sizeof(&self, memory: &dyn RemoteMemory, local: &mut Option<Vec<u8>>) -> Result<usize, i32>;

    /// `write_xpointee(array, index, object)`: makes the local copy the
    /// bytes `object`, or -errno.
    fn write(&self, local: &mut Option<Vec<u8>>, object: &[u8]) -> Result<(), i32>;
}

/// A string pointee, `read_xpointee_as_string()` and friends: the C reads at
/// most `ARG_MAX` bytes and needs the terminator.
#[derive(Clone, Copy, Debug, Default)]
pub struct StringPointee;

/// `ARG_MAX` on Linux.
pub const ARG_MAX: usize = 131_072;

impl XPointee for StringPointee {
    fn read(
        &self,
        memory: &dyn RemoteMemory,
        remote: u64,
        local: &mut Option<Vec<u8>>,
    ) -> Result<(), i32> {
        // Remote NULL is mapped to local NULL.
        if remote == 0 {
            *local = None;
            return Ok(());
        }
        let mut tmp = vec![0u8; ARG_MAX];
        let status = memory.read_string(&mut tmp, remote)?;
        if status >= ARG_MAX {
            return Err(-12); // -ENOMEM
        }
        tmp.truncate(status);
        *local = Some(tmp);
        Ok(())
    }

    fn sizeof(&self, memory: &dyn RemoteMemory, local: &mut Option<Vec<u8>>) -> Result<usize, i32> {
        // The C's read_xpointee_as_string() returns the cached copy as is.
        if local.is_none() {
            self.read(memory, 0, local)?;
        }
        match local {
            None => Ok(0),
            Some(string) => {
                // strlen(string) + 1.
                let length = string
                    .iter()
                    .position(|&byte| byte == 0)
                    .unwrap_or(string.len());
                Ok(length + 1)
            }
        }
    }

    fn write(&self, local: &mut Option<Vec<u8>>, object: &[u8]) -> Result<(), i32> {
        let mut string = object.to_vec();
        string.push(0);
        *local = Some(string);
        Ok(())
    }
}

/// An `XPointer` of the C: a remote address, and the local copy once read.
#[derive(Debug)]
pub struct XPointer {
    /// The pointer in the tracee's address space (0: NULL there).
    pub remote: u64,
    /// The local copy, `None` while unread (or for a remote NULL).
    pub local: Option<Vec<u8>>,
}

/// `ArrayOfXPointers`: the pointers, and the pointee kind of each.
#[derive(Debug)]
pub struct ArrayOfXPointers {
    /// The entries: a remote pointer and its local copy.
    pub xpointers: Vec<XPointer>,
    /// One pointee kind per entry.
    pointees: Vec<Rc<dyn XPointee>>,
}

impl ArrayOfXPointers {
    /// An empty array.
    pub fn new() -> Self {
        ArrayOfXPointers {
            xpointers: Vec::new(),
            pointees: Vec::new(),
        }
    }

    /// `array->length`.
    pub fn length(&self) -> usize {
        self.xpointers.len()
    }

    /// Sets the pointee kind of every entry (`array->read_xpointee = ...`).
    pub fn set_pointee(&mut self, pointee: Rc<dyn XPointee>) {
        self.pointees = vec![pointee; self.xpointers.len()];
    }

    /// The pointee kind of entry `index`.
    fn pointees_kind(&self, index: usize) -> Rc<dyn XPointee> {
        self.pointees
            .get(index)
            .cloned()
            .unwrap_or_else(|| Rc::new(StringPointee))
    }

    /// `read_xpointee_as_object(array, index, &local_pointer)`: reads the
    /// object at entry `index` (of its pointee kind) if it is not cached
    /// yet, and returns the local copy.
    pub fn read_xpointee(
        &mut self,
        memory: &dyn RemoteMemory,
        index: usize,
    ) -> Result<Option<&[u8]>, i32> {
        assert!(index < self.length());
        if self.xpointers[index].local.is_none() && self.xpointers[index].remote != 0 {
            let remote = self.xpointers[index].remote;
            let pointee = self.pointees_kind(index);
            let mut local = None;
            pointee.read(memory, remote, &mut local)?;
            self.xpointers[index].local = local;
        }
        Ok(self.xpointers[index].local.as_deref())
    }

    /// `sizeof_xpointee(array, index)`: the size of entry `index`'s local
    /// object, or -errno.
    pub fn sizeof_xpointee(
        &mut self,
        memory: &dyn RemoteMemory,
        index: usize,
    ) -> Result<usize, i32> {
        assert!(index < self.length());
        let pointee = self.pointees_kind(index);
        let entry = &mut self.xpointers[index];
        let mut local = entry.local.take();
        let status = pointee.sizeof(memory, &mut local);
        entry.local = local;
        status
    }

    /// `write_xpointee(array, index, object)`: makes entry `index`'s local
    /// copy `object`, or -errno.
    pub fn write_xpointee(&mut self, index: usize, object: &[u8]) -> Result<(), i32> {
        assert!(index < self.length());
        let pointee = self.pointees_kind(index);
        pointee.write(&mut self.xpointers[index].local, object)
    }

    /// `compare_xpointee_generic(array, index, local_reference)`: 1 if entry
    /// `index`'s object is equivalent to `reference` (both NULL, or equal
    /// bytes), 0 otherwise, -errno on error.
    pub fn compare_xpointee(
        &mut self,
        memory: &dyn RemoteMemory,
        index: usize,
        reference: Option<&[u8]>,
    ) -> Result<i32, i32> {
        assert!(index < self.length());
        let object = self.read_xpointee(memory, index)?.map(<[u8]>::to_vec);
        match (object, reference) {
            (None, None) => Ok(1),
            (None, Some(_)) | (Some(_), None) => Ok(0),
            (Some(object), Some(reference)) => {
                let size = self.sizeof_xpointee(memory, index)?;
                let object = object.get(..size).unwrap_or(&object);
                Ok(i32::from(object == reference))
            }
        }
    }

    /// `find_xpointee(array, local_reference)`: the index of the first
    /// equivalent entry, or the length when none is, or -errno.
    pub fn find_xpointee(
        &mut self,
        memory: &dyn RemoteMemory,
        reference: Option<&[u8]>,
    ) -> Result<usize, i32> {
        for i in 0..self.length() {
            let status = self.compare_xpointee(memory, i, reference)?;
            if status < 0 {
                return Err(status);
            }
            if status != 0 {
                return Ok(i);
            }
        }
        Ok(self.length())
    }

    /// `resize_array_of_xpointers(array, index, delta_nb_entries)`: inserts
    /// (`delta > 0`) or removes (`delta < 0`) entries at `index`, or -errno.
    pub fn resize(&mut self, index: usize, delta: isize) -> Result<(), i32> {
        assert!(index < self.length());
        if delta == 0 {
            return Ok(());
        }
        if delta > 0 {
            let count = delta as usize;
            for _ in 0..count {
                self.xpointers.insert(
                    index,
                    XPointer {
                        remote: 0,
                        local: None,
                    },
                );
                self.pointees.insert(index, self.pointees_kind(index));
            }
        } else {
            let count = (-delta) as usize;
            assert!(index >= count);
            for _ in 0..count {
                self.xpointers.remove(index);
                self.pointees.remove(index);
            }
        }
        Ok(())
    }
}

impl Default for ArrayOfXPointers {
    fn default() -> Self {
        ArrayOfXPointers::new()
    }
}

/// `write_xpointee_as_string(array, index, string)`: makes entry `index` a
/// copy of the C string `string`, or -errno.
pub fn write_xpointee_as_string(
    array: &mut ArrayOfXPointers,
    index: usize,
    string: &[u8],
) -> Result<(), i32> {
    assert!(index < array.length());
    let mut local = Some(string.to_vec());
    array.pointees_kind(index).write(&mut local, string)?;
    array.xpointers[index].local = local;
    Ok(())
}

/// `write_xpointees(array, index, nb_xpointees, ...)`: writes each object at
/// `index`, `index + 1`, ..., or -errno.
pub fn write_xpointees(
    array: &mut ArrayOfXPointers,
    index: usize,
    objects: &[&[u8]],
) -> Result<(), i32> {
    for (offset, object) in objects.iter().enumerate() {
        write_xpointee_as_string(array, index + offset, object)?;
    }
    Ok(())
}

/// `fetch_array_of_xpointers(tracee, &array, reg, nb_entries)`: reads the
/// pointer array at `address` (the C's `peek_reg(tracee, CURRENT, reg)`):
/// the first `nb_entries`, or with 0 all the entries up to (and including)
/// the NULL pointer.
pub fn fetch_array_of_xpointers(
    memory: &dyn RemoteMemory,
    address: u64,
    nb_entries: usize,
) -> Result<ArrayOfXPointers, i32> {
    let mut array = ArrayOfXPointers::new();
    let word = memory.sizeof_word() as u64;
    let mut pointer = 1u64; // ie. != 0
    let mut i = 0usize;
    while if nb_entries != 0 {
        i < nb_entries
    } else {
        pointer != 0
    } {
        pointer = memory.peek_word(address + i as u64 * word)?;
        array.xpointers.push(XPointer {
            remote: pointer,
            local: None,
        });
        i += 1;
    }
    // By default, assume it is an array of string pointers (the C sets the
    // string callbacks here).
    array.set_pointee(Rc::new(StringPointee));
    Ok(array)
}

/// How `push_array_of_xpointers()` writes into the tracee: the C's
/// `writev_data()`.
pub type WriteData<'a> = &'a mut dyn FnMut(&dyn RemoteMemory, u64, &[u8]) -> Result<(), i32>;

/// The size of the block `push_array_of_xpointers()` writes at the address the
/// caller allocates: the pointer table and every modified pointee. The C
/// computes it inside `push_array_of_xpointers()` before `alloc_mem()`.
pub fn sizeof_array_of_xpointers(
    array: &mut ArrayOfXPointers,
    memory: &dyn RemoteMemory,
) -> Result<usize, i32> {
    let word = memory.sizeof_word();
    let mut total_size = array.length() * word;
    for i in 0..array.length() {
        if array.xpointers[i].local.is_some() {
            total_size += array.sizeof_xpointee(memory, i)?;
        }
    }
    Ok(total_size)
}

/// `push_array_of_xpointers(array, reg)`: writes the modified pointees and
/// the pointer table into the tracee's memory at `address`, and returns the
/// address of the table.
///
/// The C allocates that block on the tracee's stack (`alloc_mem`) and pokes
/// the register; the caller gives the block's address here. Every entry is
/// in the table (the C writes all of them), the modified pointees after it.
pub fn push_array_of_xpointers(
    array: &mut ArrayOfXPointers,
    memory: &dyn RemoteMemory,
    write_data: WriteData<'_>,
    address: u64,
) -> Result<u64, i32> {
    let word = memory.sizeof_word();
    let mut total_size = array.length() * word;

    // Create one vector for each modified pointee.
    let mut vectors: Vec<(u64, Vec<u8>)> = Vec::new();
    for i in 0..array.length() {
        if array.xpointers[i].local.is_none() {
            continue;
        }
        // At this moment, we only know the offsets in the tracee's memory
        // block.
        array.xpointers[i].remote = total_size as u64;
        let size = array.sizeof_xpointee(memory, i)?;
        total_size += size;
        let local = array.xpointers[i].local.clone().unwrap_or_default();
        vectors.push((array.xpointers[i].remote, local));
    }

    // Nothing has changed, don't update anything.
    if vectors.is_empty() {
        return Ok(address);
    }
    assert!(vectors.len() < array.length() + 1);

    // Now, we know the absolute addresses in the tracee's memory.
    let mut pod_array = vec![0u8; array.length() * word];
    for i in 0..array.length() {
        if array.xpointers[i].local.is_some() {
            array.xpointers[i].remote += address;
        }
        // The C branches on is_32on64_mode(), where word_t is 4 bytes on a
        // 32-bit host too: the tracee word size decides.
        if word == 4 {
            let bytes = (array.xpointers[i].remote as u32).to_ne_bytes();
            pod_array[i * word..i * word + 4].copy_from_slice(&bytes);
        } else {
            let bytes = array.xpointers[i].remote.to_ne_bytes();
            pod_array[i * word..i * word + 8].copy_from_slice(&bytes);
        }
    }

    // Write all the modified pointees and the pod array at once.
    write_data(memory, address, &pod_array)?;
    for (offset, bytes) in vectors {
        write_data(memory, address + offset, &bytes)?;
    }
    Ok(address)
}

/// A tracee's memory a test can control: a flat byte space.
#[derive(Debug, Default, Clone)]
pub struct MemoryImage {
    /// The bytes of the address space, from address 0.
    pub bytes: Rc<RefCell<Vec<u8>>>,
    /// Whether the tracee is 32-bit on a 64-bit kernel.
    pub is_32on64: bool,
}

impl MemoryImage {
    /// An image of `size` zero bytes.
    pub fn new(size: usize) -> Self {
        MemoryImage {
            bytes: Rc::new(RefCell::new(vec![0; size])),
            is_32on64: false,
        }
    }

    /// Writes `data` at `address`.
    pub fn write(&self, address: u64, data: &[u8]) {
        let start = address as usize;
        self.bytes.borrow_mut()[start..start + data.len()].copy_from_slice(data);
    }

    /// Reads `len` bytes at `address`.
    pub fn read(&self, address: u64, len: usize) -> Vec<u8> {
        let start = address as usize;
        self.bytes.borrow()[start..start + len].to_vec()
    }
}

impl RemoteMemory for MemoryImage {
    fn read_data(&self, dest: &mut [u8], address: u64) -> Result<(), i32> {
        let start = address as usize;
        let bytes = self.bytes.borrow();
        let source = bytes.get(start..start + dest.len()).ok_or(-14)?; // -EFAULT
        dest.copy_from_slice(source);
        Ok(())
    }

    fn read_string(&self, dest: &mut [u8], address: u64) -> Result<usize, i32> {
        let start = address as usize;
        let bytes = self.bytes.borrow();
        let rest = bytes.get(start..).ok_or(-14)?;
        let length = rest.iter().position(|&byte| byte == 0).ok_or(-36)?; // -ENAMETOOLONG
        if length + 1 > dest.len() {
            return Ok(dest.len());
        }
        dest[..=length].copy_from_slice(&rest[..=length]);
        Ok(length + 1)
    }

    fn peek_word(&self, address: u64) -> Result<u64, i32> {
        let start = address as usize;
        let bytes = self.bytes.borrow();
        let word = bytes.get(start..start + self.sizeof_word()).ok_or(-14)?;
        let mut value = [0u8; 8];
        value[..word.len()].copy_from_slice(word);
        Ok(u64::from_ne_bytes(value))
    }

    fn sizeof_word(&self) -> usize {
        if self.is_32on64 { 4 } else { 8 }
    }

    fn is_32on64_mode(&self) -> bool {
        self.is_32on64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A string at `address` in an image, with its terminator.
    fn put_string(image: &MemoryImage, address: u64, string: &str) {
        let mut bytes = string.as_bytes().to_vec();
        bytes.push(0);
        image.write(address, &bytes);
    }

    #[test]
    fn fetch_stops_at_null() {
        let image = MemoryImage::new(64);
        image.write(8, &[0x20, 0, 0, 0, 0, 0, 0, 0]);
        image.write(16, &[0x30, 0, 0, 0, 0, 0, 0, 0]);
        image.write(24, &[0, 0, 0, 0, 0, 0, 0, 0]);
        image.write(32, &[0x40, 0, 0, 0, 0, 0, 0, 0]);
        let array = fetch_array_of_xpointers(&image, 8, 0).unwrap();
        assert_eq!(array.length(), 3);
        assert_eq!(array.xpointers[0].remote, 0x20);
        assert_eq!(array.xpointers[2].remote, 0);
    }

    #[test]
    fn fetch_reads_a_count() {
        let image = MemoryImage::new(64);
        image.write(8, &[0x20, 0, 0, 0, 0, 0, 0, 0]);
        image.write(16, &[0x30, 0, 0, 0, 0, 0, 0, 0]);
        let array = fetch_array_of_xpointers(&image, 8, 2).unwrap();
        assert_eq!(array.length(), 2);
        assert_eq!(array.xpointers[1].remote, 0x30);
    }

    #[test]
    fn strings_are_read_and_cached() {
        let image = MemoryImage::new(64);
        put_string(&image, 0x20, "hello");
        let mut array = ArrayOfXPointers::new();
        array.xpointers.push(XPointer {
            remote: 0x20,
            local: None,
        });
        array.set_pointee(Rc::new(StringPointee));
        assert_eq!(
            array.read_xpointee(&image, 0).unwrap(),
            Some(b"hello\0".as_slice())
        );
        assert_eq!(array.sizeof_xpointee(&image, 0).unwrap(), 6);
        // Cached: the second read does not go to the memory.
        assert_eq!(
            array.read_xpointee(&image, 0).unwrap(),
            Some(b"hello\0".as_slice())
        );
        // A remote NULL is a local NULL.
        array.xpointers.push(XPointer {
            remote: 0,
            local: None,
        });
        array.set_pointee(Rc::new(StringPointee));
        assert_eq!(array.read_xpointee(&image, 1).unwrap(), None);
        assert_eq!(array.sizeof_xpointee(&image, 1).unwrap(), 0);
    }

    #[test]
    fn compare_and_find() {
        let image = MemoryImage::new(64);
        put_string(&image, 0x20, "one");
        put_string(&image, 0x30, "two");
        let mut array = ArrayOfXPointers::new();
        for remote in [0x20, 0x30, 0] {
            array.xpointers.push(XPointer {
                remote,
                local: None,
            });
        }
        array.set_pointee(Rc::new(StringPointee));
        assert_eq!(
            array.compare_xpointee(&image, 0, Some(b"one\0")).unwrap(),
            1
        );
        assert_eq!(
            array.compare_xpointee(&image, 0, Some(b"two\0")).unwrap(),
            0
        );
        assert_eq!(array.compare_xpointee(&image, 2, None).unwrap(), 1);
        assert_eq!(array.find_xpointee(&image, Some(b"two\0")).unwrap(), 1);
        assert_eq!(array.find_xpointee(&image, Some(b"three\0")).unwrap(), 3);
    }

    #[test]
    fn resize_inserts_and_removes() {
        let image = MemoryImage::new(64);
        let mut array = ArrayOfXPointers::new();
        for remote in [0x20, 0x30, 0x40] {
            array.xpointers.push(XPointer {
                remote,
                local: None,
            });
        }
        array.set_pointee(Rc::new(StringPointee));
        array.resize(1, 2).unwrap();
        assert_eq!(array.length(), 5);
        assert_eq!(array.xpointers[0].remote, 0x20);
        assert_eq!(array.xpointers[1].remote, 0);
        assert_eq!(array.xpointers[3].remote, 0x30);
        // Removing two entries at index 3: the two inserted zeros go.
        array.resize(3, -2).unwrap();
        assert_eq!(array.length(), 3);
        assert_eq!(array.xpointers[0].remote, 0x20);
        assert_eq!(array.xpointers[1].remote, 0);
        assert_eq!(array.xpointers[2].remote, 0);
        let _ = image;
    }

    #[test]
    fn strings_are_written() {
        let mut array = ArrayOfXPointers::new();
        for _ in 0..2 {
            array.xpointers.push(XPointer {
                remote: 0,
                local: None,
            });
        }
        array.set_pointee(Rc::new(StringPointee));
        write_xpointee_as_string(&mut array, 0, b"first").unwrap();
        write_xpointees(&mut array, 1, &[b"second"]).unwrap();
        assert_eq!(
            array.xpointers[0].local.as_deref(),
            Some(b"first\0".as_slice())
        );
        assert_eq!(
            array.xpointers[1].local.as_deref(),
            Some(b"second\0".as_slice())
        );
    }

    #[test]
    fn write_and_push() {
        let image = MemoryImage::new(128);
        let mut array = ArrayOfXPointers::new();
        for remote in [0x20, 0x30] {
            array.xpointers.push(XPointer {
                remote,
                local: None,
            });
        }
        array.set_pointee(Rc::new(StringPointee));
        array.write_xpointee(0, b"made").unwrap();
        let mut writes: Vec<(u64, Vec<u8>)> = Vec::new();
        let mut write_data = |image: &dyn RemoteMemory, address: u64, data: &[u8]| {
            let _ = image;
            writes.push((address, data.to_vec()));
            Ok(())
        };
        let at = push_array_of_xpointers(&mut array, &image, &mut write_data, 0x40).unwrap();
        assert_eq!(at, 0x40);
        // The table first: entry 0 points after it, entry 1 keeps its address.
        assert_eq!(writes.len(), 2);
        assert_eq!(writes[0].0, 0x40);
        let table = &writes[0].1;
        let first = u64::from_ne_bytes(table[0..8].try_into().unwrap());
        let second = u64::from_ne_bytes(table[8..16].try_into().unwrap());
        assert_eq!(first, 0x40 + 16);
        assert_eq!(second, 0x30);
        assert_eq!(writes[1], (0x40 + 16, b"made\0".to_vec()));
    }
}
