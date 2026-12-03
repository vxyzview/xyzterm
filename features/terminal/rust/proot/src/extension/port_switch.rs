//! Port of `extension/port_switch/port_switch.c`: move binds/connections to
//! privileged ports out of the range Android reserves.

#![allow(dead_code)]

use std::ffi::CStr;
use std::os::raw::{c_char, c_int, c_long};

use crate::compat::Word;
use crate::extension::{Event, Extension, FilteredSysnum, FILTER_SYSEXIT, FILTERED_SYSNUM_END};
use crate::mem::{read_data, write_data};
use crate::reg::{peek_reg, RegVersion, SYSARG_1, SYSARG_2, SYSARG_5};
use crate::sysnum::{get_sysnum, PR_bind, PR_connect, PR_recvfrom, PR_sendto, PR_socketcall};
use crate::tracee::Tracee;

const INET_ADDRSTRLEN: usize = 16;
const INET6_ADDRSTRLEN: usize = 46;

unsafe extern "C" {
    fn inet_ntop(af: c_int, src: *const libc::c_void, dst: *mut c_char, size: libc::socklen_t) -> *const c_char;
}

const PORT_THRESHOLD: u16 = 1024;
const PORT_ADDITION: u16 = 2000;
const SYS_BIND: c_int = 2;
const SYS_CONNECT: c_int = 3;
const SYS_SENDTO: c_int = 11;

/// The syscalls this extension filters.
pub static FILTERED_SYSNUMS: [FilteredSysnum; 6] = [
    FilteredSysnum { value: PR_bind, flags: FILTER_SYSEXIT },
    FilteredSysnum { value: PR_connect, flags: FILTER_SYSEXIT },
    FilteredSysnum { value: PR_socketcall, flags: FILTER_SYSEXIT },
    FilteredSysnum { value: PR_sendto, flags: FILTER_SYSEXIT },
    FilteredSysnum { value: PR_recvfrom, flags: FILTER_SYSEXIT },
    FILTERED_SYSNUM_END,
];

/// `is_localhost()`.
fn is_localhost(address: &libc::sockaddr_storage) -> bool {
    match address.ss_family as c_int {
        libc::AF_INET => {
            let address = unsafe { &*(address as *const libc::sockaddr_storage as *const libc::sockaddr_in) };
            let mut text = [0 as c_char; INET_ADDRSTRLEN];
            let result = unsafe {
                inet_ntop(
                    libc::AF_INET,
                    &address.sin_addr as *const _ as *const libc::c_void,
                    text.as_mut_ptr(),
                    text.len() as libc::socklen_t,
                )
            };
            if result.is_null() {
                return false;
            }
            unsafe { CStr::from_ptr(text.as_ptr()) }.to_bytes() == b"127.0.0.1"
        }
        libc::AF_INET6 => {
            let address = unsafe { &*(address as *const libc::sockaddr_storage as *const libc::sockaddr_in6) };
            let mut text = [0 as c_char; INET6_ADDRSTRLEN];
            let result = unsafe {
                inet_ntop(
                    libc::AF_INET6,
                    &address.sin6_addr as *const _ as *const libc::c_void,
                    text.as_mut_ptr(),
                    text.len() as libc::socklen_t,
                )
            };
            if result.is_null() {
                return false;
            }
            unsafe { CStr::from_ptr(text.as_ptr()) }.to_bytes() == b"::1"
        }
        _ => false,
    }
}

/// Write the modified address back to the tracee, following the C cases.
fn write_back(
    tracee: &mut Tracee,
    is_socketcall: bool,
    is_udp: bool,
    address: *const libc::c_void,
    socketcall_args: *mut [c_long; 6],
) {
    // The C code uses `sizeof(pointer)` here, not the size of the sockaddr.
    let size = std::mem::size_of::<*const libc::c_void>() as Word;
    unsafe {
        if is_socketcall {
            let args = &mut *socketcall_args;
            let target = if is_udp { args[4] } else { args[1] } as Word;
            let _ = write_data(tracee, target, address as *const u8, size);
            let _ = write_data(
                tracee,
                peek_reg(tracee, RegVersion::Current, SYSARG_2),
                socketcall_args as *const u8,
                size,
            );
        } else {
            let reg = if is_udp { SYSARG_5 } else { SYSARG_2 };
            let _ = write_data(
                tracee,
                peek_reg(tracee, RegVersion::Current, reg),
                address as *const u8,
                size,
            );
        }
    }
}

/// `mod_port()`.
unsafe fn mod_port(
    tracee: &mut Tracee,
    is_socketcall: bool,
    is_bind: bool,
    is_udp: bool,
    address: &mut libc::sockaddr_storage,
    socketcall_args: *mut [c_long; 6],
) {
    match address.ss_family as c_int {
        libc::AF_INET => {
            let address = &mut *(address as *mut libc::sockaddr_storage as *mut libc::sockaddr_in);
            let port = u16::from_be(address.sin_port);
            if port > 0 && port < PORT_THRESHOLD {
                if is_bind {
                    println!("\nATTENTION: A bind system call was requested on port: {}", port);
                    address.sin_port = (port + PORT_ADDITION).to_be();
                    println!(
                        "The port has been changed. If connecting from outside Termux, use: {}\n",
                        u16::from_be(address.sin_port)
                    );
                } else {
                    address.sin_port = (port + PORT_ADDITION).to_be();
                }
                write_back(
                    tracee,
                    is_socketcall,
                    is_udp,
                    address as *const libc::sockaddr_in as *const libc::c_void,
                    socketcall_args,
                );
            }
        }
        libc::AF_INET6 => {
            let address = &mut *(address as *mut libc::sockaddr_storage as *mut libc::sockaddr_in6);
            let port = u16::from_be(address.sin6_port);
            if port > 0 && port < PORT_THRESHOLD {
                if is_bind {
                    println!("\nATTENTION: A bind system call was requested on port: {}", port);
                    address.sin6_port = (port + PORT_ADDITION).to_be();
                    println!(
                        "The port has been changed. If connecting from outside Termux, use: {}\n",
                        u16::from_be(address.sin6_port)
                    );
                } else {
                    address.sin6_port = (port + PORT_ADDITION).to_be();
                }
                write_back(
                    tracee,
                    is_socketcall,
                    is_udp,
                    address as *const libc::sockaddr_in6 as *const libc::c_void,
                    socketcall_args,
                );
            }
        }
        _ => {}
    }
}

/// Read a `sockaddr_storage` from the tracee.
unsafe fn read_sockaddr(tracee: &Tracee, address: Word) -> Option<libc::sockaddr_storage> {
    let mut storage: libc::sockaddr_storage = std::mem::zeroed();
    let status = read_data(
        tracee,
        &mut storage as *mut libc::sockaddr_storage as *mut u8,
        address,
        std::mem::size_of::<libc::sockaddr_storage>() as Word,
    );
    if status < 0 {
        None
    } else {
        Some(storage)
    }
}

/// `port_switch_callback()`.
pub unsafe fn callback(extension: &mut Extension, event: &mut Event) -> c_int {
    match event {
        Event::Initialization(_) => {
            extension.filtered_sysnums = FILTERED_SYSNUMS.as_ptr();
            extension.nb_filtered_sysnums = FILTERED_SYSNUMS.len();
            0
        }
        Event::SyscallEnterEnd(_) => {
            let tracee = crate::extension::tracee(extension);
            match get_sysnum(tracee, RegVersion::Original) {
                PR_bind => {
                    if let Some(mut address) = read_sockaddr(
                        tracee,
                        peek_reg(tracee, RegVersion::Original, SYSARG_2),
                    ) {
                        mod_port(tracee, false, true, false, &mut address, std::ptr::null_mut());
                    }
                    0
                }
                PR_connect => {
                    if let Some(mut address) = read_sockaddr(
                        tracee,
                        peek_reg(tracee, RegVersion::Original, SYSARG_2),
                    ) {
                        if is_localhost(&address) {
                            mod_port(tracee, false, false, false, &mut address, std::ptr::null_mut());
                        }
                    }
                    0
                }
                PR_sendto => {
                    if peek_reg(tracee, RegVersion::Original, SYSARG_5) != 0 {
                        if let Some(mut address) = read_sockaddr(
                            tracee,
                            peek_reg(tracee, RegVersion::Original, SYSARG_5),
                        ) {
                            if is_localhost(&address) {
                                mod_port(tracee, false, false, true, &mut address, std::ptr::null_mut());
                            }
                        }
                    }
                    0
                }
                PR_socketcall => {
                    let call = peek_reg(tracee, RegVersion::Original, SYSARG_1) as c_int;
                    let mut args: [c_long; 6] = [0; 6];
                    let status = read_data(
                        tracee,
                        args.as_mut_ptr() as *mut u8,
                        peek_reg(tracee, RegVersion::Original, SYSARG_2),
                        std::mem::size_of::<[c_long; 6]>() as Word,
                    );
                    if status < 0 {
                        return 0;
                    }
                    match call {
                        SYS_BIND => {
                            if let Some(mut address) = read_sockaddr(tracee, args[1] as Word) {
                                mod_port(tracee, true, true, false, &mut address, &mut args);
                            }
                        }
                        SYS_CONNECT => {
                            if let Some(mut address) = read_sockaddr(tracee, args[1] as Word) {
                                if is_localhost(&address) {
                                    mod_port(tracee, true, false, false, &mut address, &mut args);
                                }
                            }
                        }
                        SYS_SENDTO => {
                            if args[4] != 0 {
                                if let Some(mut address) = read_sockaddr(tracee, args[4] as Word) {
                                    if is_localhost(&address) {
                                        mod_port(tracee, true, false, true, &mut address, &mut args);
                                    }
                                }
                            }
                        }
                        _ => {}
                    }
                    0
                }
                _ => 0,
            }
        }
        _ => 0,
    }
}
