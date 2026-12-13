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

    fn save_current(&mut self, _original: bool) {}

    fn set_sysnum(&mut self, sysnum: i32) {
        self.sysnum = Some(sysnum);
    }

    fn original_sysnum(&self) -> i32 {
        0
    }

    fn push_specific(&mut self, _override_sysnum: bool) -> Result<(), i32> {
        Ok(())
    }
}

#[derive(Default)]
struct Host {
    sysnum: i32,
    events: Vec<(EnterEvent, i32)>,
    forgotten: Vec<i32>,
    sysexit: usize,
    specific: Option<i32>,
    kept: Vec<(Vec<u8>, Vec<u8>)>,
    keep_result: i32,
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

    fn get_sysarg_path(&mut self, _reg: Reg) -> Result<Vec<u8>, i32> {
        Ok(Vec::new())
    }

    fn set_sysarg_path(&mut self, _path: &[u8], _reg: Reg) -> Result<(), i32> {
        Ok(())
    }

    fn translate_path(
        &mut self,
        _dir_fd: i32,
        path: &[u8],
        _deref_final: bool,
    ) -> Result<Vec<u8>, i32> {
        Ok(path.to_vec())
    }

    fn keep_bound_file(&mut self, host_path: &[u8], guest_path: &[u8]) -> i32 {
        self.kept.push((host_path.to_vec(), guest_path.to_vec()));
        self.keep_result
    }

    fn handle_specific(&mut self, _sysnum: i32, _regs: &mut dyn SyscallRegs) -> Option<i32> {
        self.specific
    }

    fn request_sysexit(&mut self) {
        self.sysexit += 1;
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
    let mut regs = Regs::default();

    assert_eq!(translate_syscall_enter(&mut host, &mut regs), 0);
    assert_eq!(host.forgotten, [42]);

    // Others don't.
    host.sysnum = pr("unlink");
    host.forgotten.clear();
    assert_eq!(translate_syscall_enter(&mut host, &mut regs), 0);
    assert!(host.forgotten.is_empty());
}

#[test]
fn the_enter_events_wrap_the_translation() {
    let mut host = Host::default();
    let mut regs = Regs::default();

    assert_eq!(translate_syscall_enter(&mut host, &mut regs), 0);
    assert_eq!(host.events, [(EnterEvent::Start, 0), (EnterEvent::End, 0)]);
}

#[test]
fn an_error_start_notification_skips_the_translation() {
    struct FailingHost(Host);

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
        fn handle_specific(&mut self, sysnum: i32, regs: &mut dyn SyscallRegs) -> Option<i32> {
            self.0.handle_specific(sysnum, regs)
        }
        fn request_sysexit(&mut self) {
            self.0.request_sysexit()
        }
    }

    let mut host = FailingHost(Host {
        sysnum: pr("openat"),
        ..Host::default()
    });
    let mut regs = Regs::default();

    // The C's `goto end` still notifies END, and the open(2)-like case
    // was not reached.
    assert_eq!(translate_syscall_enter(&mut host, &mut regs), -5);
    assert!(host.0.forgotten.is_empty());
    assert_eq!(host.0.events.len(), 2);
}

#[test]
fn a_positive_start_notification_returns_zero() {
    struct PositiveHost(Host);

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
        fn handle_specific(&mut self, sysnum: i32, regs: &mut dyn SyscallRegs) -> Option<i32> {
            self.0.handle_specific(sysnum, regs)
        }
        fn request_sysexit(&mut self) {
            self.0.request_sysexit()
        }
    }

    let mut host = PositiveHost(Host {
        sysnum: pr("openat"),
        ..Host::default()
    });
    let mut regs = Regs::default();

    // The extension handled it: no translation, no END event.
    assert_eq!(translate_syscall_enter(&mut host, &mut regs), 0);
    assert!(host.0.forgotten.is_empty());
    assert_eq!(host.0.events, [(EnterEvent::Start, 0)]);
}

#[test]
fn getcwd_is_answered_by_proot() {
    let mut host = Host {
        sysnum: pr("getcwd"),
        ..Host::default()
    };
    let mut regs = Regs::default();

    assert_eq!(translate_syscall_enter(&mut host, &mut regs), 0);
    assert_eq!(regs.sysnum, Some(syscall_rs::PR_VOID));
    assert_eq!(regs.pokes, [(Reg::Result, 0)]);
}

#[test]
fn accept_remembers_the_sockaddr_size() {
    let mut host = Host {
        sysnum: pr("accept4"),
        ..Host::default()
    };
    let mut regs = Regs::default();
    regs.values[syscall_enter_rs::reg_index(Reg::Arg2)] = 0x1000;
    regs.values[syscall_enter_rs::reg_index(Reg::Arg3)] = 128;

    assert_eq!(translate_syscall_enter(&mut host, &mut regs), 0);
    assert_eq!(regs.pokes, [(Reg::Arg6, 128)]);

    // No sockaddr: nothing to remember.
    regs.pokes.clear();
    regs.values[syscall_enter_rs::reg_index(Reg::Arg2)] = 0;
    assert_eq!(translate_syscall_enter(&mut host, &mut regs), 0);
    assert!(regs.pokes.is_empty());

    // getsockname(2) has no "special" case but the same tail.
    host.sysnum = pr("getsockname");
    assert_eq!(translate_syscall_enter(&mut host, &mut regs), 0);
    assert_eq!(regs.pokes, [(Reg::Arg6, 128)]);
}

#[test]
fn the_host_handles_the_other_cases() {
    let mut host = Host {
        sysnum: pr("chdir"),
        specific: Some(-2),
        ..Host::default()
    };
    let mut regs = Regs::default();

    assert_eq!(translate_syscall_enter(&mut host, &mut regs), -2);

    // Without a specific case, the C's default does nothing.
    host.specific = None;
    assert_eq!(translate_syscall_enter(&mut host, &mut regs), 0);
}
