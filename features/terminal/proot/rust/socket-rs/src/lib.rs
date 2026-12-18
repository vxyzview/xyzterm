//! Port of `syscall/socket.c`: the translation of the pathname of a struct
//! `sockaddr_un` for Unix domain sockets.
//!
//! Ported: `read_sockaddr_un()`, `push_sockaddr_un()`, the socket aliases
//! (`is_socket_alias_intact()`, `remove_socket_alias()`,
//! `get_socket_alias_length()`, `get_socket_alias()`, `expand_socket_alias()`),
//! `get_final_component()`, `get_directory()`, `shorten_socket_path()`,
//! `remove_shorter_host_path()`, `discard_pending_bind()`,
//! `prepare_long_bind()`, `rename_noreplace()`, `finish_socket_bind()`,
//! `translate_socketcall_enter()`, `translate_send_address()`,
//! `translate_msg_name()`, `translate_sendmsg_enter()`,
//! `translate_sendmmsg_enter()` and `translate_sendmmsg_exit()`.
//!
//! The C reads and writes the tracee memory (tracee/mem.c) and takes talloc
//! contexts; here that is the [`Memory`] trait (the real one belongs to the
//! ptrace side, `mem-rs`), and the aliases, the renamed sockets and the
//! pending bind belong to the [`SocketTranslator`] (the C statics and
//! `tracee->pending_bind`) so that a caller owns them explicitly.

use std::collections::VecDeque;

use path_rs::port::PATH_MAX;

/// The offset of `sun_path` in a struct `sockaddr_un`, the same on all the
/// architectures: `offsetof(struct sockaddr_un, sun_path)`.
pub const OFFSETOF_PATH: usize = 2;
/// `sizeof(sockaddr_un.sun_path)`.
pub const SIZEOF_PATH: usize = 108;
/// `sizeof(struct sockaddr_un)`.
pub const SIZEOF_SOCKADDR_UN: usize = OFFSETOF_PATH + SIZEOF_PATH;
/// `AF_UNIX`.
pub const AF_UNIX: u16 = 1;
/// `SYS_SENDTO`: the sendto(2) call number of socketcall(2) (`linux/net.h`).
pub const SYS_SENDTO: u64 = 11;
/// `SYS_SENDMSG`: the sendmsg(2) call number of socketcall(2).
pub const SYS_SENDMSG: u64 = 16;
/// `SYS_SENDMMSG`: the sendmmsg(2) call number of socketcall(2).
pub const SYS_SENDMMSG: u64 = 20;
/// `SYS_SOCKET`: the socket(2) call number of socketcall(2) (`linux/net.h`).
pub const SYS_SOCKET: u64 = 1;
/// `SYS_ACCEPT`: the accept(2) call number of socketcall(2).
pub const SYS_ACCEPT: u64 = 5;
/// `SYS_GETSOCKNAME`: the getsockname(2) call number of socketcall(2).
pub const SYS_GETSOCKNAME: u64 = 6;
/// `SYS_GETPEERNAME`: the getpeername(2) call number of socketcall(2).
pub const SYS_GETPEERNAME: u64 = 7;
/// `SYS_RECV`: the recv(2) call number of socketcall(2).
pub const SYS_RECV: u64 = 10;
/// `SYS_RECVFROM`: the recvfrom(2) call number of socketcall(2).
pub const SYS_RECVFROM: u64 = 12;
/// `SYS_RECVMSG`: the recvmsg(2) call number of socketcall(2).
pub const SYS_RECVMSG: u64 = 17;
/// `SYS_ACCEPT4`: the accept4(2) call number of socketcall(2).
pub const SYS_ACCEPT4: u64 = 18;
/// `SYS_RECVMMSG`: the recvmmsg(2) call number of socketcall(2).
pub const SYS_RECVMMSG: u64 = 19;
/// The C `UIO_MAXIOV`.
pub const UIO_MAXIOV: usize = 1024;

/// The memory of the tracee, and the few host calls the C does directly.
/// The tracee-side implementation lives with the ptrace code (`mem-rs`);
/// the tests below use an in-memory one.
pub trait Memory {
    fn read(&mut self, address: u64, buffer: &mut [u8]) -> Result<(), i32>;
    fn write(&mut self, address: u64, buffer: &[u8]) -> Result<(), i32>;
    /// Allocate `size` bytes in the tracee, returning their address, or 0
    /// on failure (the C `alloc_mem()`).
    fn alloc(&mut self, size: usize) -> u64;
    /// `translate_path()`: the host path of `user_path`, in the tracee's
    /// guest namespace. Errors are `-errno`.
    fn translate_path(&mut self, user_path: &str, deref_final: bool) -> Result<String, i32>;
    /// `detranslate_path(tracee, path, NULL)`: `Ok(false)` when the path
    /// can't be detranslated (the C returns -EPERM), the guest path otherwise.
    fn detranslate_path(&mut self, path: &str) -> Result<Option<String>, i32>;
    /// `insort_binding3(tracee, tracee->ctx, host_path, guest_path)`:
    /// `false` when it failed (the C returns NULL, -ENOMEM).
    fn insort_binding3(&mut self, host_path: &str, guest_path: &str) -> bool;
}

/// A symbolic link PRoot made in its temporary directory to a host path too
/// long to fit the `sun_path` array, see [`SocketTranslator::shorten_socket_path`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SocketAlias {
    /// `"<temporary directory>/proot-XXXXXX"`.
    pub path: String,
    /// The host path it leads to.
    pub target: String,
}

/// A socket renamed to its final path once bound under a temporary name,
/// see [`SocketTranslator::prepare_long_bind`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SocketName {
    /// What the kernel was given, through an alias.
    pub address: String,
    /// The host path of the socket.
    pub path: String,
}

/// A bind(2) prepared by [`SocketTranslator::prepare_long_bind`], from its
/// enter stage to its exit stage (`tracee->pending_bind`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingBind {
    /// The host path where the kernel makes the socket.
    pub temporary: String,
    /// Where the socket is renamed to, when it is made in its directory,
    /// given through the alias as `address`.
    pub final_path: String,
    pub address: String,
    pub alias: SocketAlias,
    /// Otherwise, the guest path bound to `shorter`.
    pub guest: String,
    pub shorter: String,
}

/// The state of `syscall/socket.c`: the aliases and renamed sockets made so
/// far (most recent first) and the pending bind, if any.
#[derive(Default)]
pub struct SocketTranslator {
    aliases: VecDeque<SocketAlias>,
    names: VecDeque<SocketName>,
    pending_bind: Option<PendingBind>,
    /// The number of the next `XXXXXX` of a new alias, to make each unique
    /// without `mktemp(3)`.
    alias_count: u64,
    /// The number of the next `.proot-XXXXXX` of a temporary socket name.
    temporary_count: u64,
    /// `tracee->recv_name_sizes`: the sizes of the name buffers of the
    /// messages being received, noted at the enter stage for the exit one.
    recv_name_sizes: Option<Vec<u32>>,
}

/// The result of the `translate_*` functions: the C's 0, 1 and -errno.
pub type Translated = Result<bool, i32>;

impl SocketTranslator {
    pub fn new() -> SocketTranslator {
        SocketTranslator::default()
    }

    /// The pending bind, if a bind(2) was prepared and not finished yet.
    pub fn pending_bind(&self) -> Option<&PendingBind> {
        self.pending_bind.as_ref()
    }

    /// `TALLOC_FREE(tracee->recv_name_sizes)`: forget the name sizes noted
    /// for the exit stage, when the call answered the receive itself.
    pub fn discard_recv_name_sizes(&mut self) {
        self.recv_name_sizes = None;
    }

    /// Drop the pending bind, as `TALLOC_FREE(tracee->pending_bind)` does.
    pub fn discard_pending_bind(&mut self) {
        self.pending_bind = None;
    }

    /// The aliases made so far, the most recent first.
    pub fn aliases(&self) -> impl Iterator<Item = &SocketAlias> {
        self.aliases.iter()
    }

    /// The renamed sockets, the most recent first.
    pub fn names(&self) -> impl Iterator<Item = &SocketName> {
        self.names.iter()
    }

    /// The length of the path of the aliases.
    pub fn socket_alias_length(&self, temp_directory: &str) -> usize {
        temp_directory.len() + "/proot-XXXXXX".len()
    }

    /// Whether the alias still leads to its target: anyone may have removed
    /// it, as the guest cleaning its "/tmp" up when it is PRoot's temporary
    /// directory.
    pub fn is_socket_alias_intact(&self, alias: &SocketAlias) -> bool {
        std::fs::read_link(&alias.path)
            .is_ok_and(|target| target.as_os_str() == alias.target.as_str())
    }

    /// Remove the alias, unless it was replaced with another file.
    pub fn remove_socket_alias(&self, alias: &SocketAlias) {
        if self.is_socket_alias_intact(alias) && std::fs::remove_file(&alias.path).is_err() {
            // The C warns; there is no logger in this crate.
        }
    }

    /// An alias of the host path `target`, made unless there is one already.
    fn get_socket_alias(&mut self, target: &str, temp_directory: &str) -> Result<SocketAlias, i32> {
        // Only the most recent alias of `target` is worth a try.
        if let Some(alias) = self
            .aliases
            .iter()
            .find(|alias| alias.target == target && self.is_socket_alias_intact(alias))
        {
            return Ok(alias.clone());
        }

        // Like mkstemp(3), but for a symbolic link: try a name until one is
        // free.
        for _ in 0..100 {
            self.alias_count += 1;
            let path = format!("{temp_directory}/proot-{:06}", self.alias_count % 1_000_000);
            match std::os::unix::fs::symlink(target, &path) {
                Ok(()) => {
                    let alias = SocketAlias {
                        path,
                        target: target.to_string(),
                    };
                    self.aliases.push_front(alias.clone());
                    return Ok(alias);
                }
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(-error.raw_os_error().unwrap_or(5)),
            }
        }
        Err(-17) // -EEXIST
    }

    /// Replace in `path` the alias it starts with, if any, with the host path
    /// this latter leads to, or with the host path of the socket bound there
    /// under a temporary name, if it was renamed since.
    pub fn expand_socket_alias(&self, path: &mut String) -> Result<(), i32> {
        // The socket was renamed, not the directory of the alias.
        if let Some(name) = self.names.iter().find(|name| name.address == *path) {
            *path = name.path.clone();
            return Ok(());
        }

        for alias in &self.aliases {
            let length = alias.path.len();
            let rest = path.get(length..);
            let matches = path.starts_with(&alias.path)
                && matches!(
                    rest.and_then(|rest| rest.as_bytes().first()),
                    None | Some(b'/')
                );
            if !matches {
                continue;
            }
            let expanded = format!("{}{}", alias.target, &path[length..]);
            if expanded.len() >= PATH_MAX {
                return Err(-36); // -ENAMETOOLONG
            }
            *path = expanded;
            return Ok(());
        }

        Ok(())
    }

    /// Replace the host `path`, too long to fit the `sun_path` array along
    /// with a terminating null byte, with a shorter one that leads to the same
    /// place. Returns `Ok(false)` if `path` was left as is because it can't be
    /// shortened.
    pub fn shorten_socket_path(
        &mut self,
        path: &mut String,
        follow_final: bool,
        temp_directory: &str,
    ) -> Result<bool, i32> {
        let alias_length = self.socket_alias_length(temp_directory);
        let final_offset = get_final_component(path);

        if final_offset > 0
            && alias_length + 1 + path[final_offset..].len() < SIZEOF_PATH
            && !path[final_offset..].contains('\0')
        {
            let directory = get_directory(path, final_offset)?;
            let alias = self.get_socket_alias(&directory, temp_directory)?;

            let mut shortened = String::with_capacity(alias.path.len() + path.len());
            shortened.push_str(&alias.path);
            shortened.push('/');
            shortened.push_str(&path[final_offset..]);
            *path = shortened;
            return Ok(true);
        }

        if !follow_final || alias_length >= SIZEOF_PATH {
            return Ok(false);
        }

        let alias = self.get_socket_alias(path, temp_directory)?;
        *path = alias.path;
        Ok(true)
    }

    /// Remove the socket that lies at the shorter host `path`, if any.
    pub fn remove_shorter_host_path(&self, path: &str) {
        use std::os::unix::fs::FileTypeExt;
        if let Ok(metadata) = std::fs::symlink_metadata(path)
            && metadata.file_type().is_socket()
        {
            let _ = std::fs::remove_file(path);
        }
    }

    /// Discard the socket the kernel made at `pending.temporary`, if any, as
    /// the bind(2) wasn't finished.
    fn discard_pending(&self, pending: &PendingBind) {
        use std::os::unix::fs::FileTypeExt;
        if let Ok(metadata) = std::fs::symlink_metadata(&pending.temporary)
            && metadata.file_type().is_socket()
        {
            let _ = std::fs::remove_file(&pending.temporary);
        }
    }

    /// Prepare the bind(2) of a socket to the host `path`, whose final
    /// component is too long for an alias of its directory. `path` is replaced
    /// with the path given to the kernel.
    pub fn prepare_long_bind<M: Memory>(
        &mut self,
        memory: &mut M,
        path: &mut String,
        temp_directory: &str,
    ) -> Result<(), i32> {
        let alias_length = self.socket_alias_length(temp_directory);
        let final_offset = get_final_component(path);

        // Like the kernel, don't make a socket over an existing file, which
        // the renaming or the binding would replace. A final "/" asks for a
        // directory, the kernel never makes one.
        let mut temporary = path.clone();
        while temporary.len() > 1 && temporary.ends_with('/') {
            temporary.pop();
        }
        if std::fs::symlink_metadata(&temporary).is_ok() {
            return Err(-98); // -EADDRINUSE
        }
        if temporary.len() != path.len() {
            return Err(-2); // -ENOENT
        }

        let pending;
        if final_offset > 0 && alias_length + 1 + ".proot-XXXXXX".len() < SIZEOF_PATH {
            let directory = get_directory(path, final_offset)?;
            let alias = self.get_socket_alias(&directory, temp_directory)?;

            // A name nothing has in this directory.
            self.temporary_count += 1;
            let temporary = format!(
                "{}.proot-{:06}",
                &path[..final_offset],
                self.temporary_count % 1_000_000
            );
            if temporary.len() >= PATH_MAX {
                return Err(-36); // -ENAMETOOLONG
            }

            let address = format!("{}/{}", alias.path, &temporary[final_offset..]);
            pending = PendingBind {
                temporary: temporary.clone(),
                final_path: path.clone(),
                address,
                alias,
                guest: String::new(),
                shorter: String::new(),
            };
        } else {
            let shorter = path_temp_rs::create_temp_name("proot");
            let mut shorter = shorter;
            // Leave room for the terminating null byte.
            if shorter.len() >= SIZEOF_PATH {
                return Err(-22); // -EINVAL
            }
            // mktemp(): the XXXXXX is filled when the file is made, the name
            // must not already name something.
            if std::fs::symlink_metadata(&shorter).is_ok() {
                shorter.push_str(".0");
            }

            // Ensure the guest path of this new binding is canonicalized.
            let guest = memory.detranslate_path(path).map_err(|_| -22)?; // -EINVAL
            let Some(guest) = guest else {
                return Err(-22); // -EINVAL
            };

            pending = PendingBind {
                temporary: shorter.clone(),
                final_path: String::new(),
                address: String::new(),
                alias: SocketAlias {
                    path: String::new(),
                    target: String::new(),
                },
                guest,
                shorter: shorter.clone(),
            };
            *path = shorter;
        }

        self.pending_bind = Some(pending);
        Ok(())
    }

    /// Finish the bind(2) made, now that the kernel returned `result`, see
    /// [`SocketTranslator::prepare_long_bind`]. Returns the result to report.
    pub fn finish_socket_bind<M: Memory>(&mut self, memory: &mut M, result: i32) -> i32 {
        let Some(pending) = self.pending_bind.take() else {
            return result;
        };

        if result < 0 {
            self.discard_pending(&pending);
            return result;
        }

        if !pending.guest.is_empty() {
            if !memory.insort_binding3(&pending.shorter, &pending.guest) {
                self.discard_pending(&pending);
                return -12; // -ENOMEM
            }
            // The socket is kept with the binding: no discard of `shorter`.
            return result;
        }

        // The kernel reports the temporary name from now on.
        let name = SocketName {
            address: pending.address.clone(),
            path: pending.final_path.clone(),
        };

        // The kernel would have refused to make the socket there, though this
        // socket stays bound to its temporary name.
        match rename_noreplace(&pending.temporary, &pending.final_path) {
            Ok(()) => {
                self.names.push_front(name);
                result
            }
            Err(status) => {
                self.discard_pending(&pending);
                if status == -17 { -98 } else { status } // -EEXIST → -EADDRINUSE
            }
        }
    }

    /// Translate the pathname of the struct `sockaddr_un` stored in the tracee
    /// memory at `address`, for bind(2) if `is_bind`, otherwise for connect(2),
    /// in `size` bytes. The new address is returned.
    pub fn translate_socketcall_enter<M: Memory>(
        &mut self,
        memory: &mut M,
        address: u64,
        size: usize,
        is_bind: bool,
        temp_directory: &str,
    ) -> Result<Option<u64>, i32> {
        // A previous bind(2) wasn't finished, its exit stage was skipped since
        // an error occurred at its enter stage.
        self.pending_bind = None;

        if address == 0 {
            return Ok(None);
        }

        let Some((sockaddr, user_path)) = read_sockaddr_un(memory, address, size)? else {
            return Ok(None);
        };

        let host_path = memory.translate_path(&user_path, true)?;

        // sun_path doesn't have to be null-terminated. The kernel reports the
        // address of a socket bound to a path that fills it as longer than
        // struct sockaddr_un, which the exit stage leaves as is: the guest
        // would get this host path. So it's given through an alias too, when
        // one can be made, otherwise as is.
        let mut host_path = host_path;
        if host_path.len() == SIZEOF_PATH && is_bind {
            let _ = self.shorten_socket_path(&mut host_path, false, temp_directory);
        } else if host_path.len() > SIZEOF_PATH {
            let shortened = self.shorten_socket_path(&mut host_path, !is_bind, temp_directory)?;
            if !shortened && !is_bind {
                return Err(-22); // -EINVAL
            }
        }

        // Only bind(2) gets there, when the final component is too long for an
        // alias of its directory: the kernel would make the socket at the
        // alias itself, not where it leads.
        if host_path.len() > SIZEOF_PATH {
            self.prepare_long_bind(memory, &mut host_path, temp_directory)?;
        }

        let address = push_sockaddr_un(memory, sockaddr, &host_path)?;
        Ok(Some(address))
    }

    /// Translate the pathname of the struct `sockaddr_un` at `address` (`size`
    /// bytes long), the destination of a message sent by sendto(2),
    /// sendmsg(2) or sendmmsg(2). It is translated like the address connect(2)
    /// is given, except when nothing exists at this absolute path in the guest
    /// namespace: the address is left as is then. Addresses the kernel
    /// reports, like the source of a datagram given by recvfrom(2), name host
    /// paths: a reply sent to one of them has to reach it.
    pub fn translate_send_address<M: Memory>(
        &mut self,
        memory: &mut M,
        address: u64,
        size: usize,
        temp_directory: &str,
    ) -> Result<Option<u64>, i32> {
        if address == 0 {
            return Ok(None);
        }

        let Some((sockaddr, user_path)) = read_sockaddr_un(memory, address, size)? else {
            return Ok(None);
        };

        let mut status = memory.translate_path(&user_path, true);

        // Only an absolute path can be a host path the kernel reported:
        // bind(2) gives it the absolute host path of the sockets the tracees
        // bind, possibly through an alias. A relative path is always resolved
        // against the guest working directory, the kernel tells whether
        // something exists there.
        if let Ok(host_path) = &status
            && user_path.starts_with('/')
        {
            match std::fs::symlink_metadata(host_path) {
                Err(error)
                    if matches!(
                        error.raw_os_error(),
                        Some(code) if code == 2 || code == 20 // -ENOENT, -ENOTDIR
                    ) =>
                {
                    status = Err(-error.raw_os_error().unwrap_or(2));
                }
                _ => {}
            }
        }

        let mut host_path = match status {
            Ok(host_path) => host_path,
            Err(code) => {
                if (code == -2 || code == -20) && user_path.starts_with('/') {
                    return Ok(None);
                }
                return Err(code);
            }
        };

        // sun_path doesn't have to be null-terminated.
        if host_path.len() > SIZEOF_PATH {
            let shortened = self.shorten_socket_path(&mut host_path, true, temp_directory)?;
            if !shortened {
                return Err(-36); // -ENAMETOOLONG
            }
        }

        let address = push_sockaddr_un(memory, sockaddr, &host_path)?;
        Ok(Some(address))
    }

    /// Detranslate the pathname of the struct sockaddr_un stored in the
    /// tracee memory at `sock_addr`, with the size at `size_addr` (a 32-bit
    /// int) and at most `max_size` bytes of address: see `read_sockaddr_un()`.
    /// Returns the C's status: 0 when nothing was done, -errno on error.
    pub fn translate_socketcall_exit<M: Memory>(
        &mut self,
        memory: &mut M,
        sock_addr: u64,
        size_addr: u64,
        max_size: u64,
    ) -> i32 {
        if sock_addr == 0 {
            return 0;
        }

        let mut size_bytes = [0u8; 4];
        if let Err(code) = memory.read(size_addr, &mut size_bytes) {
            return code;
        }
        let mut size = i32::from_ne_bytes(size_bytes);

        let max_size = max_size.min(SIZEOF_SOCKADDR_UN as u64) as usize;

        // Nothing to do if the sockaddr has an unexpected size.
        if size <= OFFSETOF_PATH as i32 || size as u64 > max_size as u64 {
            return 0;
        }

        // Nothing to do if it's not a named Unix domain socket: the path of
        // an abstract one starts with a null byte.
        let Ok(Some((mut sockaddr, mut path))) = read_sockaddr_un(memory, sock_addr, size as usize)
        else {
            return 0;
        };
        let _ = &mut size;

        // The socket was bound through an alias, see shorten_socket_path().
        // The address is left as is when it can't be expressed in the guest
        // namespace: it names a host path, as the address of a socket a
        // process of the host bound where the guest can't go. A message sent
        // there still reaches it, see translate_send_address().
        if self.expand_socket_alias(&mut path).is_err() {
            return 0;
        }

        let Ok(Some(path)) = memory.detranslate_path(&path) else {
            return 0;
        };

        // Be careful: sun_path doesn't have to be null-terminated.
        size = (OFFSETOF_PATH + path.len() + 1) as i32;
        let mut is_truncated = false;
        if size < 0 || size as u64 > max_size as u64 {
            size = max_size as i32;
            is_truncated = true;
        }
        let bytes = path.as_bytes();
        let length = bytes.len().min(SIZEOF_PATH);
        sockaddr[OFFSETOF_PATH..OFFSETOF_PATH + length].copy_from_slice(&bytes[..length]);

        // Overwrite the sockaddr and socklen parameters.
        if let Err(code) = memory.write(sock_addr, &sockaddr[..size as usize]) {
            return code;
        }

        // If sockaddr is truncated (because the buffer provided is too small),
        // addrlen will return a value greater than was supplied to the call.
        // See man 2 accept.
        if is_truncated {
            size = max_size as i32 + 1;
        }

        if let Err(code) = memory.write(size_addr, &size.to_ne_bytes()) {
            return code;
        }

        0
    }

    /// Port of `prepare_recvfrom_exit()`: note the size of the source name
    /// buffer of the message `fd` is about to receive through recvfrom(2), at
    /// `address`, whose size is at `size_address`, so that the exit stage can
    /// translate it. Returns whether the exit stage has to translate it.
    ///
    /// `may_be_unix_socket` is the C's `may_be_unix_socket(tracee, fd)`: the
    /// host knows whether the descriptor may be a Unix domain socket.
    pub fn prepare_recvfrom_exit<M: Memory>(
        &mut self,
        memory: &mut M,
        fd: i32,
        address: u64,
        size_address: u64,
        may_be_unix_socket: impl FnOnce(i32) -> bool,
    ) -> bool {
        self.recv_name_sizes = None;

        if address == 0 || size_address == 0 || !may_be_unix_socket(fd) {
            return false;
        }

        // Let the kernel report a bad address.
        let mut size = [0u8; 4];
        if memory.read(size_address, &mut size).is_err() {
            return false;
        }

        self.recv_name_sizes = Some(vec![u32::from_ne_bytes(size)]);
        true
    }

    /// Port of `prepare_recvmsg_exit()`: the same for recvmsg(2), whose struct
    /// msghdr is at `address` in the tracee memory: its name buffer size is
    /// noted when the message has a name.
    pub fn prepare_recvmsg_exit<M: Memory>(
        &mut self,
        memory: &mut M,
        fd: i32,
        address: u64,
        word_size: usize,
        may_be_unix_socket: impl FnOnce(i32) -> bool,
    ) -> bool {
        self.recv_name_sizes = None;

        if address == 0 {
            return false;
        }

        // Let the kernel report a bad address.
        let mut msghdr = vec![0u8; 7 * word_size];
        if memory.read(address, &mut msghdr).is_err() {
            return false;
        }

        if get_word(word_size, &msghdr) == 0 || !may_be_unix_socket(fd) {
            return false;
        }

        let size = u32::from_ne_bytes(
            msghdr[word_size..word_size + 4]
                .try_into()
                .expect("four bytes"),
        );
        self.recv_name_sizes = Some(vec![size]);
        true
    }

    /// Port of `prepare_recvmmsg_exit()`: the same for recvmmsg(2), whose
    /// vector of `vlen` struct mmsghdr is at `address`: a name size is noted
    /// for each message that has a name.
    pub fn prepare_recvmmsg_exit<M: Memory>(
        &mut self,
        memory: &mut M,
        fd: i32,
        address: u64,
        vlen: u64,
        word_size: usize,
        may_be_unix_socket: impl FnOnce(i32) -> bool,
    ) -> bool {
        self.recv_name_sizes = None;

        if address == 0 || vlen == 0 {
            return false;
        }

        // The kernel doesn't receive more messages at once.
        let count = (vlen as usize).min(UIO_MAXIOV);
        let size = 8 * word_size;

        // Let the kernel report a bad address.
        let mut vector = vec![0u8; count * size];
        if memory.read(address, &mut vector).is_err() {
            return false;
        }

        let mut named = false;
        let mut sizes = Vec::with_capacity(count);
        for message in vector.chunks_exact(size) {
            if get_word(word_size, message) != 0 {
                named = true;
            }
            sizes.push(u32::from_ne_bytes(
                message[word_size..word_size + 4]
                    .try_into()
                    .expect("four bytes"),
            ));
        }

        if !named || !may_be_unix_socket(fd) {
            return false;
        }

        self.recv_name_sizes = Some(sizes);
        true
    }

    /// Port of the `PR_accept`/`PR_accept4`/`PR_getsockname`/
    /// `PR_getpeername` cases of `translate_syscall_exit()`: translate the
    /// source address the kernel wrote for the socket `fd`, through
    /// [`SocketTranslator::translate_socketcall_exit`]. Nothing is done when
    /// no address was asked for (accept(2) with a NULL address) or when the
    /// kernel reported an error. `sock_addr` is the address buffer,
    /// `size_addr` the address of its size, `max_size` the size' argument
    /// the enter stage registered.
    ///
    /// Returns the C's behaviour: whether the caller has to leave the
    /// syscall result untouched (`Ok(true)`, the C's `goto end`) or to update
    /// it with the returned status (`Ok(false)` with 0, or `Err` with
    /// -errno, the C's `break`).
    pub fn translate_socketcall_exit_address<M: Memory>(
        &mut self,
        memory: &mut M,
        sock_addr: u64,
        size_addr: u64,
        max_size: u64,
        result: i32,
    ) -> Result<bool, i32> {
        if sock_addr == 0 {
            return Ok(true);
        }
        if result < 0 {
            return Ok(true);
        }

        let status = self.translate_socketcall_exit(memory, sock_addr, size_addr, max_size);
        if status < 0 {
            return Err(status);
        }
        Ok(true)
    }

    /// Port of `translate_socketcall_send_enter()`: translate the destination
    /// of a sendto(2), sendmsg(2) or sendmmsg(2) made through socketcall(2),
    /// whose arguments are at `args_addr` (`*address` in the C). Returns the
    /// C's status: 0 when nothing was done, 1 when the arguments were pushed
    /// and `args_addr` updated (the caller then has to give it to the
    /// socketcall, and keep the pushed arguments with
    /// `keep_pushed_args()`), -errno on error.
    pub fn translate_socketcall_send_enter<M: Memory>(
        &mut self,
        memory: &mut M,
        call: u64,
        args_addr: &mut u64,
        word_size: usize,
        temp_directory: &str,
    ) -> i32 {
        let nb_args = match call {
            SYS_SENDTO => 6,
            SYS_SENDMSG => 3,
            SYS_SENDMMSG => 4,
            _ => return 0,
        };

        // Let the kernel report a bad address.
        let mut args = vec![0u8; nb_args * word_size];
        if memory.read(*args_addr, &mut args).is_err() {
            return 0;
        }

        match call {
            SYS_SENDTO => {
                // int sendto(int, const void *, size_t, int,
                //            const struct sockaddr *, socklen_t)
                let value1 = get_word(word_size, &args[4 * word_size..]);
                let size = get_word(word_size, &args[5 * word_size..]) as i32;
                let address = match self.translate_send_address(
                    memory,
                    value1,
                    size as usize,
                    temp_directory,
                ) {
                    Ok(None) => return 0,
                    Ok(Some(address)) => address,
                    Err(code) => return code,
                };
                set_word(word_size, &mut args[4 * word_size..], address);
                set_word(
                    word_size,
                    &mut args[5 * word_size..],
                    SIZEOF_SOCKADDR_UN as u64,
                );
            }
            SYS_SENDMSG => {
                // ssize_t sendmsg(int, const struct msghdr *, int)
                let value1 = get_word(word_size, &args[word_size..]);
                let address =
                    match self.translate_sendmsg_enter(memory, value1, word_size, temp_directory) {
                        Ok(None) => return 0,
                        Ok(Some(address)) => address,
                        Err(code) => return code,
                    };
                set_word(word_size, &mut args[word_size..], address);
            }
            SYS_SENDMMSG => {
                // int sendmmsg(int, struct mmsghdr *, unsigned int, int)
                let value1 = get_word(word_size, &args[word_size..]);
                let value2 = get_word(word_size, &args[2 * word_size..]) as u32;
                match self.translate_sendmmsg_enter(
                    memory,
                    value1,
                    value2 as usize,
                    word_size,
                    temp_directory,
                ) {
                    Ok((None, _)) => return 0,
                    Ok((Some(address), count)) => {
                        set_word(word_size, &mut args[word_size..], address);
                        set_word(
                            word_size,
                            &mut args[2 * word_size..],
                            u64::from(count as u32),
                        );
                    }
                    Err(code) => return code,
                }
            }
            _ => unreachable!("the call was checked above"),
        }

        // push_data(tracee, args, nb_args * word_size, address)
        let pushed = memory.alloc(args.len());
        if pushed == 0 {
            return -14; // -EFAULT
        }
        if let Err(code) = memory.write(pushed, &args) {
            return code;
        }
        *args_addr = pushed;

        1
    }

    /// Port of `peek_socketcall_args()`: read the first `nb_args` arguments
    /// of the socketcall(2) at `args_addr`, words of the guest ABI, into
    /// `args`. Returns the C's status: 0, or -errno.
    pub fn peek_socketcall_args<M: Memory>(
        memory: &mut M,
        args_addr: u64,
        args: &mut [u64],
        word_size: usize,
    ) -> i32 {
        for (index, arg) in args.iter_mut().enumerate() {
            let mut word = [0u8; 8];
            if let Err(code) = memory.read(
                args_addr + (index * word_size) as u64,
                &mut word[..word_size],
            ) {
                return code;
            }
            *arg = get_word(word_size, &word);
        }

        0
    }

    /// Port of `push_socketcall_args()`: make the socketcall(2) use the
    /// `args` pushed in a newly allocated memory instead of the array its
    /// caller passed, which stays as it is. Returns the C's status: 0, or
    /// -errno.
    pub fn push_socketcall_args<M: Memory>(
        memory: &mut M,
        args: &[u64],
        word_size: usize,
        arg2: &mut u64,
    ) -> i32 {
        let address = memory.alloc(args.len() * word_size);
        if address == 0 {
            return -14; // -EFAULT
        }

        for (index, arg) in args.iter().enumerate() {
            let word = if word_size == 4 {
                (*arg as u32).to_ne_bytes().to_vec()
            } else {
                arg.to_ne_bytes().to_vec()
            };
            if let Err(code) = memory.write(address + (index * word_size) as u64, &word) {
                return code;
            }
        }

        // poke_reg(tracee, SYSARG_2, address)
        *arg2 = address;
        0
    }

    /// Port of `translate_recvfrom_exit()`: translate the source of the
    /// message received through recvfrom(2) now that the kernel returned
    /// `result`, so that the guest can reply to it (see
    /// [`SocketTranslator::translate_send_address`]).
    pub fn translate_recvfrom_exit<M: Memory>(
        &mut self,
        memory: &mut M,
        address: u64,
        size_address: u64,
        result: i32,
    ) {
        let Some(sizes) = self.recv_name_sizes.take() else {
            return;
        };

        self.translate_recvfrom_exit_with_sizes(memory, address, size_address, result, &sizes);
    }

    /// The body of [`SocketTranslator::translate_recvfrom_exit`], with the
    /// name sizes noted at the enter stage (`tracee->recv_name_sizes`).
    pub fn translate_recvfrom_exit_with_sizes<M: Memory>(
        &mut self,
        memory: &mut M,
        address: u64,
        size_address: u64,
        result: i32,
        sizes: &[u32],
    ) {
        if result >= 0 {
            let _ = self.translate_socketcall_exit(
                memory,
                address,
                size_address,
                u64::from(sizes.first().copied().unwrap_or(0)),
            );
        }
    }

    /// Port of `translate_recvmsg_exit()`: the same for recvmsg(2), whose
    /// struct msghdr is at `address`.
    pub fn translate_recvmsg_exit<M: Memory>(
        &mut self,
        memory: &mut M,
        address: u64,
        word_size: usize,
        result: i32,
    ) {
        let Some(sizes) = self.recv_name_sizes.take() else {
            return;
        };

        self.translate_recvmsg_exit_with_sizes(memory, address, word_size, result, &sizes);
    }

    /// The body of [`SocketTranslator::translate_recvmsg_exit`], with the
    /// name sizes noted at the enter stage.
    pub fn translate_recvmsg_exit_with_sizes<M: Memory>(
        &mut self,
        memory: &mut M,
        address: u64,
        word_size: usize,
        result: i32,
        sizes: &[u32],
    ) {
        if result >= 0 {
            let mut name = [0u8; 8];
            if memory.read(address, &mut name[..word_size]).is_err() {
                return;
            }
            let name = get_word(word_size, &name);
            if name != 0 {
                let _ = self.translate_socketcall_exit(
                    memory,
                    name,
                    address + word_size as u64,
                    u64::from(sizes.first().copied().unwrap_or(0)),
                );
            }
        }
    }

    /// Port of `translate_recvmmsg_exit()`: the same for recvmmsg(2), which
    /// received `result` messages, see
    /// [`SocketTranslator::prepare_recvmmsg_exit`].
    pub fn translate_recvmmsg_exit<M: Memory>(
        &mut self,
        memory: &mut M,
        address: u64,
        result: i32,
        word_size: usize,
    ) {
        let Some(sizes) = self.recv_name_sizes.take() else {
            return;
        };

        self.translate_recvmmsg_exit_with_sizes(memory, address, result, word_size, &sizes);
    }

    /// The body of [`SocketTranslator::translate_recvmmsg_exit`], with the
    /// name sizes noted at the enter stage.
    pub fn translate_recvmmsg_exit_with_sizes<M: Memory>(
        &mut self,
        memory: &mut M,
        address: u64,
        result: i32,
        word_size: usize,
        sizes: &[u32],
    ) {
        let size = 8 * word_size;

        for index in 0..result.max(0) as usize {
            if index >= sizes.len() {
                break;
            }
            let message = address + (index * size) as u64;

            let mut name = [0u8; 8];
            if memory.read(message, &mut name[..word_size]).is_err() {
                break;
            }
            let name = get_word(word_size, &name);

            if name != 0 {
                let _ = self.translate_socketcall_exit(
                    memory,
                    name,
                    message + word_size as u64,
                    u64::from(sizes[index]),
                );
            }
        }
    }

    /// Translate the destination of the struct msghdr whose copy is at
    /// `msghdr`, see [`SocketTranslator::translate_send_address`].
    fn translate_msg_name<M: Memory>(
        &mut self,
        memory: &mut M,
        msghdr: &mut [u8],
        word_size: usize,
        temp_directory: &str,
    ) -> Translated {
        let name = get_word(memory_word_size(word_size), msghdr);
        let mut namelen = i32::from_ne_bytes(
            msghdr[word_size..word_size + 4]
                .try_into()
                .expect("four bytes"),
        );

        let Some(name) =
            self.translate_send_address(memory, name, namelen as usize, temp_directory)?
        else {
            return Ok(false);
        };

        namelen = SIZEOF_SOCKADDR_UN as i32;
        set_word(word_size, msghdr, name);
        msghdr[word_size..word_size + 4].copy_from_slice(&namelen.to_ne_bytes());

        Ok(true)
    }

    /// Translate the destination of the struct msghdr stored in the tracee
    /// memory at `address`. The tracee might use its structure again, so it is
    /// left untouched: the address of an updated copy is returned instead.
    pub fn translate_sendmsg_enter<M: Memory>(
        &mut self,
        memory: &mut M,
        address: u64,
        word_size: usize,
        temp_directory: &str,
    ) -> Result<Option<u64>, i32> {
        let size = 7 * word_size;
        if address == 0 {
            return Ok(None);
        }

        let mut msghdr = vec![0u8; size];
        // Let the kernel report a bad address.
        if memory.read(address, &mut msghdr).is_err() {
            return Ok(None);
        }

        if !self.translate_msg_name(memory, &mut msghdr, word_size, temp_directory)? {
            return Ok(None);
        }

        push_data(memory, &msghdr).map(Some)
    }

    /// Translate the destination of each of the `vlen` struct mmsghdr stored in
    /// the tracee memory at `address`. As with `translate_sendmsg_enter`, the
    /// address of an updated copy of this vector is returned when a
    /// destination is translated. Like the kernel, only the messages that
    /// precede the first one that can't be sent are sent: the returned count is
    /// lowered to their number, or the error is returned if there's none.
    pub fn translate_sendmmsg_enter<M: Memory>(
        &mut self,
        memory: &mut M,
        address: u64,
        vlen: usize,
        word_size: usize,
        temp_directory: &str,
    ) -> Result<(Option<u64>, usize), i32> {
        let size = 8 * word_size;
        if address == 0 || vlen == 0 {
            return Ok((None, vlen));
        }

        // The kernel doesn't send more messages at once.
        let count = vlen.min(UIO_MAXIOV);

        let mut vector = vec![0u8; count * size];
        // Let the kernel report a bad address.
        if memory.read(address, &mut vector).is_err() {
            return Ok((None, vlen));
        }

        let mut translated = false;
        let mut index = 0;
        let mut status = Ok(());
        while index < count {
            match self.translate_msg_name(
                memory,
                &mut vector[index * size..(index + 1) * size],
                word_size,
                temp_directory,
            ) {
                Ok(done) => translated |= done,
                Err(code) => {
                    status = Err(code);
                    break;
                }
            }
            index += 1;
        }

        let count = match status {
            Err(code) if index == 0 => return Err(code),
            Err(_) => index,
            Ok(()) if !translated => return Ok((None, vlen)),
            Ok(()) => count,
        };

        if translated {
            let address = push_data(memory, &vector[..count * size])?;
            return Ok((Some(address), count));
        }
        Ok((None, count))
    }

    /// Report to the vector of struct mmsghdr at `address` the number of bytes
    /// the kernel sent for each of its first `count` messages, written in the
    /// copy of this vector at `copy`.
    pub fn translate_sendmmsg_exit<M: Memory>(
        &mut self,
        memory: &mut M,
        address: u64,
        copy: u64,
        count: usize,
        word_size: usize,
    ) -> Result<(), i32> {
        let offsetof_len = 7 * word_size;
        let size = 8 * word_size;
        let mut bytes = [0u8; 4];

        for index in 0..count {
            memory.read(copy + (index * size + offsetof_len) as u64, &mut bytes)?;
            let length = u32::from_ne_bytes(bytes);
            memory.write(
                address + (index * size + offsetof_len) as u64,
                &length.to_ne_bytes(),
            )?;
        }
        Ok(())
    }
}

/// The word size of an ABI, only used to read the words of the msghdr
/// structures: the C `sizeof_word()`.
fn memory_word_size(word_size: usize) -> usize {
    word_size
}

fn get_word(_word_size: usize, data: &[u8]) -> u64 {
    match _word_size {
        4 => u64::from(u32::from_ne_bytes(
            data[..4].try_into().expect("four bytes"),
        )),
        _ => u64::from_ne_bytes(data[..8].try_into().expect("eight bytes")),
    }
}

fn set_word(word_size: usize, data: &mut [u8], value: u64) {
    if word_size == 4 {
        data[..4].copy_from_slice(&(value as u32).to_ne_bytes());
    } else {
        data[..8].copy_from_slice(&value.to_ne_bytes());
    }
}

/// Port of `read_sockaddr_un()`: reads the struct `sockaddr_un` at `address`
/// (`size` bytes, at most `SIZEOF_SOCKADDR_UN`) and its pathname. `Ok(None)`
/// when it is not a named Unix domain socket.
fn read_sockaddr_un<M: Memory>(
    memory: &mut M,
    address: u64,
    size: usize,
) -> Result<Option<([u8; SIZEOF_SOCKADDR_UN], String)>, i32> {
    // Nothing to do if the sockaddr has an unexpected size.
    if size <= OFFSETOF_PATH || size > SIZEOF_SOCKADDR_UN {
        return Ok(None);
    }

    let mut sockaddr = [0u8; SIZEOF_SOCKADDR_UN];
    memory.read(address, &mut sockaddr[..size])?;

    let family = u16::from_ne_bytes([sockaddr[0], sockaddr[1]]);
    // Nothing to do if it's not a named Unix domain socket.
    if family != AF_UNIX || sockaddr[OFFSETOF_PATH] == 0 {
        return Ok(None);
    }

    // Be careful: sun_path doesn't have to be null-terminated.
    let sun_path = &sockaddr[OFFSETOF_PATH..];
    let length = sun_path
        .iter()
        .position(|&byte| byte == 0)
        .unwrap_or(SIZEOF_PATH);
    let path = String::from_utf8_lossy(&sun_path[..length]).into_owned();

    Ok(Some((sockaddr, path)))
}

/// Port of `push_sockaddr_un()`: pushes a copy of `sockaddr` whose pathname is
/// replaced with `host_path` to a newly allocated space in the tracee memory,
/// and returns its address.
fn push_sockaddr_un<M: Memory>(
    memory: &mut M,
    mut sockaddr: [u8; SIZEOF_SOCKADDR_UN],
    host_path: &str,
) -> Result<u64, i32> {
    let bytes = host_path.as_bytes();
    let length = bytes.len().min(SIZEOF_PATH);
    sockaddr[OFFSETOF_PATH..OFFSETOF_PATH + length].copy_from_slice(&bytes[..length]);

    // Push the updated sockaddr to a newly allocated space.
    let address = memory.alloc(SIZEOF_SOCKADDR_UN);
    if address == 0 {
        return Err(-14); // -EFAULT
    }
    memory.write(address, &sockaddr)?;
    Ok(address)
}

/// Port of `push_data()`: pushes `data` to a newly allocated space in the
/// tracee memory, and returns its address.
fn push_data<M: Memory>(memory: &mut M, data: &[u8]) -> Result<u64, i32> {
    let address = memory.alloc(data.len());
    if address == 0 {
        return Err(-14); // -EFAULT
    }
    memory.write(address, data)?;
    Ok(address)
}

/// Port of `get_final_component()`: the offset of the final component of
/// `path`, which goes along with its trailing "/", if any.
pub fn get_final_component(path: &str) -> usize {
    let bytes = path.as_bytes();
    let mut final_offset = bytes.len();
    while final_offset > 0 && bytes[final_offset - 1] == b'/' {
        final_offset -= 1;
    }
    while final_offset > 0 && bytes[final_offset - 1] != b'/' {
        final_offset -= 1;
    }
    final_offset
}

/// Port of `get_directory()`: the directory of `path`, whose final component
/// starts at `final_offset`.
pub fn get_directory(path: &str, final_offset: usize) -> Result<String, i32> {
    if final_offset == 0 {
        return Err(-22); // -EINVAL, the C asserts
    }
    // path[final - 1] is the "/" before the final component, the one of "/"
    // itself is kept.
    let end = if final_offset > 1 {
        final_offset - 1
    } else {
        1
    };
    Ok(path[..end].to_string())
}

/// Port of `rename_noreplace()`: renames `old` to `new`, unless something
/// exists at `new`: -EEXIST is returned then.
pub fn rename_noreplace(old: &str, new: &str) -> Result<(), i32> {
    // renameat2(2) isn't tried: it may not be allowed by the seccomp policy
    // of Android apps, and the C falls back anyway when it isn't supported.
    if std::fs::symlink_metadata(new).is_ok() {
        return Err(-17); // -EEXIST
    }
    std::fs::rename(old, new).map_err(|error| -error.raw_os_error().unwrap_or(5))
}

#[cfg(test)]
mod tests_support {
    use super::*;

    /// A memory with a flat address space, for the tests.
    #[derive(Default)]
    pub(super) struct FakeMemory {
        bytes: std::collections::BTreeMap<u64, u8>,
        next: u64,
        pub(super) paths: std::collections::BTreeMap<String, String>,
        bindings: Vec<(String, String)>,
        allocs: Vec<(u64, usize)>,
    }

    impl FakeMemory {
        pub(super) fn put(&mut self, data: &[u8]) -> u64 {
            // Address 0 is NULL in the C: the tracee memory never starts there.
            if self.next == 0 {
                self.next = 0x1000;
            }
            let address = self.next;
            for (index, byte) in data.iter().enumerate() {
                self.bytes.insert(address + index as u64, *byte);
            }
            self.next += data.len() as u64 + 8;
            self.allocs.push((address, data.len()));
            address
        }

        pub(super) fn get(&self, address: u64, size: usize) -> Vec<u8> {
            // An allocated range is readable, the rest of the address space
            // is not (the C would get -EFAULT).
            let allocated = self.allocs.iter().any(|(start, length)| {
                address >= *start && address + size as u64 <= start + *length as u64
            });
            assert!(
                allocated,
                "reading {size} bytes at {address:#x} outside an allocation"
            );
            (0..size as u64)
                .map(|index| *self.bytes.get(&(address + index)).unwrap_or(&0))
                .collect()
        }
    }

    impl Memory for FakeMemory {
        fn read(&mut self, address: u64, buffer: &mut [u8]) -> Result<(), i32> {
            buffer.copy_from_slice(&self.get(address, buffer.len()));
            Ok(())
        }
        fn write(&mut self, address: u64, buffer: &[u8]) -> Result<(), i32> {
            for (index, byte) in buffer.iter().enumerate() {
                self.bytes.insert(address + index as u64, *byte);
            }
            Ok(())
        }
        fn alloc(&mut self, size: usize) -> u64 {
            // Address 0 is NULL in the C: the tracee memory never starts there.
            if self.next == 0 {
                self.next = 0x1000;
            }
            let address = self.next;
            self.next += size as u64 + 8;
            self.allocs.push((address, size));
            address
        }
        fn translate_path(&mut self, user_path: &str, _deref_final: bool) -> Result<String, i32> {
            Ok(self
                .paths
                .get(user_path)
                .cloned()
                .unwrap_or_else(|| format!("/host{user_path}")))
        }
        fn detranslate_path(&mut self, path: &str) -> Result<Option<String>, i32> {
            Ok(path
                .strip_prefix("/host")
                .map(str::to_string)
                .or(Some(path.to_string())))
        }
        fn insort_binding3(&mut self, host_path: &str, guest_path: &str) -> bool {
            self.bindings
                .push((host_path.to_string(), guest_path.to_string()));
            true
        }
    }

    pub(super) fn sockaddr(path: &str) -> Vec<u8> {
        // The kernel's own layout: `size` is what the caller gives, it may be
        // shorter than the path (the C copies at most sizeof_path bytes).
        let mut bytes = vec![0u8; SIZEOF_SOCKADDR_UN];
        bytes[..2].copy_from_slice(&AF_UNIX.to_ne_bytes());
        let path = &path.as_bytes()[..path.len().min(SIZEOF_PATH)];
        bytes[OFFSETOF_PATH..OFFSETOF_PATH + path.len()].copy_from_slice(path);
        bytes
    }

    #[test]
    fn final_component_and_directory() {
        assert_eq!(get_final_component("/a/b/c"), 5);
        assert_eq!(get_final_component("/a/b/c//"), 5);
        assert_eq!(get_final_component("/"), 0);
        assert_eq!(get_directory("/a/b/c", 5), Ok("/a/b".to_string()));
        assert_eq!(get_directory("/c", 1), Ok("/".to_string()));
    }

    #[test]
    fn a_socket_path_is_translated() {
        let mut memory = FakeMemory::default();
        let address = memory.put(&sockaddr("/run/x.sock"));
        let mut translator = SocketTranslator::new();
        eprintln!("DBG test starts, address={address}");
        let new_address = translator
            .translate_socketcall_enter(&mut memory, address, SIZEOF_SOCKADDR_UN, true, "/tmp")
            .unwrap()
            .expect("a translated address");
        let bytes = memory.get(new_address, SIZEOF_SOCKADDR_UN);
        let path = &bytes[OFFSETOF_PATH..];
        let length = path
            .iter()
            .position(|&byte| byte == 0)
            .unwrap_or(path.len());
        assert_eq!(&path[..length], b"/host/run/x.sock");
    }

    #[test]
    fn an_unnamed_socket_is_not_translated() {
        let mut memory = FakeMemory::default();
        let mut bytes = sockaddr("");
        bytes[OFFSETOF_PATH] = 0;
        let address = memory.put(&bytes);
        let mut translator = SocketTranslator::new();
        assert_eq!(
            translator.translate_socketcall_enter(
                &mut memory,
                address,
                SIZEOF_SOCKADDR_UN,
                true,
                "/tmp"
            ),
            Ok(None)
        );
    }

    #[test]
    fn a_long_path_is_shortened_through_an_alias() {
        let mut memory = FakeMemory::default();
        // The guest path is short, the host path isn't: a rootfs prefix and
        // bindings make it longer than sun_path.
        let host = format!("/host/{}/x.sock", "d".repeat(140));
        memory.paths.insert("/s/x.sock".to_string(), host.clone());
        let address = memory.put(&sockaddr("/s/x.sock"));
        let mut translator = SocketTranslator::new();
        let temp_directory = std::env::temp_dir();
        let temp_directory = temp_directory.to_str().unwrap();
        let new_address = translator
            .translate_socketcall_enter(
                &mut memory,
                address,
                SIZEOF_SOCKADDR_UN,
                true,
                temp_directory,
            )
            .unwrap()
            .expect("a translated address");
        let bytes = memory.get(new_address, SIZEOF_SOCKADDR_UN);
        let path = &bytes[OFFSETOF_PATH..];
        let length = path
            .iter()
            .position(|&byte| byte == 0)
            .unwrap_or(path.len());
        let path = std::str::from_utf8(&path[..length]).unwrap();
        assert!(path.len() < SIZEOF_PATH, "{path}");
        // The alias leads to the directory of the socket, which fits.
        assert_eq!(translator.aliases().count(), 1);
        let alias = translator.aliases().next().unwrap();
        assert_eq!(alias.target, format!("/host/{}", "d".repeat(140)));
        assert_eq!(path, format!("{}/x.sock", alias.path));

        for alias in translator.aliases().cloned().collect::<Vec<_>>() {
            std::fs::remove_file(&alias.path).unwrap();
        }
    }

    #[test]
    fn a_pending_bind_is_renamed_at_exit() {
        let mut memory = FakeMemory::default();
        // The final component is too long for an alias of its directory.
        // The base is writable without privileges: the tests run as a
        // normal user on CI.
        let base = std::env::temp_dir().join("proot-socket-test-pending");
        let base = base.to_str().unwrap();
        let final_path = format!("{base}/{}/{}", "d".repeat(20), "s".repeat(100));
        // base does not exist, the prefix of the alias target does.
        std::fs::create_dir_all(format!("{base}/{}", "d".repeat(20))).unwrap();
        memory
            .paths
            .insert("/s/x.sock".to_string(), final_path.clone());
        let address = memory.put(&sockaddr("/s/x.sock"));
        let mut translator = SocketTranslator::new();
        let temp_directory = std::env::temp_dir();
        let temp_directory = temp_directory.to_str().unwrap();
        let new_address = translator
            .translate_socketcall_enter(
                &mut memory,
                address,
                SIZEOF_SOCKADDR_UN,
                true,
                temp_directory,
            )
            .unwrap()
            .expect("a translated address");

        // The kernel would have made the socket at the address: make it.
        let bytes = memory.get(new_address, SIZEOF_SOCKADDR_UN);
        let sun_path = &bytes[OFFSETOF_PATH..];
        let length = sun_path
            .iter()
            .position(|&byte| byte == 0)
            .unwrap_or(sun_path.len());
        let bound = std::str::from_utf8(&bytes[OFFSETOF_PATH..OFFSETOF_PATH + length]).unwrap();
        assert!(translator.pending_bind().is_some());
        // The kernel makes the socket at the address, through the alias: that
        // is the pending temporary path on the host.
        let pending = translator.pending_bind().cloned().unwrap();
        std::fs::write(&pending.temporary, b"").unwrap();

        let renamed = translator.finish_socket_bind(&mut memory, 0);
        assert_eq!(
            renamed,
            0,
            "pending={pending:?} temporary={:?}",
            std::fs::symlink_metadata(bound).ok()
        );
        assert!(translator.pending_bind().is_none());
        assert!(std::path::Path::new(&final_path).exists());
        assert_eq!(translator.names().count(), 1);

        // Expand the alias the kernel would give back: the address, renamed.
        let mut path = pending.address.clone();
        translator.expand_socket_alias(&mut path).unwrap();
        assert_eq!(path, final_path);

        std::fs::remove_file(&final_path).unwrap();
        std::fs::remove_dir_all(format!("{base}/{}", "d".repeat(20))).unwrap();
        std::fs::remove_dir(base).ok();
        for alias in translator.aliases().cloned().collect::<Vec<_>>() {
            std::fs::remove_file(&alias.path).unwrap();
        }
    }

    #[test]
    fn a_bind_over_an_existing_file_fails() {
        let mut memory = FakeMemory::default();
        // The final path exists: the kernel would refuse to make a socket
        // there, and the C refuses first with -EADDRINUSE.
        let existing = "/tmp/proot-socket-test-existing";
        std::fs::write(existing, b"").unwrap();
        let long = format!("{existing}/{}", "x".repeat(100));
        let _ = std::fs::create_dir_all(existing).ok();
        std::fs::remove_file(existing).unwrap();
        std::fs::create_dir_all(&long).ok();
        std::fs::remove_dir_all(&long).ok();
        std::fs::create_dir_all(existing).unwrap();
        let address = memory.put(&sockaddr(existing));
        let mut translator = SocketTranslator::new();
        let temp_directory = std::env::temp_dir();
        let temp_directory = temp_directory.to_str().unwrap();
        let result = translator.translate_socketcall_enter(
            &mut memory,
            address,
            SIZEOF_SOCKADDR_UN,
            true,
            temp_directory,
        );
        std::fs::remove_dir(existing).unwrap();
        // The path is short enough: it is not prepared, the kernel decides.
        assert_eq!(result, Ok(Some(result.unwrap().unwrap())));
        assert!(translator.pending_bind().is_none());
    }
}

#[cfg(test)]
mod send_tests {
    use super::*;
    use crate::tests_support::*;

    #[test]
    fn the_destination_of_a_sendto_is_translated() {
        let mut memory = FakeMemory::default();
        let word_size = 8;

        // The host path has to exist for an absolute guest path: give the
        // fake memory a binding of it to a directory that does.
        let destination = memory.put(&sockaddr("/destination"));
        memory
            .paths
            .insert("/destination".to_string(), "/tmp".to_string());
        let mut args = vec![0u8; 6 * word_size];
        args[4 * word_size..5 * word_size].copy_from_slice(&destination.to_ne_bytes());
        args[5 * word_size..5 * word_size + 8].copy_from_slice(&14u64.to_ne_bytes());
        let args_addr = memory.put(&args);

        let mut translator = SocketTranslator::new();
        let mut address = args_addr;
        assert_eq!(
            translator.translate_socketcall_send_enter(
                &mut memory,
                SYS_SENDTO,
                &mut address,
                word_size,
                "/tmp"
            ),
            1
        );
        assert_ne!(address, args_addr);

        let mut updated = vec![0u8; 6 * word_size];
        memory.read(address, &mut updated).unwrap();
        let new_destination =
            u64::from_ne_bytes(updated[4 * word_size..5 * word_size].try_into().unwrap());
        assert_ne!(new_destination, destination);
        assert_eq!(
            u64::from_ne_bytes(
                updated[5 * word_size..5 * word_size + 8]
                    .try_into()
                    .unwrap()
            ),
            SIZEOF_SOCKADDR_UN as u64
        );

        let mut path = vec![0u8; SIZEOF_SOCKADDR_UN];
        memory.read(new_destination, &mut path).unwrap();
        assert_eq!(&path[OFFSETOF_PATH..OFFSETOF_PATH + 4], b"/tmp");
    }

    #[test]
    fn a_socketcall_without_destination_is_not_translated() {
        let mut memory = FakeMemory::default();
        let word_size = 8;

        // sendmsg(2) whose msghdr has no name.
        let msghdr = memory.put(&vec![0u8; 7 * word_size]);
        let mut args = vec![0u8; 3 * word_size];
        args[word_size..2 * word_size].copy_from_slice(&msghdr.to_ne_bytes());
        let args_addr = memory.put(&args);

        let mut translator = SocketTranslator::new();
        let mut address = args_addr;
        assert_eq!(
            translator.translate_socketcall_send_enter(
                &mut memory,
                SYS_SENDMSG,
                &mut address,
                word_size,
                "/tmp"
            ),
            0
        );
        assert_eq!(address, args_addr);
    }

    #[test]
    fn another_socketcall_is_ignored() {
        let mut memory = FakeMemory::default();
        let mut translator = SocketTranslator::new();
        let mut address = 0x1000;
        // SYS_SOCKET is not a send.
        assert_eq!(
            translator.translate_socketcall_send_enter(&mut memory, 1, &mut address, 8, "/tmp"),
            0
        );
        assert_eq!(address, 0x1000);
    }
}

#[cfg(test)]
mod socketcall_tests {
    use super::*;
    use crate::tests_support::*;

    #[test]
    fn the_arguments_are_read_in_the_guest_word_size() {
        for word_size in [4usize, 8] {
            let mut memory = FakeMemory::default();
            let mut bytes = Vec::new();
            for value in [1u64, 2, 0xdead_beef] {
                if word_size == 4 {
                    bytes.extend_from_slice(&(value as u32).to_ne_bytes());
                } else {
                    bytes.extend_from_slice(&value.to_ne_bytes());
                }
            }
            let args_addr = memory.put(&bytes);

            let mut args = [0u64; 3];
            assert_eq!(
                SocketTranslator::peek_socketcall_args(
                    &mut memory,
                    args_addr,
                    &mut args,
                    word_size
                ),
                0
            );
            assert_eq!(args, [1, 2, 0xdead_beef]);
        }
    }

    #[test]
    fn the_arguments_are_pushed_back() {
        let mut memory = FakeMemory::default();
        let args = [7u64, 8, 9];
        let mut arg2 = 0;

        assert_eq!(
            SocketTranslator::push_socketcall_args(&mut memory, &args, 8, &mut arg2),
            0
        );
        assert_ne!(arg2, 0);

        let mut read = [0u64; 3];
        assert_eq!(
            SocketTranslator::peek_socketcall_args(&mut memory, arg2, &mut read, 8),
            0
        );
        assert_eq!(read, args);
        // The array the caller passed is untouched, its address moved instead.
        assert_eq!(arg2, 0x1000);
    }
}

#[cfg(test)]
mod exit_tests {
    use super::*;
    use crate::tests_support::*;

    #[test]
    fn the_bound_name_is_detranslated() {
        let mut memory = FakeMemory::default();
        let sock = sockaddr("/host/tmp/socket");
        let sock_addr = memory.put(&sock);
        let size_addr = memory.put(&(sock.len() as i32).to_ne_bytes());

        let mut translator = SocketTranslator::new();
        assert_eq!(
            translator.translate_socketcall_exit(
                &mut memory,
                sock_addr,
                size_addr,
                SIZEOF_SOCKADDR_UN as u64
            ),
            0
        );

        let written = memory.get(sock_addr, SIZEOF_SOCKADDR_UN);
        assert_eq!(&written[OFFSETOF_PATH..OFFSETOF_PATH + 10], b"/tmp/socke");
        let size = i32::from_ne_bytes(memory.get(size_addr, 4).try_into().unwrap());
        assert_eq!(size, (OFFSETOF_PATH + "/tmp/socket".len() + 1) as i32);
    }

    #[test]
    fn a_truncated_name_reports_the_needed_size() {
        let mut memory = FakeMemory::default();
        let sock = sockaddr("/abcdefghijklmnop");
        let sock_addr = memory.put(&sock);
        // The caller gave 10 bytes for the address: sun_path is cut there.
        let size_addr = memory.put(&10i32.to_ne_bytes());
        let max_size = 10u64;

        let mut translator = SocketTranslator::new();
        assert_eq!(
            translator.translate_socketcall_exit(&mut memory, sock_addr, size_addr, max_size),
            0
        );
        let size = i32::from_ne_bytes(memory.get(size_addr, 4).try_into().unwrap());
        // The name didn't fit the 10 bytes: the caller is told 11, one more
        // than the buffer it gave (see man 2 accept).
        assert_eq!(size, max_size as i32 + 1);
        let written = memory.get(sock_addr, max_size as usize);
        assert_eq!(&written[OFFSETOF_PATH..], b"/abcdefg");
    }

    #[test]
    fn an_abstract_name_is_left_alone() {
        let mut memory = FakeMemory::default();
        let mut sock = vec![0u8; SIZEOF_SOCKADDR_UN];
        sock[..2].copy_from_slice(&AF_UNIX.to_ne_bytes());
        sock[OFFSETOF_PATH] = 0;
        sock[OFFSETOF_PATH + 1] = b'x';
        let sock_addr = memory.put(&sock);
        let size_addr = memory.put(&(sock.len() as i32).to_ne_bytes());

        let mut translator = SocketTranslator::new();
        assert_eq!(
            translator.translate_socketcall_exit(
                &mut memory,
                sock_addr,
                size_addr,
                SIZEOF_SOCKADDR_UN as u64
            ),
            0
        );
        let size = i32::from_ne_bytes(memory.get(size_addr, 4).try_into().unwrap());
        assert_eq!(size, sock.len() as i32);
    }

    #[test]
    fn the_source_of_a_received_message_is_detranslated() {
        let mut memory = FakeMemory::default();
        // recvfrom(2) wrote the sender's address in the buffer.
        let sock = sockaddr("/host/tmp/sender");
        let sock_addr = memory.put(&sock);
        let size_addr = memory.put(&(SIZEOF_SOCKADDR_UN as u32).to_ne_bytes());

        let mut translator = SocketTranslator::new();
        assert!(translator.prepare_recvfrom_exit(&mut memory, 3, sock_addr, size_addr, |_| true));
        translator.translate_recvfrom_exit(&mut memory, sock_addr, size_addr, 12);

        let written = memory.get(sock_addr, SIZEOF_SOCKADDR_UN);
        assert_eq!(&written[OFFSETOF_PATH..OFFSETOF_PATH + 10], b"/tmp/sende");
    }

    #[test]
    fn a_receive_without_a_name_is_not_prepared() {
        let mut memory = FakeMemory::default();
        let size_addr = memory.put(&(SIZEOF_SOCKADDR_UN as u32).to_ne_bytes());

        let mut translator = SocketTranslator::new();
        // No address: nothing to translate.
        assert!(!translator.prepare_recvfrom_exit(&mut memory, 3, 0, size_addr, |_| true));
        // Not a Unix domain socket.
        let sock_addr = memory.put(&sockaddr("/host/tmp/sender"));
        assert!(!translator.prepare_recvfrom_exit(&mut memory, 3, sock_addr, size_addr, |_| false));
        // The exit stage has nothing noted: it does nothing.
        translator.translate_recvfrom_exit(&mut memory, sock_addr, size_addr, 12);
    }

    #[test]
    fn the_names_of_received_messages_are_detranslated() {
        let mut memory = FakeMemory::default();
        let word_size = 8;

        // Two struct mmsghdr: the first message has a name, the second none.
        let name1 = memory.put(&sockaddr("/host/tmp/one"));
        let name2 = memory.put(&sockaddr("/host/tmp/two"));
        let mut vector = vec![0u8; 2 * 8 * word_size];
        vector[..8].copy_from_slice(&name1.to_ne_bytes());
        vector[8..12].copy_from_slice(&(SIZEOF_SOCKADDR_UN as u32).to_ne_bytes());
        vector[8 * word_size..8 * word_size + 8].copy_from_slice(&name2.to_ne_bytes());
        vector[8 * word_size + 8..8 * word_size + 12]
            .copy_from_slice(&(SIZEOF_SOCKADDR_UN as u32).to_ne_bytes());
        let address = memory.put(&vector);

        let mut translator = SocketTranslator::new();
        assert!(
            translator.prepare_recvmmsg_exit(&mut memory, 3, address, 2, word_size, |_| { true })
        );
        translator.translate_recvmmsg_exit(&mut memory, address, 1, word_size);

        // Only the first message was received: only its name is translated.
        let written = memory.get(name1, SIZEOF_SOCKADDR_UN);
        assert_eq!(&written[OFFSETOF_PATH..OFFSETOF_PATH + 8], b"/tmp/one");
        let written = memory.get(name2, SIZEOF_SOCKADDR_UN);
        assert_eq!(&written[OFFSETOF_PATH..OFFSETOF_PATH + 8], b"/host/tm");
    }

    #[test]
    fn the_name_of_a_recvmsg_is_detranslated() {
        let mut memory = FakeMemory::default();
        let word_size = 8;

        let name = memory.put(&sockaddr("/host/tmp/msg"));
        let mut msghdr = vec![0u8; 7 * word_size];
        msghdr[..8].copy_from_slice(&name.to_ne_bytes());
        msghdr[8..12].copy_from_slice(&(SIZEOF_SOCKADDR_UN as u32).to_ne_bytes());
        let address = memory.put(&msghdr);

        let mut translator = SocketTranslator::new();
        assert!(translator.prepare_recvmsg_exit(&mut memory, 3, address, word_size, |_| true));
        translator.translate_recvmsg_exit(&mut memory, address, word_size, 1);

        let written = memory.get(name, SIZEOF_SOCKADDR_UN);
        assert_eq!(&written[OFFSETOF_PATH..OFFSETOF_PATH + 8], b"/tmp/msg");
    }

    #[test]
    fn the_address_of_an_accept_is_detranslated_at_exit() {
        let mut memory = FakeMemory::default();
        let name = memory.put(&sockaddr("/host/tmp/accepted"));
        let size = memory.put(&(SIZEOF_SOCKADDR_UN as u32).to_ne_bytes());

        let mut translator = SocketTranslator::new();
        // Nothing asked (a NULL address): the C's goto end.
        assert_eq!(
            translator.translate_socketcall_exit_address(
                &mut memory,
                0,
                size,
                SIZEOF_SOCKADDR_UN as u64,
                4
            ),
            Ok(true)
        );
        // A failed accept(2): nothing to translate.
        assert_eq!(
            translator.translate_socketcall_exit_address(
                &mut memory,
                name,
                size,
                SIZEOF_SOCKADDR_UN as u64,
                -11
            ),
            Ok(true)
        );
        // The kernel's address is host-side: it is detranslated.
        assert_eq!(
            translator.translate_socketcall_exit_address(
                &mut memory,
                name,
                size,
                SIZEOF_SOCKADDR_UN as u64,
                4
            ),
            Ok(true)
        );
        let written = memory.get(name, SIZEOF_SOCKADDR_UN);
        assert_eq!(
            &written[OFFSETOF_PATH..OFFSETOF_PATH + 13],
            b"/tmp/accepted"
        );
    }

    #[test]
    fn a_socketcall_exit_reads_its_arguments_from_the_vector() {
        let mut memory = FakeMemory::default();
        let name = memory.put(&sockaddr("/host/tmp/vec"));
        let mut args = vec![0u8; 6 * 8];
        args[..8].copy_from_slice(&3u64.to_ne_bytes()); // fd
        args[8..16].copy_from_slice(&name.to_ne_bytes());
        let size = memory.put(&(SIZEOF_SOCKADDR_UN as u32).to_ne_bytes());
        args[16..24].copy_from_slice(&size.to_ne_bytes());
        let args_addr = memory.put(&args);

        let mut translator = SocketTranslator::new();
        // What the C's SYS_ACCEPT case of the socketcall exit stage reads:
        // SYSARG_ADDR(2) and SYSARG_ADDR(3).
        let mut read = [0u8; 8];
        memory.read(args_addr + 8, &mut read).unwrap();
        let sock_addr = u64::from_ne_bytes(read);
        memory.read(args_addr + 16, &mut read).unwrap();
        let size_addr = u64::from_ne_bytes(read);
        // max_size is the enter stage's SYSARG_6, the 6th argument.
        assert_eq!(
            translator.translate_socketcall_exit_address(&mut memory, sock_addr, size_addr, 0, 4),
            Ok(true)
        );
        // A 0 maximum size leaves the address untouched: the kernel's host
        // path is what the tracee would read.
        let written = memory.get(name, SIZEOF_SOCKADDR_UN);
        assert_eq!(&written[OFFSETOF_PATH..OFFSETOF_PATH + 8], b"/host/tm");

        // With the size the kernel used, it is detranslated.
        assert_eq!(
            translator.translate_socketcall_exit_address(
                &mut memory,
                sock_addr,
                size_addr,
                SIZEOF_SOCKADDR_UN as u64,
                4
            ),
            Ok(true)
        );
        let written = memory.get(name, SIZEOF_SOCKADDR_UN);
        assert_eq!(&written[OFFSETOF_PATH..OFFSETOF_PATH + 8], b"/tmp/vec");
    }
}
