//! The AF_NETLINK / NETLINK_ROUTE emulation of the runtime
//! (`syscall/netlink_fds.c` and the netlink helpers of `syscall/enter.c`):
//! the per-tracee descriptor tables, the network namespaces the tracees
//! believe they own, the pending socket(2) / bind(2) / connect(2), and the
//! host side the ported logic asks through [`netlink_rs::NetlinkOs`].

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::os::fd::{AsRawFd, BorrowedFd, FromRawFd, OwnedFd};
use std::rc::Rc;

use netlink_msg_rs::{HostAddr, HostLink};
use netlink_rs::{NetlinkOs, NetlinkTracee, SharedNetlinkFds};
use syscall_enter_rs::EnterHost;
use syscall_exit_rs::{ExitHost, ExitTracee};
use syscall_rs::Reg;

use crate::enter_stage::EnterStage;
use crate::exit_stage::ExitStage;
use crate::tracee_mem::SocketMemory;

/// The pending socket(2) / bind(2) / connect(2) of a tracee, from its enter
/// stage to its exit stage (`tracee->pending_*_netlink_*`).
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct NetlinkPending {
    /// `pending_fake_netlink_socket`: the AF_UNIX socket substituted for an
    /// AF_NETLINK one.
    pub fake_socket: bool,
    /// `pending_real_netlink_socket`: the NETLINK_ROUTE socket the host
    /// granted as is.
    pub real_socket: bool,
    /// `pending_netlink_connect`: the substitute is being connected to
    /// PRoot's peer.
    pub connect: bool,
}

/// The netlink state of the runtime: what the C keeps in the tracees and in
/// the statics of `enter.c` / `netlink_fds.c`.
#[derive(Default)]
pub struct NetlinkState {
    /// `tracee->netlink_fds`, by pid: the descriptor tables, shared between
    /// the tracees that share the kernel's (CLONE_FILES).
    pub tables: HashMap<i32, SharedNetlinkFds>,
    /// `tracee->fake_netns`: the tracee believes it owns a network
    /// namespace (it asked for CLONE_NEWNET, which PRoot stripped).
    pub fake_netns: HashSet<i32>,
    /// `tracee->clone_stripped_newnet`: a clone(2) asked for CLONE_NEWNET,
    /// to consume at the child's attachment.
    pub clone_stripped_newnet: HashSet<i32>,
    /// The pending flags above, by pid.
    pub pending: HashMap<i32, NetlinkPending>,
    /// `host_blocks_af_netlink()`'s static probe result.
    pub probe: netlink_msg_rs::NetlinkProbe,
    /// `open_netlink_peer()`'s static `count`.
    pub peer_count: u32,
}

impl NetlinkState {
    /// `new_netlink_fds(tracee)`: an empty table for a new tracee.
    pub fn create(&mut self, pid: i32) {
        let mut tracee = NetlinkTracee {
            pid,
            ..NetlinkTracee::default()
        };
        let table = netlink_rs::new_netlink_fds(&mut tracee);
        self.tables.insert(pid, table);
    }

    /// `inherit_netlink_fds(child, parent, shared)` plus the fake network
    /// namespace the child of a clone gets: its parent's, or the one this
    /// clone asked for (`clone_stripped_newnet`, consumed here as the C
    /// does).
    pub fn inherit(&mut self, child: i32, parent: i32, shared: bool) {
        let parent_fake = self.fake_netns.contains(&parent);
        let stripped = self.clone_stripped_newnet.remove(&parent);
        let mut child_tracee = self.tracee(child);
        child_tracee.fake_netns = parent_fake || stripped;
        let parent_tracee = self.tracee(parent);
        // The table copy or share can't fail: Rc allocations abort on
        // exhaustion, where the C returns -ENOMEM.
        let _ = netlink_rs::inherit_netlink_fds(&mut child_tracee, &parent_tracee, shared);
        self.store(child_tracee);
    }

    /// The C `Tracee` fields `netlink_fds.c` reads, borrowed from the maps.
    pub fn tracee(&self, pid: i32) -> NetlinkTracee {
        NetlinkTracee {
            pid,
            fake_netns: self.fake_netns.contains(&pid),
            netlink_fds: self.tables.get(&pid).cloned(),
        }
    }

    /// Keep what a netlink function wrote back in its [`NetlinkTracee`]: the
    /// table it may have replaced, and the fake network namespace flag (only
    /// ever set, as the C never clears it).
    pub fn store(&mut self, tracee: NetlinkTracee) {
        if let Some(table) = tracee.netlink_fds {
            self.tables.insert(tracee.pid, table);
        }
        if tracee.fake_netns {
            self.fake_netns.insert(tracee.pid);
        }
    }

    /// The pending flags of a tracee, mutably.
    pub fn pending_mut(&mut self, pid: i32) -> &mut NetlinkPending {
        self.pending.entry(pid).or_default()
    }

    /// `TALLOC_FREE(tracee)`: the tracee's state goes with it.
    pub fn free(&mut self, pid: i32) {
        self.tables.remove(&pid);
        self.fake_netns.remove(&pid);
        self.clone_stripped_newnet.remove(&pid);
        self.pending.remove(&pid);
    }

    /// The thread of an execve becomes the process the leader was
    /// (`get_execve_tracee()`): its state takes the leader's pid.
    pub fn rename(&mut self, from: i32, to: i32) {
        if from == to {
            return;
        }
        if let Some(table) = self.tables.remove(&from) {
            self.tables.insert(to, table);
        }
        if self.fake_netns.remove(&from) {
            self.fake_netns.insert(to);
        }
        if self.clone_stripped_newnet.remove(&from) {
            self.clone_stripped_newnet.insert(to);
        }
        if let Some(pending) = self.pending.remove(&from) {
            self.pending.insert(to, pending);
        }
    }
}

/// `record_netlink_socket(tracee, result)`: record the NETLINK_ROUTE socket
/// the socket(2) of `pid` got -- the substitute PRoot made, or the real one
/// it watches -- so the netlink syscalls on it can be emulated.
pub(crate) fn record_netlink_socket(state: &mut NetlinkState, pid: i32, result: i32) {
    let pending = state.pending.get(&pid).copied().unwrap_or_default();
    if !pending.fake_socket && !pending.real_socket {
        return;
    }
    if result >= 0 {
        let mut tracee = state.tracee(pid);
        let mut os = AppNetlinkOs;
        if netlink_rs::add_netlink_socket(&mut os, &mut tracee, result, pending.fake_socket)
            .is_none()
        {
            eprintln!("proot warning: can't track netlink socket {result}");
        }
        state.store(tracee);
    }
    let pending = state.pending_mut(pid);
    pending.fake_socket = false;
    pending.real_socket = false;
}

/// The host side of the netlink logic for one tracee: the kernel calls the
/// C makes from PRoot's process, the tracee only named for its /proc files.
pub struct AppNetlinkOs;

impl NetlinkOs for AppNetlinkOs {
    fn fd_link(&mut self, pid: i32, fd: i32) -> Result<String, i32> {
        use std::os::unix::ffi::OsStrExt;
        let link = std::fs::read_link(format!("/proc/{pid}/fd/{fd}"))
            .map_err(|error| -error.raw_os_error().unwrap_or(1))?;
        // The C reads the link into a char[64] with readlink(..., size - 1).
        let bytes = link.as_os_str().as_bytes();
        Ok(String::from_utf8_lossy(&bytes[..bytes.len().min(63)]).into_owned())
    }

    fn uid(&self) -> u32 {
        // SAFETY: getuid(2) reads a constant of the process.
        unsafe { libc::getuid() }
    }

    fn pid(&self) -> i32 {
        std::process::id() as i32
    }

    fn thread_group_id(&mut self, pid: i32) -> Result<i32, i32> {
        let status = std::fs::read_to_string(format!("/proc/{pid}/status")).map_err(|_| -1)?;
        tracee_registry_rs::read_proc_status_ids(&status).map(|(tgid, _, _)| tgid)
    }

    fn unix_dgram_socket(&mut self) -> Result<OwnedFd, i32> {
        // SAFETY: socket(2) creates a new descriptor, which we own.
        let fd = unsafe {
            libc::socket(
                libc::AF_UNIX,
                libc::SOCK_DGRAM | libc::SOCK_NONBLOCK | libc::SOCK_CLOEXEC,
                0,
            )
        };
        if fd < 0 {
            return Err(errno());
        }
        // SAFETY: fd is a fresh descriptor nobody else owns.
        Ok(unsafe { OwnedFd::from_raw_fd(fd) })
    }

    fn set_passcred(&mut self, fd: BorrowedFd<'_>) -> Result<(), i32> {
        let on: libc::c_int = 1;
        // SAFETY: the option value is a valid int for SO_PASSCRED.
        let status = unsafe {
            libc::setsockopt(
                fd.as_raw_fd(),
                libc::SOL_SOCKET,
                libc::SO_PASSCRED,
                &on as *const libc::c_int as *const libc::c_void,
                std::mem::size_of::<libc::c_int>() as libc::socklen_t,
            )
        };
        if status < 0 { Err(errno()) } else { Ok(()) }
    }

    fn bind_abstract(&mut self, fd: BorrowedFd<'_>, address: &[u8]) -> Result<(), i32> {
        // SAFETY: address is a whole sockaddr_un (family then the abstract
        // name), read for its length during the call.
        let status = unsafe {
            libc::bind(
                fd.as_raw_fd(),
                address.as_ptr().cast(),
                address.len() as libc::socklen_t,
            )
        };
        if status < 0 { Err(errno()) } else { Ok(()) }
    }

    fn recv_credential(
        &mut self,
        peer: BorrowedFd<'_>,
        buffer: &mut [u8],
    ) -> Result<Option<(u32, usize)>, i32> {
        // SAFETY: the message points to our own iovec and control buffer,
        // and recvmsg writes at most their lengths.
        unsafe {
            let mut control = [0u8; 64];
            let mut iov = libc::iovec {
                iov_base: buffer.as_mut_ptr().cast(),
                iov_len: buffer.len(),
            };
            let mut message: libc::msghdr = std::mem::zeroed();
            message.msg_iov = &mut iov;
            message.msg_iovlen = 1;
            message.msg_control = control.as_mut_ptr().cast();
            message.msg_controllen = control.len();

            let result = libc::recvmsg(peer.as_raw_fd(), &mut message, libc::MSG_DONTWAIT);
            if result < 0 {
                return Err(errno());
            }
            let size = result as usize;

            let header = libc::CMSG_FIRSTHDR(&message);
            if header.is_null() {
                return Ok(None);
            }
            let header = &*header;
            if header.cmsg_level != libc::SOL_SOCKET
                || header.cmsg_type != libc::SCM_CREDENTIALS
                || (header.cmsg_len as usize)
                    < libc::CMSG_LEN(std::mem::size_of::<libc::ucred>() as u32) as usize
            {
                return Ok(None);
            }
            let credentials =
                std::ptr::read_unaligned(libc::CMSG_DATA(header).cast::<libc::ucred>());
            Ok(Some((credentials.uid, size)))
        }
    }
}

/// `errno`, as a negated errno.
fn errno() -> i32 {
    -std::io::Error::last_os_error().raw_os_error().unwrap_or(1)
}

/// `host_blocks_af_netlink(tracee)`: whether the host denies AF_NETLINK, so
/// PRoot has to substitute it, and what the probe saw when it just ran (the
/// C's `blocked_op` / `saved_errno` for its verbose message). The probe is
/// cached in the state, as the C's static is.
pub fn host_blocks_af_netlink(
    state: &mut NetlinkState,
) -> (bool, Option<netlink_msg_rs::NetlinkBlock>) {
    let mut block = None;
    let blocked = netlink_msg_rs::host_blocks_af_netlink(&mut state.probe, || {
        block = probe_af_netlink();
        block
    });
    (blocked, block)
}

/// What bubblewrap's loopback_setup() does: socket(), bind() with
/// `nl_groups == 0`, then a RTM_NEWADDR send, which LSMs may deny per message
/// type. Returns what was denied, if anything.
fn probe_af_netlink() -> Option<netlink_msg_rs::NetlinkBlock> {
    use netlink_msg_rs::NetlinkBlock;

    // SAFETY: socket(2) makes a descriptor we own; it is closed below.
    let fd = unsafe {
        libc::socket(
            libc::AF_NETLINK,
            libc::SOCK_RAW | libc::SOCK_CLOEXEC,
            libc::NETLINK_ROUTE,
        )
    };
    if fd < 0 {
        return Some(NetlinkBlock::Socket(-errno()));
    }

    // SAFETY: an all-zero sockaddr_nl is valid, its family is the only
    // field the kernel reads with this length.
    let mut address: libc::sockaddr_nl = unsafe { std::mem::zeroed() };
    address.nl_family = libc::AF_NETLINK as libc::sa_family_t;
    let length = std::mem::size_of::<libc::sockaddr_nl>() as libc::socklen_t;
    // SAFETY: address is a valid sockaddr_nl of the given length.
    if unsafe { libc::bind(fd, (&raw const address).cast(), length) } < 0 {
        let error = -errno();
        // SAFETY: fd is ours.
        unsafe { libc::close(fd) };
        return Some(NetlinkBlock::Bind(error));
    }

    // struct { struct nlmsghdr nlh; struct ifaddrmsg ifa; }: RTM_NEWADDR on
    // the AF_UNSPEC family, which rtnetlink refuses anyway, sent without
    // waiting for the answer.
    let mut request = [0u8; 24];
    request[0..4].copy_from_slice(&(24u32).to_ne_bytes());
    request[4..6].copy_from_slice(&20u16.to_ne_bytes()); // RTM_NEWADDR
    request[6..8].copy_from_slice(&(0x1u16 | 0x4u16).to_ne_bytes()); // NLM_F_REQUEST | NLM_F_ACK
    request[8..12].copy_from_slice(&1u32.to_ne_bytes());
    // ifa_family stays AF_UNSPEC.
    // SAFETY: the request and the address are valid for the call's duration.
    let sent = unsafe {
        libc::sendto(
            fd,
            request.as_ptr().cast(),
            request.len(),
            libc::MSG_DONTWAIT,
            (&raw const address).cast(),
            length,
        )
    };
    let error = -errno();
    // SAFETY: fd is ours.
    unsafe { libc::close(fd) };

    // Both failures of the write are reported asynchronously, as a netlink
    // reply we never read: only a send(2) that fails outright means the
    // message was denied passage to the kernel.
    if sent < 0 && (error == -libc::EACCES || error == -libc::EPERM) {
        return Some(NetlinkBlock::Sendto(error));
    }
    None
}

/// `relay_route_dump()`: relay a routing-table dump from the host kernel over
/// a socket of our own, rewriting the sequence numbers and appending the
/// missing NLMSG_DONE. Returns 0 when the host won't cooperate.
pub fn relay_route_dump(req: &[u8], out: &mut [u8], max: usize, seq: u32, pid: u32) -> usize {
    // SAFETY: socket(2) makes a descriptor we own; it is closed below.
    let fd = unsafe {
        libc::socket(
            libc::AF_NETLINK,
            libc::SOCK_RAW | libc::SOCK_CLOEXEC,
            libc::NETLINK_ROUTE,
        )
    };
    if fd < 0 {
        return netlink_msg_rs::relay_route_dump(
            req,
            out,
            max,
            seq,
            pid,
            None,
            |_, _| false,
            |_| Vec::new(),
        );
    }

    // A 1 second receive timeout, as the C sets.
    let timeout = libc::timeval {
        tv_sec: 1,
        tv_usec: 0,
    };
    // SAFETY: the timeout is a valid timeval for SO_RCVTIMEO.
    unsafe {
        libc::setsockopt(
            fd,
            libc::SOL_SOCKET,
            libc::SO_RCVTIMEO,
            (&raw const timeout).cast(),
            std::mem::size_of::<libc::timeval>() as libc::socklen_t,
        );
    }

    let offset = netlink_msg_rs::relay_route_dump(
        req,
        out,
        max,
        seq,
        pid,
        Some(fd),
        |fd, data| {
            // SAFETY: an all-zero sockaddr_nl is valid; the kernel is the
            // destination of the dump request.
            let mut address: libc::sockaddr_nl = unsafe { std::mem::zeroed() };
            address.nl_family = libc::AF_NETLINK as libc::sa_family_t;
            // SAFETY: data and address are valid for the call's duration.
            unsafe {
                libc::sendto(
                    fd,
                    data.as_ptr().cast(),
                    data.len(),
                    0,
                    (&raw const address).cast(),
                    std::mem::size_of::<libc::sockaddr_nl>() as libc::socklen_t,
                ) >= 0
            }
        },
        |fd| {
            let mut buffer = vec![0u8; 8192];
            // SAFETY: buffer is ours, the kernel writes at most its length.
            let size = unsafe { libc::recv(fd, buffer.as_mut_ptr().cast(), buffer.len(), 0) };
            if size <= 0 {
                return Vec::new();
            }
            buffer.truncate(size as usize);
            buffer
        },
    );
    // SAFETY: fd is ours.
    unsafe { libc::close(fd) };
    offset
}

/// `may_be_unix_socket(tracee, fd)`: whether the descriptor may be a Unix
/// domain socket. The kernel tells the protocol through an extended
/// attribute, which older kernels don't provide: then it may be one.
pub fn may_be_unix_socket(pid: i32, fd: i32) -> bool {
    let path = format!("/proc/{pid}/fd/{fd}");
    let Ok(path) = std::ffi::CString::new(path) else {
        return true;
    };
    let mut name = [0u8; 31];
    // SAFETY: path is a valid C string, name a buffer of its size.
    let length = unsafe {
        libc::getxattr(
            path.as_ptr(),
            c"system.sockprotoname".as_ptr(),
            name.as_mut_ptr().cast(),
            name.len(),
        )
    };
    if length < 0 {
        return true;
    }
    name[..length as usize].starts_with(b"UNIX")
}

/// The host's interfaces as `getifaddrs(3)` reports them.
pub fn host_links() -> Vec<HostLink> {
    let mut links = Vec::new();
    // SAFETY: getifaddrs fills a linked list, which freeifaddrs releases.
    let mut head: *mut libc::ifaddrs = std::ptr::null_mut();
    if unsafe { libc::getifaddrs(&mut head) } != 0 {
        return links;
    }
    // The C opens an AF_INET dgram socket for the MTU and hardware address
    // ioctls; without it they are only best effort.
    // SAFETY: socket(2) makes a descriptor we own; it is closed below.
    let sock = unsafe { libc::socket(libc::AF_INET, libc::SOCK_DGRAM | libc::SOCK_CLOEXEC, 0) };

    let mut seen: Vec<Vec<u8>> = Vec::new();
    let mut ifa = head;
    while !ifa.is_null() {
        // SAFETY: ifa is an entry of the list getifaddrs returned.
        let entry = unsafe { &*ifa };
        ifa = entry.ifa_next;
        if entry.ifa_name.is_null() {
            continue;
        }
        // SAFETY: ifa_name is a NUL-terminated string.
        let name = unsafe { std::ffi::CStr::from_ptr(entry.ifa_name) }
            .to_bytes()
            .to_vec();
        if seen.contains(&name) {
            continue;
        }
        if seen.len() < 64 {
            seen.push(name.clone());
        }

        let loopback = entry.ifa_flags & libc::IFF_LOOPBACK as u32 != 0;
        let mut iftype = if loopback {
            netlink_msg_rs::ARPHRD_LOOPBACK
        } else {
            ARPHRD_ETHER
        };
        let mut mtu = if loopback { 65536 } else { 1500 };
        let mut hwaddr: Vec<u8> = Vec::new();
        let mut ifindex = interface_index(&name);

        // AF_PACKET entries carry the authoritative index, type and address.
        if !entry.ifa_addr.is_null() {
            // SAFETY: ifa_addr points to a sockaddr whose family we read.
            let family = unsafe { (*entry.ifa_addr).sa_family as i32 };
            if family == libc::AF_PACKET {
                // SAFETY: an AF_PACKET address is a sockaddr_ll.
                let link = unsafe { &*(entry.ifa_addr as *const libc::sockaddr_ll) };
                if link.sll_ifindex != 0 {
                    ifindex = link.sll_ifindex;
                }
                iftype = link.sll_hatype;
                if link.sll_halen > 0 && link.sll_halen as usize <= 8 {
                    hwaddr = link.sll_addr[..link.sll_halen as usize].to_vec();
                }
            }
        }

        if sock >= 0 {
            // SAFETY: an all-zero ifreq is valid; only ifr_name is set.
            let mut request: libc::ifreq = unsafe { std::mem::zeroed() };
            set_ifr_name(&mut request, &name);
            // SAFETY: request is a valid ifreq for the ioctl.
            if unsafe { libc::ioctl(sock, libc::SIOCGIFMTU as _, &mut request) } == 0 {
                // SAFETY: SIOCGIFMTU wrote the MTU in the union.
                mtu = unsafe { request.ifr_ifru.ifru_mtu } as u32;
            }
            if hwaddr.is_empty() {
                // SAFETY: an all-zero ifreq is valid; only ifr_name is set.
                let mut request: libc::ifreq = unsafe { std::mem::zeroed() };
                set_ifr_name(&mut request, &name);
                // SAFETY: request is a valid ifreq for the ioctl.
                if unsafe { libc::ioctl(sock, libc::SIOCGIFHWADDR as _, &mut request) } == 0 {
                    // SAFETY: SIOCGIFHWADDR wrote the address in the union.
                    let address = unsafe { request.ifr_ifru.ifru_hwaddr };
                    iftype = address.sa_family as u16;
                    hwaddr = address.sa_data[..6]
                        .iter()
                        .map(|&byte| byte.to_ne_bytes()[0])
                        .collect();
                }
            }
        }

        links.push(HostLink {
            name,
            ifindex,
            iftype,
            ifflags: entry.ifa_flags,
            mtu,
            hwaddr,
        });
    }

    if sock >= 0 {
        // SAFETY: sock is ours.
        unsafe { libc::close(sock) };
    }
    // SAFETY: head is the list getifaddrs returned.
    unsafe { libc::freeifaddrs(head) };
    links
}

/// The host's addresses as `getifaddrs(3)` reports them.
pub fn host_addrs() -> Vec<HostAddr> {
    let mut addrs = Vec::new();
    // SAFETY: getifaddrs fills a linked list, which freeifaddrs releases.
    let mut head: *mut libc::ifaddrs = std::ptr::null_mut();
    if unsafe { libc::getifaddrs(&mut head) } != 0 {
        return addrs;
    }

    let mut ifa = head;
    while !ifa.is_null() {
        // SAFETY: ifa is an entry of the list getifaddrs returned.
        let entry = unsafe { &*ifa };
        ifa = entry.ifa_next;
        if entry.ifa_name.is_null() || entry.ifa_addr.is_null() {
            continue;
        }
        // SAFETY: ifa_addr points to a sockaddr whose family we read.
        let family = unsafe { (*entry.ifa_addr).sa_family as i32 };
        if family != libc::AF_INET && family != libc::AF_INET6 {
            continue;
        }
        // SAFETY: ifa_name is a NUL-terminated string.
        let name = unsafe { std::ffi::CStr::from_ptr(entry.ifa_name) }
            .to_bytes()
            .to_vec();
        let (address, mask) = if family == libc::AF_INET {
            // SAFETY: an AF_INET address is a sockaddr_in.
            let address = unsafe { &*(entry.ifa_addr as *const libc::sockaddr_in) };
            let mask = (!entry.ifa_netmask.is_null()).then(|| {
                // SAFETY: an AF_INET netmask is a sockaddr_in.
                unsafe { &*(entry.ifa_netmask as *const libc::sockaddr_in) }
                    .sin_addr
                    .s_addr
                    .to_ne_bytes()
                    .to_vec()
            });
            (address.sin_addr.s_addr.to_ne_bytes().to_vec(), mask)
        } else {
            // SAFETY: an AF_INET6 address is a sockaddr_in6.
            let address = unsafe { &*(entry.ifa_addr as *const libc::sockaddr_in6) };
            let mask = (!entry.ifa_netmask.is_null()).then(|| {
                // SAFETY: an AF_INET6 netmask is a sockaddr_in6.
                unsafe { &*(entry.ifa_netmask as *const libc::sockaddr_in6) }
                    .sin6_addr
                    .s6_addr
                    .to_vec()
            });
            (address.sin6_addr.s6_addr.to_vec(), mask)
        };
        let ifindex = interface_index(&name);
        addrs.push(HostAddr {
            name,
            ifindex,
            family: family as u8,
            addr: address,
            mask,
        });
    }

    // SAFETY: head is the list getifaddrs returned.
    unsafe { libc::freeifaddrs(head) };
    addrs
}

/// `ARPHRD_ETHER`.
const ARPHRD_ETHER: u16 = 1;

/// `if_nametoindex(name)`, 0 when unknown.
pub(crate) fn interface_index(name: &[u8]) -> i32 {
    let Ok(name) = std::ffi::CString::new(name) else {
        return 0;
    };
    // SAFETY: name is a valid NUL-terminated string.
    unsafe { libc::if_nametoindex(name.as_ptr()) as i32 }
}

/// Copy `name` into `ifr_name`, as the C's strncpy(ifr_name, name, IFNAMSIZ-1).
fn set_ifr_name(request: &mut libc::ifreq, name: &[u8]) {
    for (slot, byte) in request
        .ifr_name
        .iter_mut()
        .zip(name.iter().take(libc::IFNAMSIZ - 1))
    {
        *slot = *byte as libc::c_char;
    }
}

// The socketcall(2) subcall numbers (`linux/net.h`), named as the C does.
/// `SYS_SOCKET`.
const SYS_SOCKET: u64 = 1;
/// `SYS_BIND`.
const SYS_BIND: u64 = 2;
/// `SYS_CONNECT`.
const SYS_CONNECT: u64 = 3;
/// `SYS_ACCEPT`.
const SYS_ACCEPT: u64 = 5;
/// `SYS_GETSOCKNAME`.
const SYS_GETSOCKNAME: u64 = 6;
/// `SYS_GETPEERNAME`.
const SYS_GETPEERNAME: u64 = 7;
/// `SYS_SEND`.
const SYS_SEND: u64 = 9;
/// `SYS_RECV`.
const SYS_RECV: u64 = 10;
/// `SYS_SENDTO`.
const SYS_SENDTO: u64 = 11;
/// `SYS_RECVFROM`.
const SYS_RECVFROM: u64 = 12;
/// `SYS_SENDMSG`.
const SYS_SENDMSG: u64 = 16;
/// `SYS_RECVMSG`.
const SYS_RECVMSG: u64 = 17;
/// `SYS_ACCEPT4`.
const SYS_ACCEPT4: u64 = 18;
/// `SYS_RECVMMSG`.
const SYS_RECVMMSG: u64 = 19;
/// `SYS_SENDMMSG`.
const SYS_SENDMMSG: u64 = 20;

/// The socket record shared by every descriptor that refers to it.
type SharedSocket = Rc<RefCell<netlink_rs::NetlinkSocket>>;

/// Run `f` over the pending reply of `socket`: the C keeps it in the
/// socket's `reply` / `reply_len` / `reply_off` fields, while the message
/// logic of `netlink-msg-rs` works on a [`netlink_msg_rs::FakeNetlinkReply`].
fn with_fake_reply<R>(
    socket: &SharedSocket,
    f: impl FnOnce(&mut netlink_msg_rs::FakeNetlinkReply) -> R,
) -> R {
    let mut reply = {
        let borrowed = socket.borrow();
        let bytes = borrowed.reply.as_deref().unwrap_or(&[]);
        let used = &bytes[..borrowed.reply_len.min(bytes.len())];
        netlink_msg_rs::FakeNetlinkReply::from_pending(used, borrowed.reply_off)
    };
    let result = f(&mut reply);
    let (bytes, off) = reply.into_pending();
    let mut borrowed = socket.borrow_mut();
    borrowed.reply_len = bytes.len();
    borrowed.reply_off = off;
    borrowed.reply = (!bytes.is_empty()).then_some(bytes);
    result
}

/// Relay the routing dump a RTM_GETROUTE dump request asks for, if the
/// request is one: the C does it in its RTM_GETROUTE case.
fn relay_route_dump_request(
    request: &[u8],
    out: &mut [u8],
    max: usize,
    port_id: u32,
) -> Option<usize> {
    /// `sizeof(struct nlmsghdr)`.
    const NLMSG_HDRLEN: usize = 16;
    const RTM_GETROUTE: u16 = 26;
    const NLM_F_DUMP: u16 = 0x300;

    if request.len() < NLMSG_HDRLEN {
        return None;
    }
    let mtype = u16::from_ne_bytes([request[4], request[5]]);
    let flags = u16::from_ne_bytes([request[6], request[7]]);
    if mtype != RTM_GETROUTE || flags & NLM_F_DUMP != NLM_F_DUMP {
        return None;
    }
    let seq = u32::from_ne_bytes([request[8], request[9], request[10], request[11]]);
    Some(relay_route_dump(request, out, max, seq, port_id))
}

impl EnterStage<'_> {
    /// `sizeof_word(tracee)`.
    fn word_size(&self) -> usize {
        self.regs.sizeof_word()
    }

    /// The host side of the netlink logic for this tracee.
    fn netlink_os(&self) -> AppNetlinkOs {
        AppNetlinkOs
    }

    /// `read_data()`, with a failed read as `None` (the netlink helpers
    /// treat it as "nothing").
    fn nl_read(&mut self, address: u64, size: usize) -> Option<Vec<u8>> {
        self.read_data(address, size).ok()
    }

    /// `write_data(tracee, address, data)`.
    fn nl_write(&mut self, address: u64, data: &[u8]) -> Result<(), i32> {
        mem_rs::write_data(
            &crate::tracee_mem::LiveMemory::new(self.pid, self.regs.is_32on64_mode()),
            address,
            data,
        )
    }

    /// `peek_uint32(tracee, address)`.
    fn nl_peek_u32(&mut self, address: u64) -> Result<u32, i32> {
        let data = self.read_data(address, 4)?;
        match <[u8; 4]>::try_from(data.as_slice()) {
            Ok(bytes) => Ok(u32::from_ne_bytes(bytes)),
            // read_data fills the whole buffer or fails.
            Err(_) => Err(-14), // -EFAULT
        }
    }

    /// `poke_uint32(tracee, address, value)`.
    fn nl_poke_u32(&mut self, address: u64, value: u32) -> Result<(), i32> {
        self.nl_write(address, &value.to_ne_bytes())
    }

    /// `msghdr_first_iovec(tracee, msghdr_addr, &base, &len)`.
    fn nl_first_iovec(&mut self, msghdr_addr: u64) -> Option<(u64, u64)> {
        let word_size = self.word_size();
        netlink_msg_rs::msghdr_first_iovec(msghdr_addr, word_size, |address| {
            self.peek_word(address).ok()
        })
    }

    /// The `(base, len)` pairs of the iovec array at `iov_ptr`, as far as
    /// they are readable (the walk of `scatter_fake_netlink_reply()`).
    fn nl_read_iovecs(&mut self, iov_ptr: u64, iov_count: u64) -> Vec<(u64, u64)> {
        let word_size = self.word_size() as u64;
        let mut iovs = Vec::new();
        for index in 0..iov_count {
            let Ok(base) = self.peek_word(iov_ptr + index * 2 * word_size) else {
                break;
            };
            let Ok(len) = self.peek_word(iov_ptr + index * 2 * word_size + word_size) else {
                break;
            };
            iovs.push((base, len));
        }
        iovs
    }

    /// `get_netlink_socket(tracee, fd)`.
    pub(crate) fn netlink_socket(&mut self, fd: i32) -> Option<SharedSocket> {
        let tracee = self.netlink.tracee(self.pid);
        let mut os = self.netlink_os();
        netlink_rs::get_netlink_socket(&mut os, &tracee, fd)
    }

    /// `fake_netlink_socket(tracee, fd)`: the socket only when PRoot
    /// substituted an AF_UNIX one for it.
    pub(crate) fn netlink_fake_socket(&mut self, fd: i32) -> Option<SharedSocket> {
        self.netlink_socket(fd)
            .filter(|socket| socket.borrow().fake)
    }

    /// `host_blocks_af_netlink(tracee)`.
    fn host_blocks_af_netlink(&mut self) -> bool {
        let (blocked, block) = host_blocks_af_netlink(self.netlink);
        if let Some(block) = block {
            let (operation, error) = match block {
                netlink_msg_rs::NetlinkBlock::Socket(error) => ("socket", error),
                netlink_msg_rs::NetlinkBlock::Bind(error) => ("bind", error),
                netlink_msg_rs::NetlinkBlock::Sendto(error) => ("sendto", error),
            };
            if self.verbose >= 1 {
                eprintln!(
                    "proot info: AF_NETLINK {operation} denied by host ({}); enabling AF_UNIX fallback for sandbox helpers",
                    crate::runtime::strerror(-error)
                );
            }
        }
        blocked
    }

    /// `substitute_netlink_socket(tracee, domain, &type, protocol)`:
    /// whether an AF_UNIX socket is to be made instead.
    fn substitute_netlink_socket(&mut self, domain: u64, r#type: &mut u64, protocol: u64) -> bool {
        if domain != libc::AF_NETLINK as u64 || protocol != libc::NETLINK_ROUTE as u64 {
            return false;
        }
        self.request_sysexit();
        if !self.host_blocks_af_netlink() {
            self.netlink.pending_mut(self.pid).real_socket = true;
            return false;
        }
        // A non-blocking socket has to report EAGAIN once the reply is
        // read: event loops count on it.
        *r#type =
            libc::SOCK_DGRAM as u64 | (*r#type & (libc::SOCK_CLOEXEC | libc::SOCK_NONBLOCK) as u64);
        self.netlink.pending_mut(self.pid).fake_socket = true;
        true
    }

    /// `connect_fake_netlink_socket(tracee, sock, fd, socketcall)`: turn the
    /// bind(2) / connect(2) of a fake socket into a connect(2) to PRoot's
    /// peer, or answer it directly.
    pub(crate) fn netlink_connect_fake(&mut self, fd: i32, socketcall: bool) {
        let Some(socket) = self.netlink_fake_socket(fd) else {
            return;
        };
        let mut os = self.netlink_os();
        let peer = socket
            .borrow()
            .peer
            .as_ref()
            .map_or(-1, std::os::fd::AsRawFd::as_raw_fd);
        let opened = {
            let mut borrowed = socket.borrow_mut();
            let count = &mut self.netlink.peer_count;
            netlink_msg_rs::connect_fake_netlink_socket(peer, || {
                netlink_rs::open_netlink_peer(&mut os, &mut borrowed, count)
            })
        };
        if let netlink_msg_rs::ConnectFakeNetlinkSocket::ConnectPeer(address) = opened {
            let length = address.len() as u64;
            let address_ptr =
                crate::tracee_mem::alloc_on_stack(self.regs, self.tracee, self.arch, address.len());
            let mut connected = false;
            if address_ptr != 0 && self.nl_write(address_ptr, &address).is_ok() {
                if socketcall {
                    let word_size = self.word_size();
                    let (status, arg2) = {
                        let mut memory = SocketMemory {
                            pid: self.pid,
                            fs: self.fs,
                            regs: self.regs,
                            tracee: self.tracee,
                            arch: self.arch,
                        };
                        let mut arg2 = 0;
                        let status = socket_rs::SocketTranslator::push_socketcall_args(
                            &mut memory,
                            &[fd as u64, address_ptr, length],
                            word_size,
                            &mut arg2,
                        );
                        (status, arg2)
                    };
                    if status == 0 {
                        self.regs.poke(Reg::Arg2, arg2);
                        self.regs.poke(Reg::Arg1, SYS_CONNECT);
                        connected = true;
                    }
                } else {
                    self.regs.poke(Reg::Arg2, address_ptr);
                    self.regs.poke(Reg::Arg3, length);
                    self.regs
                        .set_sysnum(sysnum_rs::sysnum::Sysnum::connect as i32);
                    connected = true;
                }
            }
            if connected {
                self.netlink.pending_mut(self.pid).connect = true;
                self.request_sysexit();
                return;
            }
            netlink_rs::close_netlink_peer(&mut socket.borrow_mut());
        }
        // done: the syscall succeeds as a netlink one would.
        self.regs.poke(Reg::Result, 0);
        self.regs.set_sysnum(syscall_rs::PR_VOID);
    }

    /// `write_fake_netlink_sockname(tracee, addr_ptr, size_ptr, nl_pid)`.
    pub(crate) fn netlink_write_sockname(
        &mut self,
        address: u64,
        size_address: u64,
        port_id: u32,
    ) -> i32 {
        if size_address == 0 {
            return -22; // -EINVAL
        }
        let in_size = match self.nl_peek_u32(size_address) {
            Ok(size) => size,
            Err(status) => return status,
        };
        let (written, out_size) = netlink_msg_rs::fake_netlink_sockname(in_size, port_id);
        if address != 0 && in_size > 0 {
            let copy = (in_size as usize).min(written.len());
            if self.nl_write(address, &written[..copy]).is_err() {
                return -14; // -EFAULT
            }
        }
        match self.nl_poke_u32(size_address, out_size) {
            Ok(()) => 0,
            Err(status) => status,
        }
    }

    /// `case PR_socket` of the enter stage.
    pub(crate) fn netlink_socket_case(&mut self) -> i32 {
        let domain = self.regs.peek(false, Reg::Arg1);
        let mut r#type = self.regs.peek(false, Reg::Arg2);
        let protocol = self.regs.peek(false, Reg::Arg3);
        if self.substitute_netlink_socket(domain, &mut r#type, protocol) {
            self.regs.poke(Reg::Arg1, libc::AF_UNIX as u64);
            self.regs.poke(Reg::Arg2, r#type);
            self.regs.poke(Reg::Arg3, 0);
        }
        0
    }

    /// `answer_fake_netlink_request(socket, request)`.
    fn answer_fake_netlink_request(&mut self, socket: &SharedSocket, request: &[u8]) {
        let port_id = socket.borrow().port_id;
        let links = host_links();
        let addrs = host_addrs();
        let mut out = [0u8; netlink_msg_rs::MAX_FAKE_NETLINK_REPLY];
        let max = out.len();
        let route_dump = relay_route_dump_request(request, &mut out, max, port_id);
        let length = netlink_msg_rs::answer_fake_netlink_request(
            request, &mut out, max, port_id, &links, &addrs, route_dump,
        );
        let mut borrowed = socket.borrow_mut();
        borrowed.reply = Some(out[..length].to_vec());
        borrowed.reply_len = length;
        borrowed.reply_off = 0;
    }

    /// `build_fake_netlink_reply(tracee, socket, buf_addr, buf_len)`.
    fn netlink_build_reply(&mut self, socket: &SharedSocket, buf_addr: u64, buf_len: u64) {
        /// `sizeof(struct nlmsghdr)`.
        const NLMSG_HDRLEN: u64 = 16;
        /// `sizeof(req)`, the C's stack buffer.
        const REQ_SIZE: u64 = 256;

        let request = if buf_addr != 0 && buf_len >= NLMSG_HDRLEN {
            let request_len = buf_len.min(REQ_SIZE);
            self.nl_read(buf_addr, request_len as usize)
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        self.answer_fake_netlink_request(socket, &request);
    }

    /// `read_fake_netlink_requests(socket)`: answer the requests the tracees
    /// wrote on the fake socket with write(2) & co.
    fn read_fake_netlink_requests(&mut self, socket: &SharedSocket) {
        let mut os = AppNetlinkOs;
        let mut requests = Vec::new();
        netlink_msg_rs::read_fake_netlink_requests(
            |buffer| netlink_rs::read_netlink_peer(&mut os, &socket.borrow(), buffer),
            |request| requests.push(request.to_vec()),
        );
        for request in requests {
            self.answer_fake_netlink_request(socket, &request);
        }
    }

    /// `note_netns_netlink_request(tracee, socket, buf_addr, buf_len)`.
    fn note_netns_netlink_request(
        &mut self,
        socket: Option<&SharedSocket>,
        buf_addr: u64,
        buf_len: u64,
    ) {
        let Some(socket) = socket else {
            return;
        };
        let fake_netns = self.netlink.fake_netns.contains(&self.pid);
        let is_netns = {
            let borrowed = socket.borrow();
            netlink_rs::is_netns_netlink_socket(fake_netns, Some(&borrowed))
        };
        if !is_netns {
            return;
        }
        /// `sizeof(struct nlmsghdr)`.
        const NLMSG_HDRLEN: u64 = 16;
        if buf_addr == 0 || buf_len < NLMSG_HDRLEN {
            return;
        }
        let Some(header) = self.nl_read(buf_addr, NLMSG_HDRLEN as usize) else {
            return;
        };
        if let Some(seq) = netlink_msg_rs::note_netns_netlink_request(fake_netns, false, &header) {
            // The reply belongs to the socket, whichever tracee reads it.
            let mut borrowed = socket.borrow_mut();
            borrowed.ack_pending = true;
            borrowed.ack_seq = seq;
        }
    }

    /// `note_netns_netlink_reply(tracee, socket)`: ask for the exit stage
    /// that reads the reply noted above.
    fn note_netns_netlink_reply(&mut self, socket: Option<&SharedSocket>) {
        let Some(socket) = socket else {
            return;
        };
        let note = {
            let borrowed = socket.borrow();
            netlink_rs::note_netns_netlink_reply(Some(&borrowed))
        };
        if note {
            self.request_sysexit();
        }
    }

    /// `emulate_fake_netlink_recvfrom(tracee, socket, buf, len, flags,
    /// addr_ptr, size_ptr, &result)`: the result when the fake socket
    /// answered the receive.
    fn netlink_recvfrom(
        &mut self,
        socket: &SharedSocket,
        buf: u64,
        len: u64,
        flags: i32,
        addr_ptr: u64,
        size_ptr: u64,
    ) -> Option<u64> {
        self.read_fake_netlink_requests(socket);
        let pid = self.pid;
        let answer = with_fake_reply(socket, |reply| {
            netlink_msg_rs::emulate_fake_netlink_recv(
                reply,
                flags,
                Some((buf, len)),
                None,
                None,
                |address, data| {
                    mem_rs::write_data(
                        &crate::tracee_mem::LiveMemory::new(pid, self.regs.is_32on64_mode()),
                        address,
                        data,
                    )
                    .is_ok()
                },
                |_, _| false,
            )
        })?;
        // Hand back a kernel sockaddr_nl source rather than the AF_UNIX
        // address of the substitute.
        if addr_ptr != 0 && size_ptr != 0 {
            let _ = self.netlink_write_sockname(addr_ptr, size_ptr, 0);
        }
        Some(answer.result)
    }

    /// `emulate_fake_netlink_recvmsg(tracee, socket, msghdr_addr, flags,
    /// &result)`: the result when the fake socket answered the receive.
    fn netlink_recvmsg(
        &mut self,
        socket: &SharedSocket,
        msghdr_addr: u64,
        flags: i32,
    ) -> Option<u64> {
        self.read_fake_netlink_requests(socket);
        let word_size = self.word_size() as u64;
        let (msg_name, iov_ptr, iov_count) = if msghdr_addr != 0 {
            (
                self.peek_word(msghdr_addr).unwrap_or(0),
                self.peek_word(msghdr_addr + 2 * word_size).unwrap_or(0),
                self.peek_word(msghdr_addr + 3 * word_size).unwrap_or(0),
            )
        } else {
            (0, 0, 0)
        };
        let iovs = if iov_ptr != 0 && iov_count > 0 {
            self.nl_read_iovecs(iov_ptr, iov_count)
        } else {
            Vec::new()
        };
        let namelen = if msghdr_addr != 0 {
            self.nl_peek_u32(msghdr_addr + word_size).unwrap_or(0)
        } else {
            0
        };
        let pid = self.pid;
        let answer = with_fake_reply(socket, |reply| {
            netlink_msg_rs::emulate_fake_netlink_recv(
                reply,
                flags,
                None,
                (!iovs.is_empty()).then_some(iovs.as_slice()),
                (msghdr_addr != 0).then_some((msg_name, namelen)),
                |address, data| {
                    mem_rs::write_data(
                        &crate::tracee_mem::LiveMemory::new(pid, self.regs.is_32on64_mode()),
                        address,
                        data,
                    )
                    .is_ok()
                },
                |address, data| {
                    mem_rs::write_data(
                        &crate::tracee_mem::LiveMemory::new(pid, self.regs.is_32on64_mode()),
                        address,
                        data,
                    )
                    .is_ok()
                },
            )
        })?;
        // The source address is written by the emulation, its size here.
        if let Some((_, _, out_size)) = answer.source {
            let _ = self.nl_poke_u32(msghdr_addr + word_size, out_size);
        }
        // msg_flags: MSG_TRUNC iff the caller's buffers couldn't hold the
        // whole reply, like the kernel.
        if let Some(msg_flags) = answer.msg_flags {
            let _ = self.nl_poke_u32(msghdr_addr + 6 * word_size, msg_flags as u32);
        }
        Some(answer.result)
    }

    /// `emulate_fake_netlink_sendmsg(tracee, socket, msghdr_addr)`: the
    /// number of bytes pretended sent.
    fn netlink_sendmsg(&mut self, socket: &SharedSocket, msghdr_addr: u64) -> u64 {
        let request = self.nl_first_iovec(msghdr_addr);
        let port_id = socket.borrow().port_id;
        with_fake_reply(socket, |reply| {
            netlink_msg_rs::emulate_fake_netlink_sendmsg(reply, request, |reply, base, len| {
                let request = if base != 0 && len >= 16 {
                    self.nl_read(base, len.min(256) as usize)
                        .unwrap_or_default()
                } else {
                    Vec::new()
                };
                let links = host_links();
                let addrs = host_addrs();
                let mut out = [0u8; netlink_msg_rs::MAX_FAKE_NETLINK_REPLY];
                let max = out.len();
                let route_dump = relay_route_dump_request(&request, &mut out, max, port_id);
                let length = netlink_msg_rs::answer_fake_netlink_request(
                    &request, &mut out, max, port_id, &links, &addrs, route_dump,
                );
                reply.set(&out[..length]);
            })
        })
        .unwrap_or(0)
    }

    /// `case PR_sendto` of the enter stage.
    pub(crate) fn netlink_sendto_case(&mut self) -> i32 {
        let fd = self.regs.peek(false, Reg::Arg1) as i32;
        let buf = self.regs.peek(false, Reg::Arg2);
        let len = self.regs.peek(false, Reg::Arg3);
        let socket = self.netlink_socket(fd);

        let fake_socket = socket.clone().filter(|socket| socket.borrow().fake);
        if let Some(socket) = &fake_socket {
            self.netlink_build_reply(socket, buf, len);
            self.regs.poke(Reg::Result, len);
            self.regs.set_sysnum(syscall_rs::PR_VOID);
            return 0;
        }
        self.note_netns_netlink_request(socket.as_ref(), buf, len);

        // The destination can be a named Unix domain socket, as the
        // address given to connect(2).
        let address = self.regs.peek(false, Reg::Arg5);
        let size = self.regs.peek(false, Reg::Arg6) as usize;
        let temp_directory = path_temp_rs::get_temp_directory()
            .to_string_lossy()
            .into_owned();
        let translated = {
            let mut memory = SocketMemory {
                pid: self.pid,
                fs: self.fs,
                regs: self.regs,
                tracee: self.tracee,
                arch: self.arch,
            };
            self.sockets
                .translate_send_address(&mut memory, address, size, &temp_directory)
        };
        match translated {
            Ok(Some(address)) => {
                self.regs.poke(Reg::Arg5, address);
                self.regs
                    .poke(Reg::Arg6, socket_rs::SIZEOF_SOCKADDR_UN as u64);
                // keep_pushed_args(): don't let a signal handler overwrite
                // the pushed address while the syscall runs.
                self.request_sysexit();
                0
            }
            Ok(None) => 0,
            Err(status) => status,
        }
    }

    /// `case PR_sendmsg` of the enter stage.
    pub(crate) fn netlink_sendmsg_case(&mut self) -> i32 {
        let fd = self.regs.peek(false, Reg::Arg1) as i32;
        let msghdr_addr = self.regs.peek(false, Reg::Arg2);
        let socket = self.netlink_socket(fd);

        let fake_socket = socket.clone().filter(|socket| socket.borrow().fake);
        if let Some(socket) = &fake_socket {
            let result = self.netlink_sendmsg(socket, msghdr_addr);
            self.regs.poke(Reg::Result, result);
            self.regs.set_sysnum(syscall_rs::PR_VOID);
            return 0;
        }
        // Peeking the iovec costs a couple of ptrace calls: only look at
        // the message when it could be a request for a namespace the
        // tracee doesn't have.
        if let Some(socket) = &socket
            && let Some((base, len)) = self.nl_first_iovec(msghdr_addr)
        {
            self.note_netns_netlink_request(Some(socket), base, len);
        }

        let temp_directory = path_temp_rs::get_temp_directory()
            .to_string_lossy()
            .into_owned();
        let word_size = self.word_size();
        let translated = {
            let mut memory = SocketMemory {
                pid: self.pid,
                fs: self.fs,
                regs: self.regs,
                tracee: self.tracee,
                arch: self.arch,
            };
            self.sockets.translate_sendmsg_enter(
                &mut memory,
                msghdr_addr,
                word_size,
                &temp_directory,
            )
        };
        match translated {
            Ok(Some(address)) => {
                self.regs.poke(Reg::Arg2, address);
                self.request_sysexit();
                0
            }
            Ok(None) => 0,
            Err(status) => status,
        }
    }

    /// `case PR_sendmmsg` of the enter stage.
    pub(crate) fn netlink_sendmmsg_case(&mut self) -> i32 {
        let vector = self.regs.peek(false, Reg::Arg2);
        let vlen = self.regs.peek(false, Reg::Arg3) as u32;
        let temp_directory = path_temp_rs::get_temp_directory()
            .to_string_lossy()
            .into_owned();
        let word_size = self.word_size();
        let translated = {
            let mut memory = SocketMemory {
                pid: self.pid,
                fs: self.fs,
                regs: self.regs,
                tracee: self.tracee,
                arch: self.arch,
            };
            self.sockets.translate_sendmmsg_enter(
                &mut memory,
                vector,
                vlen as usize,
                word_size,
                &temp_directory,
            )
        };
        match translated {
            Ok((Some(vector), count)) => {
                self.regs.poke(Reg::Arg2, vector);
                self.regs.poke(Reg::Arg3, count as u64);
                self.request_sysexit();
                0
            }
            Ok((None, count)) => {
                // The C always hands the kernel the count it really
                // translated: after a translation error it must not still
                // cover the untranslated messages.
                if count != vlen as usize {
                    self.regs.poke(Reg::Arg3, count as u64);
                }
                0
            }
            Err(status) => status,
        }
    }

    /// `case PR_recvfrom` of the enter stage.
    pub(crate) fn netlink_recvfrom_case(&mut self) -> i32 {
        let fd = self.regs.peek(false, Reg::Arg1) as i32;
        let socket = self.netlink_socket(fd);
        let fake_socket = socket.clone().filter(|socket| socket.borrow().fake);
        if let Some(socket) = &fake_socket {
            let buf = self.regs.peek(false, Reg::Arg2);
            let len = self.regs.peek(false, Reg::Arg3);
            let flags = self.regs.peek(false, Reg::Arg4) as i32;
            let addr_ptr = self.regs.peek(false, Reg::Arg5);
            let size_ptr = self.regs.peek(false, Reg::Arg6);
            if let Some(result) = self.netlink_recvfrom(socket, buf, len, flags, addr_ptr, size_ptr)
            {
                self.regs.poke(Reg::Result, result);
                self.regs.set_sysnum(syscall_rs::PR_VOID);
                self.sockets.discard_recv_name_sizes();
                return 0;
            }
        }
        self.note_netns_netlink_reply(socket.as_ref());

        // The exit stage detranslates the source of the message.
        let address = self.regs.peek(false, Reg::Arg5);
        let size_address = self.regs.peek(false, Reg::Arg6);
        let prepared = {
            let mut memory = SocketMemory {
                pid: self.pid,
                fs: self.fs,
                regs: self.regs,
                tracee: self.tracee,
                arch: self.arch,
            };
            self.sockets
                .prepare_recvfrom_exit(&mut memory, fd, address, size_address, |fd| {
                    may_be_unix_socket(self.pid, fd)
                })
        };
        if prepared {
            self.request_sysexit();
        }
        0
    }

    /// `case PR_recvmsg` of the enter stage.
    pub(crate) fn netlink_recvmsg_case(&mut self) -> i32 {
        let fd = self.regs.peek(false, Reg::Arg1) as i32;
        let msghdr_addr = self.regs.peek(false, Reg::Arg2);
        let flags = self.regs.peek(false, Reg::Arg3) as i32;
        let socket = self.netlink_socket(fd);
        let fake_socket = socket.clone().filter(|socket| socket.borrow().fake);
        if let Some(socket) = &fake_socket
            && let Some(result) = self.netlink_recvmsg(socket, msghdr_addr, flags)
        {
            self.regs.poke(Reg::Result, result);
            self.regs.set_sysnum(syscall_rs::PR_VOID);
            self.sockets.discard_recv_name_sizes();
            return 0;
        }
        self.note_netns_netlink_reply(socket.as_ref());

        let word_size = self.word_size();
        let prepared = {
            let mut memory = SocketMemory {
                pid: self.pid,
                fs: self.fs,
                regs: self.regs,
                tracee: self.tracee,
                arch: self.arch,
            };
            self.sockets
                .prepare_recvmsg_exit(&mut memory, fd, msghdr_addr, word_size, |fd| {
                    may_be_unix_socket(self.pid, fd)
                })
        };
        if prepared {
            self.request_sysexit();
        }
        0
    }

    /// The `nb_args` words of the socketcall(2) at `args_addr`.
    fn sc_peek_args(&mut self, args_addr: u64, nb_args: usize) -> Result<Vec<u64>, i32> {
        let word_size = self.word_size();
        let (status, args) = {
            let mut memory = SocketMemory {
                pid: self.pid,
                fs: self.fs,
                regs: self.regs,
                tracee: self.tracee,
                arch: self.arch,
            };
            let mut args = vec![0u64; nb_args];
            let status = socket_rs::SocketTranslator::peek_socketcall_args(
                &mut memory,
                args_addr,
                &mut args,
                word_size,
            );
            (status, args)
        };
        if status < 0 { Err(status) } else { Ok(args) }
    }

    /// Push `args` as the socketcall(2) arguments, poking SYSARG_2.
    fn sc_push_args(&mut self, args: &[u64]) -> i32 {
        let word_size = self.word_size();
        let (status, arg2) = {
            let mut memory = SocketMemory {
                pid: self.pid,
                fs: self.fs,
                regs: self.regs,
                tracee: self.tracee,
                arch: self.arch,
            };
            let mut arg2 = 0;
            let status = socket_rs::SocketTranslator::push_socketcall_args(
                &mut memory,
                args,
                word_size,
                &mut arg2,
            );
            (status, arg2)
        };
        if status == 0 {
            self.regs.poke(Reg::Arg2, arg2);
        }
        status
    }

    /// The socketcall(2) case of the enter stage (`case PR_socketcall`).
    pub(crate) fn netlink_socketcall_case(&mut self) -> i32 {
        let word_size = self.word_size() as u64;
        let args_addr = self.regs.peek(false, Reg::Arg2);
        let call = self.regs.peek(false, Reg::Arg1);
        match call {
            SYS_SOCKET => {
                let Ok(mut args) = self.sc_peek_args(args_addr, 3) else {
                    return 0;
                };
                let domain = args[0];
                let mut socket_type = args[1];
                let protocol = args[2];
                if self.substitute_netlink_socket(domain, &mut socket_type, protocol) {
                    args[0] = libc::AF_UNIX as u64;
                    args[1] = socket_type;
                    args[2] = 0;
                    let _ = self.sc_push_args(&args);
                }
                return 0;
            }
            SYS_BIND | SYS_CONNECT => {
                let Ok(fd) = self.peek_word(args_addr) else {
                    return 0;
                };
                if self.netlink_fake_socket(fd as i32).is_some() {
                    self.netlink_connect_fake(fd as i32, true);
                    return 0;
                }
            }
            SYS_RECVMMSG => {
                self.sockets.discard_recv_name_sizes();
                if let Ok(args) = self.sc_peek_args(args_addr, 3) {
                    self.netlink_prepare_recvmmsg(args[0] as i32, args[1], args[2]);
                }
                return 0;
            }
            SYS_RECV | SYS_RECVFROM | SYS_RECVMSG => {
                self.sockets.discard_recv_name_sizes();
                let count = match call {
                    SYS_RECVMSG => 3,
                    SYS_RECV => 4,
                    _ => 6,
                };
                let Ok(read) = self.sc_peek_args(args_addr, count) else {
                    return 0;
                };
                // The C's args[6] is zeroed: recv(2) has no address.
                let mut args = [0u64; 6];
                args[..count].copy_from_slice(&read);
                let fd = args[0] as i32;
                let socket = self.netlink_socket(fd);
                let fake_socket = socket.clone().filter(|socket| socket.borrow().fake);
                if let Some(socket) = &fake_socket {
                    let answered = if call == SYS_RECVMSG {
                        self.netlink_recvmsg(socket, args[1], args[2] as i32)
                    } else {
                        self.netlink_recvfrom(
                            socket,
                            args[1],
                            args[2],
                            args[3] as i32,
                            args[4],
                            args[5],
                        )
                    };
                    if let Some(result) = answered {
                        self.regs.poke(Reg::Result, result);
                        self.regs.set_sysnum(syscall_rs::PR_VOID);
                    }
                    return 0;
                }
                self.note_netns_netlink_reply(socket.as_ref());
                if call == SYS_RECVFROM {
                    self.netlink_prepare_recvfrom(fd, args[4], args[5]);
                } else if call == SYS_RECVMSG {
                    self.netlink_prepare_recvmsg(fd, args[1]);
                }
                return 0;
            }
            SYS_ACCEPT | SYS_ACCEPT4 => {
                // Nothing special to do if no sockaddr was specified; the
                // generic tail below handles the rest.
                match self.peek_word(args_addr + word_size) {
                    Ok(0) => return 0,
                    Ok(_) => {}
                    Err(status) => return status,
                }
                // The C falls through to the getsockname handling with the
                // forced -EINVAL of a bad size pointer.
                return self.netlink_socketcall_name(args_addr, true);
            }
            SYS_GETSOCKNAME | SYS_GETPEERNAME => {
                return self.netlink_socketcall_name(args_addr, false);
            }
            SYS_SEND | SYS_SENDTO | SYS_SENDMSG | SYS_SENDMMSG => {
                if call != SYS_SENDMMSG {
                    let count = if call == SYS_SENDMSG { 2 } else { 3 };
                    let Ok(args) = self.sc_peek_args(args_addr, count) else {
                        // Let the kernel report a bad address.
                        return 0;
                    };
                    let socket = self.netlink_socket(args[0] as i32);
                    let fake_socket = socket.clone().filter(|socket| socket.borrow().fake);
                    if let Some(socket) = &fake_socket {
                        let result = if call == SYS_SENDMSG {
                            self.netlink_sendmsg(socket, args[1])
                        } else {
                            self.netlink_build_reply(socket, args[1], args[2]);
                            args[2]
                        };
                        self.regs.poke(Reg::Result, result);
                        self.regs.set_sysnum(syscall_rs::PR_VOID);
                        return 0;
                    }
                    if call != SYS_SENDMSG {
                        self.note_netns_netlink_request(socket.as_ref(), args[1], args[2]);
                    } else if socket.is_some()
                        && let Some((base, len)) = self.nl_first_iovec(args[1])
                    {
                        self.note_netns_netlink_request(socket.as_ref(), base, len);
                    }
                }
                let mut args_addr = args_addr;
                let temp_directory = path_temp_rs::get_temp_directory()
                    .to_string_lossy()
                    .into_owned();
                let word_size = self.word_size();
                let status = {
                    let mut memory = SocketMemory {
                        pid: self.pid,
                        fs: self.fs,
                        regs: self.regs,
                        tracee: self.tracee,
                        arch: self.arch,
                    };
                    self.sockets.translate_socketcall_send_enter(
                        &mut memory,
                        call,
                        &mut args_addr,
                        word_size,
                        &temp_directory,
                    )
                };
                if status <= 0 {
                    return status;
                }
                self.regs.poke(Reg::Arg2, args_addr);
                self.request_sysexit();
                return 0;
            }
            _ => return 0,
        }

        // The shared tail of the C for bind(2) / connect(2): translate the
        // address and push the arguments back.
        let Ok(sock_addr) = self.peek_word(args_addr + word_size) else {
            return 0;
        };
        let Ok(size) = self.peek_word(args_addr + 2 * word_size) else {
            return 0;
        };
        let saved = sock_addr;
        let (status, new_addr, new_size) = self.socketcall_enter(sock_addr, size, call == SYS_BIND);
        if status <= 0 {
            return status;
        }
        self.regs.poke(Reg::Arg5, saved);
        self.regs.poke(Reg::Arg6, size);
        let _ = self.poke_word(args_addr + word_size, new_addr);
        let _ = self.poke_word(args_addr + 2 * word_size, new_size);
        0
    }

    /// The getsockname(2) / getpeername(2) / accept(2) part of the
    /// socketcall(2) case: the fake netlink sockname, or the size the exit
    /// stage needs (`special` is the accept fall-through).
    fn netlink_socketcall_name(&mut self, args_addr: u64, special: bool) -> i32 {
        let word_size = self.word_size() as u64;
        if !special {
            let Ok(args) = self.sc_peek_args(args_addr, 3) else {
                return 0;
            };
            if let Some(socket) = self.netlink_fake_socket(args[0] as i32) {
                let port_id = socket.borrow().port_id;
                let result = self.netlink_write_sockname(args[1], args[2], port_id);
                self.regs.poke(Reg::Result, result as i64 as u64);
                self.regs.set_sysnum(syscall_rs::PR_VOID);
                return 0;
            }
        }
        let Ok(size_addr) = self.peek_word(args_addr + 2 * word_size) else {
            return 0;
        };
        let mut size = 0u32;
        if let Ok(bytes) = self.read_data(size_addr, 4) {
            size = u32::from_ne_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
        } else if special {
            return -22; // -EINVAL: the C's forced errno
        }
        self.regs.poke(Reg::Arg6, size as u64);
        0
    }

    /// `prepare_recvfrom_exit(fd, address, size_address)` with its exit
    /// request.
    fn netlink_prepare_recvfrom(&mut self, fd: i32, address: u64, size_address: u64) {
        let prepared = {
            let mut memory = SocketMemory {
                pid: self.pid,
                fs: self.fs,
                regs: self.regs,
                tracee: self.tracee,
                arch: self.arch,
            };
            self.sockets
                .prepare_recvfrom_exit(&mut memory, fd, address, size_address, |fd| {
                    may_be_unix_socket(self.pid, fd)
                })
        };
        if prepared {
            self.request_sysexit();
        }
    }

    /// `prepare_recvmsg_exit(fd, address)` with its exit request.
    fn netlink_prepare_recvmsg(&mut self, fd: i32, address: u64) {
        let word_size = self.word_size();
        let prepared = {
            let mut memory = SocketMemory {
                pid: self.pid,
                fs: self.fs,
                regs: self.regs,
                tracee: self.tracee,
                arch: self.arch,
            };
            self.sockets
                .prepare_recvmsg_exit(&mut memory, fd, address, word_size, |fd| {
                    may_be_unix_socket(self.pid, fd)
                })
        };
        if prepared {
            self.request_sysexit();
        }
    }

    /// `prepare_recvmmsg_exit(fd, address, vlen)`.
    fn netlink_prepare_recvmmsg(&mut self, fd: i32, address: u64, vlen: u64) {
        let word_size = self.word_size();
        let mut memory = SocketMemory {
            pid: self.pid,
            fs: self.fs,
            regs: self.regs,
            tracee: self.tracee,
            arch: self.arch,
        };
        let _ =
            self.sockets
                .prepare_recvmmsg_exit(&mut memory, fd, address, vlen, word_size, |fd| {
                    may_be_unix_socket(self.pid, fd)
                });
    }

    /// `case PR_recvmmsg` and `PR_recvmmsg_time64` of the enter stage.
    pub(crate) fn netlink_recvmmsg_case(&mut self) -> i32 {
        self.sockets.discard_recv_name_sizes();
        let fd = self.regs.peek(false, Reg::Arg1) as i32;
        let address = self.regs.peek(false, Reg::Arg2);
        let vlen = self.regs.peek(false, Reg::Arg3);
        self.netlink_prepare_recvmmsg(fd, address, vlen);
        0
    }
}

impl ExitStage<'_> {
    /// `sizeof_word(tracee)`.
    fn word_size(&self) -> usize {
        self.regs.sizeof_word()
    }

    /// The host side of the netlink logic for this tracee.
    fn netlink_os(&self) -> AppNetlinkOs {
        AppNetlinkOs
    }

    /// `poke_uint32(tracee, address, value)`.
    fn nl_poke_u32(&mut self, address: u64, value: u32) -> Result<(), i32> {
        self.write_data(address, &value.to_ne_bytes())
    }

    /// `msghdr_first_iovec(tracee, msghdr_addr, &base, &len)`.
    fn nl_first_iovec(&mut self, msghdr_addr: u64) -> Option<(u64, u64)> {
        let word_size = self.word_size();
        netlink_msg_rs::msghdr_first_iovec(msghdr_addr, word_size, |address| {
            self.peek_word(address).ok()
        })
    }

    /// `handle_netlink_reply_exit(tracee, fd, msghdr, buffer, size, flags)`:
    /// turn the NLMSG_ERROR the kernel sent in reply to a request that
    /// reconfigures a network namespace the tracee only believes it owns
    /// into a successful ack.
    pub(crate) fn handle_netlink_reply_exit(
        &mut self,
        fd: i32,
        msghdr: bool,
        buffer: u64,
        size: u64,
        flags: i32,
    ) {
        let socket = {
            let tracee = self.netlink.tracee(self.pid);
            netlink_rs::netlink_socket(&tracee, fd)
        };
        let Some(socket) = socket else {
            return;
        };
        let (fake, ack_pending, ack_seq) = {
            let borrowed = socket.borrow();
            (borrowed.fake, borrowed.ack_pending, borrowed.ack_seq)
        };
        if fake || !ack_pending {
            return;
        }
        let result = self.regs.peek(false, Reg::Result) as i32;
        if result <= 0 {
            return;
        }
        let (mut address, mut length) = (buffer, size);
        if msghdr {
            match self.nl_first_iovec(buffer) {
                Some((base, len)) => {
                    address = base;
                    length = len;
                }
                None => return,
            }
        }
        // MSG_TRUNC reports the untruncated length, so the buffer may hold
        // less than the result says; MSG_PEEK leaves the reply in the
        // socket, so keep waiting for the read that consumes it.
        let mut len = result as u64;
        if len > length {
            len = length;
        }
        if len > 512 {
            len = 512;
        }
        if address == 0 || len < 20 {
            return;
        }
        let mut reply = vec![0u8; len as usize];
        if self.read_data(address, &mut reply).is_err() {
            return;
        }
        if let netlink_msg_rs::AckResult::Acked(offset) =
            netlink_msg_rs::handle_netlink_reply_exit(&reply, ack_seq)
        {
            let _ = self.nl_poke_u32(address + offset as u64, 0);
            if self.verbose >= 1 {
                eprintln!(
                    "proot info: netlink: acked the request denied to the tracee's would-be network namespace"
                );
            }
        }
        if flags & netlink_msg_rs::MSG_PEEK == 0 {
            socket.borrow_mut().ack_pending = false;
        }
    }

    /// `translate_recvfrom_exit(address, size_address, result)`.
    fn translate_recvfrom_exit(&mut self, address: u64, size_address: u64, result: i32) {
        let mut memory = SocketMemory {
            pid: self.pid,
            fs: self.fs,
            regs: self.regs,
            tracee: self.tracee,
            arch: crate::runtime::HOST_ARCH,
        };
        self.sockets
            .translate_recvfrom_exit(&mut memory, address, size_address, result);
    }

    /// `translate_recvmsg_exit(address, result)`.
    fn translate_recvmsg_exit(&mut self, address: u64, result: i32) {
        let word_size = self.word_size();
        let mut memory = SocketMemory {
            pid: self.pid,
            fs: self.fs,
            regs: self.regs,
            tracee: self.tracee,
            arch: crate::runtime::HOST_ARCH,
        };
        self.sockets
            .translate_recvmsg_exit(&mut memory, address, word_size, result);
    }

    /// `translate_recvmmsg_exit(address, result)`.
    fn translate_recvmmsg_exit(&mut self, address: u64, result: i32) {
        let word_size = self.word_size();
        let mut memory = SocketMemory {
            pid: self.pid,
            fs: self.fs,
            regs: self.regs,
            tracee: self.tracee,
            arch: crate::runtime::HOST_ARCH,
        };
        self.sockets
            .translate_recvmmsg_exit(&mut memory, address, result, word_size);
    }

    /// `finish_fake_netlink_connect(tracee, fd)`: whatever the kernel
    /// answered, the tracee's syscall succeeds; a failed connection leaves
    /// the substitute without its peer.
    pub(crate) fn finish_fake_netlink_connect(&mut self, fd: i32) {
        let result = self.regs.peek(false, Reg::Result) as i32;
        self.netlink.pending_mut(self.pid).connect = false;
        let is_fake = {
            let tracee = self.netlink.tracee(self.pid);
            netlink_rs::netlink_socket(&tracee, fd).is_some_and(|socket| socket.borrow().fake)
        };
        let failed = netlink_msg_rs::finish_fake_netlink_connect(result, is_fake, || {
            let tracee = self.netlink.tracee(self.pid);
            if let Some(socket) = netlink_rs::netlink_socket(&tracee, fd) {
                netlink_rs::close_netlink_peer(&mut socket.borrow_mut());
            }
        });
        if failed && result < 0 && self.verbose >= 1 {
            eprintln!(
                "proot info: netlink: can't connect the substitute socket to PRoot: {}",
                crate::runtime::strerror(-result)
            );
        }
        self.regs.poke(Reg::Result, 0);
    }

    /// `record_netlink_socket(tracee, result)`, the exit stage of
    /// socket(2).
    pub(crate) fn record_netlink_socket(&mut self, result: i32) {
        record_netlink_socket(self.netlink, self.pid, result);
    }

    /// The netlink part of the exit stage's `socket` / `bind` / `connect` /
    /// `recvfrom` / `recvmsg` / `recvmmsg` / `socketcall` / `sendmmsg`
    /// cases: the result the caller has to give the tracee.
    pub(crate) fn netlink_socket_exit(&mut self, sysnum: i32, result: i32) -> i32 {
        let name = sysnum_rs::sysnum::Sysnum::from_number(sysnum).map(|sysnum| sysnum.name());
        match name {
            Some("socket") => {
                self.record_netlink_socket(result);
                result
            }
            Some("bind" | "connect") => {
                let pending_connect = self
                    .netlink
                    .pending
                    .get(&self.pid)
                    .is_some_and(|pending| pending.connect);
                if pending_connect {
                    let fd = self.regs.peek(true, Reg::Arg1) as i32;
                    self.finish_fake_netlink_connect(fd);
                    // The C poked 0 as the result and went to the end.
                    return 0;
                }
                result
            }
            Some("recvfrom") => {
                let fd = self.regs.peek(true, Reg::Arg1) as i32;
                let buffer = self.regs.peek(true, Reg::Arg2);
                let size = self.regs.peek(true, Reg::Arg3);
                let flags = self.regs.peek(true, Reg::Arg4) as i32;
                self.handle_netlink_reply_exit(fd, false, buffer, size, flags);
                let address = self.regs.peek(true, Reg::Arg5);
                let size_address = self.regs.peek(true, Reg::Arg6);
                self.translate_recvfrom_exit(address, size_address, result);
                result
            }
            Some("recvmsg") => {
                let fd = self.regs.peek(true, Reg::Arg1) as i32;
                let address = self.regs.peek(true, Reg::Arg2);
                let flags = self.regs.peek(true, Reg::Arg3) as i32;
                self.handle_netlink_reply_exit(fd, true, address, 0, flags);
                self.translate_recvmsg_exit(address, result);
                result
            }
            Some("recvmmsg" | "recvmmsg_time64") => {
                let address = self.regs.peek(true, Reg::Arg2);
                self.translate_recvmmsg_exit(address, result);
                result
            }
            Some("socketcall") => self.netlink_socketcall_exit(result),
            Some("sendmmsg") => {
                let vector = self.regs.peek(true, Reg::Arg2);
                let copy = self.regs.peek_modified(Reg::Arg2);
                // Nothing to report if nothing was sent, or if the kernel
                // used the tracee's vector.
                if result > 0 && copy != vector {
                    let word_size = self.word_size();
                    let mut memory = SocketMemory {
                        pid: self.pid,
                        fs: self.fs,
                        regs: self.regs,
                        tracee: self.tracee,
                        arch: crate::runtime::HOST_ARCH,
                    };
                    let _ = self.sockets.translate_sendmmsg_exit(
                        &mut memory,
                        vector,
                        copy,
                        result as usize,
                        word_size,
                    );
                }
                result
            }
            _ => result,
        }
    }

    /// `case PR_socketcall` of the exit stage.
    fn netlink_socketcall_exit(&mut self, result: i32) -> i32 {
        // What PRoot answered itself, a fake netlink socket.
        if self.is_voided_syscall_modified() {
            return result;
        }
        let word_size = self.word_size() as u64;
        let args_addr = self.regs.peek(true, Reg::Arg2);
        let call = self.regs.peek(true, Reg::Arg1);

        match call {
            SYS_SOCKET => {
                self.record_netlink_socket(result);
                return result;
            }
            SYS_RECV | SYS_RECVFROM | SYS_RECVMSG => {
                let count = match call {
                    SYS_RECVMSG => 3,
                    SYS_RECV => 4,
                    _ => 6,
                };
                let mut args = [0u64; 6];
                for (index, arg) in args.iter_mut().enumerate().take(count) {
                    match self.peek_word(args_addr + index as u64 * word_size) {
                        Ok(word) => *arg = word,
                        Err(_) => return result,
                    }
                }
                let fd = args[0] as i32;
                if call == SYS_RECVMSG {
                    self.handle_netlink_reply_exit(fd, true, args[1], 0, args[2] as i32);
                    self.translate_recvmsg_exit(args[1], result);
                } else {
                    self.handle_netlink_reply_exit(fd, false, args[1], args[2], args[3] as i32);
                    if call == SYS_RECVFROM {
                        self.translate_recvfrom_exit(args[4], args[5], result);
                    }
                }
                return result;
            }
            SYS_RECVMMSG => {
                if let Ok(vector) = self.peek_word(args_addr + word_size) {
                    self.translate_recvmmsg_exit(vector, result);
                }
                return result;
            }
            SYS_BIND | SYS_CONNECT => {
                if self
                    .netlink
                    .pending
                    .get(&self.pid)
                    .is_some_and(|pending| pending.connect)
                {
                    let fd = self.peek_word(args_addr).unwrap_or(0) as i32;
                    self.finish_fake_netlink_connect(fd);
                    return result;
                }
                // Restore the initial parameters the enter stage
                // overwrote.
                let address = self.regs.peek_modified(Reg::Arg5);
                let size = self.regs.peek_modified(Reg::Arg6);
                let _ = self.poke_word(args_addr + word_size, address);
                let _ = self.poke_word(args_addr + 2 * word_size, size);
                if self.sockets.pending_bind().is_some() {
                    let mut memory = SocketMemory {
                        pid: self.pid,
                        fs: self.fs,
                        regs: self.regs,
                        tracee: self.tracee,
                        arch: crate::runtime::HOST_ARCH,
                    };
                    return self.sockets.finish_socket_bind(&mut memory, result);
                }
                return result;
            }
            // These go through the generic tail below, as the C's status
            // does: an accept without an address has nothing to translate.
            SYS_ACCEPT | SYS_ACCEPT4 => {
                if self.peek_word(args_addr + word_size).unwrap_or(0) == 0 {
                    return result;
                }
            }
            SYS_GETSOCKNAME | SYS_GETPEERNAME => {}
            _ => return result,
        }

        // The generic tail: error reported by the kernel or nothing else
        // to do.
        if result < 0 {
            return result;
        }
        let Ok(sock_addr) = self.peek_word(args_addr + word_size) else {
            return result;
        };
        let Ok(size_addr) = self.peek_word(args_addr + 2 * word_size) else {
            return result;
        };
        let max_size = self.regs.peek_modified(Reg::Arg6);
        let status = {
            let mut memory = SocketMemory {
                pid: self.pid,
                fs: self.fs,
                regs: self.regs,
                tracee: self.tracee,
                arch: crate::runtime::HOST_ARCH,
            };
            self.sockets
                .translate_socketcall_exit(&mut memory, sock_addr, size_addr, max_size)
        };
        if status < 0 { status } else { result }
    }

    /// `unshare_netlink_fds_after_execve(tracee)`: the kernel unshared the
    /// descriptor table and closed the close-on-exec descriptors.
    pub(crate) fn netlink_unshare_after_execve(&mut self) {
        let mut tracee = self.netlink.tracee(self.pid);
        let mut os = self.netlink_os();
        let _ = netlink_rs::unshare_netlink_fds_after_execve(&mut os, &mut tracee);
        self.netlink.store(tracee);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::fd::AsFd;

    #[test]
    fn a_new_tracee_gets_an_empty_table() {
        let mut state = NetlinkState::default();
        state.create(10);
        let tracee = state.tracee(10);
        let table = tracee.netlink_fds.expect("a table");
        assert!(table.borrow().is_empty());
    }

    #[test]
    fn a_forked_child_gets_a_copy_sharing_its_sockets() {
        let mut state = NetlinkState::default();
        state.create(10);
        let socket = {
            let mut os = AppNetlinkOs;
            let mut tracee = state.tracee(10);
            let socket =
                netlink_rs::add_netlink_socket(&mut os, &mut tracee, 3, true).expect("a socket");
            state.store(tracee);
            socket
        };

        state.inherit(11, 10, false);
        let parent = state.tracee(10).netlink_fds.expect("the parent's table");
        let child = state.tracee(11).netlink_fds.expect("the child's table");
        assert!(!std::rc::Rc::ptr_eq(&parent, &child));
        let (fd, child_socket) = child
            .borrow()
            .sockets()
            .next()
            .map(|(fd, socket)| (fd, std::rc::Rc::clone(socket)))
            .expect("the inherited descriptor");
        assert_eq!(fd, 3);
        assert!(std::rc::Rc::ptr_eq(&socket, &child_socket));
    }

    #[test]
    fn a_thread_shares_its_table() {
        let mut state = NetlinkState::default();
        state.create(10);
        state.inherit(11, 10, true);
        let parent = state.tracee(10).netlink_fds.expect("the parent's table");
        let thread = state.tracee(11).netlink_fds.expect("the thread's table");
        assert!(std::rc::Rc::ptr_eq(&parent, &thread));
    }

    #[test]
    fn a_stripped_new_net_namespace_is_inherited() {
        let mut state = NetlinkState::default();
        state.create(10);
        // clone(CLONE_NEWNET) stripped by the enter stage, then the child.
        state.clone_stripped_newnet.insert(10);
        state.inherit(11, 10, false);
        assert!(state.tracee(11).fake_netns);
        assert!(!state.clone_stripped_newnet.contains(&10), "consumed");
        // The child keeps the namespace it believes it owns.
        state.inherit(12, 11, false);
        assert!(state.tracee(12).fake_netns);
    }

    #[test]
    fn a_pending_socket_follows_the_tracee() {
        let mut state = NetlinkState::default();
        state.create(10);
        state.pending_mut(10).fake_socket = true;
        state.pending_mut(10).connect = true;
        state.rename(10, 20);
        assert_eq!(
            state.pending.get(&20),
            Some(&NetlinkPending {
                fake_socket: true,
                connect: true,
                ..NetlinkPending::default()
            })
        );
        state.free(20);
        assert!(state.pending.is_empty());
    }

    #[test]
    fn the_adapter_talks_to_real_sockets() {
        let pid = std::process::id() as i32;
        let mut os = AppNetlinkOs;
        // The thread group id is read from /proc.
        assert_eq!(os.thread_group_id(pid), Ok(pid));

        // A peer socket, bound to an abstract name like open_netlink_peer().
        let peer = os.unix_dgram_socket().expect("a socket");
        os.set_passcred(peer.as_fd()).expect("SO_PASSCRED");
        let name = format!("proot-test-netlink-{}", std::process::id());
        let mut address = vec![0u8; 3 + name.len()];
        address[..2].copy_from_slice(&(libc::AF_UNIX as u16).to_ne_bytes());
        address[2] = 0; // abstract
        address[3..].copy_from_slice(name.as_bytes());
        os.bind_abstract(peer.as_fd(), &address).expect("bind");

        // The fd link of a real descriptor is a socket inode; a closed
        // number has none.
        let inode = netlink_rs::fd_inode(&mut os, pid, peer.as_raw_fd()).expect("a link");
        assert_ne!(inode, 0);
        // /proc reports a missing descriptor as ENOENT.
        assert_eq!(os.fd_link(pid, 4096), Err(-libc::ENOENT));

        // A sender writes a datagram to the abstract name; the adapter
        // reports it with its credentials and size.
        let sender = std::os::unix::net::UnixDatagram::unbound().expect("a sender");
        // SAFETY: the address and payload are valid for the call's duration.
        let sent = unsafe {
            libc::sendto(
                sender.as_raw_fd(),
                b"hello".as_ptr().cast(),
                5,
                0,
                address.as_ptr().cast(),
                address.len() as libc::socklen_t,
            )
        };
        assert_eq!(sent, 5);

        let mut buffer = [0u8; 16];
        let (uid, size) = os
            .recv_credential(peer.as_fd(), &mut buffer)
            .expect("a datagram")
            .expect("credentials");
        // The kernel reports the real uid of this process, which a sandbox
        // around the test may fake differently from getuid(2).
        let kernel_uid = std::fs::read_to_string("/proc/self/status")
            .unwrap_or_default()
            .lines()
            .find_map(|line| line.strip_prefix("Uid:"))
            .and_then(|value| value.split_whitespace().next()?.parse::<u32>().ok())
            .unwrap_or_else(|| os.uid());
        assert_eq!(uid, kernel_uid);
        assert_eq!(size, 5);
        assert_eq!(&buffer[..5], b"hello");
        // Nothing left: the non-blocking receive reports EAGAIN.
        assert_eq!(
            os.recv_credential(peer.as_fd(), &mut buffer),
            Err(-libc::EAGAIN)
        );
    }

    /// A register bank for the stage tests: the three banks the enter stage
    /// reads and writes.
    #[derive(Default)]
    struct TestRegs {
        current: [u64; 10],
        original: [u64; 10],
        modified: [u64; 10],
    }

    fn test_reg_index(reg: Reg) -> usize {
        match reg {
            Reg::Num => 0,
            Reg::Arg1 => 1,
            Reg::Arg2 => 2,
            Reg::Arg3 => 3,
            Reg::Arg4 => 4,
            Reg::Arg5 => 5,
            Reg::Arg6 => 6,
            Reg::Result => 7,
            Reg::StackPointer => 8,
            Reg::InstructionPointer => 9,
        }
    }

    impl syscall_rs::SyscallRegs for TestRegs {
        fn peek(&self, original: bool, reg: Reg) -> u64 {
            let index = test_reg_index(reg);
            if original {
                self.original[index]
            } else {
                self.current[index]
            }
        }
        fn poke(&mut self, reg: Reg, value: u64) {
            self.current[test_reg_index(reg)] = value;
        }
        fn peek_modified(&self, reg: Reg) -> u64 {
            self.modified[test_reg_index(reg)]
        }
        fn save_current(&mut self, original: bool) {
            if original {
                self.original = self.current;
            }
        }
        fn mark_changed(&mut self) {}
        fn set_sysnum(&mut self, sysnum: i32) {
            self.current[0] = sysnum as u64;
        }
        fn original_sysnum(&self) -> i32 {
            self.original[0] as i32
        }
        fn current_sysnum(&self) -> i32 {
            self.current[0] as i32
        }
        fn push_specific(&mut self, _override_sysnum: bool) -> Result<(), i32> {
            Ok(())
        }
        fn set_restore_flags(&mut self, _original: bool, _after_seccomp: bool) {}
        fn is_32on64_mode(&self) -> bool {
            false
        }
        fn abi(&self) -> abi_rs::Abi {
            abi_rs::Abi::Default
        }
        fn update_is_aarch32(&mut self) {}
    }

    /// The tracee state of the stage tests.
    #[derive(Default)]
    struct TestTracee {
        restart_how: i32,
        sysexit_pending: bool,
        status: i32,
    }

    impl syscall_rs::TraceeState for TestTracee {
        fn has_exe(&self) -> bool {
            true
        }
        fn is_enter_stage(&self) -> bool {
            true
        }
        fn restart_how(&self) -> i32 {
            self.restart_how
        }
        fn set_restart_how(&mut self, how: i32) {
            self.restart_how = how;
        }
        fn status(&self) -> i32 {
            self.status
        }
        fn set_status(&mut self, status: i32) {
            self.status = status;
        }
        fn set_sysexit_pending(&mut self, pending: bool) {
            self.sysexit_pending = pending;
        }
        fn set_restore_original_regs(&mut self, _restore: bool) {}
        fn restore_original_regs(&self) -> bool {
            false
        }
        fn restore_original_regs_after_seccomp_event(&self) -> bool {
            false
        }
        fn set_restore_original_regs_after_seccomp_event(&mut self, _restore: bool) {}
        fn set_voided_syscall_cancelled(&mut self, _cancelled: bool) {}
        fn restore_sysarg1_after_sigsys(&self) -> bool {
            false
        }
        fn set_restore_sysarg1_after_sigsys(&mut self, _restore: bool) {}
    }

    /// Run `f` over an enter stage of this process, without extensions.
    fn with_enter_stage<R>(f: impl FnOnce(&mut EnterStage<'_>) -> R) -> R {
        let pid = std::process::id() as i32;
        let mut netlink = NetlinkState::default();
        netlink.create(pid);
        let mut fs = crate::guest_fs::GuestFs::initialize(
            pid,
            &[(String::from("/"), Some(String::from("/")))],
            b"/",
        );
        let mut exec = crate::exec_state::ExecState::default();
        let mut heap = heap_rs::HeapState::new(heap_rs::Tracee::new(0));
        let mut sockets = socket_rs::SocketTranslator::default();
        let mut extensions = extension_rs::ExtensionRegistry::new();
        let mut fake_id0 = crate::extension_ctx::FakeId0Configs::new();
        let mut ashmem = HashMap::new();
        let mut sysvipc = crate::sysvipc_ctx::SysvipcState::default();
        let mut link2symlink = crate::link2symlink_ctx::Link2SymlinkState::default();
        let mut tracee = TestTracee::default();
        let mut regs = TestRegs::default();
        let mut chain = chain_rs::Chain::default();
        let mut kompat = None;
        let all_bindings = [std::rc::Rc::clone(&fs.bindings)];
        let mut tmpfs = crate::tmpfs_ctx::TmpfsList::default();
        let mut stage = EnterStage {
            fs: &mut fs,
            exec: &mut exec,
            heap: &mut heap,
            sockets: &mut sockets,
            extensions: &mut extensions,
            fake_id0: &mut fake_id0,
            ashmem: &mut ashmem,
            sysvipc: &mut sysvipc,
            link2symlink: &mut link2symlink,
            netlink: &mut netlink,
            tracee: &mut tracee,
            regs: &mut regs,
            pid,
            chain: &mut chain,
            kompat: &mut kompat,
            arch: crate::runtime::HOST_ARCH,
            all_bindings: &all_bindings,
            tmpfs: &mut tmpfs,
            extension_flags: crate::runtime::ExtensionFlags::default(),
            verbose: 0,
        };
        f(&mut stage)
    }

    #[test]
    fn a_blocked_host_substitutes_the_socket() {
        with_enter_stage(|stage| {
            // What the probe would have cached on a host denying AF_NETLINK.
            stage.netlink.probe = netlink_msg_rs::NetlinkProbe::Blocked;
            stage.regs.poke(Reg::Arg1, libc::AF_NETLINK as u64);
            stage
                .regs
                .poke(Reg::Arg2, (libc::SOCK_RAW | libc::SOCK_CLOEXEC) as u64);
            stage.regs.poke(Reg::Arg3, libc::NETLINK_ROUTE as u64);

            assert_eq!(stage.netlink_socket_case(), 0);

            // AF_UNIX/SOCK_DGRAM is made instead, without a protocol.
            assert_eq!(stage.regs.peek(false, Reg::Arg1), libc::AF_UNIX as u64);
            assert_eq!(
                stage.regs.peek(false, Reg::Arg2),
                (libc::SOCK_DGRAM | libc::SOCK_CLOEXEC) as u64
            );
            assert_eq!(stage.regs.peek(false, Reg::Arg3), 0);
            // And its exit stage is asked for, to record it.
            assert!(stage.netlink.pending[&stage.pid].fake_socket);
            assert_eq!(stage.tracee.restart_how(), syscall_rs::PTRACE_SYSCALL);
        });
    }

    #[test]
    fn an_allowed_host_keeps_the_socket() {
        with_enter_stage(|stage| {
            stage.netlink.probe = netlink_msg_rs::NetlinkProbe::Allowed;
            stage.regs.poke(Reg::Arg1, libc::AF_NETLINK as u64);
            stage.regs.poke(Reg::Arg2, libc::SOCK_RAW as u64);
            stage.regs.poke(Reg::Arg3, libc::NETLINK_ROUTE as u64);

            assert_eq!(stage.netlink_socket_case(), 0);

            // The real socket is kept, and watched at its exit.
            assert_eq!(stage.regs.peek(false, Reg::Arg1), libc::AF_NETLINK as u64);
            assert_eq!(stage.regs.peek(false, Reg::Arg2), libc::SOCK_RAW as u64);
            assert!(stage.netlink.pending[&stage.pid].real_socket);
            assert_eq!(stage.tracee.restart_how(), syscall_rs::PTRACE_SYSCALL);
        });
    }

    #[test]
    fn the_host_interfaces_are_enumerated() {
        // Every Linux host has at least loopback.
        let links = host_links();
        assert!(!links.is_empty());
        assert!(links.iter().any(|link| link.name == b"lo"));
        assert!(links.iter().any(|link| link.ifindex > 0));
        let _ = host_addrs();
    }
}
