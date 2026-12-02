//! Port of `syscall/netlink_fds.c`: which descriptors of the tracees are the
//! NETLINK_ROUTE sockets PRoot emulates something about.
//!
//! This follows the descriptor tables of the kernel, not the tracees: the
//! threads of a process share one table (`clone(CLONE_FILES)`), so a socket one
//! of them opens is known to all of them at once. `fork` copies the table, and
//! `execve` both unshares it and closes the close-on-exec descriptors.
//!
//! The sockets themselves are shared by all the descriptors that refer to them,
//! like the kernel shares an open file description. Each entry of a table holds
//! one talloc link to its socket: the table the socket was created in is its
//! parent, every other entry holds a reference.

use std::os::raw::{c_char, c_int, c_void};

use crate::compat::errno_location;
use crate::note::{self, INTERNAL, WARNING};
use crate::talloc::{self, Ctx};
use crate::tracee::Tracee;

pub const MAX_FAKE_NETLINK_REPLY: usize = 8192;

/// A NETLINK_ROUTE socket held by tracees.
#[repr(C)]
pub struct NetlinkSocket {
    /// Whether PRoot substituted an AF_UNIX socket for this one.
    pub fake: bool,
    /// Inode of the socket (0 if unknown).
    pub inode: u64,
    /// Port id the kernel would have bound a fake socket to.
    pub port_id: u32,
    /// What PRoot synthesised for the latest request sent on a fake socket.
    pub reply: *mut u8,
    pub reply_len: usize,
    pub reply_off: usize,
    /// Socket of PRoot the substitute of a fake socket is connected to.
    pub peer: c_int,
    /// For a real socket: a request that reconfigures a network namespace.
    pub ack_pending: bool,
    pub ack_seq: u32,
}

impl NetlinkSocket {
    /// Free the reply buffer, if any.
    ///
    /// # Safety
    /// `reply` must be null or an allocation from `libc::malloc`.
    pub unsafe fn free_reply(&mut self) {
        if !self.reply.is_null() {
            libc::free(self.reply as *mut c_void);
            self.reply = std::ptr::null_mut();
            self.reply_len = 0;
            self.reply_off = 0;
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct NetlinkFd {
    pub fd: c_int,
    pub socket: *mut NetlinkSocket,
}

#[repr(C)]
pub struct NetlinkFds {
    pub entries: *mut NetlinkFd,
    pub nb_entries: usize,
}

fn errno() -> c_int {
    unsafe { *errno_location() }
}

fn set_errno(value: c_int) {
    unsafe { *errno_location() = value };
}

impl NetlinkFds {
    fn slots(&self) -> &[NetlinkFd] {
        if self.entries.is_null() || self.nb_entries == 0 {
            &[]
        } else {
            unsafe { std::slice::from_raw_parts(self.entries, self.nb_entries) }
        }
    }

    fn slots_mut(&mut self) -> &mut [NetlinkFd] {
        if self.entries.is_null() || self.nb_entries == 0 {
            &mut []
        } else {
            unsafe { std::slice::from_raw_parts_mut(self.entries, self.nb_entries) }
        }
    }
}

fn table(tracee: &Tracee) -> &NetlinkFds {
    unsafe { &*tracee.netlink_fds }
}

fn table_mut(tracee: &mut Tracee) -> &mut NetlinkFds {
    unsafe { &mut *tracee.netlink_fds }
}

/// `new_netlink_fds()`: allocate an empty table for `tracee`.
pub fn new_netlink_fds(tracee: &mut Tracee) -> *mut NetlinkFds {
    let table = talloc::talloc_zero_size(
        tracee as *mut Tracee as Ctx,
        std::mem::size_of::<NetlinkFds>(),
    ) as *mut NetlinkFds;
    if !table.is_null() {
        unsafe {
            (*table).entries = std::ptr::null_mut();
            (*table).nb_entries = 0;
        }
    }
    table
}

/// `fd_inode()`: the inode of the socket behind `fd` of the process `pid`, or 0
/// when that descriptor refers to something else.
pub fn fd_inode(pid: libc::pid_t, fd: c_int, inode: &mut u64) -> c_int {
    let path = std::ffi::CString::new(format!("/proc/{pid}/fd/{fd}")).unwrap_or_default();
    let mut link = [0 as c_char; 64];

    let size =
        unsafe { libc::readlink(path.as_ptr(), link.as_mut_ptr(), link.len() - 1) };
    if size < 0 {
        return -errno();
    }
    link[size as usize] = 0;

    let text = unsafe { std::ffi::CStr::from_ptr(link.as_ptr()) }.to_bytes();
    *inode = parse_socket_inode(text).unwrap_or(0);
    0
}

/// `"socket:[<inode>]"`, and nothing else.
fn parse_socket_inode(link: &[u8]) -> Option<u64> {
    let rest = link.strip_prefix(b"socket:[")?;
    let digits = rest.strip_suffix(b"]")?;
    let text = std::str::from_utf8(digits).ok()?;
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    text.parse::<u64>().ok()
}

/// `add_entry()`: append the entry `fd -> socket` to `table`.
fn add_entry(table: &mut NetlinkFds, fd: c_int, socket: *mut NetlinkSocket) -> c_int {
    let size = table.nb_entries + 1;
    let bytes = size * std::mem::size_of::<NetlinkFd>();
    let entries = talloc::talloc_realloc_size(
        table as *mut NetlinkFds as Ctx,
        table.entries as Ctx,
        bytes,
    ) as *mut NetlinkFd;
    if entries.is_null() {
        return -libc::ENOMEM;
    }
    table.entries = entries;
    let slots = table.slots_mut();
    slots[size - 1].fd = fd;
    slots[size - 1].socket = socket;
    table.nb_entries = size;
    0
}

/// `share_socket()`: make `fd` of `table` refer to `socket`.
fn share_socket(table: &mut NetlinkFds, fd: c_int, socket: *mut NetlinkSocket) -> c_int {
    let owner = table as *mut NetlinkFds as Ctx;
    if talloc::talloc_reference(owner, socket as Ctx).is_null() {
        return -libc::ENOMEM;
    }
    if add_entry(table, fd, socket) < 0 {
        talloc::talloc_unlink(owner, socket as Ctx);
        return -libc::ENOMEM;
    }
    0
}

/// `remove_entry()`: remove the `index`-th entry of `table`, and with it the
/// socket once no other descriptor refers to it.
fn remove_entry(table: &mut NetlinkFds, index: usize) {
    let removed = table.slots()[index];
    table.nb_entries -= 1;
    let count = table.nb_entries;
    if index < count {
        let last = table.slots()[count];
        table.slots_mut()[index] = last;
    }
    talloc::talloc_unlink(table as *mut NetlinkFds as Ctx, removed.socket as Ctx);
}

fn find_entry(table: &NetlinkFds, fd: c_int) -> Option<usize> {
    if fd < 0 {
        return None;
    }
    table.slots().iter().position(|entry| entry.fd == fd)
}

/// `copy_netlink_fds()`: a copy of `from` whose descriptors refer to the same
/// sockets.
fn copy_netlink_fds(context: Ctx, from: &NetlinkFds) -> *mut NetlinkFds {
    let mut copy = talloc::talloc_zero_size(context, std::mem::size_of::<NetlinkFds>())
        as *mut NetlinkFds;
    if copy.is_null() {
        return std::ptr::null_mut();
    }
    unsafe {
        (*copy).entries = std::ptr::null_mut();
        (*copy).nb_entries = 0;
        for entry in from.slots() {
            if share_socket(&mut *copy, entry.fd, entry.socket) < 0 {
                talloc::talloc_free(copy as Ctx);
                return std::ptr::null_mut();
            }
        }
    }
    copy
}

/// `inherit_netlink_fds()`: give the new `child` of `parent` the netlink
/// sockets of its parent's descriptors.
pub fn inherit_netlink_fds(child: &mut Tracee, parent: &Tracee, shared: bool) -> c_int {
    let table = if shared {
        talloc::talloc_reference(child as *mut Tracee as Ctx, parent.netlink_fds as Ctx)
            as *mut NetlinkFds
    } else {
        copy_netlink_fds(child as *mut Tracee as Ctx, table(parent))
    };
    if table.is_null() {
        return -libc::ENOMEM;
    }
    let previous = child.netlink_fds;
    talloc::talloc_unlink(child as *mut Tracee as Ctx, previous as Ctx);
    child.netlink_fds = table;
    0
}

/// `forget_closed_netlink_fds()`: forget the descriptors of `tracee` that
/// aren't open anymore, or that refer to another file now.
fn forget_closed_netlink_fds(tracee: &mut Tracee) {
    let mut index = 0;
    loop {
        let (nb_entries, fd, socket) = {
            let table = table(tracee);
            if index >= table.nb_entries {
                break;
            }
            (table.nb_entries, table.slots()[index].fd, table.slots()[index].socket)
        };
        let _ = nb_entries;
        let mut inode = 0u64;
        let status = fd_inode(tracee.pid, fd, &mut inode);
        let socket_inode = unsafe { (*socket).inode };
        let stale = status == -libc::ENOENT
            || (status == 0 && socket_inode != 0 && inode != socket_inode);
        if stale {
            note::verbose(
                tracee,
                2,
                &format!("netlink: fd {fd} was closed"),
            );
            remove_entry(table_mut(tracee), index);
        } else {
            index += 1;
        }
    }
}

/// `unshare_netlink_fds_after_execve()`: update the netlink sockets of
/// `tracee` after its successful `execve`.
pub fn unshare_netlink_fds_after_execve(tracee: &mut Tracee) {
    let current = tracee.netlink_fds;
    if current.is_null() {
        return;
    }
    if talloc::talloc_reference_count(current as Ctx) > 0 {
        let copy = copy_netlink_fds(tracee as *mut Tracee as Ctx, table(tracee));
        if copy.is_null() {
            note::note(
                Some(tracee),
                WARNING,
                INTERNAL,
                "can't unshare the netlink sockets after execve",
            );
            return;
        }
        talloc::talloc_unlink(tracee as *mut Tracee as Ctx, current as Ctx);
        tracee.netlink_fds = copy;
    }
    forget_closed_netlink_fds(tracee);
}

/// `netlink_socket()`: the netlink socket the descriptor `fd` of `tracee` is
/// known to refer to.
pub fn netlink_socket(tracee: &Tracee, fd: c_int) -> Option<*mut NetlinkSocket> {
    let table = table(tracee);
    find_entry(table, fd).map(|index| table.slots()[index].socket)
}

/// `get_netlink_socket()`: the netlink socket the descriptor `fd` of `tracee`
/// refers to right now.
pub fn get_netlink_socket(tracee: &mut Tracee, fd: c_int) -> Option<*mut NetlinkSocket> {
    if table(tracee).nb_entries == 0 || fd < 0 {
        return None;
    }

    let any_fake = table(tracee).slots().iter().any(|entry| unsafe {
        !entry.socket.is_null() && (*entry.socket).fake
    });
    if !any_fake && !tracee.fake_netns {
        return netlink_socket(tracee, fd);
    }

    let mut inode = 0u64;
    let status = fd_inode(tracee.pid, fd, &mut inode);

    if let Some(index) = find_entry(table(tracee), fd) {
        let socket = table(tracee).slots()[index].socket;
        let socket_inode = unsafe { (*socket).inode };
        let stale = status == -libc::ENOENT
            || (status == 0 && socket_inode != 0 && inode != socket_inode);
        if stale {
            note::verbose(
                tracee,
                2,
                &format!("netlink: fd {fd} isn't a netlink socket anymore"),
            );
            remove_entry(table_mut(tracee), index);
        } else {
            return Some(socket);
        }
    }

    if status < 0 || inode == 0 {
        return None;
    }

    for index in 0..table(tracee).nb_entries {
        let socket = table(tracee).slots()[index].socket;
        let socket_inode = unsafe { (*socket).inode };
        if socket_inode == 0 || socket_inode != inode {
            continue;
        }
        let other = table(tracee).slots()[index].fd;
        note::verbose(
            tracee,
            2,
            &format!("netlink: fd {fd} is a copy of fd {other}"),
        );
        if share_socket(table_mut(tracee), fd, socket) < 0 {
            note::note(
                None,
                WARNING,
                INTERNAL,
                &format!("can't track netlink socket {fd}"),
            );
        }
        return Some(socket);
    }

    None
}

/// `close_peer()`: close the peer of `socket`, if any.
fn close_peer(socket: &mut NetlinkSocket) {
    if socket.peer >= 0 {
        unsafe { libc::close(socket.peer) };
    }
    socket.peer = -1;
}

/// `close_netlink_peer()`.
pub fn close_netlink_peer(socket: &mut NetlinkSocket) {
    close_peer(socket);
}

/// `open_netlink_peer()`: open the peer of the fake socket `netlink`.
pub fn open_netlink_peer(
    netlink: &mut NetlinkSocket,
    address: &mut libc::sockaddr_un,
    length: &mut libc::socklen_t,
) -> c_int {
    static mut COUNT: u32 = 0;
    let count = unsafe {
        let value = COUNT;
        COUNT = COUNT.wrapping_add(1);
        value
    };

    unsafe {
        std::ptr::write_bytes(address as *mut libc::sockaddr_un, 0, 1);
        address.sun_family = libc::AF_UNIX as libc::sa_family_t;
        let name = format!(
            "proot-{}-netlink-{count}",
            libc::getpid()
        );
        let bytes = name.as_bytes();
        if bytes.len() + 1 >= address.sun_path.len() {
            return -libc::ENAMETOOLONG;
        }
        address.sun_path[0] = 0;
        for (index, &byte) in bytes.iter().enumerate() {
            address.sun_path[index + 1] = byte as c_char;
        }
        *length = (std::mem::size_of::<libc::sa_family_t>() + 1 + bytes.len())
            as libc::socklen_t;
    }

    let fd = unsafe {
        libc::socket(
            libc::AF_UNIX,
            libc::SOCK_DGRAM | libc::SOCK_NONBLOCK | libc::SOCK_CLOEXEC,
            0,
        )
    };
    if fd < 0 {
        return -errno();
    }

    let on: c_int = 1;
    let status = unsafe {
        libc::setsockopt(
            fd,
            libc::SOL_SOCKET,
            libc::SO_PASSCRED,
            &on as *const c_int as *const c_void,
            std::mem::size_of::<c_int>() as libc::socklen_t,
        )
    };
    if status < 0 {
        let status = -errno();
        unsafe { libc::close(fd) };
        return status;
    }
    let status = unsafe {
        libc::bind(
            fd,
            address as *const libc::sockaddr_un as *const libc::sockaddr,
            *length,
        )
    };
    if status < 0 {
        let status = -errno();
        unsafe { libc::close(fd) };
        return status;
    }

    close_peer(netlink);
    netlink.peer = fd;
    0
}

/// `read_netlink_peer()`: read the next datagram the tracees wrote on the fake
/// `socket`, as far as it fits.
pub fn read_netlink_peer(socket: &mut NetlinkSocket, buffer: &mut [u8]) -> libc::ssize_t {
    if socket.peer < 0 {
        return -1;
    }

    let mut control = [0u8; 128];
    loop {
        let mut iov = libc::iovec {
            iov_base: buffer.as_mut_ptr() as *mut c_void,
            iov_len: buffer.len(),
        };
        let mut message: libc::msghdr = unsafe { std::mem::zeroed() };
        message.msg_iov = &mut iov;
        message.msg_iovlen = 1;
        message.msg_control = control.as_mut_ptr() as *mut c_void;
        message.msg_controllen = control.len();

        let result = unsafe { libc::recvmsg(socket.peer, &mut message, libc::MSG_DONTWAIT) };
        if result < 0 {
            return -1;
        }

        let header = unsafe { libc::CMSG_FIRSTHDR(&message) };
        if header.is_null() {
            continue;
        }
        let header_ref = unsafe { &*header };
        if header_ref.cmsg_level != libc::SOL_SOCKET
            || header_ref.cmsg_type != libc::SCM_CREDENTIALS
            || header_ref.cmsg_len < unsafe { libc::CMSG_LEN(std::mem::size_of::<libc::ucred>() as u32) } as usize
        {
            continue;
        }

        let mut credentials: libc::ucred = unsafe { std::mem::zeroed() };
        unsafe {
            std::ptr::copy_nonoverlapping(
                libc::CMSG_DATA(header),
                &mut credentials as *mut libc::ucred as *mut u8,
                std::mem::size_of::<libc::ucred>(),
            );
        }
        if credentials.uid == unsafe { libc::getuid() } {
            return result;
        }
    }
}

/// `add_netlink_socket()`: record that `tracee` got the new NETLINK_ROUTE
/// socket `fd`.
pub fn add_netlink_socket(tracee: &mut Tracee, fd: c_int, fake: bool) -> Option<*mut NetlinkSocket> {
    let owner = tracee.netlink_fds as Ctx;
    forget_netlink_fd(tracee, fd);
    forget_closed_netlink_fds(tracee);

    let socket = talloc::talloc_zero_size(owner, std::mem::size_of::<NetlinkSocket>())
        as *mut NetlinkSocket;
    if socket.is_null() {
        return None;
    }
    unsafe {
        (*socket).fake = fake;
        (*socket).peer = -1;
    }

    let mut inode = 0u64;
    let status = fd_inode(tracee.pid, fd, &mut inode);
    unsafe {
        (*socket).inode = if status < 0 { 0 } else { inode };
    }

    if fake {
        let mut tgid = 0;
        let mut ppid = 0;
        let mut tracer = 0;
        let port_id = if crate::tracee::read_proc_status_ids(
            tracee.pid,
            &mut tgid,
            &mut ppid,
            &mut tracer,
        ) == 0
        {
            tgid as u32
        } else {
            tracee.pid as u32
        };
        unsafe { (*socket).port_id = port_id };
    }

    if add_entry(table_mut(tracee), fd, socket) < 0 {
        unsafe {
            (*socket).free_reply();
        }
        talloc::talloc_free(socket as Ctx);
        return None;
    }

    Some(socket)
}

/// `forget_netlink_fd()`: forget the descriptor `fd` of `tracee`.
pub fn forget_netlink_fd(tracee: &mut Tracee, fd: c_int) {
    if let Some(index) = find_entry(table(tracee), fd) {
        remove_entry(table_mut(tracee), index);
    }
}

/// Test hook: the socket behind `fd`, without any `/proc` access.
pub fn known_socket(tracee: &Tracee, fd: c_int) -> Option<*mut NetlinkSocket> {
    netlink_socket(tracee, fd)
}

/// Test hook: number of recorded descriptors.
pub fn tracked_count(tracee: &Tracee) -> usize {
    table(tracee).nb_entries
}
