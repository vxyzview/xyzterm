//! AF_NETLINK fallback used inside the sandbox (`syscall/enter.c`).
//!
//! Android sandboxes usually deny `AF_NETLINK` sockets.  When the host denies
//! them, PRoot substitutes an `AF_UNIX` socket and synthesises the route
//! netlink replies the tracee expects (loopback interface, addresses and a
//! copy of the host routing table).

#![allow(dead_code, non_snake_case)]

use std::os::raw::{c_char, c_int, c_uint, c_ulong, c_void};

use crate::compat::{Word, PTRACE_SYSCALL};
use crate::mem::{alloc_mem, errno, peek_word, poke_word, read_data, write_data};
use crate::netlink_fds::{
    add_netlink_socket, close_netlink_peer, get_netlink_socket, open_netlink_peer,
    read_netlink_peer, NetlinkSocket, MAX_FAKE_NETLINK_REPLY,
};
use crate::syscall::syscall::{get_sysarg_path, set_sysarg_path};
use crate::reg::{peek_reg, poke_reg, RegVersion, SYSARG_1, SYSARG_2, SYSARG_3, SYSARG_RESULT};
use crate::syscall::socket::push_socketcall_args;
use crate::sysnum::*;
use crate::tracee::Tracee;

const NLMSG_ERROR: u16 = 2;
const NLMSG_DONE: u16 = 3;
const NLM_F_REQUEST: u16 = 0x01;
const NLM_F_MULTI: u16 = 0x02;
const NLM_F_ACK: u16 = 0x04;
const NLM_F_DUMP: u16 = 0x300;
const RTM_NEWLINK: u16 = 16;
const RTM_GETLINK: u16 = 18;
const RTM_NEWADDR: u16 = 20;
const RTM_GETADDR: u16 = 22;
const RTM_GETROUTE: u16 = 26;
const RTM_MAX: u16 = 0x57;
const IFLA_ADDRESS: u16 = 1;
const IFLA_BROADCAST: u16 = 2;
const IFLA_IFNAME: u16 = 3;
const IFLA_MTU: u16 = 4;
const IFLA_TXQLEN: u16 = 13;
const IFLA_OPERSTATE: u16 = 16;
const IFA_ADDRESS: u16 = 1;
const IFA_LOCAL: u16 = 2;
const IFA_LABEL: u16 = 3;
const IFA_F_PERMANENT: u8 = 0x80;
const IFF_UP: c_uint = 0x1;
const IFF_LOOPBACK: c_uint = 0x8;
const IFF_RUNNING: c_uint = 0x40;
const IFF_LOWER_UP: c_uint = 0x10000;
const ARPHRD_LOOPBACK: u16 = 772;
const ARPHRD_ETHER: u16 = 1;
const AF_UNSPEC: u8 = 0;
const NUD_UNSPEC: u8 = 0;

fn align4(value: usize) -> usize {
    (value + 3) & !3
}

fn host_blocks_af_netlink(tracee: &mut Tracee) -> bool {
    static mut PROBE: i32 = 0; // 0 unknown, 1 allowed, 2 blocked
    unsafe {
        if PROBE != 0 {
            return PROBE == 2;
        }
        let fd = libc::socket(libc::AF_NETLINK, libc::SOCK_RAW | libc::SOCK_CLOEXEC, libc::NETLINK_ROUTE);
        if fd < 0 {
            PROBE = 2;
            return true;
        }
        let mut address: libc::sockaddr_nl = std::mem::zeroed();
        address.nl_family = libc::AF_NETLINK as u16;
        let status = libc::bind(
            fd,
            &address as *const libc::sockaddr_nl as *const libc::sockaddr,
            std::mem::size_of::<libc::sockaddr_nl>() as libc::socklen_t,
        );
        let mut blocked = status < 0;
        if status == 0 {
            let mut request = [0u8; 32];
            request[0..2].copy_from_slice(&(20u16).to_ne_bytes());
            request[4..6].copy_from_slice(&RTM_NEWADDR.to_ne_bytes());
            request[6..8].copy_from_slice(&(NLM_F_REQUEST | NLM_F_ACK).to_ne_bytes());
            request[8..12].copy_from_slice(&1u32.to_ne_bytes());
            request[16] = libc::AF_UNSPEC as u8;
            let sent = libc::sendto(
                fd,
                request.as_ptr() as *const c_void,
                request.len(),
                0,
                &address as *const libc::sockaddr_nl as *const libc::sockaddr,
                std::mem::size_of::<libc::sockaddr_nl>() as libc::socklen_t,
            ) as c_int;
            if sent < 0 && (crate::mem::errno() == libc::EACCES || crate::mem::errno() == libc::EPERM) {
                blocked = true;
            }
        }
        libc::close(fd);
        PROBE = if blocked { 2 } else { 1 };
        if blocked {
            crate::note::note(Some(tracee), crate::note::WARNING, crate::note::Origin::Internal, "AF_NETLINK socket creation denied by host (EACCES); enabling AF_UNIX fallback for sandbox helpers");
        }
        blocked
    }
}

fn nl_add_attr(buffer: &mut Vec<u8>, typ: u16, data: &[u8]) {
    let length = 4 + data.len();
    let space = align4(length);
    if buffer.len() + space > MAX_FAKE_NETLINK_REPLY {
        return;
    }
    buffer.extend_from_slice(&(length as u16).to_ne_bytes());
    buffer.extend_from_slice(&typ.to_ne_bytes());
    buffer.extend_from_slice(data);
    buffer.resize(buffer.len() + (space - length), 0);
}

fn nl_header(buffer: &mut Vec<u8>, typ: u16, flags: u16, seq: u32, pid: u32) {
    buffer.extend_from_slice(&0u32.to_ne_bytes());
    buffer.extend_from_slice(&typ.to_ne_bytes());
    buffer.extend_from_slice(&flags.to_ne_bytes());
    buffer.extend_from_slice(&seq.to_ne_bytes());
    buffer.extend_from_slice(&pid.to_ne_bytes());
}

fn patch_nl_len(buffer: &mut [u8]) {
    if buffer.len() >= 4 {
        let length = buffer.len() as u32;
        buffer[0..4].copy_from_slice(&length.to_ne_bytes());
    }
}

fn nl_build_link(
    ifindex: c_int,
    iftype: u16,
    ifflags: c_uint,
    mtu: u32,
    name: &[u8],
    hwaddr: Option<&[u8]>,
    seq: u32,
    pid: u32,
) -> Vec<u8> {
    let mut buffer = Vec::new();
    nl_header(&mut buffer, RTM_NEWLINK, 0, seq, pid);
    buffer.extend_from_slice(&(libc::AF_UNSPEC as u8).to_ne_bytes());
    buffer.push(0);
    buffer.extend_from_slice(&(iftype as u16).to_ne_bytes());
    buffer.extend_from_slice(&(ifindex as i32).to_ne_bytes());
    let flags = ifflags | (if ifflags & IFF_RUNNING != 0 { IFF_LOWER_UP } else { 0 });
    buffer.extend_from_slice(&flags.to_ne_bytes());
    buffer.extend_from_slice(&0u32.to_ne_bytes());
    let mut ifname = name.to_vec();
    ifname.push(0);
    nl_add_attr(&mut buffer, IFLA_IFNAME, &ifname);
    nl_add_attr(&mut buffer, IFLA_MTU, &mtu.to_ne_bytes());
    nl_add_attr(&mut buffer, IFLA_TXQLEN, &1000u32.to_ne_bytes());
    nl_add_attr(&mut buffer, IFLA_OPERSTATE, &(if ifflags & IFF_UP != 0 { 6u8 } else { 2u8 }).to_ne_bytes());
    if let Some(hw) = hwaddr {
        nl_add_attr(&mut buffer, IFLA_ADDRESS, &hw[..hw.len().min(8)]);
        if ifflags & IFF_LOOPBACK != 0 {
            nl_add_attr(&mut buffer, IFLA_BROADCAST, &[0u8; 8]);
        } else {
            nl_add_attr(&mut buffer, IFLA_BROADCAST, &[0xffu8; 8]);
        }
    }
    patch_nl_len(&mut buffer);
    buffer
}

fn nl_build_addr(
    family: u8,
    ifindex: c_int,
    addr: &[u8],
    prefixlen: u8,
    scope: u8,
    label: Option<&[u8]>,
    seq: u32,
    pid: u32,
) -> Vec<u8> {
    let mut buffer = Vec::new();
    nl_header(&mut buffer, RTM_NEWADDR, 0, seq, pid);
    buffer.push(family);
    buffer.push(prefixlen);
    buffer.push(IFA_F_PERMANENT);
    buffer.push(scope);
    buffer.extend_from_slice(&(ifindex as i32).to_ne_bytes());
    nl_add_attr(&mut buffer, IFA_ADDRESS, addr);
    nl_add_attr(&mut buffer, IFA_LOCAL, addr);
    if family == libc::AF_INET as u8 {
        if let Some(label) = label {
            let mut value = label.to_vec();
            value.push(0);
            nl_add_attr(&mut buffer, IFA_LABEL, &value);
        }
    }
    patch_nl_len(&mut buffer);
    buffer
}

fn nl_build_done(seq: u32, pid: u32) -> Vec<u8> {
    let mut buffer = Vec::new();
    nl_header(&mut buffer, NLMSG_DONE, NLM_F_MULTI, seq, pid);
    buffer.extend_from_slice(&0i32.to_ne_bytes());
    patch_nl_len(&mut buffer);
    buffer
}

fn nl_build_error(seq: u32, pid: u32, error: i32) -> Vec<u8> {
    let mut buffer = Vec::new();
    nl_header(&mut buffer, NLMSG_ERROR, 0, seq, pid);
    buffer.extend_from_slice(&(-error).to_ne_bytes());
    buffer.resize(buffer.len() + 16, 0);
    patch_nl_len(&mut buffer);
    buffer
}

fn nl_request_is_loopback(buffer: &[u8]) -> bool {
    if buffer.len() < 16 {
        return true;
    }
    let length = u32::from_ne_bytes(buffer[0..4].try_into().unwrap()) as usize;
    if length < 16 {
        return true;
    }
    let ifindex = if length >= 20 { i32::from_ne_bytes(buffer[16..20].try_into().unwrap()) } else { 0 };
    let mut offset = if length >= 20 { 20 } else { 16 };
    while offset + 4 <= length.min(buffer.len()) {
        let alen = u16::from_ne_bytes(buffer[offset..offset + 2].try_into().unwrap()) as usize;
        if alen < 4 || offset + alen > buffer.len() {
            break;
        }
        let typ = u16::from_ne_bytes(buffer[offset + 2..offset + 4].try_into().unwrap());
        if typ == IFLA_IFNAME {
            let value = &buffer[offset + 4..offset + alen];
            let end = value.iter().position(|&b| b == 0).unwrap_or(value.len());
            return &value[..end] == b"lo";
        }
        offset += align4(alen);
    }
    ifindex == 0 || ifindex == 1
}

fn nl_prefixlen(mask: &[u8]) -> u8 {
    let mut count = 0u8;
    for &byte in mask {
        if byte == 0xff {
            count += 8;
        } else {
            let mut value = byte;
            while value & 0x80 != 0 {
                count += 1;
                value <<= 1;
            }
            break;
        }
    }
    count
}

fn nl_addr_scope(addr: &[u8], family: u8) -> u8 {
    if family == libc::AF_INET as u8 && addr.len() >= 4 {
        if addr[0] == 127 {
            return 254;
        }
        if addr[0] == 169 && addr[1] == 254 {
            return 253;
        }
    }
    if family == libc::AF_INET6 as u8 && addr.len() >= 16 {
        let mut loopback = [0u8; 16];
        loopback[15] = 1;
        if addr[..16] == loopback {
            return 254;
        }
        if addr[0] == 0xfe && (addr[1] & 0xc0) == 0x80 {
            return 253;
        }
    }
    0
}

fn nl_loopback_link(seq: u32, pid: u32) -> Vec<u8> {
    nl_build_link(1, ARPHRD_LOOPBACK, IFF_UP | IFF_LOOPBACK | IFF_RUNNING, 65536, b"lo", Some(&[0u8; 6]), seq, pid)
}

fn nl_loopback_addr(family: u8, seq: u32, pid: u32) -> Vec<u8> {
    if family == libc::AF_INET as u8 {
        nl_build_addr(family, 1, &[127, 0, 0, 1], 8, 254, Some(b"lo"), seq, pid)
    } else {
        let mut addr = [0u8; 16];
        addr[15] = 1;
        nl_build_addr(family, 1, &addr, 128, 254, None, seq, pid)
    }
}

extern "C" {
    fn getifaddrs(ifap: *mut *mut libc::ifaddrs) -> c_int;
    fn freeifaddrs(ifa: *mut libc::ifaddrs);
    fn if_nametoindex(name: *const c_char) -> c_uint;
    fn ioctl(fd: c_int, request: c_ulong, ...) -> c_int;
}

fn host_link_type(flags: c_uint) -> u16 {
    if flags & IFF_LOOPBACK != 0 { ARPHRD_LOOPBACK } else { ARPHRD_ETHER }
}

fn build_host_links(
    want_name: Option<&[u8]>,
    want_index: c_int,
    dump: bool,
    seq: u32,
    pid: u32,
) -> Vec<u8> {
    let mut out = Vec::new();
    let mut list: *mut libc::ifaddrs = std::ptr::null_mut();
    if unsafe { getifaddrs(&mut list) } < 0 {
        return out;
    }
    let mut seen: Vec<Vec<u8>> = Vec::new();
    let mut built = false;
    let mut current = list;
    unsafe {
        while !current.is_null() && (dump || !built) {
            let entry = &*current;
            current = entry.ifa_next;
            if entry.ifa_name.is_null() {
                continue;
            }
            let name = std::ffi::CStr::from_ptr(entry.ifa_name).to_bytes().to_vec();
            if seen.iter().any(|s| s == &name) {
                continue;
            }
            if seen.len() >= 64 {
                break;
            }
            seen.push(name.clone());
            let mut ifindex = if_nametoindex(entry.ifa_name) as c_int;
            let mut iftype = host_link_type(entry.ifa_flags);
            let mut mtu = if entry.ifa_flags & IFF_LOOPBACK != 0 { 65536 } else { 1500 };
            let mut hwaddr: Option<Vec<u8>> = None;
            if !entry.ifa_addr.is_null() && (*entry.ifa_addr).sa_family as c_int == libc::AF_PACKET {
                let ll = &*(entry.ifa_addr as *const libc::sockaddr_ll);
                if ll.sll_ifindex != 0 {
                    ifindex = ll.sll_ifindex;
                }
                iftype = ll.sll_hatype;
                if ll.sll_halen > 0 && ll.sll_halen <= 8 {
                    hwaddr = Some(ll.sll_addr[..ll.sll_halen as usize].to_vec());
                }
            }
            if !dump {
                if let Some(wanted) = want_name {
                    if !wanted.is_empty() && name != wanted {
                        continue;
                    }
                } else if want_index > 0 && ifindex != want_index {
                    continue;
                }
            }
            let fd = libc::socket(libc::AF_INET, libc::SOCK_DGRAM | libc::SOCK_CLOEXEC, 0);
            if fd >= 0 {
                let mut request = libc::ifreq { ifr_name: [0; 16], ifr_ifru: libc::__c_anonymous_ifr_ifru { ifru_mtu: 0 } };
                for (i, &b) in name.iter().take(15).enumerate() {
                    request.ifr_name[i] = b as c_char;
                }
                if ioctl(fd, libc::SIOCGIFMTU, &mut request) == 0 {
                    mtu = request.ifr_ifru.ifru_mtu;
                }
                if hwaddr.is_none() && ioctl(fd, libc::SIOCGIFHWADDR, &mut request) == 0 {
                    iftype = request.ifr_ifru.ifru_hwaddr.sa_family;
                    let addr = request.ifr_ifru.ifru_hwaddr.sa_data;
                    hwaddr = Some(addr.iter().take(6).map(|&c| c as u8).collect());
                }
                libc::close(fd);
            }
            let link = nl_build_link(ifindex, iftype, entry.ifa_flags, mtu as u32, &name, hwaddr.as_deref(), seq, pid);
            let flags = if dump { NLM_F_MULTI } else { 0 };
            if out.len() + link.len() > MAX_FAKE_NETLINK_REPLY {
                break;
            }
            let mut link = link;
            link[6..8].copy_from_slice(&flags.to_ne_bytes());
            out.extend_from_slice(&link);
            built = true;
        }
        freeifaddrs(list);
    }
    out
}

fn build_host_addrs(want_family: u8, dump: bool, seq: u32, pid: u32) -> Vec<u8> {
    let mut out = Vec::new();
    let mut list: *mut libc::ifaddrs = std::ptr::null_mut();
    if unsafe { getifaddrs(&mut list) } < 0 {
        return out;
    }
    let mut current = list;
    unsafe {
        while !current.is_null() {
            let entry = &*current;
            current = entry.ifa_next;
            if entry.ifa_addr.is_null() || entry.ifa_name.is_null() {
                continue;
            }
            let family = (*entry.ifa_addr).sa_family as u8;
            if family != libc::AF_INET as u8 && family != libc::AF_INET6 as u8 {
                continue;
            }
            if want_family != 0 && family != want_family {
                continue;
            }
            let name = std::ffi::CStr::from_ptr(entry.ifa_name).to_bytes();
            let ifindex = if_nametoindex(entry.ifa_name) as c_int;
            let (addr, mask): (Vec<u8>, Option<Vec<u8>>) = if family == libc::AF_INET as u8 {
                let sin = &*(entry.ifa_addr as *const libc::sockaddr_in);
                let mask = if entry.ifa_netmask.is_null() {
                    None
                } else {
                    Some((*(entry.ifa_netmask as *const libc::sockaddr_in)).sin_addr.s_addr.to_ne_bytes().to_vec())
                };
                (sin.sin_addr.s_addr.to_ne_bytes().to_vec(), mask)
            } else {
                let sin6 = &*(entry.ifa_addr as *const libc::sockaddr_in6);
                let mask = if entry.ifa_netmask.is_null() {
                    None
                } else {
                    Some((*(entry.ifa_netmask as *const libc::sockaddr_in6)).sin6_addr.s6_addr.to_vec())
                };
                (sin6.sin6_addr.s6_addr.to_vec(), mask)
            };
            let prefix = match &mask {
                Some(mask) => nl_prefixlen(mask),
                None => if family == libc::AF_INET as u8 { 32 } else { 128 },
            };
            let scope = nl_addr_scope(&addr, family);
            let label = if family == libc::AF_INET as u8 { Some(name) } else { None };
            let mut msg = nl_build_addr(family, ifindex, &addr, prefix, scope, label, seq, pid);
            if dump {
                let flags = NLM_F_MULTI;
                msg[6..8].copy_from_slice(&flags.to_ne_bytes());
            }
            if out.len() + msg.len() > MAX_FAKE_NETLINK_REPLY {
                break;
            }
            out.extend_from_slice(&msg);
        }
        freeifaddrs(list);
    }
    out
}

fn relay_route_dump(request: &[u8], seq: u32, pid: u32) -> Vec<u8> {
    let mut out = Vec::new();
    let fd = unsafe { libc::socket(libc::AF_NETLINK, libc::SOCK_RAW | libc::SOCK_CLOEXEC, libc::NETLINK_ROUTE) };
    if fd < 0 {
        return out;
    }
    unsafe {
        let mut address: libc::sockaddr_nl = std::mem::zeroed();
        address.nl_family = libc::AF_NETLINK as u16;
        let mut msg = request[..request.len().min(256)].to_vec();
        if msg.len() < 20 {
            msg.resize(20, 0);
        }
        msg[0..4].copy_from_slice(&(20u32).to_ne_bytes());
        msg[4..6].copy_from_slice(&RTM_GETROUTE.to_ne_bytes());
        msg[6..8].copy_from_slice(&(NLM_F_REQUEST | NLM_F_DUMP).to_ne_bytes());
        msg[8..12].copy_from_slice(&seq.to_ne_bytes());
        msg[12..16].copy_from_slice(&0u32.to_ne_bytes());
        if msg.len() >= 17 {
            msg[16] = *request.get(16).unwrap_or(&0);
        }
        let status = libc::sendto(fd, msg.as_ptr() as *const c_void, 20, 0,
            &address as *const libc::sockaddr_nl as *const libc::sockaddr,
            std::mem::size_of::<libc::sockaddr_nl>() as libc::socklen_t);
        if status >= 0 {
            let timeout = libc::timeval { tv_sec: 1, tv_usec: 0 };
            libc::setsockopt(fd, libc::SOL_SOCKET, libc::SO_RCVTIMEO, &timeout as *const _ as *const c_void, std::mem::size_of::<libc::timeval>() as libc::socklen_t);
            let mut buffer = [0u8; 8192];
            for _ in 0..64 {
                let n = libc::recv(fd, buffer.as_mut_ptr() as *mut c_void, buffer.len(), 0);
                if n <= 0 {
                    break;
                }
                let mut offset = 0usize;
                while offset + 16 <= n as usize && out.len() + 64 < MAX_FAKE_NETLINK_REPLY {
                    let len = u32::from_ne_bytes(buffer[offset..offset + 4].try_into().unwrap()) as usize;
                    if len < 16 || offset + len > n as usize {
                        break;
                    }
                    let mut message = buffer[offset..offset + len].to_vec();
                    let typ = u16::from_ne_bytes(message[4..6].try_into().unwrap());
                    message[8..12].copy_from_slice(&seq.to_ne_bytes());
                    message[12..16].copy_from_slice(&pid.to_ne_bytes());
                    let padded = align4(message.len());
                    if out.len() + padded + 64 > MAX_FAKE_NETLINK_REPLY {
                        break;
                    }
                    out.extend_from_slice(&message);
                    out.resize(align4(out.len()), 0);
                    if typ == NLMSG_DONE {
                        libc::close(fd);
                        return out;
                    }
                    offset += align4(len);
                }
            }
        }
        libc::close(fd);
    }
    if !out.is_empty() && u16::from_ne_bytes(out[4..6].try_into().unwrap()) != NLMSG_DONE {
        out.extend_from_slice(&nl_build_done(seq, pid));
    }
    out
}

fn answer_fake_netlink_request(socket: &mut NetlinkSocket, request: &[u8]) {
    unsafe { socket.free_reply() };
    if request.len() < 16 {
        return;
    }
    let typ = u16::from_ne_bytes(request[4..6].try_into().unwrap());
    let flags = u16::from_ne_bytes(request[6..8].try_into().unwrap());
    let seq = u32::from_ne_bytes(request[8..12].try_into().unwrap());
    let dump = (flags & NLM_F_DUMP) == NLM_F_DUMP;
    let reply = match typ {
        RTM_GETLINK => {
            let (name, index) = nl_request_link_target(request);
            let mut out = build_host_links(
                if dump { None } else { Some(&name[..name_len(&name)]) },
                index,
                dump,
                seq,
                socket.port_id,
            );
            if out.is_empty() {
                if dump {
                    out.extend_from_slice(&nl_loopback_link(seq, socket.port_id));
                } else if nl_request_is_loopback(request) {
                    out.extend_from_slice(&nl_loopback_link(seq, socket.port_id));
                } else {
                    out.extend_from_slice(&nl_build_error(seq, socket.port_id, libc::ENODEV));
                }
            }
            if dump {
                out.extend_from_slice(&nl_build_done(seq, socket.port_id));
            }
            out
        }
        RTM_GETADDR => {
            let family = if request.len() > 16 { request[16] } else { 0 };
            let mut out = build_host_addrs(family, dump, seq, socket.port_id);
            if out.is_empty() {
                if family == 0 || family == libc::AF_INET as u8 {
                    out.extend_from_slice(&nl_loopback_addr(libc::AF_INET as u8, seq, socket.port_id));
                }
                if family == 0 || family == libc::AF_INET6 as u8 {
                    out.extend_from_slice(&nl_loopback_addr(libc::AF_INET6 as u8, seq, socket.port_id));
                }
            }
            if dump {
                out.extend_from_slice(&nl_build_done(seq, socket.port_id));
            }
            out
        }
        RTM_GETROUTE => {
            if dump {
                let mut out = relay_route_dump(request, seq, socket.port_id);
                if out.is_empty() {
                    out.extend_from_slice(&nl_build_done(seq, socket.port_id));
                }
                out
            } else {
                nl_build_error(seq, socket.port_id, 0)
            }
        }
        _ => {
            if dump {
                nl_build_done(seq, socket.port_id)
            } else {
                nl_build_error(seq, socket.port_id, 0)
            }
        }
    };
    let reply = if reply.is_empty() {
        nl_build_error(seq, socket.port_id, libc::EINVAL)
    } else {
        reply
    };
    let length = reply.len().min(MAX_FAKE_NETLINK_REPLY);
    let memory = unsafe { libc::malloc(length) } as *mut u8;
    if memory.is_null() {
        return;
    }
    unsafe { std::ptr::copy_nonoverlapping(reply.as_ptr(), memory, length) };
    socket.reply = memory;
    socket.reply_len = length;
    socket.reply_off = 0;
}

fn name_len(name: &[u8; 16]) -> usize {
    name.iter().position(|&b| b == 0).unwrap_or(name.len())
}

fn nl_request_link_target(request: &[u8]) -> ([u8; 16], c_int) {
    let mut name = [0u8; 16];
    let mut index = 0;
    if request.len() >= 20 {
        index = i32::from_ne_bytes(request[16..20].try_into().unwrap());
        let mut offset = 20;
        let length = (u32::from_ne_bytes(request[0..4].try_into().unwrap()) as usize).min(request.len());
        while offset + 4 <= length {
            let alen = u16::from_ne_bytes(request[offset..offset + 2].try_into().unwrap()) as usize;
            if alen < 4 || offset + alen > length {
                break;
            }
            let typ = u16::from_ne_bytes(request[offset + 2..offset + 4].try_into().unwrap());
            if typ == IFLA_IFNAME {
                let value = &request[offset + 4..offset + alen];
                let n = value.iter().position(|&b| b == 0).unwrap_or(value.len());
                name[..n.min(15)].copy_from_slice(&value[..n.min(15)]);
            }
            offset += align4(alen);
        }
    }
    (name, index)
}

fn read_fake_netlink_requests(socket: &mut NetlinkSocket) {
    let mut request = [0u8; 256];
    for _ in 0..16 {
        let n = read_netlink_peer(socket, &mut request);
        if n < 0 {
            break;
        }
        if n >= 16 {
            answer_fake_netlink_request(socket, &request[..n as usize]);
        }
    }
}

fn fake_netlink_datagram_len(reply: &[u8]) -> usize {
    let mut offset = 0usize;
    while offset + 16 <= reply.len() {
        let len = u32::from_ne_bytes(reply[offset..offset + 4].try_into().unwrap()) as usize;
        if len < 16 || offset + len > reply.len() {
            break;
        }
        let typ = u16::from_ne_bytes(reply[offset + 4..offset + 6].try_into().unwrap());
        if typ == NLMSG_DONE {
            break;
        }
        offset += align4(len);
    }
    // No terminator in sight: the whole remainder is one datagram. When the
    // terminator is all that's left, it goes out on its own so callers that
    // read until NLMSG_DONE get it in a separate datagram instead of blocking.
    if offset == 0 { reply.len() } else { offset }
}

fn pending_fake_netlink_datagram(socket: &NetlinkSocket) -> Option<(usize, &[u8])> {
    if socket.reply.is_null() || socket.reply_len == 0 || socket.reply_off >= socket.reply_len {
        return None;
    }
    let reply = unsafe { std::slice::from_raw_parts(socket.reply, socket.reply_len) };
    let offset = socket.reply_off;
    let length = fake_netlink_datagram_len(&reply[offset..]);
    Some((length, &reply[offset..offset + length]))
}

fn consume_fake_netlink_datagram(socket: &mut NetlinkSocket, length: usize) {
    socket.reply_off = socket.reply_off.saturating_add(length);
    if socket.reply_off >= socket.reply_len {
        unsafe { socket.free_reply() };
    }
}

pub fn substitute_netlink_socket(tracee: &mut Tracee, domain: c_int, socket_type: &mut c_int, protocol: c_int) -> bool {
    if domain != libc::AF_NETLINK || protocol != libc::NETLINK_ROUTE as c_int {
        return false;
    }
    tracee.sysexit_pending = true;
    tracee.restart_how = PTRACE_SYSCALL as i32;
    if host_blocks_af_netlink(tracee) {
        *socket_type = libc::SOCK_DGRAM | (*socket_type & (libc::SOCK_CLOEXEC | libc::SOCK_NONBLOCK));
        tracee.pending_fake_netlink_socket = true;
        true
    } else {
        tracee.pending_real_netlink_socket = true;
        false
    }
}

pub fn note_netns_netlink_reply(tracee: &mut Tracee, socket: *mut NetlinkSocket) {
    if socket.is_null() || unsafe { (*socket).fake } || !unsafe { (*socket).ack_pending } {
        return;
    }
    tracee.sysexit_pending = true;
    tracee.restart_how = PTRACE_SYSCALL as i32;
}

pub fn record_netlink_socket(tracee: &mut Tracee, result: c_int) {
    if !tracee.pending_fake_netlink_socket && !tracee.pending_real_netlink_socket {
        return;
    }
    let fake = tracee.pending_fake_netlink_socket;
    tracee.pending_fake_netlink_socket = false;
    tracee.pending_real_netlink_socket = false;
    if result >= 0 && add_netlink_socket(tracee, result, fake).is_none() {
        crate::note::note(Some(tracee), crate::note::WARNING, crate::note::Origin::Internal, "netlink: can't track netlink socket, resources may leak");
    }
}

pub fn connect_fake_netlink_socket(tracee: &mut Tracee, socket: *mut NetlinkSocket, fd: c_int, socketcall: bool) -> c_int {
    let Some(socket) = (unsafe { socket.as_mut() }) else { return 0 };
    if socket.peer >= 0 {
        return 0;
    }
    let mut address: libc::sockaddr_un = unsafe { std::mem::zeroed() };
    let mut length = 0;
    if open_netlink_peer(socket, &mut address, &mut length) < 0 {
        return -errno();
    }
    let size = std::mem::size_of::<libc::sockaddr_un>() as Word;
    let pointer = alloc_mem(tracee, size as isize);
    if pointer == 0 {
        close_netlink_peer(socket);
        return -libc::ENOMEM;
    }
    if write_data(tracee, pointer, &address as *const libc::sockaddr_un as *const u8, size) < 0 {
        close_netlink_peer(socket);
        return -libc::EFAULT;
    }
    let mut args = [0 as Word; 6];
    args[0] = fd as Word;
    args[1] = pointer;
    args[2] = size;
    if socketcall {
        if push_socketcall_args(tracee, &args, 6) < 0 {
            close_netlink_peer(socket);
            return -libc::EFAULT;
        }
        poke_reg(tracee, SYSARG_1, crate::syscall::socket::SYS_CONNECT as Word);
    } else {
        poke_reg(tracee, SYSARG_1, fd as Word);
        poke_reg(tracee, SYSARG_2, pointer);
        poke_reg(tracee, SYSARG_3, size);
        crate::sysnum::set_sysnum(tracee, PR_connect);
    }
    tracee.pending_netlink_connect = true;
    tracee.sysexit_pending = true;
    tracee.restart_how = PTRACE_SYSCALL as i32;
    0
}

pub fn finish_fake_netlink_connect(tracee: &mut Tracee, fd: c_int) {
    tracee.pending_netlink_connect = false;
    let result = peek_reg(tracee, RegVersion::Current, SYSARG_RESULT);
    if result as i64 != 0 {
        crate::note::note(Some(tracee), crate::note::INFO, crate::note::Origin::Internal, "netlink: can't connect the substitute socket to PRoot");
        if let Some(socket) = get_netlink_socket(tracee, fd) {
            if unsafe { (*socket).fake } {
                close_netlink_peer(unsafe { &mut *socket });
            }
        }
    }
    poke_reg(tracee, SYSARG_RESULT, 0);
}

fn scatter_fake_netlink_reply(tracee: &mut Tracee, iov_pointer: Word, iov_count: Word, reply: &[u8]) -> usize {
    let word = if crate::abi::is_32on64_mode(tracee) { 4 } else { 8 };
    let mut written = 0;
    for index in 0..iov_count as isize {
        if written >= reply.len() {
            break;
        }
        let entry = iov_pointer + (index as Word) * (2 * word);
        let base = peek_word(tracee, entry);
        let len = peek_word(tracee, entry + word);
        let count = (len as usize).min(reply.len() - written);
        if base != 0 && count > 0 && write_data(tracee, base, reply[written..].as_ptr(), count as Word) < 0 {
            break;
        }
        written += count;
    }
    written
}

pub fn emulate_fake_netlink_recvfrom(
    tracee: &mut Tracee,
    socket: *mut NetlinkSocket,
    buffer: Word,
    length: Word,
    flags: Word,
    address: Word,
    size: Word,
    result: &mut c_int,
) -> bool {
    let Some(socket) = (unsafe { socket.as_mut() }) else { return false };
    read_fake_netlink_requests(socket);
    let Some((datagram_len, datagram)) = pending_fake_netlink_datagram(socket) else {
        return false;
    };
    let datagram_len = datagram_len as Word;
    let mut copied = 0;
    if buffer != 0 {
        copied = length.min(datagram_len);
        if copied > 0 && write_data(tracee, buffer, datagram.as_ptr(), copied) < 0 {
            copied = 0;
        }
    }
    if flags & libc::MSG_PEEK as Word == 0 {
        consume_fake_netlink_datagram(socket, datagram_len as usize);
    }
    *result = if flags & libc::MSG_TRUNC as Word != 0 { datagram_len as c_int } else { copied as c_int };
    if address != 0 && size != 0 {
        let mut sockaddr: libc::sockaddr_nl = unsafe { std::mem::zeroed() };
        sockaddr.nl_family = libc::AF_NETLINK as u16;
        let available = peek_word(tracee, size).min(12);
        let _ = write_data(tracee, address, &sockaddr as *const libc::sockaddr_nl as *const u8, available);
        poke_word(tracee, size, 12);
    }
    true
}

pub fn emulate_fake_netlink_recvmsg(
    tracee: &mut Tracee,
    socket: *mut NetlinkSocket,
    msghdr: Word,
    flags: Word,
    result: &mut c_int,
) -> bool {
    let Some(socket) = (unsafe { socket.as_mut() }) else { return false };
    read_fake_netlink_requests(socket);
    let Some((datagram_len, datagram)) = pending_fake_netlink_datagram(socket) else {
        return false;
    };
    let word = if crate::abi::is_32on64_mode(tracee) { 4 } else { 8 };
    let iov = peek_word(tracee, msghdr + 2 * word);
    let count = peek_word(tracee, msghdr + 3 * word);
    let written = scatter_fake_netlink_reply(tracee, iov, count, datagram);
    if flags & libc::MSG_PEEK as Word == 0 {
        consume_fake_netlink_datagram(socket, datagram_len);
    }
    *result = if flags & libc::MSG_TRUNC as Word != 0 { datagram_len as c_int } else { written as c_int };
    let name = peek_word(tracee, msghdr);
    let name_len = peek_word(tracee, msghdr + word);
    if name != 0 && name_len > 0 {
        let mut sockaddr: libc::sockaddr_nl = unsafe { std::mem::zeroed() };
        sockaddr.nl_family = libc::AF_NETLINK as u16;
        let _ = write_data(tracee, name, &sockaddr as *const libc::sockaddr_nl as *const u8, name_len.min(12));
        poke_word(tracee, msghdr + word, 12);
    }
    poke_word(tracee, msghdr + 6 * word, if written < datagram_len { libc::MSG_TRUNC as Word } else { 0 });
    true
}

pub fn emulate_fake_netlink_sendmsg(tracee: &mut Tracee, socket: *mut NetlinkSocket, msghdr: Word) -> usize {
    let Some(socket) = (unsafe { socket.as_mut() }) else { return 0 };
    let word = if crate::abi::is_32on64_mode(tracee) { 4 } else { 8 };
    let iov = peek_word(tracee, msghdr + 2 * word);
    let count = peek_word(tracee, msghdr + 3 * word);
    if iov == 0 || count == 0 {
        return 0;
    }
    let base = peek_word(tracee, iov);
    let length = peek_word(tracee, iov + word);
    if base == 0 || length == 0 {
        return 0;
    }
    let mut request = [0u8; 256];
    let length = length.min(256);
    if read_data(tracee, request.as_mut_ptr(), base, length) < 0 {
        return 0;
    }
    if length >= 16 {
        answer_fake_netlink_request(socket, &request[..length as usize]);
    }
    length as usize
}

pub fn note_netns_netlink_request(_tracee: &Tracee, socket: *mut NetlinkSocket, buffer: &[u8]) {
    if buffer.len() < 16 || socket.is_null() || unsafe { (*socket).fake } {
        return;
    }
    let typ = u16::from_ne_bytes(buffer[4..6].try_into().unwrap());
    if typ >= RTM_NEWLINK && typ <= RTM_MAX && (typ - RTM_NEWLINK) & 3 != 2 {
        unsafe {
            (*socket).ack_pending = true;
            (*socket).ack_seq = u32::from_ne_bytes(buffer[8..12].try_into().unwrap());
        }
    }
}

pub fn handle_netlink_reply_exit(tracee: &mut Tracee, fd: c_int, msghdr: Word, buffer: &[u8], size: Word, flags: Word) {
    let Some(socket) = get_netlink_socket(tracee, fd) else { return };
    if unsafe { (*socket).fake } || !unsafe { (*socket).ack_pending } {
        return;
    }
    let result = peek_reg(tracee, RegVersion::Current, SYSARG_RESULT) as i64;
    if result <= 0 {
        return;
    }
    let word = if crate::abi::is_32on64_mode(tracee) { 4 } else { 8 };
    let mut iov = msghdr;
    let mut total = size.min(result as u32 as Word).min(512) as usize;
    if msghdr != 0 {
        let pointer = peek_word(tracee, msghdr + 2 * word);
        let count = peek_word(tracee, msghdr + 3 * word);
        let _ = count;
        iov = peek_word(tracee, pointer);
        total = peek_word(tracee, pointer + word).min(512) as usize;
    }
    let _ = iov;
    let mut offset = 0usize;
    while offset + 16 <= total.min(buffer.len()) {
        let len = u32::from_ne_bytes(buffer[offset..offset + 4].try_into().unwrap()) as usize;
        if len < 16 || offset + len > buffer.len() {
            break;
        }
        let typ = u16::from_ne_bytes(buffer[offset + 4..offset + 6].try_into().unwrap());
        let seq = u32::from_ne_bytes(buffer[offset + 8..offset + 12].try_into().unwrap());
        if typ == NLMSG_ERROR && seq == unsafe { (*socket).ack_seq } {
            let error = i32::from_ne_bytes(buffer[offset + 16..offset + 20].try_into().unwrap_or([0; 4]));
            if error == -libc::EPERM || error == -libc::EACCES {
                let mut message = buffer[offset..offset + len].to_vec();
                if message.len() >= 20 {
                    message[16..20].copy_from_slice(&0i32.to_ne_bytes());
                    let _ = write_data(tracee, buffer.as_ptr() as Word, message.as_ptr(), message.len() as Word);
                }
                crate::note::note(Some(tracee), crate::note::INFO, crate::note::Origin::Internal, "netlink: acked a request denied to the tracee's would-be network namespace");
            }
            break;
        }
        offset += align4(len);
    }
    if flags & libc::MSG_PEEK as Word == 0 {
        unsafe { (*socket).ack_pending = false };
    }
}

pub fn maybe_fake_siocgifindex(tracee: &mut Tracee, cmd: c_ulong, argument: Word) -> bool {
    if cmd != libc::SIOCGIFINDEX as c_ulong || argument == 0 {
        return false;
    }
    let mut name = [0u8; 16];
    if read_data(tracee, name.as_mut_ptr(), argument, 16) < 0 {
        return false;
    }
    let end = name.iter().position(|&b| b == 0).unwrap_or(16);
    let mut cname = name[..end].to_vec();
    cname.push(0);
    let mut index = unsafe { if_nametoindex(cname.as_ptr() as *const c_char) } as c_int;
    if index == 0 {
        if &name[..end] != b"lo" {
            return false;
        }
        index = 1;
    }
    poke_word(tracee, argument + 16, index as Word);
    true
}

fn is_proc_userns_file(path: &[u8]) -> bool {
    if !path.starts_with(b"/proc/") {
        return false;
    }
    let rest = &path[6..];
    let digit_end = rest.iter().position(|b| !b.is_ascii_digit()).unwrap_or(rest.len());
    let mut offset = if rest.starts_with(b"self/") { 5 } else if digit_end > 0 && rest.get(digit_end) == Some(&b'/') { digit_end + 1 } else { return false };
    if rest.starts_with(b"self/") { offset = 5; }
    let name = &rest[offset..];
    name == b"uid_map" || name == b"gid_map" || name == b"setgroups"
}

pub fn maybe_redirect_userns_file(tracee: &mut Tracee, reg: crate::reg::Reg, flags: Word) -> c_int {
    if flags & libc::O_ACCMODE as Word == libc::O_RDONLY as Word {
        return 0;
    }
    let mut path = Vec::new();
    if get_sysarg_path(tracee, &mut path, reg) < 0 {
        return 0;
    }
    if is_proc_userns_file(&path) {
        let _ = set_sysarg_path(tracee, b"/dev/null", reg);
    }
    0
}

pub fn get_netlink_reply_len(tracee: &mut Tracee, fd: c_int) -> usize {
    get_netlink_socket(tracee, fd).map(|s| unsafe { (*s).reply_len }).unwrap_or(0)
}

pub fn fake_netlink_sendto(tracee: &mut Tracee, fd: c_int, buffer: Word, length: Word) -> bool {
    let Some(socket) = get_netlink_socket(tracee, fd) else { return false };
    if !unsafe { (*socket).fake } {
        return false;
    }
    let mut request = vec![0u8; length.min(256) as usize];
    if length == 0 || read_data(tracee, request.as_mut_ptr(), buffer, length.min(256)) < 0 {
        return false;
    }
    if request.len() >= 16 {
        answer_fake_netlink_request(unsafe { &mut *socket }, &request);
    }
    true
}
