/*
 * ptrace supervisor and syscall interception.
 *
 * Execution modes:
 *   1. MODE_SYSTRAP: the engine loads the guest in-process and handles
 *      intercepted syscalls in an in-process SIGSYS handler (seccomp
 *      RET_TRAP).  There is no ptrace attachment at all.
 *   2. MODE_SECCOMP: the child has our seccomp-BPF filter installed, so the
 *      kernel only stops it (PTRACE_EVENT_SECCOMP) on syscalls in our table.
 *      Non-path syscalls run with zero ptrace overhead.
 *   3. MODE_PTRACE: seccomp could not be installed; every syscall is traced
 *      with PTRACE_SYSCALL.  Still correct, just slower.
 *   4. MODE_NESTED: the engine itself is running inside another seccomp
 *      RET_TRAP sandbox that intercepts our tracee's syscalls.  The engine
 *      forwards SIGSYS and re-applies its translated arguments at the
 *      signal-delivery stop so the outer handler emulates the syscall.
 */
#include "xyzroot.h"
#include "arch.h"

#include <dirent.h>
#include <elf.h>
#include <fcntl.h>
#include <limits.h>
#include <sched.h>
#include <signal.h>
#include <sys/mman.h>
#include <sys/ptrace.h>
#include <sys/syscall.h>
#include <sys/uio.h>
#include <sys/utsname.h>
#include <sys/wait.h>
#include <time.h>

extern char **environ;

int xyz_use_fsgsbase;

#ifndef SYS_SECCOMP
#define SYS_SECCOMP 1
#endif
#ifndef IN_DONT_FOLLOW
#define IN_DONT_FOLLOW 0x02000000
#endif
#ifndef FAN_MARK_DONT_FOLLOW
#define FAN_MARK_DONT_FOLLOW 0x00000008
#endif

#ifndef PTRACE_O_EXITKILL
#define PTRACE_O_EXITKILL 0x00100000
#endif
#ifndef PTRACE_O_TRACESECCOMP
#define PTRACE_O_TRACESECCOMP (1 << 7)
#endif
#ifndef PTRACE_EVENT_SECCOMP
#define PTRACE_EVENT_SECCOMP 7
#endif
#ifndef PTRACE_EVENT_STOP
#define PTRACE_EVENT_STOP 128
#endif

#define XYZ_PTRACE_OPTS (PTRACE_O_TRACESYSGOOD | PTRACE_O_TRACEFORK | \
	PTRACE_O_TRACEVFORK | PTRACE_O_TRACECLONE | PTRACE_O_TRACESECCOMP | \
	PTRACE_O_EXITKILL)

enum trace_mode {
	MODE_PTRACE = 0,
	MODE_SECCOMP = 1,
	MODE_NESTED = 2,
	MODE_SYSTRAP = 3,
};

enum nested_phase {
	PH_IDLE = 0,
	PH_ENTRY,
	PH_WAIT_SIGSYS,
	PH_INSIG,
	PH_FINAL,
};

/* One argv slot in an exec block: either an offset inside the block that
 * must become base+off, or an absolute pointer into the tracee. */
struct argv_slot {
	int is_block;
	size_t off;
	unsigned long abs;
};

struct tid_state {
	pid_t tid;
	int active;
	int initial_stop;
	int fresh;

	/* pending syscall (all modes) */
	int sc_valid;
	enum xyz_sc_id sc_id;
	struct xyz_regs orig_regs;
	struct xyz_regs pre_exit_regs;
	int modified;
	int need_exit;
	int force_error;	/* negative errno to return instead of running */
	int force_path_arg;	/* path arg to redirect when force_error */
	int post;
	unsigned long post_addr;
	unsigned long post_addr2;
	unsigned long post_addr3;
	size_t post_size;

	unsigned char block_inline[2 * XYZ_PATH_MAX];
	unsigned char *block;
	size_t block_len;
	int block_heap;
	size_t path_off[2];
	int path_arg[2];
	int path_passthrough[2];
	int npaths;
	int has_argv;
	size_t argv_off;
	int argv_arg;
	struct argv_slot *argv_slots;
	int n_argv_slots;

	int invalidates;
	int invalidates_cwd;

	/* synthetic success: skip the syscall and return synth_value */
	int synth_ret;
	long synth_value;

	/* state machines */
	int in_syscall;	/* PTRACE / SECCOMP exit expected */
	int seccomp_skip_entry;	/* Linux 4.4: ptrace entry stop follows seccomp */
	int phase;		/* nested mode */
	int in_sigsys;

	/* cwd cache */
	int cwd_valid;
	uint32_t cwd_gen;
	char cwd_guest[XYZ_PATH_MAX];
	int sigsys_blocked;
	int in_handler;
	struct xyz_scratch *scratch;
};

static struct tid_state g_tids[XYZ_MAX_TIDS];
static int g_mode = MODE_PTRACE;
/* Keep the syscall-exit stop for path-only rewrites so argument registers can
 * be restored.  Off on x86_64/aarch64 unless XYZROOT_SAFE_REGS is set. */
static int g_restore_regs = 0;
/* Linux 4.4 (and some older kernels) run seccomp before the ptrace
 * syscall-entry stop.  In that case a PTRACE_SYSCALL from a seccomp event
 * delivers a ptrace entry stop before the real syscall-exit stop. */
static int g_seccomp_first = 0;
static int g_kernel_seccomp_first = 0;
static int g_started;
static int g_nested_notrap[XYZ_SC_COUNT];
int xyz_systrap_active = 0;
static unsigned long g_engine_tls;
static struct xyz_ip_range g_exec_ranges[64];
static int g_exec_range_count;
static volatile int g_handler_active;
static int g_exec_lock;
static unsigned char g_guest_sig_dirty[65];
static volatile sig_atomic_t g_exec_in_progress;
static unsigned char g_guest_sigsys_action[32];
static struct sigaction g_saved_sigsys;
static int g_have_saved_sigsys;
static int g_sigaction_shadow_lock;
static unsigned long g_st_argv[1024];
static unsigned long g_st_envp[1024];
static unsigned long g_systrap_jump_entry;
static unsigned long g_systrap_jump_sp;

#define XYZ_SYSTRAP_STATES 512
static struct tid_state g_systrap_tids[XYZ_SYSTRAP_STATES];
static struct tid_state *g_systrap_hash[1024];
static int g_systrap_next;
static int g_systrap_alloc_lock;
static struct tid_state g_systrap_fallback;
static int g_systrap_fallback_lock;
static volatile pid_t g_systrap_fallback_owner;
static volatile pid_t g_process_pid;

int xyz_is_engine_ip(unsigned long ip)
{
	for (int i = 0; i < g_exec_range_count; i++) {
		if (ip >= g_exec_ranges[i].start && ip < g_exec_ranges[i].end)
			return 1;
	}
	return 0;
}

/* Executable ranges belonging to an outer seccomp sandbox (only used in
 * MODE_NESTED, where its handler runs in our tracee). */
struct map_range {
	unsigned long start;
	unsigned long end;
};
static struct map_range g_outer_maps[64];
static int g_outer_map_count;

static int copy_str(char *dst, size_t cap, const char *src)
{
	size_t n = strlen(src);
	if (n + 1 > cap)
		return -ENAMETOOLONG;
	memcpy(dst, src, n + 1);
	return 0;
}

static int append_text(char *buf, size_t cap, size_t *off, const char *text)
{
	size_t n = strlen(text);
	if (*off + n + 1 > cap)
		return -1;
	memcpy(buf + *off, text, n);
	*off += n;
	buf[*off] = '\0';
	return 0;
}

static int append_number(char *buf, size_t cap, size_t *off,
			  unsigned long value)
{
	char tmp[32];
	int n = 0;
	do {
		tmp[n++] = (char)('0' + value % 10);
		value /= 10;
	} while (value != 0);
	if (*off + (size_t)n + 1 > cap)
		return -1;
	while (n > 0)
		buf[(*off)++] = tmp[--n];
	buf[*off] = '\0';
	return 0;
}

static int proc_tid_path(char *buf, size_t cap, pid_t tid, const char *leaf)
{
	size_t off = 0;
	buf[0] = '\0';
	if (append_text(buf, cap, &off, "/proc/") < 0 ||
	    append_number(buf, cap, &off, (unsigned long)(unsigned int)tid) < 0 ||
	    append_text(buf, cap, &off, "/") < 0 ||
	    append_text(buf, cap, &off, leaf) < 0)
		return -1;
	return 0;
}

static int proc_fd_path(char *buf, size_t cap, pid_t tid, int fd)
{
	size_t off = 0;
	buf[0] = '\0';
	if (append_text(buf, cap, &off, "/proc/") < 0 ||
	    append_number(buf, cap, &off, (unsigned long)(unsigned int)tid) < 0 ||
	    append_text(buf, cap, &off, "/fd/") < 0 ||
	    append_number(buf, cap, &off, (unsigned long)(unsigned int)fd) < 0)
		return -1;
	return 0;
}

static long engine_readlink(const char *path, char *buf, size_t cap)
{
	return xyz_raw_syscall(SYS_readlinkat, AT_FDCWD, (long)path,
				(long)buf, (long)cap, 0, 0);
}

static int is_self_exe_path(const char *host_path, pid_t tid)
{
	if (!host_path)
		return 0;
	if (strcmp(host_path, "/proc/self/exe") == 0 ||
	    strcmp(host_path, "/proc/thread-self/exe") == 0)
		return 1;
	char proc[64];
	if (proc_tid_path(proc, sizeof(proc), tid, "exe") < 0)
		return 0;
	return strcmp(host_path, proc) == 0;
}

static struct tid_state *state_find(pid_t tid)
{
	for (int i = 0; i < XYZ_MAX_TIDS; i++) {
		if (g_tids[i].active && g_tids[i].tid == tid)
			return &g_tids[i];
	}
	return NULL;
}

static void state_init(struct tid_state *t, pid_t tid)
{
	t->tid = tid;
	t->active = 1;
	t->initial_stop = 0;
	t->fresh = 1;
	t->sc_valid = 0;
	t->sc_id = 0;
	memset(&t->orig_regs, 0, sizeof(t->orig_regs));
	memset(&t->pre_exit_regs, 0, sizeof(t->pre_exit_regs));
	t->modified = 0;
	t->need_exit = 0;
	t->force_error = 0;
	t->force_path_arg = -1;
	t->post = XYZ_POST_NONE;
	t->post_addr = t->post_addr2 = t->post_addr3 = 0;
	t->post_size = 0;
	t->block = NULL;
	t->block_len = 0;
	t->block_heap = 0;
	t->path_off[0] = t->path_off[1] = 0;
	t->path_arg[0] = t->path_arg[1] = 0;
	t->path_passthrough[0] = t->path_passthrough[1] = 0;
	t->npaths = 0;
	t->has_argv = 0;
	t->argv_off = 0;
	t->argv_arg = 0;
	t->argv_slots = NULL;
	t->n_argv_slots = 0;
	t->invalidates = 0;
	t->invalidates_cwd = 0;
	t->synth_ret = 0;
	t->synth_value = 0;
	t->in_syscall = 0;
	t->seccomp_skip_entry = 0;
	t->phase = PH_IDLE;
	t->in_sigsys = 0;
	t->cwd_valid = 0;
	t->cwd_gen = 0;
	t->sigsys_blocked = 0;
	t->in_handler = 0;
	t->scratch = xyz_scratch_new();
}

static struct tid_state *state_get(pid_t tid)
{
	struct tid_state *t = state_find(tid);
	if (t)
		return t;
	for (int i = 0; i < XYZ_MAX_TIDS; i++) {
		if (!g_tids[i].active) {
			state_init(&g_tids[i], tid);
			return &g_tids[i];
		}
	}
	return NULL;
}

static void release_block(struct tid_state *st)
{
	if (st->block_heap && st->block)
		free(st->block);
	st->block = NULL;
	st->block_len = 0;
	st->block_heap = 0;
}

static unsigned char *alloc_block(struct tid_state *st, size_t len)
{
	if (len <= sizeof(st->block_inline)) {
		memset(st->block_inline, 0, len);
		return st->block_inline;
	}
	return calloc(1, len ? len : 1);
}

static void clear_pending(struct tid_state *st)
{
	release_block(st);
	if (st->argv_slots) {
		free(st->argv_slots);
		st->argv_slots = NULL;
	}
	st->n_argv_slots = 0;
	st->sc_valid = 0;
	st->npaths = 0;
	st->path_passthrough[0] = 0;
	st->path_passthrough[1] = 0;
	st->has_argv = 0;
	st->modified = 0;
	st->need_exit = 0;
	st->force_error = 0;
	st->force_path_arg = -1;
	st->post = XYZ_POST_NONE;
	st->post_addr = st->post_addr2 = st->post_addr3 = 0;
	st->post_size = 0;
	st->invalidates = 0;
	st->invalidates_cwd = 0;
	st->synth_ret = 0;
	st->synth_value = 0;
	st->seccomp_skip_entry = 0;
}

static void state_free(struct tid_state *t)
{
	if (!t)
		return;
	release_block(t);
	free(t->argv_slots);
	t->argv_slots = NULL;
	xyz_scratch_free(t->scratch);
	t->scratch = NULL;
	t->active = 0;
}

static volatile uint32_t g_cwd_gen = 1;

static void cwd_clear_all(void)
{
	(void)__atomic_add_fetch(&g_cwd_gen, 1, __ATOMIC_ACQ_REL);
}

static int is_seccomp_siginfo(pid_t tid)
{
	siginfo_t si;
	if (ptrace(PTRACE_GETSIGINFO, tid, 0, &si) < 0)
		return 0;
	return si.si_signo == SIGSYS && si.si_code == SYS_SECCOMP;
}

/* ------------------------------------------------------------------ */
/* Outer sandbox mapping detection (nested mode only)                  */
/* ------------------------------------------------------------------ */

static int outer_engine_path(const char *line)
{
	const char *path = strchr(line, '/');
	if (!path)
		return 0;
	const char *base = strrchr(path, '/');
	base = base ?
base + 1 : path;
	size_t n = strcspn(base, " \n");
#define XYZ_OUTER_NAME(name) \
	(n == sizeof(name) - 1 && strncmp(base, name, sizeof(name) - 1) == 0)
	return XYZ_OUTER_NAME("xyzroot") ||
	       XYZ_OUTER_NAME("tawcroot") ||
	       XYZ_OUTER_NAME("libxyzroot.so") ||
	       XYZ_OUTER_NAME("libtawcroot.so");
#undef XYZ_OUTER_NAME
}

static void refresh_outer_maps(pid_t tid)
{
	char path[64];
	char line[1024];
	snprintf(path, sizeof(path), "/proc/%d/maps", (int)tid);
	FILE *f = fopen(path, "r");
	if (!f)
		return;
	struct map_range ranges[64];
	int count = 0;
	while (fgets(line, sizeof(line), f) && count < 64) {
		if (!outer_engine_path(line))
			continue;
		char *dash = strchr(line, '-');
		char *sp = strchr(line, ' ');
		if (!dash || !sp)
			continue;
		char perms[8];
		if (sscanf(sp + 1, "%7s", perms) != 1)
			continue;
		if (!strchr(perms, 'x'))
			continue;
		unsigned long start = strtoul(line, NULL, 16);
		unsigned long end = strtoul(dash + 1, NULL, 16);
		if (end > start) {
			ranges[count].start = start;
			ranges[count].end = end;
			count++;
		}
	}
	fclose(f);
	if (count > 0) {
		memcpy(g_outer_maps, ranges, sizeof(ranges[0]) * (size_t)count);
		g_outer_map_count = count;
	}
}

static int in_outer_engine(unsigned long pc)
{
	for (int i = 0; i < g_outer_map_count; i++) {
		if (pc >= g_outer_maps[i].start && pc < g_outer_maps[i].end)
			return 1;
	}
	return 0;
}

/* ------------------------------------------------------------------ */
/* cwd handling                                                        */
/* ------------------------------------------------------------------ */

static int host_lstat_mode(const char *path, mode_t *mode)
{
	if (!path || !mode)
		return 0;
	struct stat st = { 0 };
	long r = xyz_raw_syscall(SYS_newfstatat, AT_FDCWD, (long)path,
				  (long)&st, AT_SYMLINK_NOFOLLOW, 0, 0);
	if (r == 0) {
		*mode = st.st_mode;
		return 1;
	}
	return 0;
}

static int get_guest_cwd(pid_t tid, struct tid_state *st, char *out, size_t cap)
{
	uint32_t gen = __atomic_load_n(&g_cwd_gen, __ATOMIC_ACQUIRE);
	if (st && st->cwd_valid && st->cwd_gen == gen)
		return copy_str(out, cap, st->cwd_guest);

	char proc[64];
	struct xyz_scratch *sc = (st && st->scratch) ?
		st->scratch : xyz_main_scratch();
	if (!sc)
		return -ENOMEM;
	char *host = xyz_scratch_alloc(sc, XYZ_PATH_MAX);
	char *guest = xyz_scratch_alloc(sc, XYZ_PATH_MAX);
	if (!host || !guest)
		return -ENOMEM;
	if (proc_tid_path(proc, sizeof(proc), tid, "cwd") < 0) {
		copy_str(out, cap, "/");
		return 0;
	}
	long n = engine_readlink(proc, host, XYZ_PATH_MAX - 1);
	if (n <= 0) {
		copy_str(out, cap, "/");
		return 0;
	}
	host[n] = '\0';
	if (xyz_map_host_to_guest(host, guest, XYZ_PATH_MAX) != 0)
		copy_str(guest, XYZ_PATH_MAX, "/");
	XYZ_DBG("cwd tid=%d host=%s guest=%s", (int)tid, host, guest);
	if (copy_str(out, cap, guest) < 0)
		return -ENAMETOOLONG;
	if (st && __atomic_load_n(&g_cwd_gen, __ATOMIC_ACQUIRE) == gen) {
		copy_str(st->cwd_guest, sizeof(st->cwd_guest), guest);
		st->cwd_gen = gen;
		st->cwd_valid = 1;
	}
	return 0;
}

static int get_dirfd_guest(pid_t tid, int dirfd, char *out, size_t cap,
			    struct xyz_scratch *sc)
{
	if (!sc)
		sc = xyz_main_scratch();
	char *host = xyz_scratch_alloc(sc, XYZ_PATH_MAX);
	if (!host)
		return dirfd == AT_FDCWD ? -ESRCH : -EBADF;
	char proc[64];
	if ((dirfd == AT_FDCWD ?
	     proc_tid_path(proc, sizeof(proc), tid, "cwd") :
	     proc_fd_path(proc, sizeof(proc), tid, dirfd)) < 0)
		return dirfd == AT_FDCWD ? -ESRCH : -EBADF;
	long n = engine_readlink(proc, host, XYZ_PATH_MAX - 1);
	if (n <= 0)
		return dirfd == AT_FDCWD ? -ESRCH : -EBADF;
	host[n] = '\0';
	const char *del = " (deleted)";
	size_t hl = strlen(host);
	if (hl > strlen(del) && strcmp(host + hl - strlen(del), del) == 0)
		host[hl - strlen(del)] = '\0';
	if (xyz_map_host_to_guest(host, out, cap) != 0)
		return dirfd == AT_FDCWD ? -ENOENT : -EBADF;
	return 0;
}

/* ------------------------------------------------------------------ */
/* Building and applying translated syscall arguments                  */
/* ------------------------------------------------------------------ */

static int write_block_and_build_regs(pid_t tid, struct tid_state *st,
				       struct xyz_regs *out)
{
	*out = st->orig_regs;

	if (st->synth_ret) {
		/* Skip the syscall and return the synthesized success value. */
		xyz_regs_set_nr(out, -1);
		xyz_regs_set_ret(out, st->synth_value);
		return 0;
	}

	if (st->force_error && g_mode == MODE_NESTED) {
		if (st->force_path_arg >= 0) {
			static const char denied[] = "/.xyzroot-denied";
			unsigned long addr;
			if (xyz_write_scratch(tid,
					       xyz_regs_sp(&st->orig_regs),
					       denied, sizeof(denied), 8,
					       &addr) == 0)
				xyz_regs_set_arg(out, st->force_path_arg, addr);
		}
		return 0;
	}

	if (st->block && st->block_len > 0) {
		unsigned long base = 0;
		if (xyz_write_scratch(tid, xyz_regs_sp(&st->orig_regs),
				       st->block, st->block_len, 8,
				       &base) < 0)
			return -EFAULT;
		if (st->has_argv && st->n_argv_slots > 0) {
			unsigned long *slots =
				(unsigned long *)(st->block + st->argv_off);
			for (int i = 0; i < st->n_argv_slots; i++) {
				slots[i] = st->argv_slots[i].is_block
					? (unsigned long)(base +
							   st->argv_slots[i].off)
					: st->argv_slots[i].abs;
			}
			if (xyz_mem_write(tid, base, st->block,
					   st->block_len) < 0)
				return -EFAULT;
		}
		XYZ_DBG("scratch tid=%d base=%lx len=%zu off0=%zu", (int)tid, base, st->block_len, st->path_off[0]);
		for (int i = 0; i < st->npaths; i++)
			xyz_regs_set_arg(out, st->path_arg[i],
					  base + st->path_off[i]);
		if (st->has_argv)
			xyz_regs_set_arg(out, st->argv_arg, base + st->argv_off);
	}

	if (g_mode != MODE_NESTED &&
	    (st->force_error || (xyz_sc_info(st->sc_id) &&
				  xyz_sc_info(st->sc_id)->fake_skip)))
		xyz_regs_set_nr(out, -1);
	return 0;
}

static int attach_path_block(struct tid_state *st,
			      const char *const host_paths[],
			      const int path_args[], int npaths)
{
	size_t total = 0;
	for (int i = 0; i < npaths; i++)
		total += strlen(host_paths[i]) + 1;
	unsigned char *block = alloc_block(st, total ? total : 1);
	if (!block)
		return -ENOMEM;
	size_t off = 0;
	for (int i = 0; i < npaths; i++) {
		st->path_off[i] = off;
		st->path_arg[i] = path_args[i];
		size_t n = strlen(host_paths[i]) + 1;
		memcpy(block + off, host_paths[i], n);
		off += n;
	}
	release_block(st);
	st->block = block;
	st->block_len = total;
	st->block_heap = (block != st->block_inline);
	st->npaths = npaths;
	return 0;
}

static int is_write_intent(pid_t tid, enum xyz_sc_id id,
			    const struct xyz_sc_info *info,
			    const struct xyz_regs *regs)
{
	if (info->invalidates)
		return 1;
	switch (id) {
	case XYZ_SC_open:
	case XYZ_SC_openat:
	case XYZ_SC_openat2: {
		unsigned long flags;
		int arg = info->flags_arg[0];
		if (id == XYZ_SC_openat2) {
			unsigned long p = xyz_regs_arg(regs, arg);
			uint64_t how_flags = 0;
			flags = 0;
			if (p && xyz_mem_read(tid, p, &how_flags,
					       sizeof(how_flags)) == 0)
				flags = (unsigned long)how_flags;
		} else {
			flags = xyz_regs_arg(regs, arg);
		}
		return (flags & (O_WRONLY | O_RDWR | O_CREAT | O_TRUNC |
				  O_APPEND)) != 0;
	}
	case XYZ_SC_chmod:
	case XYZ_SC_fchmodat:
	case XYZ_SC_fchmodat2:
	case XYZ_SC_utime:
	case XYZ_SC_utimes:
	case XYZ_SC_futimesat:
	case XYZ_SC_utimensat:
	case XYZ_SC_truncate:
	case XYZ_SC_setxattr:
	case XYZ_SC_lsetxattr:
	case XYZ_SC_removexattr:
	case XYZ_SC_lremovexattr:
		return 1;
	default:
		return 0;
	}
}

/* ------------------------------------------------------------------ */
/* Exec rewriting                                                      */
/* ------------------------------------------------------------------ */

static int read_ptr_array(pid_t tid, unsigned long argv_addr,
			   unsigned long *out, int cap, int *argc_out)
{
	if (!argv_addr) {
		out[0] = 0;
		*argc_out = 0;
		return 0;
	}
	long page_size = sysconf(_SC_PAGESIZE);
	if (page_size <= 0)
		page_size = 4096;
	int argc = 0;
	while (argc < cap) {
		unsigned long addr = argv_addr +
			(unsigned long)argc * sizeof(unsigned long);
		size_t page_left = (size_t)(page_size -
			(long)(addr % (unsigned long)page_size));
		size_t batch = page_left / sizeof(unsigned long);
		if (batch == 0)
			batch = 1;
		if (batch > 16)
			batch = 16;
		if (batch > (size_t)(cap - argc))
			batch = (size_t)(cap - argc);
		unsigned long tmp[64];
		if (xyz_mem_read(tid, addr, tmp,
				  batch * sizeof(unsigned long)) < 0)
			return -EFAULT;
		for (size_t i = 0; i < batch; i++) {
			out[argc] = tmp[i];
			if (tmp[i] == 0) {
				*argc_out = argc;
				return 0;
			}
			argc++;
			if (argc >= cap)
				break;
		}
	}
	return -E2BIG;
}

static int read_argv(pid_t tid, unsigned long argv_addr,
		      unsigned long **argv_out, int *argc_out)
{
	/* Single-threaded tracer; prepare_exec_block consumes the result
	 * before another event is handled, so a static buffer avoids
	 * malloc/free on every exec. */
	static unsigned long argv[1024];
	int rc = read_ptr_array(tid, argv_addr, argv, 1024, argc_out);
	if (rc < 0)
		return rc;
	*argv_out = argv;
	return 0;
}

static int is_glibc_loader(const char *interp)
{
	return strstr(interp, "ld-linux") != NULL;
}

/*
 * /proc/self/exe and /proc/self/fd/N are magic in the *tracee*.  Reading them
 * from the tracer's own /proc/self would describe the tracer (which is a
 * different program, e.g. a dynamic host binary).  Resolve them against the
 * tracee's pid and turn the result into a stable guest path.  Returns 1 when
 * the path was concretized.
 */
static int concretize_exec_path(pid_t tid, const char *guest_path,
				 char *out_guest, size_t cap,
				 struct xyz_scratch *sc)
{
	const char *suffix = NULL;
	char proc_path[128];

	if (strcmp(guest_path, "/proc/self/exe") == 0 ||
	    strcmp(guest_path, "/proc/thread-self/exe") == 0) {
		snprintf(proc_path, sizeof(proc_path), "/proc/%d/exe", (int)tid);
	} else if (strncmp(guest_path, "/proc/self/fd/", 14) == 0) {
		suffix = guest_path + 14;
		snprintf(proc_path, sizeof(proc_path), "/proc/%d/fd/%s",
			 (int)tid, suffix);
	} else if (strncmp(guest_path, "/proc/thread-self/fd/", 22) == 0) {
		suffix = guest_path + 22;
		snprintf(proc_path, sizeof(proc_path), "/proc/%d/fd/%s",
			 (int)tid, suffix);
	} else {
		return 0;
	}

	if (!sc)
		sc = xyz_main_scratch();
	char *target = xyz_scratch_alloc(sc, XYZ_PATH_MAX);
	if (!target)
		return 0;
	ssize_t n = readlink(proc_path, target, XYZ_PATH_MAX - 1);
	if (n <= 0)
		return 0;
	target[n] = '\0';
	if (target[0] != '/')
		return 0;
	if (xyz_map_host_to_guest(target, out_guest, cap) != 0)
		return 0;
	return 1;
}

/*
 * Builds an exec block for a script or a dynamically linked ELF.
 * Returns 1 if the block was attached (argv rewritten), 0 to fall back to
 * plain path translation, negative errno on a hard failure.
 */
static int prepare_exec_block(pid_t tid, struct tid_state *st,
			       const struct xyz_sc_info *info,
			       const char *cwd, const char *guest_path,
			       const struct xyz_resolved *res,
			       unsigned long argv_arg)
{
	if (access(res->host, X_OK) != 0)
		return -errno;

	unsigned long *orig_argv = NULL;
	int orig_argc = 0;
	int ra = read_argv(tid, xyz_regs_arg(&st->orig_regs, (int)argv_arg),
			   &orig_argv, &orig_argc);
	if (ra < 0)
		return ra;

	struct xyz_scratch *sc = st->scratch;
	if (!sc)
		return -ENOMEM;
	char *layer_interp = xyz_scratch_alloc(sc, 4 * XYZ_PATH_MAX);
	char *layer_arg = xyz_scratch_alloc(sc, 4 * XYZ_PATH_MAX);
	char *cur_host = xyz_scratch_alloc(sc, XYZ_PATH_MAX);
	char *cur_guest = xyz_scratch_alloc(sc, XYZ_PATH_MAX);
	char *final_interp = xyz_scratch_alloc(sc, XYZ_PATH_MAX);
	char *it = xyz_scratch_alloc(sc, XYZ_PATH_MAX);
	char *sa = xyz_scratch_alloc(sc, XYZ_PATH_MAX);
	char *interp_cwd = xyz_scratch_alloc(sc, XYZ_PATH_MAX);
	struct xyz_resolved *ires = xyz_scratch_alloc(sc, sizeof(*ires));
	if (!layer_interp || !layer_arg || !cur_host || !cur_guest ||
	    !final_interp || !it || !sa || !interp_cwd || !ires)
		return -ENOMEM;
	int layer_has_arg[4];
	int depth = 0;
	copy_str(cur_host, XYZ_PATH_MAX, res->host);
	copy_str(cur_guest, XYZ_PATH_MAX, guest_path);

	int final_kind = 0;
	final_interp[0] = '\0';
	for (;;) {
		it[0] = '\0';
		sa[0] = '\0';
		int kind = xyz_inspect_exec(cur_host, it, XYZ_PATH_MAX,
					     sa, XYZ_PATH_MAX);
		if (kind <= 0) {
			if (depth == 0)
				return 0;
			break;
		}
		if (kind == 1) {
			if (depth >= 4 || it[0] == '\0')
				return -ELOOP;
			char *li = layer_interp + (size_t)depth * XYZ_PATH_MAX;
			char *la = layer_arg + (size_t)depth * XYZ_PATH_MAX;
			copy_str(li, XYZ_PATH_MAX, it);
			copy_str(la, XYZ_PATH_MAX, sa);
			layer_has_arg[depth] = sa[0] != '\0';
			depth++;
			if (it[0] == '/')
				copy_str(interp_cwd, XYZ_PATH_MAX, "/");
			else
				copy_str(interp_cwd, XYZ_PATH_MAX, cwd);
			int ir = xyz_resolve(interp_cwd, it, 1, ires, sc);
			if (ir < 0)
				return ir;
			if (access(ires->host, X_OK) != 0)
				return -errno;
			copy_str(cur_host, XYZ_PATH_MAX, ires->host);
			copy_str(cur_guest, XYZ_PATH_MAX, it);
			continue;
		}
		final_kind = 2;
		copy_str(final_interp, XYZ_PATH_MAX, it);
		break;
	}

	/* Generated argv prefix: for a chain of scripts, each layer prepends
	 * its interpreter (and optional argument) and keeps the previous
	 * interpreter path as an argument.  The original argv[1..] follows. */
	const char *prefix[9];
	int nprefix = 0;
	if (depth > 0) {
		for (int i = depth - 1; i >= 0; i--) {
			prefix[nprefix++] = layer_interp +
				(size_t)i * XYZ_PATH_MAX;
			if (layer_has_arg[i])
				prefix[nprefix++] = layer_arg +
					(size_t)i * XYZ_PATH_MAX;
		}
		prefix[nprefix++] = guest_path;
	}

	char *final_interp_host = xyz_scratch_alloc(sc, XYZ_PATH_MAX);
	if (!final_interp_host)
		return -ENOMEM;
	final_interp_host[0] = '\0';
	int glibc = 0;
	if (final_kind == 2) {
		if (final_interp[0] == '/')
			copy_str(interp_cwd, XYZ_PATH_MAX, "/");
		else
			copy_str(interp_cwd, XYZ_PATH_MAX, cwd);
		int ir = xyz_resolve(interp_cwd, final_interp, 1, ires, sc);
		if (ir < 0)
			return ir;
		if (access(ires->host, X_OK) != 0)
			return -errno;
		copy_str(final_interp_host, XYZ_PATH_MAX, ires->host);
		glibc = is_glibc_loader(final_interp);
	}

	/*
	 * Strings placed in the block, in order.  The final host path is
	 * always last so its offset is the translated exec path.
	 */
	const char *strs[32];
	int prefix_idx[9];
	int nstr = 0;
	for (int i = 0; i < nprefix; i++) {
		prefix_idx[i] = nstr;
		strs[nstr++] = prefix[i];
	}
	int interp_idx = -1;
	int opt_idx = -1;
	int prog_idx = -1;
	if (final_kind == 2) {
		interp_idx = nstr;
		strs[nstr++] = final_interp;
		if (glibc) {
			opt_idx = nstr;
			strs[nstr++] = "--argv0";
		}
		prog_idx = nstr;
		strs[nstr++] = cur_guest;
	}
	int host_idx = nstr;
	strs[nstr++] = final_kind == 2 ?
final_interp_host : cur_host;

	size_t str_total = 0;
	for (int i = 0; i < nstr; i++)
		str_total += strlen(strs[i]) + 1;
	size_t aligned = (str_total + sizeof(unsigned long) - 1) &
			  ~(sizeof(unsigned long) - 1);
	size_t max_ptrs = (size_t)orig_argc + (size_t)nprefix + 16;
	size_t block_len = aligned +
			    (max_ptrs + 1) * sizeof(unsigned long);
	unsigned char *block = alloc_block(st, block_len);
	struct argv_slot *slots = calloc(max_ptrs + 1, sizeof(*slots));
	if (!block || !slots) {
		if (block && block != st->block_inline)
			free(block);
		free(slots);
		return -ENOMEM;
	}

	size_t str_off[32];
	size_t off = 0;
	for (int i = 0; i < nstr; i++) {
		str_off[i] = off;
		size_t n = strlen(strs[i]) + 1;
		memcpy(block + off, strs[i], n);
		off += n;
	}

	int n = 0;
	if (final_kind == 0) {
		for (int i = 0; i < nprefix; i++) {
			slots[n].is_block = 1;
			slots[n].off = str_off[prefix_idx[i]];
			n++;
		}
		for (int i = 1; i < orig_argc; i++) {
			slots[n].is_block = 0;
			slots[n].abs = orig_argv[i];
			n++;
		}
	} else {
		slots[n].is_block = 1;
		slots[n].off = str_off[interp_idx];
		n++;
		if (glibc) {
			slots[n].is_block = 1;
			slots[n].off = str_off[opt_idx];
			n++;
			if (depth == 0) {
				if (orig_argc > 0) {
					slots[n].is_block = 0;
					slots[n].abs = orig_argv[0];
				} else {
					slots[n].is_block = 1;
					slots[n].off = str_off[prog_idx];
				}
				n++;
			} else {
				slots[n].is_block = 1;
				slots[n].off = str_off[prefix_idx[0]];
				n++;
			}
		}
		slots[n].is_block = 1;
		slots[n].off = str_off[prog_idx];
		n++;
		if (depth == 0) {
			for (int i = 1; i < orig_argc; i++) {
				slots[n].is_block = 0;
				slots[n].abs = orig_argv[i];
				n++;
			}
		} else {
			for (int i = 1; i < nprefix; i++) {
				slots[n].is_block = 1;
				slots[n].off = str_off[prefix_idx[i]];
				n++;
			}
			for (int i = 1; i < orig_argc; i++) {
				slots[n].is_block = 0;
				slots[n].abs = orig_argv[i];
				n++;
			}
		}
	}
	slots[n].is_block = 0;
	slots[n].abs = 0;
	n++;

	release_block(st);
	free(st->argv_slots);
	st->block = block;
	st->block_len = block_len;
	st->block_heap = (block != st->block_inline);
	st->npaths = 1;
	st->path_off[0] = str_off[host_idx];
	st->path_arg[0] = info->path_arg[0];
	st->has_argv = 1;
	st->argv_off = aligned;
	st->argv_arg = (int)argv_arg;
	st->argv_slots = slots;
	st->n_argv_slots = n;
	return 1;
}

/* ------------------------------------------------------------------ */
/* Interception preparation                                           */
/* ------------------------------------------------------------------ */

/*
 * Fast readlink/readlinkat in seccomp mode: resolve the link in the tracer,
 * write the guest-visible target into the tracee's buffer, and skip the
 * syscall entirely.  This turns a two-stop syscall (seccomp event + exit stop)
 * into one stop.  Magic /proc/self and /proc/thread-self links are read from
 * /proc/<tid>/... so we see the tracee, not the tracer.
 */
static int try_synth_readlink(pid_t tid, struct tid_state *st,
				const struct xyz_regs *regs,
				const struct xyz_sc_info *info, int id)
{
	if (g_mode != MODE_SECCOMP)
		return 0;
	if (id != XYZ_SC_readlink && id != XYZ_SC_readlinkat)
		return 0;
	unsigned long pptr = xyz_regs_arg(regs, info->path_arg[0]);
	if (!pptr)
		return 0;
	struct xyz_scratch *sc = st->scratch;
	if (!sc)
		return 0;
	char *guest_path = xyz_scratch_alloc(sc, XYZ_PATH_MAX);
	char *cwd = xyz_scratch_alloc(sc, XYZ_PATH_MAX);
	char *host_link = xyz_scratch_alloc(sc, XYZ_PATH_MAX);
	char *target = xyz_scratch_alloc(sc, XYZ_PATH_MAX);
	char *guest_target = xyz_scratch_alloc(sc, XYZ_PATH_MAX);
	struct xyz_resolved *res = xyz_scratch_alloc(sc, sizeof(*res));
	if (!guest_path || !cwd || !host_link || !target ||
	    !guest_target || !res)
		return 0;
	size_t plen = 0;
	if (xyz_read_cstr(tid, pptr, guest_path, XYZ_PATH_MAX,
			   &plen) < 0 || plen == 0)
		return 0;
	if (guest_path[plen - 1] == '/')
		return 0;

	if (id == XYZ_SC_readlinkat && info->dirfd_arg[0] >= 0) {
		int dirfd = (int)xyz_regs_arg(regs, info->dirfd_arg[0]);
		if (dirfd == AT_FDCWD) {
			if (get_guest_cwd(tid, st, cwd, XYZ_PATH_MAX) < 0)
				return 0;
		} else {
			if (get_dirfd_guest(tid, dirfd, cwd, XYZ_PATH_MAX,
					     sc) < 0)
				return 0;
		}
	} else {
		if (get_guest_cwd(tid, st, cwd, XYZ_PATH_MAX) < 0)
			return 0;
	}

	if (xyz_resolve(cwd, guest_path, 0, res, sc) < 0)
		return 0;

	if (res->passthrough && strncmp(guest_path, "/proc/self/", 11) == 0) {
		if (snprintf(host_link, XYZ_PATH_MAX, "/proc/%d/%s",
			     (int)tid, guest_path + 11) >= XYZ_PATH_MAX)
			return 0;
	} else if (res->passthrough &&
		   strncmp(guest_path, "/proc/thread-self/", 18) == 0) {
		if (snprintf(host_link, XYZ_PATH_MAX, "/proc/%d/%s",
			     (int)tid, guest_path + 18) >= XYZ_PATH_MAX)
			return 0;
	} else if (res->passthrough) {
		return 0;
	} else {
		if (copy_str(host_link, XYZ_PATH_MAX, res->host) < 0)
			return 0;
	}

	ssize_t n = readlink(host_link, target, XYZ_PATH_MAX - 1);
	if (n < 0)
		return 0;
	target[n] = '\0';

	if (xyz_map_host_to_guest(target, guest_target, XYZ_PATH_MAX) != 0) {
		if (copy_str(guest_target, XYZ_PATH_MAX, target) < 0)
			return 0;
	}

	unsigned long buf = xyz_regs_arg(regs, info->buf_arg);
	unsigned long bufsiz = xyz_regs_arg(regs, info->readlink_size_arg);
	if (!buf || bufsiz == 0)
		return 0;
	size_t wlen = strlen(guest_target);
	if (wlen > bufsiz)
		wlen = bufsiz;
	if (wlen > 0 &&
	    xyz_mem_write(tid, buf, guest_target, wlen) < 0)
		return 0;

	st->synth_ret = 1;
	st->synth_value = (long)wlen;
	return 1;
}

/*
 * Fast stat-family handling in seccomp mode: resolve the
 * path, stat it in the tracer, patch uid/gid to 0, write the kernel struct
 * stat into the tracee's buffer and skip the syscall.  This turns the common
 * two-stop stat/newfstatat path into one stop.
 */
static int try_synth_stat(pid_t tid, struct tid_state *st,
			   const struct xyz_regs *regs,
			   const struct xyz_sc_info *info, int id)
{
	(void)id;
	if (g_mode != MODE_SECCOMP)
		return 0;
	if (info->post != XYZ_POST_STAT || info->npaths < 1)
		return 0;
	unsigned long pptr = xyz_regs_arg(regs, info->path_arg[0]);
	if (!pptr)
		return 0;
	struct xyz_scratch *sc = st->scratch;
	if (!sc)
		return 0;
	char *guest_path = xyz_scratch_alloc(sc, XYZ_PATH_MAX);
	char *cwd = xyz_scratch_alloc(sc, XYZ_PATH_MAX);
	struct xyz_resolved *res = xyz_scratch_alloc(sc, sizeof(*res));
	if (!guest_path || !cwd || !res)
		return 0;
	size_t plen = 0;
	if (xyz_read_cstr(tid, pptr, guest_path, XYZ_PATH_MAX,
			   &plen) < 0 || plen == 0)
		return 0;

	if (info->dirfd_arg[0] >= 0) {
		int dirfd = (int)xyz_regs_arg(regs, info->dirfd_arg[0]);
		if (dirfd == AT_FDCWD) {
			if (get_guest_cwd(tid, st, cwd, XYZ_PATH_MAX) < 0)
				return 0;
		} else {
			if (get_dirfd_guest(tid, dirfd, cwd, XYZ_PATH_MAX,
					     sc) < 0)
				return 0;
		}
	} else {
		if (get_guest_cwd(tid, st, cwd, XYZ_PATH_MAX) < 0)
			return 0;
	}

	int follow = 1;
	switch (info->follow[0]) {
	case XYZ_FOLLOW_NO:
		follow = 0;
		break;
	case XYZ_FOLLOW_YES:
		follow = 1;
		break;
	case XYZ_FOLLOW_FLAGS: {
		unsigned long flags = xyz_regs_arg(regs, info->flags_arg[0]);
		follow = (flags & AT_SYMLINK_NOFOLLOW) == 0;
		break;
	}
	default:
		return 0;
	}

	if (xyz_resolve(cwd, guest_path, follow, res, sc) < 0)
		return 0;
	/* Passthrough system paths may be magic /proc links; leave them to the
	 * kernel and the regular post-processing stop. */
	if (res->passthrough)
		return 0;

	struct stat sb;
	if (lstat(res->host, &sb) != 0)
		return 0;
	sb.st_uid = 0;
	sb.st_gid = 0;

	unsigned long buf = xyz_regs_arg(regs, info->buf_arg);
	if (!buf)
		return 0;
	if (xyz_mem_write(tid, buf, &sb, sizeof(sb)) < 0)
		return 0;

	st->synth_ret = 1;
	st->synth_value = 0;
	return 1;
}

static int prepare_syscall(pid_t tid, struct tid_state *st,
			    const struct xyz_regs *regs)
{
	int nr = (int)xyz_regs_nr(regs);
	int id = xyz_sc_from_nr(nr);
	if (id < 0)
		return 0;
	const struct xyz_sc_info *info = xyz_sc_info((enum xyz_sc_id)id);
	if (!info)
		return 0;
	if (!g_started && !info->is_exec)
		return 0;

	if (st->scratch)
		xyz_scratch_reset(st->scratch);
	clear_pending(st);
	st->sc_valid = 1;
	st->sc_id = (enum xyz_sc_id)id;
	st->orig_regs = *regs;
	st->force_path_arg = info->npaths > 0 ? info->path_arg[0] : -1;
	st->post = info->post;
	st->invalidates = info->invalidates;
	st->invalidates_cwd = info->invalidates_cwd;

	if (g_mode == MODE_SECCOMP &&
	    (try_synth_readlink(tid, st, regs, info, id) ||
	     try_synth_stat(tid, st, regs, info, id))) {
		st->modified = 1;
		st->need_exit = 0;
		return 1;
	}

	switch (info->post) {
	case XYZ_POST_STAT:
	case XYZ_POST_STATX:
		st->post_addr = xyz_regs_arg(regs, info->buf_arg);
		break;
	case XYZ_POST_GETCWD:
		st->post_addr = xyz_regs_arg(regs, 0);
		st->post_size = (size_t)xyz_regs_arg(regs, 1);
		break;
	case XYZ_POST_READLINK:
		st->post_addr = xyz_regs_arg(regs, info->buf_arg);
		st->post_size = (size_t)xyz_regs_arg(regs,
						     info->readlink_size_arg);
		break;
	case XYZ_POST_GETRES:
		st->post_addr = xyz_regs_arg(regs, 0);
		st->post_addr2 = xyz_regs_arg(regs, 1);
		st->post_addr3 = xyz_regs_arg(regs, 2);
		break;
	case XYZ_POST_CAPGET:
		st->post_addr = xyz_regs_arg(regs, 1);
		break;
	default:
		break;
	}

	if (info->npaths > 0) {
		struct xyz_scratch *sc = st->scratch;
		if (!sc)
			return 0;
		char *cwd = xyz_scratch_alloc(sc, XYZ_PATH_MAX);
		char *guest_path = xyz_scratch_alloc(sc, 2 * XYZ_PATH_MAX);
		char *host_path = xyz_scratch_alloc(sc, 2 * XYZ_PATH_MAX);
		struct xyz_resolved *res = xyz_scratch_alloc(sc, sizeof(*res));
		if (!cwd || !guest_path || !host_path || !res) {
			st->force_error = -ENOMEM;
			return 0;
		}
		int path_args[2];
		int ok_paths = 0;
		int is_exec = info->is_exec;

		for (int i = 0; i < info->npaths; i++) {
			char *gp = guest_path + (size_t)i * XYZ_PATH_MAX;
			int argi = info->path_arg[i];
			unsigned long ptr = xyz_regs_arg(regs, argi);
			size_t plen = 0;

			if (ptr == 0) {
				if (id == XYZ_SC_utimensat ||
				    id == XYZ_SC_futimesat ||
				    id == XYZ_SC_fanotify_mark)
					continue;
				st->force_error = -EFAULT;
				break;
			}
			int er = xyz_read_cstr(tid, ptr, gp, XYZ_PATH_MAX,
						&plen);
			if (er < 0) {
				st->force_error = er;
				break;
			}
			if (plen == 0) {
				unsigned long flags = 0;
				if (info->follow[i] == XYZ_FOLLOW_FLAGS)
					flags = xyz_regs_arg(regs,
							      info->flags_arg[i]);
				if (info->follow[i] == XYZ_FOLLOW_LINKAT)
					flags = xyz_regs_arg(regs,
							      info->flags_arg[0]);
				if ((flags & AT_EMPTY_PATH) != 0)
					continue;
				if (is_exec) {
					st->force_error = -ENOENT;
					break;
				}
				continue;
			}

			if (gp[0] == '/') {
				/* Absolute paths ignore cwd and dirfd. */
				copy_str(cwd, XYZ_PATH_MAX, "/");
			} else {
				int dirfd = AT_FDCWD;
				if (info->dirfd_arg[i] >= 0)
					dirfd = (int)xyz_regs_arg(
						regs,
						info->dirfd_arg[i]);
				if (dirfd == AT_FDCWD) {
					if (get_guest_cwd(tid, st, cwd,
							   XYZ_PATH_MAX) < 0)
						copy_str(cwd, XYZ_PATH_MAX, "/");
				} else {
					int gr = get_dirfd_guest(tid, dirfd, cwd,
								  XYZ_PATH_MAX,
								  sc);
					if (gr < 0) {
						st->force_error = gr;
						break;
					}
				}
			}

			int follow = 1;
			unsigned long flags = 0;
			switch (info->follow[i]) {
			case XYZ_FOLLOW_NO:
				follow = 0;
				break;
			case XYZ_FOLLOW_YES:
				follow = 1;
				break;
			case XYZ_FOLLOW_OPEN: {
				unsigned long fp =
					xyz_regs_arg(regs, info->flags_arg[i]);
				if (id == XYZ_SC_openat2) {
					uint64_t how_flags = 0;
					if (fp == 0 ||
					    xyz_mem_read(tid, fp,
							  &how_flags,
							  sizeof(how_flags)) < 0)
						how_flags = 0;
					flags = (unsigned long)how_flags;
				} else {
					flags = fp;
				}
				follow = !((flags & O_NOFOLLOW) ||
					   ((flags & (O_CREAT | O_EXCL)) ==
					    (O_CREAT | O_EXCL)));
				break;
			}
			case XYZ_FOLLOW_FLAGS:
				flags = xyz_regs_arg(regs, info->flags_arg[i]);
				follow = (flags & AT_SYMLINK_NOFOLLOW) == 0;
				break;
			case XYZ_FOLLOW_LINKAT:
				flags = xyz_regs_arg(regs, info->flags_arg[0]);
				follow = (flags & AT_SYMLINK_FOLLOW) != 0;
				break;
			case XYZ_FOLLOW_AT_FOLLOW:
				flags = xyz_regs_arg(regs, info->flags_arg[i]);
				follow = (flags & AT_SYMLINK_FOLLOW) != 0;
				break;
			case XYZ_FOLLOW_INOTIFY:
				flags = xyz_regs_arg(regs, info->flags_arg[i]);
				follow = (flags & IN_DONT_FOLLOW) == 0;
				break;
			case XYZ_FOLLOW_FANOTIFY:
				flags = xyz_regs_arg(regs, info->flags_arg[i]);
				follow = (flags & FAN_MARK_DONT_FOLLOW) == 0;
				break;
			default:
				break;
			}

			int rr = xyz_resolve(cwd, gp, follow, res, sc);
			XYZ_DBG("  resolve '%s' cwd=%s follow=%d -> rc=%d host=%s", gp, cwd, follow, rr, rr==0?res->host:"");
			if (rr < 0) {
				st->force_error = rr;
				break;
			}

			int is_exe_link =
				(strcmp(gp, "/proc/self/exe") == 0 ||
				 strcmp(gp, "/proc/thread-self/exe") == 0);
			if (g_mode == MODE_SYSTRAP && res->passthrough &&
			    is_exe_link && id != XYZ_SC_readlink &&
			    id != XYZ_SC_readlinkat && xyz_self_exe_host[0]) {
				copy_str(res->host, sizeof(res->host),
					  xyz_self_exe_host);
				res->passthrough = 0;
			}
			if (i < 2)
				st->path_passthrough[i] = res->passthrough;

			if (res->loc >= 0 && xyz_root.binds[res->loc].ro &&
			    is_write_intent(tid, (enum xyz_sc_id)id, info,
					     regs)) {
				st->force_error = -EROFS;
				break;
			}

			if (is_exec && g_mode != MODE_SYSTRAP) {
				unsigned long argv_arg =
					(id == XYZ_SC_execve) ? 1 : 2;
				char *concrete = xyz_scratch_alloc(sc,
								    XYZ_PATH_MAX);
				struct xyz_resolved *cres =
					xyz_scratch_alloc(sc, sizeof(*cres));
				if (!concrete || !cres) {
					st->force_error = -ENOMEM;
					break;
				}
				if (res->passthrough &&
				    concretize_exec_path(tid, gp,
							  concrete,
							  XYZ_PATH_MAX,
							  sc) == 1) {
					if (xyz_resolve("/", concrete, 1,
							 cres, sc) == 0) {
						copy_str(gp,
							  XYZ_PATH_MAX,
							  concrete);
						*res = *cres;
					}
				}
				int pr = prepare_exec_block(tid, st, info, cwd,
							     gp,
							     res, argv_arg);
				if (pr < 0) {
					st->force_error = pr;
					break;
				}
				if (pr == 1)
					break;
			}

			if (ok_paths < 2) {
				copy_str(host_path +
					 (size_t)ok_paths * XYZ_PATH_MAX,
					 XYZ_PATH_MAX, res->host);
				path_args[ok_paths] = argi;
				ok_paths++;
			}
		}

		if (st->force_error == 0 && st->invalidates &&
		    ok_paths > 0) {
			int need_clear = 1;
			switch (id) {
			case XYZ_SC_mkdir:
			case XYZ_SC_mkdirat:
			case XYZ_SC_rmdir:
			case XYZ_SC_mknod:
			case XYZ_SC_mknodat:
				need_clear = 0;
				break;
			case XYZ_SC_link:
			case XYZ_SC_linkat:
			case XYZ_SC_unlink:
			case XYZ_SC_unlinkat: {
				mode_t m = 0;
				need_clear = host_lstat_mode(host_path, &m) &&
					     S_ISLNK(m);
				break;
			}
			case XYZ_SC_rename:
			case XYZ_SC_renameat:
			case XYZ_SC_renameat2: {
				mode_t m0 = 0, m1 = 0;
				int e0 = host_lstat_mode(host_path, &m0);
				int e1 = ok_paths > 1 &&
					host_lstat_mode(host_path +
							 XYZ_PATH_MAX, &m1);
				need_clear = (e0 && (S_ISLNK(m0) ||
						      S_ISDIR(m0))) ||
					     (e1 && (S_ISLNK(m1) ||
						      S_ISDIR(m1)));
				break;
			}
			default:
				break;
			}
			st->invalidates = need_clear;
		}

		XYZ_DBG("  paths ok=%d block=%p err=%d is_exec=%d", ok_paths, (void*)st->block, st->force_error, is_exec);
		if (st->force_error == 0 && !st->block && ok_paths > 0) {
			const char *host_ptrs[2];
			for (int h = 0; h < ok_paths; h++)
				host_ptrs[h] = host_path +
					(size_t)h * XYZ_PATH_MAX;
			int pr = attach_path_block(st, host_ptrs,
						    path_args, ok_paths);
			if (pr < 0)
				st->force_error = pr;
		}

		/*
		 * open/openat/openat2 never change how a path resolves:
		 * O_CREAT can only create a regular file (not a directory
		 * or symlink), and O_TRUNC only changes file contents.
		 * Keeping the path cache warm across the common
		 * "> file" / O_CREAT open avoids clearing the whole cache
		 * on every shell redirection.
		 */
	}

	if (st->force_error) {
		release_block(st);
		st->has_argv = 0;
	}

	int fake = info->fake_skip;
	if (g_mode != MODE_NESTED) {
		st->modified = (st->block != NULL) || fake ||
				st->force_error != 0;
	} else {
		st->modified = (st->block != NULL) ||
				(st->force_error && st->force_path_arg >= 0);
	}
	/*
	 * A seccomp-mode path rewrite needs no syscall-exit stop when the
	 * syscall result is returned unchanged: the tracee can go straight
	 * back to the guest.  The path argument registers are caller-saved
	 * on x86_64 and aarch64.  Keep the exit stop (and restore the
	 * registers) with XYZROOT_SAFE_REGS=1, or whenever the result must
	 * be examined/changed (post-processing, fake success, forced error,
	 * cache invalidation).
	 */
	st->need_exit = fake ||
			(st->post != XYZ_POST_NONE) ||
			st->force_error != 0 ||
			st->invalidates || st->invalidates_cwd ||
			(g_restore_regs && st->modified);
	if (info->is_exec)
		g_started = 1;
	return 1;
}

/* ------------------------------------------------------------------ */
/* Finishing a syscall                                                */
/* ------------------------------------------------------------------ */

static long finish_getcwd(pid_t tid, struct tid_state *st,
			   unsigned long addr, size_t size)
{
	struct xyz_scratch *sc = st->scratch;
	if (!sc)
		return -ENOMEM;
	char *guest = xyz_scratch_alloc(sc, XYZ_PATH_MAX);
	if (!guest)
		return -ENOMEM;
	if (size == 0)
		return -EINVAL;
	if (get_guest_cwd(tid, st, guest, XYZ_PATH_MAX) < 0)
		return -EIO;
	size_t gl = strlen(guest) + 1;
	if (gl > size)
		return -ERANGE;
	if (xyz_mem_write(tid, addr, guest, gl) < 0)
		return -EFAULT;
	return (long)gl;
}

static long finish_result(pid_t tid, struct tid_state *st, long ret)
{
	const struct xyz_sc_info *info = xyz_sc_info(st->sc_id);
	struct xyz_scratch *sc = st->scratch;
	if (st->scratch)
		xyz_scratch_reset(st->scratch);

	if (st->force_error) {
		ret = st->force_error;
	} else if (st->post != XYZ_POST_NONE) {
		switch (st->post) {
		case XYZ_POST_STAT: {
			const char *host_path =
				(st->block && st->npaths >= 1) ?
				(const char *)(st->block + st->path_off[0]) : NULL;
			if (ret == 0)
				xyz_patch_stat(tid, st->post_addr, 0,
						host_path);
			break;
		}
		case XYZ_POST_STATX: {
			const char *host_path =
				(st->block && st->npaths >= 1) ?
				(const char *)(st->block + st->path_off[0]) : NULL;
			if (ret == 0)
				xyz_patch_statx(tid, st->post_addr, host_path);
			break;
		}
		case XYZ_POST_GETCWD:
			if (ret > 0 || ret == -ERANGE)
				ret = finish_getcwd(tid, st, st->post_addr,
						     st->post_size);
			break;
		case XYZ_POST_READLINK: {
			if (ret > 0 && st->post_addr && st->block &&
			    st->npaths >= 1) {
				if (!sc)
					break;
				char *guestbuf = xyz_scratch_alloc(sc,
								   XYZ_PATH_MAX);
				char *mapped = xyz_scratch_alloc(sc,
								  XYZ_PATH_MAX);
				char *proc_path = xyz_scratch_alloc(sc,
								    XYZ_PATH_MAX);
				char *target = xyz_scratch_alloc(sc,
								  XYZ_PATH_MAX);
				char *guest = xyz_scratch_alloc(sc,
								 XYZ_PATH_MAX);
				if (!guestbuf || !mapped || !proc_path ||
				    !target || !guest)
					break;
				/* If the kernel did not truncate the result, the
				 * guest buffer already contains the full target.  Map
				 * it in place and skip the duplicate host readlink
				 * and guest write when it does not change. */
				if ((size_t)ret < st->post_size &&
				    ret < (long)XYZ_PATH_MAX) {
					if (xyz_mem_read(tid, st->post_addr, guestbuf,
							  (size_t)ret) == 0) {
						guestbuf[ret] = '\0';
						if (xyz_map_host_to_guest(
							guestbuf, mapped,
							XYZ_PATH_MAX) != 0)
							copy_str(mapped,
								 XYZ_PATH_MAX,
								 guestbuf);
						size_t wlen = strlen(mapped);
						if (wlen == (size_t)ret &&
						    memcmp(mapped, guestbuf,
							   (size_t)ret) == 0)
							break;
						if (wlen > st->post_size)
							wlen = st->post_size;
						if (wlen > 0 &&
						    xyz_mem_write(tid,
								   st->post_addr,
								   mapped, wlen) == 0)
							ret = (long)wlen;
						else if (wlen > 0)
							ret = -EFAULT;
						break;
					}
				}
				const char *host_path =
					(const char *)(st->block +
							st->path_off[0]);
				const char *rp = host_path;
				if (strncmp(host_path, "/proc/self/", 11) == 0) {
					if (proc_tid_path(proc_path,
							   XYZ_PATH_MAX, tid,
							   host_path + 11) < 0)
						break;
					rp = proc_path;
				} else if (strncmp(host_path,
						    "/proc/thread-self/",
						    19) == 0) {
					if (proc_tid_path(proc_path,
							   XYZ_PATH_MAX, tid,
							   host_path + 19) < 0)
						break;
					rp = proc_path;
				}
				long n = engine_readlink(rp, target,
							  XYZ_PATH_MAX - 1);
				if (n > 0) {
					target[n] = '\0';
					if (xyz_map_host_to_guest(
							target, guest,
							XYZ_PATH_MAX) != 0)
						copy_str(guest, XYZ_PATH_MAX,
							 target);
					size_t wlen = strlen(guest);
					if (wlen > st->post_size)
						wlen = st->post_size;
					if (wlen > 0 &&
					    xyz_mem_write(tid, st->post_addr,
							   guest, wlen) == 0)
						ret = (long)wlen;
					else if (wlen > 0)
						ret = -EFAULT;
				}
			}
			break;
		}
		case XYZ_POST_RET0:
			ret = 0;
			break;
		case XYZ_POST_GETRES: {
			if (ret == 0) {
				unsigned int zero = 0;
				if (st->post_addr)
					xyz_mem_write(tid, st->post_addr,
						       &zero, sizeof(zero));
				if (st->post_addr2)
					xyz_mem_write(tid, st->post_addr2,
						       &zero, sizeof(zero));
				if (st->post_addr3)
					xyz_mem_write(tid, st->post_addr3,
						       &zero, sizeof(zero));
			}
			break;
		}
		case XYZ_POST_CAPGET: {
			if (ret == 0 && st->post_addr) {
				uint32_t version = 0;
				if (xyz_mem_read(tid, xyz_regs_arg(
						&st->orig_regs, 0),
						  &version,
						  sizeof(version)) < 0) {
					ret = -EFAULT;
					break;
				}
				unsigned int caps[6];
				for (int i = 0; i < 6; i++)
					caps[i] = 0xffffffffu;
				size_t n = version == 0x20080522 ?
24 : 12;
				if (xyz_mem_write(tid, st->post_addr,
						   caps, n) < 0)
					ret = -EFAULT;
			}
			break;
		}
		default:
			break;
		}
	}
	if (info && info->fake_skip)
		ret = 0;

	if (st->invalidates_cwd && ret == 0)
		cwd_clear_all();
	if (st->invalidates && ret == 0)
		xyz_cache_clear();
	return ret;
}

/*
 * Android's SELinux policy denies link()/linkat() for untrusted apps (neverallow
 * untrusted_app file_type:file link).  Dpkg and other tools still need a link to
 * succeed, so copy the source to a newly created destination with the same
 * exclusive-create semantics.  The inode identity is not preserved, but the
 * link itself is.
 */
#define XYZ_LINK_TRACK_MAX 128
struct xyz_link_track {
	char path[XYZ_PATH_MAX];
	int extra;
};
static struct xyz_link_track g_link_track[XYZ_LINK_TRACK_MAX];
static int g_link_track_count;
static int g_link_track_lock;

static void link_track_lock(void)
{
	while (__atomic_exchange_n(&g_link_track_lock, 1,
				    __ATOMIC_ACQUIRE) != 0)
		__asm__ __volatile__("" ::: "memory");
}

static void link_track_unlock(void)
{
	__atomic_store_n(&g_link_track_lock, 0, __ATOMIC_RELEASE);
}

int xyz_emulated_link_extra(const char *host_path)
{
	if (!host_path ||
	    __atomic_load_n(&g_link_track_count, __ATOMIC_ACQUIRE) == 0)
		return 0;
	link_track_lock();
	int extra = 0;
	int count = g_link_track_count;
	for (int i = 0; i < count; i++) {
		if (strcmp(g_link_track[i].path, host_path) == 0) {
			extra = g_link_track[i].extra;
			break;
		}
	}
	link_track_unlock();
	return extra;
}

static void link_track_add(const char *host_path)
{
	link_track_lock();
	for (int i = 0; i < g_link_track_count; i++) {
		if (strcmp(g_link_track[i].path, host_path) == 0) {
			g_link_track[i].extra++;
			link_track_unlock();
			return;
		}
	}
	if (g_link_track_count < XYZ_LINK_TRACK_MAX) {
		copy_str(g_link_track[g_link_track_count].path,
			 sizeof(g_link_track[g_link_track_count].path),
			 host_path);
		g_link_track[g_link_track_count].extra = 1;
		__atomic_store_n(&g_link_track_count,
				  g_link_track_count + 1,
				  __ATOMIC_RELEASE);
	}
	link_track_unlock();
}

static long copy_link_fallback(const char *src, const char *dst,
				struct xyz_scratch *sc)
{
	struct stat st;
	if (stat(src, &st) != 0)
		return -errno;
	if (!S_ISREG(st.st_mode))
		return -EPERM;
	int in = open(src, O_RDONLY | O_CLOEXEC);
	if (in < 0)
		return -errno;
	int out = open(dst, O_WRONLY | O_CREAT | O_EXCL | O_CLOEXEC,
			st.st_mode & 07777);
	if (out < 0) {
		int err = errno;
		close(in);
		return -err;
	}
	if (!sc)
		sc = xyz_main_scratch();
	char *buf = xyz_scratch_alloc(sc, 8192);
	if (!buf) {
		close(in);
		close(out);
		unlink(dst);
		return -ENOMEM;
	}
	long ret = 0;
	for (;;) {
		ssize_t n = read(in, buf, 8192);
		if (n == 0)
			break;
		if (n < 0) {
			if (errno == EINTR)
				continue;
			ret = -errno;
			break;
		}
		ssize_t off = 0;
		while (off < n) {
			ssize_t w = write(out, buf + off,
					  (size_t)(n - off));
			if (w < 0) {
				if (errno == EINTR)
					continue;
				ret = -errno;
				break;
			}
			off += w;
		}
		if (ret != 0)
			break;
	}
	if (ret == 0)
		(void)fchmod(out, st.st_mode & 07777);
	if (close(out) != 0 && ret == 0)
		ret = -errno;
	close(in);
	if (ret != 0)
		unlink(dst);
	return ret;
}

static long link_copy_fallback(struct tid_state *st, long raw)
{
	if ((raw != -EACCES && raw != -EPERM) ||
	    (st->sc_id != XYZ_SC_link && st->sc_id != XYZ_SC_linkat) ||
	    !st->block)
		return raw;
	const struct xyz_sc_info *info = xyz_sc_info(st->sc_id);
	if (!info)
		return raw;
	const char *src = NULL;
	const char *dst = NULL;
	for (int i = 0; i < st->npaths; i++) {
		const char *path =
			(const char *)(st->block + st->path_off[i]);
		if (st->path_arg[i] == info->path_arg[0])
			src = path;
		if (st->path_arg[i] == info->path_arg[1])
			dst = path;
	}
	if (!src || !dst)
		return raw;
	long ret = copy_link_fallback(src, dst, st->scratch);
	if (ret == 0) {
		link_track_add(src);
		link_track_add(dst);
	}
	return ret;
}

static void finish_syscall(pid_t tid, struct tid_state *st,
			    const struct xyz_regs *cur)
{
	long raw = xyz_regs_ret(cur);
	raw = link_copy_fallback(st, raw);
	long ret = finish_result(tid, st, raw);

	if (st->modified) {
		struct xyz_regs out = st->orig_regs;
		xyz_regs_set_ret(&out, ret);
		xyz_setregs(tid, &out);
	} else if (ret != xyz_regs_ret(cur)) {
		struct xyz_regs out = *cur;
		xyz_regs_set_ret(&out, ret);
		xyz_setregs(tid, &out);
	}

	clear_pending(st);
}

/* ------------------------------------------------------------------ */
/* Stop handlers                                                       */
/* ------------------------------------------------------------------ */

static void resume_syscall(pid_t tid, int sig)
{
	if (ptrace(PTRACE_SYSCALL, tid, 0, (void *)(long)sig) < 0 &&
	    errno != ESRCH)
		xyz_log("ptrace(SYSCALL, %d): %s", (int)tid, strerror(errno));
}

static void resume_cont(pid_t tid, int sig)
{
	if (ptrace(PTRACE_CONT, tid, 0, (void *)(long)sig) < 0 &&
	    errno != ESRCH)
		xyz_log("ptrace(CONT, %d): %s", (int)tid, strerror(errno));
}

static void resume_plain(pid_t tid, struct tid_state *st, int sig)
{
	if (g_mode == MODE_SECCOMP && !st->in_syscall)
		resume_cont(tid, sig);
	else
		resume_syscall(tid, sig);
}

static void handle_seccomp_event(pid_t tid, struct tid_state *st)
{
	struct xyz_regs regs;
	st->fresh = 0;
	st->initial_stop = 0;
	int gr = xyz_getregs(tid, &regs);
	if (gr < 0) {
		xyz_log("getregs(%d): %s", (int)tid, strerror(-gr));
		resume_cont(tid, 0);
		return;
	}
	int handled;
	if (g_mode == MODE_PTRACE && st->sc_valid && st->in_syscall) {
		/* On kernels that report the ptrace syscall-entry stop before
		 * seccomp, the pending translation was already built from the
		 * original guest registers.  The registers now hold the
		 * translated values, so do not resolve them as a guest path
		 * a second time. */
		g_mode = MODE_SECCOMP;
		g_seccomp_first = 0;
		handled = 1;
		XYZ_DBG("seccomp event after ptrace entry tid=%d id=%d",
			 (int)tid, (int)st->sc_id);
	} else {
		if (g_mode == MODE_PTRACE)
			g_seccomp_first = g_kernel_seccomp_first;
		if (g_mode != MODE_NESTED)
			g_mode = MODE_SECCOMP;
		XYZ_DBG("seccomp event tid=%d nr=%ld",
			 (int)tid, xyz_regs_nr(&regs));
		handled = prepare_syscall(tid, st, &regs);
	}
	XYZ_DBG("seccomp event handled=%d id=%d need_exit=%d modified=%d",
		 handled, (int)st->sc_id, st->need_exit, st->modified);
	if (!handled) {
		resume_cont(tid, 0);
		return;
	}
	if (st->modified) {
		struct xyz_regs mod;
		int wr = write_block_and_build_regs(tid, st, &mod);
		if (wr == 0) {
			if (xyz_setregs(tid, &mod) < 0) {
				xyz_log("setregs(%d): %s", (int)tid,
					 strerror(errno));
				kill(tid, SIGKILL);
				return;
			}
			if (xyz_regs_nr(&mod) < 0 && g_mode != MODE_NESTED)
				(void)xyz_set_syscall_no(tid, xyz_regs_nr(&mod));
			XYZ_DBG("setregs tid=%d nr=%ld arg0=%lx",
				 (int)tid, xyz_regs_nr(&mod),
				 xyz_regs_arg(&mod, 0));
			if (xyz_debug && st->path_off[0] < st->block_len) {
				char rb[128];
				if (xyz_mem_read(tid, xyz_regs_arg(&mod, 0),
						  rb, sizeof(rb) - 1) == 0) {
					rb[sizeof(rb) - 1] = 0;
					XYZ_DBG("readback arg0='%s'", rb);
				}
			}
		} else {
			xyz_log("write translated args(%d): %s",
				 (int)tid, strerror(-wr));
			/* Never resume with untranslated guest arguments. */
			st->force_error = -EFAULT;
			st->need_exit = 1;
			struct xyz_regs bad = st->orig_regs;
			xyz_regs_set_nr(&bad, -1);
			xyz_regs_set_ret(&bad, -EFAULT);
			if (xyz_setregs(tid, &bad) < 0) {
				kill(tid, SIGKILL);
				return;
			}
			if (g_mode != MODE_NESTED)
				(void)xyz_set_syscall_no(tid, -1);
		}
	}
	if (st->need_exit) {
		st->in_syscall = 1;
		/* On seccomp-before-ptrace kernels, the next syscall stop is
		 * the ptrace entry stop; skip it and wait for the exit stop. */
		st->seccomp_skip_entry = g_seccomp_first;
		resume_syscall(tid, 0);
	} else {
		clear_pending(st);
		resume_cont(tid, 0);
	}
}

static void handle_syscall_ptrace(pid_t tid, struct tid_state *st)
{
	st->fresh = 0;
	struct xyz_regs regs;
	if (xyz_getregs(tid, &regs) < 0) {
		resume_syscall(tid, 0);
		return;
	}

	XYZ_DBG("ptrace syscall tid=%d in=%d nr=%ld", (int)tid, st->in_syscall, xyz_regs_nr(&regs));
	if (!st->in_syscall) {
		int handled = prepare_syscall(tid, st, &regs);
		XYZ_DBG("  prepared handled=%d id=%d mod=%d need_exit=%d err=%d", handled, (int)st->sc_id, st->modified, st->need_exit, st->force_error);
		if (handled && st->modified) {
			struct xyz_regs mod;
			if (write_block_and_build_regs(tid, st, &mod) == 0) {
				if (xyz_setregs(tid, &mod) < 0) {
					xyz_log("setregs(%d): %s", (int)tid,
						 strerror(errno));
					kill(tid, SIGKILL);
					return;
				}
				if (g_mode != MODE_NESTED && xyz_regs_nr(&mod) < 0)
					(void)xyz_set_syscall_no(
						tid, xyz_regs_nr(&mod));
			} else {
				/* Never resume with untranslated arguments. */
				st->force_error = -EFAULT;
				st->need_exit = 1;
				struct xyz_regs bad = st->orig_regs;
				xyz_regs_set_nr(&bad, -1);
				xyz_regs_set_ret(&bad, -EFAULT);
				if (xyz_setregs(tid, &bad) < 0) {
					kill(tid, SIGKILL);
					return;
				}
				if (g_mode != MODE_NESTED)
					(void)xyz_set_syscall_no(tid, -1);
			}
		}
		st->in_syscall = 1;
	} else {
		if (st->sc_valid)
			finish_syscall(tid, st, &regs);
		st->in_syscall = 0;
	}
	resume_syscall(tid, 0);
}

static void handle_syscall_seccomp_exit(pid_t tid, struct tid_state *st)
{
	if (st->seccomp_skip_entry) {
		st->seccomp_skip_entry = 0;
		XYZ_DBG("seccomp ptrace-entry stop skipped tid=%d", (int)tid);
		resume_syscall(tid, 0);
		return;
	}
	struct xyz_regs regs;
	int gr = xyz_getregs(tid, &regs);
	XYZ_DBG("seccomp exit tid=%d gr=%d valid=%d ret=%ld", (int)tid,
		 gr, st->sc_valid, gr == 0 ? xyz_regs_ret(&regs) : 0);
	if (gr == 0 && st->sc_valid)
		finish_syscall(tid, st, &regs);
	st->in_syscall = 0;
	resume_cont(tid, 0);
}

static void handle_syscall_nested(pid_t tid, struct tid_state *st)
{
	st->fresh = 0;
	struct xyz_regs regs;
	if (xyz_getregs(tid, &regs) < 0) {
		resume_syscall(tid, 0);
		return;
	}

	XYZ_DBG("nested tid=%d phase=%d nr=%ld pc=%lx", (int)tid, st->phase, xyz_regs_nr(&regs), xyz_regs_pc(&regs));
	switch (st->phase) {
	case PH_IDLE: {
		if (g_started && in_outer_engine(xyz_regs_pc(&regs))) {
			resume_syscall(tid, 0);
			return;
		}
		int handled = prepare_syscall(tid, st, &regs);
		XYZ_DBG("  nested prepared handled=%d id=%d mod=%d need_exit=%d err=%d", handled, (int)st->sc_id, st->modified, st->need_exit, st->force_error);
		/* A syscall we learned is not trapped by the outer sandbox
		 * runs natively, so its register rewrite has to happen at
		 * entry (and its exit stop is the real result). */
		if (handled && st->sc_id >= 0 && st->sc_id < XYZ_SC_COUNT &&
		    g_nested_notrap[st->sc_id] && st->modified) {
			struct xyz_regs mod;
			if (write_block_and_build_regs(tid, st, &mod) == 0)
				xyz_setregs(tid, &mod);
		}
		st->phase = handled ? PH_ENTRY : PH_IDLE;
		resume_syscall(tid, 0);
		return;
	}
	case PH_ENTRY:
		if (st->sc_id >= 0 && st->sc_id < XYZ_SC_COUNT &&
		    g_nested_notrap[st->sc_id]) {
			if (st->sc_valid)
				finish_syscall(tid, st, &regs);
			st->phase = PH_IDLE;
			resume_syscall(tid, 0);
			return;
		}
		st->pre_exit_regs = regs;
		st->phase = PH_WAIT_SIGSYS;
		resume_syscall(tid, 0);
		return;
	case PH_WAIT_SIGSYS: {
		if (st->sc_valid)
			finish_syscall(tid, st, &st->pre_exit_regs);
		if (st->sc_id >= 0 && st->sc_id < XYZ_SC_COUNT)
			g_nested_notrap[st->sc_id] = 1;
		st->phase = PH_IDLE;
		if (g_started && in_outer_engine(xyz_regs_pc(&regs))) {
			resume_syscall(tid, 0);
			return;
		}
		int handled = prepare_syscall(tid, st, &regs);
		st->phase = handled ? PH_ENTRY : PH_IDLE;
		resume_syscall(tid, 0);
		return;
	}
	case PH_INSIG:
		if (xyz_regs_nr(&regs) == __NR_rt_sigreturn)
			st->phase = st->sc_valid ? PH_FINAL : PH_IDLE;
		resume_syscall(tid, 0);
		return;
	case PH_FINAL:
		XYZ_DBG("  nested final nr=%ld ret=%ld", xyz_regs_nr(&regs), xyz_regs_ret(&regs));
		if (st->sc_valid)
			finish_syscall(tid, st, &regs);
		st->phase = PH_IDLE;
		resume_syscall(tid, 0);
		return;
	default:
		st->phase = PH_IDLE;
		resume_syscall(tid, 0);
		return;
	}
}

static void handle_signal_stop(pid_t tid, struct tid_state *st, int sig)
{
	if (sig == SIGSYS && is_seccomp_siginfo(tid)) {
		XYZ_DBG("nested SIGSYS tid=%d sc_valid=%d phase=%d", (int)tid, st->sc_valid, st->phase);
		if (g_mode == MODE_NESTED) {
			int prepared_here = 0;
			if (!st->sc_valid) {
				/* Seccomp ran before the ptrace entry stop. */
				struct xyz_regs entry_regs;
				if (xyz_getregs(tid, &entry_regs) == 0 &&
				    prepare_syscall(tid, st, &entry_regs) >= 0)
					prepared_here = 1;
			}
			if (st->sc_valid &&
			    (prepared_here ||
			     st->phase == PH_ENTRY ||
			     st->phase == PH_WAIT_SIGSYS)) {
				struct xyz_regs mod;
				if (write_block_and_build_regs(tid, st,
								&mod) == 0)
					xyz_setregs(tid, &mod);
			}
			st->phase = PH_INSIG;
			st->in_sigsys = 1;
			ptrace(PTRACE_SYSCALL, tid, 0,
			       (void *)(long)SIGSYS);
			return;
		}
		g_mode = MODE_NESTED;
		refresh_outer_maps(tid);
		if (ptrace(PTRACE_SETOPTIONS, tid, 0,
			   (void *)(unsigned long)(XYZ_PTRACE_OPTS |
						    PTRACE_O_TRACEEXEC)) < 0 &&
		    errno != ESRCH)
			xyz_log("ptrace(SETOPTIONS, %d): %s", (int)tid,
				 strerror(errno));
		if (!st->sc_valid) {
			/* Seccomp runs before the ptrace entry stop on some
			 * kernels (Linux 4.4), so prepare this first syscall
			 * from its original registers now. */
			struct xyz_regs entry_regs;
			if (xyz_getregs(tid, &entry_regs) == 0)
				(void)prepare_syscall(tid, st, &entry_regs);
		}
		if (st->sc_valid) {
			struct xyz_regs mod;
			if (write_block_and_build_regs(tid, st, &mod) == 0)
				xyz_setregs(tid, &mod);
		}
		st->phase = PH_INSIG;
		st->in_sigsys = 1;
		ptrace(PTRACE_SYSCALL, tid, 0, (void *)(long)SIGSYS);
		return;
	}
	resume_plain(tid, st, sig);
}

/* ------------------------------------------------------------------ */
/* In-process seccomp RET_TRAP mode (no ptrace)                        */
/* ------------------------------------------------------------------ */

static void systrap_sigsys(int sig, siginfo_t *si, void *ucp);

#if defined(__x86_64__)
static int detect_fsgsbase(void)
{
	unsigned int eax = 0, ebx = 0, ecx = 0, edx = 0;
	__asm__ volatile("cpuid"
			 : "=a"(eax), "=b"(ebx), "=c"(ecx), "=d"(edx)
			 : "a"(0));
	if (eax < 7)
		return 0;
	eax = 7;
	ecx = 0;
	__asm__ volatile("cpuid"
			 : "=a"(eax), "=b"(ebx), "=c"(ecx), "=d"(edx)
			 : "a"(7), "c"(0));
	if ((ebx & 1u) == 0)
		return 0;
	/* Linux enables CR4.FSGSBASE for userspace since 5.9. */
	struct utsname u;
	if (uname(&u) != 0)
		return 0;
	int maj = 0, min = 0;
	if (sscanf(u.release, "%d.%d", &maj, &min) != 2)
		return 0;
	return maj > 5 || (maj == 5 && min >= 9);
}
#endif

static int capture_exec_ranges(void)
{
	FILE *f = fopen("/proc/self/maps", "r");
	if (!f)
		return -errno;
	char line[1024];
	g_exec_range_count = 0;
	while (fgets(line, sizeof(line), f) &&
	       g_exec_range_count < (int)(sizeof(g_exec_ranges) /
					   sizeof(g_exec_ranges[0]))) {
		unsigned long start = 0, end = 0;
		char perms[8];
		if (sscanf(line, "%lx-%lx %7s", &start, &end, perms) != 3)
			continue;
		if (end <= start || perms[2] != 'x')
			continue;
		g_exec_ranges[g_exec_range_count].start = start;
		g_exec_ranges[g_exec_range_count].end = end;
		g_exec_range_count++;
	}
	fclose(f);
	return g_exec_range_count > 0 ? 0 : -EINVAL;
}

static int setup_systrap_handler(void)
{
	/* An inherited blocked SIGSYS would make the first seccomp trap fatal. */
	sigset_t unblock;
	sigemptyset(&unblock);
	sigaddset(&unblock, SIGSYS);
	sigprocmask(SIG_UNBLOCK, &unblock, NULL);

	/*
	 * Do not run on SA_ONSTACK: guest programs such as grep replace the
	 * alternate stack with a small one (glibc's SIGSTKSZ), which is too
	 * small for the path/loader work done in this handler.  Running on
	 * the guest's normal stack also leaves the guest's own sigaltstack
	 * semantics untouched.
	 */
	struct sigaction sa;
	memset(&sa, 0, sizeof(sa));
	sa.sa_sigaction = systrap_sigsys;
	sa.sa_flags = SA_SIGINFO | SA_NODEFER;
	sigfillset(&sa.sa_mask);
	sigdelset(&sa.sa_mask, SIGSEGV);
	sigdelset(&sa.sa_mask, SIGBUS);
	sigdelset(&sa.sa_mask, SIGSYS);
	if (sigaction(SIGSYS, &sa, &g_saved_sigsys) != 0) {
		return -errno;
	}
	g_have_saved_sigsys = 1;
	(void)xyz_mem_enable_direct();
	return 0;
}

static void systrap_restore_handler(void)
{
	xyz_mem_restore_fault_handlers();
	if (g_have_saved_sigsys) {
		(void)sigaction(SIGSYS, &g_saved_sigsys, NULL);
		g_have_saved_sigsys = 0;
	}
}

static void systrap_fail(const char *cmd, int err)
{
	fprintf(stderr, "xyzroot: cannot exec %s: %s\n",
		cmd ? cmd : "(null)", strerror(err));
	fflush(stderr);
	exit((err == ENOENT || err == ENOTDIR) ? 127 : 126);
}

static long systrap_handle_exec(pid_t tid, struct tid_state *st,
				 const struct xyz_regs *regs,
				 unsigned long *entry_out,
				 unsigned long *sp_out, int *do_jump)
{
	const struct xyz_sc_info *info = xyz_sc_info(st->sc_id);
	if (!info || st->npaths < 1 || !st->block)
		return -ENOENT;
	const char *host_path = (const char *)(st->block + st->path_off[0]);
	struct stat sb;
	if (stat(host_path, &sb) != 0)
		return -errno;
	if (S_ISDIR(sb.st_mode))
		return -EACCES;
	if (access(host_path, X_OK) != 0)
		return -errno;
	int path_arg = info->path_arg[0];
	struct xyz_scratch *sc = st->scratch;
	if (!sc)
		return -ENOMEM;
	char *guest_path = xyz_scratch_alloc(sc, XYZ_PATH_MAX);
	if (!guest_path)
		return -ENOMEM;
	size_t glen = 0;
	int er = xyz_read_cstr(tid, xyz_regs_arg(regs, path_arg),
				guest_path, XYZ_PATH_MAX, &glen);
	if (er < 0)
		return er;
	if (glen == 0)
		return -ENOENT;

	unsigned long argv_addr = xyz_regs_arg(regs,
		st->sc_id == XYZ_SC_execve ? 1 : 2);
	unsigned long envp_addr = xyz_regs_arg(regs,
		st->sc_id == XYZ_SC_execve ? 2 : 3);
	int argc = 0, envc = 0;
	int rc = read_ptr_array(tid, argv_addr, g_st_argv, 1024, &argc);
	if (rc < 0)
		return rc;
	if (argc < 1024)
		g_st_argv[argc] = 0;
	rc = read_ptr_array(tid, envp_addr, g_st_envp, 1024, &envc);
	if (rc < 0)
		return rc;
	if (envc < 1024)
		g_st_envp[envc] = 0;

	int rc2 = xyz_loader_prepare(host_path, guest_path,
				       (char *const *)g_st_argv,
				       (char *const *)g_st_envp,
				       entry_out, sp_out, tid, sc);
	if (rc2 == 0)
		*do_jump = 1;
	return rc2;
}

static void systrap_restore_guest_mask(void *ucp)
{
	ucontext_t *uc = (ucontext_t *)ucp;
	sigset_t mask = uc->uc_sigmask;
	sigdelset(&mask, SIGSYS);
	sigprocmask(SIG_SETMASK, &mask, NULL);
}

static int systrap_handle(void *ucp, pid_t tid, struct tid_state *st,
			   const struct xyz_regs *in_regs)
{
	struct xyz_regs regs = *in_regs;
	g_mode = MODE_SYSTRAP;
	ucontext_t *uc = (ucontext_t *)ucp;
	(void)uc;

	/* Turn CLONE_VFORK clones into fork-like clones.  The child resumes
	 * the guest through the ordinary signal return path (with return
	 * value 0), so the vfork parent is never left sleeping on an exec
	 * that we perform in-process. */
	int nr = (int)xyz_regs_nr(&regs);
#ifdef SYS_fstat
	if (nr == SYS_fstat) {
		/* fstat has no path to translate; it only needs the uid/gid
		 * patch.  Keep this common syscall out of the generic prepare/
		 * finish machinery. */
		long r = xyz_raw_syscall((long)SYS_fstat,
					  (long)xyz_regs_arg(&regs, 0),
					  (long)xyz_regs_arg(&regs, 1),
					  (long)xyz_regs_arg(&regs, 2),
					  (long)xyz_regs_arg(&regs, 3),
					  (long)xyz_regs_arg(&regs, 4),
					  (long)xyz_regs_arg(&regs, 5));
		if (r == 0)
			xyz_patch_stat(tid, xyz_regs_arg(&regs, 1), 0, NULL);
		xyz_uc_set_ret(ucp, r);
		return 0;
	}
#endif
	if (nr == SYS_clone) {
		unsigned long flags = xyz_regs_arg(&regs, 0);
		if (flags & CLONE_VFORK) {
			unsigned long nf = flags &
				~(unsigned long)(CLONE_VM | CLONE_VFORK);
			/*
			 * Without CLONE_VM the child must inherit the
			 * handler's stack through the COW copy.  Keeping the
			 * guest's child_stack would resume this handler on the
			 * guest stack and corrupt its frame before rt_sigreturn
			 * restores the guest SP.
			 */
			long r = xyz_raw_syscall((long)SYS_clone,
				(long)nf,
				0,
				(long)xyz_regs_arg(&regs, 2),
				(long)xyz_regs_arg(&regs, 3),
				(long)xyz_regs_arg(&regs, 4), 0);
			xyz_uc_set_ret(ucp, r);
			return 0;
		}
	}
#ifdef SYS_vfork
	if (nr == SYS_vfork) {
		long r = xyz_raw_syscall((long)SYS_clone, SIGCHLD,
					  0, 0, 0, 0, 0);
		xyz_uc_set_ret(ucp, r);
		return 0;
	}
#endif

	if (nr == SYS_rt_sigaction) {
		int signum = (int)xyz_regs_arg(&regs, 0);
		unsigned long act = xyz_regs_arg(&regs, 1);
		unsigned long oldact = xyz_regs_arg(&regs, 2);
		int sigsetsize = (int)xyz_regs_arg(&regs, 3);
		if (signum == SIGSYS) {
			/* The kernel disposition must stay our handler. */
			if (sigsetsize != 8) {
				xyz_uc_set_ret(ucp, -EINVAL);
				return 0;
			}
			while (__atomic_exchange_n(&g_sigaction_shadow_lock,
						    1, __ATOMIC_ACQUIRE) != 0)
				__asm__ __volatile__("" ::: "memory");
			unsigned char incoming[32];
			if (act &&
			    xyz_mem_read(tid, act, incoming,
					  sizeof(incoming)) < 0) {
				__atomic_store_n(&g_sigaction_shadow_lock, 0,
						  __ATOMIC_RELEASE);
				xyz_uc_set_ret(ucp, -EFAULT);
				return 0;
			}
			if (oldact &&
			    xyz_mem_write(tid, oldact,
					   g_guest_sigsys_action,
					   sizeof(g_guest_sigsys_action)) < 0) {
				__atomic_store_n(&g_sigaction_shadow_lock, 0,
						  __ATOMIC_RELEASE);
				xyz_uc_set_ret(ucp, -EFAULT);
				return 0;
			}
			if (act)
				memcpy(g_guest_sigsys_action, incoming,
				       sizeof(incoming));
			__atomic_store_n(&g_sigaction_shadow_lock, 0,
					  __ATOMIC_RELEASE);
			xyz_uc_set_ret(ucp, 0);
			return 0;
		}
		unsigned long act_ptr = act;
		int caught = 1;
		unsigned char act_buf[32];
		if (act && sigsetsize == 8) {
			if (xyz_mem_read(tid, act, act_buf,
					  sizeof(act_buf)) < 0) {
				xyz_uc_set_ret(ucp, -EFAULT);
				return 0;
			}
			unsigned long handler = 0;
			memcpy(&handler, act_buf, sizeof(handler));
			caught = (handler != (unsigned long)SIG_DFL &&
				  handler != (unsigned long)SIG_IGN);
			uint64_t mask = 0;
			memcpy(&mask, act_buf + sizeof(act_buf) -
			       sizeof(mask), sizeof(mask));
			mask &= ~(1ULL << (SIGSYS - 1));
			memcpy(act_buf + sizeof(act_buf) -
			       sizeof(mask), &mask, sizeof(mask));
			act_ptr = (unsigned long)act_buf;
		}
		if (act && signum > 0 &&
		    signum < (int)sizeof(g_guest_sig_dirty))
			__atomic_store_n(&g_guest_sig_dirty[signum], caught,
					  __ATOMIC_RELEASE);
		int is_fault_sig = (signum == SIGSEGV ||
				     signum == SIGBUS);
		int restore_after = 0;
		if (is_fault_sig && (act != 0 || oldact != 0) &&
		    xyz_mem_direct_active()) {
			xyz_mem_disable_direct();
			if (act != 0 && oldact == 0)
				restore_after = 0;
			else {
				xyz_mem_restore_fault_handlers();
				restore_after = (act == 0 && oldact != 0);
			}
		}
		long r = xyz_raw_syscall((long)SYS_rt_sigaction,
			(long)signum,
			act_ptr, oldact,
			(long)sigsetsize,
			(long)xyz_regs_arg(&regs, 4),
			(long)xyz_regs_arg(&regs, 5));
		if (restore_after)
			(void)xyz_mem_enable_direct();
		xyz_uc_set_ret(ucp, r);
		return 0;
	}
#ifdef SYS_rt_sigprocmask
	if (nr == SYS_rt_sigprocmask) {
		int how = (int)xyz_regs_arg(&regs, 0);
		unsigned long setp = xyz_regs_arg(&regs, 1);
		unsigned long oldsetp = xyz_regs_arg(&regs, 2);
		size_t sigsetsize = (size_t)xyz_regs_arg(&regs, 3);
		if (sigsetsize != sizeof(uint64_t)) {
			long r = xyz_raw_syscall((long)SYS_rt_sigprocmask,
				(long)how, (long)setp, (long)oldsetp,
				(long)sigsetsize, 0, 0);
			xyz_uc_set_ret(ucp, r);
			return 0;
		}
		uint64_t old_mask = 0;
		memcpy(&old_mask, &uc->uc_sigmask, sizeof(old_mask));
		int prev = st->sigsys_blocked;
		if (oldsetp) {
			uint64_t visible_old = old_mask;
			if (prev)
				visible_old |= 1ULL << (SIGSYS - 1);
			else
				visible_old &= ~(1ULL << (SIGSYS - 1));
			if (xyz_mem_write(tid, oldsetp, &visible_old,
					   sizeof(visible_old)) < 0) {
				xyz_uc_set_ret(ucp, -EFAULT);
				return 0;
			}
		}
		if (setp) {
			uint64_t guest_set = 0;
			if (xyz_mem_read(tid, setp, &guest_set,
					  sizeof(guest_set)) < 0) {
				xyz_uc_set_ret(ucp, -EFAULT);
				return 0;
			}
			int wanted =
				(guest_set & (1ULL << (SIGSYS - 1))) != 0;
			uint64_t kernel_set =
				guest_set & ~(1ULL << (SIGSYS - 1));
			uint64_t new_mask;
			int new_prev;
			switch (how) {
			case SIG_BLOCK:
				new_mask = old_mask | kernel_set;
				new_prev = prev || wanted;
				break;
			case SIG_UNBLOCK:
				new_mask = old_mask & ~kernel_set;
				new_prev = prev && !wanted;
				break;
			case SIG_SETMASK:
				new_mask = kernel_set;
				new_prev = wanted;
				break;
			default:
				xyz_uc_set_ret(ucp, -EINVAL);
				return 0;
			}
			new_mask &= ~(1ULL << (SIGSYS - 1));
			memcpy(&uc->uc_sigmask, &new_mask, sizeof(new_mask));
			if (new_prev != prev)
				st->sigsys_blocked = new_prev;
		}
		xyz_uc_set_ret(ucp, 0);
		return 0;
	}

#endif
	int handled = prepare_syscall(tid, st, &regs);
	if (!handled) {
		xyz_uc_set_ret(ucp, -ENOSYS);
		return 0;
	}
	if (st->force_error) {
		long ret = finish_result(tid, st, st->force_error);
		clear_pending(st);
		xyz_uc_set_ret(ucp, ret);
		return 0;
	}
	const struct xyz_sc_info *info = xyz_sc_info(st->sc_id);
	if (info && info->is_exec) {
		unsigned long entry = 0, sp = 0;
		int do_jump = 0;
		long ret = systrap_handle_exec(tid, st, &regs,
						&entry, &sp, &do_jump);
		clear_pending(st);
		if (do_jump) {
			g_systrap_jump_entry = entry;
			g_systrap_jump_sp = sp;
			return 1;
		}
		xyz_uc_set_ret(ucp, ret);
		return 0;
	}
	if (st->synth_ret) {
		long val = st->synth_value;
		clear_pending(st);
		xyz_uc_set_ret(ucp, val);
		return 0;
	}
	if (info && (st->sc_id == XYZ_SC_readlink ||
		      st->sc_id == XYZ_SC_readlinkat) &&
	    xyz_self_exe_guest[0] && st->block && st->npaths >= 1 &&
	    is_self_exe_path((const char *)(st->block + st->path_off[0]),
			      tid)) {
		unsigned long baddr =
			xyz_regs_arg(&st->orig_regs, info->buf_arg);
		unsigned long bsize =
			xyz_regs_arg(&st->orig_regs, info->readlink_size_arg);
		if (bsize == 0) {
			clear_pending(st);
			xyz_uc_set_ret(ucp, -EINVAL);
			return 0;
		}
		size_t len = strlen(xyz_self_exe_guest);
		if (len > bsize)
			len = bsize;
		if (len > 0 && xyz_mem_write(tid, baddr, xyz_self_exe_guest,
					      len) < 0) {
			clear_pending(st);
			xyz_uc_set_ret(ucp, -EFAULT);
			return 0;
		}
		clear_pending(st);
		xyz_uc_set_ret(ucp, (long)len);
		return 0;
	}
	if (st->sc_id == XYZ_SC_getcwd) {
		long r = finish_getcwd(tid, st,
					xyz_regs_arg(&st->orig_regs, 0),
					(size_t)xyz_regs_arg(&st->orig_regs, 1));
		clear_pending(st);
		xyz_uc_set_ret(ucp, r);
		return 0;
	}
	long a[6];
	for (int i = 0; i < 6; i++)
		a[i] = (long)xyz_regs_arg(&st->orig_regs, i);
	if (st->block) {
		for (int i = 0; i < st->npaths; i++) {
			int ai = st->path_arg[i];
			if (ai >= 0 && ai < 6)
				a[ai] = (long)(st->block +
						st->path_off[i]);
		}
	}
	long raw = xyz_raw_syscall((long)xyz_regs_nr(&st->orig_regs),
				    a[0], a[1], a[2], a[3], a[4], a[5]);
	raw = link_copy_fallback(st, raw);
	long ret = finish_result(tid, st, raw);
	clear_pending(st);
	xyz_uc_set_ret(ucp, ret);
	return 0;
}

static void __attribute__((no_stack_protector))
systrap_exit_thread(int sig)
{
	(void)sig;
	xyz_raw_syscall(SYS_exit, 0, 0, 0, 0, 0, 0);
	__builtin_unreachable();
}

struct xyz_dirent64 {
	uint64_t d_ino;
	int64_t d_off;
	unsigned short d_reclen;
	unsigned char d_type;
	char d_name[];
} __attribute__((packed));

static int task_tids(pid_t *out, int cap)
{
	int fd = (int)xyz_raw_syscall(SYS_openat, AT_FDCWD,
				      (long)"/proc/self/task",
				      O_RDONLY | O_DIRECTORY | O_CLOEXEC,
				      0, 0, 0);
	if (fd < 0)
		return -1;
	int n = 0;
	static char buf[4096];
	memset(buf, 0, sizeof(buf));
	for (;;) {
		long r = xyz_raw_syscall(SYS_getdents64, fd, (long)buf,
					  sizeof(buf), 0, 0, 0);
		if (r <= 0)
			break;
		for (long off = 0; off < r;) {
			struct xyz_dirent64 *de =
				(struct xyz_dirent64 *)(buf + off);
			if (de->d_reclen == 0)
				break;
			const char *name = de->d_name;
			const char *name_end =
				(const char *)de + de->d_reclen;
			if (name < name_end && name[0] >= '0' &&
			    name[0] <= '9') {
				pid_t tid = 0;
				const char *q = name;
				while (q < name_end && *q >= '0' && *q <= '9')
					tid = tid * 10 + (*q++ - '0');
				if (q < name_end && *q == '\0') {
					if (n < cap)
						out[n] = tid;
					n++;
				}
			}
			off += de->d_reclen;
		}
	}
	(void)xyz_raw_syscall(SYS_close, fd, 0, 0, 0, 0, 0);
	return n;
}

static int thread_sigblk(pid_t tid, unsigned long long *mask)
{
	char path[64];
	char line[256];
	snprintf(path, sizeof(path), "/proc/self/task/%d/status", (int)tid);
	FILE *f = fopen(path, "r");
	if (!f)
		return -1;
	int ok = -1;
	while (fgets(line, sizeof(line), f)) {
		if (strncmp(line, "SigBlk:", 7) == 0) {
			*mask = strtoull(line + 7, NULL, 16);
			ok = 0;
			break;
		}
	}
	fclose(f);
	return ok;
}

int xyz_stop_other_threads(void)
{
	pid_t tids[256];
	int n = task_tids(tids, 256);
	if (n <= 1)
		return 0;
	if (n > 256)
		return -EAGAIN;
	/* Stop new handlers and ask them to leave before enumerating the
	 * threads we need to kill; waiting exec handlers check this flag. */
	__atomic_store_n(&g_exec_in_progress, 1, __ATOMIC_RELEASE);
	int wait_spins = 0;
	while (__atomic_load_n(&g_handler_active, __ATOMIC_ACQUIRE) != 0) {
		if (++wait_spins > 64) {
			xyz_raw_syscall(SYS_sched_yield,
					 0, 0, 0, 0, 0, 0);
			wait_spins = 0;
		}
		__asm__ __volatile__("" ::: "memory");
	}
	n = task_tids(tids, 256);
	if (n <= 1)
		return 0;
	if (n > 256)
		return -EAGAIN;
	pid_t self_tid = (pid_t)xyz_raw_syscall(SYS_gettid,
						0, 0, 0, 0, 0, 0);
	unsigned long long blocked[256];
	for (int i = 0; i < n; i++) {
		if (tids[i] == self_tid)
			blocked[i] = 0;
		else if (thread_sigblk(tids[i], &blocked[i]) != 0)
			return -EAGAIN;
	}
	int kill_sig = -1;
	for (int sig = 64; sig >= 32; sig--) {
		int ok = 1;
		for (int i = 0; i < n; i++) {
			if (tids[i] != self_tid &&
			    (blocked[i] & (1ULL << (sig - 1)))) {
				ok = 0;
				break;
			}
		}
		if (ok) {
			kill_sig = sig;
			break;
		}
	}
	if (kill_sig < 0)
		return -EAGAIN;
	struct sigaction sa;
	struct sigaction old;
	memset(&sa, 0, sizeof(sa));
	sa.sa_handler = systrap_exit_thread;
	sigemptyset(&sa.sa_mask);
	if (sigaction(kill_sig, &sa, &old) != 0)
		return -EAGAIN;
	pid_t self_pid = getpid();
	struct timespec settle = { 0, 1000000 };
	xyz_raw_syscall(SYS_nanosleep, (long)&settle,
			 0, 0, 0, 0, 0);
	int remaining = n;
	for (int attempt = 0; attempt < 500 && remaining > 1; attempt++) {
		int nn = task_tids(tids, 256);
		if (nn <= 1 || nn > 256) {
			remaining = nn;
			break;
		}
		remaining = nn;
		for (int i = 0; i < nn; i++) {
			if (tids[i] == self_tid)
				continue;
			xyz_raw_syscall(SYS_tgkill, (long)self_pid,
					 (long)tids[i], kill_sig,
					 0, 0, 0);
		}
		struct timespec ts = { 0, 1000000 };
		xyz_raw_syscall(SYS_nanosleep, (long)&ts,
				 0, 0, 0, 0, 0);
	}
	struct sigaction d;
	memset(&d, 0, sizeof(d));
	d.sa_handler = (old.sa_handler == SIG_IGN) ?
SIG_IGN : SIG_DFL;
	sigemptyset(&d.sa_mask);
	sigaction(kill_sig, &d, NULL);
	return remaining > 1 ?
-EAGAIN : 0;
}

static void reset_guest_signals(void)
{
	for (int sig = 1; sig < (int)sizeof(g_guest_sig_dirty); sig++) {
		if (!__atomic_exchange_n(&g_guest_sig_dirty[sig], 0,
					  __ATOMIC_ACQ_REL))
			continue;
		if (sig == SIGKILL || sig == SIGSTOP || sig == SIGSYS)
			continue;
		struct sigaction d;
		memset(&d, 0, sizeof(d));
		d.sa_handler = SIG_DFL;
		sigemptyset(&d.sa_mask);
		sigaction(sig, &d, NULL);
	}
	stack_t off;
	memset(&off, 0, sizeof(off));
	off.ss_flags = SS_DISABLE;
	(void)sigaltstack(&off, NULL);
}

static void systrap_reset_after_fork(pid_t pid)
{
	/* A fork child inherits the address space of the calling thread but
	 * none of the parent's other threads.  If no engine handler or
	 * loader was active at the fork point, the inherited locks are all
	 * free and the path cache is a valid snapshot we can keep warm. */
	int unstable = g_handler_active != 0 || g_exec_lock != 0 ||
		       g_exec_in_progress != 0 || g_systrap_alloc_lock != 0 ||
		       g_systrap_fallback_lock != 0 ||
		       g_sigaction_shadow_lock != 0;
	g_process_pid = pid;
	g_exec_lock = 0;
	g_handler_active = 0;
	g_exec_in_progress = 0;
	g_systrap_alloc_lock = 0;
	g_systrap_fallback_lock = 0;
	g_systrap_fallback_owner = 0;
	g_sigaction_shadow_lock = 0;
	xyz_cache_after_fork(pid, unstable);
	xyz_mem_after_fork();
}

static struct tid_state *systrap_state_get(pid_t tid, int *fallback)
{
	*fallback = 0;
	if (__atomic_load_n(&g_systrap_fallback_owner,
			     __ATOMIC_ACQUIRE) == tid) {
		*fallback = 1;
		return &g_systrap_fallback;
	}
	unsigned int h = ((unsigned int)tid * 2654435761u) & 1023u;
	for (int i = 0; i < 1024; i++) {
		int idx = (int)((h + (unsigned int)i) & 1023u);
		struct tid_state *p = __atomic_load_n(&g_systrap_hash[idx],
							 __ATOMIC_ACQUIRE);
		if (p) {
			if (p->tid == tid)
				return p;
			continue;
		}
		pid_t cur_pid = (pid_t)xyz_raw_syscall(SYS_getpid,
							 0, 0, 0, 0, 0, 0);
		if (g_process_pid == 0)
			g_process_pid = cur_pid;
		else if (cur_pid != g_process_pid)
			systrap_reset_after_fork(cur_pid);
		while (__atomic_exchange_n(&g_systrap_alloc_lock, 1,
					   __ATOMIC_ACQUIRE) != 0)
			__asm__ __volatile__("" ::: "memory");
		for (int j = 0; j < 1024; j++) {
			int idx2 = (int)((h + (unsigned int)j) & 1023u);
			struct tid_state *p2 =
				__atomic_load_n(&g_systrap_hash[idx2],
						 __ATOMIC_ACQUIRE);
			if (p2) {
				if (p2->tid == tid) {
					__atomic_store_n(&g_systrap_alloc_lock,
							  0,
							  __ATOMIC_RELEASE);
					return p2;
				}
				continue;
			}
			if (g_systrap_next >= XYZ_SYSTRAP_STATES)
				break;
			struct tid_state *np =
				&g_systrap_tids[g_systrap_next++];
			state_init(np, tid);
			__atomic_store_n(&g_systrap_hash[idx2], np,
					  __ATOMIC_RELEASE);
			__atomic_store_n(&g_systrap_alloc_lock, 0,
					  __ATOMIC_RELEASE);
			return np;
		}
		__atomic_store_n(&g_systrap_alloc_lock, 0, __ATOMIC_RELEASE);
		break;
	}
	while (__atomic_exchange_n(&g_systrap_fallback_lock, 1,
				    __ATOMIC_ACQUIRE) != 0)
		__asm__ __volatile__("" ::: "memory");
	__atomic_store_n(&g_systrap_fallback_owner, tid, __ATOMIC_RELEASE);
	*fallback = 1;
	return &g_systrap_fallback;
}

static void systrap_handler_enter(void)
{
	if (__atomic_load_n(&g_exec_in_progress, __ATOMIC_ACQUIRE))
		xyz_raw_syscall(SYS_exit, 0, 0, 0, 0, 0, 0);
	__atomic_fetch_add(&g_handler_active, 1, __ATOMIC_ACQ_REL);
	if (__atomic_load_n(&g_exec_in_progress, __ATOMIC_ACQUIRE)) {
		__atomic_fetch_sub(&g_handler_active, 1,
				    __ATOMIC_RELEASE);
		xyz_raw_syscall(SYS_exit, 0, 0, 0, 0, 0, 0);
	}
}

static void systrap_handler_leave(void)
{
	__atomic_fetch_sub(&g_handler_active, 1, __ATOMIC_RELEASE);
}

static void __attribute__((no_stack_protector))
systrap_sigsys(int sig, siginfo_t *si, void *ucp)
{
	(void)sig;
	(void)si;
	pid_t self_tid = (pid_t)xyz_raw_syscall(SYS_gettid,
						0, 0, 0, 0, 0, 0);
	int fallback = 0;
	struct tid_state *st = systrap_state_get(self_tid, &fallback);
	if (st->in_handler) {
		/* Nested seccomp SIGSYS from an outer filter while this thread
		 * is handling one of our traps.  Make the inner raw syscall
		 * return ENOSYS instead of dying. */
		xyz_uc_set_ret(ucp, -ENOSYS);
		return;
	}
	st->in_handler = 1;
	if (!st->scratch) {
		st->scratch = xyz_scratch_new();
		if (!st->scratch) {
			st->in_handler = 0;
			xyz_uc_set_ret(ucp, -ENOMEM);
			return;
		}
	}
	struct xyz_regs entry_regs;
	xyz_uc_get_regs(ucp, &entry_regs);
	int nr = (int)xyz_regs_nr(&entry_regs);
	int is_exec = (nr == SYS_execve
#ifdef SYS_execveat
		       || nr == SYS_execveat
#endif
		       );
	if (__atomic_load_n(&g_exec_in_progress, __ATOMIC_ACQUIRE))
		xyz_raw_syscall(SYS_exit, 0, 0, 0, 0, 0, 0);
	if (is_exec) {
		int spins = 0;
		while (__atomic_exchange_n(&g_exec_lock, 1,
					    __ATOMIC_ACQUIRE) != 0) {
			if (__atomic_load_n(&g_exec_in_progress,
					     __ATOMIC_ACQUIRE))
				xyz_raw_syscall(SYS_exit, 0, 0, 0, 0, 0, 0);
			if (++spins > 64) {
				xyz_raw_syscall(SYS_sched_yield,
						 0, 0, 0, 0, 0, 0);
				spins = 0;
			}
#if defined(__x86_64__)
			__asm__ __volatile__("pause" ::: "memory");
#elif defined(__aarch64__)
			__asm__ __volatile__("yield" ::: "memory");
#else
			__asm__ __volatile__("" ::: "memory");
#endif
		}
	} else {
		systrap_handler_enter();
	}
	unsigned long guest_tls = xyz_tls_get();
	xyz_tls_set(g_engine_tls);
	if (!xyz_mem_direct_active())
		xyz_mem_self_pid = (pid_t)xyz_raw_syscall(SYS_getpid,
							 0, 0, 0, 0, 0, 0);
	int do_jump = systrap_handle(ucp, self_tid, st, &entry_regs);
	if (is_exec) {
		__atomic_store_n(&g_exec_lock, 0, __ATOMIC_RELEASE);
		__atomic_store_n(&g_exec_in_progress, 0, __ATOMIC_RELEASE);
	}
	if (do_jump) {
		reset_guest_signals();
		st->in_handler = 0;
		if (fallback) {
			__atomic_store_n(&g_systrap_fallback_owner, 0,
					  __ATOMIC_RELEASE);
			__atomic_store_n(&g_systrap_fallback_lock, 0,
					  __ATOMIC_RELEASE);
		}
		systrap_restore_guest_mask(ucp);
		/* A fresh exec starts with no thread pointer; the new loader
		 * or libc initializes its own TLS. */
		xyz_tls_set(0);
		xyz_jump_to_guest(g_systrap_jump_entry,
				   g_systrap_jump_sp);
	}
	st->in_handler = 0;
	if (fallback) {
		__atomic_store_n(&g_systrap_fallback_owner, 0,
				  __ATOMIC_RELEASE);
		__atomic_store_n(&g_systrap_fallback_lock, 0,
				  __ATOMIC_RELEASE);
	}
	xyz_tls_set(guest_tls);
	if (!is_exec)
		systrap_handler_leave();
}

/*
 * Android's bionic linker installs a SIGSYS handler for its own seccomp
 * diagnostics.  It is not an outer sandbox; ignore it when deciding whether
 * the nested compatibility path is needed.  A handler installed by an outer
 * sandbox (for example another xyzroot or an app's seccomp handler) lives
 * outside the system linker/libc mappings.
 */
static int system_sigsys_handler(void *p)
{
	FILE *f = fopen("/proc/self/maps", "r");
	if (!f)
		return 0;
	char line[1024];
	unsigned long a = (unsigned long)p;
	int system = 0;
	while (fgets(line, sizeof(line), f)) {
		unsigned long st = 0, en = 0;
		if (sscanf(line, "%lx-%lx", &st, &en) != 2)
			continue;
		if (a < st || a >= en)
			continue;
		if (xyz_debug)
			XYZ_DBG("systrap: existing handler map: %s", line);
		const char *path = strchr(line, '/');
		if (path &&
		    (strncmp(path, "/system/bin/linker", 18) == 0 ||
		     strncmp(path, "/system/lib", 11) == 0 ||
		     strncmp(path, "/apex/", 6) == 0))
			system = 1;
		break;
	}
	fclose(f);
	return system;
}

int xyz_try_systrap_main(const char *cmd, char **guest_argv)
{
	if (getenv("XYZROOT_NO_SYSTRAP") || getenv("XYZROOT_NO_SECCOMP")) {
		XYZ_DBG("systrap: disabled by environment");
		return -1;
	}
	struct sigaction old_sa;
	if (sigaction(SIGSYS, NULL, &old_sa) == 0 &&
	    old_sa.sa_handler != SIG_DFL &&
	    old_sa.sa_handler != SIG_IGN) {
		int sys = system_sigsys_handler((void *)old_sa.sa_sigaction);
		XYZ_DBG("systrap: existing SIGSYS handler %p flags=%x system=%d",
			 (void *)old_sa.sa_sigaction,
			 (unsigned)old_sa.sa_flags, sys);
		if (!sys)
			return -1;
	}

#if defined(__x86_64__)
	xyz_use_fsgsbase = detect_fsgsbase();
#endif
	g_engine_tls = xyz_tls_get();
	xyz_mem_self_pid = getpid();
	xyz_mem_self = 1;
	g_mode = MODE_SYSTRAP;
	g_restore_regs = 0;

	if (capture_exec_ranges() < 0) {
		XYZ_DBG("systrap: cannot capture executable mappings");
		xyz_mem_self = 0;
		g_mode = MODE_PTRACE;
		return -1;
	}
	int hr = setup_systrap_handler();
	if (hr < 0) {
		XYZ_DBG("systrap: cannot install SIGSYS handler: %d", hr);
		xyz_mem_self = 0;
		g_mode = MODE_PTRACE;
		return -1;
	}
	XYZ_DBG("systrap: direct memory=%d", xyz_mem_direct_active());
	g_process_pid = getpid();

	char host_cwd[XYZ_PATH_MAX];
	char guest_cwd[XYZ_PATH_MAX];
	if (!getcwd(host_cwd, sizeof(host_cwd)) ||
	    xyz_map_host_to_guest(host_cwd, guest_cwd,
				   sizeof(guest_cwd)) != 0) {
		if (chdir(xyz_root.host) != 0)
			systrap_fail(cmd, errno);
		strcpy(guest_cwd, "/");
	}

	struct xyz_scratch *sc = xyz_main_scratch();
	xyz_scratch_reset(sc);
	struct xyz_resolved *res = xyz_scratch_alloc(sc, sizeof(*res));
	if (!res)
		systrap_fail(cmd, ENOMEM);
	int rr = xyz_resolve(guest_cwd, cmd, 1, res, sc);
	if (rr < 0)
		systrap_fail(cmd, -rr);
	if (access(res->host, X_OK) != 0)
		systrap_fail(cmd, errno);

	unsigned long entry = 0, sp = 0;
	pid_t init_tid = (pid_t)xyz_raw_syscall(SYS_gettid,
						0, 0, 0, 0, 0, 0);
	int lr = xyz_loader_prepare(res->host, cmd, guest_argv, environ,
				     &entry, &sp, init_tid, sc);
	if (lr == -EEXIST || lr == -ENOSYS) {
		XYZ_DBG("systrap: loader fallback (%d)", lr);
		systrap_restore_handler();
		xyz_mem_self = 0;
		g_mode = MODE_PTRACE;
		g_started = 0;
		return -1;
	}
	if (lr < 0)
		systrap_fail(cmd, -lr);

	int fr = xyz_filter_install_mode(1, g_exec_ranges,
					  g_exec_range_count);
	if (fr < 0) {
		XYZ_DBG("systrap: filter install failed (%d)", fr);
		systrap_restore_handler();
		xyz_mem_self = 0;
		g_mode = MODE_PTRACE;
		g_started = 0;
		return -1;
	}
	XYZ_DBG("systrap: jumping entry=%lx sp=%lx (ranges=%d)",
		 entry, sp, g_exec_range_count);

	xyz_systrap_active = 1;
	g_started = 1;
	xyz_tls_set(0);
	xyz_jump_to_guest(entry, sp);
}

/* ------------------------------------------------------------------ */
/* Main loop                                                            */
/* ------------------------------------------------------------------ */

static int kernel_seccomp_first(void)
{
	struct utsname u;
	if (uname(&u) != 0)
		return 0;
	int major = 0, minor = 0;
	if (sscanf(u.release, "%d.%d", &major, &minor) != 2)
		return 0;
	/* Since Linux 4.8 ptrace syscall-entry stops run before seccomp. */
	return major < 4 || (major == 4 && minor < 8);
}

int xyz_trace_main(pid_t child, int status_fd, int go_fd)
{
	if (getenv("XYZROOT_SAFE_REGS"))
		g_restore_regs = 1;
	g_kernel_seccomp_first = kernel_seccomp_first();
	g_seccomp_first = g_kernel_seccomp_first;
	refresh_outer_maps(getpid());

	unsigned char filter_status = 0;
	ssize_t nread = read(status_fd, &filter_status, 1);
	(void)nread;
	close(status_fd);

	int st;
	if (filter_status == 1) {
		/* Filter is installed and no outer SIGSYS handler exists.
		 * Attach without stopping the child; it is blocked reading the
		 * go pipe (a non-filtered syscall).  Omit PTRACE_O_TRACEEXEC:
		 * with PTRACE_SEIZE that means a successful exec produces no
		 * stop at all. */
		if (ptrace(PTRACE_SEIZE, child, 0,
			   (void *)(unsigned long)XYZ_PTRACE_OPTS) < 0) {
			xyz_log("ptrace(SEIZE): %s", strerror(errno));
			kill(child, SIGKILL);
			close(go_fd);
			return 1;
		}
		char go = 1;
		if (write(go_fd, &go, 1) != 1)
			xyz_log("write(go): %s", strerror(errno));
		close(go_fd);
	} else {
		close(go_fd);
		if (waitpid(child, &st, 0) < 0) {
			xyz_log("waitpid: %s", strerror(errno));
			return 1;
		}
		if (!WIFSTOPPED(st)) {
			if (WIFEXITED(st))
				return WEXITSTATUS(st);
			if (WIFSIGNALED(st))
				return 128 + WTERMSIG(st);
			return 1;
		}
		unsigned long options = XYZ_PTRACE_OPTS | PTRACE_O_TRACEEXEC;
		if (ptrace(PTRACE_SETOPTIONS, child, 0,
			   (void *)options) < 0)
			xyz_log("ptrace(SETOPTIONS): %s", strerror(errno));
		resume_syscall(child, 0);
	}

	int main_status = 0;
	int main_exited = 0;
	for (;;) {
		pid_t tid = waitpid(-1, &st, __WALL);
		if (tid < 0) {
			if (errno == EINTR)
				continue;
			if (errno == ECHILD)
				break;
			xyz_log("waitpid: %s", strerror(errno));
			break;
		}
		if (WIFEXITED(st) || WIFSIGNALED(st)) {
			if (tid == child) {
				main_exited = 1;
				main_status = st;
			}
			struct tid_state *ts = state_find(tid);
			if (ts)
				state_free(ts);
			if (main_exited)
				break;
			continue;
		}
		if (!WIFSTOPPED(st))
			continue;

		int sig = WSTOPSIG(st);
		int event = st >> 16;
		XYZ_DBG("stop tid=%d sig=%d event=%d", (int)tid, sig, event);
		struct tid_state *ts = state_get(tid);
		if (!ts) {
			resume_syscall(tid, event ? 0 : sig);
			continue;
		}

		if (event == PTRACE_EVENT_FORK || event == PTRACE_EVENT_VFORK ||
		    event == PTRACE_EVENT_CLONE) {
			unsigned long newtid = 0;
			ptrace(PTRACE_GETEVENTMSG, tid, 0, &newtid);
			if (newtid) {
				struct tid_state *nt = state_get((pid_t)newtid);
				if (nt) {
					nt->initial_stop = 1;
					nt->cwd_valid = ts->cwd_valid;
					if (ts->cwd_valid)
						copy_str(nt->cwd_guest,
							 sizeof(nt->cwd_guest),
							 ts->cwd_guest);
				}
			}
			if (g_mode == MODE_SECCOMP)
				resume_cont(tid, 0);
			else
				resume_syscall(tid, 0);
			continue;
		}
		if (event == PTRACE_EVENT_VFORK_DONE) {
			resume_plain(tid, ts, 0);
			continue;
		}
		if (event == PTRACE_EVENT_STOP) {
			/* Initial stop of an auto-attached child under
			 * PTRACE_SEIZE. */
			ts->fresh = 0;
			ts->initial_stop = 0;
			resume_plain(tid, ts, 0);
			continue;
		}
		if (event == PTRACE_EVENT_EXEC) {
			clear_pending(ts);
			/* With PTRACE_SYSCALL, the execve syscall-exit stop is
			 * delivered after the exec event, so stay in the
			 * "expect exit" state in plain ptrace mode.  In seccomp
			 * mode we resume with PTRACE_CONT and do not need it. */
			ts->in_syscall = (g_mode == MODE_PTRACE) ? 1 : 0;
			ts->phase = PH_IDLE;
			ts->in_sigsys = 0;
			/* execve does not change the working directory, so the
			 * guest cwd cache stays valid for the new image. */
			g_started = 1;
			if (g_mode == MODE_NESTED)
				refresh_outer_maps(tid);
			if (g_mode == MODE_SECCOMP)
				resume_cont(tid, 0);
			else
				resume_syscall(tid, 0);
			continue;
		}
		if (event == PTRACE_EVENT_SECCOMP) {
			handle_seccomp_event(tid, ts);
			continue;
		}
		if (event) {
			resume_plain(tid, ts, 0);
			continue;
		}

		if (ts->fresh) {
			/* First stop of an auto-attached child is the kernel's
			 * SIGSTOP; never forward it to the guest. */
			ts->fresh = 0;
			if (sig == SIGSTOP) {
				ts->initial_stop = 0;
				resume_plain(tid, ts, 0);
				continue;
			}
		}

		if (sig == (SIGTRAP | 0x80)) {
			if (g_mode == MODE_NESTED)
				handle_syscall_nested(tid, ts);
			else if (g_mode == MODE_SECCOMP && ts->in_syscall)
				handle_syscall_seccomp_exit(tid, ts);
			else if (g_mode == MODE_SECCOMP)
				resume_cont(tid, 0);
			else
				handle_syscall_ptrace(tid, ts);
			continue;
		}

		if (sig == SIGSTOP && ts->initial_stop) {
			ts->initial_stop = 0;
			ts->fresh = 0;
			resume_plain(tid, ts, 0);
			continue;
		}

		handle_signal_stop(tid, ts, sig);
	}

	if (main_exited) {
		if (WIFEXITED(main_status))
			return WEXITSTATUS(main_status);
		if (WIFSIGNALED(main_status))
			return 128 + WTERMSIG(main_status);
	}
	return 1;
}
