//! Port of `extension/link2symlink/link2symlink.c`: turn `link(2)` calls into
//! symbolic links plus a small bookkeeping file per chain.

#![allow(
    dead_code,
    non_snake_case,
    non_upper_case_globals,
    static_mut_refs,
    clippy::too_many_arguments
)]

use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_int};
use std::os::unix::ffi::OsStrExt;
use std::ptr;

use crate::abi::{is_32on64_mode, sizeof_word};
use crate::compat::*;
use crate::extension::{
    tracee as tracee_of, Event, Extension, FilteredSysnum, ReadlinkProcFdState, FILTERED_SYSNUM_END,
    FILTER_SYSEXIT,
};
use crate::mem::{read_data, read_string, write_data};
use crate::path::canon::HostPathAccess;
use crate::path::{compare_paths, detranslate_path, Comparison};
use crate::reg::{
    peek_reg, poke_reg, Reg, RegVersion, SYSARG_1, SYSARG_2, SYSARG_3, SYSARG_4, SYSARG_5,
    SYSARG_RESULT,
};
use crate::syscall::syscall::read_path;
use crate::sysnum::*;
use crate::talloc::{self, Ctx};
use crate::tracee::Tracee;

const PREFIX: &[u8] = b".l2s.";
const DELETED_SUFFIX: &[u8] = b" (deleted)";
const FD_CACHE_SIZE: usize = 64;
const MAX_LINK_COUNT: i64 = 999_999_999;
// Host stat is our stand-in for the guest layout, as elsewhere in this port.
const SIZEOF_RELEVANT_STRUCT_STAT: usize = 72;
const DT_UNKNOWN: u8 = 0;
const DT_LNK: u8 = 10;
const RENAME_NOREPLACE: c_int = 1;
const RENAME_EXCHANGE: c_int = 2;

fn errno() -> i32 {
    unsafe { *crate::compat::errno_location() }
}

fn cstring(path: &[u8]) -> Option<CString> {
    CString::new(path).ok()
}

fn cstr_slice(slice: &[c_char; PATH_MAX]) -> Vec<u8> {
    let mut length = 0usize;
    while length < PATH_MAX && slice[length] != 0 {
        length += 1;
    }
    slice[..length].iter().map(|&byte| byte as u8).collect()
}

fn set_cstr(slice: &mut [c_char; PATH_MAX], value: &[u8]) -> bool {
    if value.len() >= PATH_MAX {
        return false;
    }
    for (index, &byte) in value.iter().enumerate() {
        slice[index] = byte as c_char;
    }
    slice[value.len()] = 0;
    true
}

fn basename(path: &[u8]) -> &[u8] {
    match path.iter().rposition(|&byte| byte == b'/') {
        Some(position) => &path[position + 1..],
        None => path,
    }
}

fn dirname(path: &[u8]) -> &[u8] {
    match path.iter().rposition(|&byte| byte == b'/') {
        Some(0) => &path[..1],
        Some(position) => &path[..position],
        None => b"",
    }
}

fn starts_with_path(path: &[u8], prefix: &[u8]) -> bool {
    path.len() >= prefix.len() && &path[..prefix.len()] == prefix
}

fn is_l2s_file(path: &[u8]) -> bool {
    starts_with_path(basename(path), PREFIX)
}

fn is_intermediate_of(link: &[u8], intermediate: &[u8]) -> bool {
    let link_name = basename(link);
    let final_name = basename(intermediate);
    starts_with_path(link_name, PREFIX)
        && starts_with_path(final_name, link_name)
        && final_name.get(link_name.len()) == Some(&b'.')
        && is_l2s_file(final_name)
}

fn get_link_count(path: &[u8]) -> i64 {
    let name = basename(path);
    if !starts_with_path(name, PREFIX) {
        return -libc::EINVAL as i64;
    }
    let dot = match name.iter().rposition(|&byte| byte == b'.') {
        Some(dot) => dot,
        None => return -libc::EINVAL as i64,
    };
    if dot < PREFIX.len() + 4 || dot + 1 >= name.len() {
        return -libc::EINVAL as i64;
    }
    let digits = &name[dot + 1..];
    if digits.len() < 4 || digits.len() > 9 || !digits.iter().all(|byte| byte.is_ascii_digit()) {
        return -libc::EINVAL as i64;
    }
    if digits.len() > 4 && digits[0] == b'0' {
        return -libc::EINVAL as i64;
    }
    let count: i64 = digits
        .iter()
        .fold(0i64, |value, &byte| value * 10 + (byte - b'0') as i64);
    if count <= 0 {
        return -libc::EINVAL as i64;
    }
    count
}

fn name_link_count(link: &[u8], count: i64) -> Vec<u8> {
    let dot = name_link_dot(link);
    let mut result = link[..dot].to_vec();
    result.extend_from_slice(format!(".{:04}", count).as_bytes());
    result
}

fn name_link_dot(link: &[u8]) -> usize {
    // The caller only names an intermediate whose basename already starts
    // with the prefix and ends in a dot and digits.
    match link.iter().rposition(|&byte| byte == b'.') {
        Some(dot) => dot,
        None => link.len(),
    }
}

fn is_final_name_of(path: &[u8], intermediate: &[u8]) -> bool {
    starts_with_path(path, intermediate)
        && path.get(intermediate.len()) == Some(&b'.')
        && get_link_count(path) >= 0
}

fn read_c_path(tracee: &Tracee, address: Word) -> Result<Vec<u8>, i32> {
    let mut buffer = [0u8; PATH_MAX];
    let status = read_string(tracee, buffer.as_mut_ptr(), address, PATH_MAX as Word);
    if status < 0 {
        return Err(status);
    }
    if status as usize >= PATH_MAX {
        return Err(-libc::ENAMETOOLONG);
    }
    Ok(buffer[..status as usize].to_vec())
}

fn lstat_path(path: &[u8]) -> Result<libc::stat, i32> {
    let c_path = cstring(path).ok_or(-libc::EINVAL)?;
    let mut stat: libc::stat = unsafe { std::mem::zeroed() };
    if unsafe { libc::lstat(c_path.as_ptr(), &mut stat) } < 0 {
        return Err(-errno());
    }
    Ok(stat)
}

fn stat_path(path: &[u8]) -> Result<libc::stat, i32> {
    let c_path = cstring(path).ok_or(-libc::EINVAL)?;
    let mut stat: libc::stat = unsafe { std::mem::zeroed() };
    if unsafe { libc::stat(c_path.as_ptr(), &mut stat) } < 0 {
        return Err(-errno());
    }
    Ok(stat)
}

fn same_file(a: &libc::stat, b: &libc::stat) -> bool {
    a.st_dev == b.st_dev && a.st_ino == b.st_ino
}

#[derive(Clone, Copy)]
struct FdCache {
    pid: i32,
    fd: c_int,
    link: *mut c_char,
}

static mut FD_CACHE: [FdCache; FD_CACHE_SIZE] = [FdCache {
    pid: 0,
    fd: -1,
    link: ptr::null_mut(),
}; FD_CACHE_SIZE];
static mut FD_CACHE_INDEX: usize = 0;

fn remember_fd(pid: i32, fd: c_int, link: &[u8]) {
    unsafe {
        let slot = &mut FD_CACHE[FD_CACHE_INDEX];
        FD_CACHE_INDEX = (FD_CACHE_INDEX + 1) % FD_CACHE_SIZE;
        if !slot.link.is_null() {
            libc::free(slot.link as *mut libc::c_void);
            slot.link = ptr::null_mut();
        }
        let c_link = match cstring(link) {
            Some(link) => link,
            None => return,
        };
        slot.pid = pid;
        slot.fd = fd;
        slot.link = libc::strdup(c_link.as_ptr());
    }
}

fn recall_fd(pid: i32, fd: c_int, host_path: &[u8]) -> Option<Vec<u8>> {
    unsafe {
        let mut best: Option<(usize, Vec<u8>)> = None;
        for (_index, entry) in FD_CACHE.iter().enumerate() {
            if entry.link.is_null() {
                continue;
            }
            let rank = if entry.pid == pid && entry.fd == fd {
                0
            } else if entry.pid == pid {
                1
            } else if entry.fd == fd {
                2
            } else {
                3
            };
            if best.as_ref().is_some_and(|(best_rank, _)| *best_rank <= rank) {
                continue;
            }
            let link = CStr::from_ptr(entry.link).to_bytes().to_vec();
            if resolve_faked_hard_link(&link).map(|final_name| final_name == host_path)
                != Ok(true)
            {
                continue;
            }
            best = Some((rank, link));
        }
        best.map(|(_, link)| link)
    }
}

fn readlink_host(path: &[u8]) -> Result<Vec<u8>, i32> {
    let c_path = cstring(path).ok_or(-libc::EINVAL)?;
    let mut buffer = [0u8; PATH_MAX];
    let status = unsafe {
        libc::readlink(
            c_path.as_ptr(),
            buffer.as_mut_ptr() as *mut c_char,
            PATH_MAX,
        )
    };
    if status < 0 {
        return Err(-errno());
    }
    if status as usize >= PATH_MAX {
        return Err(-libc::ENAMETOOLONG);
    }
    Ok(buffer[..status as usize].to_vec())
}

// ---------------------------------------------------------------------------
// The optional PROOT_L2S_DIR mode.

static mut L2S_DIRECTORY: [c_char; PATH_MAX] = [0; PATH_MAX];
static mut L2S_DIRECTORY_LENGTH: usize = 0;
static mut L2S_DIRECTORY_KNOWN: bool = false;
static mut L2S_DIRECTORY_FD: c_int = -1;

fn get_l2s_directory() -> Option<Vec<u8>> {
    unsafe {
        if !L2S_DIRECTORY_KNOWN {
            L2S_DIRECTORY_KNOWN = true;
            if let Ok(value) = std::env::var("PROOT_L2S_DIR") {
                let mut value = value.into_bytes();
                while value.len() > 1 && value.last() == Some(&b'/') {
                    value.pop();
                }
                if value.len() < PATH_MAX && set_cstr(&mut L2S_DIRECTORY, &value) {
                    L2S_DIRECTORY_LENGTH = value.len();
                }
            }
        }
        if L2S_DIRECTORY_LENGTH == 0 {
            None
        } else {
            Some(cstr_slice(&L2S_DIRECTORY))
        }
    }
}

fn open_l2s_directory() -> c_int {
    let directory = match get_l2s_directory() {
        Some(directory) => directory,
        None => return -libc::ENOENT,
    };
    unsafe {
        if L2S_DIRECTORY_FD < 0 {
            let c_directory = match cstring(&directory) {
                Some(directory) => directory,
                None => return -libc::EINVAL,
            };
            L2S_DIRECTORY_FD = libc::open(
                c_directory.as_ptr(),
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            );
            if L2S_DIRECTORY_FD < 0 {
                return -errno();
            }
        }
        L2S_DIRECTORY_FD
    }
}

fn l2s_entry(path: &[u8]) -> Option<(c_int, &[u8])> {
    let directory = get_l2s_directory()?;
    if !starts_with_path(path, &directory) || path.len() <= directory.len() + 1 {
        return None;
    }
    let rest = &path[directory.len()..];
    if rest[0] != b'/' || rest[1..].contains(&b'/') || rest[1..].is_empty() {
        return None;
    }
    let fd = open_l2s_directory();
    if fd < 0 {
        return None;
    }
    Some((fd, &rest[1..]))
}

fn l2s_lstat(path: &[u8]) -> Result<libc::stat, i32> {
    let mut stat: libc::stat = unsafe { std::mem::zeroed() };
    let status = if let Some((dir_fd, name)) = l2s_entry(path) {
        let c_name = cstring(name).ok_or(-libc::EINVAL)?;
        unsafe {
            libc::fstatat(
                dir_fd,
                c_name.as_ptr(),
                &mut stat,
                libc::AT_SYMLINK_NOFOLLOW,
            )
        }
    } else {
        let c_path = cstring(path).ok_or(-libc::EINVAL)?;
        unsafe { libc::lstat(c_path.as_ptr(), &mut stat) }
    };
    if status < 0 {
        return Err(-errno());
    }
    Ok(stat)
}

fn l2s_symlink(target: &[u8], link: &[u8]) -> c_int {
    let c_target = match cstring(target) {
        Some(target) => target,
        None => return -libc::EINVAL,
    };
    let status = if let Some((dir_fd, name)) = l2s_entry(link) {
        match cstring(name) {
            Some(name) => unsafe { libc::symlinkat(c_target.as_ptr(), dir_fd, name.as_ptr()) },
            None => return -libc::EINVAL,
        }
    } else {
        match cstring(link) {
            Some(link) => unsafe { libc::symlink(c_target.as_ptr(), link.as_ptr()) },
            None => return -libc::EINVAL,
        }
    };
    if status < 0 {
        -errno()
    } else {
        0
    }
}

fn l2s_unlink(path: &[u8]) -> c_int {
    let status = if let Some((dir_fd, name)) = l2s_entry(path) {
        match cstring(name) {
            Some(name) => unsafe { libc::unlinkat(dir_fd, name.as_ptr(), 0) },
            None => return -libc::EINVAL,
        }
    } else {
        match cstring(path) {
            Some(path) => unsafe { libc::unlink(path.as_ptr()) },
            None => return -libc::EINVAL,
        }
    };
    if status < 0 {
        -errno()
    } else {
        0
    }
}

fn l2s_rename(old_path: &[u8], new_path: &[u8]) -> c_int {
    let old_entry = l2s_entry(old_path);
    let new_entry = l2s_entry(new_path);
    let status = match (old_entry, new_entry) {
        (None, None) => match (cstring(old_path), cstring(new_path)) {
            (Some(old), Some(new)) => unsafe { libc::rename(old.as_ptr(), new.as_ptr()) },
            _ => return -libc::EINVAL,
        },
        (Some((old_dir, old_name)), None) => match (cstring(old_name), cstring(new_path)) {
            (Some(old), Some(new)) => unsafe {
                libc::renameat(old_dir, old.as_ptr(), libc::AT_FDCWD, new.as_ptr())
            },
            _ => return -libc::EINVAL,
        },
        (None, Some((new_dir, new_name))) => match (cstring(old_path), cstring(new_name)) {
            (Some(old), Some(new)) => unsafe {
                libc::renameat(libc::AT_FDCWD, old.as_ptr(), new_dir, new.as_ptr())
            },
            _ => return -libc::EINVAL,
        },
        (Some((old_dir, old_name)), Some((new_dir, new_name))) => {
            match (cstring(old_name), cstring(new_name)) {
                (Some(old), Some(new)) => unsafe {
                    libc::renameat(old_dir, old.as_ptr(), new_dir, new.as_ptr())
                },
                _ => return -libc::EINVAL,
            }
        }
    };
    if status < 0 {
        -errno()
    } else {
        0
    }
}

// ---------------------------------------------------------------------------
// Chain bookkeeping.

fn my_readlink(path: &[u8]) -> Result<Vec<u8>, i32> {
    readlink_host(path)
}

fn rename_final(final_name: &[u8], new_final: &[u8]) -> c_int {
    match l2s_lstat(new_final) {
        Ok(_) => return -libc::EEXIST,
        Err(status) if status != -libc::ENOENT => return status,
        Err(_) => {}
    }
    l2s_rename(final_name, new_final)
}

fn is_same_entry(first: &[u8], second: &[u8]) -> bool {
    if first == second {
        return true;
    }
    basename(first) == basename(second) && have_same_directory(first, second)
}

fn have_same_directory(first: &[u8], second: &[u8]) -> bool {
    let slash1 = match first.iter().rposition(|&byte| byte == b'/') {
        Some(slash) => slash,
        None => return false,
    };
    let slash2 = match second.iter().rposition(|&byte| byte == b'/') {
        Some(slash) => slash,
        None => return false,
    };
    let length1 = slash1;
    let length2 = slash2;
    if length1 == length2 && first[..length1] == second[..length2] {
        return true;
    }
    let directory1: &[u8] = if length1 == 0 { b"/" } else { &first[..length1] };
    let directory2: &[u8] = if length2 == 0 { b"/" } else { &second[..length2] };
    match (stat_path(directory1), stat_path(directory2)) {
        (Ok(first_stat), Ok(second_stat)) => same_file(&first_stat, &second_stat),
        _ => false,
    }
}

fn is_final_file(path: &[u8]) -> bool {
    if !is_l2s_file(path) {
        return false;
    }
    let dot = match path.iter().rposition(|&byte| byte == b'.') {
        Some(dot) => dot,
        None => return false,
    };
    let intermediate = &path[..dot];
    let target = match read_chain_link(intermediate) {
        Ok(target) => target,
        Err(_) => return false,
    };
    is_same_entry(&target, path)
}

fn is_internal_file(path: &[u8], file_type: u8) -> bool {
    let name = basename(path);
    if !starts_with_path(name, PREFIX) {
        return false;
    }
    let mut file_type = file_type;
    if file_type == DT_UNKNOWN {
        match l2s_lstat(path) {
            Ok(stat) => file_type = ((stat.st_mode & crate::compat::S_IFMT) >> 12) as u8,
            Err(_) => return false,
        }
    }
    if file_type != DT_LNK {
        return is_final_file(path);
    }
    let target = match read_chain_link(path) {
        Ok(target) => target,
        Err(_) => return false,
    };
    if !is_intermediate_of(path, &target) {
        return false;
    }
    if !have_same_directory(path, &target) {
        return false;
    }
    match l2s_lstat(&target) {
        Ok(stat) => (stat.st_mode & crate::compat::S_IFMT) != crate::compat::S_IFLNK,
        Err(_) => false,
    }
}

fn is_name_of_chain(link: &[u8], intermediate: &[u8]) -> bool {
    if !starts_with_path(link, intermediate) {
        return false;
    }
    match link.get(intermediate.len()) {
        None => true,
        Some(&b'.') => get_link_count(link) >= 0,
        _ => false,
    }
}

fn find_intermediate(final_name: &[u8]) -> Result<Vec<u8>, i32> {
    let dot = match final_name.iter().rposition(|&byte| byte == b'.') {
        Some(dot) => dot,
        None => return Err(-libc::EINVAL),
    };
    let intermediate = &final_name[..dot];
    let pointee = read_intermediate(intermediate)?;
    let final_stat = stat_path(final_name)?;
    let pointee_stat = stat_path(&pointee)?;
    if !same_file(&final_stat, &pointee_stat) {
        return Err(-libc::ENOENT);
    }
    Ok(intermediate.to_vec())
}

fn read_intermediate(link: &[u8]) -> Result<Vec<u8>, i32> {
    let final_name = read_chain_link(link)?;
    if !is_l2s_file(&final_name) {
        return Err(-libc::ENOENT);
    }
    Ok(final_name)
}

fn replace_symlink(path: &[u8], target: &[u8]) -> c_int {
    let directory = dirname(path);
    let mut temporary = directory.to_vec();
    temporary.extend_from_slice(b"/.l2s.repair.");
    let start = temporary.len();
    temporary.extend_from_slice(format!("{}.", std::process::id()).as_bytes());
    for index in 0..100 {
        temporary.truncate(start + format!("{}.", std::process::id()).len());
        temporary.extend_from_slice(index.to_string().as_bytes());
        let status = l2s_symlink(target, &temporary);
        if status < 0 {
            if status == -libc::EEXIST {
                continue;
            }
            return status;
        }
        let status = l2s_rename(&temporary, path);
        if status < 0 {
            l2s_unlink(&temporary);
            return status;
        }
        return 0;
    }
    -libc::EEXIST
}

static mut LOST_INTERMEDIATES: [*mut c_char; 256] = [ptr::null_mut(); 256];

fn djb2_hash(path: &[u8]) -> usize {
    let mut hash = 5381u32;
    for &byte in path {
        hash = hash.wrapping_mul(33).wrapping_add(byte as u32);
    }
    (hash as usize) % 256
}

fn is_lost_intermediate(intermediate: &[u8]) -> bool {
    unsafe {
        let slot = LOST_INTERMEDIATES[djb2_hash(intermediate)];
        !slot.is_null() && CStr::from_ptr(slot).to_bytes() == intermediate
    }
}

fn remember_lost_intermediate(intermediate: &[u8]) {
    unsafe {
        let slot = &mut LOST_INTERMEDIATES[djb2_hash(intermediate)];
        if !slot.is_null() {
            libc::free(*slot as *mut libc::c_void);
        }
        *slot = match cstring(intermediate) {
            Some(path) => libc::strdup(path.as_ptr()),
            None => ptr::null_mut(),
        };
    }
}

fn find_moved_final(intermediate: &[u8]) -> Result<Vec<u8>, i32> {
    let mut moved = dirname(intermediate).to_vec();
    moved.push(b'/');
    moved.extend_from_slice(basename(intermediate));
    let stat = l2s_lstat(&moved)?;
    if (stat.st_mode & crate::compat::S_IFMT) == crate::compat::S_IFLNK {
        return Err(-libc::ENOENT);
    }
    Ok(moved)
}

fn find_moved_intermediate(link: &[u8], intermediate: &[u8]) -> Result<Vec<u8>, i32> {
    let mut directory = dirname(intermediate).to_vec();
    let mut depth = 0usize;
    loop {
        depth += 1;
        if depth > 16 || directory.len() <= 1 {
            return Err(-libc::ENOENT);
        }
        match l2s_lstat(&directory) {
            Ok(_) => break,
            Err(status) if status == -libc::ENOENT || status == -libc::ENOTDIR => {
                directory = dirname(&directory).to_vec();
            }
            Err(status) => return Err(status),
        }
    }
    let mut below = intermediate[directory.len().min(intermediate.len())..].to_vec();
    if below.first() == Some(&b'/') {
        below.remove(0);
    }

    let mut link_directory = dirname(link).to_vec();
    depth = 0;
    loop {
        depth += 1;
        if depth > 16 || link_directory.len() <= 1 {
            return Err(-libc::ENOENT);
        }
        let mut moved = link_directory.clone();
        if moved.last() != Some(&b'/') {
            moved.push(b'/');
        }
        moved.extend_from_slice(&below);
        if moved != intermediate {
            if let Ok(stat) = l2s_lstat(&moved) {
                if (stat.st_mode & crate::compat::S_IFMT) == crate::compat::S_IFLNK {
                    if let Ok(content) = my_readlink(&moved) {
                        if is_final_name_of(&content, intermediate)
                            || is_final_name_of(&content, &moved)
                        {
                            return Ok(moved);
                        }
                    }
                }
            }
        }
        link_directory = dirname(&link_directory).to_vec();
    }
}

fn repair_chain_link(path: &[u8], target: &mut Vec<u8>) -> c_int {
    if !starts_with_path(basename(target), PREFIX) {
        return 0;
    }
    if have_same_directory(path, target) {
        return 0;
    }
    if let Some(directory) = get_l2s_directory() {
        if starts_with_path(target, &directory) {
            return 0;
        }
    }
    match l2s_lstat(target) {
        Ok(_) => return 0,
        Err(status) if status != -libc::ENOENT && status != -libc::ENOTDIR => return 0,
        Err(_) => {}
    }

    let moved = if is_intermediate_of(path, target) {
        match find_moved_final(target) {
            Ok(moved) => moved,
            Err(_) => return 0,
        }
    } else {
        if is_lost_intermediate(target) {
            return 0;
        }
        match find_moved_intermediate(path, target) {
            Ok(moved) => moved,
            Err(_) => {
                remember_lost_intermediate(target);
                return 0;
            }
        }
    };
    if replace_symlink(path, &moved) < 0 {
        return 0;
    }
    *target = moved;
    0
}

fn read_chain_link(link: &[u8]) -> Result<Vec<u8>, i32> {
    let mut target = my_readlink(link)?;
    repair_chain_link(link, &mut target);
    Ok(target)
}

fn read_faked_hard_link(link: &[u8]) -> Result<Vec<u8>, i32> {
    let intermediate = read_chain_link(link)?;
    if !starts_with_path(basename(&intermediate), PREFIX) {
        return Err(-libc::EINVAL);
    }
    Ok(intermediate)
}

fn resolve_faked_hard_link(link: &[u8]) -> Result<Vec<u8>, i32> {
    let intermediate = read_faked_hard_link(link)?;
    match read_chain_link(&intermediate) {
        Ok(final_name) => Ok(final_name),
        Err(status) if status == -libc::EINVAL => {
            if is_intermediate_of(link, &intermediate) {
                Ok(intermediate)
            } else {
                Err(status)
            }
        }
        Err(status) => Err(status),
    }
}

fn remember_dereferenced_link(extension: &mut Extension, link: &[u8], referee: &[u8]) {
    if !starts_with_path(basename(referee), PREFIX) {
        return;
    }
    let link_name = basename(link);
    let suffix = &referee[link_name.len() + 1..];
    if starts_with_path(basename(referee), link_name)
        && referee.get(link_name.len()) == Some(&b'.')
        && suffix.len() >= 4
        && suffix.iter().all(|byte| byte.is_ascii_digit())
    {
        return;
    }
    let config = get_config(extension, true);
    if config.is_null() {
        return;
    }
    unsafe {
        set_cstr(&mut (*config).dereferenced_link, link);
    }
}

fn l2s_link_to_host_path(extension: &mut Extension, host_path: &[u8]) -> Option<Vec<u8>> {
    if !is_l2s_file(host_path) {
        return None;
    }
    let config = get_config(extension, false);
    if config.is_null() {
        return None;
    }
    let link = unsafe { cstr_slice(&(*config).dereferenced_link) };
    if link.is_empty() {
        return None;
    }
    match resolve_faked_hard_link(&link) {
        Ok(final_name) if final_name == host_path => Some(link),
        _ => None,
    }
}

fn decrement_intermediate_count(
    tracee: &mut Tracee,
    original: &[u8],
    intermediate: &[u8],
) -> c_int {
    let final_name = match read_intermediate(intermediate) {
        Ok(final_name) => final_name,
        Err(_) => {
            crate::note::verbose(
                tracee,
                1,
                &format!(
                    "Skiping deref of broken link2symlink \"{}\" -> \"{}\"",
                    String::from_utf8_lossy(original),
                    String::from_utf8_lossy(intermediate)
                ),
            );
            return 0;
        }
    };
    let mut count = get_link_count(&final_name);
    count -= 1;
    if count > 0 {
        let new_final = name_link_count(&final_name, count);
        let status = rename_final(&final_name, &new_final);
        if status == -libc::EEXIST {
            crate::note::verbose(
                tracee,
                1,
                &format!(
                    "link2symlink: \"{}\" is in the way, the count of \"{}\" is left as is",
                    String::from_utf8_lossy(&new_final),
                    String::from_utf8_lossy(&final_name)
                ),
            );
            return 0;
        }
        if status < 0 {
            return status;
        }
        let mut old_name = final_name.clone();
        let mut new_name = new_final.clone();
        let status = crate::extension::notify_extensions(
            tracee,
            Event::Link2SymlinkRename {
                original: &mut old_name,
                new: &mut new_name,
            },
        );
        if status < 0 {
            return status;
        }
        let status = l2s_unlink(intermediate);
        if status < 0 {
            return status;
        }
        let status = l2s_symlink(&new_final, intermediate);
        if status < 0 {
            return status;
        }
    } else {
        let status = l2s_unlink(intermediate);
        if status < 0 {
            return status;
        }
        let status = l2s_unlink(&final_name);
        if status < 0 {
            return status;
        }
        let mut path = final_name.clone();
        let status = crate::extension::notify_extensions(
            tracee,
            Event::Link2SymlinkUnlink {
                path: &mut path,
            },
        );
        if status < 0 {
            return status;
        }
    }
    0
}

fn decrement_removed_link_count(
    tracee: &mut Tracee,
    link: &[u8],
    intermediate: &[u8],
) -> c_int {
    let status = decrement_intermediate_count(tracee, link, intermediate);
    if status != -libc::EACCES {
        return status;
    }
    let directory = dirname(intermediate);
    if directory.is_empty() || directory == b"/" {
        return status;
    }
    let stat = match stat_path(directory) {
        Ok(stat) => stat,
        Err(_) => return status,
    };
    let c_directory = match cstring(directory) {
        Some(directory) => directory,
        None => return status,
    };
    if unsafe { libc::chmod(c_directory.as_ptr(), ((stat.st_mode & 0o7777) | crate::compat::S_IWUSR) as libc::mode_t) } < 0 {
        return status;
    }
    let status = decrement_intermediate_count(tracee, link, intermediate);
    unsafe {
        libc::chmod(c_directory.as_ptr(), (stat.st_mode & 0o7777) as libc::mode_t);
    }
    status
}

#[repr(C)]
pub struct Config {
    dereferenced_link: [c_char; PATH_MAX],
    pending_link: [c_char; PATH_MAX],
    removed_link: [c_char; PATH_MAX],
    removed_intermediate: [c_char; PATH_MAX],
    incompatible: bool,
}

fn get_config(extension: &mut Extension, allocate: bool) -> *mut Config {
    if extension.config.is_null() && allocate {
        let config = talloc::talloc_zero_size(
            extension as *mut Extension as Ctx,
            std::mem::size_of::<Config>(),
        ) as *mut Config;
        extension.config = config as Ctx;
        let filtered = FILTERED_SYSNUMS.as_ptr() as *mut FilteredSysnum;
        // The array is static, so it outlives the extension; talloc only
        // needs to own the pointer for the C-compatible bookkeeping.
        if !filtered.is_null() {
            extension.filtered_sysnums = filtered;
            extension.nb_filtered_sysnums = FILTERED_SYSNUMS.len();
        }
    }
    extension.config as *mut Config
}

fn clear_config_paths(config: &mut Config) {
    config.dereferenced_link = [0; PATH_MAX];
    config.pending_link = [0; PATH_MAX];
    config.removed_link = [0; PATH_MAX];
    config.removed_intermediate = [0; PATH_MAX];
}

// ---------------------------------------------------------------------------
// Final host path tracking.

struct FinalHostPath {
    translating: bool,
    known: bool,
    is_symlink: bool,
    path: [u8; PATH_MAX],
}

static mut FINAL_HOST_PATH: FinalHostPath = FinalHostPath {
    translating: false,
    known: false,
    is_symlink: false,
    path: [0; PATH_MAX],
};

fn remember_final_host_path(host_path: &[u8], access: &HostPathAccess) {
    unsafe {
        if !FINAL_HOST_PATH.translating || !access.is_final {
            return;
        }
        let length = host_path.len().min(PATH_MAX - 1);
        FINAL_HOST_PATH.path[..length].copy_from_slice(&host_path[..length]);
        FINAL_HOST_PATH.path[length] = 0;
        FINAL_HOST_PATH.is_symlink = access
            .lstat
            .is_some_and(|stat| (stat.st_mode & crate::compat::S_IFMT) == crate::compat::S_IFLNK);
        FINAL_HOST_PATH.known = true;
    }
}

fn translated_path_may_be_symlink(translated_path: &[u8]) -> bool {
    unsafe {
        let stored = {
            let mut length = 0usize;
            while length < PATH_MAX && FINAL_HOST_PATH.path[length] != 0 {
                length += 1;
            }
            &FINAL_HOST_PATH.path[..length]
        };
        let may = !FINAL_HOST_PATH.known
            || FINAL_HOST_PATH.is_symlink
            || stored != translated_path;
        FINAL_HOST_PATH.translating = false;
        FINAL_HOST_PATH.known = false;
        may
    }
}

fn is_open_syscall(sysnum: Sysnum) -> bool {
    matches!(sysnum, PR_creat | PR_open | PR_openat | PR_openat2)
}

fn translated_path(extension: &mut Extension, translated_path: &mut Vec<u8>) -> c_int {
    let tracee = unsafe { tracee_of(extension) };
    let may = translated_path_may_be_symlink(translated_path);
    let sysnum = get_sysnum(tracee, RegVersion::Original);
    if matches!(
        sysnum,
        PR_unlink | PR_unlinkat | PR_link | PR_linkat | PR_rename | PR_renameat | PR_renameat2
    ) {
        return 0;
    }
    if crate::path::f2fs::should_skip_file_access_due_to_f2fs_bug(tracee, translated_path) {
        return 0;
    }
    if may {
        if let Ok(final_name) = resolve_faked_hard_link(translated_path) {
            let config = get_config(extension, true);
            if !config.is_null() {
                unsafe {
                    set_cstr(&mut (*config).dereferenced_link, translated_path);
                }
                *translated_path = final_name;
            }
        }
    }
    if is_open_syscall(sysnum) {
        remember_opened_link(extension, translated_path);
    }
    0
}

fn remember_opened_link(extension: &mut Extension, host_path: &[u8]) {
    let _tracee = unsafe { tracee_of(extension) };
    if let Some(link) = l2s_link_to_host_path(extension, host_path) {
        let config = get_config(extension, true);
        if !config.is_null() {
            unsafe {
                set_cstr(&mut (*config).pending_link, &link);
            }
            let tracee = unsafe { tracee_of(extension) };
            tracee.sysexit_pending = true;
            tracee.restart_how = PTRACE_SYSCALL as c_int;
        }
    }
}

// ---------------------------------------------------------------------------
// link(2) -> symlink(2).

fn link_symbolic_link(tracee: &mut Tracee, mut target: Vec<u8>, link_target_sysarg: Reg) -> c_int {
    let mut link = Vec::new();
    let status = read_path(tracee, &mut link, peek_reg(tracee, RegVersion::Current, link_target_sysarg));
    if status < 0 {
        return status;
    }
    let status = match cstring(&target) {
        Some(c_target) => match cstring(&link) {
            Some(c_link) => unsafe { libc::symlink(c_target.as_ptr(), c_link.as_ptr()) },
            None => -libc::EINVAL,
        },
        None => -libc::EINVAL,
    };
    if status < 0 {
        return -errno();
    }
    poke_reg(tracee, SYSARG_RESULT, 0);
    set_sysnum(tracee, PR_void);
    target.clear();
    0
}

fn move_and_symlink_path(
    tracee: &mut Tracee,
    sysarg: Reg,
    link_target_sysarg: Reg,
) -> c_int {
    let original = match read_c_path(tracee, peek_reg(tracee, RegVersion::Current, sysarg)) {
        Ok(path) => path,
        Err(status) => return status,
    };
    let mut link = Vec::new();
    let status = read_path(
        tracee,
        &mut link,
        peek_reg(tracee, RegVersion::Current, link_target_sysarg),
    );
    if status < 0 {
        return status;
    }

    let original_stat = match lstat_path(&original) {
        Ok(stat) => stat,
        Err(status) => return status,
    };
    if (original_stat.st_mode & crate::compat::S_IFMT) == crate::compat::S_IFDIR {
        return -libc::EPERM;
    }

    let mut first_link = true;
    let mut intermediate = Vec::new();
    if (original_stat.st_mode & crate::compat::S_IFMT) == crate::compat::S_IFLNK {
        let link_target = match read_chain_link(&original) {
            Ok(target) => target,
            Err(status) => return status,
        };
        if starts_with_path(basename(&link_target), PREFIX) {
            first_link = false;
            intermediate = if is_intermediate_of(&original, &link_target) {
                original.clone()
            } else {
                link_target
            };
        } else {
            return link_symbolic_link(tracee, link_target, link_target_sysarg);
        }
    } else if is_l2s_file(&original) {
        if let Ok(found) = find_intermediate(&original) {
            first_link = false;
            intermediate = found;
        }
    }

    if intermediate.is_empty() {
        let name = basename(&original);
        let mut base = match get_l2s_directory() {
            Some(directory) => {
                if directory.len() + PREFIX.len() + name.len() + 11 >= PATH_MAX {
                    return -libc::ENAMETOOLONG;
                }
                let status = open_l2s_directory();
                if status < 0 {
                    return status;
                }
                let mut base = directory;
                base.push(b'/');
                base
            }
            None => {
                if PREFIX.len() + original.len() + 5 >= PATH_MAX {
                    return -libc::ENAMETOOLONG;
                }
                let mut base = dirname(&original).to_vec();
                base.push(b'/');
                base
            }
        };
        base.extend_from_slice(PREFIX);
        base.extend_from_slice(name);
        intermediate = base;
    }

    if !first_link && is_name_of_chain(&link, &intermediate) {
        poke_reg(tracee, SYSARG_RESULT, 0);
        set_sysnum(tracee, PR_void);
        return 0;
    }

    if first_link {
        let mut suffix = 0i32;
        let mut final_name;
        loop {
            suffix += 1;
            if suffix > 9999 {
                return -libc::EMLINK;
            }
            final_name = name_with_suffix(&intermediate, suffix, 0x0002);
            let new_intermediate = name_with_suffix(&intermediate, suffix, 0);
            if is_name_of_chain(&link, &new_intermediate) {
                continue;
            }
            if l2s_lstat(&final_name).is_ok() {
                continue;
            }
            match l2s_symlink(&final_name, &new_intermediate) {
                0 => {
                    intermediate = new_intermediate;
                    break;
                }
                status if status == -libc::EEXIST => continue,
                status => return status,
            }
        }

        let status = l2s_rename(&original, &final_name);
        if status < 0 {
            l2s_unlink(&intermediate);
            return status;
        }
        let mut old_name = original.clone();
        let mut new_name = final_name.clone();
        let status = crate::extension::notify_extensions(
            tracee,
            Event::Link2SymlinkRename {
                original: &mut old_name,
                new: &mut new_name,
            },
        );
        let status = if status < 0 {
            status
        } else {
            match (cstring(&intermediate), cstring(&original)) {
                (Some(target), Some(link)) => unsafe {
                    if libc::symlink(target.as_ptr(), link.as_ptr()) < 0 {
                        -errno()
                    } else {
                        0
                    }
                },
                _ => -libc::EINVAL,
            }
        };
        if status < 0 {
            if status != -libc::EEXIST && l2s_rename(&final_name, &original) == 0 {
                let mut old_name = final_name.clone();
                let mut new_name = original.clone();
                let _ = crate::extension::notify_extensions(
                    tracee,
                    Event::Link2SymlinkRename {
                        original: &mut old_name,
                        new: &mut new_name,
                    },
                );
                l2s_unlink(&intermediate);
            }
            return status;
        }
    } else {
        let final_name = match read_intermediate(&intermediate) {
            Ok(final_name) => final_name,
            Err(status) => return status,
        };
        let count = get_link_count(&final_name);
        if count >= MAX_LINK_COUNT {
            return -libc::EMLINK;
        }
        let new_final = name_link_count(&final_name, count + 1);
        let status = rename_final(&final_name, &new_final);
        if status == -libc::EEXIST {
            return -libc::EMLINK;
        }
        if status < 0 {
            return status;
        }
        let mut old_name = final_name.clone();
        let mut new_name = new_final.clone();
        let status = crate::extension::notify_extensions(
            tracee,
            Event::Link2SymlinkRename {
                original: &mut old_name,
                new: &mut new_name,
            },
        );
        if status < 0 {
            return status;
        }
        let status = l2s_unlink(&intermediate);
        if status < 0 {
            return status;
        }
        let status = l2s_symlink(&new_final, &intermediate);
        if status < 0 {
            return status;
        }
    }

    let status = match (cstring(&intermediate), cstring(&link)) {
        (Some(target), Some(link)) => unsafe {
            if libc::symlink(target.as_ptr(), link.as_ptr()) < 0 {
                -errno()
            } else {
                0
            }
        },
        _ => -libc::EINVAL,
    };
    if status < 0 {
        decrement_intermediate_count(tracee, &original, &intermediate);
        return status;
    }
    poke_reg(tracee, SYSARG_RESULT, 0);
    set_sysnum(tracee, PR_void);
    0
}

fn name_with_suffix(base: &[u8], suffix: i32, count: i32) -> Vec<u8> {
    let mut result = base.to_vec();
    if count == 0 {
        result.extend_from_slice(format!("{:04}", suffix).as_bytes());
    } else {
        result.extend_from_slice(format!("{:04}.{:04}", suffix, count).as_bytes());
    }
    result
}

fn move_and_symlink(tracee: &mut Tracee, sysarg: Reg, link_target_sysarg: Reg) -> c_int {
    move_and_symlink_path(tracee, sysarg, link_target_sysarg)
}

fn keep_internal_file(tracee: &mut Tracee, sysarg: Reg) -> c_int {
    let mut path = Vec::new();
    let status = read_path(tracee, &mut path, peek_reg(tracee, RegVersion::Current, sysarg));
    if status < 0 {
        return status;
    }
    if !is_internal_file(&path, DT_UNKNOWN) {
        return 0;
    }
    poke_reg(tracee, SYSARG_RESULT, 0);
    set_sysnum(tracee, PR_void);
    1
}

fn remember_removed_link(tracee: &mut Tracee, extension: &mut Extension, sysarg: Reg) -> c_int {
    let link = match read_c_path(tracee, peek_reg(tracee, RegVersion::Current, sysarg)) {
        Ok(link) => link,
        Err(status) => return status,
    };
    let intermediate = match read_faked_hard_link(&link) {
        Ok(intermediate) => intermediate,
        Err(_) => return 0,
    };
    let config = get_config(extension, true);
    if config.is_null() {
        return -libc::ENOMEM;
    }
    unsafe {
        set_cstr(&mut (*config).removed_link, &link);
        set_cstr(&mut (*config).removed_intermediate, &intermediate);
    }
    0
}

fn get_chain(path: &[u8], symlink_checked: bool) -> Result<Vec<u8>, i32> {
    if !symlink_checked {
        let intermediate = read_faked_hard_link(path)?;
        return Ok(if is_intermediate_of(path, &intermediate) {
            path.to_vec()
        } else {
            intermediate
        });
    }
    if !is_final_file(path) {
        return Err(-libc::EINVAL);
    }
    match path.iter().rposition(|&byte| byte == b'.') {
        Some(dot) => Ok(path[..dot].to_vec()),
        None => Err(-libc::EINVAL),
    }
}

fn prepare_rename(
    tracee: &mut Tracee,
    extension: &mut Extension,
    old_sysarg: Reg,
    new_sysarg: Reg,
    flags: Word,
) -> c_int {
    let mut old_path = Vec::new();
    let mut new_path = Vec::new();
    let status = read_path(tracee, &mut old_path, peek_reg(tracee, RegVersion::Current, old_sysarg));
    if status < 0 {
        return status;
    }
    let status = read_path(tracee, &mut new_path, peek_reg(tracee, RegVersion::Current, new_sysarg));
    if status < 0 {
        return status;
    }
    let old_internal = is_internal_file(&old_path, DT_UNKNOWN);
    let new_internal = is_internal_file(&new_path, DT_UNKNOWN);
    if (flags & (RENAME_NOREPLACE | RENAME_EXCHANGE) as Word) != 0 {
        if old_internal || ((flags & RENAME_EXCHANGE as Word) != 0 && new_internal) {
            return -libc::EBUSY;
        }
        return 0;
    }

    let status = remember_removed_link(tracee, extension, new_sysarg);
    if status < 0 {
        return status;
    }
    let config = get_config(extension, false);
    let new_chain = if !config.is_null() {
        let removed_link = unsafe { cstr_slice(&(*config).removed_link) };
        if !removed_link.is_empty() {
            let removed_intermediate = unsafe { cstr_slice(&(*config).removed_intermediate) };
            if is_intermediate_of(&removed_link, &removed_intermediate) {
                removed_link
            } else {
                removed_intermediate
            }
        } else {
            match get_chain(&new_path, true) {
                Ok(chain) => chain,
                Err(_) => return if old_internal { -libc::EBUSY } else { 0 },
            }
        }
    } else {
        match get_chain(&new_path, true) {
            Ok(chain) => chain,
            Err(_) => return if old_internal { -libc::EBUSY } else { 0 },
        }
    };

    let old_chain = get_chain(&old_path, false);
    if !matches!(old_chain, Ok(ref chain) if is_same_entry(chain, &new_chain)) {
        if !old_internal && !new_internal {
            return 0;
        }
        if !config.is_null() {
            unsafe { (*config).removed_link[0] = 0 };
        }
        return -libc::EBUSY;
    }

    poke_reg(tracee, new_sysarg, peek_reg(tracee, RegVersion::Current, old_sysarg));
    if !config.is_null() {
        unsafe { (*config).removed_link[0] = 0 };
    }
    0
}

fn forget_removed_link(tracee: &mut Tracee, extension: &mut Extension) {
    let config = get_config(extension, false);
    if config.is_null() {
        return;
    }
    let removed_link = unsafe { cstr_slice(&(*config).removed_link) };
    if removed_link.is_empty() {
        return;
    }
    let removed_intermediate = unsafe { cstr_slice(&(*config).removed_intermediate) };
    let result = peek_reg(tracee, RegVersion::Current, SYSARG_RESULT) as c_int;
    if result == 0 {
        let removed = match my_readlink(&removed_link) {
            Ok(value) => value != removed_intermediate,
            Err(_) => true,
        };
        if removed {
            let status =
                decrement_removed_link_count(tracee, &removed_link, &removed_intermediate);
            if status < 0 {
                crate::note::verbose(
                    tracee,
                    1,
                    &format!(
                        "link2symlink: can't decrement the link count of \"{}\", status={}",
                        String::from_utf8_lossy(&removed_link),
                        status
                    ),
                );
            }
        }
    }
    unsafe { (*config).removed_link[0] = 0 };
}

fn get_faked_hard_link_type(path: &[u8]) -> Result<u8, i32> {
    let final_name = resolve_faked_hard_link(path)?;
    if final_name.first() != Some(&b'/') {
        return Err(-libc::EINVAL);
    }
    let stat = l2s_lstat(&final_name)?;
    Ok(((stat.st_mode & crate::compat::S_IFMT) >> 12) as u8)
}

fn handle_getdents_exit(tracee: &mut Tracee) -> c_int {
    let result = peek_reg(tracee, RegVersion::Current, SYSARG_RESULT) as c_int;
    if result <= 0 {
        return 0;
    }
    if crate::chain::has_chained_syscalls(tracee) {
        return 0;
    }
    let fd = peek_reg(tracee, RegVersion::Original, SYSARG_1) as c_int;
    let address = peek_reg(tracee, RegVersion::Original, SYSARG_2);
    let getdents64 = get_sysnum(tracee, RegVersion::Original) == PR_getdents64;
    let (reclen_offset, name_offset) = if getdents64 {
        (16usize, 19usize)
    } else {
        let word = sizeof_word(tracee);
        (2 * word as usize, 2 * word as usize + 2)
    };
    let length = result as usize;
    let mut buffer = vec![0u8; length];
    if read_data(tracee, buffer.as_mut_ptr(), address, length as Word) < 0 {
        return 0;
    }

    let mut directory: Vec<u8> = Vec::new();
    let mut directory_known = false;
    let mut first_modified = length;
    let mut kept = 0usize;
    let mut offset = 0usize;

    while offset + name_offset < length {
        let reclen = u16::from_ne_bytes([
            buffer[offset + reclen_offset],
            buffer[offset + reclen_offset + 1],
        ]) as usize;
        if reclen < name_offset + 2 || reclen > length - offset {
            break;
        }
        let type_offset = if getdents64 { 18 } else { reclen - 1 };
        let file_type = buffer[offset + type_offset];
        let name_slice = &buffer[offset + name_offset..offset + reclen];
        let name_length = match name_slice.iter().position(|&byte| byte == 0) {
            Some(length) => length,
            None => break,
        };
        let name = &name_slice[..name_length];

        let mut left_out = false;
        let mut new_type = None;
        if file_type == DT_LNK || starts_with_path(name, PREFIX) {
            if !directory_known {
                let status = crate::path::readlink_proc_pid_fd(tracee.pid, fd, &mut directory);
                if status < 0 || directory.first() != Some(&b'/') {
                    break;
                }
                if directory == b"/" {
                    directory.clear();
                }
                directory_known = true;
            }
            let mut path = directory.clone();
            path.push(b'/');
            path.extend_from_slice(name);
            if is_internal_file(&path, file_type) {
                left_out = true;
            } else if file_type == DT_LNK {
                if let Ok(kind) = get_faked_hard_link_type(&path) {
                    if kind != DT_LNK {
                        new_type = Some(kind);
                    }
                }
            }
        }

        if left_out {
            if first_modified == length {
                first_modified = kept;
            }
            offset += reclen;
            continue;
        }

        if kept != offset {
            buffer.copy_within(offset..offset + reclen, kept);
            if first_modified == length {
                first_modified = kept;
            }
        }
        if let Some(kind) = new_type {
            buffer[kept + type_offset] = kind;
            if first_modified == length {
                first_modified = kept + type_offset;
            }
        }
        kept += reclen;
        offset += reclen;
    }

    if offset < length {
        if kept != offset {
            buffer.copy_within(offset..length, kept);
        }
        kept += length - offset;
    }

    if first_modified == length {
        return 0;
    }
    if kept == 0 {
        let status = crate::chain::register_chained_syscall(
            tracee,
            get_sysnum(tracee, RegVersion::Original),
            peek_reg(tracee, RegVersion::Original, SYSARG_1),
            peek_reg(tracee, RegVersion::Original, SYSARG_2),
            peek_reg(tracee, RegVersion::Original, SYSARG_3),
            0,
            0,
            0,
        );
        if status < 0 {
            crate::note::verbose(tracee, 1, "link2symlink: can't list the directory further");
        }
        return 0;
    }
    if kept > first_modified {
        let status = write_data(
            tracee,
            address.wrapping_add(first_modified as Word),
            buffer[first_modified..kept].as_ptr(),
            (kept - first_modified) as Word,
        );
        if status < 0 {
            return 0;
        }
    }
    if kept != length {
        poke_reg(tracee, SYSARG_RESULT, kept as Word);
    }
    0
}

// ---------------------------------------------------------------------------
// rmdir(2) of a directory holding our internal files.

fn grant_permissions(path: &[u8]) -> Option<libc::mode_t> {
    let stat = stat_path(path).ok()?;
    if (stat.st_mode & crate::compat::S_IFMT) != crate::compat::S_IFDIR {
        return None;
    }
    if (stat.st_mode & crate::compat::S_IRWXU) == crate::compat::S_IRWXU {
        return None;
    }
    let c_path = cstring(path)?;
    if unsafe { libc::chmod(c_path.as_ptr(), ((stat.st_mode & 0o7777) | crate::compat::S_IRWXU) as libc::mode_t) } < 0 {
        return None;
    }
    Some((stat.st_mode & 0o7777) as libc::mode_t)
}

fn restore_permissions(path: &[u8], mode: Option<libc::mode_t>) {
    if let (Some(mode), Some(c_path)) = (mode, cstring(path)) {
        unsafe {
            libc::chmod(c_path.as_ptr(), mode);
        }
    }
}

fn is_l2s_directory(path: &[u8]) -> bool {
    let directory = match get_l2s_directory() {
        Some(directory) => directory,
        None => return false,
    };
    match (stat_path(path), stat_path(&directory)) {
        (Ok(path_stat), Ok(directory_stat)) => same_file(&path_stat, &directory_stat),
        _ => false,
    }
}

fn remove_internal_files(tracee: &mut Tracee, path: &[u8]) -> c_int {
    if is_l2s_directory(path) {
        return -libc::ENOTEMPTY;
    }
    let mut granted = None;
    let mut entries = match std::fs::read_dir(std::path::Path::new(std::ffi::OsStr::from_bytes(path))) {
        Ok(entries) => entries,
        Err(_) if errno() == libc::EACCES => {
            granted = grant_permissions(path);
            match std::fs::read_dir(std::path::Path::new(std::ffi::OsStr::from_bytes(path))) {
                Ok(entries) => entries,
                Err(_) => {
                    restore_permissions(path, granted);
                    return -libc::ENOTEMPTY;
                }
            }
        }
        Err(_) => return -libc::ENOTEMPTY,
    };

    let mut internal: Vec<Vec<u8>> = Vec::new();
    let mut stopped = false;
    loop {
        let entry = match entries.next() {
            Some(Ok(entry)) => entry,
            Some(Err(_)) => {
                stopped = true;
                break;
            }
            None => break,
        };
        let name = entry.file_name();
        let name = name.as_bytes();
        if name == b"." || name == b".." {
            continue;
        }
        let mut entry_path = path.to_vec();
        if entry_path.last() != Some(&b'/') {
            entry_path.push(b'/');
        }
        entry_path.extend_from_slice(name);
        if !is_internal_file(&entry_path, DT_UNKNOWN) {
            stopped = true;
            break;
        }
        internal.push(entry_path);
    }
    drop(entries);

    if stopped || internal.is_empty() {
        restore_permissions(path, granted);
        return -libc::ENOTEMPTY;
    }

    for entry_path in &internal {
        let mut status = match cstring(entry_path) {
            Some(c_path) => unsafe { libc::unlink(c_path.as_ptr()) },
            None => -1,
        };
        if status < 0 && errno() == libc::EACCES && granted.is_none() {
            granted = grant_permissions(path);
            if granted.is_some() {
                status = match cstring(entry_path) {
                    Some(c_path) => unsafe { libc::unlink(c_path.as_ptr()) },
                    None => -1,
                };
            }
        }
        if status < 0 {
            crate::note::verbose(
                tracee,
                1,
                &format!(
                    "link2symlink: can't remove \"{}\", errno={}",
                    String::from_utf8_lossy(entry_path),
                    errno()
                ),
            );
            restore_permissions(path, granted);
            return -libc::ENOTEMPTY;
        }
        if is_l2s_file(entry_path) {
            let mut entry_path = entry_path.clone();
            let _ = crate::extension::notify_extensions(
                tracee,
                Event::Link2SymlinkUnlink {
                    path: &mut entry_path,
                },
            );
        }
    }

    let mut status = match cstring(path) {
        Some(c_path) => unsafe { libc::rmdir(c_path.as_ptr()) },
        None => -1,
    };
    status = if status < 0 { -errno() } else { 0 };
    if status == -libc::EACCES {
        let parent = dirname(path);
        if !parent.is_empty() && parent != b"/" {
            if let Some(parent_mode) = grant_permissions(parent) {
                status = match cstring(path) {
                    Some(c_path) => unsafe { libc::rmdir(c_path.as_ptr()) },
                    None => -1,
                };
                status = if status < 0 { -errno() } else { 0 };
                restore_permissions(parent, Some(parent_mode));
            }
        }
    }
    restore_permissions(path, granted);
    status
}

fn handle_rmdir_exit(tracee: &mut Tracee, sysarg: Reg) -> c_int {
    let result = peek_reg(tracee, RegVersion::Current, SYSARG_RESULT) as c_int;
    if result != -libc::ENOTEMPTY && result != -libc::EEXIST {
        return 0;
    }
    let mut path = Vec::new();
    if read_path(tracee, &mut path, peek_reg(tracee, RegVersion::Modified, sysarg)) < 0 {
        return 0;
    }
    let status = remove_internal_files(tracee, &path);
    if status == -libc::ENOTEMPTY {
        return 0;
    }
    poke_reg(tracee, SYSARG_RESULT, status as Word);
    0
}

// ---------------------------------------------------------------------------
// st_* enumeration.

fn handle_sysexit_end(tracee: &mut Tracee, extension: &mut Extension) -> c_int {
    let sysnum = get_sysnum(tracee, RegVersion::Original);
    let result = peek_reg(tracee, RegVersion::Current, SYSARG_RESULT);

    match sysnum {
        PR_rename | PR_renameat | PR_renameat2 | PR_unlink => {
            forget_removed_link(tracee, extension);
            0
        }
        PR_unlinkat => {
            forget_removed_link(tracee, extension);
            if (peek_reg(tracee, RegVersion::Original, SYSARG_3) as c_int & libc::AT_REMOVEDIR) != 0 {
                handle_rmdir_exit(tracee, SYSARG_2)
            } else {
                0
            }
        }
        PR_rmdir => handle_rmdir_exit(tracee, SYSARG_1),
        PR_creat | PR_open | PR_openat | PR_openat2 => {
            let config = get_config(extension, false);
            if !config.is_null() {
                let pending = unsafe { cstr_slice(&(*config).pending_link) };
                if !pending.is_empty() {
                    if (result as c_int) >= 0 {
                        remember_fd(tracee.pid, result as c_int, &pending);
                    }
                    unsafe { (*config).pending_link = [0; PATH_MAX] };
                }
            }
            0
        }
        PR_getdents | PR_getdents64 => handle_getdents_exit(tracee),
        PR_lstat | PR_lstat64 | PR_stat | PR_stat64 | PR_fstat | PR_fstat64
        | PR_newfstatat | PR_fstatat64 => handle_stat_exit(tracee, sysnum),
        _ => 0,
    }
}

fn handle_stat_exit(tracee: &mut Tracee, sysnum: Sysnum) -> c_int {
    if peek_reg(tracee, RegVersion::Current, SYSARG_RESULT) != 0 {
        return 0;
    }
    let original = if matches!(sysnum, PR_fstat | PR_fstat64) {
        let fd = peek_reg(tracee, RegVersion::Modified, SYSARG_1) as c_int;
        let mut path = Vec::new();
        if crate::path::readlink_proc_pid_fd(tracee.pid, fd, &mut path) < 0 {
            return 0;
        }
        if path.len() > DELETED_SUFFIX.len() && path.ends_with(DELETED_SUFFIX) {
            path.truncate(path.len() - DELETED_SUFFIX.len());
        }
        path
    } else {
        let sysarg_path = if matches!(sysnum, PR_fstatat64 | PR_newfstatat) {
            SYSARG_2
        } else {
            SYSARG_1
        };
        match read_c_path(
            tracee,
            peek_reg(tracee, RegVersion::Modified, sysarg_path),
        ) {
            Ok(path) => path,
            Err(status) => return status,
        }
    };

    let name = basename(&original);
    let statl = lstat_path(&original);
    let (final_name, mut final_stat) = if starts_with_path(name, PREFIX) {
        if matches!(statl, Ok(ref stat) if (stat.st_mode & crate::compat::S_IFMT) == crate::compat::S_IFLNK) {
            let intermediate = original.clone();
            let final_name = match read_intermediate(&intermediate) {
                Ok(final_name) => final_name,
                Err(_) => return 0,
            };
            let final_stat = match lstat_path(&final_name) {
                Ok(stat) => stat,
                Err(_) => return 0,
            };
            (final_name, final_stat)
        } else {
            let stat = match statl {
                Ok(stat) => stat,
                Err(_) => return 0,
            };
            if !is_final_file(&original) {
                return 0;
            }
            (original.clone(), stat)
        }
    } else {
        let stat = match statl {
            Ok(stat) => stat,
            Err(_) => return 0,
        };
        if (stat.st_mode & crate::compat::S_IFMT) != crate::compat::S_IFLNK {
            return 0;
        }
        let intermediate = match read_chain_link(&original) {
            Ok(intermediate) => intermediate,
            Err(_) => return 0,
        };
        if !starts_with_path(basename(&intermediate), PREFIX) {
            return 0;
        }
        let final_name = match read_intermediate(&intermediate) {
            Ok(final_name) => final_name,
            Err(_) => return 0,
        };
        let final_stat = match lstat_path(&final_name) {
            Ok(stat) => stat,
            Err(_) => return 0,
        };
        (final_name, final_stat)
    };
    let count = get_link_count(&final_name);
    if count < 0 {
        return 0;
    }
    final_stat.st_nlink = count as _;
    let sysarg_stat = if matches!(sysnum, PR_fstatat64 | PR_newfstatat) {
        SYSARG_3
    } else {
        SYSARG_2
    };
    let address = peek_reg(tracee, RegVersion::Original, sysarg_stat);
    let size = if is_32on64_mode(tracee) {
        SIZEOF_RELEVANT_STRUCT_STAT
    } else {
        std::mem::size_of::<libc::stat>()
    };
    write_data(
        tracee,
        address,
        &final_stat as *const libc::stat as *const u8,
        size as Word,
    )
}

fn handle_statx(tracee: &mut Tracee, state: &mut crate::syscall::statx::StatxSyscallState) -> c_int {
    let path_length = state
        .host_path
        .iter()
        .position(|&byte| byte == 0)
        .unwrap_or(state.host_path.len());
    let path = &state.host_path[..path_length];
    if (state.statx_buf.stx_mask & libc::STATX_NLINK) == 0 {
        return 0;
    }
    let count = get_link_count(path);
    if count < 0 || !is_final_file(path) {
        return 0;
    }
    state.statx_buf.stx_nlink = count as u32;
    state.updated_stats = true;
    let _ = tracee;
    0
}

// ---------------------------------------------------------------------------
// linkat(2) from a deleted /proc/<pid>/fd path.

fn handle_linkat_from_proc_fd(tracee: &mut Tracee) -> c_int {
    let proc_path = match read_c_path(tracee, peek_reg(tracee, RegVersion::Current, SYSARG_2)) {
        Ok(path) if path.len() < 128 && !path.is_empty() => path,
        _ => return 0,
    };
    if compare_paths(&proc_path, b"/proc") != Comparison::Path2IsPrefix {
        return 0;
    }
    let source_path = match readlink_host(&proc_path) {
        Ok(path) => path,
        Err(_) => return 0,
    };
    if source_path.len() < DELETED_SUFFIX.len() || !source_path.ends_with(DELETED_SUFFIX) {
        return 0;
    }
    let stat = match stat_path(&proc_path) {
        Ok(stat) if (stat.st_mode & crate::compat::S_IFMT) == crate::compat::S_IFREG => stat,
        _ => return 0,
    };
    let target_path = match read_c_path(tracee, peek_reg(tracee, RegVersion::Current, SYSARG_4)) {
        Ok(path) if path.len() < PATH_MAX as usize => path,
        _ => return 0,
    };
    let source = match cstring(&proc_path) {
        Some(path) => unsafe { libc::open(path.as_ptr(), libc::O_RDONLY) },
        None => return 0,
    };
    if source < 0 {
        return 0;
    }
    let destination_path = match cstring(&target_path) {
        Some(path) => path,
        None => {
            unsafe { libc::close(source) };
            return 0;
        }
    };
    unsafe { libc::unlink(destination_path.as_ptr()) };
    let destination = unsafe {
        libc::open(
            destination_path.as_ptr(),
            libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL,
            stat.st_mode & 0o777,
        )
    };
    if destination < 0 {
        let status = -errno();
        unsafe { libc::close(source) };
        return if status >= 0 { -libc::EPERM } else { status };
    }
    let mut buffer = [0u8; 4096];
    loop {
        let count = unsafe {
            libc::read(
                source,
                buffer.as_mut_ptr() as *mut libc::c_void,
                buffer.len(),
            )
        };
        if count == 0 {
            break;
        }
        if count < 0 {
            let status = -errno();
            unsafe {
                libc::close(source);
                libc::close(destination);
            }
            return if status >= 0 { -libc::EPERM } else { status };
        }
        let mut written = 0isize;
        while written < count {
            let status = unsafe {
                libc::write(
                    destination,
                    buffer[written as usize..].as_ptr() as *const libc::c_void,
                    (count - written) as usize,
                )
            };
            if status <= 0 {
                let status = -errno();
                unsafe {
                    libc::close(source);
                    libc::close(destination);
                }
                return if status >= 0 { -libc::EPERM } else { status };
            }
            written += status;
        }
    }
    unsafe {
        libc::close(source);
        libc::close(destination);
    }
    1
}

// ---------------------------------------------------------------------------
// Events.

static FILTERED_SYSNUMS: [FilteredSysnum; 20] = [
    FilteredSysnum { value: PR_link, flags: FILTER_SYSEXIT },
    FilteredSysnum { value: PR_linkat, flags: FILTER_SYSEXIT },
    FilteredSysnum { value: PR_unlink, flags: FILTER_SYSEXIT },
    FilteredSysnum { value: PR_unlinkat, flags: FILTER_SYSEXIT },
    FilteredSysnum { value: PR_fstat, flags: FILTER_SYSEXIT },
    FilteredSysnum { value: PR_fstat64, flags: FILTER_SYSEXIT },
    FilteredSysnum { value: PR_fstatat64, flags: FILTER_SYSEXIT },
    FilteredSysnum { value: PR_lstat, flags: FILTER_SYSEXIT },
    FilteredSysnum { value: PR_lstat64, flags: FILTER_SYSEXIT },
    FilteredSysnum { value: PR_newfstatat, flags: FILTER_SYSEXIT },
    FilteredSysnum { value: PR_stat, flags: FILTER_SYSEXIT },
    FilteredSysnum { value: PR_stat64, flags: FILTER_SYSEXIT },
    FilteredSysnum { value: PR_rename, flags: FILTER_SYSEXIT },
    FilteredSysnum { value: PR_renameat, flags: FILTER_SYSEXIT },
    FilteredSysnum { value: PR_renameat2, flags: FILTER_SYSEXIT },
    FilteredSysnum { value: PR_getdents, flags: FILTER_SYSEXIT },
    FilteredSysnum { value: PR_getdents64, flags: FILTER_SYSEXIT },
    FilteredSysnum { value: PR_rmdir, flags: FILTER_SYSEXIT },
    FilteredSysnum { value: PR_void, flags: 0 },
    FILTERED_SYSNUM_END,
];

pub unsafe fn callback(extension: &mut Extension, event: &mut Event) -> c_int {
    match event {
        Event::Initialization(_) => {
            if get_config(extension, true).is_null() {
                return -1;
            }
            0
        }
        Event::GuestPath { .. } => {
            if let Some(config) = get_config(extension, false).as_mut() {
                config.dereferenced_link = [0; PATH_MAX];
            }
            FINAL_HOST_PATH.translating = true;
            FINAL_HOST_PATH.known = false;
            0
        }
        Event::HostPath { path, access } => {
            let path = &**path;
            let access = &**access;
            remember_final_host_path(path, access);
            0
        }
        Event::SymlinkDereferenced { host_path, guest_path } => {
            let host_path = &**host_path;
            let guest_path = &mut **guest_path;
            repair_chain_link(host_path, guest_path);
            remember_dereferenced_link(extension, host_path, guest_path);
            0
        }
        Event::TranslatedPath { path } => translated_path(extension, &mut **path),
        Event::SyscallEnterStart => {
            let tracee = tracee_of(extension);
            if let Some(config) = get_config(extension, false).as_mut() {
                config.pending_link = [0; PATH_MAX];
                config.removed_link = [0; PATH_MAX];
            }
            let _ = tracee;
            0
        }
        Event::SyscallEnterEnd(status) => {
            if *status < 0 {
                return 0;
            }
            let tracee = tracee_of(extension);
            let sysnum = get_sysnum(tracee, RegVersion::Original);
            match sysnum {
                PR_rename => {
                    let status = prepare_rename(tracee, extension, SYSARG_1, SYSARG_2, 0);
                    if status < 0 { status } else { 0 }
                }
                PR_renameat | PR_renameat2 => {
                    let flags = if sysnum == PR_renameat2 {
                        peek_reg(tracee, RegVersion::Current, SYSARG_5)
                    } else {
                        0
                    };
                    let status = prepare_rename(tracee, extension, SYSARG_2, SYSARG_4, flags);
                    if status < 0 { status } else { 0 }
                }
                PR_unlink => {
                    let status = keep_internal_file(tracee, SYSARG_1);
                    if status != 0 {
                        return if status < 0 { status } else { 0 };
                    }
                    let status = remember_removed_link(tracee, extension, SYSARG_1);
                    if status < 0 { status } else { 0 }
                }
                PR_unlinkat => {
                    if (peek_reg(tracee, RegVersion::Current, SYSARG_3) as c_int & libc::AT_REMOVEDIR)
                        != 0
                    {
                        return 0;
                    }
                    let status = keep_internal_file(tracee, SYSARG_2);
                    if status != 0 {
                        return if status < 0 { status } else { 0 };
                    }
                    let status = remember_removed_link(tracee, extension, SYSARG_2);
                    if status < 0 { status } else { 0 }
                }
                PR_link => move_and_symlink_path(tracee, SYSARG_1, SYSARG_2),
                PR_linkat => {
                    if (peek_reg(tracee, RegVersion::Current, SYSARG_5) as c_int
                        & libc::AT_SYMLINK_FOLLOW)
                        != 0
                    {
                        let status = handle_linkat_from_proc_fd(tracee);
                        if status != 0 {
                            if status < 0 {
                                return status;
                            }
                            poke_reg(tracee, SYSARG_RESULT, 0);
                            set_sysnum(tracee, PR_void);
                            return 0;
                        }
                    }
                    move_and_symlink_path(tracee, SYSARG_2, SYSARG_4)
                }
                _ => 0,
            }
        }
        Event::SyscallExitEnd => {
            let tracee = tracee_of(extension);
            handle_sysexit_end(tracee, extension)
        }
        Event::SyscallChainedExit => {
            let tracee = tracee_of(extension);
            let original = get_sysnum(tracee, RegVersion::Original);
            if (original == PR_getdents || original == PR_getdents64)
                && get_sysnum(tracee, RegVersion::Current) == original
            {
                return handle_getdents_exit(tracee);
            }
            0
        }
        Event::StatxSyscall(state) => {
            let tracee = tracee_of(extension);
            handle_statx(tracee, &mut **state)
        }
        Event::ReadlinkProcFd(state) => {
            let state: &mut ReadlinkProcFdState = &mut **state;
            if state.host_path.is_null() {
                return 0;
            }
            let buffer = std::slice::from_raw_parts(state.host_path as *const u8, PATH_MAX);
            let length = buffer.iter().position(|&byte| byte == 0).unwrap_or(PATH_MAX);
            let host_path = &buffer[..length];
            if !is_l2s_file(host_path) {
                return 0;
            }
            if let Some(link) = recall_fd(state.pid, state.fd, host_path) {
                let destination = std::slice::from_raw_parts_mut(state.host_path as *mut u8, PATH_MAX);
                if set_cstr_raw(destination, &link) {
                    state.substituted = true;
                }
            }
            0
        }
        Event::ExecveProcExe(state) => {
            let state: &mut crate::execve::ExecveProcExeState = &mut **state;
            if let Some(link) = l2s_link_to_host_path(extension, &state.host_path) {
                let mut guest_link = link;
                detranslate_path(tracee_of(extension), &mut guest_link, None);
                state.guest_path = guest_link;
                state.substituted = true;
            }
            0
        }
        Event::InheritParent { .. } => 1,
        Event::InheritChild { .. } => 0,
        _ => 0,
    }
}

fn set_cstr_raw(destination: &mut [u8], value: &[u8]) -> bool {
    if value.len() >= destination.len() {
        return false;
    }
    destination[..value.len()].copy_from_slice(value);
    destination[value.len()] = 0;
    true
}
