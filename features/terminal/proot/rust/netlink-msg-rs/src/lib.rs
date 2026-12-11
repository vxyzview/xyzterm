//! Port of the rtnetlink replies proot forges in `syscall/enter.c`: when the
//! tracee's netlink socket is relayed to a fake one, proot answers the kernel
//! queries itself so `iproute2`, glibc and bubblewrap see a sane network.
//!
//! Ported here: the message builders (`nl_add_attr()`, `nl_build_link()`,
//! `nl_build_addr()`, `nl_build_done()`, `nl_build_error()`), the loopback
//! fallbacks, the prefix length and scope helpers, the request selector
//! (`nl_request_is_loopback()`) and the fake `sockaddr_nl`.
//!
//! Not ported here: the host interface enumeration and the route dump relay,
//! which read the host's sockets and the tracee's memory; they belong with the
//! syscall stage that owns those (`syscall-rs`).

#![forbid(unsafe_code)]

/// The netlink header length.
pub const NLMSG_HDRLEN: usize = 16;
/// The attribute header length.
pub const RTA_LENGTH0: usize = 4;

/// The message types used.
pub const RTM_NEWLINK: u16 = 16;
pub const RTM_NEWADDR: u16 = 20;
pub const NLMSG_ERROR: u16 = 2;
pub const NLMSG_DONE: u16 = 3;

/// The message flags used.
pub const NLM_F_MULTI: u16 = 0x2;

/// The interface flags used.
pub const IFF_UP: u32 = 0x1;
pub const IFF_BROADCAST: u32 = 0x2;
pub const IFF_LOOPBACK: u32 = 0x8;
pub const IFF_RUNNING: u32 = 0x40;
pub const IFF_LOWER_UP: u32 = 0x10000;

/// The address flags used.
pub const IFA_F_PERMANENT: u8 = 0x80;

/// The address scopes.
pub const RT_SCOPE_UNIVERSE: u8 = 0;
pub const RT_SCOPE_LINK: u8 = 253;
pub const RT_SCOPE_HOST: u8 = 254;

/// The hardware types.
pub const ARPHRD_LOOPBACK: u16 = 772;

/// The address families.
pub const AF_UNSPEC: u8 = 0;
pub const AF_INET: u8 = 2;
pub const AF_INET6: u8 = 10;

/// The interface name length, `IFNAMSIZ`.
pub const IFNAMSIZ: usize = 16;

/// The attribute types used.
pub const IFLA_IFNAME: u16 = 3;
pub const IFLA_MTU: u16 = 4;
pub const IFLA_TXQLEN: u16 = 13;
pub const IFLA_OPERSTATE: u16 = 16;
pub const IFLA_ADDRESS: u16 = 1;
pub const IFLA_BROADCAST: u16 = 2;
pub const IFA_ADDRESS: u16 = 1;
pub const IFA_LOCAL: u16 = 2;
pub const IFA_LABEL: u16 = 3;

/// `NLMSG_ALIGN(len)`: header and payloads are word aligned.
pub fn nlmsg_align(length: usize) -> usize {
    (length + 3) & !3
}

/// `RTA_ALIGN(len)`.
pub fn rta_align(length: usize) -> usize {
    (length + 3) & !3
}

/// `RTA_LENGTH(len)`: the attribute header plus the data.
pub fn rta_length(length: usize) -> usize {
    RTA_LENGTH0 + length
}

/// `RTA_SPACE(len)`: the aligned attribute length.
pub fn rta_space(length: usize) -> usize {
    rta_align(rta_length(length))
}

/// Port of `nl_add_attr()`: append one `rtattr` of `data` to `buf` at `off`,
/// zero padding the alignment, or leave `buf` alone when it doesn't fit.
/// Returns the new offset.
pub fn nl_add_attr(buf: &mut [u8], off: usize, max: usize, r#type: u16, data: &[u8]) -> usize {
    let space = rta_space(data.len());
    if off + space > max {
        return off;
    }

    // struct rtattr { uint16_t rta_len; uint16_t rta_type; }
    let len = rta_length(data.len());
    buf[off..off + 2].copy_from_slice(&(len as u16).to_ne_bytes());
    buf[off + 2..off + 4].copy_from_slice(&r#type.to_ne_bytes());
    buf[off + 4..off + 4 + data.len()].copy_from_slice(data);
    // The C memsets the padding after RTA_LENGTH(dlen).
    if space > len {
        buf[off + len..off + space].fill(0);
    }
    off + space
}

/// Port of `nl_build_link()`: append an RTM_NEWLINK message describing one
/// interface, so `iproute2`/glibc see a well-formed link. `hwaddr` and
/// `hwlen` are the hardware address (none when empty).
#[allow(clippy::too_many_arguments)]
pub fn nl_build_link(
    buf: &mut [u8],
    off: usize,
    max: usize,
    seq: u32,
    pid: u32,
    nlflags: u16,
    ifindex: i32,
    iftype: u16,
    ifflags: u32,
    mtu: u32,
    name: &str,
    hwaddr: &[u8],
) -> usize {
    let start = off;
    let txqlen: u32 = 1000;
    let operstate: u8 = if ifflags & IFF_UP != 0 { 6 } else { 2 }; // IF_OPER_UP : _DOWN

    // struct ifinfomsg { unsigned char ifi_family; unsigned char __ifi_pad;
    //   unsigned short ifi_type; int ifi_index; unsigned ifi_flags;
    //   unsigned ifi_change; }
    const IFINFOMSG_LEN: usize = 16;
    if start + NLMSG_HDRLEN + nlmsg_align(IFINFOMSG_LEN) > max {
        return start;
    }

    let mut ifi = [0u8; IFINFOMSG_LEN];
    ifi[0] = AF_UNSPEC;
    ifi[2..4].copy_from_slice(&iftype.to_ne_bytes());
    ifi[4..8].copy_from_slice(&ifindex.to_ne_bytes());
    let mut flags = ifflags;
    if ifflags & IFF_RUNNING != 0 {
        flags |= IFF_LOWER_UP;
    }
    ifi[8..12].copy_from_slice(&flags.to_ne_bytes());
    // ifi_change stays 0.

    let mut off = start + NLMSG_HDRLEN;
    buf[off..off + IFINFOMSG_LEN].copy_from_slice(&ifi);
    off += nlmsg_align(IFINFOMSG_LEN);

    off = nl_add_attr(buf, off, max, IFLA_IFNAME, &cstring(name));
    off = nl_add_attr(buf, off, max, IFLA_MTU, &mtu.to_ne_bytes());
    off = nl_add_attr(buf, off, max, IFLA_TXQLEN, &txqlen.to_ne_bytes());
    off = nl_add_attr(buf, off, max, IFLA_OPERSTATE, &operstate.to_ne_bytes());
    if !hwaddr.is_empty() {
        let brd = if iftype == ARPHRD_LOOPBACK {
            0x00
        } else {
            0xff
        };
        let broadcast = vec![brd; hwaddr.len()];
        off = nl_add_attr(buf, off, max, IFLA_ADDRESS, hwaddr);
        off = nl_add_attr(buf, off, max, IFLA_BROADCAST, &broadcast);
    }

    let len = off - start;
    write_nlmsghdr(buf, start, len, RTM_NEWLINK, nlflags, seq, pid);
    start + nlmsg_align(len)
}

/// Port of `nl_build_addr()`: append an RTM_NEWADDR message for one address
/// on interface `ifindex`, labelled `label` (IPv4 only).
#[allow(clippy::too_many_arguments)]
pub fn nl_build_addr(
    buf: &mut [u8],
    off: usize,
    max: usize,
    seq: u32,
    pid: u32,
    nlflags: u16,
    family: u8,
    ifindex: i32,
    addr: &[u8],
    prefixlen: u8,
    scope: u8,
    label: Option<&str>,
) -> usize {
    let start = off;

    // struct ifaddrmsg { unsigned char ifa_family; unsigned char ifa_prefixlen;
    //   unsigned char ifa_flags; unsigned char ifa_scope; unsigned ifa_index; }
    const IFADDRMSG_LEN: usize = 8;
    if start + NLMSG_HDRLEN + nlmsg_align(IFADDRMSG_LEN) > max {
        return start;
    }

    let mut ifa = [0u8; IFADDRMSG_LEN];
    ifa[0] = family;
    ifa[1] = prefixlen;
    ifa[2] = IFA_F_PERMANENT;
    ifa[3] = scope;
    ifa[4..8].copy_from_slice(&ifindex.to_ne_bytes());

    let mut off = start + NLMSG_HDRLEN;
    buf[off..off + IFADDRMSG_LEN].copy_from_slice(&ifa);
    off += nlmsg_align(IFADDRMSG_LEN);

    off = nl_add_attr(buf, off, max, IFA_ADDRESS, addr);
    off = nl_add_attr(buf, off, max, IFA_LOCAL, addr);
    if family == AF_INET {
        if let Some(label) = label {
            off = nl_add_attr(buf, off, max, IFA_LABEL, &cstring(label));
        }
    }

    let len = off - start;
    write_nlmsghdr(buf, start, len, RTM_NEWADDR, nlflags, seq, pid);
    start + nlmsg_align(len)
}

/// Port of `nl_build_done()`: append an NLMSG_DONE terminator, the canonical
/// end-of-dump marker.
pub fn nl_build_done(buf: &mut [u8], off: usize, max: usize, seq: u32, pid: u32) -> usize {
    let error: i32 = 0;
    let len = NLMSG_HDRLEN + std::mem::size_of::<i32>();
    if off + nlmsg_align(len) > max {
        return off;
    }
    buf[off + NLMSG_HDRLEN..off + NLMSG_HDRLEN + 4].copy_from_slice(&error.to_ne_bytes());
    write_nlmsghdr(buf, off, len, NLMSG_DONE, NLM_F_MULTI, seq, pid);
    off + nlmsg_align(len)
}

/// Port of `nl_build_error()`: append an NLMSG_ERROR reply carrying `error`
/// (0 is the success ack bubblewrap's loopback setup expects).
pub fn nl_build_error(
    buf: &mut [u8],
    off: usize,
    max: usize,
    seq: u32,
    pid: u32,
    error: i32,
) -> usize {
    // struct nlmsgerr { int error; struct nlmsghdr msg; }: 4 + 16, the
    // header of the original request zeroed.
    const NLMSGERRLEN: usize = 4 + NLMSG_HDRLEN;
    let len = NLMSG_HDRLEN + NLMSGERRLEN;
    if off + nlmsg_align(len) > max {
        return off;
    }
    buf[off + NLMSG_HDRLEN..off + NLMSG_HDRLEN + 4].copy_from_slice(&error.to_ne_bytes());
    // err.msg is the zeroed header of the original request.
    for byte in &mut buf[off + NLMSG_HDRLEN + 4..off + NLMSG_HDRLEN + NLMSGERRLEN] {
        *byte = 0;
    }
    write_nlmsghdr(buf, off, len, NLMSG_ERROR, 0, seq, pid);
    off + nlmsg_align(len)
}

/// The fields of `struct nlmsghdr`.
fn write_nlmsghdr(
    buf: &mut [u8],
    at: usize,
    len: usize,
    r#type: u16,
    flags: u16,
    seq: u32,
    pid: u32,
) {
    // struct nlmsghdr { __u32 nlmsg_len; __u16 nlmsg_type; __u16 nlmsg_flags;
    //   __u32 nlmsg_seq; __u32 nlmsg_pid; }
    buf[at..at + 4].copy_from_slice(&(len as u32).to_ne_bytes());
    buf[at + 4..at + 6].copy_from_slice(&r#type.to_ne_bytes());
    buf[at + 6..at + 8].copy_from_slice(&flags.to_ne_bytes());
    buf[at + 8..at + 12].copy_from_slice(&seq.to_ne_bytes());
    buf[at + 12..at + 16].copy_from_slice(&pid.to_ne_bytes());
}

/// Port of `nl_request_is_loopback()`: whether a single (non-dump)
/// RTM_GETLINK request refers to the loopback interface, either naming "lo"
/// via IFLA_IFNAME or asking by ifi_index 0/1.
pub fn nl_request_is_loopback(req: &[u8]) -> bool {
    // struct ifinfomsg: 16 bytes, after the header.
    const IFINFOMSG_LEN: usize = 16;
    let mut off = NLMSG_HDRLEN;
    if req.len() < off + IFINFOMSG_LEN {
        return true; // no selector
    }

    let ifi = &req[off..off + IFINFOMSG_LEN];
    let ifindex = i32::from_ne_bytes(ifi[4..8].try_into().unwrap());

    off += nlmsg_align(IFINFOMSG_LEN);
    let mut name: Option<Vec<u8>> = None;
    while off + 4 <= req.len() {
        // struct rtattr { uint16_t rta_len; uint16_t rta_type; }
        let rlen = u16::from_ne_bytes(req[off..off + 2].try_into().unwrap()) as usize;
        let rtype = u16::from_ne_bytes(req[off + 2..off + 4].try_into().unwrap());
        if rlen < rta_length(0) || off + rlen > req.len() {
            break;
        }
        if rtype == IFLA_IFNAME {
            let dlen = rlen - rta_length(0);
            let cpy = dlen.min(IFNAMSIZ - 1);
            let mut buffer = req[off + rta_length(0)..off + rta_length(0) + cpy].to_vec();
            buffer.push(0);
            name = Some(buffer);
        }
        off += rta_align(rlen);
    }

    match name {
        Some(name) => name.split(|&byte| byte == 0).next() == Some(b"lo"),
        None => ifindex == 0 || ifindex == 1,
    }
}

/// Port of `nl_prefixlen()`: the prefix length (CIDR) of a contiguous
/// network mask of `len` bytes.
pub fn nl_prefixlen(mask: &[u8]) -> u8 {
    let mut bits = 0u8;
    for &byte in mask {
        let mut b = byte;
        if b == 0xff {
            bits += 8;
            continue;
        }
        while b & 0x80 != 0 {
            bits += 1;
            b <<= 1;
        }
        break;
    }
    bits
}

/// Port of `nl_addr_scope()`: the rtnetlink address scope for `addr`
/// (host / link / universe).
pub fn nl_addr_scope(family: u8, addr: &[u8]) -> u8 {
    if family == AF_INET {
        if addr.first() == Some(&127) {
            return RT_SCOPE_HOST; // 127/8
        }
        if addr.first() == Some(&169) && addr.get(1) == Some(&254) {
            return RT_SCOPE_LINK; // 169.254/16
        }
        RT_SCOPE_UNIVERSE
    } else {
        const LOOP: [u8; 16] = [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1];
        let mut padded = [0u8; 16];
        let n = addr.len().min(16);
        padded[..n].copy_from_slice(&addr[..n]);
        if padded == LOOP {
            return RT_SCOPE_HOST; // ::1
        }
        if addr.first() == Some(&0xfe)
            && matches!(addr.get(1), Some(second) if second & 0xc0 == 0x80)
        {
            return RT_SCOPE_LINK; // fe80::/10
        }
        RT_SCOPE_UNIVERSE
    }
}

/// The hardcoded loopback link, the fallback when the host interfaces can't
/// be enumerated.
pub fn nl_build_loopback_link(
    buf: &mut [u8],
    off: usize,
    max: usize,
    seq: u32,
    pid: u32,
    nlflags: u16,
) -> usize {
    nl_build_link(
        buf,
        off,
        max,
        seq,
        pid,
        nlflags,
        1,
        ARPHRD_LOOPBACK,
        IFF_UP | IFF_LOOPBACK | IFF_RUNNING,
        65536,
        "lo",
        &[0; 6],
    )
}

/// The hardcoded loopback addresses, the fallback.
pub fn nl_build_loopback_addr(
    buf: &mut [u8],
    off: usize,
    max: usize,
    seq: u32,
    pid: u32,
    family: u8,
    nlflags: u16,
) -> usize {
    const V4: [u8; 4] = [127, 0, 0, 1];
    const V6: [u8; 16] = [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1];
    if family == AF_INET6 {
        nl_build_addr(
            buf,
            off,
            max,
            seq,
            pid,
            nlflags,
            AF_INET6,
            1,
            &V6,
            128,
            RT_SCOPE_HOST,
            None,
        )
    } else {
        nl_build_addr(
            buf,
            off,
            max,
            seq,
            pid,
            nlflags,
            AF_INET,
            1,
            &V4,
            8,
            RT_SCOPE_HOST,
            Some("lo"),
        )
    }
}

/// `struct sockaddr_nl` as the C writes it for a fake socket: family,
/// padding, port id, groups.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct SockaddrNl {
    pub nl_pid: u32,
}

impl SockaddrNl {
    /// The bytes of `struct sockaddr_nl` (`sa_family_t nl_family;
    /// unsigned short nl_pad; __u32 nl_pid; __u32 nl_groups;`).
    pub fn to_bytes(self) -> [u8; 12] {
        let mut bytes = [0u8; 12];
        bytes[0..2].copy_from_slice(&(AF_NETLINK as u16).to_ne_bytes());
        bytes[4..8].copy_from_slice(&self.nl_pid.to_ne_bytes());
        bytes
    }
}

/// `AF_NETLINK`.
pub const AF_NETLINK: u8 = 16;

/// Port of the arithmetic of `write_fake_netlink_sockname()`: given the
/// caller's buffer size, the bytes to write into the address buffer and the
/// size the kernel reports back. `nl_pid` is the socket's own port id when
/// naming the socket, 0 for the source address of a received message.
pub fn fake_netlink_sockname(in_size: u32, nl_pid: u32) -> ([u8; 12], u32) {
    let address = SockaddrNl { nl_pid }.to_bytes();
    let copy = in_size.min(address.len() as u32) as usize;
    let mut written = [0u8; 12];
    written[..copy].copy_from_slice(&address[..copy]);
    // Linux semantics: the size always reflects the real address length,
    // even when the caller's buffer was too small.
    (written, address.len() as u32)
}

/// A NUL-terminated byte string, as the C passes `strlen(name) + 1`.
fn cstring(text: &str) -> Vec<u8> {
    let mut bytes = text.as_bytes().to_vec();
    bytes.push(0);
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Read one nlmsghdr at `at`.
    fn header(buf: &[u8], at: usize) -> (u32, u16, u16, u32, u32) {
        (
            u32::from_ne_bytes(buf[at..at + 4].try_into().unwrap()),
            u16::from_ne_bytes(buf[at + 4..at + 6].try_into().unwrap()),
            u16::from_ne_bytes(buf[at + 6..at + 8].try_into().unwrap()),
            u32::from_ne_bytes(buf[at + 8..at + 12].try_into().unwrap()),
            u32::from_ne_bytes(buf[at + 12..at + 16].try_into().unwrap()),
        )
    }

    #[test]
    fn an_attribute_is_padded() {
        let mut buf = [0u8; 32];
        let off = nl_add_attr(&mut buf, 0, 32, IFLA_MTU, &[0; 4]);
        assert_eq!(off, 8);
        assert_eq!(u16::from_ne_bytes(buf[0..2].try_into().unwrap()), 8);
        assert_eq!(u16::from_ne_bytes(buf[2..4].try_into().unwrap()), IFLA_MTU);

        // 5 bytes of data: RTA_LENGTH = 9, RTA_SPACE = 12.
        let mut buf = [0u8; 32];
        let off = nl_add_attr(&mut buf, 0, 32, IFLA_IFNAME, b"eth0\0");
        assert_eq!(off, 12);
        assert_eq!(u16::from_ne_bytes(buf[0..2].try_into().unwrap()), 9);
        assert_eq!(&buf[4..9], b"eth0\0");
        assert_eq!(&buf[9..12], &[0, 0, 0]);
    }

    #[test]
    fn an_attribute_that_does_not_fit_is_dropped() {
        let mut buf = [0u8; 8];
        assert_eq!(nl_add_attr(&mut buf, 4, 8, IFLA_MTU, &[0; 4]), 4);
    }

    #[test]
    fn a_link_message_is_well_formed() {
        let mut buf = [0u8; 512];
        let off = nl_build_link(
            &mut buf,
            0,
            512,
            7,
            42,
            0,
            2,
            1,
            IFF_UP | IFF_BROADCAST | IFF_RUNNING,
            1500,
            "eth0",
            &[1, 2, 3, 4, 5, 6],
        );
        let (len, kind, flags, seq, pid) = header(&buf, 0);
        assert_eq!(kind, RTM_NEWLINK);
        assert_eq!(seq, 7);
        assert_eq!(pid, 42);
        assert_eq!(flags, 0);
        assert_eq!(len as usize, off.min(len as usize));
        assert_eq!(off % 4, 0);
        // The ifinfomsg: family AF_UNSPEC, type 1, index 2, flags with
        // IFF_LOWER_UP (RUNNING is set), change 0.
        assert_eq!(buf[16], AF_UNSPEC);
        assert_eq!(u16::from_ne_bytes(buf[18..20].try_into().unwrap()), 1);
        assert_eq!(i32::from_ne_bytes(buf[20..24].try_into().unwrap()), 2);
        let ifflags = u32::from_ne_bytes(buf[24..28].try_into().unwrap());
        assert_eq!(ifflags, IFF_UP | IFF_BROADCAST | IFF_RUNNING | IFF_LOWER_UP);
        assert_eq!(u32::from_ne_bytes(buf[28..32].try_into().unwrap()), 0);
    }

    #[test]
    fn a_link_message_does_not_fit() {
        let mut buf = [0u8; 8];
        assert_eq!(
            nl_build_link(&mut buf, 0, 8, 0, 0, 0, 1, 1, 0, 1500, "lo", &[]),
            0
        );
    }

    #[test]
    fn an_addr_message_is_well_formed() {
        let mut buf = [0u8; 512];
        let off = nl_build_addr(
            &mut buf,
            0,
            512,
            3,
            9,
            NLM_F_MULTI,
            AF_INET,
            1,
            &[127, 0, 0, 1],
            8,
            RT_SCOPE_HOST,
            Some("lo"),
        );
        let (len, kind, flags, seq, pid) = header(&buf, 0);
        assert_eq!(kind, RTM_NEWADDR);
        assert_eq!(flags, NLM_F_MULTI);
        assert_eq!(seq, 3);
        assert_eq!(pid, 9);
        assert_eq!(len as usize, off);
        // ifaddrmsg.
        assert_eq!(buf[16], AF_INET);
        assert_eq!(buf[17], 8);
        assert_eq!(buf[18], IFA_F_PERMANENT);
        assert_eq!(buf[19], RT_SCOPE_HOST);
        assert_eq!(i32::from_ne_bytes(buf[20..24].try_into().unwrap()), 1);
    }

    #[test]
    fn an_ipv6_addr_has_no_label() {
        let mut buf = [0u8; 512];
        let off = nl_build_addr(
            &mut buf,
            0,
            512,
            1,
            1,
            0,
            AF_INET6,
            1,
            &[0; 16],
            128,
            RT_SCOPE_HOST,
            Some("ignored"),
        );
        // header + ifaddrmsg + 2 attributes of 20 bytes each.
        assert_eq!(off, 16 + 8 + 20 + 20);
    }

    #[test]
    fn the_terminators_are_appended() {
        let mut buf = [0u8; 128];
        let off = nl_build_done(&mut buf, 0, 128, 5, 6);
        let (len, kind, flags, seq, _pid) = header(&buf, 0);
        assert_eq!(kind, NLMSG_DONE);
        assert_eq!(flags, NLM_F_MULTI);
        assert_eq!(seq, 5);
        assert_eq!(len, 20);
        assert_eq!(off, 20);

        let off = nl_build_error(&mut buf, 0, 128, 5, 6, -19);
        let (len, kind, flags, _, _) = header(&buf, 0);
        assert_eq!(kind, NLMSG_ERROR);
        assert_eq!(flags, 0);
        assert_eq!(len, 36);
        assert_eq!(i32::from_ne_bytes(buf[16..20].try_into().unwrap()), -19);
        assert_eq!(off, 36);
    }

    #[test]
    fn a_short_selector_is_loopback() {
        assert!(nl_request_is_loopback(&[0; NLMSG_HDRLEN]));
    }

    #[test]
    fn the_selector_reads_the_index_or_the_name() {
        // No attributes: the index decides.
        let mut req = vec![0u8; NLMSG_HDRLEN + 16];
        req[20..24].copy_from_slice(&0i32.to_ne_bytes());
        assert!(nl_request_is_loopback(&req));
        req[20..24].copy_from_slice(&2i32.to_ne_bytes());
        assert!(!nl_request_is_loopback(&req));

        // IFLA_IFNAME = "lo" wins over the index.
        let mut req = vec![0u8; NLMSG_HDRLEN + 16 + 8];
        req[20..24].copy_from_slice(&5i32.to_ne_bytes());
        let attr = NLMSG_HDRLEN + 16;
        req[attr..attr + 2].copy_from_slice(&7u16.to_ne_bytes());
        req[attr + 2..attr + 4].copy_from_slice(&IFLA_IFNAME.to_ne_bytes());
        req[attr + 4..attr + 7].copy_from_slice(b"lo\0");
        assert!(nl_request_is_loopback(&req));
        req[attr + 4..attr + 7].copy_from_slice(b"eth");
        assert!(!nl_request_is_loopback(&req));
    }

    #[test]
    fn a_broken_attribute_stops_the_scan() {
        let mut req = vec![0u8; NLMSG_HDRLEN + 16 + 8];
        let attr = NLMSG_HDRLEN + 16;
        req[attr..attr + 2].copy_from_slice(&1u16.to_ne_bytes()); // too short
        req[attr + 2..attr + 4].copy_from_slice(&IFLA_IFNAME.to_ne_bytes());
        req[20..24].copy_from_slice(&1i32.to_ne_bytes());
        assert!(nl_request_is_loopback(&req));
    }

    #[test]
    fn the_prefix_length_counts_the_leading_bits() {
        assert_eq!(nl_prefixlen(&[0xff, 0xff, 0xff, 0]), 24);
        assert_eq!(nl_prefixlen(&[0xff, 0x80]), 9);
        assert_eq!(nl_prefixlen(&[0]), 0);
        // Only a 0xff byte continues past the first one.
        assert_eq!(nl_prefixlen(&[0xfe, 0x80]), 7);
        assert_eq!(nl_prefixlen(&[]), 0);
    }

    #[test]
    fn the_scopes_follow_the_addresses() {
        assert_eq!(nl_addr_scope(AF_INET, &[127, 0, 0, 1]), RT_SCOPE_HOST);
        assert_eq!(nl_addr_scope(AF_INET, &[169, 254, 1, 1]), RT_SCOPE_LINK);
        assert_eq!(nl_addr_scope(AF_INET, &[10, 0, 0, 1]), RT_SCOPE_UNIVERSE);
        let mut loop6 = [0u8; 16];
        loop6[15] = 1;
        assert_eq!(nl_addr_scope(AF_INET6, &loop6), RT_SCOPE_HOST);
        assert_eq!(
            nl_addr_scope(
                AF_INET6,
                &[0xfe, 0x80, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1]
            ),
            RT_SCOPE_LINK
        );
        assert_eq!(
            nl_addr_scope(
                AF_INET6,
                &[0x20, 0x01, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1]
            ),
            RT_SCOPE_UNIVERSE
        );
    }

    #[test]
    fn the_loopback_messages_are_the_expected_ones() {
        let mut buf = [0u8; 512];
        let off = nl_build_loopback_link(&mut buf, 0, 512, 1, 1, NLM_F_MULTI);
        assert!(off > NLMSG_HDRLEN);
        let ifflags = u32::from_ne_bytes(buf[24..28].try_into().unwrap());
        assert_eq!(ifflags, IFF_UP | IFF_LOOPBACK | IFF_RUNNING | IFF_LOWER_UP);

        let off4 = nl_build_loopback_addr(&mut buf, 0, 512, 1, 1, AF_INET, 0);
        assert!(off4 > NLMSG_HDRLEN);
        let off6 = nl_build_loopback_addr(&mut buf, 0, 512, 1, 1, AF_INET6, 0);
        assert!(off6 > NLMSG_HDRLEN);
    }

    #[test]
    fn the_fake_sockname_reports_the_real_length() {
        let (written, size) = fake_netlink_sockname(12, 42);
        assert_eq!(size, 12);
        assert_eq!(
            u16::from_ne_bytes(written[0..2].try_into().unwrap()),
            AF_NETLINK as u16
        );
        assert_eq!(u32::from_ne_bytes(written[4..8].try_into().unwrap()), 42);

        // A small caller buffer: only that many bytes are written, but the
        // reported size is the full one.
        let (written, size) = fake_netlink_sockname(4, 0);
        assert_eq!(size, 12);
        assert_eq!(&written[4..], &[0; 8]);
    }
}
