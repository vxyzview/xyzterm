//! A fake tracee and host for the sysvipc tests.

use crate::{Config, ForEach, Handlers, MsqidDs, ShmChain, VipcHost};

pub use crate::shm::ShmHost;

pub struct FakeHost {
    pub sysnum: i32,
    pub registers: std::collections::HashMap<u32, u64>,
    pub poked: Vec<(u32, u64)>,
    pub pid: i32,
    pub now: i64,
    pub restarted: u32,
    pub seccomp_restarted: u32,
    pub seccomp_result: Option<i64>,
    pub read_memory: Vec<u8>,
    pub read_base: u64,
    pub written: Vec<(u64, Vec<u8>)>,
    pub handler_calls: Vec<&'static str>,
    pub handler_status: i32,
    pub tracee: chain_rs::Tracee,
    pub temp_files: Vec<(String, String)>,
    pub page_size: u64,
    pub word_size: usize,
    pub stopped: u32,
    pub child_is_thread: bool,
    pub removed_mappings: u32,
    pub inherited: u32,
    pub semop_timedout: u32,
    pub msgrcv_retry: i32,
    pub shmat_chain_result: i32,
    pub chained: Vec<(i32, [u64; 6])>,
    pub forced_result: Option<u64>,
    pub helper_requests: Vec<crate::shm::HelperRequest>,
    pub helper_responses: Vec<u8>,
    pub helper_address: Option<[u8; crate::shm::SHMHELPER_SOCKET_LEN]>,
    pub mmap2_avoided: bool,
    pub freed: Vec<usize>,
    pub woken: u32,
    pub semop_waits: bool,
}

pub fn fake_host() -> FakeHost {
    FakeHost {
        sysnum: 0,
        registers: std::collections::HashMap::new(),
        poked: Vec::new(),
        pid: 42,
        now: 0,
        restarted: 0,
        seccomp_restarted: 0,
        seccomp_result: None,
        read_memory: Vec::new(),
        read_base: 0,
        written: Vec::new(),
        handler_calls: Vec::new(),
        handler_status: 0,
        tracee: chain_rs::Tracee::new(0),
        temp_files: Vec::new(),
        page_size: 4096,
        word_size: 8,
        stopped: 0,
        child_is_thread: false,
        removed_mappings: 0,
        inherited: 0,
        semop_timedout: 0,
        msgrcv_retry: 0,
        shmat_chain_result: 0,
        chained: Vec::new(),
        forced_result: None,
        helper_requests: Vec::new(),
        helper_responses: Vec::new(),
        helper_address: None,
        mmap2_avoided: false,
        freed: Vec::new(),
        woken: 0,
        semop_waits: false,
    }
}

impl VipcHost for FakeHost {
    fn peek_reg(&mut self, arg: u32) -> u64 {
        *self.registers.get(&arg).unwrap_or(&0)
    }
    fn poke_reg(&mut self, arg: u32, value: u64) {
        self.poked.push((arg, value));
        self.registers.insert(arg, value);
    }
    fn get_sysnum(&mut self) -> i32 {
        self.sysnum
    }
    fn set_sysnum(&mut self, sysnum: i32) {
        self.sysnum = sysnum;
    }
    fn pid(&mut self) -> i32 {
        self.pid
    }
    fn read_data(&mut self, dest: &mut [u8], src: u64) -> Result<(), i32> {
        // The memory is served at its base address, as a contiguous image.
        let at = src.saturating_sub(self.read_base) as usize;
        for (i, byte) in dest.iter_mut().enumerate() {
            *byte = *self.read_memory.get(at + i).unwrap_or(&0);
        }
        Ok(())
    }
    fn write_data(&mut self, dest: u64, src: &[u8]) -> Result<(), i32> {
        self.written.push((dest, src.to_vec()));
        Ok(())
    }
    fn now(&mut self) -> i64 {
        self.now
    }
    fn restart_with_syscall(&mut self) {
        self.restarted += 1;
    }
    fn restart_syscall_after_seccomp(&mut self) {
        self.seccomp_restarted += 1;
    }
    fn set_result_after_seccomp(&mut self, status: i64) {
        self.seccomp_result = Some(status);
    }
    fn chain_state(&mut self) -> &mut chain_rs::Tracee {
        &mut self.tracee
    }
    fn for_each_tracee(&mut self, _f: &mut dyn FnMut(i32, &mut Config) -> ForEach) {}
    fn msqid_ds_bytes(&self, _stats: &MsqidDs) -> Vec<u8> {
        vec![0; 120]
    }
    fn create_temp_file(&mut self, template: &str) -> Option<Vec<u8>> {
        Some(format!("/tmp/{}.1", template).into_bytes())
    }
    fn write_file(&mut self, _path: &[u8], content: &[u8]) -> bool {
        self.temp_files.push((
            "prootseq".to_string(),
            String::from_utf8_lossy(content).into_owned(),
        ));
        true
    }
    fn page_size(&mut self) -> u64 {
        self.page_size
    }
    fn sizeof_word(&mut self) -> usize {
        self.word_size
    }
    fn stop_tracee(&mut self) {
        self.stopped += 1;
    }
}

impl Handlers for FakeHost {
    fn msgget(&mut self, _config: &mut Config) -> i32 {
        self.handler_calls.push("msgget");
        self.handler_status
    }
    fn msgsnd(&mut self, _config: &mut Config) -> i32 {
        self.handler_calls.push("msgsnd");
        self.handler_status
    }
    fn msgrcv(&mut self, _config: &mut Config) -> i32 {
        self.handler_calls.push("msgrcv");
        self.handler_status
    }
    fn msgctl(&mut self, _config: &mut Config) -> i32 {
        self.handler_calls.push("msgctl");
        self.handler_status
    }
    fn semget(&mut self, _config: &mut Config) -> i32 {
        self.handler_calls.push("semget");
        self.handler_status
    }
    fn semop(&mut self, config: &mut Config) -> i32 {
        self.handler_calls.push("semop");
        if self.semop_waits {
            config.wait_reason = crate::WaitReason::Semop;
        }
        self.handler_status
    }
    fn semctl(&mut self, _config: &mut Config) -> i32 {
        self.handler_calls.push("semctl");
        self.handler_status
    }
    fn shmget(&mut self, _config: &mut Config) -> i32 {
        self.handler_calls.push("shmget");
        self.handler_status
    }
    fn shmat(&mut self, _config: &mut Config) -> i32 {
        self.handler_calls.push("shmat");
        self.handler_status
    }
    fn shmdt(&mut self, _config: &mut Config) -> i32 {
        self.handler_calls.push("shmdt");
        self.handler_status
    }
    fn shmctl(&mut self, _config: &mut Config) -> i32 {
        self.handler_calls.push("shmctl");
        self.handler_status
    }
}

impl ShmChain for FakeHost {
    fn shmat_chain(&mut self, _config: &mut Config) -> i32 {
        self.shmat_chain_result
    }
    fn msgrcv_retry(&mut self, _config: &mut Config) -> i32 {
        self.msgrcv_retry
    }
    fn semop_timedout(&mut self, config: &mut Config) {
        self.semop_timedout += 1;
        config.wait_reason = crate::WaitReason::NotWaiting;
    }
    fn shm_remove_mappings_from_process(&mut self, config: &mut Config) {
        self.removed_mappings += config.process.borrow().mapped_shms.len() as u32;
        config.process.borrow_mut().mapped_shms.clear();
    }
    fn shm_inherit_process(&mut self, _parent: &Config, _child: &mut Config) {
        self.inherited += 1;
    }
    fn child_is_thread(&self) -> bool {
        self.child_is_thread
    }
}

impl crate::shm::ShmHost for FakeHost {
    fn send_helper_request(&mut self, request: &crate::shm::HelperRequest, response: &mut [u8]) {
        self.helper_requests.push(*request);
        let len = response.len().min(self.helper_responses.len());
        response[..len].copy_from_slice(&self.helper_responses[..len]);
    }
    fn helper_address(&mut self) -> Option<[u8; crate::shm::SHMHELPER_SOCKET_LEN]> {
        self.helper_address
    }
    fn stack_pointer(&mut self) -> u64 {
        0x100000
    }
    fn mmap2_is_avoided(&mut self) -> bool {
        self.mmap2_avoided
    }
    fn is_32on64_mode(&mut self) -> bool {
        false
    }
    fn register_chained_syscall(&mut self, sysnum: sysnum_rs::sysnum::Sysnum, sysargs: [u64; 6]) {
        self.chained.push((sysnum as i32, sysargs));
    }
    fn force_chain_final_result(&mut self, result: u64) {
        self.forced_result = Some(result);
    }
    fn close_fd(&mut self, _fd: i32) {}
    fn free_mapping(&mut self, mapping: usize) {
        self.freed.push(mapping);
    }
    fn wake_pending_shmat(&mut self) {
        self.woken += 1;
    }
    fn mapping_process(&mut self, _mapping: usize) -> i32 {
        self.pid
    }
    fn set_mapping(&mut self, _mapping: usize, _addr: u64, _size: usize) {}
    fn find_pending_mapping(&mut self, _process: i32, _shm_index: usize) -> Option<usize> {
        Some(0)
    }
}
