//! The `--shm-helper` sub-program of proot (`sysvipc_shm_helper_main()` in
//! `extension/sysvipc/sysvipc_shm.c`): the process the sysvipc extension
//! launches to back shared-memory objects with memfd/ashmem descriptors.
//!
//! It speaks the C's protocol: requests are read from stdin and answers
//! written to stdout, both in the C `struct SysVIpcShmHelperRequest` layout;
//! a descriptor is handed to a client that connects to the unix socket whose
//! path is written to stdout at startup (108 bytes, a `sockaddr_un.sun_path`).

use std::io::{Read, Write};
use std::os::fd::RawFd;

use sysvipc_rs::shm::{HelperAction, HelperRequest, HelperRequestOp, helper_action};

/// `SYSVIPC_SHMHELPER_SOCKET_LEN`: the bytes of the socket path.
pub const SOCKET_LEN: usize = sysvipc_rs::shm::SHMHELPER_SOCKET_LEN;

/// The C's `enum SysVIpcShmHelperRequestOp` value of an op (its order in the
/// C enum, `SHMHELPER_DISTRIBUTE` being 0).
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "the sysvipc extension's parent side sends requests; it is not wired yet"
    )
)]
fn op_number(op: HelperRequestOp) -> i32 {
    match op {
        HelperRequestOp::Distribute => 0,
        HelperRequestOp::Alloc => 1,
        HelperRequestOp::Free => 2,
        HelperRequestOp::LibandroidShmget => 3,
        HelperRequestOp::LibandroidShmat => 4,
        HelperRequestOp::LibandroidShmdt => 5,
        HelperRequestOp::LibandroidShmctlRmid => 6,
        HelperRequestOp::LibandroidShmctlStat => 7,
    }
}

/// The op of a C enum value, `None` past the last one.
fn op_from_number(number: i32) -> Option<HelperRequestOp> {
    Some(match number {
        0 => HelperRequestOp::Distribute,
        1 => HelperRequestOp::Alloc,
        2 => HelperRequestOp::Free,
        3 => HelperRequestOp::LibandroidShmget,
        4 => HelperRequestOp::LibandroidShmat,
        5 => HelperRequestOp::LibandroidShmdt,
        6 => HelperRequestOp::LibandroidShmctlRmid,
        7 => HelperRequestOp::LibandroidShmctlStat,
        _ => return None,
    })
}

/// `sizeof(struct SysVIpcShmHelperRequest)`: an int op, an int fd, a
/// `size_t` and a `word_t`, padded by the C compiler.
pub const REQUEST_SIZE: usize = 16 + std::mem::size_of::<usize>();

/// The request as the C struct's bytes (native endianness, the C compiler's
/// padding after the two ints).
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "the sysvipc extension's parent side sends requests; it is not wired yet"
    )
)]
pub fn encode_request(request: &HelperRequest) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(REQUEST_SIZE);
    bytes.extend_from_slice(&op_number(request.op).to_ne_bytes());
    bytes.extend_from_slice(&request.fd.to_ne_bytes());
    bytes.extend_from_slice(&request.size.to_ne_bytes());
    bytes.extend_from_slice(&request.key.to_ne_bytes());
    debug_assert_eq!(bytes.len(), REQUEST_SIZE);
    bytes
}

/// The request a C struct's bytes hold, `None` for a bad op or a short read.
pub fn decode_request(bytes: &[u8]) -> Option<HelperRequest> {
    if bytes.len() != REQUEST_SIZE {
        return None;
    }
    let op = op_from_number(i32::from_ne_bytes(bytes[0..4].try_into().ok()?))?;
    let fd = i32::from_ne_bytes(bytes[4..8].try_into().ok()?);
    let size = usize::from_ne_bytes(bytes[8..8 + std::mem::size_of::<usize>()].try_into().ok()?);
    let key_at = 8 + std::mem::size_of::<usize>();
    let key = u64::from_ne_bytes(bytes[key_at..key_at + 8].try_into().ok()?);
    Some(HelperRequest { op, fd, size, key })
}

/// The answer the C writes after an allocation: the descriptor, or -errno.
pub fn encode_fd(fd: i32) -> [u8; 4] {
    fd.to_ne_bytes()
}

/// `sysvipc_shm_do_allocate(size, shmid)`: a memfd of `size` bytes, else
/// (on Android) an ashmem descriptor; -errno when neither works.
pub fn do_allocate(size: usize, shmid: i32) -> i32 {
    let name = format!("sysvshm_0x{shmid:X}");
    if let Ok(name) = std::ffi::CString::new(name) {
        // SAFETY: memfd_create takes a NUL-terminated name and flags.
        let fd = unsafe { libc::syscall(libc::SYS_memfd_create, name.as_ptr(), 0) } as i32;
        if fd >= 0 {
            // SAFETY: ftruncate on our own descriptor.
            if unsafe { libc::ftruncate(fd, size as libc::off_t) } == 0 {
                return fd;
            }
            // SAFETY: closing our descriptor.
            unsafe { libc::close(fd) };
        }
    }
    // The Android fallback: /dev/ashmem.
    let path = c"/dev/ashmem";
    // SAFETY: open takes a NUL-terminated path.
    let fd = unsafe { libc::open(path.as_ptr(), libc::O_RDWR) };
    if fd < 0 {
        return -libc::ENOSPC;
    }
    #[cfg(any(target_os = "android", target_os = "linux"))]
    {
        // ASHMEM_SET_NAME _IOW('a', 1, char[ASHMEM_NAME_LEN]) and
        // ASHMEM_SET_SIZE _IOW('a', 3, size_t).
        const ASHMEM_SET_NAME: libc::c_ulong = 0x4100_7701;
        const ASHMEM_SET_SIZE: libc::c_ulong = 0x4008_7703;
        let mut name_buffer = [0u8; 256];
        let name = format!("sysvshm_0x{shmid:X}");
        let length = name.len().min(name_buffer.len() - 1);
        name_buffer[..length].copy_from_slice(&name.as_bytes()[..length]);
        // SAFETY: ioctl on our descriptor with the ashmem request numbers.
        let named = unsafe { libc::ioctl(fd, ASHMEM_SET_NAME, name_buffer.as_ptr()) };
        // SAFETY: as above.
        let sized = unsafe { libc::ioctl(fd, ASHMEM_SET_SIZE, size) };
        if named < 0 || sized < 0 {
            // SAFETY: closing our descriptor.
            unsafe { libc::close(fd) };
            return -libc::ENOSPC;
        }
    }
    fd
}

/// Hands `fd` to the next client that connects to `socket` (`SHMHELPER_DISTRIBUTE`).
fn distribute(socket: RawFd, fd: i32) {
    // SAFETY: accept on our own listening socket.
    let client = unsafe { libc::accept(socket, std::ptr::null_mut(), std::ptr::null_mut()) };
    if client < 0 {
        return;
    }
    let mut nothing: u8 = b'!';
    let mut nothing_ptr = libc::iovec {
        iov_base: &mut nothing as *mut u8 as *mut libc::c_void,
        iov_len: 1,
    };
    // SAFETY: CMSG_SPACE is a constant expression of the descriptor size.
    let mut ancillary = [0u8; 64];
    // SAFETY: a zeroed msghdr is the C's designated initializer's base.
    let mut header: libc::msghdr = unsafe { std::mem::zeroed() };
    header.msg_iov = &mut nothing_ptr;
    header.msg_iovlen = 1;
    header.msg_control = ancillary.as_mut_ptr() as *mut libc::c_void;
    header.msg_controllen = ancillary.len();
    // SAFETY: the header holds our buffer, and CMSG_FIRSTHDR returns a
    // pointer into it (room for one descriptor was given).
    let cmsg = unsafe { libc::CMSG_FIRSTHDR(&header) };
    if cmsg.is_null() {
        // SAFETY: closing our descriptor.
        unsafe { libc::close(client) };
        return;
    }
    // SAFETY: cmsg points into `ancillary`, whose length covers one int.
    unsafe {
        (*cmsg).cmsg_level = libc::SOL_SOCKET;
        (*cmsg).cmsg_type = libc::SCM_RIGHTS;
        (*cmsg).cmsg_len = libc::CMSG_LEN(4) as _;
        (libc::CMSG_DATA(cmsg) as *mut i32).write_unaligned(fd);
        header.msg_controllen = (*cmsg).cmsg_len;
        libc::sendmsg(client, &header, 0);
        libc::close(client);
    }
}

/// The helper's loop over requests: reads one request from `input`, answers
/// on `output`, hands descriptors over `socket`. Returns the exit status.
pub fn serve(input: &mut dyn Read, output: &mut dyn Write, socket: RawFd) -> i32 {
    let mut buffer = [0u8; REQUEST_SIZE];
    loop {
        match input.read(&mut buffer) {
            Ok(0) => return 0,
            Ok(n) if n == REQUEST_SIZE => {}
            Ok(_) => {
                eprintln!("proot-shm-helper: Incomplete request");
                return 0;
            }
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => {
                eprintln!("proot-shm-helper: read");
                return 0;
            }
        }
        let Some(request) = decode_request(&buffer) else {
            eprintln!("proot-shm-helper: Bad request");
            continue;
        };
        match helper_action(&request) {
            HelperAction::Allocate { size, shmid } => {
                let fd = do_allocate(size, shmid);
                let _ = output.write_all(&encode_fd(fd));
            }
            HelperAction::Free { fd } => {
                // SAFETY: the parent asked for this descriptor to be closed.
                unsafe { libc::close(fd) };
            }
            HelperAction::Distribute { fd } => distribute(socket, fd),
            // The libandroid-shmem calls are not built in this app (the C's
            // WITH_LIBANDROID_SHMEM is off), so the parent never sends them.
            _ => eprintln!("proot-shm-helper: Bad request"),
        }
    }
}

/// `sysvipc_shm_helper_main()`: bind the socket, tell the parent its path,
/// then serve.
pub fn main() -> std::process::ExitCode {
    // SAFETY: socket(2) creates a descriptor we own.
    let socket = unsafe { libc::socket(libc::AF_UNIX, libc::SOCK_SEQPACKET, 0) };
    if socket < 0 {
        eprintln!("proot-shm-helper: socket");
        return std::process::ExitCode::from(1);
    }
    let mut address: libc::sockaddr_un = unsafe { std::mem::zeroed() };
    address.sun_family = libc::AF_UNIX as libc::sa_family_t;
    let mut path = String::new();
    let mut bound = false;
    for _ in 0..65 {
        path = unique_socket_path();
        if path.len() >= SOCKET_LEN {
            eprintln!("proot-shm-helper: Temporary path too long");
            return std::process::ExitCode::from(1);
        }
        for (slot, byte) in address.sun_path.iter_mut().zip(path.bytes()) {
            *slot = byte as libc::c_char;
        }
        // SAFETY: the address is our own, family and path set.
        let status = unsafe {
            libc::bind(
                socket,
                &address as *const libc::sockaddr_un as *const libc::sockaddr,
                std::mem::size_of::<libc::sockaddr_un>() as libc::socklen_t,
            )
        };
        if status == 0 {
            bound = true;
            break;
        }
        for slot in address.sun_path.iter_mut() {
            *slot = 0;
        }
    }
    if !bound {
        eprintln!("proot-shm-helper: bind");
        return std::process::ExitCode::from(1);
    }
    // SAFETY: listen on our own socket.
    if unsafe { libc::listen(socket, 1) } < 0 {
        eprintln!("proot-shm-helper: listen");
        // SAFETY: our own socket and path.
        unsafe { libc::unlink(c_path(&path).as_ptr()) };
        return std::process::ExitCode::SUCCESS;
    }

    // The parent reads the path (108 bytes) from our stdout.
    let mut socket_path = [0u8; SOCKET_LEN];
    let bytes = path.as_bytes();
    socket_path[..bytes.len()].copy_from_slice(bytes);
    let mut stdout = std::io::stdout();
    if stdout.write_all(&socket_path).is_err() || stdout.flush().is_err() {
        return std::process::ExitCode::from(1);
    }

    let mut stdin = std::io::stdin();
    let status = serve(&mut stdin, &mut stdout, socket);

    // SAFETY: our own socket and path.
    unsafe {
        libc::unlink(c_path(&path).as_ptr());
        libc::close(socket);
    }
    std::process::ExitCode::from(status as u8)
}

/// A path in the temporary directory with a random suffix, like the C's
/// `create_temp_name(NULL, "prootshm")` + `mktemp()`.
fn unique_socket_path() -> String {
    use std::hash::{BuildHasher, Hasher};
    let random = std::collections::hash_map::RandomState::new()
        .build_hasher()
        .finish();
    let temp = std::env::temp_dir();
    format!(
        "{}/prootshm-{}-{:06X}",
        temp.display(),
        std::process::id(),
        random & 0xff_ffff
    )
}

/// A string as the C string open/unlink take.
// INFALLIBLE: the path is a temporary dir plus hex digits, never a NUL.
fn c_path(path: &str) -> std::ffi::CString {
    std::ffi::CString::new(path).expect("a path without NUL")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(op: HelperRequestOp, fd: i32, size: usize, key: u64) -> HelperRequest {
        HelperRequest { op, fd, size, key }
    }

    #[test]
    fn a_request_round_trips_through_the_c_layout() {
        let original = request(HelperRequestOp::Alloc, 7, 4096, 0x1122_3344_5566_7788);
        let bytes = encode_request(&original);
        assert_eq!(bytes.len(), REQUEST_SIZE);
        assert_eq!(decode_request(&bytes), Some(original));
    }

    #[test]
    fn an_unknown_op_is_refused() {
        let mut bytes = encode_request(&request(HelperRequestOp::Free, 0, 0, 0));
        bytes[0..4].copy_from_slice(&99i32.to_ne_bytes());
        assert_eq!(decode_request(&bytes), None);
        assert_eq!(decode_request(&bytes[..4]), None);
    }

    #[test]
    fn an_allocation_answers_a_memfd_of_the_size() {
        let mut input = Vec::new();
        input.extend_from_slice(&encode_request(&request(
            HelperRequestOp::Alloc,
            5,
            8192,
            0,
        )));
        let mut output = Vec::new();
        assert_eq!(serve(&mut input.as_slice(), &mut output, -1), 0);
        assert_eq!(output.len(), 4);
        let fd = i32::from_ne_bytes(output[..4].try_into().unwrap());
        assert!(fd >= 0);
        // The descriptor is a memfd of the requested size.
        // SAFETY: fstat writes into our own struct.
        let mut stats: libc::stat = unsafe { std::mem::zeroed() };
        // SAFETY: as above, on our descriptor.
        assert_eq!(unsafe { libc::fstat(fd, &mut stats) }, 0);
        assert_eq!(stats.st_size, 8192);
        // SAFETY: closing our descriptor.
        unsafe { libc::close(fd) };
    }

    #[test]
    fn a_free_request_closes_without_an_answer() {
        // SAFETY: a pipe of our own.
        let (read, write) = unsafe {
            let mut fds = [0i32; 2];
            assert_eq!(libc::pipe(fds.as_mut_ptr()), 0);
            (fds[0], fds[1])
        };
        let mut input = Vec::new();
        input.extend_from_slice(&encode_request(&request(
            HelperRequestOp::Free,
            write,
            0,
            0,
        )));
        let mut output = Vec::new();
        assert_eq!(serve(&mut input.as_slice(), &mut output, -1), 0);
        assert!(output.is_empty());
        // The write end was closed: reading it gives end of file.
        let mut byte = [0u8; 1];
        // SAFETY: our own descriptor.
        assert_eq!(unsafe { libc::read(read, byte.as_mut_ptr().cast(), 1) }, 0);
        // SAFETY: closing our descriptor.
        unsafe { libc::close(read) };
    }
}
