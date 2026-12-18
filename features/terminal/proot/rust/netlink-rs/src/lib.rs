//! Port of `syscall/netlink_fds.c`: which descriptors of the tracees are the
//! NETLINK_ROUTE sockets PRoot emulates something about.
//!
//! Ported: `new_netlink_fds()`, `inherit_netlink_fds()`,
//! `unshare_netlink_fds_after_execve()`, `netlink_socket()`,
//! `get_netlink_socket()`, `add_netlink_socket()`, `forget_netlink_fd()`,
//! `open_netlink_peer()`, `close_netlink_peer()` and `read_netlink_peer()`,
//! with `fd_inode()`, `add_entry()`, `share_socket()`, `remove_entry()`,
//! `find_entry()`, `copy_netlink_fds()` and `forget_closed_netlink_fds()`
//! behind them.
//!
//! The C owns the tables through talloc references, so a socket outlives the
//! descriptor that created it and a table can be shared by the threads of a
//! process: here [`NetlinkSocket`] is an `Rc` and [`NetlinkFds`] a table of
//! `(fd, Rc)` entries. The fields of `Tracee` this file reads are grouped in
//! [`NetlinkTracee`] (`pid`, `fake_netns`, `netlink_fds`), since the registry
//! of `tracee-registry-rs` only keeps the pids. The kernel side (the
//! descriptor inodes, the peer socket, the /proc status) is asked through
//! [`NetlinkOs`], so the table logic is testable without real sockets.

#![forbid(unsafe_code)]

use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::rc::Rc;

/// `MAX_FAKE_NETLINK_REPLY`: the size of the buffer PRoot synthesises a fake
/// socket's replies in.
pub const MAX_FAKE_NETLINK_REPLY: usize = 8192;

/// `AF_UNIX`.
const AF_UNIX: u16 = 1;
/// `offsetof(struct sockaddr_un, sun_path)`.
const OFFSETOF_PATH: usize = 2;
/// `sizeof(((struct sockaddr_un *)0)->sun_path)`.
const SIZEOF_PATH: usize = 108;

/// The kernel calls the C makes directly, and the parts of the tracees'
/// state it reads: implementors own the process, the tests fake it.
pub trait NetlinkOs {
    /// `readlink("/proc/<pid>/fd/<fd>")`: `Err(-errno)` on failure, the link
    /// otherwise.
    fn fd_link(&mut self, pid: i32, fd: i32) -> Result<String, i32>;
    /// The user PRoot runs as (`getuid()`).
    fn uid(&self) -> u32;
    /// `getpid()`.
    fn pid(&self) -> i32;
    /// `read_proc_status_ids(pid, &tgid, &ppid, &tracer)`: the thread group
    /// id, `Err(-1)` when the status can't be read (the C returns -1).
    fn thread_group_id(&mut self, pid: i32) -> Result<i32, i32>;
    /// `socket(AF_UNIX, SOCK_DGRAM | SOCK_NONBLOCK | SOCK_CLOEXEC, 0)`: the
    /// descriptor, `Err(-errno)` on failure. It is owned: dropped (closed)
    /// when the socket record that holds it goes.
    fn unix_dgram_socket(&mut self) -> Result<OwnedFd, i32>;
    /// `setsockopt(fd, SOL_SOCKET, SO_PASSCRED, &on, sizeof(on))`.
    fn set_passcred(&mut self, fd: BorrowedFd<'_>) -> Result<(), i32>;
    /// `bind(fd, address, length)`, the address being an abstract Unix name.
    fn bind_abstract(&mut self, fd: BorrowedFd<'_>, address: &[u8]) -> Result<(), i32>;
    /// `recvmsg(peer, buffer, size, control, MSG_DONTWAIT)`: the uid of the
    /// sender and the size of the datagram copied in `buffer`, `Err(-1)`
    /// when there is none.
    fn recv_credential(
        &mut self,
        peer: BorrowedFd<'_>,
        buffer: &mut [u8],
    ) -> Result<Option<(u32, usize)>, i32>;
}

/// A NETLINK_ROUTE socket held by tracees, as far as PRoot emulates
/// something about it: every descriptor that refers to it (dup(2) copies,
/// the copies a fork(2) child inherits) shares this one record, pending
/// reply included.
#[derive(Debug, Default)]
pub struct NetlinkSocket {
    /// `fake`: PRoot substituted an AF_UNIX socket for this one, the host
    /// denying AF_NETLINK.
    pub fake: bool,
    /// `inode`: inode of the socket (0 if unknown).
    pub inode: u64,
    /// `port_id`: port id the kernel would have bound a fake socket to.
    pub port_id: u32,
    /// `reply`, `reply_len`, `reply_off`: what PRoot synthesised for the
    /// latest request sent on a fake socket, waiting to be read.
    pub reply: Option<Vec<u8>>,
    pub reply_len: usize,
    pub reply_off: usize,
    /// `peer`: socket of PRoot the substitute of a fake socket is connected
    /// to, none if it isn't. It is owned, as the C's destructor closes it.
    pub peer: Option<OwnedFd>,
    /// `ack_pending`, `ack_seq`: a request that reconfigures a network
    /// namespace the sender only believes it owns went out on a real
    /// socket, and the sequence number its error has to be turned into an
    /// ack for.
    pub ack_pending: bool,
    pub ack_seq: u32,
}

impl NetlinkSocket {
    /// An empty socket record, its peer closed, as `talloc_zero()` gives.
    pub fn new() -> NetlinkSocket {
        NetlinkSocket::default()
    }

    /// `close_peer()`: close the peer, if any. It is the destructor of the
    /// record in the C too: the peer lives as long as the socket, and the
    /// owned descriptor is closed when the last reference to the record goes.
    fn close_peer(&mut self) {
        self.peer = None;
    }
}

/// One entry of a descriptor table: a descriptor and the socket behind it.
#[derive(Debug, Clone)]
struct Entry {
    fd: i32,
    socket: Rc<std::cell::RefCell<NetlinkSocket>>,
}

/// A descriptor table (`struct netlink_fds`), as `Tracee::netlink_fds` holds
/// it: one per file descriptor table of the kernel, shared by the threads of
/// a process.
#[derive(Debug, Default)]
pub struct NetlinkFds {
    entries: Vec<Entry>,
    /// How many tables (or other holders, as `talloc_reference_count()` in
    /// the C) refer to this one.
    references: usize,
}

/// The table of a tracee, shared: the C's talloc pointer.
pub type SharedNetlinkFds = Rc<std::cell::RefCell<NetlinkFds>>;

/// The fields of the C `Tracee` `netlink_fds.c` reads: `pid`, `fake_netns`
/// (whether the tracee believes it owns a network namespace) and
/// `netlink_fds` (the table, `None` before `new_netlink_fds()`).
#[derive(Debug, Default)]
pub struct NetlinkTracee {
    /// `pid`.
    pub pid: i32,
    /// `fake_netns`.
    pub fake_netns: bool,
    /// `netlink_fds`.
    pub netlink_fds: Option<SharedNetlinkFds>,
}

impl NetlinkTracee {
    /// A tracee with a fresh empty table.
    pub fn with_pid(pid: i32) -> NetlinkTracee {
        let mut tracee = NetlinkTracee {
            pid,
            ..NetlinkTracee::default()
        };
        new_netlink_fds(&mut tracee);
        tracee
    }
}

/// `new_netlink_fds()`: an empty table for `tracee`.
pub fn new_netlink_fds(tracee: &mut NetlinkTracee) -> SharedNetlinkFds {
    let table = Rc::new(std::cell::RefCell::new(NetlinkFds::default()));
    tracee.netlink_fds = Some(table.clone());
    table
}

/// `fd_inode()`: put in `inode` the inode of the socket behind `fd` of
/// `pid`, or 0 if that descriptor refers to something else. `-ENOENT` when
/// there is no such descriptor.
/// Port of `is_netns_netlink_socket(const Tracee *tracee, const
/// NetlinkSocket *socket)` (`syscall/enter.c`): true for a real
/// NETLINK_ROUTE socket in the hands of a tracee that believes it
/// configures a network namespace of its own.
pub fn is_netns_netlink_socket(fake_netns: bool, socket: Option<&NetlinkSocket>) -> bool {
    fake_netns && socket.is_some_and(|socket| !socket.fake)
}

/// Port of `note_netns_netlink_reply(const Tracee *tracee, const
/// NetlinkSocket *socket)` (`syscall/enter.c`): whether the exit stage of
/// the recvfrom(2) / recvmsg(2) about to run on `socket` has to inspect its
/// result, because it is the one that reads the reply to a request that
/// reconfigured the network namespace the tracee believes it owns.
///
/// The C sets `tracee->sysexit_pending = true` and `tracee->restart_how =
/// PTRACE_SYSCALL`; the caller does that when this returns true.
pub fn note_netns_netlink_reply(socket: Option<&NetlinkSocket>) -> bool {
    socket.is_some_and(|socket| !socket.fake && socket.ack_pending)
}

pub fn fd_inode<O: NetlinkOs>(os: &mut O, pid: i32, fd: i32) -> Result<u64, i32> {
    let link = os.fd_link(pid, fd)?;
    // sscanf(link, "socket:[%llu%c", &value, &end) == 2 && end == ']'
    let Some(rest) = link.strip_prefix("socket:[") else {
        return Ok(0);
    };
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    let end = rest[digits.len()..].chars().next();
    if digits.is_empty() || end != Some(']') {
        return Ok(0);
    }
    Ok(digits.parse().unwrap_or(0))
}

impl NetlinkFds {
    /// `add_entry()`: append `fd -> socket` to the table.
    fn add_entry(&mut self, fd: i32, socket: Rc<std::cell::RefCell<NetlinkSocket>>) {
        self.entries.push(Entry { fd, socket });
    }

    /// `share_socket()`: make `fd` refer to `socket`, which already belongs
    /// to an entry of some table.
    fn share_socket(&mut self, fd: i32, socket: Rc<std::cell::RefCell<NetlinkSocket>>) {
        self.add_entry(fd, socket);
    }

    /// `remove_entry()`: remove the `index`-th entry, and with it the socket
    /// once no other descriptor refers to it.
    fn remove_entry(&mut self, index: usize) {
        self.entries.swap_remove(index);
    }

    /// `find_entry()`: the index of the entry of `fd`, if any.
    fn find_entry(&self, fd: i32) -> Option<usize> {
        if fd < 0 {
            return None;
        }
        self.entries.iter().position(|entry| entry.fd == fd)
    }

    /// The number of entries, for the callers that inspect the table.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether no descriptor is tracked.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The descriptors tracked, with the sockets behind them.
    pub fn sockets(&self) -> impl Iterator<Item = (i32, &Rc<std::cell::RefCell<NetlinkSocket>>)> {
        self.entries.iter().map(|entry| (entry.fd, &entry.socket))
    }
}

/// `copy_netlink_fds()`: a copy of `from` whose descriptors refer to the
/// same sockets.
fn copy_netlink_fds(from: &NetlinkFds) -> NetlinkFds {
    let mut table = NetlinkFds::default();
    for entry in &from.entries {
        table.share_socket(entry.fd, Rc::clone(&entry.socket));
    }
    table
}

/// `inherit_netlink_fds()`: give `child` the netlink sockets of `parent`'s
/// descriptors, the same table when they share it (`shared`, that is
/// clone(CLONE_FILES)), a copy of it otherwise, as after fork(2).
pub fn inherit_netlink_fds(
    child: &mut NetlinkTracee,
    parent: &NetlinkTracee,
    shared: bool,
) -> Result<(), i32> {
    let Some(parent_table) = &parent.netlink_fds else {
        // Nothing to inherit: the C reads parent->netlink_fds, which exists.
        child.netlink_fds = None;
        return Ok(());
    };
    let table = if shared {
        Rc::clone(parent_table)
    } else {
        Rc::new(std::cell::RefCell::new(copy_netlink_fds(
            &parent_table.borrow(),
        )))
    };
    child.netlink_fds = Some(table);
    Ok(())
}

/// `forget_closed_netlink_fds()`: forget the descriptors of `tracee` that
/// aren't open anymore, or that refer to another file now, since close(2)
/// isn't traced. A socket whose inode is unknown is kept as long as its
/// descriptor can't be told to be closed.
fn forget_closed_netlink_fds<O: NetlinkOs>(
    os: &mut O,
    tracee: &NetlinkTracee,
    table: &mut NetlinkFds,
) {
    let mut index = 0;
    while index < table.entries.len() {
        let entry = &table.entries[index];
        let socket_inode = entry.socket.borrow().inode;
        let fd = entry.fd;
        match fd_inode(os, tracee.pid, fd) {
            Err(-2) => table.remove_entry(index), // -ENOENT
            Ok(inode) if socket_inode != 0 && inode != socket_inode => {
                table.remove_entry(index);
            }
            _ => index += 1,
        }
    }
}

/// `unshare_netlink_fds_after_execve()`: update the netlink sockets of
/// `tracee` after its successful execve(2), the kernel unsharing its
/// descriptor table and closing the close-on-exec descriptors there.
pub fn unshare_netlink_fds_after_execve<O: NetlinkOs>(
    os: &mut O,
    tracee: &mut NetlinkTracee,
) -> Result<(), i32> {
    let Some(table) = &tracee.netlink_fds else {
        return Ok(());
    };

    let shared = Rc::strong_count(table) > 1 || table.borrow().references > 0;
    if shared {
        let copy = Rc::new(std::cell::RefCell::new(copy_netlink_fds(&table.borrow())));
        tracee.netlink_fds = Some(copy);
    }

    let Some(table) = tracee.netlink_fds.clone() else {
        return Ok(());
    };
    let mut borrowed = table.borrow_mut();
    forget_closed_netlink_fds(os, tracee, &mut borrowed);
    Ok(())
}

/// `netlink_socket()`: the netlink socket `fd` of `tracee` is known to refer
/// to, or `None` if PRoot emulates nothing about this descriptor.
pub fn netlink_socket(
    tracee: &NetlinkTracee,
    fd: i32,
) -> Option<Rc<std::cell::RefCell<NetlinkSocket>>> {
    let table = tracee.netlink_fds.as_ref()?.borrow();
    let index = table.find_entry(fd)?;
    Some(Rc::clone(&table.entries[index].socket))
}

/// `get_netlink_socket()`: the netlink socket `fd` of `tracee` refers to
/// right now, or `None` if PRoot emulates nothing about it. Unlike
/// [`netlink_socket`], this recognises a copy of a known socket made with
/// dup(2) & co., and forgets a descriptor made to refer to another file.
pub fn get_netlink_socket<O: NetlinkOs>(
    os: &mut O,
    tracee: &NetlinkTracee,
    fd: i32,
) -> Option<Rc<std::cell::RefCell<NetlinkSocket>>> {
    let table = tracee.netlink_fds.clone()?;
    let mut table = table.borrow_mut();

    if table.entries.is_empty() || fd < 0 {
        return None;
    }

    // Real sockets matter only to the tracees that believe they own a
    // network namespace, so don't make the others pay for the check.
    let any_fake = table.entries.iter().any(|entry| entry.socket.borrow().fake);
    if !any_fake && !tracee.fake_netns {
        drop(table);
        return netlink_socket(tracee, fd);
    }

    let inode = fd_inode(os, tracee.pid, fd);

    if let Some(index) = table.find_entry(fd) {
        let socket = Rc::clone(&table.entries[index].socket);
        let socket_inode = socket.borrow().inode;
        match inode {
            Err(-2) => {
                table.remove_entry(index);
            }
            Ok(inode) if socket_inode != 0 && inode != socket_inode => {
                table.remove_entry(index);
            }
            _ => return Some(socket),
        }
    }

    let Ok(inode) = inode else {
        return None;
    };
    if inode == 0 {
        return None;
    }

    let found = table
        .entries
        .iter()
        .find(|entry| {
            let socket = entry.socket.borrow();
            socket.inode != 0 && socket.inode == inode
        })
        .map(|entry| Rc::clone(&entry.socket))?;

    table.share_socket(fd, Rc::clone(&found));
    Some(found)
}

/// `open_netlink_peer()`: open the peer of the fake socket `netlink` and put
/// in the returned abstract address the one the substitute has to
/// connect(2) to. `-errno` on error.
pub fn open_netlink_peer<O: NetlinkOs>(
    os: &mut O,
    netlink: &mut NetlinkSocket,
    count: &mut u32,
) -> Result<Vec<u8>, i32> {
    // "proot-<pid>-netlink-<count>", in the abstract name-space: the leading
    // NUL byte is the first one of sun_path.
    let name = format!("proot-{}-netlink-{}", os.pid(), *count);
    *count += 1;
    if name.len() >= SIZEOF_PATH - 1 {
        return Err(-36); // -ENAMETOOLONG
    }
    let mut address = vec![0u8; OFFSETOF_PATH + 1 + name.len()];
    address[..2].copy_from_slice(&AF_UNIX.to_ne_bytes());
    address[OFFSETOF_PATH + 1..].copy_from_slice(name.as_bytes());

    // Dropping `fd` on the error paths closes it, as the C closes it there.
    let fd = os.unix_dgram_socket()?;
    os.set_passcred(fd.as_fd())?;
    os.bind_abstract(fd.as_fd(), &address)?;

    netlink.close_peer();
    netlink.peer = Some(fd);

    Ok(address)
}

/// `close_netlink_peer()`: close the peer of `socket`.
pub fn close_netlink_peer(socket: &mut NetlinkSocket) {
    socket.close_peer();
}

/// `read_netlink_peer()`: read in `buffer` the next datagram the tracees
/// wrote on the fake `socket`, as far as it fits. `None` if there's none,
/// otherwise its size.
pub fn read_netlink_peer<O: NetlinkOs>(
    os: &mut O,
    socket: &NetlinkSocket,
    buffer: &mut [u8],
) -> Option<usize> {
    let peer = socket.peer.as_ref()?;

    // Any process of the network name-space may send to an abstract
    // address, only the user PRoot runs as speaks for the tracees.
    loop {
        match os.recv_credential(peer.as_fd(), buffer) {
            Err(_) => return None,
            Ok(None) => continue,
            Ok(Some((uid, size))) if uid == os.uid() => return Some(size),
            Ok(Some(_)) => continue,
        }
    }
}

/// `add_netlink_socket()`: record that `tracee` got the new NETLINK_ROUTE
/// socket `fd`, a `fake` one if PRoot substituted an AF_UNIX socket for it.
pub fn add_netlink_socket<O: NetlinkOs>(
    os: &mut O,
    tracee: &mut NetlinkTracee,
    fd: i32,
    fake: bool,
) -> Option<Rc<std::cell::RefCell<NetlinkSocket>>> {
    let table = tracee.netlink_fds.clone()?;

    // What PRoot knew about this descriptor number was closed meanwhile,
    // without close(2). So may be the other ones.
    forget_netlink_fd(tracee, fd);
    {
        let mut borrowed = table.borrow_mut();
        forget_closed_netlink_fds(os, tracee, &mut borrowed);
    }

    let mut socket = NetlinkSocket::new();
    socket.fake = fake;
    socket.inode = fd_inode(os, tracee.pid, fd).unwrap_or(0);

    // The kernel binds the first netlink socket of a process to the id of
    // the process, the thread group id.
    if fake {
        socket.port_id = match os.thread_group_id(tracee.pid) {
            Ok(tgid) => tgid as u32,
            Err(_) => tracee.pid as u32,
        };
    }

    let socket = Rc::new(std::cell::RefCell::new(socket));
    table.borrow_mut().add_entry(fd, Rc::clone(&socket));
    Some(socket)
}

/// `forget_netlink_fd()`: forget the descriptor `fd` of `tracee`, it is
/// being closed.
pub fn forget_netlink_fd(tracee: &NetlinkTracee, fd: i32) {
    let Some(table) = &tracee.netlink_fds else {
        return;
    };
    let mut table = table.borrow_mut();
    if let Some(index) = table.find_entry(fd) {
        table.remove_entry(index);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The kernel side, faked: a descriptor table and a peer mailbox.
    #[derive(Default)]
    struct FakeOs {
        /// Descriptor links by fd: "socket:[inode]", "pipe:[inode]", ...
        links: std::collections::BTreeMap<i32, String>,
        /// The other end of the last socket `unix_dgram_socket()` made.
        peer: Option<std::os::unix::net::UnixDatagram>,
        bound: Vec<Vec<u8>>,
        sent: std::collections::VecDeque<(u32, Vec<u8>)>,
    }

    impl NetlinkOs for FakeOs {
        fn fd_link(&mut self, _pid: i32, fd: i32) -> Result<String, i32> {
            self.links.get(&fd).cloned().ok_or(-2) // -ENOENT
        }
        fn uid(&self) -> u32 {
            1000
        }
        fn pid(&self) -> i32 {
            4242
        }
        fn thread_group_id(&mut self, pid: i32) -> Result<i32, i32> {
            Ok(pid)
        }
        fn unix_dgram_socket(&mut self) -> Result<OwnedFd, i32> {
            let (ours, theirs) = std::os::unix::net::UnixDatagram::pair()
                .map_err(|e| -e.raw_os_error().unwrap_or(1))?;
            self.peer = Some(theirs);
            Ok(OwnedFd::from(ours))
        }
        fn set_passcred(&mut self, _fd: BorrowedFd<'_>) -> Result<(), i32> {
            Ok(())
        }
        fn bind_abstract(&mut self, _fd: BorrowedFd<'_>, address: &[u8]) -> Result<(), i32> {
            self.bound.push(address.to_vec());
            Ok(())
        }
        fn recv_credential(
            &mut self,
            _peer: BorrowedFd<'_>,
            buffer: &mut [u8],
        ) -> Result<Option<(u32, usize)>, i32> {
            match self.sent.pop_front() {
                None => Err(-11), // -EAGAIN
                Some((uid, data)) => {
                    let length = data.len().min(buffer.len());
                    buffer[..length].copy_from_slice(&data[..length]);
                    Ok(Some((uid, length)))
                }
            }
        }
    }

    #[test]
    fn an_inode_is_read_from_the_fd_link() {
        let mut os = FakeOs::default();
        os.links.insert(3, "socket:[12345]".to_string());
        os.links.insert(4, "pipe:[12345]".to_string());
        os.links.insert(5, "socket:[12345".to_string());
        assert_eq!(fd_inode(&mut os, 1, 3), Ok(12345));
        assert_eq!(fd_inode(&mut os, 1, 4), Ok(0));
        assert_eq!(fd_inode(&mut os, 1, 5), Ok(0));
        assert_eq!(fd_inode(&mut os, 1, 6), Err(-2));
    }

    #[test]
    fn a_dup_fd_shares_the_socket() {
        let mut os = FakeOs::default();
        os.links.insert(3, "socket:[777]".to_string());
        os.links.insert(9, "socket:[777]".to_string());
        let mut tracee = NetlinkTracee::with_pid(1);
        let socket = add_netlink_socket(&mut os, &mut tracee, 3, true).expect("a socket");
        assert!(socket.borrow().fake);
        assert_eq!(socket.borrow().port_id, 1);

        // fd 9 is a dup of it: same socket record.
        let shared = get_netlink_socket(&mut os, &tracee, 9).expect("the same socket");
        assert!(Rc::ptr_eq(&socket, &shared));

        // Once fd 3 refers to another file, it is forgotten.
        os.links.insert(3, "socket:[778]".to_string());
        assert!(get_netlink_socket(&mut os, &tracee, 3).is_none());
        assert_eq!(tracee.netlink_fds.as_ref().unwrap().borrow().len(), 2 - 1);
    }

    #[test]
    fn a_closed_fd_is_forgotten() {
        let mut os = FakeOs::default();
        os.links.insert(3, "socket:[777]".to_string());
        let mut tracee = NetlinkTracee::with_pid(1);
        add_netlink_socket(&mut os, &mut tracee, 3, false).expect("a socket");

        os.links.remove(&3);
        forget_netlink_fd(&tracee, 3);
        assert!(tracee.netlink_fds.as_ref().unwrap().borrow().is_empty());
    }

    #[test]
    fn a_forked_child_gets_its_own_copies() {
        let mut os = FakeOs::default();
        os.links.insert(3, "socket:[777]".to_string());
        let mut parent = NetlinkTracee::with_pid(1);
        let socket = add_netlink_socket(&mut os, &mut parent, 3, true).expect("a socket");

        let mut child = NetlinkTracee::default();
        inherit_netlink_fds(&mut child, &parent, false).unwrap();
        let child_table = child.netlink_fds.clone().unwrap();
        assert!(!Rc::ptr_eq(
            &parent.netlink_fds.clone().unwrap(),
            &child_table
        ));
        // The socket record itself is shared.
        let (fd, child_socket) = child_table
            .borrow()
            .sockets()
            .next()
            .map(|(fd, s)| (fd, Rc::clone(s)))
            .unwrap();
        assert_eq!(fd, 3);
        assert!(Rc::ptr_eq(&socket, &child_socket));

        // With CLONE_FILES the table itself is shared.
        let mut thread = NetlinkTracee::default();
        inherit_netlink_fds(&mut thread, &parent, true).unwrap();
        assert!(Rc::ptr_eq(
            &parent.netlink_fds.clone().unwrap(),
            &thread.netlink_fds.clone().unwrap()
        ));
    }

    #[test]
    fn a_peer_is_named_after_the_pid() {
        let mut os = FakeOs::default();
        let mut socket = NetlinkSocket::new();
        let mut count = 0;
        let address = open_netlink_peer(&mut os, &mut socket, &mut count).unwrap();
        assert_eq!(count, 1);
        assert_eq!(&address[..2], &AF_UNIX.to_ne_bytes());
        assert_eq!(address[OFFSETOF_PATH], 0);
        assert_eq!(&address[OFFSETOF_PATH + 1..], b"proot-4242-netlink-0");
        assert!(socket.peer.is_some());
        assert_eq!(os.bound, vec![address]);
    }

    #[test]
    fn only_the_users_datagrams_are_read() {
        let mut os = FakeOs::default();
        let mut socket = NetlinkSocket::new();
        let mut count = 0;
        open_netlink_peer(&mut os, &mut socket, &mut count).unwrap();

        os.sent.push_back((1234, b"not ours".to_vec()));
        os.sent.push_back((1000, b"ours".to_vec()));
        let mut buffer = [0u8; 16];
        let length = read_netlink_peer(&mut os, &socket, &mut buffer).expect("a datagram");
        assert_eq!(length, 4);
        assert_eq!(&buffer[..4], b"ours");
    }

    #[test]
    fn only_a_real_netns_socket_is_noted() {
        // A tracee that believes it owns a network namespace: only its
        // real sockets are its own.
        let mut real = NetlinkSocket::new();
        assert!(is_netns_netlink_socket(true, Some(&real)));
        assert!(!is_netns_netlink_socket(false, Some(&real)));
        assert!(!is_netns_netlink_socket(true, None));

        let fake = NetlinkSocket {
            fake: true,
            ..NetlinkSocket::new()
        };
        assert!(!is_netns_netlink_socket(true, Some(&fake)));

        // The reply is noted only for a real socket with an ack pending.
        assert!(!note_netns_netlink_reply(Some(&real)));
        assert!(!note_netns_netlink_reply(None));
        real.ack_pending = true;
        assert!(note_netns_netlink_reply(Some(&real)));
        let fake = NetlinkSocket {
            fake: true,
            ack_pending: true,
            ..NetlinkSocket::new()
        };
        assert!(!note_netns_netlink_reply(Some(&fake)));
    }
}
