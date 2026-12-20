//! The sysvipc extension (--sysvipc) in the Rust runtime: the adapter that
//! lends one syscall stage to its handlers, the state the extension keeps
//! between events, and the bridge to the `--shm-helper` sub-process.
//!
//! The C extension works on `Tracee *` (registers, tracee memory, the chain
//! of chained syscalls, the global tracee list); here those are separate
//! borrows of a stage, so [`SysvipcStage`] gathers them. The other tracees the
//! C walks as a global are the configs of [`SysvipcState`], and waking one of
//! them is a [`ChildRequest`] the live loop performs, since its SIGSTOP flag
//! lives on its event state.

use std::collections::HashMap;
use std::rc::Rc;

use chain_rs::Tracee as ChainTracee;
use live_rs::event_context::ChildRequest;
use syscall_rs::{Reg, SyscallRegs, TraceeState};
use sysvipc_rs::shm::{HelperRequest, ShmHost};
use sysvipc_rs::{Config, Event, EventData, ForEach, Handlers, MsqidDs, ShmChain, VipcHost};

/// The sysvipc state of the runtime: the per-tracee configurations (the C's
/// extension list), the shm helper sub-process and the files it synthesizes.
#[derive(Default)]
pub struct SysvipcState {
    /// The configuration of each tracee, by pid.
    pub configs: HashMap<i32, Config>,
    /// The `--shm-helper` process, launched on first use.
    pub helper: ShmHelper,
    /// The synthesized files (`/proc/sysvipc/shm`), kept until the guest
    /// opened them (the C's `create_temp_file(tracee->ctx, ...)`).
    pub temp_files: Vec<path_temp_rs::TempEntry>,
    /// The child lifecycle operations the stages asked for, drained by the
    /// live loop after each event.
    pub requests: Vec<ChildRequest>,
}

impl SysvipcState {
    /// Runs one extension event on the configuration of @pid (the C's
    /// `notify_extensions` for `sysvipc_callback`). Returns the C's status.
    pub fn dispatch(
        &mut self,
        pid: i32,
        regs: &mut dyn SyscallRegs,
        tracee: &mut dyn TraceeState,
        chain: &mut chain_rs::Chain,
        event: Event,
        data: EventData,
    ) -> i32 {
        let Some(mut config) = self.configs.remove(&pid) else {
            return 0;
        };
        let status = {
            let mut stage = SysvipcStage {
                regs,
                tracee,
                chain: ChainTracee::new(0),
                state: self,
                pid,
                current: config.clone(),
                visited_pid: None,
            };
            stage.chain.chain = std::mem::take(chain);
            let status = sysvipc_rs::callback(&mut stage, &mut config, event, data, None).code();
            *chain = std::mem::take(&mut stage.chain.chain);
            status
        };
        self.configs.insert(pid, config);
        status
    }

    /// The GUEST_PATH event of the extension: the synthesized file when
    /// @path is `/proc/sysvipc/shm`, `Ok(None)` otherwise (or when the
    /// extension is not attached). A failed synthesis is the C's -ENOMEM.
    pub fn guest_path(
        &mut self,
        pid: i32,
        regs: &mut dyn SyscallRegs,
        tracee: &mut dyn TraceeState,
        chain: &mut chain_rs::Chain,
        path: &[u8],
    ) -> Result<Option<Vec<u8>>, i32> {
        // The extension only ever answers this exact guest path (the C's
        // strcmp in sysvipc_callback).
        if path != b"/proc/sysvipc/shm" {
            return Ok(None);
        }
        let Some(mut config) = self.configs.remove(&pid) else {
            return Ok(None);
        };
        let new_path = {
            let mut stage = SysvipcStage {
                regs,
                tracee,
                chain: ChainTracee::new(0),
                state: self,
                pid,
                current: config.clone(),
                visited_pid: None,
            };
            stage.chain.chain = std::mem::take(chain);
            let new_path = sysvipc_rs::guest_path(&mut stage, &mut config, path);
            *chain = std::mem::take(&mut stage.chain.chain);
            new_path
        };
        self.configs.insert(pid, config);
        match new_path {
            Some(path) => Ok(Some(path)),
            // sysvipc_proc_handler(): a failed create_temp_file()/fopen() is
            // -ENOMEM, which fails the tracee's syscall.
            None => Err(-12),
        }
    }

    /// The INHERIT_CHILD event of the extension, when @child is attached to
    /// @parent with @clone_flags (the C's `inherit_extensions`).
    pub fn inherit(&mut self, child: i32, parent: i32, clone_flags: u64) {
        if self.configs.contains_key(&child) {
            return;
        }
        let Some(parent_config) = self.configs.get(&parent).cloned() else {
            return;
        };
        let mut child_config = Config {
            ipc_namespace: Rc::clone(&parent_config.ipc_namespace),
            ..Config::default()
        };
        if clone_flags & libc::CLONE_THREAD as u64 != 0 {
            // A thread shares the process state.
            child_config.process = Rc::clone(&parent_config.process);
        } else {
            child_config.process = Rc::new(std::cell::RefCell::new(sysvipc_rs::Process {
                pgid: child,
                ..Default::default()
            }));
            // sysvipc_shm_inherit_process(parent_config->process,
            // child_config->process): the namespace is the parent's (the
            // child's is set to the same reference just above).
            sysvipc_rs::shm::inherit_process(&parent_config, &parent_config, &mut child_config);
        }
        self.configs.insert(child, child_config);
    }

    /// The C's `SysVIpcProcess` destructor: a dying tracee releases its
    /// mappings, and the last mapping of a shared memory completes its
    /// pending IPC_RMID. A thread shares its process state with its process,
    /// so the teardown only happens for its last holder.
    pub fn forget(&mut self, pid: i32) {
        let Some(mut config) = self.configs.remove(&pid) else {
            return;
        };
        // A thread shares its process state with its process: only the last
        // tracee holding it runs the destructor.
        if self
            .configs
            .values()
            .any(|other| Rc::ptr_eq(&other.process, &config.process))
        {
            return;
        }
        let helper = &mut self.helper;
        let mut send = |request: &HelperRequest| helper.send_helper_request(request, &mut []);
        sysvipc_rs::shm::remove_mappings_from_process_with(&mut config, &mut send);
    }
}

/// The `--shm-helper` process, as the C keeps it in the statics of
/// `sysvipc_shm.c`: the pipes to it and the socket path it reported.
#[derive(Default)]
pub struct ShmHelper {
    launched: bool,
    proot2helper: i32,
    helper2proot: i32,
    address: Option<[u8; sysvipc_rs::shm::SHMHELPER_SOCKET_LEN]>,
}

impl ShmHelper {
    /// `sysvipc_shm_helper_addr.sun_path`, once the helper is launched.
    pub fn address(&mut self) -> Option<[u8; sysvipc_rs::shm::SHMHELPER_SOCKET_LEN]> {
        self.address
    }

    /// `sysvipc_shm_send_helper_request(request, response, response_size)`:
    /// launch the helper on first use, write the request, read the answer.
    pub fn send_helper_request(&mut self, request: &HelperRequest, response: &mut [u8]) {
        if !self.launched {
            self.launch();
        }
        if !self.launched {
            return;
        }
        let bytes = crate::shm_helper::encode_request(request);
        write_all(self.proot2helper, &bytes);
        let mut done = 0;
        while done < response.len() {
            let length = read_some(self.helper2proot, &mut response[done..]);
            if length <= 0 {
                break;
            }
            done += length as usize;
        }
    }

    /// The launch of the C: two pipes, a first fork that wires them to the
    /// helper's stdin/stdout, a second fork that detaches it from proot's
    /// waitpid(), then `execl("/proc/self/exe", "proot", "--shm-helper")`.
    fn launch(&mut self) {
        let mut proot2helper = [0i32; 2];
        // SAFETY: the array receives the two descriptors of a pipe we own.
        if unsafe { libc::pipe2(proot2helper.as_mut_ptr(), libc::O_CLOEXEC) } < 0 {
            return;
        }
        let mut helper2proot = [0i32; 2];
        // SAFETY: as above.
        if unsafe { libc::pipe2(helper2proot.as_mut_ptr(), libc::O_CLOEXEC) } < 0 {
            // SAFETY: closing our own descriptors.
            unsafe {
                libc::close(proot2helper[0]);
                libc::close(proot2helper[1]);
            }
            return;
        }

        // SAFETY: fork has no memory contract; the child only makes libc
        // calls and execs or exits, and this process is single-threaded.
        let forked = unsafe { libc::fork() };
        if forked == 0 {
            // The child of the C: wire the pipes, then fork again.
            // SAFETY: our own descriptors; dup2 to 0/1 is what the helper's
            // stdio reads.
            unsafe {
                libc::close(proot2helper[1]);
                libc::close(helper2proot[0]);
                libc::dup2(proot2helper[0], 0);
                libc::dup2(helper2proot[1], 1);
                libc::close(proot2helper[0]);
                libc::close(helper2proot[1]);
                libc::fcntl(0, libc::F_SETFL, 0);
                libc::fcntl(1, libc::F_SETFL, 0);
            }
            // SAFETY: as above, in the child.
            let forked = unsafe { libc::fork() };
            if forked == 0 {
                let exe = c"/proc/self/exe";
                let arg0 = c"proot";
                let arg1 = c"--shm-helper";
                // SAFETY: the strings are NUL-terminated and live until the
                // exec; a failure returns.
                unsafe {
                    libc::execl(
                        exe.as_ptr(),
                        arg0.as_ptr(),
                        arg1.as_ptr(),
                        std::ptr::null::<libc::c_char>(),
                    );
                }
                eprintln!("proot-shm-helper: execl");
                // SAFETY: ends this child of the fork.
                unsafe { libc::_exit(1) };
            }
            if forked < 0 {
                eprintln!("proot-shm-helper: second fork");
            }
            // SAFETY: ends this child of the fork.
            unsafe { libc::_exit(0) };
        } else if forked < 0 {
            eprintln!("proot-shm-helper: first fork");
            // SAFETY: closing our own descriptors.
            unsafe {
                libc::close(proot2helper[0]);
                libc::close(proot2helper[1]);
                libc::close(helper2proot[0]);
                libc::close(helper2proot[1]);
            }
            return;
        }

        // The parent: keep the writing and reading ends.
        // SAFETY: closing our own descriptors.
        unsafe {
            libc::close(proot2helper[0]);
            libc::close(helper2proot[1]);
        }
        let mut address = [0u8; sysvipc_rs::shm::SHMHELPER_SOCKET_LEN];
        let read = read_some(helper2proot[0], &mut address);
        if read != address.len() as isize {
            // SAFETY: closing our own descriptors.
            unsafe {
                libc::close(proot2helper[1]);
                libc::close(helper2proot[0]);
            }
            return;
        }
        self.launched = true;
        self.proot2helper = proot2helper[1];
        self.helper2proot = helper2proot[0];
        self.address = Some(address);
    }
}

/// `write(fd, data, size)` without checking (the C ignores its status).
fn write_all(fd: i32, data: &[u8]) {
    let mut done = 0;
    while done < data.len() {
        // SAFETY: the descriptor is our pipe and the buffer outlives the call.
        let written = unsafe { libc::write(fd, data[done..].as_ptr().cast(), data.len() - done) };
        if written <= 0 {
            return;
        }
        done += written as usize;
    }
}

/// `read(fd, buffer, size)`: the bytes read, or the C's -1/0.
fn read_some(fd: i32, buffer: &mut [u8]) -> isize {
    // SAFETY: the descriptor is our pipe and the buffer outlives the call.
    let read = unsafe { libc::read(fd, buffer.as_mut_ptr().cast(), buffer.len()) };
    if read < 0 { -1 } else { read as isize }
}

/// The C's `Tracee` for one sysvipc callback: one syscall stage and the
/// extension states it reaches.
struct SysvipcStage<'a> {
    /// The registers (`tracee->_regs`).
    regs: &'a mut dyn SyscallRegs,
    /// The tracee fields (`restart_how`, `restore_original_regs*`).
    tracee: &'a mut dyn TraceeState,
    /// The chain view (`tracee->chain`).
    chain: ChainTracee,
    /// The extension state of every tracee.
    state: &'a mut SysvipcState,
    /// `tracee->pid`.
    pid: i32,
    /// A copy of the configuration being handled: its `Rc` fields (process,
    /// namespace) are the live ones.
    current: Config,
    /// The tracee the C's `SYSVIPC_FOREACH_TRACEE` last visited.
    visited_pid: Option<i32>,
}

impl SysvipcStage<'_> {
    /// The ipc namespace of the configuration being handled.
    fn namespace(&self) -> Rc<std::cell::RefCell<sysvipc_rs::Namespace>> {
        Rc::clone(&self.current.ipc_namespace)
    }

    /// `sysvipc_wake_tracee()` on another tracee: its config is taken out of
    /// the map so the host (this stage) can be borrowed too.
    fn wake(&mut self, pid: i32, status: i64) {
        let Some(mut config) = self.state.configs.remove(&pid) else {
            return;
        };
        sysvipc_rs::wake_tracee(self, &mut config, status);
        self.state.configs.insert(pid, config);
    }
}

/// `SYSARG_<n>`: 0 is the result, 1..6 the arguments.
fn sysarg_reg(arg: u32) -> Option<Reg> {
    match arg {
        0 => Some(Reg::Result),
        1 => Some(Reg::Arg1),
        2 => Some(Reg::Arg2),
        3 => Some(Reg::Arg3),
        4 => Some(Reg::Arg4),
        5 => Some(Reg::Arg5),
        6 => Some(Reg::Arg6),
        _ => None,
    }
}

impl VipcHost for SysvipcStage<'_> {
    fn peek_reg(&mut self, arg: u32) -> u64 {
        match sysarg_reg(arg) {
            Some(reg) => self.regs.peek(false, reg),
            None => 0,
        }
    }

    fn poke_reg(&mut self, arg: u32, value: u64) {
        if let Some(reg) = sysarg_reg(arg) {
            self.regs.poke(reg, value);
        }
    }

    fn get_sysnum(&mut self) -> i32 {
        self.regs.current_sysnum()
    }

    fn set_sysnum(&mut self, sysnum: i32) {
        self.regs.set_sysnum(sysnum);
    }

    fn pid(&mut self) -> i32 {
        self.pid
    }

    fn read_data(&mut self, dest: &mut [u8], src: u64) -> Result<(), i32> {
        let memory = crate::tracee_mem::LiveMemory::new(self.pid, self.regs.is_32on64_mode());
        mem_rs::read_data(&memory, src, dest)
    }

    fn write_data(&mut self, dest: u64, src: &[u8]) -> Result<(), i32> {
        let memory = crate::tracee_mem::LiveMemory::new(self.pid, self.regs.is_32on64_mode());
        mem_rs::write_data(&memory, dest, src)
    }

    fn now(&mut self) -> i64 {
        // SAFETY: time(NULL) just reads the clock.
        unsafe { libc::time(std::ptr::null_mut()) as i64 }
    }

    fn restart_with_syscall(&mut self) {
        self.tracee.set_restart_how(libc::PTRACE_SYSCALL as i32);
    }

    fn restart_syscall_after_seccomp(&mut self) {
        crate::ashmem_ctx::restart_syscall_after_seccomp(self.regs, self.tracee);
    }

    fn set_result_after_seccomp(&mut self, status: i64) {
        self.regs.poke(Reg::Result, status as u64);
        let _ = self.regs.push_specific(false);
    }

    fn chain_state(&mut self) -> &mut ChainTracee {
        &mut self.chain
    }

    fn for_each_tracee(&mut self, f: &mut dyn FnMut(i32, &mut Config) -> ForEach) {
        // The C walks its global tracee list; every tracee carrying the
        // extension has its configuration here (the current one is handled
        // by its caller, out of the map).
        let pids: Vec<i32> = self.state.configs.keys().copied().collect();
        for pid in pids {
            self.visited_pid = Some(pid);
            let answer = match self.state.configs.get_mut(&pid) {
                Some(config) => f(pid, config),
                None => continue,
            };
            match answer {
                ForEach::Continue => {}
                ForEach::Stop => return,
                ForEach::Wake(status) => self.wake(pid, status),
                ForEach::WakeAndStop(status) => {
                    self.wake(pid, status);
                    return;
                }
            }
        }
    }

    fn msqid_ds_bytes(&self, stats: &MsqidDs) -> Vec<u8> {
        msqid_ds_bytes(stats)
    }

    fn create_temp_file(&mut self, template: &str) -> Option<Vec<u8>> {
        use std::os::unix::ffi::OsStrExt;
        let entry = path_temp_rs::create_temp_file(template).ok()?;
        let path = entry.path().as_os_str().as_bytes().to_vec();
        // The guest opens the file after this returns: keep it alive with
        // the runtime, as the C's talloc context does.
        self.state.temp_files.push(entry);
        Some(path)
    }

    fn write_file(&mut self, path: &[u8], content: &[u8]) -> bool {
        use std::os::unix::ffi::OsStrExt;
        std::fs::write(std::ffi::OsStr::from_bytes(path), content).is_ok()
    }

    fn page_size(&mut self) -> u64 {
        // SAFETY: sysconf(_SC_PAGESIZE) reads a constant.
        let size = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
        if size > 0 { size as u64 } else { 4096 }
    }

    fn sizeof_word(&mut self) -> usize {
        self.regs.sizeof_word()
    }

    fn stop_tracee(&mut self) {
        // The tracee the C's wake just visited: the live loop performs the
        // SIGSTOP and sets its sigstop flag.
        // INFALLIBLE: the crate calls stop_tracee only from wake_tracee, which
        // for_each_tracee runs for the tracee it just visited.
        let pid = self.visited_pid.expect("stop_tracee after for_each_tracee");
        self.state.requests.push(ChildRequest::StopTracee { pid });
    }
}

impl Handlers for SysvipcStage<'_> {
    fn msgget(&mut self, config: &mut Config) -> i32 {
        sysvipc_rs::msg::msgget(self, config)
    }
    fn msgsnd(&mut self, config: &mut Config) -> i32 {
        sysvipc_rs::msg::msgsnd(self, config)
    }
    fn msgrcv(&mut self, config: &mut Config) -> i32 {
        sysvipc_rs::msg::msgrcv(self, config)
    }
    fn msgctl(&mut self, config: &mut Config) -> i32 {
        sysvipc_rs::msg::msgctl(self, config)
    }
    fn semget(&mut self, config: &mut Config) -> i32 {
        sysvipc_rs::sem::semget(self, config)
    }
    fn semop(&mut self, config: &mut Config) -> i32 {
        sysvipc_rs::sem::semop(self, config)
    }
    fn semctl(&mut self, config: &mut Config) -> i32 {
        sysvipc_rs::sem::semctl(self, config)
    }
    fn shmget(&mut self, config: &mut Config) -> i32 {
        sysvipc_rs::shm::shmget(self, config)
    }
    fn shmat(&mut self, config: &mut Config) -> i32 {
        sysvipc_rs::shm::shmat(self, config)
    }
    fn shmdt(&mut self, config: &mut Config) -> i32 {
        sysvipc_rs::shm::shmdt(self, config)
    }
    fn shmctl(&mut self, config: &mut Config) -> i32 {
        sysvipc_rs::shm::shmctl(self, config)
    }
}

impl ShmChain for SysvipcStage<'_> {
    fn shmat_chain(&mut self, config: &mut Config) -> i32 {
        sysvipc_rs::shm::shmat_chain(self, config)
    }
    fn msgrcv_retry(&mut self, config: &mut Config) -> i32 {
        sysvipc_rs::msg::msgrcv_retry(self, config)
    }
    fn semop_timedout(&mut self, config: &mut Config) {
        sysvipc_rs::sem::semop_timedout(config)
    }
    fn shm_remove_mappings_from_process(&mut self, config: &mut Config) {
        sysvipc_rs::shm::remove_mappings_from_process(self, config)
    }
    fn shm_inherit_process(&mut self, parent: &Config, child: &mut Config) {
        sysvipc_rs::shm::inherit_process(parent, parent, child)
    }
    fn child_is_thread(&self) -> bool {
        // INHERIT_CHILD is handled by SysvipcState::inherit(), which has the
        // clone flags; this adapter never runs it.
        false
    }
}

impl ShmHost for SysvipcStage<'_> {
    fn send_helper_request(&mut self, request: &HelperRequest, response: &mut [u8]) {
        self.state.helper.send_helper_request(request, response);
    }

    fn helper_address(&mut self) -> Option<[u8; sysvipc_rs::shm::SHMHELPER_SOCKET_LEN]> {
        self.state.helper.address()
    }

    fn mmap2_is_avoided(&mut self) -> bool {
        // detranslate_sysnum(get_abi(tracee), PR_mmap2) == SYSCALL_AVOIDER:
        // the C picks mmap2 only when the ABI has it.
        let mmap2 = sysnum_rs::port::detranslate_sysnum(
            self.regs.abi() as i32,
            sysnum_rs::sysnum::Sysnum::mmap2 as i32,
        );
        mmap2 as i64 == syscall_rs::SYSCALL_AVOIDER
    }

    fn is_32on64_mode(&mut self) -> bool {
        self.regs.is_32on64_mode()
    }

    fn stack_pointer(&mut self) -> u64 {
        self.regs.peek(false, Reg::StackPointer)
    }

    fn register_chained_syscall(&mut self, sysnum: sysnum_rs::sysnum::Sysnum, sysargs: [u64; 6]) {
        crate::chain_bridge::register_chained_syscall(
            &mut self.chain.chain,
            sysnum as i32,
            sysargs,
        );
    }

    fn force_chain_final_result(&mut self, result: u64) {
        crate::chain_bridge::force_chain_final_result(&mut self.chain.chain, result);
    }

    fn close_fd(&mut self, fd: i32) {
        // The C helper closes a descriptor; the crate does not ask for it
        // today.
        // SAFETY: closing a descriptor has no memory contract.
        unsafe {
            libc::close(fd);
        }
    }

    fn free_mapping(&mut self, mapping: usize) {
        let config = self.current.clone();
        // The C's talloc destructor also unlinks the mapping from its
        // process's list.
        config
            .process
            .borrow_mut()
            .mapped_shms
            .retain(|&m| m != mapping);
        sysvipc_rs::shm::memmap_destructor(self, mapping, &config);
    }

    fn wake_pending_shmat(&mut self) {
        sysvipc_rs::wake_pending_shmat(self)
    }

    fn mapping_process(&mut self, mapping: usize) -> i32 {
        let namespace = self.namespace();
        namespace.borrow().mappings[mapping].process
    }

    fn set_mapping(&mut self, mapping: usize, addr: u64, size: usize) {
        let namespace = self.namespace();
        let mut namespace = namespace.borrow_mut();
        namespace.mappings[mapping].addr = addr;
        namespace.mappings[mapping].size = size;
    }

    fn find_pending_mapping(&mut self, process: i32, shm_index: usize) -> Option<usize> {
        // The C searches the process's own list for a mapping that is still
        // waiting for its mmap: `size == 0` and this shm index.
        let namespace_rc = self.namespace();
        let mut processes: Vec<Rc<std::cell::RefCell<sysvipc_rs::Process>>> = self
            .state
            .configs
            .values()
            .map(|config| Rc::clone(&config.process))
            .collect();
        processes.push(Rc::clone(&self.current.process));
        for process_state in processes {
            let borrowed = process_state.borrow();
            if borrowed.pgid != process {
                continue;
            }
            for &mapping in &borrowed.mapped_shms {
                let namespace = namespace_rc.borrow();
                if mapping < namespace.mappings.len()
                    && namespace.mappings[mapping].shm_index == shm_index
                    && namespace.mappings[mapping].size == 0
                {
                    return Some(mapping);
                }
            }
        }
        None
    }
}

/// `sizeof(struct msqid_ds)` on 64-bit Linux: the kernel's `msqid64_ds`
/// layout, which glibc, musl and bionic expose.
pub const MSQID_DS_SIZE: usize = 120;

/// `struct msqid_ds` to the bytes the tracee's buffer receives. The offsets
/// are the kernel's `msqid64_ds` (checked against `libc::msqid_ds` by the
/// tests), the C writes the whole struct.
pub fn msqid_ds_bytes(stats: &MsqidDs) -> Vec<u8> {
    let mut bytes = vec![0u8; MSQID_DS_SIZE];
    let mut put =
        |offset: usize, value: &[u8]| bytes[offset..offset + value.len()].copy_from_slice(value);
    put(20, &stats.msg_perm_mode.to_ne_bytes()); // msg_perm.mode
    put(48, &stats.msg_stime.to_ne_bytes());
    put(56, &stats.msg_rtime.to_ne_bytes());
    put(64, &stats.msg_ctime.to_ne_bytes());
    put(72, &stats.msg_cbytes.to_ne_bytes()); // __msg_cbytes
    put(80, &stats.msg_qnum.to_ne_bytes());
    put(88, &stats.msg_qbytes.to_ne_bytes());
    put(96, &stats.msg_lspid.to_ne_bytes());
    put(100, &stats.msg_lrpid.to_ne_bytes());
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The offsets of msqid_ds_bytes are the host's struct msqid_ds (the C
    /// writes that struct whole).
    #[cfg(not(target_os = "android"))]
    #[test]
    fn the_msqid_ds_layout_is_the_host_one() {
        use std::mem::offset_of;
        assert_eq!(MSQID_DS_SIZE, std::mem::size_of::<libc::msqid_ds>());
        let stats = MsqidDs {
            msg_perm_mode: 0o640,
            msg_stime: 1,
            msg_rtime: 2,
            msg_ctime: 3,
            msg_cbytes: 4,
            msg_qnum: 5,
            msg_qbytes: 6,
            msg_lspid: 7,
            msg_lrpid: 8,
        };
        let bytes = msqid_ds_bytes(&stats);
        // SAFETY: an all-zero msqid_ds is a valid value.
        let mut ds: libc::msqid_ds = unsafe { std::mem::zeroed() };
        ds.msg_perm.mode = stats.msg_perm_mode as _;
        ds.msg_stime = stats.msg_stime as _;
        ds.msg_rtime = stats.msg_rtime as _;
        ds.msg_ctime = stats.msg_ctime as _;
        ds.__msg_cbytes = stats.msg_cbytes as _;
        ds.msg_qnum = stats.msg_qnum as _;
        ds.msg_qbytes = stats.msg_qbytes as _;
        ds.msg_lspid = stats.msg_lspid;
        ds.msg_lrpid = stats.msg_lrpid;
        // SAFETY: the struct is plain data, fully initialized.
        let expected = unsafe {
            std::slice::from_raw_parts(
                &ds as *const libc::msqid_ds as *const u8,
                std::mem::size_of::<libc::msqid_ds>(),
            )
        };
        assert_eq!(bytes, expected);
        // The offsets the writer uses, spelled out once.
        assert_eq!(
            offset_of!(libc::msqid_ds, msg_perm) + offset_of!(libc::ipc_perm, mode),
            20
        );
        assert_eq!(offset_of!(libc::msqid_ds, msg_stime), 48);
        assert_eq!(offset_of!(libc::msqid_ds, __msg_cbytes), 72);
        assert_eq!(offset_of!(libc::msqid_ds, msg_qnum), 80);
        assert_eq!(offset_of!(libc::msqid_ds, msg_lspid), 96);
        assert_eq!(offset_of!(libc::msqid_ds, msg_lrpid), 100);
    }

    #[test]
    fn the_inherit_shares_a_threads_process_and_copies_a_processes() {
        let mut state = SysvipcState::default();
        let parent = Config {
            process: Rc::new(std::cell::RefCell::new(sysvipc_rs::Process {
                pgid: 10,
                mapped_shms: Vec::new(),
            })),
            ..Config::default()
        };
        state.configs.insert(10, parent);

        state.inherit(11, 10, libc::CLONE_THREAD as u64);
        let child = &state.configs[&11];
        assert!(Rc::ptr_eq(&child.process, &state.configs[&10].process));
        assert!(Rc::ptr_eq(
            &child.ipc_namespace,
            &state.configs[&10].ipc_namespace
        ));

        state.inherit(12, 10, libc::SIGCHLD as u64);
        let child = &state.configs[&12];
        assert!(!Rc::ptr_eq(&child.process, &state.configs[&10].process));
        assert_eq!(child.process.borrow().pgid, 12);
    }

    /// The C's process destructor: a dying tracee releases its mappings (so
    /// a shm's attached count can drop), and a thread only releases the
    /// process state with its last holder.
    #[test]
    fn a_freed_tracee_releases_its_shm_mappings() {
        let mut state = SysvipcState::default();
        let namespace = Rc::new(std::cell::RefCell::new(sysvipc_rs::Namespace::default()));
        {
            let mut namespace = namespace.borrow_mut();
            namespace.shms.push(sysvipc_rs::SharedMem {
                valid: true,
                fd: -1,
                mappings: vec![0, 1],
                ..sysvipc_rs::SharedMem::default()
            });
            namespace.mappings.push(sysvipc_rs::SharedMemMap {
                shm_index: 0,
                process: 10,
                ..sysvipc_rs::SharedMemMap::default()
            });
            namespace.mappings.push(sysvipc_rs::SharedMemMap {
                shm_index: 0,
                process: 11,
                ..sysvipc_rs::SharedMemMap::default()
            });
        }
        let process = Rc::new(std::cell::RefCell::new(sysvipc_rs::Process {
            pgid: 10,
            mapped_shms: vec![0, 1],
        }));
        state.configs.insert(
            10,
            Config {
                ipc_namespace: Rc::clone(&namespace),
                process: Rc::clone(&process),
                ..Config::default()
            },
        );
        // A thread of it shares the process state.
        state.configs.insert(
            11,
            Config {
                ipc_namespace: Rc::clone(&namespace),
                process: Rc::clone(&process),
                ..Config::default()
            },
        );

        // The thread goes: the process state (and its mappings) stay.
        state.forget(11);
        assert_eq!(namespace.borrow().shms[0].mappings.len(), 2);
        assert_eq!(process.borrow().mapped_shms, vec![0, 1]);

        // The last holder goes: every mapping is unlinked.
        state.forget(10);
        assert!(namespace.borrow().shms[0].mappings.is_empty());
        assert!(process.borrow().mapped_shms.is_empty());
        assert!(state.configs.is_empty());
    }
}
