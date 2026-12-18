//! Tests of the enter stage skeleton.

use syscall_enter_rs::{forgets_closed_fd_paths, translate_syscall_enter, EnterEvent, EnterHost};
use syscall_rs::{Reg, SyscallRegs};

/// The registers of a fake tracee, the CURRENT bank only.
#[derive(Default)]
struct Regs {
    values: [u64; 10],
    pokes: Vec<(Reg, u64)>,
    sysnum: Option<i32>,
}

impl SyscallRegs for Regs {
    fn peek(&self, _original: bool, reg: Reg) -> u64 {
        self.values[syscall_enter_rs::reg_index(reg)]
    }

    fn poke(&mut self, reg: Reg, value: u64) {
        self.pokes.push((reg, value));
        self.values[syscall_enter_rs::reg_index(reg)] = value;
    }

    fn peek_modified(&self, reg: Reg) -> u64 {
        self.values[syscall_enter_rs::reg_index(reg)]
    }

    fn set_restore_flags(&mut self, _original: bool, _after_seccomp: bool) {}

    fn is_32on64_mode(&self) -> bool {
        false
    }
    fn abi(&self) -> abi_rs::Abi {
        abi_rs::Abi::Default
    }
    fn update_is_aarch32(&mut self) {}

    fn save_current(&mut self, _original: bool) {}

    fn mark_changed(&mut self) {
        // The fake has no push flag: nothing to mark.
    }

    fn set_sysnum(&mut self, sysnum: i32) {
        self.sysnum = Some(sysnum);
    }

    fn original_sysnum(&self) -> i32 {
        0
    }

    fn current_sysnum(&self) -> i32 {
        self.sysnum.unwrap_or_else(|| self.original_sysnum())
    }

    fn push_specific(&mut self, _override_sysnum: bool) -> Result<(), i32> {
        Ok(())
    }
}

#[derive(Default)]
struct Host {
    regs: Regs,
    sysnum: i32,
    events: Vec<(EnterEvent, i32)>,
    forgotten: Vec<i32>,
    sysexit: usize,
    specific: Option<i32>,
    kept: Vec<(Vec<u8>, Vec<u8>)>,
    keep_result: i32,
    /// The path arguments the C reads, by register.
    paths: Vec<(Reg, Vec<u8>)>,
    /// The host path each translation was given, with its dir_fd and whether
    /// the final component was followed.
    translations: Vec<(i32, Vec<u8>, bool)>,
    /// The paths written back, by register.
    written: Vec<(Reg, Vec<u8>)>,
    /// Whether the guest made a bind mount.
    bind_mount_emulated: bool,
    /// The mode `lstat()` answers for any path (`None`: -ENOENT).
    stat_mode: Option<u32>,
    /// The guest path `detranslate_path()` answers with (`None`: the same path).
    detranslated: Option<Vec<u8>>,
    /// The cwd `set_cwd()` was given.
    cwd: Option<Vec<u8>>,
    /// The words in the tracee's memory, for `peek_word()`.
    words: Vec<(u64, u64)>,
    /// The `port_id` `fake_netlink_socket()` answers, if any.
    netlink_port: Option<u32>,
    /// What `write_fake_netlink_sockname()` answers.
    sockname_result: i32,
    /// The stripped namespace flags noted, `(newns, newnet)`.
    namespaces: Vec<(bool, bool)>,
    /// The descriptors closed, for `forget_auxv_fd()`.
    closed_auxv_fds: Vec<i32>,
}

impl SyscallRegs for Host {
    fn peek(&self, original: bool, reg: Reg) -> u64 {
        self.regs.peek(original, reg)
    }
    fn poke(&mut self, reg: Reg, value: u64) {
        self.regs.poke(reg, value)
    }
    fn peek_modified(&self, reg: Reg) -> u64 {
        self.regs.peek_modified(reg)
    }
    fn set_restore_flags(&mut self, original: bool, after_seccomp: bool) {
        self.regs.set_restore_flags(original, after_seccomp)
    }
    fn is_32on64_mode(&self) -> bool {
        false
    }
    fn abi(&self) -> abi_rs::Abi {
        abi_rs::Abi::Default
    }
    fn update_is_aarch32(&mut self) {}
    fn save_current(&mut self, original: bool) {
        self.regs.save_current(original)
    }
    fn mark_changed(&mut self) {
        self.regs.mark_changed()
    }
    fn set_sysnum(&mut self, sysnum: i32) {
        self.regs.set_sysnum(sysnum)
    }
    fn original_sysnum(&self) -> i32 {
        self.regs.original_sysnum()
    }
    fn current_sysnum(&self) -> i32 {
        self.regs.current_sysnum()
    }
    fn push_specific(&mut self, override_sysnum: bool) -> Result<(), i32> {
        self.regs.push_specific(override_sysnum)
    }
}

impl EnterHost for Host {
    fn syscall_number(&self) -> i32 {
        self.sysnum
    }

    fn pid(&self) -> i32 {
        42
    }

    fn forget_closed_fd_paths(&mut self, pid: i32) {
        self.forgotten.push(pid);
    }

    fn notify_extensions(&mut self, event: EnterEvent, status: i32) -> i32 {
        self.events.push((event, status));
        0
    }

    fn get_sysarg_path(&mut self, reg: Reg) -> Result<Vec<u8>, i32> {
        self.paths
            .iter()
            .find(|(path_reg, _)| *path_reg == reg)
            .map(|(_, path)| path.clone())
            .ok_or(-14)
    }

    fn set_sysarg_path(&mut self, path: &[u8], reg: Reg) -> Result<(), i32> {
        self.written.push((reg, path.to_vec()));
        Ok(())
    }

    fn translate_path(
        &mut self,
        dir_fd: i32,
        path: &[u8],
        deref_final: bool,
    ) -> Result<Vec<u8>, i32> {
        self.translations.push((dir_fd, path.to_vec(), deref_final));
        let mut translated = b"/host/".to_vec();
        translated.extend_from_slice(path);
        Ok(translated)
    }

    fn keep_bound_file(&mut self, host_path: &[u8], guest_path: &[u8]) -> i32 {
        self.kept.push((host_path.to_vec(), guest_path.to_vec()));
        self.keep_result
    }

    fn translate_path_guest(
        &mut self,
        dir_fd: i32,
        path: &[u8],
        deref_final: bool,
    ) -> Result<(Vec<u8>, Vec<u8>), i32> {
        self.translations.push((dir_fd, path.to_vec(), deref_final));
        Ok((
            [b"/host/".as_slice(), path].concat(),
            [b"/guest/".as_slice(), path].concat(),
        ))
    }

    fn bind_mount_emulated(&self) -> bool {
        self.bind_mount_emulated
    }

    fn handle_specific(&mut self, _sysnum: i32) -> Option<i32> {
        self.specific
    }

    fn request_sysexit(&mut self) {
        self.sysexit += 1;
    }

    fn translate_open_path(
        &mut self,
        dir_fd: i32,
        path: &[u8],
        reg: Reg,
        flags: u64,
        _remember: bool,
    ) -> i32 {
        self.translations.push((dir_fd, path.to_vec(), flags != 0));
        let mut translated = b"/host/".to_vec();
        translated.extend_from_slice(path);
        match self.set_sysarg_path(&translated, reg) {
            Ok(()) => 0,
            Err(status) => status,
        }
    }

    fn lstat_mode(&mut self, _path: &[u8]) -> Result<u32, i32> {
        self.stat_mode.ok_or(-2)
    }

    fn detranslate_path(&mut self, path: &[u8]) -> Result<Vec<u8>, i32> {
        Ok(self.detranslated.clone().unwrap_or_else(|| path.to_vec()))
    }

    fn set_cwd(&mut self, path: &[u8]) {
        self.cwd = Some(path.to_vec());
    }

    fn peek_word(&mut self, address: u64) -> Result<u64, i32> {
        self.words
            .iter()
            .find(|(at, _)| *at == address)
            .map(|(_, word)| *word)
            .ok_or(-14)
    }

    fn fake_netlink_socket(&mut self, _fd: i32) -> Option<u32> {
        self.netlink_port
    }

    fn note_clone_namespaces(&mut self, newns: bool, newnet: bool) {
        self.namespaces.push((newns, newnet));
    }

    fn forget_auxv_fd(&mut self, fd: i32) {
        self.closed_auxv_fds.push(fd);
    }

    fn write_fake_netlink_sockname(
        &mut self,
        address: u64,
        size_address: u64,
        port_id: u32,
    ) -> i32 {
        self.translations.push((
            address as i32,
            size_address.to_ne_bytes().to_vec(),
            port_id != 0,
        ));
        self.sockname_result
    }
}

/// The C number of a `PR_<name>`.
fn pr(name: &str) -> i32 {
    sysnum_rs::sysnum::ALL
        .iter()
        .position(|variant| variant.name() == name)
        .unwrap() as i32
}

#[test]
fn only_the_open_like_calls_forget_closed_fd_paths() {
    for name in [
        "creat",
        "open",
        "open_tree",
        "open_tree_attr",
        "openat",
        "openat2",
    ] {
        assert!(forgets_closed_fd_paths(pr(name)), "{name}");
    }
    assert!(!forgets_closed_fd_paths(pr("close")));
    assert!(!forgets_closed_fd_paths(pr("unlink")));
    // A number that is no Sysnum.
    assert!(!forgets_closed_fd_paths(-12345));
}

#[test]
fn the_open_like_calls_forget_the_closed_descriptors() {
    let mut host = Host {
        sysnum: pr("openat"),
        ..Host::default()
    };
    host.regs.values[syscall_enter_rs::reg_index(Reg::Arg2)] = 0x1000;
    host.paths = vec![(Reg::Arg2, b"file".to_vec())];

    assert_eq!(translate_syscall_enter(&mut host), 0);
    assert_eq!(host.forgotten, [42]);

    // Others don't.
    host.sysnum = pr("unlink");
    host.forgotten.clear();
    host.paths = vec![(Reg::Arg1, b"file".to_vec())];
    assert_eq!(translate_syscall_enter(&mut host), 0);
    assert!(host.forgotten.is_empty());
}

#[test]
fn the_enter_events_wrap_the_translation() {
    let mut host = Host::default();

    assert_eq!(translate_syscall_enter(&mut host), 0);
    assert_eq!(host.events, [(EnterEvent::Start, 0), (EnterEvent::End, 0)]);
}

#[test]
fn an_error_start_notification_skips_the_translation() {
    struct FailingHost(Host);

    impl SyscallRegs for FailingHost {
        fn peek(&self, original: bool, reg: Reg) -> u64 {
            self.0.peek(original, reg)
        }
        fn poke(&mut self, reg: Reg, value: u64) {
            self.0.poke(reg, value)
        }
        fn peek_modified(&self, reg: Reg) -> u64 {
            self.0.peek_modified(reg)
        }
        fn set_restore_flags(&mut self, original: bool, after_seccomp: bool) {
            self.0.set_restore_flags(original, after_seccomp)
        }
        fn save_current(&mut self, original: bool) {
            self.0.save_current(original)
        }
        fn mark_changed(&mut self) {
            self.0.mark_changed()
        }
        fn set_sysnum(&mut self, sysnum: i32) {
            self.0.set_sysnum(sysnum)
        }
        fn original_sysnum(&self) -> i32 {
            self.0.original_sysnum()
        }
        fn current_sysnum(&self) -> i32 {
            self.0.current_sysnum()
        }
        fn push_specific(&mut self, override_sysnum: bool) -> Result<(), i32> {
            self.0.push_specific(override_sysnum)
        }
        fn is_32on64_mode(&self) -> bool {
            false
        }
        fn abi(&self) -> abi_rs::Abi {
            abi_rs::Abi::Default
        }
        fn update_is_aarch32(&mut self) {}
    }

    impl EnterHost for FailingHost {
        fn syscall_number(&self) -> i32 {
            self.0.sysnum
        }
        fn pid(&self) -> i32 {
            self.0.pid()
        }
        fn forget_closed_fd_paths(&mut self, pid: i32) {
            self.0.forget_closed_fd_paths(pid);
        }
        fn notify_extensions(&mut self, event: EnterEvent, status: i32) -> i32 {
            self.0.notify_extensions(event, status);
            if event == EnterEvent::Start {
                -5
            } else {
                0
            }
        }
        fn get_sysarg_path(&mut self, reg: Reg) -> Result<Vec<u8>, i32> {
            self.0.get_sysarg_path(reg)
        }
        fn set_sysarg_path(&mut self, path: &[u8], reg: Reg) -> Result<(), i32> {
            self.0.set_sysarg_path(path, reg)
        }
        fn translate_path(
            &mut self,
            dir_fd: i32,
            path: &[u8],
            deref_final: bool,
        ) -> Result<Vec<u8>, i32> {
            self.0.translate_path(dir_fd, path, deref_final)
        }
        fn keep_bound_file(&mut self, host_path: &[u8], guest_path: &[u8]) -> i32 {
            self.0.keep_bound_file(host_path, guest_path)
        }
        fn translate_path_guest(
            &mut self,
            dir_fd: i32,
            path: &[u8],
            deref_final: bool,
        ) -> Result<(Vec<u8>, Vec<u8>), i32> {
            self.0.translate_path_guest(dir_fd, path, deref_final)
        }
        fn bind_mount_emulated(&self) -> bool {
            self.0.bind_mount_emulated()
        }
        fn handle_specific(&mut self, sysnum: i32) -> Option<i32> {
            self.0.handle_specific(sysnum)
        }
        fn request_sysexit(&mut self) {
            self.0.request_sysexit()
        }
        fn note_clone_namespaces(&mut self, newns: bool, newnet: bool) {
            self.0.note_clone_namespaces(newns, newnet)
        }
        fn forget_auxv_fd(&mut self, fd: i32) {
            self.0.forget_auxv_fd(fd)
        }
    }

    let mut host = FailingHost(Host {
        sysnum: pr("openat"),
        ..Host::default()
    });

    // The C's `goto end` still notifies END, and the open(2)-like case
    // was not reached.
    assert_eq!(translate_syscall_enter(&mut host), -5);
    assert!(host.0.forgotten.is_empty());
    assert_eq!(host.0.events.len(), 2);
}

#[test]
fn a_positive_start_notification_returns_zero() {
    struct PositiveHost(Host);

    impl SyscallRegs for PositiveHost {
        fn peek(&self, original: bool, reg: Reg) -> u64 {
            self.0.peek(original, reg)
        }
        fn poke(&mut self, reg: Reg, value: u64) {
            self.0.poke(reg, value)
        }
        fn peek_modified(&self, reg: Reg) -> u64 {
            self.0.peek_modified(reg)
        }
        fn set_restore_flags(&mut self, original: bool, after_seccomp: bool) {
            self.0.set_restore_flags(original, after_seccomp)
        }
        fn save_current(&mut self, original: bool) {
            self.0.save_current(original)
        }
        fn mark_changed(&mut self) {
            self.0.mark_changed()
        }
        fn set_sysnum(&mut self, sysnum: i32) {
            self.0.set_sysnum(sysnum)
        }
        fn original_sysnum(&self) -> i32 {
            self.0.original_sysnum()
        }
        fn current_sysnum(&self) -> i32 {
            self.0.current_sysnum()
        }
        fn push_specific(&mut self, override_sysnum: bool) -> Result<(), i32> {
            self.0.push_specific(override_sysnum)
        }
        fn is_32on64_mode(&self) -> bool {
            false
        }
        fn abi(&self) -> abi_rs::Abi {
            abi_rs::Abi::Default
        }
        fn update_is_aarch32(&mut self) {}
    }

    impl EnterHost for PositiveHost {
        fn syscall_number(&self) -> i32 {
            self.0.sysnum
        }
        fn pid(&self) -> i32 {
            self.0.pid()
        }
        fn forget_closed_fd_paths(&mut self, pid: i32) {
            self.0.forget_closed_fd_paths(pid);
        }
        fn notify_extensions(&mut self, event: EnterEvent, status: i32) -> i32 {
            self.0.notify_extensions(event, status);
            if event == EnterEvent::Start {
                1
            } else {
                0
            }
        }
        fn get_sysarg_path(&mut self, reg: Reg) -> Result<Vec<u8>, i32> {
            self.0.get_sysarg_path(reg)
        }
        fn set_sysarg_path(&mut self, path: &[u8], reg: Reg) -> Result<(), i32> {
            self.0.set_sysarg_path(path, reg)
        }
        fn translate_path(
            &mut self,
            dir_fd: i32,
            path: &[u8],
            deref_final: bool,
        ) -> Result<Vec<u8>, i32> {
            self.0.translate_path(dir_fd, path, deref_final)
        }
        fn keep_bound_file(&mut self, host_path: &[u8], guest_path: &[u8]) -> i32 {
            self.0.keep_bound_file(host_path, guest_path)
        }
        fn translate_path_guest(
            &mut self,
            dir_fd: i32,
            path: &[u8],
            deref_final: bool,
        ) -> Result<(Vec<u8>, Vec<u8>), i32> {
            self.0.translate_path_guest(dir_fd, path, deref_final)
        }
        fn bind_mount_emulated(&self) -> bool {
            self.0.bind_mount_emulated()
        }
        fn handle_specific(&mut self, sysnum: i32) -> Option<i32> {
            self.0.handle_specific(sysnum)
        }
        fn request_sysexit(&mut self) {
            self.0.request_sysexit()
        }
        fn note_clone_namespaces(&mut self, newns: bool, newnet: bool) {
            self.0.note_clone_namespaces(newns, newnet)
        }
        fn forget_auxv_fd(&mut self, fd: i32) {
            self.0.forget_auxv_fd(fd)
        }
    }

    let mut host = PositiveHost(Host {
        sysnum: pr("openat"),
        ..Host::default()
    });

    // The extension handled it: no translation, no END event.
    assert_eq!(translate_syscall_enter(&mut host), 0);
    assert!(host.0.forgotten.is_empty());
    assert_eq!(host.0.events, [(EnterEvent::Start, 0)]);
}

#[test]
fn getcwd_is_answered_by_proot() {
    let mut host = Host {
        sysnum: pr("getcwd"),
        ..Host::default()
    };

    assert_eq!(translate_syscall_enter(&mut host), 0);
    assert_eq!(host.regs.sysnum, Some(syscall_rs::PR_VOID));
    assert_eq!(host.regs.pokes, [(Reg::Result, 0)]);
}

#[test]
fn accept_remembers_the_sockaddr_size() {
    let mut host = Host {
        sysnum: pr("accept4"),
        words: vec![(0x2000, 128)],
        ..Host::default()
    };
    host.regs.values[syscall_enter_rs::reg_index(Reg::Arg2)] = 0x1000;
    // The 3rd argument is the address of the size, not the size.
    host.regs.values[syscall_enter_rs::reg_index(Reg::Arg3)] = 0x2000;

    assert_eq!(translate_syscall_enter(&mut host), 0);
    assert_eq!(host.regs.pokes, [(Reg::Arg6, 128)]);

    // No sockaddr: nothing to remember.
    host.regs.pokes.clear();
    host.regs.values[syscall_enter_rs::reg_index(Reg::Arg2)] = 0;
    assert_eq!(translate_syscall_enter(&mut host), 0);
    assert!(host.regs.pokes.is_empty());

    // An unreadable size: -EINVAL for accept, the error itself otherwise.
    host.words.clear();
    host.regs.values[syscall_enter_rs::reg_index(Reg::Arg2)] = 0x1000;
    assert_eq!(translate_syscall_enter(&mut host), -22);
    host.sysnum = pr("getsockname");
    assert_eq!(translate_syscall_enter(&mut host), -14);

    // getsockname(2) has no "special" case but the same tail.
    host.words = vec![(0x2000, 128)];
    assert_eq!(translate_syscall_enter(&mut host), 0);
    assert_eq!(host.regs.pokes, [(Reg::Arg6, 128)]);

    // On a socket substituted for AF_NETLINK, the synthetic sockaddr_nl is
    // written instead (and the syscall is voided).
    host.netlink_port = Some(42);
    host.sockname_result = 0;
    host.regs.pokes.clear();
    assert_eq!(translate_syscall_enter(&mut host), 0);
    assert_eq!(host.regs.pokes, [(Reg::Result, 0)]);
    assert_eq!(host.regs.sysnum, Some(syscall_rs::PR_VOID));
}

#[test]
fn the_host_handles_the_other_cases() {
    let mut host = Host {
        sysnum: pr("personality"),
        specific: Some(-2),
        ..Host::default()
    };

    assert_eq!(translate_syscall_enter(&mut host), -2);

    // Without a specific case, the C's default does nothing.
    host.specific = None;
    assert_eq!(translate_syscall_enter(&mut host), 0);
}

#[test]
fn a_single_path_argument_is_translated_relative_to_the_cwd() {
    let mut host = Host {
        sysnum: pr("chmod"),
        paths: vec![(Reg::Arg1, b"file".to_vec())],
        ..Host::default()
    };

    assert_eq!(translate_syscall_enter(&mut host), 0);
    assert_eq!(host.translations, [(-100, b"file".to_vec(), true)]);
    assert_eq!(host.written, [(Reg::Arg1, b"/host/file".to_vec())]);

    // lstat(2) does not follow the final component.
    host.sysnum = pr("lstat");
    host.translations.clear();
    host.written.clear();
    assert_eq!(translate_syscall_enter(&mut host), 0);
    assert_eq!(host.translations, [(-100, b"file".to_vec(), false)]);
}

#[test]
fn a_dir_fd_path_is_translated_relative_to_its_directory() {
    let mut host = Host {
        sysnum: pr("newfstatat"),
        paths: vec![(Reg::Arg2, b"name".to_vec())],
        ..Host::default()
    };
    host.regs.values[syscall_enter_rs::reg_index(Reg::Arg1)] = 3;

    assert_eq!(translate_syscall_enter(&mut host), 0);
    assert_eq!(host.translations, [(3, b"name".to_vec(), true)]);

    // AT_SYMLINK_NOFOLLOW: the final component is not followed.
    host.translations.clear();
    host.regs.values[syscall_enter_rs::reg_index(Reg::Arg4)] = 0x100;
    assert_eq!(translate_syscall_enter(&mut host), 0);
    assert_eq!(host.translations, [(3, b"name".to_vec(), false)]);
}

#[test]
fn an_empty_path_with_at_empty_path_is_the_cwd() {
    let mut host = Host {
        sysnum: pr("faccessat2"),
        // A NULL pointer reads as an empty path.
        paths: vec![(Reg::Arg2, Vec::new())],
        ..Host::default()
    };
    host.regs.values[syscall_enter_rs::reg_index(Reg::Arg1)] = (-100i64) as u64;
    host.regs.values[syscall_enter_rs::reg_index(Reg::Arg2)] = 0x2000;
    host.regs.values[syscall_enter_rs::reg_index(Reg::Arg4)] = 0x1000;

    // The path becomes ".", and is translated as such.
    assert_eq!(translate_syscall_enter(&mut host), 0);
    assert_eq!(host.translations, [(-100, b".".to_vec(), true)]);

    // Without AT_EMPTY_PATH, the empty path is left alone.
    host.translations.clear();
    host.regs.values[syscall_enter_rs::reg_index(Reg::Arg4)] = 0;
    assert_eq!(translate_syscall_enter(&mut host), 0);
    assert!(host.translations.is_empty());
}

#[test]
fn an_unreadable_path_is_an_error() {
    let mut host = Host {
        sysnum: pr("chmod"),
        ..Host::default()
    };

    // No path in memory: -EFAULT, as the C.
    assert_eq!(translate_syscall_enter(&mut host), -14);
    assert!(host.translations.is_empty());
}

#[test]
fn an_unlinked_bound_file_is_kept() {
    let mut host = Host {
        sysnum: pr("unlink"),
        paths: vec![(Reg::Arg1, b"file".to_vec())],
        bind_mount_emulated: true,
        keep_result: 1,
        ..Host::default()
    };

    assert_eq!(translate_syscall_enter(&mut host), 0);
    // The host and guest paths were looked up, the host one translated...
    assert_eq!(host.translations, [(-100, b"file".to_vec(), false)]);
    assert_eq!(host.written, [(Reg::Arg1, b"/host/file".to_vec())]);
    // ... and handed to keep_bound_file(), which kept it: the syscall is
    // then voided.
    assert_eq!(
        host.kept,
        [(b"/host/file".to_vec(), b"/guest/file".to_vec())]
    );
    assert_eq!(host.regs.sysnum, Some(syscall_rs::PR_VOID));
    assert_eq!(host.regs.pokes, [(Reg::Result, 0)]);
}

#[test]
fn an_unlinked_file_is_not_kept_once_the_syscall_number_changed() {
    let mut host = Host {
        sysnum: pr("unlink"),
        paths: vec![(Reg::Arg1, b"file".to_vec())],
        bind_mount_emulated: true,
        keep_result: 1,
        ..Host::default()
    };
    // An extension rewrote the syscall at the enter-end stage.
    host.regs = Regs {
        sysnum: Some(pr("openat")),
        ..Regs::default()
    };

    assert_eq!(translate_syscall_enter(&mut host), 0);
    assert!(host.kept.is_empty());
}

#[test]
fn an_unlinked_file_is_not_kept_without_bind_mounts() {
    let mut host = Host {
        sysnum: pr("unlinkat"),
        paths: vec![(Reg::Arg2, b"file".to_vec())],
        keep_result: 1,
        ..Host::default()
    };

    assert_eq!(translate_syscall_enter(&mut host), 0);
    // A plain translation, nothing handed to keep_bound_file().
    assert_eq!(host.translations, [(0, b"file".to_vec(), false)]);
    assert!(host.kept.is_empty());
    assert_eq!(host.regs.sysnum, None);
}

#[test]
fn a_new_name_is_created_through_its_parent() {
    let mut host = Host {
        sysnum: pr("mkdirat"),
        paths: vec![(Reg::Arg2, b"/data/new".to_vec())],
        ..Host::default()
    };
    host.regs.values[syscall_enter_rs::reg_index(Reg::Arg1)] = 4;

    assert_eq!(translate_syscall_enter(&mut host), 0);
    // Only the parent was translated, then the leaf was appended.
    assert_eq!(host.translations, [(4, b"/data".to_vec(), true)]);
    assert_eq!(host.written, [(Reg::Arg2, b"/host//data/new".to_vec())]);
}

#[test]
fn the_symlink_contents_are_not_a_path() {
    let mut host = Host {
        sysnum: pr("symlink"),
        paths: vec![(Reg::Arg2, b"link".to_vec())],
        ..Host::default()
    };

    assert_eq!(translate_syscall_enter(&mut host), 0);
    assert_eq!(host.translations, [(-100, b".".to_vec(), true)]);
    assert_eq!(host.written, [(Reg::Arg2, b"/host/./link".to_vec())]);
}

#[test]
fn linkat_follows_the_old_path_with_at_symlink_follow() {
    let mut host = Host {
        sysnum: pr("linkat"),
        paths: vec![(Reg::Arg2, b"old".to_vec()), (Reg::Arg4, b"new".to_vec())],
        ..Host::default()
    };
    host.regs.values[syscall_enter_rs::reg_index(Reg::Arg5)] = 0x400;

    assert_eq!(translate_syscall_enter(&mut host), 0);
    // The old path is followed, the new one's parent only is translated.
    assert_eq!(
        host.translations,
        [(0, b"old".to_vec(), true), (0, b".".to_vec(), true)]
    );
}

#[test]
fn statx_is_followed_unless_at_symlink_nofollow() {
    let mut host = Host {
        sysnum: pr("statx"),
        paths: vec![(Reg::Arg2, b"file".to_vec())],
        ..Host::default()
    };
    host.regs.values[syscall_enter_rs::reg_index(Reg::Arg3)] = 0x100;

    assert_eq!(translate_syscall_enter(&mut host), 0);
    assert_eq!(host.translations, [(0, b"file".to_vec(), false)]);

    host.translations.clear();
    host.regs.values[syscall_enter_rs::reg_index(Reg::Arg3)] = 0;
    assert_eq!(translate_syscall_enter(&mut host), 0);
    assert_eq!(host.translations, [(0, b"file".to_vec(), true)]);
}

#[test]
fn inotify_add_watch_is_translated_relative_to_the_cwd() {
    let mut host = Host {
        sysnum: pr("inotify_add_watch"),
        paths: vec![(Reg::Arg2, b"dir".to_vec())],
        ..Host::default()
    };
    // The inotify instance is not a directory descriptor.
    host.regs.values[syscall_enter_rs::reg_index(Reg::Arg1)] = 5;

    assert_eq!(translate_syscall_enter(&mut host), 0);
    assert_eq!(host.translations, [(-100, b"dir".to_vec(), true)]);

    // IN_DONT_FOLLOW: the final component is not followed.
    host.translations.clear();
    host.regs.values[syscall_enter_rs::reg_index(Reg::Arg3)] = 0x0200_0000;
    assert_eq!(translate_syscall_enter(&mut host), 0);
    assert_eq!(host.translations, [(-100, b"dir".to_vec(), false)]);
}

#[test]
fn the_android_termios_requests_are_rewritten() {
    use syscall_enter_rs::{
        android_termios_request, TCGETS, TCGETS2, TCSETS, TCSETS2, TCSETSF2, TCSETSW, TCSETSW2,
    };
    // TCSETS with TCSAFLUSH is TCSETS with TCSANOW.
    assert_eq!(android_termios_request(TCSETS + 2), TCSETS);
    // The termios2 requests become their legacy form.
    assert_eq!(android_termios_request(TCGETS2), TCGETS);
    assert_eq!(android_termios_request(TCSETS2), TCSETS);
    assert_eq!(android_termios_request(TCSETSW2), TCSETSW);
    assert_eq!(android_termios_request(TCSETSF2), TCSETS);
    // Anything else is unchanged.
    assert_eq!(android_termios_request(0x1234), 0x1234);
}

#[test]
fn chdir_translates_the_directory_with_a_trailing_dot() {
    let mut host = Host {
        sysnum: pr("chdir"),
        paths: vec![(Reg::Arg1, b"dir".to_vec())],
        stat_mode: Some(0o755),
        detranslated: Some(b"/guest/dir".to_vec()),
        ..Host::default()
    };
    host.regs.values[syscall_enter_rs::reg_index(Reg::Arg1)] = 0x1000;

    assert_eq!(translate_syscall_enter(&mut host), 0);
    // join_paths(2, path, "."): "dir/.".
    assert_eq!(host.translations, [(-100, b"dir/.".to_vec(), true)]);
    assert_eq!(host.cwd.as_deref(), Some(b"/guest/dir".as_slice()));
    assert_eq!(host.regs.sysnum, Some(syscall_rs::PR_VOID));

    // An absolute path keeps its leading slash: "/" + "." is "/.".
    host.translations.clear();
    host.paths = vec![(Reg::Arg1, b"/".to_vec())];
    host.detranslated = Some(b"/.".to_vec());
    assert_eq!(translate_syscall_enter(&mut host), 0);
    assert_eq!(host.translations, [(-100, b"/.".to_vec(), true)]);
    // chop_finality("/.") is "/", not "".
    assert_eq!(host.cwd.as_deref(), Some(b"/".as_slice()));

    // A trailing slash is stripped, but not the root's own.
    host.detranslated = Some(b"/guest/dir/".to_vec());
    assert_eq!(translate_syscall_enter(&mut host), 0);
    assert_eq!(host.cwd.as_deref(), Some(b"/guest/dir".as_slice()));
    host.detranslated = Some(b"/".to_vec());
    assert_eq!(translate_syscall_enter(&mut host), 0);
    assert_eq!(host.cwd.as_deref(), Some(b"/".as_slice()));

    // A directory that is not accessible is refused.
    host.stat_mode = Some(0o644);
    assert_eq!(translate_syscall_enter(&mut host), -13);
}

#[test]
fn clone_strips_every_namespace_flag() {
    let mut host = Host {
        sysnum: pr("clone"),
        ..Host::default()
    };
    // CLONE_NEWUTS and CLONE_NEWUSER with SIGCHLD.
    let flags = syscall_enter_rs::CLONE_NEWUTS | syscall_enter_rs::CLONE_NEWUSER | 0x11;
    host.regs.values[syscall_enter_rs::reg_index(Reg::Arg1)] = flags;

    assert_eq!(translate_syscall_enter(&mut host), 0);
    assert_eq!(
        host.regs.pokes,
        [(Reg::Arg1, 0x11)],
        "only the namespace flags are stripped"
    );
    assert_eq!(
        host.namespaces,
        [(false, false)],
        "neither NEWNS nor NEWNET"
    );
    assert_eq!(host.sysexit, 1, "the exit stage is forced");
}
