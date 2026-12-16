//! Port of `extension/fake_id0/socket.c`: the socket(2) arguments, the
//! netlink audit socket detection, and the permission error override at the
//! exit stage.

use crate::{as_int, errno, pr, Config, RegVersion, Tracee, SYSARG_1, SYSARG_2, SYSARG_RESULT};

/// `SYS_SOCKET` (`linux/net.h`): the socketcall(2) number of socket(2).
pub const SYS_SOCKET: u64 = 1;
/// `SYS_GETSOCKOPT`: the socketcall(2) number of getsockopt(2).
pub const SYS_GETSOCKOPT: u64 = 15;
/// `SYS_SENDMSG`: the socketcall(2) number of sendmsg(2).
pub const SYS_SENDMSG: u64 = 16;

/// `AF_NETLINK` (`sys/socket.h`).
pub const AF_NETLINK: u64 = 16;
/// `NETLINK_AUDIT` (`linux/netlink.h`).
pub const NETLINK_AUDIT: u64 = 9;

/// `get_socket_syscall_args(tracee, sysnum, call, args, nb_args)`: the first
/// `nb_args` arguments of the current syscall, when it is the socket syscall
/// `sysnum` or the socketcall(2) that stands for it, `call` (the way 32-bit
/// x86 programs make socket syscalls). False for another syscall, or when the
/// socketcall arguments can't be read.
pub fn get_socket_syscall_args(
    tracee: &mut dyn Tracee,
    sysnum: i32,
    call: u64,
    args: &mut [u64],
    nb_args: usize,
) -> bool {
    // The C asserts nb_args <= 6.
    if nb_args > 6 || nb_args > args.len() {
        return false;
    }

    let current = tracee.get_sysnum(RegVersion::Original);

    if current == sysnum {
        for (i, arg) in args.iter_mut().enumerate().take(nb_args) {
            *arg = tracee.peek_reg(RegVersion::Original, SYSARG_1.add(i));
        }
        return true;
    }

    if current == pr::socketcall && tracee.peek_reg(RegVersion::Original, SYSARG_1) == call {
        let address = tracee.peek_reg(RegVersion::Original, SYSARG_2);
        return match tracee.peek_socketcall_args(address, nb_args) {
            Ok(values) => {
                args[..nb_args].copy_from_slice(&values);
                true
            }
            Err(_) => false,
        };
    }

    false
}

/// `is_audit_socket(tracee)`: whether the current syscall creates a netlink
/// audit socket.
pub fn is_audit_socket(tracee: &mut dyn Tracee) -> bool {
    let mut args = [0u64; 3];
    get_socket_syscall_args(tracee, pr::socket, SYS_SOCKET, &mut args, 3)
        && args[0] == AF_NETLINK
        && args[2] == NETLINK_AUDIT
}

/// `handle_socket_exit_end(tracee, config)`: override only permission
/// errors, and only to emulate the audit functionality a kernel may not have
/// compiled in, when the tracee was supposed to have the capability.
pub fn handle_socket_exit_end(tracee: &mut dyn Tracee, config: &Config) -> i32 {
    // Override only permission errors.
    let result = as_int(tracee.peek_reg(RegVersion::Current, SYSARG_RESULT));
    if result != -errno::EPERM && result != -errno::EACCES {
        return 0;
    }

    // Emulate audit functionality not compiled into the kernel if the
    // tracee was supposed to have the capability.
    if is_audit_socket(tracee) && config.euid == 0 {
        return -errno::EPROTONOSUPPORT;
    }

    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::FakeTracee;
    use crate::SYSARG_3;

    fn audit_socket(tracee: &mut FakeTracee) {
        tracee.sysnum_original = pr::socket;
        tracee.original.insert(SYSARG_1.0, AF_NETLINK);
        tracee.original.insert(SYSARG_2.0, 3); // SOCK_RAW
        tracee.original.insert(SYSARG_3.0, NETLINK_AUDIT);
    }

    #[test]
    fn the_socket_arguments_are_read_directly() {
        let mut tracee = FakeTracee::new().with_sysnum(pr::socket);
        tracee.original.insert(SYSARG_1.0, 2);
        tracee.original.insert(SYSARG_2.0, 1);
        let mut args = [0u64; 2];
        assert!(get_socket_syscall_args(
            &mut tracee,
            pr::socket,
            SYS_SOCKET,
            &mut args,
            2
        ));
        assert_eq!(args, [2, 1]);
    }

    #[test]
    fn the_socketcall_arguments_are_read_from_the_tracee() {
        let mut tracee = FakeTracee::new().with_sysnum(pr::socketcall);
        tracee.original.insert(SYSARG_1.0, SYS_SOCKET);
        tracee.original.insert(SYSARG_2.0, 0x2000);
        tracee.socketcall_args = vec![2, 1, 6];
        let mut args = [0u64; 3];
        assert!(get_socket_syscall_args(
            &mut tracee,
            pr::socket,
            SYS_SOCKET,
            &mut args,
            3
        ));
        assert_eq!(args, [2, 1, 6]);
    }

    #[test]
    fn another_syscall_has_no_socket_arguments() {
        let mut tracee = FakeTracee::new().with_sysnum(pr::execve);
        let mut args = [0u64; 3];
        assert!(!get_socket_syscall_args(
            &mut tracee,
            pr::socket,
            SYS_SOCKET,
            &mut args,
            3
        ));
    }

    #[test]
    fn another_socketcall_has_no_socket_arguments() {
        let mut tracee = FakeTracee::new().with_sysnum(pr::socketcall);
        tracee.original.insert(SYSARG_1.0, SYS_GETSOCKOPT);
        let mut args = [0u64; 3];
        assert!(!get_socket_syscall_args(
            &mut tracee,
            pr::socket,
            SYS_SOCKET,
            &mut args,
            3
        ));
    }

    #[test]
    fn too_many_arguments_are_refused() {
        let mut tracee = FakeTracee::new().with_sysnum(pr::socket);
        let mut args = [0u64; 7];
        assert!(!get_socket_syscall_args(
            &mut tracee,
            pr::socket,
            SYS_SOCKET,
            &mut args,
            7
        ));
    }

    #[test]
    fn a_netlink_audit_socket_is_recognized() {
        let mut tracee = FakeTracee::new();
        audit_socket(&mut tracee);
        assert!(is_audit_socket(&mut tracee));
    }

    #[test]
    fn a_netlink_socket_of_another_protocol_is_not_audit() {
        let mut tracee = FakeTracee::new();
        audit_socket(&mut tracee);
        tracee.original.insert(SYSARG_3.0, 1);
        assert!(!is_audit_socket(&mut tracee));
    }

    #[test]
    fn a_non_netlink_socket_is_not_audit() {
        let mut tracee = FakeTracee::new();
        audit_socket(&mut tracee);
        tracee.original.insert(SYSARG_1.0, 2);
        assert!(!is_audit_socket(&mut tracee));
    }

    #[test]
    fn an_audit_socket_permission_error_becomes_no_support_when_root() {
        let mut tracee = FakeTracee::new();
        audit_socket(&mut tracee);
        tracee.set_result(-errno::EPERM);
        let config = Config {
            euid: 0,
            ..Config::default()
        };
        assert_eq!(
            handle_socket_exit_end(&mut tracee, &config),
            -errno::EPROTONOSUPPORT
        );
        // EACCES too.
        tracee.set_result(-errno::EACCES);
        assert_eq!(
            handle_socket_exit_end(&mut tracee, &config),
            -errno::EPROTONOSUPPORT
        );
    }

    #[test]
    fn an_audit_socket_permission_error_stays_when_not_root() {
        let mut tracee = FakeTracee::new();
        audit_socket(&mut tracee);
        tracee.set_result(-errno::EPERM);
        let config = Config {
            euid: 1000,
            ..Config::default()
        };
        assert_eq!(handle_socket_exit_end(&mut tracee, &config), 0);
    }

    #[test]
    fn another_error_is_left_alone() {
        let mut tracee = FakeTracee::new();
        audit_socket(&mut tracee);
        tracee.set_result(-errno::EINVAL);
        let config = Config {
            euid: 0,
            ..Config::default()
        };
        assert_eq!(handle_socket_exit_end(&mut tracee, &config), 0);
    }

    #[test]
    fn a_success_is_left_alone() {
        let mut tracee = FakeTracee::new();
        audit_socket(&mut tracee);
        tracee.set_result(3);
        let config = Config {
            euid: 0,
            ..Config::default()
        };
        assert_eq!(handle_socket_exit_end(&mut tracee, &config), 0);
    }
}
