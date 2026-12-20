//! Port of `proot/src/main/cpp/extension/port_switch/port_switch.c`:
//! switch the ports below 1024 to `port + 2000` so an unprivileged process
//! can bind them, and keep localhost connections consistent.

#![forbid(unsafe_code)]

/// Ports below this are reserved and get switched (PORT_THRESHOLD).
pub const PORT_THRESHOLD: u16 = 1024;
/// The offset added to a reserved port (PORT_ADDITION).
pub const PORT_ADDITION: u16 = 2000;

/// `AF_INET` and `AF_INET6`, the families the C handles.
pub const AF_INET: u16 = 2;
/// The IPv6 family.
pub const AF_INET6: u16 = 10;

/// `SYS_BIND`, `SYS_CONNECT` and `SYS_SENDTO`: the socketcall operation
/// numbers (arch/i386 socketcall).
pub const SYS_BIND: i32 = 2;
/// The connect operation.
pub const SYS_CONNECT: i32 = 3;
/// The sendto operation.
pub const SYS_SENDTO: i32 = 11;

/// SYSARG_1: the first argument.
pub const SYSARG_1: u32 = 1;
/// SYSARG_2: the second argument (the sockaddr for most calls).
pub const SYSARG_2: u32 = 2;
/// SYSARG_5: the fifth argument (the sockaddr of sendto).
pub const SYSARG_5: u32 = 5;

/// `struct sockaddr_storage`: the family and the address bytes.
///
/// The C reinterprets the buffer as `sockaddr_in` or `sockaddr_in6`; here
/// the bytes are kept raw and the port and address are read and written
/// through the family-specific offsets.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct SockaddrStorage {
    /// The first `size` bytes of the structure (128 in C).
    bytes: [u8; 128],
}

impl SockaddrStorage {
    /// The size of `struct sockaddr_storage`.
    pub const SIZE: usize = 128;

    /// The structure from its bytes (the C's memory buffer).
    pub fn from_bytes(bytes: &[u8]) -> Self {
        let mut storage = [0u8; Self::SIZE];
        let length = bytes.len().min(Self::SIZE);
        storage[..length].copy_from_slice(&bytes[..length]);
        Self { bytes: storage }
    }

    /// `ss_family`: the first `sa_family_t`.
    pub fn family(&self) -> u16 {
        u16::from_ne_bytes([self.bytes[0], self.bytes[1]])
    }

    /// The port of `sockaddr_in`: `sin_port` at offset 2, in network
    /// order, as `ntohs()` reads it.
    pub fn port(&self) -> u16 {
        u16::from_be_bytes([self.bytes[2], self.bytes[3]])
    }

    /// Sets the port, in network order (`htons()`).
    pub fn set_port(&mut self, port: u16) {
        self.bytes[2..4].copy_from_slice(&port.to_be_bytes());
    }

    /// The `sin_addr` of a `sockaddr_in`.
    pub fn ipv4_addr(&self) -> [u8; 4] {
        [self.bytes[4], self.bytes[5], self.bytes[6], self.bytes[7]]
    }

    /// The `sin6_addr` of a `sockaddr_in6`.
    pub fn ipv6_addr(&self) -> [u8; 16] {
        let mut addr = [0u8; 16];
        addr.copy_from_slice(&self.bytes[8..24]);
        addr
    }

    /// The first 8 bytes, what the C writes back: `sizeof(in)` with `in` a
    /// pointer is 8, so only the family, the port and the start of the
    /// address reach the tracee.
    pub fn as_written(&self) -> &[u8] {
        &self.bytes[..8]
    }
}

/// `is_localhost(my_sockaddr)`: whether the address is 127.0.0.1 or ::1
/// (the C formats it with inet_ntop and compares the text).
pub fn is_localhost(sockaddr: &SockaddrStorage) -> bool {
    match sockaddr.family() {
        AF_INET => sockaddr.ipv4_addr() == [127, 0, 0, 1],
        AF_INET6 => {
            let mut expected = [0u8; 16];
            expected[15] = 1;
            sockaddr.ipv6_addr() == expected
        }
        _ => false,
    }
}

/// What [`mod_port`] needs from the C's `Tracee`.
pub trait PortTracee {
    /// `peek_reg(tracee, version, arg)`: `original` selects the ORIGINAL
    /// register bank.
    fn peek_reg(&mut self, original: bool, arg: u32) -> u64;
    /// `write_data(tracee, dst, src, size)`.
    fn write_data(&mut self, dst: u64, data: &[u8]) -> Result<(), i32>;
    /// `read_data(tracee, dst, src, size)`.
    fn read_data(&mut self, src: u64, size: usize) -> Result<Vec<u8>, i32>;
}

/// `mod_port(tracee, is_socketcall, is_bind, is_udp, my_sockaddr, socketcall_arg2)`:
/// adds PORT_ADDITION to a reserved port and writes the modified address
/// back where the syscall reads it.
///
/// `socketcall_arg2` is the C's `long *` to the wrapped syscall's arguments;
/// it is `Some` only for socketcall.
pub fn mod_port<T: PortTracee>(
    tracee: &mut T,
    is_socketcall: bool,
    is_bind: bool,
    is_udp: bool,
    sockaddr: &mut SockaddrStorage,
    socketcall_arg2: Option<&mut [i64; 6]>,
) {
    let family = sockaddr.family();
    if family != AF_INET && family != AF_INET6 {
        return;
    }

    let port = sockaddr.port();
    // Only the reserved ports are switched; this avoids breaking UDP
    // server/client exchanges on the ephemeral ports.
    if port == 0 || port >= PORT_THRESHOLD {
        return;
    }

    if is_bind {
        // A failed write must not take the tracer down: `println!` panics on
        // a closed stdout, and the binary aborts on panic.
        use std::io::Write;
        let mut stdout = std::io::stdout();
        let _ = writeln!(
            stdout,
            "\nATTENTION: A bind system call was requested on port: {port}"
        );
        sockaddr.set_port(port + PORT_ADDITION);
        let _ = writeln!(
            stdout,
            "The port has been changed. If connecting from outside Termux, use: {}\n",
            sockaddr.port()
        );
    } else {
        sockaddr.set_port(port + PORT_ADDITION);
    }

    let written = sockaddr.as_written();
    match (is_socketcall, is_udp) {
        (true, true) => {
            if let Some(args) = socketcall_arg2 {
                let _ = tracee.write_data(args[4] as u64, written);
                let args_copy: [i64; 6] = *args;
                let dst = tracee.peek_reg(false, SYSARG_2);
                let bytes: Vec<u8> = args_copy.iter().flat_map(|arg| arg.to_ne_bytes()).collect();
                let _ = tracee.write_data(dst, &bytes);
            }
        }
        // The C's second branch is `else if (is_socketcall && is_udp)`,
        // unreachable after the first one: kept as dead in the port too.
        (false, true) => {
            let dst = tracee.peek_reg(false, SYSARG_5);
            let _ = tracee.write_data(dst, written);
        }
        (true, false) => {
            if let Some(args) = socketcall_arg2 {
                let _ = tracee.write_data(args[1] as u64, written);
                let args_copy: [i64; 6] = *args;
                let dst = tracee.peek_reg(false, SYSARG_2);
                let bytes: Vec<u8> = args_copy.iter().flat_map(|arg| arg.to_ne_bytes()).collect();
                let _ = tracee.write_data(dst, &bytes);
            }
        }
        (false, false) => {
            let dst = tracee.peek_reg(false, SYSARG_2);
            let _ = tracee.write_data(dst, written);
        }
    }
}

/// The C's PR_* values of the syscalls this extension handles, from
/// `sysnum_rs::sysnum::Sysnum` (the neutral numbering `get_sysnum()` returns).
pub fn pr_bind() -> i32 {
    sysnum_rs::sysnum::Sysnum::bind as i32
}
/// `PR_connect`.
pub fn pr_connect() -> i32 {
    sysnum_rs::sysnum::Sysnum::connect as i32
}
/// `PR_socketcall`.
pub fn pr_socketcall() -> i32 {
    sysnum_rs::sysnum::Sysnum::socketcall as i32
}
/// `PR_sendto`.
pub fn pr_sendto() -> i32 {
    sysnum_rs::sysnum::Sysnum::sendto as i32
}
/// `PR_recvfrom`.
pub fn pr_recvfrom() -> i32 {
    sysnum_rs::sysnum::Sysnum::recvfrom as i32
}

/// What the extension does at SYSCALL_ENTER_END.
pub fn handle_sysenter_end<T: PortTracee>(tracee: &mut T, sysnum: i32) -> i32 {
    match sysnum {
        _ if sysnum == pr_bind() => {
            let addr = tracee.peek_reg(true, SYSARG_2);
            let bytes = read_sockaddr(tracee, addr);
            let mut sockaddr = SockaddrStorage::from_bytes(&bytes);
            mod_port(tracee, false, true, false, &mut sockaddr, None);
            0
        }
        _ if sysnum == pr_connect() => {
            let addr = tracee.peek_reg(true, SYSARG_2);
            let bytes = read_sockaddr(tracee, addr);
            let mut sockaddr = SockaddrStorage::from_bytes(&bytes);
            if is_localhost(&sockaddr) {
                mod_port(tracee, false, false, false, &mut sockaddr, None);
            }
            0
        }
        _ if sysnum == pr_sendto() => {
            // A connected TCP sendto() has a null sockaddr: leave it alone.
            if tracee.peek_reg(true, SYSARG_5) != 0 {
                let addr = tracee.peek_reg(true, SYSARG_5);
                let bytes = read_sockaddr(tracee, addr);
                let mut sockaddr = SockaddrStorage::from_bytes(&bytes);
                if is_localhost(&sockaddr) {
                    mod_port(tracee, false, false, true, &mut sockaddr, None);
                }
            }
            0
        }
        _ if sysnum == pr_socketcall() => {
            let call = tracee.peek_reg(true, SYSARG_1) as i32;
            let args_addr = tracee.peek_reg(true, SYSARG_2);
            let mut args = [0i64; 6];
            if let Ok(bytes) = tracee.read_data(args_addr, 48) {
                for (index, arg) in args.iter_mut().enumerate() {
                    let chunk = &bytes[index * 8..index * 8 + 8];
                    *arg = i64::from_ne_bytes(chunk.try_into().unwrap());
                }
            }
            match call {
                SYS_BIND => {
                    let bytes = read_sockaddr(tracee, args[1] as u64);
                    let mut sockaddr = SockaddrStorage::from_bytes(&bytes);
                    let mut args_copy = args;
                    mod_port(
                        tracee,
                        true,
                        true,
                        false,
                        &mut sockaddr,
                        Some(&mut args_copy),
                    );
                }
                SYS_CONNECT => {
                    let bytes = read_sockaddr(tracee, args[1] as u64);
                    let mut sockaddr = SockaddrStorage::from_bytes(&bytes);
                    if is_localhost(&sockaddr) {
                        let mut args_copy = args;
                        mod_port(
                            tracee,
                            true,
                            false,
                            false,
                            &mut sockaddr,
                            Some(&mut args_copy),
                        );
                    }
                }
                SYS_SENDTO if args[4] != 0 => {
                    let bytes = read_sockaddr(tracee, args[4] as u64);
                    let mut sockaddr = SockaddrStorage::from_bytes(&bytes);
                    if is_localhost(&sockaddr) {
                        let mut args_copy = args;
                        mod_port(
                            tracee,
                            true,
                            false,
                            true,
                            &mut sockaddr,
                            Some(&mut args_copy),
                        );
                    }
                }
                _ => {}
            }
            0
        }
        _ => 0,
    }
}

/// `read_data(tracee, &my_sockaddr, addr, sizeof(struct sockaddr_storage))`:
/// the C ignores the status and uses whatever the buffer holds, zeroed
/// here when the read fails.
fn read_sockaddr<T: PortTracee>(tracee: &mut T, addr: u64) -> Vec<u8> {
    tracee
        .read_data(addr, SockaddrStorage::SIZE)
        .unwrap_or_default()
}

/// A filtered syscall: the syscall and whether it also stops at its exit
/// (`FilteredSysnum`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct FilteredSysnum {
    /// The syscall.
    pub value: i32,
    /// `FILTER_SYSEXIT`.
    pub filter_sysexit: bool,
}

/// The syscalls handled by the extension (`filtered_sysnums[]`): the port is
/// switched at the enter stage and the arguments put back at the exit one.
pub fn filtered_sysnums() -> Vec<FilteredSysnum> {
    use sysnum_rs::sysnum::Sysnum;
    [
        Sysnum::bind,
        Sysnum::connect,
        Sysnum::socketcall,
        Sysnum::sendto,
        Sysnum::recvfrom,
    ]
    .into_iter()
    .map(|value| FilteredSysnum {
        value: value as i32,
        filter_sysexit: true,
    })
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    /// A tracee over a memory map, with the current and original registers.
    struct Fake {
        original: BTreeMap<u32, u64>,
        current: BTreeMap<u32, u64>,
        memory: BTreeMap<u64, Vec<u8>>,
        writes: Vec<(u64, Vec<u8>)>,
    }

    impl PortTracee for Fake {
        fn peek_reg(&mut self, original: bool, arg: u32) -> u64 {
            if original {
                self.original.get(&arg).copied().unwrap_or(0)
            } else {
                self.current.get(&arg).copied().unwrap_or(0)
            }
        }
        fn write_data(&mut self, dst: u64, data: &[u8]) -> Result<(), i32> {
            self.writes.push((dst, data.to_vec()));
            Ok(())
        }
        fn read_data(&mut self, addr: u64, size: usize) -> Result<Vec<u8>, i32> {
            let bytes = self.memory.get(&addr).cloned().unwrap_or_default();
            let mut out = bytes;
            out.resize(size, 0);
            Ok(out)
        }
    }

    /// A sockaddr_in: family, port (host order here), 127.0.0.1.
    fn sockaddr_in(port: u16, addr: [u8; 4]) -> Vec<u8> {
        let mut bytes = vec![0u8; SockaddrStorage::SIZE];
        bytes[0..2].copy_from_slice(&AF_INET.to_ne_bytes());
        bytes[2..4].copy_from_slice(&port.to_be_bytes());
        bytes[4..8].copy_from_slice(&addr);
        bytes
    }

    /// A sockaddr_in6: family, port, ::1 or another address.
    fn sockaddr_in6(port: u16, addr: [u8; 16]) -> Vec<u8> {
        let mut bytes = vec![0u8; SockaddrStorage::SIZE];
        bytes[0..2].copy_from_slice(&AF_INET6.to_ne_bytes());
        bytes[2..4].copy_from_slice(&port.to_be_bytes());
        bytes[8..24].copy_from_slice(&addr);
        bytes
    }

    fn tracee_with_sockaddr(sockaddr: &[u8]) -> Fake {
        let mut original = BTreeMap::new();
        original.insert(SYSARG_2, 0x2000);
        let mut current = BTreeMap::new();
        current.insert(SYSARG_2, 0x2000);
        let mut memory = BTreeMap::new();
        memory.insert(0x2000, sockaddr.to_vec());
        Fake {
            original,
            current,
            memory,
            writes: Vec::new(),
        }
    }

    #[test]
    fn localhost_is_recognized() {
        assert!(is_localhost(&SockaddrStorage::from_bytes(&sockaddr_in(
            80,
            [127, 0, 0, 1]
        ))));
        assert!(!is_localhost(&SockaddrStorage::from_bytes(&sockaddr_in(
            80,
            [10, 0, 0, 1]
        ))));
        let mut loopback6 = [0u8; 16];
        loopback6[15] = 1;
        assert!(is_localhost(&SockaddrStorage::from_bytes(&sockaddr_in6(
            80, loopback6
        ))));
        let mut other6 = [0u8; 16];
        other6[0] = 0x20;
        assert!(!is_localhost(&SockaddrStorage::from_bytes(&sockaddr_in6(
            80, other6
        ))));
        // An unknown family is never localhost.
        let mut other = vec![0u8; SockaddrStorage::SIZE];
        other[0..2].copy_from_slice(&1u16.to_ne_bytes());
        assert!(!is_localhost(&SockaddrStorage::from_bytes(&other)));
    }

    #[test]
    fn a_bind_on_a_reserved_port_is_switched() {
        let sockaddr = sockaddr_in(80, [0, 0, 0, 0]);
        let mut tracee = tracee_with_sockaddr(&sockaddr);
        assert_eq!(handle_sysenter_end(&mut tracee, pr_bind()), 0);
        // The sockaddr at SYSARG_2 was rewritten with port 80 + 2000.
        let (dst, written) = &tracee.writes[0];
        assert_eq!(*dst, 0x2000);
        assert_eq!(u16::from_be_bytes([written[2], written[3]]), 80 + 2000);
        // Only 8 bytes are written (the C writes sizeof(pointer)).
        assert_eq!(written.len(), 8);
    }

    #[test]
    fn a_bind_on_a_high_port_is_kept() {
        let sockaddr = sockaddr_in(8080, [0, 0, 0, 0]);
        let mut tracee = tracee_with_sockaddr(&sockaddr);
        handle_sysenter_end(&mut tracee, pr_bind());
        assert!(tracee.writes.is_empty());
    }

    #[test]
    fn a_connect_is_switched_only_for_localhost() {
        let sockaddr = sockaddr_in(80, [127, 0, 0, 1]);
        let mut tracee = tracee_with_sockaddr(&sockaddr);
        handle_sysenter_end(&mut tracee, pr_connect());
        assert_eq!(tracee.writes.len(), 1);
        assert_eq!(
            u16::from_be_bytes([tracee.writes[0].1[2], tracee.writes[0].1[3]]),
            2080
        );

        let sockaddr = sockaddr_in(80, [10, 0, 0, 5]);
        let mut tracee = tracee_with_sockaddr(&sockaddr);
        handle_sysenter_end(&mut tracee, pr_connect());
        assert!(tracee.writes.is_empty());
    }

    #[test]
    fn a_sendto_without_a_sockaddr_is_ignored() {
        let mut tracee = tracee_with_sockaddr(&sockaddr_in(80, [127, 0, 0, 1]));
        // SYSARG_5 is 0.
        handle_sysenter_end(&mut tracee, pr_sendto());
        assert!(tracee.writes.is_empty());

        // With a localhost sockaddr at SYSARG_5, it is switched.
        let mut tracee = tracee_with_sockaddr(&sockaddr_in(80, [127, 0, 0, 1]));
        tracee.original.insert(SYSARG_5, 0x2000);
        tracee.current.insert(SYSARG_5, 0x2000);
        handle_sysenter_end(&mut tracee, pr_sendto());
        assert_eq!(tracee.writes.len(), 1);
        assert_eq!(tracee.writes[0].0, 0x2000);
    }

    #[test]
    fn the_ipv6_port_is_switched_too() {
        let mut loopback6 = [0u8; 16];
        loopback6[15] = 1;
        let sockaddr = sockaddr_in6(443, loopback6);
        let mut tracee = tracee_with_sockaddr(&sockaddr);
        handle_sysenter_end(&mut tracee, pr_connect());
        assert_eq!(tracee.writes.len(), 1);
        assert_eq!(
            u16::from_be_bytes([tracee.writes[0].1[2], tracee.writes[0].1[3]]),
            443 + 2000
        );
    }

    #[test]
    fn socketcall_rewrites_the_argument_array() {
        // socketcall(SYS_BIND, args) with args[1] pointing at the sockaddr.
        let sockaddr = sockaddr_in(80, [0, 0, 0, 0]);
        let mut tracee = tracee_with_sockaddr(&sockaddr);
        tracee.original.insert(SYSARG_1, SYS_BIND as u64);
        tracee.original.insert(SYSARG_2, 0x3000);
        tracee.current.insert(SYSARG_2, 0x3000);
        let mut args = [0i64; 6];
        args[1] = 0x2000;
        let args_bytes: Vec<u8> = args.iter().flat_map(|arg| arg.to_ne_bytes()).collect();
        tracee.memory.insert(0x3000, args_bytes);

        handle_sysenter_end(&mut tracee, pr_socketcall());
        // The sockaddr, then the argument array.
        assert_eq!(tracee.writes.len(), 2);
        assert_eq!(tracee.writes[0].0, 0x2000);
        assert_eq!(
            u16::from_be_bytes([tracee.writes[0].1[2], tracee.writes[0].1[3]]),
            2080
        );
        assert_eq!(tracee.writes[1].0, 0x3000);
        assert_eq!(tracee.writes[1].1.len(), 48);
    }

    #[test]
    fn an_unrelated_syscall_does_nothing() {
        let mut tracee = tracee_with_sockaddr(&sockaddr_in(80, [0, 0, 0, 0]));
        assert_eq!(handle_sysenter_end(&mut tracee, 9999), 0);
        assert!(tracee.writes.is_empty());
        // recvfrom is filtered but not handled.
        assert_eq!(handle_sysenter_end(&mut tracee, pr_recvfrom()), 0);
        assert!(tracee.writes.is_empty());
    }
}
