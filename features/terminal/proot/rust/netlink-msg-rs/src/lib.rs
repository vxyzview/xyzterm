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

/// Port of `nl_request_link_target()`: the interface a single (non-dump)
/// RTM_GETLINK asks for, as its `ifi_index` plus the `IFLA_IFNAME` it may
/// carry (empty when there is none).
pub fn nl_request_link_target(req: &[u8]) -> (i32, Vec<u8>) {
    // struct ifinfomsg: 16 bytes, after the header.
    const IFINFOMSG_LEN: usize = 16;
    let mut name = Vec::new();
    let mut off = NLMSG_HDRLEN;
    if req.len() < off + IFINFOMSG_LEN {
        return (0, name);
    }

    let ifi = &req[off..off + IFINFOMSG_LEN];
    let ifindex = i32::from_ne_bytes(ifi[4..8].try_into().unwrap());

    off += nlmsg_align(IFINFOMSG_LEN);
    while off + 4 <= req.len() {
        let rlen = u16::from_ne_bytes(req[off..off + 2].try_into().unwrap()) as usize;
        let rtype = u16::from_ne_bytes(req[off + 2..off + 4].try_into().unwrap());
        if rlen < rta_length(0) || off + rlen > req.len() {
            break;
        }
        if rtype == IFLA_IFNAME {
            let dlen = rlen - rta_length(0);
            let cpy = dlen.min(IFNAMSIZ - 1);
            name = req[off + rta_length(0)..off + rta_length(0) + cpy].to_vec();
            name.push(0);
        }
        off += rta_align(rlen);
    }

    (ifindex, name)
}

/// One interface as `getifaddrs(3)` reports it, gathered by the host.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct HostLink {
    pub name: Vec<u8>,
    pub ifindex: i32,
    /// `ARPHRD_*`.
    pub iftype: u16,
    pub ifflags: u32,
    pub mtu: u32,
    pub hwaddr: Vec<u8>,
}

/// Port of `build_host_links()`: build RTM_NEWLINK messages for the
/// `links` the host exposes, into `out` from `off`.  A `dump` emits every
/// interface; a single get only the one matching `want_name` (when given)
/// or `want_index`.  Returns the new offset and the number built.
#[allow(clippy::too_many_arguments)]
pub fn build_host_links(
    out: &mut [u8],
    off: usize,
    max: usize,
    seq: u32,
    pid: u32,
    links: &[HostLink],
    want_name: Option<&[u8]>,
    want_index: i32,
    dump: bool,
) -> (usize, usize) {
    let mut off = off;
    let mut built = 0;

    for link in links {
        if !dump {
            match want_name {
                Some(name) if !name.is_empty() => {
                    // strcmp: equal up to and including the final NUL.
                    if name != link.name.as_slice() {
                        continue;
                    }
                }
                _ => {
                    if want_index > 0 && link.ifindex != want_index {
                        continue;
                    }
                }
            }
        }

        if off + 256 > max {
            break;
        }
        let name = String::from_utf8_lossy(&link.name)
            .trim_end_matches('\0')
            .to_string();
        off = nl_build_link(
            out,
            off,
            max,
            seq,
            pid,
            if dump { NLM_F_MULTI } else { 0 },
            link.ifindex,
            link.iftype,
            link.ifflags,
            link.mtu,
            &name,
            &link.hwaddr,
        );
        built += 1;
        if !dump {
            break;
        }
    }

    (off, built)
}

/// One address as `getifaddrs(3)` reports it.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct HostAddr {
    pub name: Vec<u8>,
    pub ifindex: i32,
    pub family: u8,
    pub addr: Vec<u8>,
    /// The network mask, when there is one.
    pub mask: Option<Vec<u8>>,
}

/// Port of `build_host_addrs()`: build RTM_NEWADDR messages for the
/// `addrs` the host exposes (filtered to `want_family` unless `AF_UNSPEC`),
/// into `out` from `off`.  Returns the new offset and the number built.
#[allow(clippy::too_many_arguments)]
pub fn build_host_addrs(
    out: &mut [u8],
    off: usize,
    max: usize,
    seq: u32,
    pid: u32,
    addrs: &[HostAddr],
    want_family: u8,
    dump: bool,
) -> (usize, usize) {
    let mut off = off;
    let mut built = 0;

    for addr in addrs {
        if addr.family != AF_INET && addr.family != AF_INET6 {
            continue;
        }
        if want_family != AF_UNSPEC && addr.family != want_family {
            continue;
        }

        let addrlen = addr.addr.len();
        let prefixlen = match &addr.mask {
            Some(mask) => nl_prefixlen(mask),
            None => {
                if addr.family == AF_INET {
                    32
                } else {
                    128
                }
            }
        };
        let scope = nl_addr_scope(addr.family, &addr.addr);
        let name = String::from_utf8_lossy(&addr.name)
            .trim_end_matches('\0')
            .to_string();

        if off + 256 > max {
            break;
        }
        off = nl_build_addr(
            out,
            off,
            max,
            seq,
            pid,
            if dump { NLM_F_MULTI } else { 0 },
            addr.family,
            addr.ifindex,
            &addr.addr[..addrlen.min(if addr.family == AF_INET { 4 } else { 16 })],
            prefixlen,
            scope,
            Some(&name),
        );
        built += 1;
    }

    (off, built)
}

/// The result of a host's AF_NETLINK probe, as the C caches it in
/// `host_blocks_af_netlink()`'s `cached` static.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum NetlinkProbe {
    /// Nothing probed yet.
    #[default]
    Unknown,
    Allowed,
    Blocked,
}

/// What the probe saw, for the C's `blocked_op` / `saved_errno`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum NetlinkBlock {
    /// `socket()` was denied.
    Socket(i32),
    /// `bind()` was denied.
    Bind(i32),
    /// `sendto()` was denied (the errno is EACCES or EPERM).
    Sendto(i32),
}

/// Port of `host_blocks_af_netlink()`: whether the host denies AF_NETLINK
/// sockets, so PRoot has to substitute them.
///
/// `cached` is the C's static probe result; `probe` runs the probe (the
/// caller mirrors what bubblewrap's loopback_setup() does: socket() then
/// bind() with nl_groups == 0, then a RTM_NEWADDR send, which LSMs may
/// deny per message type) and returns what was denied, if anything.
/// Returns whether AF_NETLINK is blocked, and sets `cached`.
pub fn host_blocks_af_netlink<F>(cached: &mut NetlinkProbe, probe: F) -> bool
where
    F: FnOnce() -> Option<NetlinkBlock>,
{
    if *cached != NetlinkProbe::Unknown {
        return *cached == NetlinkProbe::Blocked;
    }

    match probe() {
        Some(_blocked) => {
            *cached = NetlinkProbe::Blocked;
            true
        }
        None => {
            *cached = NetlinkProbe::Allowed;
            false
        }
    }
}

/// What answering a request needs besides the request itself: the socket's
/// port ID, the host's interfaces and addresses, and the relayed route dump.
#[derive(Clone, Copy, Debug, Default)]
pub struct RequestContext<'a> {
    pub port_id: u32,
    pub host_links: &'a [HostLink],
    pub host_addrs: &'a [HostAddr],
    pub route_dump: Option<usize>,
}

/// Port of `build_fake_netlink_reply()` (`syscall/enter.c`): read the first
/// bytes of the request the tracee sends from `buf_addr` (`buf_len` bytes),
/// as far as the reply depends on them, and answer it, see
/// [`answer_fake_netlink_request`].
///
/// `read_data(address, length)` reads the tracee's memory.
pub fn build_fake_netlink_reply(
    buf_addr: u64,
    buf_len: u64,
    read_data: impl FnOnce(u64, usize) -> Option<Vec<u8>>,
    out: &mut [u8],
    max: usize,
    request: &RequestContext,
) -> usize {
    /// `sizeof(struct nlmsghdr)`.
    const NLMSG_HDRLEN: usize = 16;
    /// `sizeof(req)`, the C's stack buffer.
    const REQ_SIZE: usize = 256;

    let mut req = Vec::new();
    if buf_addr != 0 && buf_len as usize >= NLMSG_HDRLEN {
        let req_len = (buf_len as usize).min(REQ_SIZE);
        req = read_data(buf_addr, req_len).unwrap_or_default();
    }

    answer_fake_netlink_request(
        &req,
        out,
        max,
        request.port_id,
        request.host_links,
        request.host_addrs,
        request.route_dump,
    )
}

/// Port of `read_fake_netlink_requests()` (`syscall/enter.c`): answer the
/// requests the tracees wrote on the fake socket with write(2) & co., which
/// went to its peer. Each answer replaces the pending reply, as for a
/// request sent with sendto(2), so the latest request is the one answered.
/// The kernel would answer the datagrams shorter than a message with
/// nothing.
///
/// `read_peer(buffer)` reads one datagram from the peer (returning its size,
/// `None` when there is none left), and `answer(req)` answers it.
pub fn read_fake_netlink_requests(
    mut read_peer: impl FnMut(&mut [u8]) -> Option<usize>,
    mut answer: impl FnMut(&[u8]),
) {
    /// `sizeof(struct nlmsghdr)`.
    const NLMSG_HDRLEN: usize = 16;

    let mut req = [0u8; 256];
    while let Some(size) = read_peer(&mut req) {
        if size >= NLMSG_HDRLEN {
            answer(&req[..size]);
        }
    }
}

/// Port of `msghdr_first_iovec()`: fetch the base address and length of
/// the first iovec of the struct msghdr at `msghdr_addr` in the tracee's
/// memory, which is where the netlink callers we care about put their
/// (single) message.  Returns `None` if there's no such segment.
///
/// struct msghdr layout (Linux, both ABIs):
///   word  msg_name
///   u32   msg_namelen  (followed by pad to word align)
///   word  msg_iov
///   word  msg_iovlen
///   ...
///
/// `peek_word(addr)` reads a word from the tracee, `None` on failure.
pub fn msghdr_first_iovec<P>(
    msghdr_addr: u64,
    word_size: usize,
    mut peek_word: P,
) -> Option<(u64, u64)>
where
    P: FnMut(u64) -> Option<u64>,
{
    if msghdr_addr == 0 {
        return None;
    }

    let w = word_size as u64;
    let iov_ptr = peek_word(msghdr_addr + 2 * w)?;
    let iov_count = peek_word(msghdr_addr + 3 * w)?;
    if iov_ptr == 0 || iov_count == 0 {
        return None;
    }

    let base = peek_word(iov_ptr)?;
    let len = peek_word(iov_ptr + w)?;
    Some((base, len))
}

/// The size of the C `MAX_FAKE_NETLINK_REPLY` buffer.
pub const MAX_FAKE_NETLINK_REPLY: usize = 8192;

/// The size of the C `MAX_FAKE_NETLINK_DATAGRAMS` queue of pending replies.
pub const MAX_FAKE_NETLINK_DATAGRAMS: usize = 16;

/// Port of `relay_route_dump()`: relay a routing-table dump from the host
/// kernel, rewriting `nlmsg_seq` / `nlmsg_pid` so the tracee's iproute2
/// accepts the messages, appending an NLMSG_DONE terminator when the
/// kernel's did not make it.  `dump_fd` is the socket the caller opened
/// (a `None` when it could not), `send` the dump request to the host and
/// `recv` reads one datagram (0 on timeout or error).  Returns 0 when the
/// host won't cooperate, so the caller falls back to an empty NLMSG_DONE.
#[allow(clippy::too_many_arguments)]
pub fn relay_route_dump<F, G>(
    req: &[u8],
    out: &mut [u8],
    max: usize,
    seq: u32,
    pid: u32,
    dump_fd: Option<i32>,
    mut send: F,
    mut recv: G,
) -> usize
where
    F: FnMut(i32, &[u8]) -> bool,
    G: FnMut(i32) -> Vec<u8>,
{
    let family = if req.len() > NLMSG_HDRLEN {
        req[NLMSG_HDRLEN]
    } else {
        0
    };
    let Some(fd) = dump_fd else {
        return 0;
    };

    // struct { struct nlmsghdr nlh; struct rtmsg rtm; }, zeroed but for the
    // fields below: RTM_GETROUTE, NLM_F_REQUEST | NLM_F_DUMP, the family.
    const RTMSG_LEN: usize = 12;
    const NLM_F_REQUEST: u16 = 0x1;
    const NLM_F_DUMP: u16 = 0x300;
    const RTM_GETROUTE: u16 = 26;
    let mut dreq = vec![0u8; NLMSG_HDRLEN + RTMSG_LEN];
    let len = NLMSG_HDRLEN + RTMSG_LEN;
    dreq[0..4].copy_from_slice(&(len as u32).to_ne_bytes());
    dreq[4..6].copy_from_slice(&RTM_GETROUTE.to_ne_bytes());
    dreq[6..8].copy_from_slice(&(NLM_F_REQUEST | NLM_F_DUMP).to_ne_bytes());
    dreq[8..12].copy_from_slice(&seq.to_ne_bytes());
    dreq[NLMSG_HDRLEN] = family;

    if !send(fd, &dreq) {
        return 0;
    }

    let mut off = 0;
    let mut done = false;
    let mut saw_done = false;
    for _ in 0..64 {
        if done {
            break;
        }
        let buf = recv(fd);
        if buf.is_empty() {
            break;
        }
        let end = buf.len();
        let mut pos = 0;
        while pos + NLMSG_HDRLEN <= end {
            let mlen = u32::from_ne_bytes(buf[pos..pos + 4].try_into().unwrap()) as usize;
            if mlen < NLMSG_HDRLEN || mlen > end - pos {
                break;
            }
            let aligned = nlmsg_align(mlen);

            // Keep 64 bytes spare so the NLMSG_DONE terminator below always
            // fits, even on a truncated dump.
            if off + aligned + 64 > max {
                done = true;
                break;
            }
            let mut msg = buf[pos..pos + mlen].to_vec();
            msg[8..12].copy_from_slice(&seq.to_ne_bytes());
            msg[12..16].copy_from_slice(&pid.to_ne_bytes());
            out[off..off + mlen].copy_from_slice(&msg);
            for byte in &mut out[off + mlen..off + aligned] {
                *byte = 0;
            }
            off += aligned;
            let mtype = u16::from_ne_bytes(msg[4..6].try_into().unwrap());
            if mtype == NLMSG_DONE {
                saw_done = true;
                done = true;
                break;
            }
            pos += nlmsg_align(mlen);
        }
    }

    if off == 0 {
        return 0;
    }
    // Always hand the tracee a terminator: if the kernel's own NLMSG_DONE
    // didn't make it (timeout, truncation), append one so iproute2 doesn't
    // read past the reply and report "EOF on netlink".
    if !saw_done {
        off = nl_build_done(out, off, max, seq, pid);
    }
    off
}

/// Port of `answer_fake_netlink_request()`: parse the netlink request the
/// tracee sent and build the reply the kernel would have produced into
/// `out`, starting at 0.  RTM_GETLINK / RTM_GETADDR are answered with the
/// host's interfaces and addresses (`host_links` / `host_addrs`, gathered
/// by the caller), falling back to a synthetic loopback when none can be
/// gathered; other dumps get an empty NLMSG_DONE; everything else gets an
/// error==0 ack.  Replies carry the request's `nlmsg_seq` and the socket's
/// `port_id`.  Returns the length of the reply (the C sets
/// `sock->reply_len`).
pub fn answer_fake_netlink_request(
    req: &[u8],
    out: &mut [u8],
    max: usize,
    port_id: u32,
    host_links: &[HostLink],
    host_addrs: &[HostAddr],
    route_dump: Option<usize>,
) -> usize {
    let mut seq = 0;
    let mut off = 0;

    if req.len() < NLMSG_HDRLEN {
        // No request to answer: an invalid-argument error.
        return nl_build_error(out, 0, max, seq, port_id, -22);
    }

    let mtype = u16::from_ne_bytes(req[4..6].try_into().unwrap());
    let flags = u16::from_ne_bytes(req[6..8].try_into().unwrap());
    seq = u32::from_ne_bytes(req[8..12].try_into().unwrap());
    const NLM_F_DUMP: u16 = 0x300;
    let dump = (flags & NLM_F_DUMP) == NLM_F_DUMP;

    const RTM_GETLINK: u16 = 18;
    const RTM_GETADDR: u16 = 22;
    const RTM_GETROUTE: u16 = 26;
    match mtype {
        RTM_GETLINK => {
            let (want_index, want_name) = nl_request_link_target(req);
            let (want_name, want_index) = if dump {
                (None, 0)
            } else {
                (Some(want_name), want_index)
            };
            let (new_off, n) = build_host_links(
                out,
                0,
                max,
                seq,
                port_id,
                host_links,
                want_name.as_deref(),
                want_index,
                dump,
            );
            off = new_off;
            if n == 0 {
                // Host enumeration unavailable: present loopback only.
                off = 0;
                if dump {
                    off = nl_build_loopback_link(out, off, max, seq, port_id, NLM_F_MULTI);
                } else if nl_request_is_loopback(req) {
                    off = nl_build_loopback_link(out, off, max, seq, port_id, 0);
                } else {
                    off = nl_build_error(out, off, max, seq, port_id, -19); // -ENODEV
                }
            }
            if dump {
                off = nl_build_done(out, off, max, seq, port_id);
            }
        }

        RTM_GETADDR => {
            let family = if req.len() > NLMSG_HDRLEN {
                req[NLMSG_HDRLEN]
            } else {
                0
            };
            let want_family = if family == AF_INET || family == AF_INET6 {
                family
            } else {
                AF_UNSPEC
            };

            let (new_off, n) =
                build_host_addrs(out, 0, max, seq, port_id, host_addrs, want_family, dump);
            off = new_off;
            if n == 0 {
                // Host enumeration unavailable: present loopback only.
                off = 0;
                if family == 0 || family == AF_INET {
                    off = nl_build_loopback_addr(
                        out,
                        off,
                        max,
                        seq,
                        port_id,
                        AF_INET,
                        if dump { NLM_F_MULTI } else { 0 },
                    );
                }
                if family == 0 || family == AF_INET6 {
                    off = nl_build_loopback_addr(
                        out,
                        off,
                        max,
                        seq,
                        port_id,
                        AF_INET6,
                        if dump { NLM_F_MULTI } else { 0 },
                    );
                }
            }
            if dump {
                off = nl_build_done(out, off, max, seq, port_id);
            }
        }

        RTM_GETROUTE => {
            if dump {
                off = route_dump.unwrap_or(0);
                if off == 0 {
                    off = nl_build_done(out, off, max, seq, port_id);
                }
            } else {
                off = nl_build_error(out, off, max, seq, port_id, 0);
            }
        }

        _ => {
            if dump {
                off = nl_build_done(out, off, max, seq, port_id);
            } else {
                off = nl_build_error(out, off, max, seq, port_id, 0);
            }
        }
    }

    // Never leave a request unanswered: rtnetlink always has something to
    // say, and the read that follows waits on our substitute socket rather
    // than being handed a zero-length message.
    if off == 0 {
        off = nl_build_error(out, off, max, seq, port_id, -22); // -EINVAL
    }
    off
}

/// Port of `fake_netlink_datagram_len()`: the length of the next datagram
/// to hand to the tracee out of the `len` bytes of reply at the start of
/// `reply`.
///
/// A dump doesn't reach a netlink socket as one blob: the kernel fills a
/// socket buffer, sends it, and closes the sequence with an NLMSG_DONE of
/// its own.  Callers count on that framing -- fastfetch's default-route
/// lookup stops walking a datagram as soon as it has the route it was
/// after, then reads again to reach the NLMSG_DONE that ends the loop.
/// Concatenating everything into a single datagram leaves such a caller
/// blocked on a substitute socket that will never receive anything, so
/// the terminator is kept in a datagram of its own.
pub fn fake_netlink_datagram_len(reply: &[u8]) -> usize {
    let len = reply.len();
    let mut off = 0;

    while off + NLMSG_HDRLEN <= len {
        let mlen = u32::from_ne_bytes(reply[off..off + 4].try_into().unwrap()) as usize;
        let mtype = u16::from_ne_bytes(reply[off + 4..off + 6].try_into().unwrap());

        if mlen < NLMSG_HDRLEN || off + mlen > len {
            break;
        }
        if mtype == NLMSG_DONE {
            break;
        }
        off += nlmsg_align(mlen);
    }

    // No terminator in sight (a plain ack, or a truncated dump): the whole
    // remainder is one datagram.  Reaching it at off == 0 means the
    // terminator is what's left, and it goes out on its own.
    if off == 0 || off > len {
        len
    } else {
        off
    }
}

/// The pending reply of a fake netlink socket, as the C `NetlinkSocket`'s
/// `reply` / `reply_len` / `reply_off` fields: one buffer, delivered as
/// [`fake_netlink_datagram_len`]'s datagrams.
#[derive(Default)]
pub struct FakeNetlinkReply {
    reply: Vec<u8>,
    reply_off: usize,
}

impl FakeNetlinkReply {
    /// Replace the pending reply with `bytes`, as `answer_fake_netlink_request()`
    /// does (`reply_len = 0; reply_off = 0;` then `reply_len = off`).
    pub fn set(&mut self, bytes: &[u8]) {
        self.reply.clear();
        self.reply.extend_from_slice(bytes);
        self.reply_off = 0;
    }

    /// Port of `pending_fake_netlink_datagram()`: the datagram about to be
    /// delivered, or an empty slice when nothing is pending.
    pub fn pending(&self) -> &[u8] {
        let reply = &self.reply[self.reply_off..];
        if reply.is_empty() {
            return &[];
        }
        let len = fake_netlink_datagram_len(reply);
        &reply[..len]
    }

    /// Port of `consume_fake_netlink_datagram()`: drop the datagram just
    /// delivered; a datagram socket discards whatever didn't fit in the
    /// caller's buffer, so it is consumed whole.
    pub fn consume(&mut self, datagram: usize) {
        self.reply_off += datagram;
        if self.reply_off >= self.reply.len() {
            self.reply.clear();
            self.reply_off = 0;
        }
    }

    /// Adopt a reply pending elsewhere -- the `reply`, `reply_len` and
    /// `reply_off` fields of the socket in `netlink-rs` -- with `off` bytes
    /// already consumed.
    pub fn from_pending(reply: &[u8], off: usize) -> FakeNetlinkReply {
        FakeNetlinkReply {
            reply: reply.to_vec(),
            reply_off: off.min(reply.len()),
        }
    }

    /// The pending bytes and the offset consumed so far, for a caller that
    /// keeps them elsewhere.
    pub fn into_pending(self) -> (Vec<u8>, usize) {
        (self.reply, self.reply_off)
    }
}

/// Port of `scatter_fake_netlink_reply()`: copy `reply` into the tracee's
/// recvmsg iovec array (`iovs`: base, len pairs), walking the segments
/// until the datagram is exhausted.  Returns the number of bytes actually
/// scattered (which may be less than the datagram when the caller's
/// buffers are too small, or when `write` fails on a segment).
pub fn scatter_fake_netlink_reply<F>(iovs: &[(u64, u64)], reply: &[u8], mut write: F) -> usize
where
    F: FnMut(u64, &[u8]) -> bool,
{
    let mut done = 0;

    for &(base, len) in iovs {
        if done >= reply.len() {
            break;
        }
        let chunk = (reply.len() - done).min(len as usize);
        if base != 0 && chunk > 0 && !write(base, &reply[done..done + chunk]) {
            break;
        }
        done += chunk;
    }

    done
}

/// Port of `nl_type_reconfigures()`: rtnetlink message types come in
/// groups of four -- NEW, DEL, GET, SET -- and everything but the GET
/// reconfigures the network.
pub fn nl_type_reconfigures(mtype: u16) -> bool {
    const RTM_BASE: u16 = 16;
    const RTM_MAX: u16 = 87;
    if !(RTM_BASE..=RTM_MAX).contains(&mtype) {
        return false;
    }
    ((mtype - RTM_BASE) & 3) != 2 // RTM_GET*
}

/// Port of `note_netns_netlink_request()`: whether `tracee` just asked the
/// kernel to reconfigure the network namespace it thinks it owns on a real
/// netlink socket (`fake_netns`, `is_fake`), so the error the kernel is
/// about to reply with can be turned into an ack.  `req` is the message it
/// sent.  Returns the sequence number to note (`ack_seq`), if any.
pub fn note_netns_netlink_request(fake_netns: bool, is_fake: bool, req: &[u8]) -> Option<u32> {
    if !fake_netns || is_fake {
        return None;
    }
    if req.len() < NLMSG_HDRLEN {
        return None;
    }

    let mtype = u16::from_ne_bytes(req[4..6].try_into().unwrap());
    let seq = u32::from_ne_bytes(req[8..12].try_into().unwrap());

    if !nl_type_reconfigures(mtype) {
        return None;
    }

    Some(seq)
}

/// Port of `handle_netlink_reply_exit()`: turn the NLMSG_ERROR the kernel
/// sent in reply to such a request into a successful ack.  `reply` is the
/// bytes the tracee read into `buf_addr` (`len` of them, as the syscall
/// reported), `ack_seq` the sequence number noted, `flags` the recv flags.
/// Only the error field of the message whose sequence number was noted is
/// touched, and only when it is the permission error the tracee was bound
/// to get.  Returns the offset of the acked error, if any, and whether the
/// reply was a real error (left as is).
pub fn handle_netlink_reply_exit(reply: &[u8], ack_seq: u32) -> AckResult {
    let error_size = 4;

    if reply.len() < NLMSG_HDRLEN + error_size {
        return AckResult::None;
    }

    let mut off = 0;
    while off + NLMSG_HDRLEN + error_size <= reply.len() {
        let mlen = u32::from_ne_bytes(reply[off..off + 4].try_into().unwrap()) as usize;
        let mtype = u16::from_ne_bytes(reply[off + 4..off + 6].try_into().unwrap());
        let seq = u32::from_ne_bytes(reply[off + 8..off + 12].try_into().unwrap());
        if mlen < NLMSG_HDRLEN {
            break;
        }

        if mtype == NLMSG_ERROR && seq == ack_seq {
            let error = i32::from_ne_bytes(
                reply[off + NLMSG_HDRLEN..off + NLMSG_HDRLEN + error_size]
                    .try_into()
                    .unwrap(),
            );
            if error != -EPERM && error != -EACCES {
                // A real error: report it as is.
                return AckResult::RealError(error);
            }
            return AckResult::Acked(off + NLMSG_HDRLEN);
        }

        off += nlmsg_align(mlen);
    }

    AckResult::None
}

/// What the tracee read in [`handle_netlink_reply_exit`]: the buffer it was
/// read into (`address`, `length` bytes) and the syscall's result.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct NetlinkReplyBuffer {
    pub address: u64,
    pub length: u64,
    pub result: i32,
}

/// Port of the reading part of `handle_netlink_reply_exit()`: from
/// `socket` (a real one, with an ack pending) and the syscall's result,
/// what of the reply to inspect.  `None` when there is nothing to do: a
/// failed or empty receive, or a bad buffer.
///
/// MSG_TRUNC reports the untruncated length, so the buffer may hold less
/// than the result says; MSG_PEEK leaves the reply in the socket, so it
/// stays pending.
pub fn netlink_reply_to_inspect(
    is_real_socket: bool,
    ack_pending: bool,
    buffer: NetlinkReplyBuffer,
    buffer_length: u64,
    msghdr: bool,
    msghdr_buffer: Option<(u64, u64)>,
) -> Option<(NetlinkReplyBuffer, bool)> {
    /// `sizeof(reply)`, the C's stack buffer.
    const REPLY_MAX: u64 = 512;

    if !is_real_socket || !ack_pending {
        return None;
    }
    if buffer.result <= 0 {
        return None;
    }

    let (mut address, mut length) = (buffer.address, buffer_length);
    if msghdr {
        let (first_address, first_length) = msghdr_buffer?;
        address = first_address;
        length = first_length;
    }

    let mut len = buffer.result as u64;
    if len > length {
        len = length;
    }
    if len > REPLY_MAX {
        len = REPLY_MAX;
    }
    if address == 0 || len < (NLMSG_HDRLEN as u64 + 4) {
        return None;
    }

    Some((
        NetlinkReplyBuffer {
            address,
            length: len,
            result: buffer.result,
        },
        true,
    ))
}

/// What [`handle_netlink_reply_exit`] found.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AckResult {
    /// No message with the noted sequence number was read.
    None,
    /// The permission error at `offset` (from the buffer start) is to be
    /// turned into 0.
    Acked(usize),
    /// The message carried a real error, left as is.
    RealError(i32),
}

pub const EPERM: i32 = 1;
pub const EACCES: i32 = 13;

/// Port of `maybe_fake_siocgifindex()`: if `cmd` is SIOCGIFINDEX, answer
/// it from the host's own interface table (`ifindex_of`: `if_nametoindex`,
/// which keeps working under Android's netlink restrictions) instead of
/// letting the tracee's ioctl reach the kernel.  `name` is the `ifr_name`
/// read from the tracee's `ifreq`.  Returns the index to write at
/// `ifr_ifindex`, or `None` when the real ioctl should run.
pub fn maybe_fake_siocgifindex<F>(cmd: u64, name: &[u8], ifindex_of: F) -> Option<i32>
where
    F: Fn(&[u8]) -> i32,
{
    const SIOCGIFINDEX: u64 = 0x8933;
    if cmd != SIOCGIFINDEX || name.is_empty() {
        return None;
    }

    // The C keeps IFNAMSIZ bytes and forces the last to NUL.
    let mut name = name.to_vec();
    name.resize(IFNAMSIZ, 0);
    name[IFNAMSIZ - 1] = 0;
    let name = &name[..name.iter().position(|&b| b == 0).unwrap_or(IFNAMSIZ)];

    let mut ifindex = ifindex_of(name);
    if ifindex <= 0 {
        if name != b"lo" {
            return None;
        }
        // Loopback is index 1 on every Linux kernel.
        ifindex = 1;
    }

    Some(ifindex)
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

/// Port of `connect_fake_netlink_socket()` (`syscall/enter.c`): emulate
/// bind(2) or connect(2) on the fake netlink socket, whose descriptor is
/// `fd`, made through socketcall(2) if `socketcall`.
///
/// The netlink address means nothing to its substitute, so the syscall can
/// just succeed, but what the tracee writes on the socket with write(2) & co.
/// -- requests that never go through sendto(2) / sendmsg(2), as busybox sends
/// them -- must reach PRoot. The first of these syscalls connects the
/// substitute to a socket of PRoot instead, its peer (see
/// [`finish_fake_netlink_connect`] for the exit stage). Bubblewrap, glibc,
/// iproute2, busybox and Go bind their netlink sockets first thing.
///
/// `peer` is `sock->peer`, `open_peer` calls `open_netlink_peer()` and
/// answers the address to connect to (its length is the address' length).
pub fn connect_fake_netlink_socket(
    peer: i32,
    open_peer: impl FnOnce() -> Result<Vec<u8>, i32>,
) -> ConnectFakeNetlinkSocket {
    if peer >= 0 {
        return ConnectFakeNetlinkSocket::AlreadyConnected;
    }
    match open_peer() {
        Ok(address) => ConnectFakeNetlinkSocket::ConnectPeer(address),
        Err(_) => ConnectFakeNetlinkSocket::Failed,
    }
}

/// What [`connect_fake_netlink_socket`] decides.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum ConnectFakeNetlinkSocket {
    /// The substitute already has its peer: the C still answers the syscall
    /// with 0, as it does when the peer can't be made.
    AlreadyConnected,
    /// Connect the substitute to PRoot's socket at this address: the C
    /// writes it in the tracee, pokes it as the connect(2) arguments (or the
    /// SYS_CONNECT socketcall ones), then asks for the exit stage.
    ConnectPeer(Vec<u8>),
    /// The peer couldn't be made: the C closes it and answers the syscall
    /// with 0.
    Failed,
}

/// Port of `finish_fake_netlink_connect()`: exit stage of the connect(2)
/// [`connect_fake_netlink_socket`] made of the bind(2) or connect(2) of the
/// tracee on its descriptor `fd`. Whatever its result, the syscall of the
/// tracee succeeds, as it would with a netlink socket; only its writes don't
/// reach PRoot when the connection failed.
///
/// `close_peer` closes the peer of the fake socket (the C does it when the
/// socket is fake). Returns whether the connection failed, for the C's
/// verbose message.
pub fn finish_fake_netlink_connect(result: i32, is_fake: bool, close_peer: impl FnOnce()) -> bool {
    if result < 0 {
        if is_fake {
            close_peer();
        }
        return true;
    }
    false
}

/// `MSG_PEEK`: leave the datagram pending for the read that follows.
pub const MSG_PEEK: i32 = 2;
/// `MSG_TRUNC`: ask for the untruncated length (the libnetlink size-probe
/// pattern), and report it in `msg_flags` when the buffers were too small.
pub const MSG_TRUNC: i32 = 0x20;

/// What [`emulate_fake_netlink_recv`] answers: the tracee's result and what
/// it has to write to the tracee's memory.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct FakeNetlinkRecv {
    /// The result of the call, `*result` of the C.
    pub result: u64,
    /// The bytes written at the caller's recvfrom buffer, if any (the
    /// datagram, truncated to its length).
    pub buffer: Option<(u64, Vec<u8>)>,
    /// The `sockaddr_nl` source address written at the caller's address
    /// buffer, with the size reported back (a kernel address, `nl_pid` 0).
    pub source: Option<(u64, [u8; 12], u32)>,
    /// The `msg_flags` written at the msghdr, `MSG_TRUNC` when the caller's
    /// buffers couldn't hold the whole datagram.
    pub msg_flags: Option<i32>,
}

/// Port of `emulate_fake_netlink_recvfrom()` and of the first half of
/// `emulate_fake_netlink_recvmsg()`: answer a receive on a fake netlink
/// socket with the next datagram of the reply pending on it, if any. `None`
/// when there's none: then the call reaches the substitute socket, whose
/// receive queue is always empty, so the kernel blocks or reports EAGAIN
/// just like a netlink socket with nothing left to say.
///
/// `buf` is the recvfrom buffer (address, length), `iovs` the recvmsg iovec
/// array (`None` for recvfrom), `msghdr` the `msg_name` and `msg_namelen` of
/// the msghdr when the caller gave one. `write` writes to the tracee's
/// memory, `write_source` writes the source address.
#[allow(clippy::too_many_arguments)]
pub fn emulate_fake_netlink_recv(
    reply: &mut FakeNetlinkReply,
    flags: i32,
    buf: Option<(u64, u64)>,
    iovs: Option<&[(u64, u64)]>,
    msghdr: Option<(u64, u32)>,
    mut write: impl FnMut(u64, &[u8]) -> bool,
    mut write_source: impl FnMut(u64, &[u8]) -> bool,
) -> Option<FakeNetlinkRecv> {
    // Rtnetlink never delivers a zero-length datagram, and reporting one
    // makes every caller that reads until NLMSG_DONE spin forever.
    let datagram = reply.pending().to_vec();
    if datagram.is_empty() {
        return None;
    }
    let datagram_len = datagram.len() as u64;

    let mut answer = FakeNetlinkRecv::default();
    let mut copied = 0u64;
    let mut scattered = 0u64;

    if let Some((buf, len)) = buf {
        if buf != 0 {
            copied = len.min(datagram_len);
            if copied > 0 && write(buf, &datagram[..copied as usize]) {
                answer.buffer = Some((buf, datagram[..copied as usize].to_vec()));
            } else {
                copied = 0;
            }
        }
    } else if let Some(iovs) = iovs {
        scattered =
            scatter_fake_netlink_reply(iovs, &datagram, |base, data| write(base, data)) as u64;
    }

    // MSG_PEEK leaves the datagram pending for the real read that follows;
    // MSG_TRUNC asks for the untruncated length.
    if flags & MSG_PEEK == 0 {
        reply.consume(datagram_len as usize);
    }
    answer.result = if flags & MSG_TRUNC != 0 {
        datagram_len
    } else if buf.is_some() {
        copied
    } else {
        scattered
    };

    // Hand back a kernel sockaddr_nl source rather than the AF_UNIX address
    // of the substitute: glibc's getifaddrs() and friends inspect it, and
    // nl_pid is 0 for a received message.
    if let Some((msg_name, in_namelen)) = msghdr {
        if msg_name != 0 && in_namelen > 0 {
            let (address, out_size) = fake_netlink_sockname(in_namelen, 0);
            let copy = in_namelen.min(address.len() as u32) as usize;
            let mut written = [0u8; 12];
            written[..copy].copy_from_slice(&address[..copy]);
            // Only what the caller's buffer holds: the kernel never writes
            // past msg_namelen, and the full size is reported separately.
            if write_source(msg_name, &written[..copy]) {
                answer.source = Some((msg_name, written, out_size));
            }
        }
        // msg_flags (offset 6 words in struct msghdr, both ABIs): report
        // MSG_TRUNC iff the caller's buffers couldn't hold the whole reply.
        answer.msg_flags = Some(if scattered < datagram_len {
            MSG_TRUNC
        } else {
            0
        });
    }

    Some(answer)
}

/// Port of `emulate_fake_netlink_sendmsg()`: the number of bytes a sendmsg on
/// a fake netlink socket pretends to have sent, after `build` replaced the
/// socket's pending reply with the answer to the request at `request` (the
/// first iovec of the msghdr: base and length). `None` when the iovec can't
/// be read, which the C reports as 0 sent.
pub fn emulate_fake_netlink_sendmsg(
    reply: &mut FakeNetlinkReply,
    request: Option<(u64, u64)>,
    build: impl FnOnce(&mut FakeNetlinkReply, u64, u64),
) -> Option<u64> {
    let (base, len) = request?;
    build(reply, base, len);

    // The first iovec's length is the pretended bytes sent: multi-iovec
    // netlink requests are unheard of for the callers PRoot cares about.
    Some(len)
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

    #[test]
    fn a_fake_reply_reads_the_request_first() {
        let request = RequestContext::default();

        // A request sent with sendto(2): its first bytes are read, and
        // answered as such (a GETLINK dump gets an NLMSG_DONE).
        let mut getlink = Vec::new();
        getlink.extend_from_slice(&20u32.to_ne_bytes()); // nlmsg_len
        getlink.extend_from_slice(&18u16.to_ne_bytes()); // RTM_GETLINK
        getlink.extend_from_slice(&0x300u16.to_ne_bytes()); // NLM_F_DUMP
        getlink.extend_from_slice(&7u32.to_ne_bytes()); // seq
        getlink.resize(20, 0);
        let mut out = [0u8; 512];
        let len = build_fake_netlink_reply(
            0x1000,
            getlink.len() as u64,
            |address, length| {
                assert_eq!(address, 0x1000);
                assert_eq!(length, 20);
                Some(getlink.clone())
            },
            &mut out,
            512,
            &request,
        );
        // A dump: the host's interfaces (none here, so a synthetic
        // loopback), then the NLMSG_DONE.
        assert!(len > 16);
        let mut off = 0;
        let mut last_type = 0;
        while off + 16 <= len {
            let mlen = u32::from_ne_bytes(out[off..off + 4].try_into().unwrap()) as usize;
            last_type = u16::from_ne_bytes(out[off + 4..off + 6].try_into().unwrap());
            if mlen < 16 {
                break;
            }
            off += (mlen + 3) & !3;
        }
        assert_eq!(last_type, NLMSG_DONE);
        assert_eq!(off, len);

        // Too short to be a message: nothing is read, an invalid-argument
        // error is answered.
        let len = build_fake_netlink_reply(
            0x1000,
            8,
            |_, _| panic!("not read"),
            &mut out,
            512,
            &request,
        );
        assert!(len >= 16);
        assert_eq!(
            u16::from_ne_bytes(out[4..6].try_into().unwrap()),
            NLMSG_ERROR
        );

        // A NULL buffer: the same.
        let len =
            build_fake_netlink_reply(0, 64, |_, _| panic!("not read"), &mut out, 512, &request);
        assert_eq!(
            u16::from_ne_bytes(out[4..6].try_into().unwrap()),
            NLMSG_ERROR
        );
        assert!(len >= 16);
    }

    #[test]
    fn written_requests_are_answered() {
        // Two datagrams, then none: both are answered, the short one is not.
        let datagrams: Vec<Vec<u8>> = vec![vec![1u8; 16], vec![2u8; 4], vec![3u8; 20]];
        let mut read = datagrams.into_iter();
        let mut answered = Vec::new();
        read_fake_netlink_requests(
            |buffer: &mut [u8]| {
                let next = read.next()?;
                buffer[..next.len()].copy_from_slice(&next);
                Some(next.len())
            },
            |req| answered.push(req.to_vec()),
        );
        assert_eq!(answered, vec![vec![1u8; 16], vec![3u8; 20]]);
    }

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
    fn a_link_request_names_its_interface() {
        // RTM_GETLINK for ifindex 3 with IFLA_IFNAME "eth0".
        let mut req = vec![0u8; NLMSG_HDRLEN + 16];
        req[4..6].copy_from_slice(&16u16.to_ne_bytes()); // nlmsg_type
        req[16 + 4..16 + 8].copy_from_slice(&3i32.to_ne_bytes()); // ifi_index
        req.extend_from_slice(&8u16.to_ne_bytes()); // rta_len
        req.extend_from_slice(&IFLA_IFNAME.to_ne_bytes());
        req.extend_from_slice(b"eth0");
        req.extend_from_slice(&[0, 0]);

        let (ifindex, name) = nl_request_link_target(&req);
        assert_eq!(ifindex, 3);
        assert_eq!(name, b"eth0\0");

        // A request with no interface name keeps an empty one.
        let short = vec![0u8; NLMSG_HDRLEN + 8];
        assert_eq!(nl_request_link_target(&short), (0, Vec::new()));
    }

    #[test]
    fn the_host_links_are_built_and_filtered() {
        let links = [
            HostLink {
                name: b"lo\0".to_vec(),
                ifindex: 1,
                iftype: ARPHRD_LOOPBACK,
                ifflags: IFF_UP | IFF_LOOPBACK | IFF_RUNNING,
                mtu: 65536,
                hwaddr: vec![0; 6],
            },
            HostLink {
                name: b"eth0\0".to_vec(),
                ifindex: 2,
                iftype: 1,
                ifflags: IFF_UP | IFF_RUNNING,
                mtu: 1500,
                hwaddr: vec![2, 0, 0, 0, 0, 1],
            },
        ];
        let mut buf = [0u8; 4096];

        let (off, built) = build_host_links(&mut buf, 0, 4096, 7, 9, &links, None, 0, true);
        assert_eq!(built, 2);
        let (off_single, built_single) =
            build_host_links(&mut buf, off, 4096, 7, 9, &links, Some(b"eth0\0"), 0, false);
        assert!(off_single > off);
        assert_eq!(built_single, 1);
        let (off_none, built_none) =
            build_host_links(&mut buf, 0, 4096, 7, 9, &links, None, 99, false);
        assert_eq!(off_none, 0);
        assert_eq!(built_none, 0);
    }

    #[test]
    fn the_host_addresses_are_built_for_a_family() {
        let addrs = [
            HostAddr {
                name: b"lo\0".to_vec(),
                ifindex: 1,
                family: AF_INET,
                addr: vec![127, 0, 0, 1],
                mask: Some(vec![255, 0, 0, 0]),
            },
            HostAddr {
                name: b"eth0\0".to_vec(),
                ifindex: 2,
                family: AF_INET6,
                addr: vec![0; 15].into_iter().chain([1]).collect(),
                mask: None,
            },
        ];
        let mut buf = [0u8; 4096];

        let (off, built) = build_host_addrs(&mut buf, 0, 4096, 1, 1, &addrs, AF_UNSPEC, true);
        assert_eq!(built, 2);
        assert!(off > 0);

        let (_, built_v4) = build_host_addrs(&mut buf, 0, 4096, 1, 1, &addrs, AF_INET, true);
        assert_eq!(built_v4, 1);
    }

    #[test]
    fn a_request_is_answered_by_type() {
        let links = [HostLink {
            name: b"lo\0".to_vec(),
            ifindex: 1,
            iftype: ARPHRD_LOOPBACK,
            ifflags: IFF_UP | IFF_LOOPBACK | IFF_RUNNING,
            mtu: 65536,
            hwaddr: vec![0; 6],
        }];
        let addrs = [HostAddr {
            name: b"lo\0".to_vec(),
            ifindex: 1,
            family: AF_INET,
            addr: vec![127, 0, 0, 1],
            mask: Some(vec![255, 0, 0, 0]),
        }];
        let mut out = [0u8; MAX_FAKE_NETLINK_REPLY];

        // A RTM_GETLINK dump: the link, then NLMSG_DONE.
        let mut req = vec![0u8; NLMSG_HDRLEN];
        req[4..6].copy_from_slice(&18u16.to_ne_bytes());
        req[6..8].copy_from_slice(&0x300u16.to_ne_bytes());
        req[8..12].copy_from_slice(&5u32.to_ne_bytes());
        let len = answer_fake_netlink_request(
            &req,
            &mut out,
            MAX_FAKE_NETLINK_REPLY,
            9,
            &links,
            &addrs,
            None,
        );
        assert!(len > 0);
        // The link message carries the request's seq.
        assert_eq!(u32::from_ne_bytes(out[8..12].try_into().unwrap()), 5);

        // A RTM_GETADDR dump with no host addresses gathered: the loopback
        // addresses are presented instead.
        let mut req = vec![0u8; NLMSG_HDRLEN];
        req[4..6].copy_from_slice(&22u16.to_ne_bytes());
        req[6..8].copy_from_slice(&0x300u16.to_ne_bytes());
        let len = answer_fake_netlink_request(
            &req,
            &mut out,
            MAX_FAKE_NETLINK_REPLY,
            9,
            &links,
            &[],
            None,
        );
        assert!(len > 0);

        // An unknown single request gets an error==0 ack.
        let mut req = vec![0u8; NLMSG_HDRLEN];
        req[4..6].copy_from_slice(&99u16.to_ne_bytes());
        let len = answer_fake_netlink_request(
            &req,
            &mut out,
            MAX_FAKE_NETLINK_REPLY,
            9,
            &links,
            &addrs,
            None,
        );
        let error = i32::from_ne_bytes(out[NLMSG_HDRLEN..NLMSG_HDRLEN + 4].try_into().unwrap());
        assert_eq!(error, 0);
        assert!(len > 0);

        // A too-short request still gets an answer: -EINVAL.
        let len = answer_fake_netlink_request(
            b"short",
            &mut out,
            MAX_FAKE_NETLINK_REPLY,
            9,
            &links,
            &addrs,
            None,
        );
        let error = i32::from_ne_bytes(out[NLMSG_HDRLEN..NLMSG_HDRLEN + 4].try_into().unwrap());
        assert_eq!(error, -22);
        assert!(len > 0);
    }

    #[test]
    fn every_route_message_of_one_datagram_is_relayed() {
        // One host datagram holding four route messages: advancing the offset
        // and shrinking the remaining length at once would drop the tail.
        let route = {
            let mut msg = vec![0u8; NLMSG_HDRLEN + 12];
            msg[0..4].copy_from_slice(&((NLMSG_HDRLEN + 12) as u32).to_ne_bytes());
            msg[4..6].copy_from_slice(&24u16.to_ne_bytes()); // RTM_NEWROUTE
            msg
        };
        let datagram: Vec<u8> = route
            .iter()
            .copied()
            .cycle()
            .take(route.len() * 4)
            .collect();
        let mut replies = vec![datagram];
        let mut out = [0u8; 4096];
        let off = relay_route_dump(
            &[0u8; NLMSG_HDRLEN + 12],
            &mut out,
            4096,
            3,
            4,
            Some(7),
            |_fd, _req| true,
            |_fd| {
                if replies.is_empty() {
                    Vec::new()
                } else {
                    replies.remove(0)
                }
            },
        );
        // The four relayed messages, plus the appended NLMSG_DONE.
        assert_eq!(off, route.len() * 4 + nlmsg_align(NLMSG_HDRLEN + 4));
    }

    #[test]
    fn a_route_dump_is_relayed_and_terminated() {
        // The host kernel answers the dump with one route, without a
        // NLMSG_DONE: the terminator is appended.
        let route = {
            let mut msg = vec![0u8; NLMSG_HDRLEN + 12];
            msg[0..4].copy_from_slice(&((NLMSG_HDRLEN + 12) as u32).to_ne_bytes());
            msg[4..6].copy_from_slice(&24u16.to_ne_bytes()); // RTM_NEWROUTE
            msg
        };
        let mut sent = Vec::new();
        let mut replies = vec![route.clone()];
        let mut out = [0u8; 4096];
        let off = relay_route_dump(
            &[0u8; NLMSG_HDRLEN + 12],
            &mut out,
            4096,
            3,
            4,
            Some(7),
            |_fd, req| {
                sent = req.to_vec();
                true
            },
            |_fd| {
                if replies.is_empty() {
                    Vec::new()
                } else {
                    replies.remove(0)
                }
            },
        );
        assert!(!sent.is_empty());
        assert_eq!(u16::from_ne_bytes(sent[4..6].try_into().unwrap()), 26); // RTM_GETROUTE
        assert_eq!(u32::from_ne_bytes(out[8..12].try_into().unwrap()), 3); // rewritten seq
                                                                           // The relayed route, then the appended NLMSG_DONE.
        let done = u16::from_ne_bytes(
            out[nlmsg_align(route.len()) + 4..nlmsg_align(route.len()) + 6]
                .try_into()
                .unwrap(),
        );
        assert_eq!(done, NLMSG_DONE);
        assert_eq!(
            off,
            nlmsg_align(route.len()) + nlmsg_align(NLMSG_HDRLEN + 4)
        );

        // No socket, or nothing relayed: 0, for the caller to fall back.
        assert_eq!(
            relay_route_dump(&[], &mut out, 4096, 3, 4, None, |_, _| true, |_| Vec::new()),
            0
        );
        assert_eq!(
            relay_route_dump(
                &[],
                &mut out,
                4096,
                3,
                4,
                Some(7),
                |_, _| true,
                |_| Vec::new()
            ),
            0
        );
    }

    #[test]
    fn the_reply_is_delivered_as_datagrams() {
        // A link message, then the terminator: the terminator is a
        // datagram of its own.
        let mut buf = [0u8; 512];
        let off = nl_build_link(
            &mut buf,
            0,
            512,
            1,
            1,
            NLM_F_MULTI,
            1,
            772,
            1,
            65536,
            "lo",
            &[0; 6],
        );
        let off = nl_build_done(&mut buf, off, 512, 1, 1);

        let mut reply = FakeNetlinkReply::default();
        reply.set(&buf[..off]);

        let first = reply.pending().len();
        // The first datagram is the link message alone.
        assert_eq!(
            u16::from_ne_bytes(reply.pending()[4..6].try_into().unwrap()),
            RTM_NEWLINK
        );
        assert_eq!(first, nlmsg_align(first));
        reply.consume(first);
        let second = reply.pending().to_vec();
        assert_eq!(
            u16::from_ne_bytes(second[4..6].try_into().unwrap()),
            NLMSG_DONE
        );
        reply.consume(second.len());
        assert!(reply.pending().is_empty());

        // A plain ack is one datagram.
        let mut buf = [0u8; 128];
        let off = nl_build_error(&mut buf, 0, 128, 1, 1, 0);
        reply.set(&buf[..off]);
        assert_eq!(reply.pending().len(), off);
    }

    #[test]
    fn the_reply_is_scattered_over_the_iovecs() {
        let reply = [1u8, 2, 3, 4, 5];
        let mut written = Vec::new();
        let done = scatter_fake_netlink_reply(&[(0x100, 2), (0x200, 10)], &reply, |base, data| {
            written.push((base, data.to_vec()));
            true
        });
        assert_eq!(done, 5);
        assert_eq!(written, vec![(0x100, vec![1, 2]), (0x200, vec![3, 4, 5])]);

        // A segment that can't be written stops the walk.
        let done = scatter_fake_netlink_reply(&[(0x100, 2), (0x200, 10)], &reply, |_, _| false);
        assert_eq!(done, 0);
    }

    #[test]
    fn a_pending_datagram_is_delivered_by_recvfrom() {
        let mut buf = [0u8; 128];
        let off = nl_build_error(&mut buf, 0, 128, 1, 1, 0);
        let mut reply = FakeNetlinkReply::default();
        reply.set(&buf[..off]);

        // Nothing pending: the substitute socket answers.
        let mut empty = FakeNetlinkReply::default();
        assert_eq!(
            emulate_fake_netlink_recv(
                &mut empty,
                0,
                Some((0x1000, 100)),
                None,
                None,
                |_, _| panic!("nothing to write"),
                |_, _| panic!("nothing to write")
            ),
            None
        );

        let mut written = Vec::new();
        let answer = emulate_fake_netlink_recv(
            &mut reply,
            0,
            Some((0x1000, 4)),
            None,
            None,
            |address, data| {
                written.push((address, data.to_vec()));
                true
            },
            |_, _| panic!("no source address without a msghdr"),
        )
        .unwrap();
        // The datagram is cut to the caller's buffer, and consumed.
        assert_eq!(answer.result, 4);
        assert_eq!(written, vec![(0x1000, buf[..4].to_vec())]);
        assert_eq!(answer.buffer, Some((0x1000, buf[..4].to_vec())));
        assert!(reply.pending().is_empty());

        // MSG_PEEK leaves it pending, MSG_TRUNC reports its real length.
        let mut reply = FakeNetlinkReply::default();
        reply.set(&buf[..off]);
        let answer = emulate_fake_netlink_recv(
            &mut reply,
            MSG_PEEK | MSG_TRUNC,
            Some((0x1000, 4)),
            None,
            None,
            |_, _| true,
            |_, _| true,
        )
        .unwrap();
        assert_eq!(answer.result, off as u64);
        assert_eq!(reply.pending().len(), off);
    }

    #[test]
    fn a_pending_reply_moves_between_its_holders() {
        let mut buf = [0u8; 128];
        let off = nl_build_error(&mut buf, 0, 128, 1, 1, 0);

        // A caller that keeps the reply in its own fields hands them over
        // and gets them back, the consumed offset included.
        let mut reply = FakeNetlinkReply::from_pending(&buf[..off], 0);
        let datagram = reply.pending().len();
        reply.consume(datagram);
        let (bytes, consumed) = reply.into_pending();
        assert!(bytes.is_empty(), "consuming the whole reply resets it");
        assert_eq!(consumed, 0);

        // A partially consumed reply keeps its offset.
        let reply = FakeNetlinkReply::from_pending(&buf[..off], 8);
        let (bytes, consumed) = reply.into_pending();
        assert_eq!(bytes, buf[..off].to_vec());
        assert_eq!(consumed, 8);
    }

    #[test]
    fn a_pending_datagram_is_scattered_by_recvmsg() {
        let mut buf = [0u8; 128];
        let off = nl_build_error(&mut buf, 0, 128, 1, 1, 0);
        let mut reply = FakeNetlinkReply::default();
        reply.set(&buf[..off]);

        // msg_name at 0x3000, msg_namelen 8, two iovecs too small for the
        // datagram.
        let mut source = Vec::new();
        let answer = emulate_fake_netlink_recv(
            &mut reply,
            0,
            None,
            Some(&[(0x1000, 2), (0x2000, 2)]),
            Some((0x3000, 8)),
            |_, _| true,
            |address, data| {
                source.push((address, data.to_vec()));
                true
            },
        )
        .unwrap();
        assert_eq!(answer.result, 4);
        // The source address is the kernel's, family AF_NETLINK, and the
        // size reported is the real one.
        let (address, written, size) = answer.source.unwrap();
        assert_eq!(address, 0x3000);
        assert_eq!(size, 12);
        // The caller's buffer was 8 bytes: exactly 8 were written, never
        // the whole 12-byte address.
        assert_eq!(source[0].1.len(), 8);
        assert_eq!(&written[..8], source[0].1.as_slice());
        assert_eq!(
            u16::from_ne_bytes([source[0].1[0], source[0].1[1]]),
            AF_NETLINK as u16
        );
        // The buffers were too small: MSG_TRUNC is reported.
        assert_eq!(answer.msg_flags, Some(MSG_TRUNC));
    }

    #[test]
    fn only_a_real_reply_with_an_ack_is_inspected() {
        let buffer = NetlinkReplyBuffer {
            address: 0x2000,
            length: 1024,
            result: 40,
        };
        // Nothing to inspect: a fake socket, no ack pending, a failed or
        // empty receive, no buffer.
        assert_eq!(
            netlink_reply_to_inspect(false, true, buffer, 1024, false, None),
            None
        );
        assert_eq!(
            netlink_reply_to_inspect(true, false, buffer, 1024, false, None),
            None
        );
        let failed = NetlinkReplyBuffer {
            result: -1,
            ..buffer
        };
        assert_eq!(
            netlink_reply_to_inspect(true, true, failed, 1024, false, None),
            None
        );
        let empty = NetlinkReplyBuffer {
            address: 0,
            ..buffer
        };
        assert_eq!(
            netlink_reply_to_inspect(true, true, empty, 1024, false, None),
            None
        );

        // The length is the result, capped by the buffer and by 512.
        let (inspected, pending) =
            netlink_reply_to_inspect(true, true, buffer, 1024, false, None).unwrap();
        assert_eq!(inspected.length, 40);
        assert!(pending);
        let (inspected, _) = netlink_reply_to_inspect(true, true, buffer, 32, false, None).unwrap();
        assert_eq!(inspected.length, 32);
        // A buffer too short for a header and an error is not inspected.
        assert_eq!(
            netlink_reply_to_inspect(true, true, buffer, 16, false, None),
            None
        );
        let big = NetlinkReplyBuffer {
            result: 2000,
            ..buffer
        };
        let (inspected, _) = netlink_reply_to_inspect(true, true, big, 4000, false, None).unwrap();
        assert_eq!(inspected.length, 512);

        // For a recvmsg(2), the first iovec is inspected.
        let (inspected, _) =
            netlink_reply_to_inspect(true, true, buffer, 1024, true, Some((0x3000, 64))).unwrap();
        assert_eq!(inspected.address, 0x3000);
        assert_eq!(inspected.length, 40);
        assert_eq!(
            netlink_reply_to_inspect(true, true, buffer, 1024, true, None),
            None
        );
    }

    #[test]
    fn the_substitute_is_connected_to_the_peer_once() {
        // No peer yet: it is opened, and the address returned.
        let decision = connect_fake_netlink_socket(-1, || Ok(b"peer\0".to_vec()));
        assert_eq!(
            decision,
            ConnectFakeNetlinkSocket::ConnectPeer(b"peer\0".to_vec())
        );

        // Already connected: nothing is opened.
        let decision = connect_fake_netlink_socket(3, || panic!("no peer to open"));
        assert_eq!(decision, ConnectFakeNetlinkSocket::AlreadyConnected);

        // A peer that can't be opened leaves the syscall to be answered.
        let decision = connect_fake_netlink_socket(-1, || Err(-13));
        assert_eq!(decision, ConnectFakeNetlinkSocket::Failed);
    }

    #[test]
    fn a_failed_connect_closes_the_peer_of_a_fake_socket() {
        // A successful connect keeps the peer.
        assert!(!finish_fake_netlink_connect(0, true, || panic!(
            "the peer is kept"
        )));
        // A failed one closes it, for a fake socket.
        let mut closed = false;
        assert!(finish_fake_netlink_connect(-13, true, || closed = true));
        assert!(closed);
        // A real socket has no peer of PRoot's to close.
        assert!(finish_fake_netlink_connect(-13, false, || panic!(
            "nothing to close"
        )));
    }

    #[test]
    fn a_sendmsg_pretends_to_send_its_first_iovec() {
        let mut reply = FakeNetlinkReply::default();
        let sent =
            emulate_fake_netlink_sendmsg(&mut reply, Some((0x1000, 40)), |reply, base, len| {
                assert_eq!((base, len), (0x1000, 40));
                reply.set(b"answer");
            });
        assert_eq!(sent, Some(40));
        assert_eq!(reply.pending(), b"answer");

        // An unreadable iovec: nothing is sent.
        let sent = emulate_fake_netlink_sendmsg(&mut reply, None, |_, _, _| panic!("no request"));
        assert_eq!(sent, None);
    }

    #[test]
    fn only_a_reconfigured_namespace_is_acked() {
        // RTM_NEWLINK (16) reconfigures, RTM_GETLINK (18) doesn't.
        assert!(nl_type_reconfigures(16));
        assert!(!nl_type_reconfigures(18));

        let mut req = vec![0u8; NLMSG_HDRLEN];
        req[4..6].copy_from_slice(&16u16.to_ne_bytes());
        req[8..12].copy_from_slice(&5u32.to_ne_bytes());
        assert_eq!(note_netns_netlink_request(true, false, &req), Some(5));
        assert_eq!(note_netns_netlink_request(false, false, &req), None);
        assert_eq!(note_netns_netlink_request(true, true, &req), None);

        // The kernel's refusal, with the noted seq, is turned into an ack.
        let mut buf = [0u8; 128];
        let off = nl_build_error(&mut buf, 0, 128, 5, 1, -EPERM);
        assert_eq!(
            handle_netlink_reply_exit(&buf[..off], 5),
            AckResult::Acked(NLMSG_HDRLEN)
        );
        assert_eq!(handle_netlink_reply_exit(&buf[..off], 6), AckResult::None);

        // Another error is reported as is.
        let off = nl_build_error(&mut buf, 0, 128, 5, 1, -22);
        assert_eq!(
            handle_netlink_reply_exit(&buf[..off], 5),
            AckResult::RealError(-22)
        );
    }

    #[test]
    fn the_interface_index_of_a_name_is_resolved() {
        // SIOCGIFINDEX of "eth0": the host's index.
        assert_eq!(
            maybe_fake_siocgifindex(0x8933, b"eth0\0", |name| if name == b"eth0" {
                3
            } else {
                0
            }),
            Some(3)
        );
        // Loopback is answered even when the host enumeration fails.
        assert_eq!(maybe_fake_siocgifindex(0x8933, b"lo\0", |_| 0), Some(1));
        // An unknown name leaves the ioctl to the kernel, as does another cmd.
        assert_eq!(maybe_fake_siocgifindex(0x8933, b"xyz0\0", |_| 0), None);
        assert_eq!(maybe_fake_siocgifindex(0x8913, b"eth0\0", |_| 3), None);
    }

    #[test]
    fn the_host_probe_is_cached() {
        let mut cached = NetlinkProbe::Unknown;
        assert!(host_blocks_af_netlink(&mut cached, || Some(
            NetlinkBlock::Bind(13)
        )));
        assert_eq!(cached, NetlinkProbe::Blocked);
        // The cached answer is returned without probing again.
        assert!(host_blocks_af_netlink(&mut cached, || None));

        let mut cached = NetlinkProbe::Unknown;
        assert!(!host_blocks_af_netlink(&mut cached, || None));
        assert_eq!(cached, NetlinkProbe::Allowed);
        assert!(!host_blocks_af_netlink(&mut cached, || {
            Some(NetlinkBlock::Socket(13))
        }));
    }

    #[test]
    fn the_first_iovec_of_a_msghdr_is_read() {
        // A 64-bit msghdr at 0x1000: msg_iov at word 2, msg_iovlen at word 3,
        // then the iovec at 0x2000: base, len.
        let memory = [
            (0x1000 + 16u64, 0x2000u64),
            (0x1000 + 24, 2),
            (0x2000, 0x3000u64),
            (0x2008, 64),
        ];
        let peek = |addr: u64| {
            memory
                .iter()
                .find(|(at, _)| *at == addr)
                .map(|(_, value)| *value)
        };
        assert_eq!(msghdr_first_iovec(0x1000, 8, peek), Some((0x3000, 64)));

        // No msghdr, no iovec, or no iovec count: nothing.
        assert_eq!(msghdr_first_iovec(0, 8, peek), None);
        assert_eq!(msghdr_first_iovec(0x9000, 8, peek), None);
        let empty = |_: u64| Some(0u64);
        assert_eq!(msghdr_first_iovec(0x1000, 8, empty), None);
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
