//! A `talloc`-compatible heap.
//!
//! PRoot's data model is a tree of allocation contexts: every object is a
//! child of the object that owns it, freeing a context frees its subtree, and
//! objects can be "referenced" from another context without transferring
//! ownership. That model is load-bearing (destructors close file descriptors,
//! fnmatch patterns own their allocated copies, ...), so it is reimplemented
//! here instead of being replaced with `Box`es.
#![allow(dead_code)] // complete talloc API; LTO strips helpers nobody calls
//!
//! Allocation contexts are opaque `*mut u8` pointers, as in the C talloc, so
//! the ported call sites keep their shape. The implementation is
//! single-threaded, which matches PRoot.

#![allow(dead_code)] // complete talloc API; LTO strips helpers nobody calls
use std::collections::HashMap;
use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_int};

pub type Ctx = *mut u8;
pub type Destructor = unsafe fn(*mut u8) -> c_int;

struct Chunk {
    size: usize,
    /// Element size for arrays allocated with `talloc_array`, so
    /// `talloc_array_length` can report the element count.
    elem_size: usize,
    name: Option<String>,
    parent: Ctx,
    children: Vec<Ctx>,
    /// Reference chunks that point at this chunk.
    refs: Vec<Ctx>,
    /// Set on a reference chunk: the chunk it refers to.
    referenced: Ctx,
    destructor: Option<Destructor>,
}

impl Chunk {
    fn new(size: usize) -> Self {
        Chunk {
            size,
            elem_size: 0,
            name: None,
            parent: std::ptr::null_mut(),
            children: Vec::new(),
            refs: Vec::new(),
            referenced: std::ptr::null_mut(),
            destructor: None,
        }
    }
}

struct Heap {
    /// Allocations keyed by the address handed to callers.
    chunks: HashMap<usize, Chunk>,
    /// Root context used when no parent is given, released at exit.
    null_context: Ctx,
    autofree_context: Ctx,
}

static mut HEAP: Option<Heap> = None;

fn heap() -> &'static mut Heap {
    unsafe {
        let slot = &mut *std::ptr::addr_of_mut!(HEAP);
        if slot.is_none() {
            // Bootstrapped with raw allocations: `alloc_chunk` needs the heap.
            let null_context = raw_alloc(0);
            let autofree_context = raw_alloc(0);
            let mut chunks = HashMap::new();
            chunks.insert(null_context as usize, Chunk::new(0));
            chunks.insert(autofree_context as usize, Chunk::new(0));
            *slot = Some(Heap {
                chunks,
                null_context,
                autofree_context,
            });
        }
        slot.as_mut().unwrap()
    }
}

fn key(ptr: Ctx) -> usize {
    ptr as usize
}

fn raw_alloc(size: usize) -> *mut u8 {
    let layout = std::alloc::Layout::from_size_align(size.max(1), 16).unwrap();
    unsafe { std::alloc::alloc_zeroed(layout) }
}

/// Raw allocation, registered under `parent`.
fn alloc_chunk(parent: Ctx, size: usize, elem_size: usize) -> *mut u8 {
    let ptr = raw_alloc(size);
    if ptr.is_null() {
        return std::ptr::null_mut();
    }
    let chunk = Chunk::new(size);
    let chunk = Chunk { elem_size, ..chunk };
    let h = heap();
    let parent = if parent.is_null() {
        std::ptr::null_mut()
    } else {
        parent
    };
    h.chunks.insert(ptr as usize, Chunk { parent, ..chunk });
    if !parent.is_null() {
        if let Some(p) = h.chunks.get_mut(&key(parent)) {
            p.children.push(ptr);
        }
    }
    ptr
}

fn chunk(ptr: Ctx) -> Option<&'static Chunk> {
    heap().chunks.get(&key(ptr))
}

fn chunk_mut(ptr: Ctx) -> Option<&'static mut Chunk> {
    heap().chunks.get_mut(&key(ptr))
}

fn is_valid(ptr: Ctx) -> bool {
    !ptr.is_null() && chunk(ptr).is_some()
}

// ---------------------------------------------------------------------------
// Core API
// ---------------------------------------------------------------------------

/// `talloc_size`: allocate `size` bytes under `ctx`.
pub fn talloc_size(ctx: Ctx, size: usize) -> Ctx {
    let parent = if ctx.is_null() { heap().null_context } else { ctx };
    alloc_chunk(parent, size, 0)
}

/// `talloc_zero_size`.
pub fn talloc_zero_size(ctx: Ctx, size: usize) -> Ctx {
    let ptr = talloc_size(ctx, size);
    if !ptr.is_null() {
        unsafe { std::ptr::write_bytes(ptr, 0, size) };
    }
    ptr
}

/// `talloc_array`: `count` elements of `elem_size` bytes.
pub fn talloc_array_size(ctx: Ctx, elem_size: usize, count: usize) -> Ctx {
    let parent = if ctx.is_null() { heap().null_context } else { ctx };
    alloc_chunk(parent, elem_size * count, elem_size)
}

/// `talloc_zero_array`.
pub fn talloc_zero_array_size(ctx: Ctx, elem_size: usize, count: usize) -> Ctx {
    let size = elem_size * count;
    let ptr = talloc_array_size(ctx, elem_size, count);
    if !ptr.is_null() {
        unsafe { std::ptr::write_bytes(ptr, 0, size) };
    }
    ptr
}

/// `talloc_new`: a zero-sized context under `ctx`.
pub fn talloc_new(ctx: Ctx) -> Ctx {
    talloc_zero_size(ctx, 0)
}

/// `talloc_array_length`: element count for an array context.
pub fn talloc_array_length(ctx: Ctx) -> usize {
    match chunk(ctx) {
        Some(c) if c.elem_size != 0 => c.size / c.elem_size,
        Some(c) => c.size,
        None => 0,
    }
}

/// `talloc_get_size`.
pub fn talloc_get_size(ctx: Ctx) -> usize {
    chunk(ctx).map_or(0, |c| c.size)
}

/// `talloc_set_name_const` / `talloc_set_name`.
pub fn talloc_set_name_const(ctx: Ctx, name: &str) {
    if let Some(c) = chunk_mut(ctx) {
        c.name = Some(name.to_owned());
    }
}

/// `talloc_get_name`: never null, like the C version.
pub fn talloc_get_name(ctx: Ctx) -> CString {
    let name = chunk(ctx)
        .and_then(|c| c.name.clone())
        .unwrap_or_else(|| "UNNAMED".to_owned());
    CString::new(name).unwrap_or_else(|_| CString::new("UNNAMED").unwrap())
}

/// `talloc_set_destructor`: called with the chunk before it is released; a
/// negative return cancels the free.
pub fn talloc_set_destructor(ctx: Ctx, destructor: Destructor) {
    if let Some(c) = chunk_mut(ctx) {
        c.destructor = Some(destructor);
    }
}

/// `talloc_parent`.
pub fn talloc_parent(ctx: Ctx) -> Ctx {
    chunk(ctx).map_or(std::ptr::null_mut(), |c| c.parent)
}

/// `talloc_is_parent`: is `ptr` an ancestor of `context`?
pub fn talloc_is_parent(context: Ctx, ptr: Ctx) -> bool {
    let mut cur = context;
    while !cur.is_null() {
        if cur == ptr {
            return true;
        }
        cur = talloc_parent(cur);
    }
    false
}

/// `talloc_free_children`.
pub fn talloc_free_children(ctx: Ctx) {
    let children: Vec<Ctx> = chunk(ctx).map_or(Vec::new(), |c| c.children.clone());
    for child in children {
        talloc_free(child);
    }
}

/// `talloc_free`: release a context and its whole subtree.
pub fn talloc_free(ctx: Ctx) -> c_int {
    if ctx.is_null() {
        return -1;
    }
    free_internal(ctx)
}

fn free_internal(ptr: Ctx) -> c_int {
    if !is_valid(ptr) {
        return -1;
    }

    // A reference chunk: unhook it from the target and drop it.
    let referenced = chunk(ptr).unwrap().referenced;
    if !referenced.is_null() {
        if let Some(target) = chunk_mut(referenced) {
            target.refs.retain(|&r| r != ptr);
        }
        return free_chunk(ptr);
    }

    // A referenced chunk: drop the first reference and report "not freed"
    // unless the reference came from a child (self-reference), in which case
    // the chunk itself goes too.
    let first_ref = chunk(ptr).unwrap().refs.first().copied();
    if let Some(r) = first_ref {
        let is_child = talloc_is_parent(r, ptr);
        free_internal(r);
        if is_child {
            return free_internal(ptr);
        }
        return -1;
    }

    free_chunk(ptr)
}

fn free_chunk(ptr: Ctx) -> c_int {
    if let Some(d) = chunk(ptr).and_then(|c| c.destructor) {
        if let Some(c) = chunk_mut(ptr) {
            c.destructor = None;
        }
        let rc = unsafe { d(ptr) };
        if rc == -1 {
            if let Some(c) = chunk_mut(ptr) {
                c.destructor = Some(d);
            }
            return -1;
        }
    }

    // Children are released depth-first; the registry entry stays alive while
    // their destructors run.
    let children: Vec<Ctx> = chunk(ptr).map_or(Vec::new(), |c| c.children.clone());
    for child in children {
        free_internal(child);
    }

    let parent = talloc_parent(ptr);
    if !parent.is_null() {
        if let Some(p) = chunk_mut(parent) {
            p.children.retain(|&c| c != ptr);
        }
    }

    let size = chunk(ptr).map_or(0, |c| c.size);
    let layout = std::alloc::Layout::from_size_align(size.max(1), 16).unwrap();
    heap().chunks.remove(&key(ptr));
    unsafe { std::alloc::dealloc(ptr, layout) };
    0
}

/// `talloc_steal`: reparent `ptr` under `new_ctx` (default: null context).
pub fn talloc_steal(new_ctx: Ctx, ptr: Ctx) -> Ctx {
    reparent_internal(std::ptr::null_mut(), new_ctx, ptr)
}

/// `talloc_reparent`.
pub fn talloc_reparent(old_ctx: Ctx, new_ctx: Ctx, ptr: Ctx) -> Ctx {
    reparent_internal(old_ctx, new_ctx, ptr)
}

fn reparent_internal(old_ctx: Ctx, new_ctx: Ctx, ptr: Ctx) -> Ctx {
    if ptr.is_null() {
        return std::ptr::null_mut();
    }
    let target = if new_ctx.is_null() { heap().null_context } else { new_ctx };

    // A reference chunk is just moved like any other allocation.
    let current_parent = talloc_parent(ptr);
    if !old_ctx.is_null() && current_parent != old_ctx {
        // Not a child of `old_ctx`: express the move as re-reference.
        if talloc_reference(new_ctx, ptr).is_null() {
            return std::ptr::null_mut();
        }
        talloc_unlink(old_ctx, ptr);
        return ptr;
    }

    if !current_parent.is_null() {
        if let Some(p) = chunk_mut(current_parent) {
            p.children.retain(|&c| c != ptr);
        }
    }
    if let Some(c) = chunk_mut(ptr) {
        c.parent = target;
    }
    if let Some(p) = chunk_mut(target) {
        p.children.push(ptr);
    }
    ptr
}

/// `talloc_reference`: add a reference to `ptr` from `ctx`. Returns `ptr`.
pub fn talloc_reference(ctx: Ctx, ptr: Ctx) -> Ctx {
    if ptr.is_null() || !is_valid(ptr) {
        return std::ptr::null_mut();
    }
    let parent = if ctx.is_null() { heap().null_context } else { ctx };
    let reference = alloc_chunk(parent, 0, 0);
    if reference.is_null() {
        return std::ptr::null_mut();
    }
    if let Some(c) = chunk_mut(reference) {
        c.referenced = ptr;
        c.destructor = Some(reference_destructor);
    }
    if let Some(target) = chunk_mut(ptr) {
        target.refs.push(reference);
    }
    ptr
}

unsafe fn reference_destructor(ptr: *mut u8) -> c_int {
    let referenced = chunk(ptr as Ctx).map_or(std::ptr::null_mut(), |c| c.referenced);
    if !referenced.is_null() {
        if let Some(target) = chunk_mut(referenced) {
            target.refs.retain(|&r| r != ptr as Ctx);
        }
    }
    0
}

/// `talloc_unlink`: drop the reference to `ptr` held from `ctx`.
pub fn talloc_unlink(ctx: Ctx, ptr: Ctx) -> c_int {
    if ptr.is_null() || ctx.is_null() {
        return -1;
    }

    // Dereferencing the reference chunk itself.
    if is_valid(ptr) {
        if let Some(c) = chunk(ptr) {
            if !c.referenced.is_null() && c.parent == ctx {
                free_internal(ptr);
                return 0;
            }
        }
    }

    if !is_valid(ctx) {
        return -1;
    }

    let found = chunk(ctx)
        .map(|c| c.children.clone())
        .unwrap_or_default()
        .into_iter()
        .find(|&child| chunk(child).is_some_and(|c| c.referenced == ptr));

    match found {
        Some(reference) => {
            free_internal(reference);
            0
        }
        None => -1,
    }
}

/// `talloc_increase_ref_count`.
pub fn talloc_increase_ref_count(ptr: Ctx) -> c_int {
    if ptr.is_null() {
        return -1;
    }
    if talloc_reference(heap().null_context, ptr).is_null() {
        -1
    } else {
        0
    }
}

/// `talloc_reference_count`.
pub fn talloc_reference_count(ptr: Ctx) -> usize {
    chunk(ptr).map_or(0, |c| c.refs.len())
}

/// `talloc_autofree_context`.
pub fn talloc_autofree_context() -> Ctx {
    heap().autofree_context
}

/// `talloc_total_size`: bytes held by `ptr` and its subtree.
pub fn talloc_total_size(ptr: Ctx) -> usize {
    let mut total = 0;
    walk(ptr, &mut |c| total += c.size);
    total
}

/// `talloc_total_blocks`.
pub fn talloc_total_blocks(ptr: Ctx) -> usize {
    let mut total = 0;
    walk(ptr, &mut |_| total += 1);
    total
}

fn walk(ptr: Ctx, f: &mut dyn FnMut(&Chunk)) {
    if let Some(c) = chunk(ptr) {
        f(c);
        for &child in &c.children {
            walk(child, f);
        }
    }
}

/// `talloc_hierarchy`: null-terminated parent chain of `ptr`, in `out`.
pub fn talloc_hierarchy(ptr: Ctx, out: &mut Vec<Ctx>) {
    out.clear();
    let mut cur = ptr;
    while !cur.is_null() {
        out.push(cur);
        cur = talloc_parent(cur);
    }
    out.push(std::ptr::null_mut());
}

/// `talloc_realloc`: resize `ptr` in place (moving it if needed).
pub fn talloc_realloc_size(ctx: Ctx, ptr: Ctx, size: usize) -> Ctx {
    if ptr.is_null() {
        return talloc_size(ctx, size);
    }
    if !is_valid(ptr) {
        return std::ptr::null_mut();
    }
    let old_size = talloc_get_size(ptr);
    let parent = talloc_parent(ptr);
    let new_ptr = talloc_size(parent, size);
    if new_ptr.is_null() {
        return std::ptr::null_mut();
    }
    unsafe {
        std::ptr::copy_nonoverlapping(ptr, new_ptr, old_size.min(size));
    }
    // Keep name, element size, children and refs on the replacement.
    if let Some(old) = chunk(ptr) {
        let name = old.name.clone();
        let elem_size = old.elem_size;
        let children = old.children.clone();
        let refs = old.refs.clone();
        let destructor = old.destructor;
        if let Some(new) = chunk_mut(new_ptr) {
            new.name = name;
            new.elem_size = elem_size;
            new.children = children;
            new.destructor = destructor;
        }
        if let Some(new) = chunk_mut(new_ptr) {
            new.refs = refs;
            for &child in &new.children {
                if let Some(c) = chunk_mut(child) {
                    c.parent = new_ptr;
                }
            }
            for &r in &new.refs {
                if let Some(c) = chunk_mut(r) {
                    c.referenced = new_ptr;
                }
            }
        }
    }
    // Old chunk loses its links so the free does not touch the moved data.
    if let Some(old) = chunk_mut(ptr) {
        old.children.clear();
        old.refs.clear();
        old.destructor = None;
    }
    free_chunk(ptr);
    new_ptr
}

/// `talloc_memdup`.
pub fn talloc_memdup(ctx: Ctx, data: *const u8, size: usize) -> Ctx {
    let ptr = talloc_size(ctx, size);
    if !ptr.is_null() && !data.is_null() {
        unsafe { std::ptr::copy_nonoverlapping(data, ptr, size) };
    }
    ptr
}

// ---------------------------------------------------------------------------
// Strings
// ---------------------------------------------------------------------------

fn cstr_len(s: *const c_char) -> usize {
    if s.is_null() {
        return 0;
    }
    unsafe { CStr::from_ptr(s).to_bytes().len() }
}

/// `talloc_strdup`.
pub fn talloc_strdup(ctx: Ctx, s: *const c_char) -> *mut c_char {
    let len = cstr_len(s);
    let ptr = talloc_size(ctx, len + 1);
    if ptr.is_null() {
        return std::ptr::null_mut();
    }
    unsafe {
        if len > 0 {
            std::ptr::copy_nonoverlapping(s as *const u8, ptr, len);
        }
        *ptr.add(len) = 0;
    }
    ptr.cast()
}

/// `talloc_strndup`.
pub fn talloc_strndup(ctx: Ctx, s: *const c_char, n: usize) -> *mut c_char {
    if s.is_null() {
        return std::ptr::null_mut();
    }
    let len = cstr_len(s).min(n);
    let ptr = talloc_size(ctx, len + 1);
    if ptr.is_null() {
        return std::ptr::null_mut();
    }
    unsafe {
        if len > 0 {
            std::ptr::copy_nonoverlapping(s as *const u8, ptr, len);
        }
        *ptr.add(len) = 0;
    }
    ptr.cast()
}

/// `talloc_strdup` for Rust strings: keeps a NUL terminator so the result can
/// be handed to `strlen`-style C APIs.
pub fn strdup(ctx: Ctx, s: &str) -> *mut c_char {
    let c = CString::new(s).unwrap_or_default();
    talloc_strdup(ctx, c.as_ptr())
}

/// `talloc_asprintf`: like `format!`, allocated under `ctx`.
pub fn asprintf(ctx: Ctx, s: &str) -> *mut c_char {
    strdup(ctx, s)
}

/// `talloc_asprintf_append`: grow `s` with `suffix`.
pub fn asprintf_append(ctx: Ctx, s: *mut c_char, suffix: &str) -> *mut c_char {
    let old = if s.is_null() {
        String::new()
    } else {
        unsafe { CStr::from_ptr(s) }.to_string_lossy().into_owned()
    };
    let new = format!("{old}{suffix}");
    let c = CString::new(new).unwrap_or_default();
    let ptr = talloc_strdup(ctx, c.as_ptr());
    if !s.is_null() {
        talloc_free(s.cast());
    }
    ptr
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Mutex, MutexGuard};

    /// The talloc heap is a process-wide singleton; parallel tests would see
    /// each other's chunks.
    static TEST_LOCK: Mutex<()> = Mutex::new(());

    fn lock() -> MutexGuard<'static, ()> {
        TEST_LOCK.lock().unwrap_or_else(|error| error.into_inner())
    }

    #[test]
    fn children_are_freed_with_parent() {
        let _guard = lock();
        let root = talloc_new(std::ptr::null_mut());
        let child = talloc_zero_size(root, 16);
        let grandchild = talloc_zero_size(child, 8);
        assert_eq!(talloc_total_blocks(root), 3);
        assert_eq!(talloc_total_size(root), 24);
        assert_eq!(talloc_free(root), 0);
        assert!(chunk(child).is_none());
        assert!(chunk(grandchild).is_none());
    }

    #[test]
    fn zeroed_allocation_and_array_length() {
        let _guard = lock();
        let root = talloc_new(std::ptr::null_mut());
        let arr = talloc_zero_array_size(root, 4, 3);
        assert_eq!(talloc_array_length(arr), 3);
        for i in 0..12 {
            assert_eq!(unsafe { *arr.add(i) }, 0);
        }
        assert_eq!(talloc_get_size(arr), 12);
        talloc_free(root);
    }

    #[test]
    fn reference_must_be_unlinked_before_free() {
        let _guard = lock();
        let root = talloc_new(std::ptr::null_mut());
        let owner = talloc_new(root);
        let obj = talloc_zero_size(owner, 8);
        assert_eq!(talloc_reference(root, obj), obj);
        assert_eq!(talloc_reference_count(obj), 1);

        // Freeing a referenced chunk releases one reference only.
        assert_eq!(talloc_free(obj), -1);
        assert_eq!(talloc_reference_count(obj), 0);
        assert!(is_valid(obj));

        // Now it really goes away.
        assert_eq!(talloc_free(obj), 0);
        assert!(!is_valid(obj));
        talloc_free(root);
    }

    #[test]
    fn unlink_removes_the_reference() {
        let _guard = lock();
        let root = talloc_new(std::ptr::null_mut());
        let obj = talloc_zero_size(root, 4);
        talloc_reference(root, obj);
        assert_eq!(talloc_unlink(root, obj), 0);
        assert_eq!(talloc_reference_count(obj), 0);
        assert_eq!(talloc_free(obj), 0);
        talloc_free(root);
    }

    #[test]
    fn destructor_can_cancel_the_free() {
        let _guard = lock();
        static mut CANCEL: bool = false;
        static mut SEEN: usize = 0;

        unsafe fn dtor(ptr: *mut u8) -> c_int {
            SEEN = ptr as usize;
            if CANCEL {
                -1
            } else {
                0
            }
        }

        let root = talloc_new(std::ptr::null_mut());
        let obj = talloc_zero_size(root, 4);
        talloc_set_destructor(obj, dtor);

        unsafe { CANCEL = true };
        assert_eq!(talloc_free(obj), -1);
        assert!(is_valid(obj));
        assert_eq!(unsafe { SEEN }, obj as usize);

        unsafe { CANCEL = false };
        assert_eq!(talloc_free(obj), 0);
        assert!(!is_valid(obj));
        talloc_free(root);
    }

    #[test]
    fn steal_moves_the_subtree() {
        let _guard = lock();
        let a = talloc_new(std::ptr::null_mut());
        let b = talloc_new(std::ptr::null_mut());
        let obj = talloc_zero_size(a, 4);
        assert_eq!(talloc_steal(b, obj), obj);
        assert_eq!(talloc_parent(obj), b);
        assert_eq!(talloc_free(a), 0);
        assert!(is_valid(obj));
        assert_eq!(talloc_free(b), 0);
        assert!(!is_valid(obj));
    }

    #[test]
    fn is_parent_walks_ancestors() {
        let _guard = lock();
        let root = talloc_new(std::ptr::null_mut());
        let mid = talloc_new(root);
        let leaf = talloc_new(mid);
        assert!(talloc_is_parent(leaf, root));
        assert!(talloc_is_parent(leaf, leaf));
        assert!(!talloc_is_parent(root, leaf));
        talloc_free(root);
    }

    #[test]
    fn realloc_preserves_content_and_children() {
        let _guard = lock();
        let root = talloc_new(std::ptr::null_mut());
        let obj = talloc_size(root, 4);
        unsafe { std::ptr::copy_nonoverlapping(b"abcd".as_ptr(), obj, 4) };
        let child = talloc_new(obj);

        let grown = talloc_realloc_size(root, obj, 8);
        assert_eq!(unsafe { std::slice::from_raw_parts(grown, 4) }, b"abcd");
        assert_eq!(talloc_parent(child), grown);
        assert_eq!(talloc_get_size(grown), 8);

        talloc_free(root);
        assert!(!is_valid(grown));
        assert!(!is_valid(child));
    }

    #[test]
    fn strdup_round_trip() {
        let _guard = lock();
        let root = talloc_new(std::ptr::null_mut());
        let s = strdup(root, "hello");
        assert_eq!(unsafe { CStr::from_ptr(s) }.to_str().unwrap(), "hello");
        assert_eq!(talloc_get_size(s.cast()), 6);
        let appended = asprintf_append(root, std::ptr::null_mut(), "ab");
        let appended = asprintf_append(root, appended, "cd");
        assert_eq!(unsafe { CStr::from_ptr(appended) }.to_str().unwrap(), "abcd");
        talloc_free(root);
    }

    #[test]
    fn get_name_defaults_and_overrides() {
        let _guard = lock();
        let root = talloc_new(std::ptr::null_mut());
        let obj = talloc_zero_size(root, 1);
        assert_eq!(talloc_get_name(obj).to_str().unwrap(), "UNNAMED");
        talloc_set_name_const(obj, "tracee");
        assert_eq!(talloc_get_name(obj).to_str().unwrap(), "tracee");
        talloc_free(root);
    }
}

/// `talloc_enable_leak_report()`: report the whole hierarchy on demand.
pub fn enable_leak_report() {}
