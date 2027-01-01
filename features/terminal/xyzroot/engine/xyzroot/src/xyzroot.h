/*
 * xyzroot - a clean-room, rootless chroot engine for Android.
 *
 * Shared declarations.  The engine is a normal user-space process: it
 * forks a guest, traces it with ptrace and intercepts only the syscalls
 * that need path translation or identity faking.  A seccomp-BPF filter
 * narrows the ptrace stops to those syscalls on kernels that allow it;
 * when seccomp cannot be installed the engine transparently falls back to
 * tracing every syscall.
 */
#ifndef XYZROOT_H
#define XYZROOT_H

#ifndef _GNU_SOURCE
#define _GNU_SOURCE
#endif

#include <errno.h>
#include <fcntl.h>
#include <limits.h>
#include <signal.h>
#include <stdarg.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <sys/types.h>
#include <unistd.h>

#define XYZ_PATH_MAX 4096
#define XYZ_MAX_BINDS 64
#define XYZ_MAX_TIDS 1024
#define XYZ_CACHE_SIZE 4096
#define XYZ_CACHE_KEY_MAX 1024
#define XYZ_SCRATCH_BYTES (256 * 1024)

struct xyz_scratch;
struct xyz_scratch *xyz_scratch_new(void);
void xyz_scratch_free(struct xyz_scratch *sc);
struct xyz_scratch *xyz_main_scratch(void);
void xyz_scratch_reset(struct xyz_scratch *sc);
void *xyz_scratch_alloc(struct xyz_scratch *sc, size_t n);

/* ------------------------------------------------------------------ */
/* Virtual filesystem                                                */
/* ------------------------------------------------------------------ */

struct xyz_bind {
	char src[XYZ_PATH_MAX];	/* canonical host absolute path */
	char dst[XYZ_PATH_MAX];	/* normalised guest absolute path */
	int  src_len;
	int  dst_len;
	int  ro;
	int  passthrough;		/* system mount: kernel resolves the rest */
};

struct xyz_rootfs {
	char host[XYZ_PATH_MAX];	/* canonical host path of the rootfs */
	int  host_len;
	struct xyz_bind binds[XYZ_MAX_BINDS];
	int  nbinds;
};

struct xyz_resolved {
	int  loc;			/* -1 rootfs, >= 0 bind index */
	int  passthrough;
	char host[XYZ_PATH_MAX];	/* absolute host path */
};

extern struct xyz_rootfs xyz_root;

int xyz_path_init(const char *rootfs, char *err, size_t errcap);
int xyz_bind_add(const char *spec, char *err, size_t errcap);
int xyz_resolve(const char *cwd_guest, const char *path, int follow_final,
		 struct xyz_resolved *out, struct xyz_scratch *sc);
int xyz_map_host_to_guest(const char *host, char *guest, size_t cap);
void xyz_normalize_guest(const char *in, char *out, size_t cap,
			  struct xyz_scratch *sc);
void xyz_cache_clear(void);
void xyz_cache_after_fork(pid_t pid, int unstable);

/* ------------------------------------------------------------------ */
/* Syscall table                                                      */
/* ------------------------------------------------------------------ */

#define XYZ_SC_LIST(X) \
	X(open) X(openat) X(openat2) \
	X(stat) X(lstat) X(fstat) X(newfstatat) \
	X(statx) X(statfs) \
	X(access) X(faccessat) X(faccessat2) \
	X(readlink) X(readlinkat) \
	X(chdir) X(fchdir) \
	X(chmod) X(fchmodat) X(fchmodat2) \
	X(chown) X(lchown) X(fchown) X(fchownat) \
	X(mkdir) X(mkdirat) X(rmdir) X(unlink) X(unlinkat) \
	X(rename) X(renameat) X(renameat2) X(link) X(linkat) \
	X(symlink) X(symlinkat) \
	X(mknod) X(mknodat) \
	X(utime) X(utimes) X(futimesat) X(utimensat) X(truncate) \
	X(execve) X(execveat) \
	X(getxattr) X(lgetxattr) X(setxattr) X(lsetxattr) \
	X(listxattr) X(llistxattr) X(removexattr) X(lremovexattr) \
	X(name_to_handle_at) X(inotify_add_watch) X(fanotify_mark) \
	X(getuid) X(geteuid) X(getgid) X(getegid) \
	X(getresuid) X(getresgid) \
	X(setuid) X(setgid) X(setreuid) X(setregid) \
	X(setresuid) X(setresgid) X(setfsuid) X(setfsgid) \
	X(setgroups) X(capget) X(capset) X(getcwd)

enum xyz_sc_id {
#define XYZ_SC_ENUM(name) XYZ_SC_##name,
	XYZ_SC_LIST(XYZ_SC_ENUM)
#undef XYZ_SC_ENUM
	XYZ_SC_COUNT
};

enum xyz_follow {
	XYZ_FOLLOW_NO = 0,
	XYZ_FOLLOW_YES = 1,
	XYZ_FOLLOW_OPEN = 2,		/* follow unless O_NOFOLLOW / O_CREAT|O_EXCL */
	XYZ_FOLLOW_FLAGS = 3,		/* follow unless AT_SYMLINK_NOFOLLOW */
	XYZ_FOLLOW_LINKAT = 4,	/* follow if AT_SYMLINK_FOLLOW */
	XYZ_FOLLOW_AT_FOLLOW = 5,	/* follow if AT_SYMLINK_FOLLOW */
	XYZ_FOLLOW_INOTIFY = 6,	/* follow unless IN_DONT_FOLLOW */
	XYZ_FOLLOW_FANOTIFY = 7,	/* follow unless FAN_MARK_DONT_FOLLOW */
};

enum xyz_post {
	XYZ_POST_NONE = 0,
	XYZ_POST_STAT,
	XYZ_POST_STATX,
	XYZ_POST_GETCWD,
	XYZ_POST_READLINK,
	XYZ_POST_RET0,
	XYZ_POST_GETRES,
	XYZ_POST_CAPGET,
};

struct xyz_sc_info {
	signed char npaths;
	signed char path_arg[2];
	signed char dirfd_arg[2];	/* -1 means no dirfd (AT_FDCWD) */
	signed char follow[2];
	signed char flags_arg[2];	/* flags for OPEN/FLAGS/LINKAT modes */
	signed char post;
	signed char buf_arg;
	signed char readlink_size_arg;
	signed char fake_skip;		/* skip syscall, return 0 */
	signed char is_exec;
	signed char invalidates;	/* may change path resolution */
	signed char invalidates_cwd;
};

const struct xyz_sc_info *xyz_sc_info(enum xyz_sc_id id);
int xyz_sc_from_nr(int nr);
int xyz_sc_to_nr(enum xyz_sc_id id);
int xyz_sc_next_filter_nr(int index);	/* -1 when exhausted */

/* ------------------------------------------------------------------ */
/* Architecture layer                                                 */
/* ------------------------------------------------------------------ */

/* Defined in arch.h (register access per ABI). */

/* ------------------------------------------------------------------ */
/* Tracee memory                                                      */
/* ------------------------------------------------------------------ */

int xyz_mem_read(pid_t tid, unsigned long addr, void *buf, size_t len);
int xyz_mem_write(pid_t tid, unsigned long addr, const void *buf, size_t len);
int xyz_read_cstr(pid_t tid, unsigned long addr, char *out, size_t cap,
		   size_t *len_out);
int xyz_write_scratch(pid_t tid, unsigned long sp, const void *data,
		       size_t len, size_t align, unsigned long *addr_out);
void xyz_patch_stat(pid_t tid, unsigned long addr, int kind,
		     const char *host_path);
int xyz_patch_statx(pid_t tid, unsigned long addr, const char *host_path);
int xyz_emulated_link_extra(const char *host_path);

/* ------------------------------------------------------------------ */
/* Seccomp filter                                                     */
/* ------------------------------------------------------------------ */

struct sock_filter;
struct xyz_ip_range {
	unsigned long start;
	unsigned long end;
};
int xyz_filter_build(struct sock_filter *prog, int max);
int xyz_filter_install(void);
int xyz_filter_build_mode(struct sock_filter *prog, int max, int use_trap,
			   const struct xyz_ip_range *ranges, int nranges);
int xyz_filter_install_mode(int use_trap, const struct xyz_ip_range *ranges,
			     int nranges);

/* ------------------------------------------------------------------ */
/* ELF / script inspection                                             */
/* ------------------------------------------------------------------ */

/* Returns 1 if the file is a script and fills interp/arg; returns 2 if it is
 * an ELF with PT_INTERP and fills interp; 0 otherwise, negative on error. */
int xyz_inspect_exec(const char *host_path, char *interp, size_t interp_cap,
		      char *script_arg, size_t script_arg_cap);
int xyz_shebang_fd(int fd, char *interp, size_t interp_cap,
		    char *script_arg, size_t script_arg_cap);

/* ------------------------------------------------------------------ */
/* In-process (no-ptrace) mode and ELF loader                         */
/* ------------------------------------------------------------------ */

extern int xyz_systrap_active;
extern int xyz_mem_self;
extern pid_t xyz_mem_self_pid;
int xyz_is_engine_ip(unsigned long ip);
int xyz_mem_enable_direct(void);
void xyz_mem_disable_direct(void);
int xyz_mem_direct_active(void);
void xyz_mem_after_fork(void);
void xyz_mem_restore_fault_handlers(void);
extern char xyz_self_exe_host[XYZ_PATH_MAX];
extern char xyz_self_exe_guest[XYZ_PATH_MAX];

int xyz_try_systrap_main(const char *cmd, char **guest_argv);
int xyz_stop_other_threads(void);
int xyz_loader_prepare(const char *host_path, const char *guest_path,
			char *const argv[], char *const envp[],
			unsigned long *entry_out, unsigned long *sp_out,
			pid_t loader_tid, struct xyz_scratch *sc);
int xyz_loader_exec(const char *host_path, const char *guest_path,
		     char *const argv[], char *const envp[]);
void xyz_jump_to_guest(unsigned long entry, unsigned long sp)
	__attribute__((noreturn));

/* ------------------------------------------------------------------ */
/* Logging                                                             */
/* ------------------------------------------------------------------ */

void xyz_log(const char *fmt, ...);
extern int xyz_debug;
#define XYZ_DBG(...) do { if (xyz_debug) xyz_log(__VA_ARGS__); } while (0)
void xyz_log_errno(const char *what, int err);

/* ------------------------------------------------------------------ */
/* Trace state (trace.c)                                              */
/* ------------------------------------------------------------------ */

int xyz_trace_main(pid_t child, int status_fd, int go_fd);

#endif
