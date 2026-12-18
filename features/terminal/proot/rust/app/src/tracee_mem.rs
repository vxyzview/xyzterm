//! The tracee's memory as the ported crates see it: `mem-rs` for the ptrace
//! side, and the adapters the other port traits need.

use crate::guest_fs::GuestFs;
use mem_rs::{RemoteMemory, ShortRead};

/// The tracee's memory, by pid: whole buffers through `process_vm_readv(2)` /
/// `process_vm_writev(2)`, words through `ptrace(2)`.
pub struct LiveMemory {
    pub pid: i32,
    /// `is_32on64_mode(tracee)`: a 32-bit tracee's words are 4 bytes wide.
    pub is_32on64: bool,
}

impl LiveMemory {
    /// The memory of @pid, whose ABI the caller knows.
    pub fn new(pid: i32, is_32on64: bool) -> Self {
        LiveMemory { pid, is_32on64 }
    }
}

impl RemoteMemory for LiveMemory {
    fn read_vm(&self, dest: &mut [u8], address: u64) -> Result<(), ShortRead> {
        live_rs::read_vm(live_rs::LiveTracee { pid: self.pid }, address, dest)
            .map_err(|_| ShortRead)
    }

    fn write_vm(&self, source: &[u8], address: u64) -> Result<(), ShortRead> {
        live_rs::write_vm(live_rs::LiveTracee { pid: self.pid }, address, source)
            .map_err(|_| ShortRead)
    }

    fn write_vectored(&self, sources: &[&[u8]], address: u64) -> Result<(), ShortRead> {
        let mut offset = 0;
        for source in sources {
            self.write_vm(source, address + offset)?;
            offset += source.len() as u64;
        }
        Ok(())
    }

    fn peek_word(&self, address: u64) -> Result<u64, i32> {
        live_rs::peek_word(self.pid, address)
    }

    fn poke_word(&self, address: u64, value: u64) -> Result<(), i32> {
        live_rs::poke_word(self.pid, address, value)
    }

    fn sizeof_word(&self) -> usize {
        // sizeof(word_t), halved for a 32-bit tracee (abi.h).
        let word = std::mem::size_of::<usize>();
        if self.is_32on64 { word / 2 } else { word }
    }

    fn is_32on64(&self) -> bool {
        self.is_32on64
    }

    fn page_size(&self) -> usize {
        // SAFETY: sysconf(_SC_PAGE_SIZE) reads a constant.
        let size = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
        if size > 0 { size as usize } else { 4096 }
    }
}

impl auxv_rs::port::RemoteMemory for LiveMemory {
    fn read_vm(&self, dest: &mut [u8], address: u64) -> Result<(), auxv_rs::port::ShortRead> {
        <LiveMemory as RemoteMemory>::read_vm(self, dest, address)
            .map_err(|_| auxv_rs::port::ShortRead)
    }

    fn peek_word(&self, address: u64) -> Result<u64, i32> {
        <LiveMemory as RemoteMemory>::peek_word(self, address)
    }

    fn sizeof_word(&self) -> usize {
        <LiveMemory as RemoteMemory>::sizeof_word(self)
    }
}

impl aoxp_rs::RemoteMemory for LiveMemory {
    fn read_data(&self, dest: &mut [u8], address: u64) -> Result<(), i32> {
        mem_rs::read_data(self, address, dest)
    }

    fn read_string(&self, dest: &mut [u8], address: u64) -> Result<usize, i32> {
        mem_rs::read_string(self, address, dest)
    }

    fn peek_word(&self, address: u64) -> Result<u64, i32> {
        mem_rs::peek_word(self, address)
    }

    fn sizeof_word(&self) -> usize {
        <LiveMemory as RemoteMemory>::sizeof_word(self)
    }

    fn is_32on64_mode(&self) -> bool {
        self.is_32on64
    }
}

/// [`socket_rs::Memory`] over the tracee and its guest name-space.
pub struct SocketMemory<'a> {
    pub pid: i32,
    pub fs: &'a mut GuestFs,
    pub regs: &'a mut dyn syscall_rs::SyscallRegs,
    pub tracee: &'a mut dyn syscall_rs::TraceeState,
    pub arch: reg_rs::Arch,
}

impl SocketMemory<'_> {
    /// The tracee's memory, in the mode its registers tell.
    fn memory(&self) -> LiveMemory {
        LiveMemory::new(self.pid, self.regs.is_32on64_mode())
    }
}

impl socket_rs::Memory for SocketMemory<'_> {
    fn read(&mut self, address: u64, buffer: &mut [u8]) -> Result<(), i32> {
        mem_rs::read_data(&self.memory(), address, buffer)
    }

    fn write(&mut self, address: u64, buffer: &[u8]) -> Result<(), i32> {
        mem_rs::write_data(&self.memory(), address, buffer)
    }

    fn alloc(&mut self, size: usize) -> u64 {
        alloc_on_stack(self.regs, self.tracee, self.arch, size)
    }

    fn translate_path(&mut self, user_path: &str, deref_final: bool) -> Result<String, i32> {
        self.fs
            .translate_path(
                self.pid,
                -100, /* AT_FDCWD */
                user_path.as_bytes(),
                deref_final,
            )
            .map(|path| String::from_utf8_lossy(&path).into_owned())
    }

    fn detranslate_path(&mut self, path: &str) -> Result<Option<String>, i32> {
        let mut path = path.as_bytes().to_vec();
        match self.fs.detranslate_path(self.pid, &mut path, None) {
            Ok(status) if status > 0 => Ok(Some(String::from_utf8_lossy(&path).into_owned())),
            // The C returns -EPERM when the path can't be detranslated.
            Ok(_) => Ok(None),
            Err(errno) => Err(errno),
        }
    }

    fn insort_binding3(&mut self, host_path: &str, guest_path: &str) -> bool {
        self.fs
            .insort_binding3(host_path.as_bytes(), guest_path.as_bytes())
    }
}

/// `alloc_mem(tracee, size)`: a block below the stack pointer, which is
/// lowered (0 on error). The x86_64 ABI's red zone is kept at the enter stage.
pub fn alloc_on_stack(
    regs: &mut dyn syscall_rs::SyscallRegs,
    tracee: &mut dyn syscall_rs::TraceeState,
    arch: reg_rs::Arch,
    size: usize,
) -> u64 {
    let stack_pointer = regs.peek(false, syscall_rs::Reg::StackPointer);
    let original_stack_pointer = regs.peek(true, syscall_rs::Reg::StackPointer);
    let red_zone = if stack_pointer == original_stack_pointer && arch == reg_rs::Arch::X86_64 {
        128
    } else {
        0
    };
    // DBG: remove after the nested run.
    eprintln!(
        "DBGA[{}] alloc size={size} sp={stack_pointer:x} orig={original_stack_pointer:x} enter={} arch={arch:?}",
        std::process::id(),
        tracee.is_enter_stage()
    );
    match mem_rs::alloc_mem(
        stack_pointer,
        original_stack_pointer,
        size as i64,
        red_zone,
        tracee.is_enter_stage(),
    ) {
        Ok(address) => {
            regs.poke(syscall_rs::Reg::StackPointer, address);
            address
        }
        Err(_) => 0,
    }
}
