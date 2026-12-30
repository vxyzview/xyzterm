/*
 * Canonical syscall table: raw syscall numbers per ABI, and the
 * description of how each intercepted syscall carries paths / flags /
 * result buffers.
 */
#include "xyzroot.h"

#include <sys/syscall.h>

int xyz_sc_to_nr(enum xyz_sc_id id)
{
	switch (id) {
#ifdef __NR_open
	case XYZ_SC_open: return __NR_open;
#endif
#ifdef __NR_openat
	case XYZ_SC_openat: return __NR_openat;
#endif
#ifdef __NR_openat2
	case XYZ_SC_openat2: return __NR_openat2;
#endif
#if defined(__LP64__) && defined(__NR_stat)
	case XYZ_SC_stat: return __NR_stat;
#endif
#if defined(__LP64__) && defined(__NR_lstat)
	case XYZ_SC_lstat: return __NR_lstat;
#endif
#if defined(__LP64__) && defined(__NR_fstat)
	case XYZ_SC_fstat: return __NR_fstat;
#endif
#if defined(__NR_newfstatat)
	case XYZ_SC_newfstatat: return __NR_newfstatat;
#elif defined(__NR_fstatat64)
	case XYZ_SC_newfstatat: return __NR_fstatat64;
#endif
#if !defined(__LP64__) && defined(__NR_stat64)
	case XYZ_SC_stat64: return __NR_stat64;
#endif
#if !defined(__LP64__) && defined(__NR_lstat64)
	case XYZ_SC_lstat64: return __NR_lstat64;
#endif
#if !defined(__LP64__) && defined(__NR_fstat64)
	case XYZ_SC_fstat64: return __NR_fstat64;
#endif
#ifdef __NR_statx
	case XYZ_SC_statx: return __NR_statx;
#endif
#ifdef __NR_statfs
	case XYZ_SC_statfs: return __NR_statfs;
#endif
#if !defined(__LP64__) && defined(__NR_statfs64)
	case XYZ_SC_statfs64: return __NR_statfs64;
#endif
#ifdef __NR_access
	case XYZ_SC_access: return __NR_access;
#endif
#ifdef __NR_faccessat
	case XYZ_SC_faccessat: return __NR_faccessat;
#endif
#ifdef __NR_faccessat2
	case XYZ_SC_faccessat2: return __NR_faccessat2;
#endif
#ifdef __NR_readlink
	case XYZ_SC_readlink: return __NR_readlink;
#endif
#ifdef __NR_readlinkat
	case XYZ_SC_readlinkat: return __NR_readlinkat;
#endif
#ifdef __NR_chdir
	case XYZ_SC_chdir: return __NR_chdir;
#endif
#ifdef __NR_fchdir
	case XYZ_SC_fchdir: return __NR_fchdir;
#endif
#ifdef __NR_chmod
	case XYZ_SC_chmod: return __NR_chmod;
#endif
#ifdef __NR_fchmodat
	case XYZ_SC_fchmodat: return __NR_fchmodat;
#endif
#ifdef __NR_fchmodat2
	case XYZ_SC_fchmodat2: return __NR_fchmodat2;
#endif
#if defined(__NR_chown32)
	case XYZ_SC_chown: return __NR_chown32;
#elif defined(__NR_chown)
	case XYZ_SC_chown: return __NR_chown;
#endif
#if defined(__NR_lchown32)
	case XYZ_SC_lchown: return __NR_lchown32;
#elif defined(__NR_lchown)
	case XYZ_SC_lchown: return __NR_lchown;
#endif
#if defined(__NR_fchown32)
	case XYZ_SC_fchown: return __NR_fchown32;
#elif defined(__NR_fchown)
	case XYZ_SC_fchown: return __NR_fchown;
#endif
#ifdef __NR_fchownat
	case XYZ_SC_fchownat: return __NR_fchownat;
#endif
#ifdef __NR_mkdir
	case XYZ_SC_mkdir: return __NR_mkdir;
#endif
#ifdef __NR_mkdirat
	case XYZ_SC_mkdirat: return __NR_mkdirat;
#endif
#ifdef __NR_rmdir
	case XYZ_SC_rmdir: return __NR_rmdir;
#endif
#ifdef __NR_unlink
	case XYZ_SC_unlink: return __NR_unlink;
#endif
#ifdef __NR_unlinkat
	case XYZ_SC_unlinkat: return __NR_unlinkat;
#endif
#ifdef __NR_rename
	case XYZ_SC_rename: return __NR_rename;
#endif
#ifdef __NR_renameat
	case XYZ_SC_renameat: return __NR_renameat;
#endif
#ifdef __NR_renameat2
	case XYZ_SC_renameat2: return __NR_renameat2;
#endif
#ifdef __NR_link
	case XYZ_SC_link: return __NR_link;
#endif
#ifdef __NR_linkat
	case XYZ_SC_linkat: return __NR_linkat;
#endif
#ifdef __NR_symlink
	case XYZ_SC_symlink: return __NR_symlink;
#endif
#ifdef __NR_symlinkat
	case XYZ_SC_symlinkat: return __NR_symlinkat;
#endif
#ifdef __NR_mknod
	case XYZ_SC_mknod: return __NR_mknod;
#endif
#ifdef __NR_mknodat
	case XYZ_SC_mknodat: return __NR_mknodat;
#endif
#ifdef __NR_utime
	case XYZ_SC_utime: return __NR_utime;
#endif
#ifdef __NR_utimes
	case XYZ_SC_utimes: return __NR_utimes;
#endif
#ifdef __NR_futimesat
	case XYZ_SC_futimesat: return __NR_futimesat;
#endif
#ifdef __NR_utimensat
	case XYZ_SC_utimensat: return __NR_utimensat;
#endif
#ifdef __NR_truncate
	case XYZ_SC_truncate: return __NR_truncate;
#endif
#ifdef __NR_execve
	case XYZ_SC_execve: return __NR_execve;
#endif
#ifdef __NR_execveat
	case XYZ_SC_execveat: return __NR_execveat;
#endif
#ifdef __NR_getxattr
	case XYZ_SC_getxattr: return __NR_getxattr;
#endif
#ifdef __NR_lgetxattr
	case XYZ_SC_lgetxattr: return __NR_lgetxattr;
#endif
#ifdef __NR_setxattr
	case XYZ_SC_setxattr: return __NR_setxattr;
#endif
#ifdef __NR_lsetxattr
	case XYZ_SC_lsetxattr: return __NR_lsetxattr;
#endif
#ifdef __NR_listxattr
	case XYZ_SC_listxattr: return __NR_listxattr;
#endif
#ifdef __NR_llistxattr
	case XYZ_SC_llistxattr: return __NR_llistxattr;
#endif
#ifdef __NR_removexattr
	case XYZ_SC_removexattr: return __NR_removexattr;
#endif
#ifdef __NR_lremovexattr
	case XYZ_SC_lremovexattr: return __NR_lremovexattr;
#endif
#ifdef __NR_name_to_handle_at
	case XYZ_SC_name_to_handle_at: return __NR_name_to_handle_at;
#endif
#ifdef __NR_inotify_add_watch
	case XYZ_SC_inotify_add_watch: return __NR_inotify_add_watch;
#endif
#ifdef __NR_fanotify_mark
	case XYZ_SC_fanotify_mark: return __NR_fanotify_mark;
#endif
#if defined(__NR_getuid32)
	case XYZ_SC_getuid: return __NR_getuid32;
#elif defined(__NR_getuid)
	case XYZ_SC_getuid: return __NR_getuid;
#endif
#if defined(__NR_geteuid32)
	case XYZ_SC_geteuid: return __NR_geteuid32;
#elif defined(__NR_geteuid)
	case XYZ_SC_geteuid: return __NR_geteuid;
#endif
#if defined(__NR_getgid32)
	case XYZ_SC_getgid: return __NR_getgid32;
#elif defined(__NR_getgid)
	case XYZ_SC_getgid: return __NR_getgid;
#endif
#if defined(__NR_getegid32)
	case XYZ_SC_getegid: return __NR_getegid32;
#elif defined(__NR_getegid)
	case XYZ_SC_getegid: return __NR_getegid;
#endif
#if defined(__NR_getresuid32)
	case XYZ_SC_getresuid: return __NR_getresuid32;
#elif defined(__NR_getresuid)
	case XYZ_SC_getresuid: return __NR_getresuid;
#endif
#if defined(__NR_getresgid32)
	case XYZ_SC_getresgid: return __NR_getresgid32;
#elif defined(__NR_getresgid)
	case XYZ_SC_getresgid: return __NR_getresgid;
#endif
#if defined(__NR_setuid32)
	case XYZ_SC_setuid: return __NR_setuid32;
#elif defined(__NR_setuid)
	case XYZ_SC_setuid: return __NR_setuid;
#endif
#if defined(__NR_setgid32)
	case XYZ_SC_setgid: return __NR_setgid32;
#elif defined(__NR_setgid)
	case XYZ_SC_setgid: return __NR_setgid;
#endif
#if defined(__NR_setreuid32)
	case XYZ_SC_setreuid: return __NR_setreuid32;
#elif defined(__NR_setreuid)
	case XYZ_SC_setreuid: return __NR_setreuid;
#endif
#if defined(__NR_setregid32)
	case XYZ_SC_setregid: return __NR_setregid32;
#elif defined(__NR_setregid)
	case XYZ_SC_setregid: return __NR_setregid;
#endif
#if defined(__NR_setresuid32)
	case XYZ_SC_setresuid: return __NR_setresuid32;
#elif defined(__NR_setresuid)
	case XYZ_SC_setresuid: return __NR_setresuid;
#endif
#if defined(__NR_setresgid32)
	case XYZ_SC_setresgid: return __NR_setresgid32;
#elif defined(__NR_setresgid)
	case XYZ_SC_setresgid: return __NR_setresgid;
#endif
#if defined(__NR_setfsuid32)
	case XYZ_SC_setfsuid: return __NR_setfsuid32;
#elif defined(__NR_setfsuid)
	case XYZ_SC_setfsuid: return __NR_setfsuid;
#endif
#if defined(__NR_setfsgid32)
	case XYZ_SC_setfsgid: return __NR_setfsgid32;
#elif defined(__NR_setfsgid)
	case XYZ_SC_setfsgid: return __NR_setfsgid;
#endif
#if defined(__NR_setgroups32)
	case XYZ_SC_setgroups: return __NR_setgroups32;
#elif defined(__NR_setgroups)
	case XYZ_SC_setgroups: return __NR_setgroups;
#endif
#ifdef __NR_capget
	case XYZ_SC_capget: return __NR_capget;
#endif
#ifdef __NR_capset
	case XYZ_SC_capset: return __NR_capset;
#endif
#ifdef __NR_getcwd
	case XYZ_SC_getcwd: return __NR_getcwd;
#endif
	default: return -1;
	}
}

int xyz_sc_from_nr(int nr)
{
	switch (nr) {
#ifdef __NR_open
	case __NR_open: return XYZ_SC_open;
#endif
#ifdef __NR_openat
	case __NR_openat: return XYZ_SC_openat;
#endif
#ifdef __NR_openat2
	case __NR_openat2: return XYZ_SC_openat2;
#endif
#if defined(__LP64__) && defined(__NR_stat)
	case __NR_stat: return XYZ_SC_stat;
#endif
#if defined(__LP64__) && defined(__NR_lstat)
	case __NR_lstat: return XYZ_SC_lstat;
#endif
#if defined(__LP64__) && defined(__NR_fstat)
	case __NR_fstat: return XYZ_SC_fstat;
#endif
#if defined(__NR_newfstatat)
	case __NR_newfstatat: return XYZ_SC_newfstatat;
#elif defined(__NR_fstatat64)
	case __NR_fstatat64: return XYZ_SC_newfstatat;
#endif
#if !defined(__LP64__) && defined(__NR_stat64)
	case __NR_stat64: return XYZ_SC_stat64;
#endif
#if !defined(__LP64__) && defined(__NR_lstat64)
	case __NR_lstat64: return XYZ_SC_lstat64;
#endif
#if !defined(__LP64__) && defined(__NR_fstat64)
	case __NR_fstat64: return XYZ_SC_fstat64;
#endif
#ifdef __NR_statx
	case __NR_statx: return XYZ_SC_statx;
#endif
#ifdef __NR_statfs
	case __NR_statfs: return XYZ_SC_statfs;
#endif
#if !defined(__LP64__) && defined(__NR_statfs64)
	case __NR_statfs64: return XYZ_SC_statfs64;
#endif
#ifdef __NR_access
	case __NR_access: return XYZ_SC_access;
#endif
#ifdef __NR_faccessat
	case __NR_faccessat: return XYZ_SC_faccessat;
#endif
#ifdef __NR_faccessat2
	case __NR_faccessat2: return XYZ_SC_faccessat2;
#endif
#ifdef __NR_readlink
	case __NR_readlink: return XYZ_SC_readlink;
#endif
#ifdef __NR_readlinkat
	case __NR_readlinkat: return XYZ_SC_readlinkat;
#endif
#ifdef __NR_chdir
	case __NR_chdir: return XYZ_SC_chdir;
#endif
#ifdef __NR_fchdir
	case __NR_fchdir: return XYZ_SC_fchdir;
#endif
#ifdef __NR_chmod
	case __NR_chmod: return XYZ_SC_chmod;
#endif
#ifdef __NR_fchmodat
	case __NR_fchmodat: return XYZ_SC_fchmodat;
#endif
#ifdef __NR_fchmodat2
	case __NR_fchmodat2: return XYZ_SC_fchmodat2;
#endif
#ifdef __NR_chown32
	case __NR_chown32: return XYZ_SC_chown;
#endif
#ifdef __NR_chown
#if !defined(__NR_chown32) || __NR_chown != __NR_chown32
	case __NR_chown: return XYZ_SC_chown;
#endif
#endif
#ifdef __NR_lchown32
	case __NR_lchown32: return XYZ_SC_lchown;
#endif
#ifdef __NR_lchown
#if !defined(__NR_lchown32) || __NR_lchown != __NR_lchown32
	case __NR_lchown: return XYZ_SC_lchown;
#endif
#endif
#ifdef __NR_fchown32
	case __NR_fchown32: return XYZ_SC_fchown;
#endif
#ifdef __NR_fchown
#if !defined(__NR_fchown32) || __NR_fchown != __NR_fchown32
	case __NR_fchown: return XYZ_SC_fchown;
#endif
#endif
#ifdef __NR_fchownat
	case __NR_fchownat: return XYZ_SC_fchownat;
#endif
#ifdef __NR_mkdir
	case __NR_mkdir: return XYZ_SC_mkdir;
#endif
#ifdef __NR_mkdirat
	case __NR_mkdirat: return XYZ_SC_mkdirat;
#endif
#ifdef __NR_rmdir
	case __NR_rmdir: return XYZ_SC_rmdir;
#endif
#ifdef __NR_unlink
	case __NR_unlink: return XYZ_SC_unlink;
#endif
#ifdef __NR_unlinkat
	case __NR_unlinkat: return XYZ_SC_unlinkat;
#endif
#ifdef __NR_rename
	case __NR_rename: return XYZ_SC_rename;
#endif
#ifdef __NR_renameat
	case __NR_renameat: return XYZ_SC_renameat;
#endif
#ifdef __NR_renameat2
	case __NR_renameat2: return XYZ_SC_renameat2;
#endif
#ifdef __NR_link
	case __NR_link: return XYZ_SC_link;
#endif
#ifdef __NR_linkat
	case __NR_linkat: return XYZ_SC_linkat;
#endif
#ifdef __NR_symlink
	case __NR_symlink: return XYZ_SC_symlink;
#endif
#ifdef __NR_symlinkat
	case __NR_symlinkat: return XYZ_SC_symlinkat;
#endif
#ifdef __NR_mknod
	case __NR_mknod: return XYZ_SC_mknod;
#endif
#ifdef __NR_mknodat
	case __NR_mknodat: return XYZ_SC_mknodat;
#endif
#ifdef __NR_utime
	case __NR_utime: return XYZ_SC_utime;
#endif
#ifdef __NR_utimes
	case __NR_utimes: return XYZ_SC_utimes;
#endif
#ifdef __NR_futimesat
	case __NR_futimesat: return XYZ_SC_futimesat;
#endif
#ifdef __NR_utimensat
	case __NR_utimensat: return XYZ_SC_utimensat;
#endif
#ifdef __NR_truncate
	case __NR_truncate: return XYZ_SC_truncate;
#endif
#ifdef __NR_execve
	case __NR_execve: return XYZ_SC_execve;
#endif
#ifdef __NR_execveat
	case __NR_execveat: return XYZ_SC_execveat;
#endif
#ifdef __NR_getxattr
	case __NR_getxattr: return XYZ_SC_getxattr;
#endif
#ifdef __NR_lgetxattr
	case __NR_lgetxattr: return XYZ_SC_lgetxattr;
#endif
#ifdef __NR_setxattr
	case __NR_setxattr: return XYZ_SC_setxattr;
#endif
#ifdef __NR_lsetxattr
	case __NR_lsetxattr: return XYZ_SC_lsetxattr;
#endif
#ifdef __NR_listxattr
	case __NR_listxattr: return XYZ_SC_listxattr;
#endif
#ifdef __NR_llistxattr
	case __NR_llistxattr: return XYZ_SC_llistxattr;
#endif
#ifdef __NR_removexattr
	case __NR_removexattr: return XYZ_SC_removexattr;
#endif
#ifdef __NR_lremovexattr
	case __NR_lremovexattr: return XYZ_SC_lremovexattr;
#endif
#ifdef __NR_name_to_handle_at
	case __NR_name_to_handle_at: return XYZ_SC_name_to_handle_at;
#endif
#ifdef __NR_inotify_add_watch
	case __NR_inotify_add_watch: return XYZ_SC_inotify_add_watch;
#endif
#ifdef __NR_fanotify_mark
	case __NR_fanotify_mark: return XYZ_SC_fanotify_mark;
#endif
#ifdef __NR_getuid32
	case __NR_getuid32: return XYZ_SC_getuid;
#endif
#ifdef __NR_getuid
#if !defined(__NR_getuid32) || __NR_getuid != __NR_getuid32
	case __NR_getuid: return XYZ_SC_getuid;
#endif
#endif
#ifdef __NR_geteuid32
	case __NR_geteuid32: return XYZ_SC_geteuid;
#endif
#ifdef __NR_geteuid
#if !defined(__NR_geteuid32) || __NR_geteuid != __NR_geteuid32
	case __NR_geteuid: return XYZ_SC_geteuid;
#endif
#endif
#ifdef __NR_getgid32
	case __NR_getgid32: return XYZ_SC_getgid;
#endif
#ifdef __NR_getgid
#if !defined(__NR_getgid32) || __NR_getgid != __NR_getgid32
	case __NR_getgid: return XYZ_SC_getgid;
#endif
#endif
#ifdef __NR_getegid32
	case __NR_getegid32: return XYZ_SC_getegid;
#endif
#ifdef __NR_getegid
#if !defined(__NR_getegid32) || __NR_getegid != __NR_getegid32
	case __NR_getegid: return XYZ_SC_getegid;
#endif
#endif
#ifdef __NR_getresuid32
	case __NR_getresuid32: return XYZ_SC_getresuid;
#endif
#ifdef __NR_getresuid
#if !defined(__NR_getresuid32) || __NR_getresuid != __NR_getresuid32
	case __NR_getresuid: return XYZ_SC_getresuid;
#endif
#endif
#ifdef __NR_getresgid32
	case __NR_getresgid32: return XYZ_SC_getresgid;
#endif
#ifdef __NR_getresgid
#if !defined(__NR_getresgid32) || __NR_getresgid != __NR_getresgid32
	case __NR_getresgid: return XYZ_SC_getresgid;
#endif
#endif
#ifdef __NR_setuid32
	case __NR_setuid32: return XYZ_SC_setuid;
#endif
#ifdef __NR_setuid
#if !defined(__NR_setuid32) || __NR_setuid != __NR_setuid32
	case __NR_setuid: return XYZ_SC_setuid;
#endif
#endif
#ifdef __NR_setgid32
	case __NR_setgid32: return XYZ_SC_setgid;
#endif
#ifdef __NR_setgid
#if !defined(__NR_setgid32) || __NR_setgid != __NR_setgid32
	case __NR_setgid: return XYZ_SC_setgid;
#endif
#endif
#ifdef __NR_setreuid32
	case __NR_setreuid32: return XYZ_SC_setreuid;
#endif
#ifdef __NR_setreuid
#if !defined(__NR_setreuid32) || __NR_setreuid != __NR_setreuid32
	case __NR_setreuid: return XYZ_SC_setreuid;
#endif
#endif
#ifdef __NR_setregid32
	case __NR_setregid32: return XYZ_SC_setregid;
#endif
#ifdef __NR_setregid
#if !defined(__NR_setregid32) || __NR_setregid != __NR_setregid32
	case __NR_setregid: return XYZ_SC_setregid;
#endif
#endif
#ifdef __NR_setresuid32
	case __NR_setresuid32: return XYZ_SC_setresuid;
#endif
#ifdef __NR_setresuid
#if !defined(__NR_setresuid32) || __NR_setresuid != __NR_setresuid32
	case __NR_setresuid: return XYZ_SC_setresuid;
#endif
#endif
#ifdef __NR_setresgid32
	case __NR_setresgid32: return XYZ_SC_setresgid;
#endif
#ifdef __NR_setresgid
#if !defined(__NR_setresgid32) || __NR_setresgid != __NR_setresgid32
	case __NR_setresgid: return XYZ_SC_setresgid;
#endif
#endif
#ifdef __NR_setfsuid32
	case __NR_setfsuid32: return XYZ_SC_setfsuid;
#endif
#ifdef __NR_setfsuid
#if !defined(__NR_setfsuid32) || __NR_setfsuid != __NR_setfsuid32
	case __NR_setfsuid: return XYZ_SC_setfsuid;
#endif
#endif
#ifdef __NR_setfsgid32
	case __NR_setfsgid32: return XYZ_SC_setfsgid;
#endif
#ifdef __NR_setfsgid
#if !defined(__NR_setfsgid32) || __NR_setfsgid != __NR_setfsgid32
	case __NR_setfsgid: return XYZ_SC_setfsgid;
#endif
#endif
#ifdef __NR_setgroups32
	case __NR_setgroups32: return XYZ_SC_setgroups;
#endif
#ifdef __NR_setgroups
#if !defined(__NR_setgroups32) || __NR_setgroups != __NR_setgroups32
	case __NR_setgroups: return XYZ_SC_setgroups;
#endif
#endif
#ifdef __NR_capget
	case __NR_capget: return XYZ_SC_capget;
#endif
#ifdef __NR_capset
	case __NR_capset: return XYZ_SC_capset;
#endif
#ifdef __NR_getcwd
	case __NR_getcwd: return XYZ_SC_getcwd;
#endif
	default: return -1;
	}
}

int xyz_sc_next_filter_nr(int index)
{
	if (index < 0 || index >= XYZ_SC_COUNT)
		return -1;
	return xyz_sc_to_nr((enum xyz_sc_id)index);
}

/*
 * Per-syscall description.  dirfd_arg entries of -1 mean the syscall has no
 * dirfd (the path is relative to the process cwd when not absolute).
 */
static const struct xyz_sc_info g_sc_info[XYZ_SC_COUNT] = {
	[XYZ_SC_open] = {
		.npaths = 1, .path_arg = { 0, -1 }, .dirfd_arg = { -1, -1 },
		.follow = { XYZ_FOLLOW_OPEN, 0 }, .flags_arg = { 1, -1 },
	},
	[XYZ_SC_openat] = {
		.npaths = 1, .path_arg = { 1, -1 }, .dirfd_arg = { 0, -1 },
		.follow = { XYZ_FOLLOW_OPEN, 0 }, .flags_arg = { 2, -1 },
	},
	[XYZ_SC_openat2] = {
		.npaths = 1, .path_arg = { 1, -1 }, .dirfd_arg = { 0, -1 },
		.follow = { XYZ_FOLLOW_OPEN, 0 }, .flags_arg = { 2, -1 },
	},
	[XYZ_SC_stat] = {
		.npaths = 1, .path_arg = { 0, -1 }, .dirfd_arg = { -1, -1 },
		.follow = { XYZ_FOLLOW_YES, 0 }, .post = XYZ_POST_STAT,
		.buf_arg = 1,
	},
	[XYZ_SC_lstat] = {
		.npaths = 1, .path_arg = { 0, -1 }, .dirfd_arg = { -1, -1 },
		.follow = { XYZ_FOLLOW_NO, 0 }, .post = XYZ_POST_STAT,
		.buf_arg = 1,
	},
	[XYZ_SC_fstat] = {
		.post = XYZ_POST_STAT, .buf_arg = 1,
	},
	[XYZ_SC_newfstatat] = {
		.npaths = 1, .path_arg = { 1, -1 }, .dirfd_arg = { 0, -1 },
		.follow = { XYZ_FOLLOW_FLAGS, 0 }, .flags_arg = { 3, -1 },
		.post = XYZ_POST_STAT, .buf_arg = 2,
	},
	[XYZ_SC_stat64] = {
		.npaths = 1, .path_arg = { 0, -1 }, .dirfd_arg = { -1, -1 },
		.follow = { XYZ_FOLLOW_YES, 0 }, .post = XYZ_POST_STAT,
		.buf_arg = 1,
	},
	[XYZ_SC_lstat64] = {
		.npaths = 1, .path_arg = { 0, -1 }, .dirfd_arg = { -1, -1 },
		.follow = { XYZ_FOLLOW_NO, 0 }, .post = XYZ_POST_STAT,
		.buf_arg = 1,
	},
	[XYZ_SC_fstat64] = {
		.post = XYZ_POST_STAT, .buf_arg = 1,
	},
	[XYZ_SC_statx] = {
		.npaths = 1, .path_arg = { 1, -1 }, .dirfd_arg = { 0, -1 },
		.follow = { XYZ_FOLLOW_FLAGS, 0 }, .flags_arg = { 2, -1 },
		.post = XYZ_POST_STATX, .buf_arg = 4,
	},
	[XYZ_SC_statfs] = {
		.npaths = 1, .path_arg = { 0, -1 }, .dirfd_arg = { -1, -1 },
		.follow = { XYZ_FOLLOW_YES, 0 },
	},
	[XYZ_SC_statfs64] = {
		.npaths = 1, .path_arg = { 0, -1 }, .dirfd_arg = { -1, -1 },
		.follow = { XYZ_FOLLOW_YES, 0 },
	},
	[XYZ_SC_access] = {
		.npaths = 1, .path_arg = { 0, -1 }, .dirfd_arg = { -1, -1 },
		.follow = { XYZ_FOLLOW_YES, 0 },
	},
	[XYZ_SC_faccessat] = {
		.npaths = 1, .path_arg = { 1, -1 }, .dirfd_arg = { 0, -1 },
		.follow = { XYZ_FOLLOW_YES, 0 },
	},
	[XYZ_SC_faccessat2] = {
		.npaths = 1, .path_arg = { 1, -1 }, .dirfd_arg = { 0, -1 },
		.follow = { XYZ_FOLLOW_FLAGS, 0 }, .flags_arg = { 3, -1 },
	},
	[XYZ_SC_readlink] = {
		.npaths = 1, .path_arg = { 0, -1 }, .dirfd_arg = { -1, -1 },
		.follow = { XYZ_FOLLOW_NO, 0 }, .post = XYZ_POST_READLINK,
		.buf_arg = 1, .readlink_size_arg = 2,
	},
	[XYZ_SC_readlinkat] = {
		.npaths = 1, .path_arg = { 1, -1 }, .dirfd_arg = { 0, -1 },
		.follow = { XYZ_FOLLOW_NO, 0 }, .post = XYZ_POST_READLINK,
		.buf_arg = 2, .readlink_size_arg = 3,
	},
	[XYZ_SC_chdir] = {
		.npaths = 1, .path_arg = { 0, -1 }, .dirfd_arg = { -1, -1 },
		.follow = { XYZ_FOLLOW_YES, 0 }, .invalidates_cwd = 1,
	},
	[XYZ_SC_fchdir] = {
		.invalidates_cwd = 1,
	},
	[XYZ_SC_chmod] = {
		.npaths = 1, .path_arg = { 0, -1 }, .dirfd_arg = { -1, -1 },
		.follow = { XYZ_FOLLOW_YES, 0 },
	},
	[XYZ_SC_fchmodat] = {
		.npaths = 1, .path_arg = { 1, -1 }, .dirfd_arg = { 0, -1 },
		.follow = { XYZ_FOLLOW_YES, 0 },
	},
	[XYZ_SC_fchmodat2] = {
		.npaths = 1, .path_arg = { 1, -1 }, .dirfd_arg = { 0, -1 },
		.follow = { XYZ_FOLLOW_FLAGS, 0 }, .flags_arg = { 3, -1 },
	},
	[XYZ_SC_chown] = { .fake_skip = 1 },
	[XYZ_SC_lchown] = { .fake_skip = 1 },
	[XYZ_SC_fchown] = { .fake_skip = 1 },
	[XYZ_SC_fchownat] = { .fake_skip = 1 },
	[XYZ_SC_mkdir] = {
		.npaths = 1, .path_arg = { 0, -1 }, .dirfd_arg = { -1, -1 },
		.follow = { XYZ_FOLLOW_NO, 0 }, .invalidates = 1,
	},
	[XYZ_SC_mkdirat] = {
		.npaths = 1, .path_arg = { 1, -1 }, .dirfd_arg = { 0, -1 },
		.follow = { XYZ_FOLLOW_NO, 0 }, .invalidates = 1,
	},
	[XYZ_SC_rmdir] = {
		.npaths = 1, .path_arg = { 0, -1 }, .dirfd_arg = { -1, -1 },
		.follow = { XYZ_FOLLOW_NO, 0 }, .invalidates = 1,
	},
	[XYZ_SC_unlink] = {
		.npaths = 1, .path_arg = { 0, -1 }, .dirfd_arg = { -1, -1 },
		.follow = { XYZ_FOLLOW_NO, 0 }, .invalidates = 1,
	},
	[XYZ_SC_unlinkat] = {
		.npaths = 1, .path_arg = { 1, -1 }, .dirfd_arg = { 0, -1 },
		.follow = { XYZ_FOLLOW_NO, 0 }, .invalidates = 1,
	},
	[XYZ_SC_rename] = {
		.npaths = 2, .path_arg = { 0, 1 }, .dirfd_arg = { -1, -1 },
		.follow = { XYZ_FOLLOW_NO, XYZ_FOLLOW_NO }, .invalidates = 1,
	},
	[XYZ_SC_renameat] = {
		.npaths = 2, .path_arg = { 1, 3 }, .dirfd_arg = { 0, 2 },
		.follow = { XYZ_FOLLOW_NO, XYZ_FOLLOW_NO }, .invalidates = 1,
	},
	[XYZ_SC_renameat2] = {
		.npaths = 2, .path_arg = { 1, 3 }, .dirfd_arg = { 0, 2 },
		.follow = { XYZ_FOLLOW_NO, XYZ_FOLLOW_NO }, .invalidates = 1,
	},
	[XYZ_SC_link] = {
		.npaths = 2, .path_arg = { 0, 1 }, .dirfd_arg = { -1, -1 },
		.follow = { XYZ_FOLLOW_NO, XYZ_FOLLOW_NO }, .invalidates = 1,
	},
	[XYZ_SC_linkat] = {
		.npaths = 2, .path_arg = { 1, 3 }, .dirfd_arg = { 0, 2 },
		.follow = { XYZ_FOLLOW_LINKAT, XYZ_FOLLOW_NO },
		.flags_arg = { 4, -1 }, .invalidates = 1,
	},
	[XYZ_SC_symlink] = {
		.npaths = 1, .path_arg = { 1, -1 }, .dirfd_arg = { -1, -1 },
		.follow = { XYZ_FOLLOW_NO, 0 }, .invalidates = 1,
	},
	[XYZ_SC_symlinkat] = {
		.npaths = 1, .path_arg = { 2, -1 }, .dirfd_arg = { 1, -1 },
		.follow = { XYZ_FOLLOW_NO, 0 }, .invalidates = 1,
	},
	[XYZ_SC_mknod] = {
		.npaths = 1, .path_arg = { 0, -1 }, .dirfd_arg = { -1, -1 },
		.follow = { XYZ_FOLLOW_NO, 0 }, .invalidates = 1,
	},
	[XYZ_SC_mknodat] = {
		.npaths = 1, .path_arg = { 1, -1 }, .dirfd_arg = { 0, -1 },
		.follow = { XYZ_FOLLOW_NO, 0 }, .invalidates = 1,
	},
	[XYZ_SC_utime] = {
		.npaths = 1, .path_arg = { 0, -1 }, .dirfd_arg = { -1, -1 },
		.follow = { XYZ_FOLLOW_YES, 0 },
	},
	[XYZ_SC_utimes] = {
		.npaths = 1, .path_arg = { 0, -1 }, .dirfd_arg = { -1, -1 },
		.follow = { XYZ_FOLLOW_YES, 0 },
	},
	[XYZ_SC_futimesat] = {
		.npaths = 1, .path_arg = { 1, -1 }, .dirfd_arg = { 0, -1 },
		.follow = { XYZ_FOLLOW_YES, 0 },
	},
	[XYZ_SC_utimensat] = {
		.npaths = 1, .path_arg = { 1, -1 }, .dirfd_arg = { 0, -1 },
		.follow = { XYZ_FOLLOW_FLAGS, 0 }, .flags_arg = { 3, -1 },
	},
	[XYZ_SC_truncate] = {
		.npaths = 1, .path_arg = { 0, -1 }, .dirfd_arg = { -1, -1 },
		.follow = { XYZ_FOLLOW_YES, 0 },
	},
	[XYZ_SC_execve] = {
		.npaths = 1, .path_arg = { 0, -1 }, .dirfd_arg = { -1, -1 },
		.follow = { XYZ_FOLLOW_YES, 0 }, .is_exec = 1,
	},
	[XYZ_SC_execveat] = {
		.npaths = 1, .path_arg = { 1, -1 }, .dirfd_arg = { 0, -1 },
		.follow = { XYZ_FOLLOW_FLAGS, 0 },
		.flags_arg = { 4, -1 }, .is_exec = 1,
	},
	[XYZ_SC_getxattr] = {
		.npaths = 1, .path_arg = { 0, -1 }, .dirfd_arg = { -1, -1 },
		.follow = { XYZ_FOLLOW_YES, 0 },
	},
	[XYZ_SC_lgetxattr] = {
		.npaths = 1, .path_arg = { 0, -1 }, .dirfd_arg = { -1, -1 },
		.follow = { XYZ_FOLLOW_NO, 0 },
	},
	[XYZ_SC_setxattr] = {
		.npaths = 1, .path_arg = { 0, -1 }, .dirfd_arg = { -1, -1 },
		.follow = { XYZ_FOLLOW_YES, 0 },
	},
	[XYZ_SC_lsetxattr] = {
		.npaths = 1, .path_arg = { 0, -1 }, .dirfd_arg = { -1, -1 },
		.follow = { XYZ_FOLLOW_NO, 0 },
	},
	[XYZ_SC_listxattr] = {
		.npaths = 1, .path_arg = { 0, -1 }, .dirfd_arg = { -1, -1 },
		.follow = { XYZ_FOLLOW_YES, 0 },
	},
	[XYZ_SC_llistxattr] = {
		.npaths = 1, .path_arg = { 0, -1 }, .dirfd_arg = { -1, -1 },
		.follow = { XYZ_FOLLOW_NO, 0 },
	},
	[XYZ_SC_removexattr] = {
		.npaths = 1, .path_arg = { 0, -1 }, .dirfd_arg = { -1, -1 },
		.follow = { XYZ_FOLLOW_YES, 0 },
	},
	[XYZ_SC_lremovexattr] = {
		.npaths = 1, .path_arg = { 0, -1 }, .dirfd_arg = { -1, -1 },
		.follow = { XYZ_FOLLOW_NO, 0 },
	},
	[XYZ_SC_name_to_handle_at] = {
		.npaths = 1, .path_arg = { 1, -1 }, .dirfd_arg = { 0, -1 },
		.follow = { XYZ_FOLLOW_AT_FOLLOW, 0 },
		.flags_arg = { 4, -1 },
	},
	[XYZ_SC_inotify_add_watch] = {
		.npaths = 1, .path_arg = { 1, -1 }, .dirfd_arg = { -1, -1 },
		.follow = { XYZ_FOLLOW_INOTIFY, 0 },
		.flags_arg = { 2, -1 },
	},
	[XYZ_SC_fanotify_mark] = {
		.npaths = 1, .path_arg = { 4, -1 }, .dirfd_arg = { 3, -1 },
		.follow = { XYZ_FOLLOW_FANOTIFY, 0 },
		.flags_arg = { 1, -1 },
	},
	[XYZ_SC_getuid] = { .post = XYZ_POST_RET0 },
	[XYZ_SC_geteuid] = { .post = XYZ_POST_RET0 },
	[XYZ_SC_getgid] = { .post = XYZ_POST_RET0 },
	[XYZ_SC_getegid] = { .post = XYZ_POST_RET0 },
	[XYZ_SC_getresuid] = { .post = XYZ_POST_GETRES },
	[XYZ_SC_getresgid] = { .post = XYZ_POST_GETRES },
	[XYZ_SC_setuid] = { .fake_skip = 1 },
	[XYZ_SC_setgid] = { .fake_skip = 1 },
	[XYZ_SC_setreuid] = { .fake_skip = 1 },
	[XYZ_SC_setregid] = { .fake_skip = 1 },
	[XYZ_SC_setresuid] = { .fake_skip = 1 },
	[XYZ_SC_setresgid] = { .fake_skip = 1 },
	[XYZ_SC_setfsuid] = { .fake_skip = 1 },
	[XYZ_SC_setfsgid] = { .fake_skip = 1 },
	[XYZ_SC_setgroups] = { .fake_skip = 1 },
	[XYZ_SC_capget] = { .post = XYZ_POST_CAPGET },
	[XYZ_SC_capset] = { .fake_skip = 1 },
	[XYZ_SC_getcwd] = { .post = XYZ_POST_GETCWD },
};

const struct xyz_sc_info *xyz_sc_info(enum xyz_sc_id id)
{
	if (id < 0 || id >= XYZ_SC_COUNT)
		return NULL;
	return &g_sc_info[id];
}
