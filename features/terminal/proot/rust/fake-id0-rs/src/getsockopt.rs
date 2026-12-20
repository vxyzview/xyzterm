//! Port of `extension/fake_id0/getsockopt.c`: report the peer credentials of
//! a socket with the fake ids of the peer's fake_id0 config.

use crate::socket::{SYS_GETSOCKOPT, get_socket_syscall_args};
use crate::{Host, RegVersion, SYSARG_RESULT, Tracee, pr};

/// `SOL_SOCKET` (`sys/socket.h`).
pub const SOL_SOCKET: u64 = 1;
/// `SO_PEERCRED` (`sys/socket.h`).
pub const SO_PEERCRED: u64 = 17;

/// `struct ucred` (`sys/socket.h`): who the peer of a socket is.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Ucred {
    pub pid: i32,
    pub uid: u32,
    pub gid: u32,
}

impl Ucred {
    /// The 12 bytes of the C structure.
    pub fn to_bytes(self) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(12);
        bytes.extend_from_slice(&self.pid.to_ne_bytes());
        bytes.extend_from_slice(&self.uid.to_ne_bytes());
        bytes.extend_from_slice(&self.gid.to_ne_bytes());
        bytes
    }

    /// The C structure from its 12 bytes, or `None` when too short.
    pub fn from_bytes(bytes: &[u8]) -> Option<Ucred> {
        if bytes.len() < 12 {
            return None;
        }
        Some(Ucred {
            pid: i32::from_ne_bytes(bytes[0..4].try_into().ok()?),
            uid: u32::from_ne_bytes(bytes[4..8].try_into().ok()?),
            gid: u32::from_ne_bytes(bytes[8..12].try_into().ok()?),
        })
    }
}

/// `is_peercred_getsockopt(tracee, optval)`: whether the current syscall is a
/// getsockopt(2) -- directly or through socketcall(2) -- asking for the
/// credentials of the peer of a socket; if so, `optval` gets where they are
/// reported.
pub fn is_peercred_getsockopt(tracee: &mut dyn Tracee, optval: Option<&mut u64>) -> bool {
    // sockfd, level, optname, optval.
    let mut args = [0u64; 4];

    if !get_socket_syscall_args(tracee, pr::getsockopt, SYS_GETSOCKOPT, &mut args, 4) {
        return false;
    }

    if args[1] != SOL_SOCKET || args[2] != SO_PEERCRED {
        return false;
    }

    if let Some(optval) = optval {
        *optval = args[3];
    }

    true
}

/// `handle_getsockopt_exit_end(tracee)`: when the peer credentials were
/// reported, replace their uid and gid with the effective ones of the peer's
/// fake_id0 config, if it has one -- or with the tracee's own when the peer
/// runs as our real uid, being the same user.
pub fn handle_getsockopt_exit_end(tracee: &mut dyn Tracee, host: &dyn Host) -> i32 {
    if tracee.peek_reg(RegVersion::Current, SYSARG_RESULT) != 0 {
        return 0;
    }

    let mut cred_addr = 0u64;
    if !is_peercred_getsockopt(tracee, Some(&mut cred_addr)) {
        return 0;
    }

    let bytes = match tracee.read_data(cred_addr, 12) {
        Ok(bytes) => bytes,
        Err(_) => return 0,
    };
    let Some(mut cred) = Ucred::from_bytes(&bytes) else {
        return 0;
    };

    let mut peer_config = tracee.config_for_pid(cred.pid);
    // A peer under another PRoot instance (or none) that runs as our real
    // uid is the same user: report it with this tracee's own fake ids, as
    // the tracee's getuid() does.
    if peer_config.is_none() && cred.uid == host.getuid() {
        peer_config = tracee.config_for_pid(tracee.pid());
    }
    let Some(peer_config) = peer_config else {
        return 0;
    };

    cred.uid = peer_config.euid;
    cred.gid = peer_config.egid;
    let _ = tracee.write_data(cred_addr, &cred.to_bytes());
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::errno;
    use crate::test_support::FakeHost;
    use crate::test_support::FakeTracee;
    use crate::{Config, SYSARG_1, SYSARG_2, SYSARG_3, SYSARG_4};

    fn peercred(tracee: &mut FakeTracee, optval: u64) {
        tracee.sysnum_original = pr::getsockopt;
        tracee.original.insert(SYSARG_1.0, 5);
        tracee.original.insert(SYSARG_2.0, SOL_SOCKET);
        tracee.original.insert(SYSARG_3.0, SO_PEERCRED);
        tracee.original.insert(SYSARG_4.0, optval);
    }

    #[test]
    fn a_peercred_getsockopt_is_recognized() {
        let mut tracee = FakeTracee::new();
        peercred(&mut tracee, 0x3000);
        let mut optval = 0;
        assert!(is_peercred_getsockopt(&mut tracee, Some(&mut optval)));
        assert_eq!(optval, 0x3000);
    }

    #[test]
    fn another_level_is_not_peercred() {
        let mut tracee = FakeTracee::new();
        peercred(&mut tracee, 0x3000);
        tracee.original.insert(SYSARG_2.0, 2);
        assert!(!is_peercred_getsockopt(&mut tracee, None));
    }

    #[test]
    fn another_option_is_not_peercred() {
        let mut tracee = FakeTracee::new();
        peercred(&mut tracee, 0x3000);
        tracee.original.insert(SYSARG_3.0, 1);
        assert!(!is_peercred_getsockopt(&mut tracee, None));
    }

    #[test]
    fn the_peer_gets_its_fake_ids() {
        let mut tracee = FakeTracee::new();
        peercred(&mut tracee, 0x3000);
        tracee.set_result(0);
        tracee.memory.insert(
            0x3000,
            Ucred {
                pid: 42,
                uid: 1000,
                gid: 1000,
            }
            .to_bytes(),
        );
        tracee.configs.insert(
            42,
            Config {
                euid: 7,
                egid: 8,
                ..Config::default()
            },
        );
        let host = FakeHost::new();
        assert_eq!(handle_getsockopt_exit_end(&mut tracee, &host), 0);
        let written = &tracee.written.last().unwrap().1;
        let cred = Ucred::from_bytes(written).unwrap();
        assert_eq!((cred.pid, cred.uid, cred.gid), (42, 7, 8));
    }

    #[test]
    fn a_peer_running_as_our_real_uid_gets_our_fake_ids() {
        let mut tracee = FakeTracee::new();
        peercred(&mut tracee, 0x3000);
        tracee.set_result(0);
        tracee.pid = 99;
        tracee.memory.insert(
            0x3000,
            Ucred {
                pid: 42,
                uid: 1000,
                gid: 1000,
            }
            .to_bytes(),
        );
        tracee.configs.insert(
            99,
            Config {
                euid: 3,
                egid: 4,
                ..Config::default()
            },
        );
        let host = FakeHost::new();
        assert_eq!(handle_getsockopt_exit_end(&mut tracee, &host), 0);
        let cred = Ucred::from_bytes(&tracee.written.last().unwrap().1).unwrap();
        assert_eq!((cred.uid, cred.gid), (3, 4));
    }

    #[test]
    fn an_unknown_peer_is_left_alone() {
        let mut tracee = FakeTracee::new();
        peercred(&mut tracee, 0x3000);
        tracee.set_result(0);
        tracee.memory.insert(
            0x3000,
            Ucred {
                pid: 42,
                uid: 2000,
                gid: 2000,
            }
            .to_bytes(),
        );
        let host = FakeHost::new();
        assert_eq!(handle_getsockopt_exit_end(&mut tracee, &host), 0);
        assert!(tracee.written.is_empty());
    }

    #[test]
    fn a_failed_getsockopt_is_left_alone() {
        let mut tracee = FakeTracee::new();
        peercred(&mut tracee, 0x3000);
        tracee.set_result(-errno::EBADF);
        let host = FakeHost::new();
        assert_eq!(handle_getsockopt_exit_end(&mut tracee, &host), 0);
        assert!(tracee.written.is_empty());
    }

    #[test]
    fn an_unreadable_credential_is_left_alone() {
        let mut tracee = FakeTracee::new();
        peercred(&mut tracee, 0x3000);
        tracee.set_result(0);
        let host = FakeHost::new();
        assert_eq!(handle_getsockopt_exit_end(&mut tracee, &host), 0);
        assert!(tracee.written.is_empty());
    }

    #[test]
    fn the_ucred_bytes_round_trip() {
        let cred = Ucred {
            pid: -1,
            uid: u32::MAX,
            gid: 17,
        };
        assert_eq!(Ucred::from_bytes(&cred.to_bytes()), Some(cred));
        assert_eq!(Ucred::from_bytes(&[0; 11]), None);
    }
}
