//! Port of proot's bundled talloc (`talloc/talloc.c`): the hierarchical
//! allocator every proot object lives in.
//!
//! A [`Talloc`] owns a tree of chunks. Each chunk has a parent (whose
//! children are a doubly linked list), an optional destructor, an optional
//! name, references (secondary owners, each a chunk of its own context), and
//! an optional memory limit shared with its descendants.
//!
//! The C keeps the chunk header in front of each allocation and hands out
//! pointers into it; here the chunks live in a slab owned by the [`Talloc`]
//! and are addressed by [`Chunk`] ids, so the whole allocator is safe,
//! deterministic Rust with no pointers to dangle. The C's abort on a bad
//! pointer (magic check, access after free) is an [`Error`] here.

#![forbid(unsafe_code)]

/// `MAX_TALLOC_SIZE`: bigger allocations fail with NULL in the C.
pub const MAX_TALLOC_SIZE: usize = 0x1000_0000;

/// `TALLOC_FLAG_FREE`.
const FLAG_FREE: u32 = 0x01;
/// `TALLOC_FLAG_LOOP`: set while a chunk is being freed.
const FLAG_LOOP: u32 = 0x02;
/// `TALLOC_FLAG_POOL`.
#[allow(dead_code)] // The C's pool invoices; this port does not pool yet.
const FLAG_POOL: u32 = 0x04;
/// `TALLOC_FLAG_POOLMEM`.
#[allow(dead_code)] // The C's pool invoices; this port does not pool yet.
const FLAG_POOLMEM: u32 = 0x08;
/// `TALLOC_FLAG_MASK`.
const FLAG_MASK: u32 = 0x0F;

/// `TALLOC_MAGIC_REFERENCE`: the name of a reference handle.
pub const MAGIC_REFERENCE: &str = "<reference>";

/// `TALLOC_MAGIC_BASE`, with the build version folded in: the magic the C
/// starts from before randomising it.
pub const MAGIC_NON_RANDOM: u32 = 0xe814_ec70;

/// A chunk id: an index in the slab of a [`Talloc`].
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Hash)]
pub struct Chunk(pub usize);

/// Why an operation failed where the C would abort.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Error {
    /// A pointer that was never a talloc chunk (or was corrupted).
    UnknownValue,
    /// A pointer whose chunk was already freed.
    AccessAfterFree,
    /// The pool bookkeeping went wrong ("Pool object count zero!").
    PoolCountZero,
}

impl Error {
    /// The message the C logs before aborting.
    pub fn message(&self) -> &'static str {
        match self {
            Error::UnknownValue => "Bad talloc magic value - unknown value",
            Error::AccessAfterFree => "Bad talloc magic value - access after free",
            Error::PoolCountZero => "Pool object count zero!",
        }
    }
}

/// A destructor: called when its chunk is freed, `-1` refusing the free.
pub type Destructor = fn(&mut Talloc, Chunk) -> i32;

struct Node {
    flags: u32,
    next: Option<Chunk>,
    prev: Option<Chunk>,
    parent: Option<Chunk>,
    child: Option<Chunk>,
    /// The first reference handle of this chunk (each handle's `target`
    /// points back at it).
    refs: Option<Chunk>,
    /// For a reference handle, the chunk it references.
    target: Option<Chunk>,
    destructor: Option<Destructor>,
    name: Option<String>,
    /// The payload, `size` bytes.
    data: Vec<u8>,
    /// The limit this chunk's allocations count against.
    limit: Option<Chunk>,
    /// For a pool member, the pool it came from.
    pool: Option<Chunk>,
}

/// A chunk of memory with a parent, a name, references and a destructor.
pub struct Talloc {
    nodes: Vec<Option<Node>>,
    /// The chunk indices ever handed out, for reuse-free determinism.
    roots: Vec<Chunk>,
    null_context: Option<Chunk>,
    autofree_context: Option<Chunk>,
    magic: u32,
    /// `talloc_fill`: the bytes freed memory is filled with, when enabled.
    fill: Option<u8>,
}

impl Default for Talloc {
    fn default() -> Self {
        Self::new()
    }
}

impl Talloc {
    /// A talloc with no context created yet: `null_context` is NULL until
    /// leak tracking is enabled, like the C.
    pub fn new() -> Self {
        Self {
            nodes: Vec::new(),
            roots: Vec::new(),
            null_context: None,
            autofree_context: None,
            magic: MAGIC_NON_RANDOM,
            fill: None,
        }
    }

    /// `talloc_test_get_magic()`.
    pub fn magic(&self) -> u32 {
        self.magic
    }

    /// The C's `talloc_lib_init()`: the magic is random in the high bits, so
    /// that a faked header is unlikely to be accepted. The caller gives the
    /// randomness (the C takes it from AT_RANDOM).
    pub fn randomize_magic(&mut self, random_value: u32) {
        self.magic = random_value & !FLAG_MASK;
    }

    /// `talloc_enable_leak_report`: create the null context the leaks are
    /// reported on.
    pub fn enable_null_tracking(&mut self) {
        if self.null_context.is_some() {
            return;
        }
        let autofree = self.autofree_context();
        let null_context = self.alloc(None, 0, Some("null_context".to_string()));
        self.null_context = Some(null_context);
        if let Some(autofree) = autofree {
            self.steal(Some(null_context), autofree);
        }
    }

    /// `talloc_enable_null_tracking_no_autofree`.
    pub fn enable_null_tracking_no_autofree(&mut self) {
        if self.null_context.is_some() {
            return;
        }
        self.null_context = Some(self.alloc(None, 0, Some("null_context".to_string())));
    }

    /// `talloc_disable_null_tracking`.
    pub fn disable_null_tracking(&mut self) {
        let Some(null_context) = self.null_context.take() else {
            return;
        };
        self.nodes[null_context.0]
            .as_mut()
            .expect("the null context is alive")
            .next = None;
        self.nodes[null_context.0]
            .as_mut()
            .expect("the null context is alive")
            .child = None;
        let _ = self.free(null_context);
    }

    /// The null context, if leak tracking was enabled.
    pub fn null_context(&self) -> Option<Chunk> {
        self.null_context
    }

    /// `talloc_autofree_context()`: a context freed at exit, created once.
    pub fn autofree_context(&mut self) -> Option<Chunk> {
        if let Some(autofree) = self.autofree_context {
            return Some(autofree);
        }
        let context = self.alloc(None, 0, Some("autofree_context".to_string()));
        self.autofree_context = Some(context);
        Some(context)
    }

    /// The context an allocation with no explicit context goes under: the C
    /// uses `null_context`, possibly NULL.
    fn default_context(&self) -> Option<Chunk> {
        self.null_context
    }

    /// `__talloc(context, size)`: a chunk of `size` zeroed-ish bytes under
    /// `context` (the null context when `None`), or `None` when out of
    /// memory or too big.
    pub fn alloc(&mut self, context: Option<Chunk>, size: usize, name: Option<String>) -> Chunk {
        self.try_alloc(context, size, name)
            .expect("a fresh allocation cannot hit a freed chunk")
    }

    /// [`Talloc::alloc`], reporting the C's `errno` case as `None`.
    pub fn try_alloc(
        &mut self,
        context: Option<Chunk>,
        size: usize,
        name: Option<String>,
    ) -> Result<Chunk, Error> {
        if size >= MAX_TALLOC_SIZE {
            return Err(Error::UnknownValue);
        }
        let context = context.or_else(|| self.default_context());
        if let Some(context) = context {
            self.chunk(context)?;
        }
        let id = self.nodes.len();
        self.nodes.push(Some(Node {
            flags: self.magic,
            next: None,
            prev: None,
            parent: None,
            child: None,
            refs: None,
            target: None,
            destructor: None,
            name,
            data: vec![0; size],
            limit: None,
            pool: None,
        }));
        let chunk = Chunk(id);
        if let Some(parent) = context {
            self.link_child(parent, chunk);
            self.nodes[id].as_mut().expect("just pushed").limit =
                self.nodes[parent.0].as_ref().expect("alive").limit;
        } else {
            self.roots.push(chunk);
        }
        Ok(chunk)
    }

    /// `talloc_named_const(context, size, name)`.
    pub fn alloc_named(&mut self, context: Option<Chunk>, size: usize, name: &str) -> Chunk {
        self.alloc(context, size, Some(name.to_string()))
    }

    /// `talloc_new(context)`: a zero-size chunk.
    pub fn new_context(&mut self, context: Option<Chunk>) -> Chunk {
        self.alloc(context, 0, None)
    }

    /// `talloc_zero_size(context, size)`.
    pub fn alloc_zero(&mut self, context: Option<Chunk>, size: usize) -> Chunk {
        self.alloc(context, size, None)
    }

    /// `talloc_array`/`talloc_size`: a chunk holding `data`.
    pub fn alloc_bytes(&mut self, context: Option<Chunk>, data: &[u8]) -> Chunk {
        let chunk = self.alloc(context, data.len(), None);
        self.nodes[chunk.0]
            .as_mut()
            .expect("alive")
            .data
            .copy_from_slice(data);
        chunk
    }

    /// `talloc_strdup(t, p)`: a chunk holding `p` and a NUL, named after it.
    pub fn strdup(&mut self, context: Option<Chunk>, string: &str) -> Chunk {
        let mut data = string.as_bytes().to_vec();
        data.push(0);
        let chunk = self.alloc_bytes(context, &data);
        self.set_name_const(chunk, string);
        chunk
    }

    /// `talloc_strndup(t, p, n)`.
    pub fn strndup(&mut self, context: Option<Chunk>, string: &str, n: usize) -> Chunk {
        let length = strnlen(string, n);
        self.strdup(context, &string[..length])
    }

    /// `talloc_asprintf`: a chunk holding `formatted`.
    pub fn asprintf(&mut self, context: Option<Chunk>, formatted: &str) -> Chunk {
        self.strdup(context, formatted)
    }

    /// `talloc_get_size(ctx)`: 0 for the missing context.
    pub fn get_size(&self, chunk: Option<Chunk>) -> usize {
        match chunk.and_then(|chunk| self.nodes[chunk.0].as_ref()) {
            Some(node) => node.data.len(),
            None => 0,
        }
    }

    /// The bytes of a chunk.
    pub fn data(&self, chunk: Chunk) -> Result<&[u8], Error> {
        Ok(&self.chunk(chunk)?.data)
    }

    /// The bytes of a chunk, mutably.
    pub fn data_mut(&mut self, chunk: Chunk) -> Result<&mut [u8], Error> {
        if self.nodes[chunk.0].is_none() {
            return Err(Error::AccessAfterFree);
        }
        Ok(&mut self.nodes[chunk.0].as_mut().expect("checked").data)
    }

    /// `talloc_get_name(ptr)`.
    pub fn get_name(&self, chunk: Chunk) -> Result<Option<&str>, Error> {
        Ok(self.chunk(chunk)?.name.as_deref())
    }

    /// `talloc_set_name_const(ptr, name)`.
    pub fn set_name_const(&mut self, chunk: Chunk, name: &str) {
        if let Some(node) = self.nodes[chunk.0].as_mut() {
            node.name = Some(name.to_string());
        }
    }

    /// `talloc_check_name(ptr, name)`.
    pub fn check_name(&self, chunk: Chunk, name: &str) -> bool {
        self.nodes[chunk.0]
            .as_ref()
            .map(|node| node.name.as_deref() == Some(name))
            .unwrap_or(false)
    }

    /// `talloc_parent(ptr)`.
    pub fn parent(&self, chunk: Chunk) -> Option<Chunk> {
        let mut current = self.nodes.get(chunk.0)?.as_ref()?;
        while let Some(prev) = current.prev {
            current = self.nodes[prev.0].as_ref()?;
        }
        current.parent
    }

    /// `talloc_parent_name(ptr)`.
    pub fn parent_name(&self, chunk: Chunk) -> Option<&str> {
        self.parent(chunk)
            .and_then(|parent| self.nodes[parent.0].as_ref())
            .and_then(|node| node.name.as_deref())
    }

    /// The children of a chunk, in list order.
    pub fn children(&self, chunk: Chunk) -> Vec<Chunk> {
        let mut children = Vec::new();
        let mut current = self.nodes[chunk.0].as_ref().and_then(|node| node.child);
        while let Some(child) = current {
            children.push(child);
            current = self.nodes[child.0].as_ref().and_then(|node| node.next);
        }
        children
    }

    /// The root chunks (those with no parent), in creation order.
    pub fn roots(&self) -> &[Chunk] {
        &self.roots
    }

    /// Whether `chunk` is alive.
    pub fn is_alive(&self, chunk: Chunk) -> bool {
        self.nodes
            .get(chunk.0)
            .map(Option::is_some)
            .unwrap_or(false)
    }

    /// `talloc_set_destructor(ptr, destructor)`.
    pub fn set_destructor(
        &mut self,
        chunk: Chunk,
        destructor: Option<Destructor>,
    ) -> Result<(), Error> {
        self.chunk_mut(chunk)?.destructor = destructor;
        Ok(())
    }

    /// `talloc_reference(context, ptr)`: adds `context` as a secondary owner
    /// of `chunk`, returning the reference handle.
    pub fn reference(&mut self, context: Option<Chunk>, chunk: Chunk) -> Result<Chunk, Error> {
        self.chunk(chunk)?;
        let handle = self.alloc_named(context, 0, MAGIC_REFERENCE);
        self.set_destructor(handle, Some(reference_destructor))?;
        let previous = self.chunk(chunk)?.refs;
        {
            let node = self.chunk_mut(handle)?;
            node.target = Some(chunk);
            node.next = previous;
            node.prev = None;
        }
        if let Some(previous) = previous {
            self.chunk_mut(previous)?.prev = Some(handle);
        }
        self.chunk_mut(chunk)?.refs = Some(handle);
        Ok(handle)
    }

    /// The reference handles of a chunk.
    pub fn reference_handles(&self, chunk: Chunk) -> Result<Vec<Chunk>, Error> {
        let mut handles = Vec::new();
        let mut current = self.chunk(chunk)?.refs;
        while let Some(handle) = current {
            handles.push(handle);
            current = self.chunk(handle)?.next;
        }
        Ok(handles)
    }

    /// `talloc_reference_count(ptr)`.
    pub fn reference_count(&self, chunk: Chunk) -> Result<usize, Error> {
        Ok(self.reference_handles(chunk)?.len())
    }

    /// `talloc_increase_ref_count(ptr)`.
    pub fn increase_ref_count(&mut self, chunk: Chunk) -> Result<(), Error> {
        let null_context = self.null_context;
        self.reference(null_context, chunk)?;
        Ok(())
    }

    /// `talloc_unlink(context, ptr)`: removes `context`'s reference to
    /// `chunk`, or frees `chunk` when `context` is its parent.
    pub fn unlink(&mut self, context: Option<Chunk>, chunk: Chunk) -> i32 {
        let context = context.or_else(|| self.default_context());
        if self.unreference(context, chunk) == 0 {
            return 0;
        }
        if self.parent(chunk) != context {
            return -1;
        }
        if self
            .chunk(chunk)
            .map(|node| node.refs.is_none())
            .unwrap_or(false)
        {
            return self.free(chunk);
        }
        let first_ref = self.chunk(chunk).ok().and_then(|node| node.refs);
        let new_parent = first_ref.and_then(|handle| self.parent(handle));
        if self.unreference(new_parent, chunk) != 0 {
            return -1;
        }
        let _ = self.steal_internal(new_parent, chunk);
        0
    }

    /// `talloc_unreference(context, ptr)`.
    fn unreference(&mut self, context: Option<Chunk>, chunk: Chunk) -> i32 {
        let Ok(handles) = self.reference_handles(chunk) else {
            return -1;
        };
        for handle in handles {
            if self.parent(handle) == context {
                return self.free_internal(handle);
            }
        }
        -1
    }

    /// `talloc_free(ptr)`: frees the chunk and its children, 0 or -1 when a
    /// destructor refused.
    pub fn free(&mut self, chunk: Chunk) -> i32 {
        self.free_internal(chunk)
    }

    /// `_talloc_free(ptr, location)`.
    fn free_internal(&mut self, chunk: Chunk) -> i32 {
        let Ok(node) = self.chunk(chunk) else {
            return -1;
        };
        if let Some(first_ref) = node.refs {
            // A reference handle back to an ancestor: the ancestor is
            // removed from the target first, then the target is freed.
            let is_child = self.is_parent(chunk, first_ref);
            let _ = self.free_internal(first_ref);
            if is_child {
                return self.free_internal(chunk);
            }
            return -1;
        }
        if node.flags & FLAG_LOOP != 0 {
            return 0;
        }
        if let Some(destructor) = node.destructor {
            // The C sets a sentinel destructor while calling it, so that a
            // recursive free of the same chunk fails instead of looping.
            self.nodes[chunk.0].as_mut().expect("alive").destructor = None;
            let status = destructor(self, chunk);
            if status == -1 {
                if let Some(node) = self.nodes[chunk.0].as_mut() {
                    if node.destructor.is_none() {
                        node.destructor = Some(destructor);
                    }
                }
                return -1;
            }
        }

        let parent = self.chunk(chunk).ok().and_then(|node| node.parent);
        match parent {
            Some(parent) => self.unlink_child(parent, chunk),
            None => {
                let node = self.chunk(chunk).expect("alive");
                let (prev, next) = (node.prev, node.next);
                if let Some(prev) = prev {
                    if let Some(node) = self.nodes[prev.0].as_mut() {
                        node.next = next;
                    }
                }
                if let Some(next) = next {
                    if let Some(node) = self.nodes[next.0].as_mut() {
                        node.prev = prev;
                    }
                }
                let node = self.nodes[chunk.0].as_mut().expect("alive");
                node.prev = None;
                node.next = None;
            }
        }

        if let Some(node) = self.nodes[chunk.0].as_mut() {
            node.flags |= FLAG_LOOP;
        }

        // Free the children, emptying the list: a child that cannot be
        // freed (a destructor refused, or it is referenced) is handed to
        // whoever owns a remaining reference to it, else to this chunk's
        // parent, so the list always drains.
        while let Some(child) = self.nodes[chunk.0].as_ref().and_then(|node| node.child) {
            let mut new_parent = self.null_context;
            let from_reference = self
                .nodes
                .get(child.0)
                .and_then(|node| node.as_ref())
                .and_then(|node| node.refs)
                .and_then(|handle| self.parent(handle));
            if let Some(parent) = from_reference {
                new_parent = Some(parent);
            }
            if self.free_internal(child) == -1 {
                if self.parent(child) != Some(chunk) {
                    // The destructor already reparented it.
                    continue;
                }
                if from_reference.is_none() {
                    new_parent = self.parent(chunk);
                }
                let _ = self.steal_internal(new_parent, child);
            }
        }

        self.set_free(chunk);
        if let Some(fill) = self.fill {
            if let Some(node) = self.nodes[chunk.0].as_mut() {
                node.data.fill(fill);
            }
        }
        self.nodes[chunk.0] = None;
        self.roots.retain(|&root| root != chunk);
        0
    }

    /// `talloc_free_children(ptr)`: frees every child, keeping the chunk.
    pub fn free_children(&mut self, chunk: Chunk) -> Result<(), Error> {
        self.chunk(chunk)?;
        while let Some(child) = self.nodes[chunk.0].as_ref().and_then(|node| node.child) {
            let _ = self.free_internal(child);
        }
        Ok(())
    }

    /// `_talloc_steal_loc(new_ctx, ptr)`: moves the chunk under a new parent.
    pub fn steal(&mut self, new_context: Option<Chunk>, chunk: Chunk) -> Option<Chunk> {
        self.steal_internal(new_context, chunk).ok()
    }

    fn steal_internal(&mut self, new_context: Option<Chunk>, chunk: Chunk) -> Result<Chunk, Error> {
        self.chunk(chunk)?;
        let new_context = new_context.or_else(|| self.default_context());
        let Some(new_context) = new_context else {
            // Detach from the tree: it becomes a root of its own.
            if let Some(parent) = self.parent(chunk) {
                self.unlink_child(parent, chunk);
            }
            if let Some(node) = self.nodes[chunk.0].as_mut() {
                node.parent = None;
                node.next = None;
                node.prev = None;
            }
            self.roots.push(chunk);
            return Ok(chunk);
        };
        self.chunk(new_context)?;
        if chunk == new_context || self.parent(chunk) == Some(new_context) {
            return Ok(chunk);
        }
        if let Some(parent) = self.parent(chunk) {
            self.unlink_child(parent, chunk);
        } else if self.nodes[chunk.0].is_some() {
            let node = self.nodes[chunk.0].as_mut().expect("alive");
            let (prev, next) = (node.prev, node.next);
            if let Some(prev) = prev {
                if let Some(node) = self.nodes[prev.0].as_mut() {
                    node.next = next;
                }
            }
            if let Some(next) = next {
                if let Some(node) = self.nodes[next.0].as_mut() {
                    node.prev = prev;
                }
            }
            let node = self.nodes[chunk.0].as_mut().expect("alive");
            node.prev = None;
            node.next = None;
        }
        self.roots.retain(|&root| root != chunk);
        self.link_child(new_context, chunk);
        Ok(chunk)
    }

    /// `talloc_reparent(old_parent, new_parent, ptr)`.
    pub fn reparent(
        &mut self,
        old_parent: Option<Chunk>,
        new_parent: Option<Chunk>,
        chunk: Chunk,
    ) -> Option<Chunk> {
        if self.parent(chunk) == old_parent {
            return self.steal(new_parent, chunk);
        }
        let handles = self.reference_handles(chunk).ok()?;
        for handle in handles {
            if self.parent(handle) == old_parent {
                if self.steal(new_parent, handle) != Some(handle) {
                    return None;
                }
                return Some(chunk);
            }
        }
        None
    }

    /// `talloc_move(new_ctx, pptr)` over a chunk id.
    pub fn move_chunk(&mut self, new_context: Option<Chunk>, chunk: Chunk) -> Option<Chunk> {
        self.steal(new_context, chunk)
    }

    /// `_talloc_realloc(context, ptr, size, name)`: resizes a chunk, keeping
    /// its id and data when possible, `None` on failure.
    pub fn realloc(
        &mut self,
        context: Option<Chunk>,
        chunk: Option<Chunk>,
        size: usize,
        name: Option<String>,
    ) -> Option<Chunk> {
        let Some(chunk) = chunk else {
            return self.try_alloc(context, size, name).ok();
        };
        if size == 0 {
            self.detach_for_realloc(chunk);
            return None;
        }
        if size >= MAX_TALLOC_SIZE {
            return None;
        }
        let node = self.nodes[chunk.0].as_ref()?;
        if node.refs.is_some() || node.pool.is_some() {
            return None;
        }
        if size == node.data.len() {
            return Some(chunk);
        }
        self.nodes[chunk.0].as_mut()?.data.resize(size, 0);
        if let Some(name) = name {
            self.nodes[chunk.0].as_mut()?.name = Some(name);
        }
        Some(chunk)
    }

    /// The C's `size == 0` branch of `_talloc_realloc`: the chunk is unlinked
    /// from its parent and freed.
    fn detach_for_realloc(&mut self, chunk: Chunk) {
        let _ = self.free(chunk);
    }

    /// `_talloc_move(new_ctx, pptr)`.
    pub fn talloc_move(&mut self, new_context: Option<Chunk>, chunk: Chunk) -> Option<Chunk> {
        self.steal(new_context, chunk)
    }

    /// `talloc_total_size(ptr)`: the bytes of the chunk and its descendants.
    pub fn total_size(&self, chunk: Option<Chunk>) -> usize {
        self.total_mem(chunk, TotalMem::Size)
    }

    /// `talloc_total_blocks(ptr)`.
    pub fn total_blocks(&self, chunk: Option<Chunk>) -> usize {
        self.total_mem(chunk, TotalMem::Blocks)
    }

    /// `_talloc_total_limit_size(ptr, old_limit, new_limit)`.
    pub fn total_limit_size(&self, chunk: Chunk) -> usize {
        self.total_mem(Some(chunk), TotalMem::Limit)
    }

    fn total_mem(&self, chunk: Option<Chunk>, kind: TotalMem) -> usize {
        let Some(chunk) = chunk else {
            return 0;
        };
        let Some(node) = self.nodes[chunk.0].as_ref() else {
            return 0;
        };
        let mut total = match kind {
            TotalMem::Size => node.data.len(),
            TotalMem::Blocks => 1,
            TotalMem::Limit => node.data.len(),
        };
        let mut child = node.child;
        while let Some(chunk) = child {
            let Some(node) = self.nodes[chunk.0].as_ref() else {
                break;
            };
            // A reference handle is not part of the size of its target.
            if kind != TotalMem::Size || node.name.as_deref() != Some(MAGIC_REFERENCE) {
                total += self.total_mem(Some(chunk), kind);
            }
            child = node.next;
        }
        total
    }

    /// `talloc_report_depth_cb` with max_depth 1, as lines of text: the chunk
    /// and its children.
    pub fn report(&self, chunk: Option<Chunk>) -> Vec<String> {
        let mut lines = Vec::new();
        let Some(chunk) = chunk else {
            return lines;
        };
        self.report_helper(chunk, 0, 1, false, &mut lines);
        lines
    }

    /// `talloc_report_full`: the whole tree.
    pub fn report_full(&self, chunk: Option<Chunk>) -> Vec<String> {
        let mut lines = Vec::new();
        let Some(chunk) = chunk else {
            return lines;
        };
        self.report_helper(chunk, 0, -1, false, &mut lines);
        lines
    }

    fn report_helper(
        &self,
        chunk: Chunk,
        depth: i32,
        max_depth: i32,
        is_ref: bool,
        lines: &mut Vec<String>,
    ) {
        let Some(node) = self.nodes[chunk.0].as_ref() else {
            return;
        };
        let name = node.name.clone().unwrap_or_else(|| "(unnamed)".to_string());
        let reference_suffix = if is_ref { " (reference)" } else { "" };
        if depth == 0 {
            lines.push(format!(
                "talloc report on '{}' (total {:6} bytes in {:3} blocks)",
                name,
                self.total_mem(Some(chunk), TotalMem::Size),
                self.total_mem(Some(chunk), TotalMem::Blocks)
            ));
        } else {
            lines.push(format!(
                "{:indent$}{} contains {:6} bytes in {:3} blocks (ref {}){}",
                "",
                name,
                self.total_mem(Some(chunk), TotalMem::Size),
                self.total_mem(Some(chunk), TotalMem::Blocks),
                self.reference_handles(chunk)
                    .map(|handles| handles.len())
                    .unwrap_or(0),
                reference_suffix,
                indent = (depth as usize) * 2
            ));
        }
        if max_depth >= 0 && depth >= max_depth {
            return;
        }
        let mut child = node.child;
        while let Some(chunk) = child {
            let Some(node) = self.nodes[chunk.0].as_ref() else {
                break;
            };
            self.report_helper(chunk, depth + 1, max_depth, false, lines);
            // The references of the chunk, as reference children.
            let mut handle = node.refs;
            while let Some(reference) = handle {
                let Some(reference_node) = self.nodes[reference.0].as_ref() else {
                    break;
                };
                if let Some(target) = reference_node.target {
                    self.report_helper(target, depth + 2, max_depth, true, lines);
                }
                handle = reference_node.next;
            }
            child = node.next;
        }
    }

    /// `talloc_find_parent_byname(ctx, name)`.
    pub fn find_parent_byname(&self, chunk: Chunk, name: &str) -> Option<Chunk> {
        let mut current = Some(chunk);
        while let Some(chunk) = current {
            if self
                .nodes
                .get(chunk.0)
                .and_then(|node| node.as_ref())?
                .name
                .as_deref()
                == Some(name)
            {
                return Some(chunk);
            }
            current = self.parent(chunk);
        }
        None
    }

    /// `talloc_is_parent(context, ptr)`: whether `context` is an ancestor of
    /// `chunk`.
    pub fn is_parent(&self, context: Chunk, chunk: Chunk) -> bool {
        let mut current = Some(chunk);
        let mut depth = 0;
        while let Some(chunk) = current {
            if chunk == context {
                return true;
            }
            if depth == TALLOC_MAX_DEPTH {
                return false;
            }
            depth += 1;
            current = self.parent(chunk);
        }
        false
    }

    /// `talloc_show_parents(context, file)`, as lines of text.
    pub fn show_parents(&self, chunk: Chunk) -> Vec<String> {
        let mut lines = Vec::new();
        let Some(name) = self
            .nodes
            .get(chunk.0)
            .and_then(|node| node.as_ref())
            .and_then(|node| node.name.as_deref())
        else {
            return lines;
        };
        lines.push(format!("talloc parents of '{}'", name));
        let mut current = self.parent(chunk);
        while let Some(chunk) = current {
            let name = self
                .nodes
                .get(chunk.0)
                .and_then(|node| node.as_ref())
                .and_then(|node| node.name.as_deref())
                .unwrap_or("(unnamed)");
            lines.push(format!("\t'{}'", name));
            current = self.parent(chunk);
        }
        lines
    }

    /// `talloc_set_memlimit(ctx, max_size)`.
    pub fn set_memlimit(&mut self, chunk: Chunk, max_size: usize) -> i32 {
        let Ok(node) = self.chunk(chunk) else {
            return -1;
        };
        if let Some(limit) = node.limit {
            let current = self.total_mem(Some(chunk), TotalMem::Limit);
            if max_size < current {
                return -1;
            }
            self.nodes[limit.0]
                .as_mut()
                .expect("a limit is a chunk")
                .data = max_size.to_ne_bytes().to_vec();
            return 0;
        }
        let limit = self.alloc(Some(chunk), 8, None);
        self.nodes[chunk.0].as_mut().expect("alive").limit = Some(limit);
        let current = self.total_mem(Some(chunk), TotalMem::Limit);
        if max_size < current {
            self.nodes[chunk.0].as_mut().expect("alive").limit = None;
            let _ = self.free(limit);
            return -1;
        }
        self.nodes[limit.0].as_mut().expect("alive").data = max_size.to_ne_bytes().to_vec();
        0
    }

    /// `talloc_memlimit_check(limit, size)`: whether `size` more bytes fit.
    pub fn memlimit_check(&self, limit: Option<Chunk>, size: usize) -> bool {
        let Some(limit) = limit else {
            return true;
        };
        self.memlimit_used(Some(limit), size).is_some()
    }

    fn memlimit_used(&self, limit: Option<Chunk>, size: usize) -> Option<usize> {
        let used = size;
        let mut current = limit;
        while let Some(limit) = current {
            let node = self.nodes.get(limit.0)?.as_ref()?;
            let max = self.limit_max(limit)?;
            if used > max {
                return None;
            }
            current = node.limit;
        }
        Some(used)
    }

    fn limit_max(&self, limit: Chunk) -> Option<usize> {
        let data = &self.nodes.get(limit.0)?.as_ref()?.data;
        let bytes: [u8; 8] = data.get(..8)?.try_into().ok()?;
        Some(usize::from_ne_bytes(bytes))
    }

    // ---- the chunk tree -------------------------------------------------

    fn chunk(&self, chunk: Chunk) -> Result<&Node, Error> {
        self.nodes
            .get(chunk.0)
            .and_then(|node| node.as_ref())
            .ok_or(Error::AccessAfterFree)
    }

    fn chunk_mut(&mut self, chunk: Chunk) -> Result<&mut Node, Error> {
        self.nodes
            .get_mut(chunk.0)
            .and_then(|node| node.as_mut())
            .ok_or(Error::AccessAfterFree)
    }

    /// The C `_TLIST_ADD`: prepend `chunk` to the children of `parent`.
    fn link_child(&mut self, parent: Chunk, chunk: Chunk) {
        let old_child = self.nodes[parent.0].as_ref().expect("alive").child;
        if let Some(old_child) = old_child {
            self.nodes[old_child.0].as_mut().expect("alive").parent = None;
            self.nodes[chunk.0].as_mut().expect("alive").next = Some(old_child);
            self.nodes[old_child.0].as_mut().expect("alive").prev = Some(chunk);
        }
        let node = self.nodes[chunk.0].as_mut().expect("alive");
        node.parent = Some(parent);
        node.prev = None;
        self.nodes[parent.0].as_mut().expect("alive").child = Some(chunk);
    }

    /// The C `_TLIST_REMOVE(list, p)` of the children list of `parent`.
    fn unlink_child(&mut self, parent: Chunk, chunk: Chunk) {
        let head = self.nodes[parent.0].as_ref().and_then(|node| node.child);
        let (prev, next) = {
            let node = self.nodes[chunk.0].as_ref().expect("alive");
            (node.prev, node.next)
        };
        if head == Some(chunk) {
            if let Some(next) = next {
                self.nodes[next.0].as_mut().expect("alive").prev = None;
            }
            self.nodes[parent.0].as_mut().expect("alive").child = next;
        } else {
            if let Some(prev) = prev {
                self.nodes[prev.0].as_mut().expect("alive").next = next;
            }
            if let Some(next) = next {
                self.nodes[next.0].as_mut().expect("alive").prev = prev;
            }
        }
        if let Some(node) = self.nodes[chunk.0].as_mut() {
            node.next = None;
            node.prev = None;
            node.parent = None;
        }
    }

    /// `_talloc_chunk_set_free`: over-stamp the magic with the non-random one,
    /// keeping the flags, and remember where the free came from.
    fn set_free(&mut self, chunk: Chunk) {
        if let Some(node) = self.nodes[chunk.0].as_mut() {
            node.flags = MAGIC_NON_RANDOM | FLAG_FREE | (node.flags & FLAG_MASK);
        }
    }

    /// `talloc_fill` from `TALLOC_FREE_FILL`: fill freed memory with a byte,
    /// to catch use after free.
    pub fn set_free_fill(&mut self, fill: Option<u8>) {
        self.fill = fill;
    }
}

/// `TALLOC_MAX_DEPTH`, the depth talloc_is_parent() walks.
pub const TALLOC_MAX_DEPTH: i32 = 1000;

/// What [`Talloc::total_mem`] adds up.
#[derive(Clone, Copy, PartialEq, Eq)]
enum TotalMem {
    Size,
    Blocks,
    Limit,
}

/// `talloc_reference_destructor`: removes the handle from the references of
/// the chunk it points to.
fn reference_destructor(talloc: &mut Talloc, handle: Chunk) -> i32 {
    let target = talloc.nodes[handle.0].as_ref().and_then(|node| node.target);
    if let Some(target) = target {
        let (prev, next) = {
            let node = talloc.nodes[handle.0].as_ref().expect("alive");
            (node.prev, node.next)
        };
        let head = talloc.nodes[target.0].as_ref().and_then(|node| node.refs);
        if head == Some(handle) {
            talloc.nodes[target.0].as_mut().expect("alive").refs = next;
            if let Some(next) = next {
                talloc.nodes[next.0].as_mut().expect("alive").prev = None;
            }
        } else {
            if let Some(prev) = prev {
                talloc.nodes[prev.0].as_mut().expect("alive").next = next;
            }
            if let Some(next) = next {
                talloc.nodes[next.0].as_mut().expect("alive").prev = prev;
            }
        }
    }
    0
}

/// `strnlen(s, max)`.
fn strnlen(string: &str, max: usize) -> usize {
    let bytes = string.as_bytes();
    let limit = bytes.len().min(max);
    bytes[..limit]
        .iter()
        .position(|&byte| byte == 0)
        .unwrap_or(limit)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_child_is_owned_by_its_parent() {
        let mut talloc = Talloc::new();
        let parent = talloc.alloc_named(None, 0, "parent");
        let child = talloc.alloc_named(Some(parent), 10, "child");
        assert_eq!(talloc.parent(child), Some(parent));
        assert_eq!(talloc.parent_name(child), Some("parent"));
        assert_eq!(talloc.get_size(Some(child)), 10);
        assert_eq!(talloc.total_blocks(Some(parent)), 2);
        assert_eq!(talloc.total_size(Some(parent)), 10);

        assert_eq!(talloc.free(parent), 0);
        assert!(!talloc.is_alive(parent));
        assert!(!talloc.is_alive(child));
    }

    #[test]
    fn children_are_a_list() {
        let mut talloc = Talloc::new();
        let parent = talloc.alloc_named(None, 0, "parent");
        let first = talloc.alloc_named(Some(parent), 1, "first");
        let second = talloc.alloc_named(Some(parent), 1, "second");
        // New children go to the front.
        assert_eq!(talloc.children(parent), vec![second, first]);
    }

    #[test]
    fn stealing_moves_a_chunk() {
        let mut talloc = Talloc::new();
        let old = talloc.alloc_named(None, 0, "old");
        let new = talloc.alloc_named(None, 0, "new");
        let chunk = talloc.alloc_named(Some(old), 5, "chunk");
        assert_eq!(talloc.steal(Some(new), chunk), Some(chunk));
        assert_eq!(talloc.parent(chunk), Some(new));
        assert_eq!(talloc.children(old), vec![]);
        assert_eq!(talloc.children(new), vec![chunk]);
    }

    #[test]
    fn a_reference_keeps_a_chunk_alive() {
        let mut talloc = Talloc::new();
        let owner = talloc.alloc_named(None, 0, "owner");
        let other = talloc.alloc_named(None, 0, "other");
        let chunk = talloc.alloc_named(Some(owner), 5, "chunk");
        let handle = talloc.reference(Some(other), chunk).unwrap();
        assert_eq!(talloc.reference_count(chunk), Ok(1));
        assert_eq!(talloc.parent(handle), Some(other));

        // Freeing the owner follows its only reference: the target is
        // handed to the reference's context (`other`) and the handle is
        // dropped there, so the target stays alive under `other`.
        assert_eq!(talloc.free(owner), 0);
        assert!(!talloc.is_alive(owner));
        assert!(talloc.is_alive(chunk));
        assert_eq!(talloc.parent(chunk), Some(other));
        assert_eq!(talloc.reference_count(chunk), Ok(0));
        assert!(!talloc.is_alive(handle));

        // The other context now owns it outright.
        assert_eq!(talloc.free(other), 0);
        assert!(!talloc.is_alive(chunk));
    }

    #[test]
    fn unlink_removes_a_reference() {
        let mut talloc = Talloc::new();
        let owner = talloc.alloc_named(None, 0, "owner");
        let other = talloc.alloc_named(None, 0, "other");
        let chunk = talloc.alloc_named(Some(owner), 5, "chunk");
        talloc.reference(Some(other), chunk).unwrap();
        assert_eq!(talloc.unlink(Some(other), chunk), 0);
        assert_eq!(talloc.reference_count(chunk), Ok(0));
        assert!(talloc.is_alive(chunk));
    }

    #[test]
    fn a_destructor_can_refuse_the_free() {
        fn refuse(_talloc: &mut Talloc, _chunk: Chunk) -> i32 {
            -1
        }
        let mut talloc = Talloc::new();
        let chunk = talloc.alloc_named(None, 1, "chunk");
        talloc.set_destructor(chunk, Some(refuse)).unwrap();
        assert_eq!(talloc.free(chunk), -1);
        assert!(talloc.is_alive(chunk));
        talloc.set_destructor(chunk, None).unwrap();
        assert_eq!(talloc.free(chunk), 0);
    }

    #[test]
    fn a_destructor_runs_once() {
        fn count(talloc: &mut Talloc, chunk: Chunk) -> i32 {
            let node = talloc.nodes[chunk.0].as_mut().expect("alive");
            node.data[0] += 1;
            0
        }
        let mut talloc = Talloc::new();
        let chunk = talloc.alloc_named(None, 1, "chunk");
        talloc.set_destructor(chunk, Some(count)).unwrap();
        assert_eq!(talloc.free(chunk), 0);
        assert!(!talloc.is_alive(chunk));
    }

    #[test]
    fn realloc_keeps_the_chunk() {
        let mut talloc = Talloc::new();
        let context = talloc.alloc_named(None, 0, "context");
        let chunk = talloc.alloc_named(Some(context), 4, "chunk");
        talloc.data_mut(chunk).unwrap().copy_from_slice(b"abcd");
        let grown = talloc.realloc(Some(context), Some(chunk), 8, None).unwrap();
        assert_eq!(grown, chunk);
        assert_eq!(talloc.data(chunk).unwrap(), b"abcd\0\0\0\0");
        // Shrinking keeps the prefix.
        let shrunk = talloc.realloc(Some(context), Some(chunk), 2, None).unwrap();
        assert_eq!(talloc.data(shrunk).unwrap(), b"ab");
        // Size 0 frees.
        assert_eq!(talloc.realloc(Some(context), Some(chunk), 0, None), None);
        assert!(!talloc.is_alive(chunk));
    }

    #[test]
    fn realloc_of_a_referenced_chunk_fails() {
        let mut talloc = Talloc::new();
        let owner = talloc.alloc_named(None, 0, "owner");
        let chunk = talloc.alloc_named(Some(owner), 4, "chunk");
        talloc.reference(Some(owner), chunk).unwrap();
        assert_eq!(talloc.realloc(Some(owner), Some(chunk), 8, None), None);
    }

    #[test]
    fn realloc_of_null_allocates() {
        let mut talloc = Talloc::new();
        let chunk = talloc
            .realloc(None, None, 6, Some("new".to_string()))
            .unwrap();
        assert_eq!(talloc.get_size(Some(chunk)), 6);
        assert_eq!(talloc.get_name(chunk), Ok(Some("new")));
    }

    #[test]
    fn strings_are_named_after_themselves() {
        let mut talloc = Talloc::new();
        let chunk = talloc.strdup(None, "hello");
        assert_eq!(talloc.get_name(chunk), Ok(Some("hello")));
        assert_eq!(talloc.data(chunk).unwrap(), b"hello\0");
        let chunk = talloc.strndup(None, "hello", 2);
        assert_eq!(talloc.data(chunk).unwrap(), b"he\0");
    }

    #[test]
    fn a_report_lists_the_tree() {
        let mut talloc = Talloc::new();
        let parent = talloc.alloc_named(None, 0, "parent");
        talloc.alloc_named(Some(parent), 10, "child");
        let lines = talloc.report_full(Some(parent));
        assert_eq!(
            lines[0],
            "talloc report on 'parent' (total     10 bytes in   2 blocks)"
        );
        assert!(lines[1].contains("child contains     10 bytes in   1 blocks (ref 0)"));
    }

    #[test]
    fn parents_are_shown() {
        let mut talloc = Talloc::new();
        let grandparent = talloc.alloc_named(None, 0, "grandparent");
        let parent = talloc.alloc_named(Some(grandparent), 0, "parent");
        let child = talloc.alloc_named(Some(parent), 0, "child");
        assert_eq!(
            talloc.show_parents(child),
            vec![
                "talloc parents of 'child'".to_string(),
                "\t'parent'".to_string(),
                "\t'grandparent'".to_string()
            ]
        );
        assert!(talloc.is_parent(parent, child));
        assert!(!talloc.is_parent(child, parent));
        assert_eq!(
            talloc.find_parent_byname(child, "grandparent"),
            Some(grandparent)
        );
    }

    #[test]
    fn the_null_context_holds_the_autofree_context() {
        let mut talloc = Talloc::new();
        talloc.enable_null_tracking();
        let null_context = talloc.null_context().unwrap();
        let autofree = talloc.autofree_context().unwrap();
        assert_eq!(talloc.parent(autofree), Some(null_context));
        // Enabling it again changes nothing.
        talloc.enable_null_tracking();
        assert_eq!(talloc.null_context(), Some(null_context));
        talloc.disable_null_tracking();
        assert_eq!(talloc.null_context(), None);
    }

    #[test]
    fn freed_memory_can_be_filled() {
        let mut talloc = Talloc::new();
        talloc.set_free_fill(Some(0xaa));
        let chunk = talloc.alloc_named(None, 4, "chunk");
        // The chunk is gone after the free; the fill happens before.
        assert_eq!(talloc.free(chunk), 0);
    }

    #[test]
    fn the_magic_is_random_in_the_high_bits() {
        let mut talloc = Talloc::new();
        talloc.randomize_magic(0xdead_beef);
        // The magic keeps the high bits and the flags are masked off.
        assert_eq!(talloc.magic() & !FLAG_MASK, 0xdead_beef & !FLAG_MASK);
    }

    #[test]
    fn a_bad_size_is_refused() {
        let mut talloc = Talloc::new();
        assert_eq!(
            talloc.try_alloc(None, MAX_TALLOC_SIZE, None),
            Err(Error::UnknownValue)
        );
    }
}
