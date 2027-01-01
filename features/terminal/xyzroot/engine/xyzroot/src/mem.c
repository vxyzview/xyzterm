/*
 * Tracee memory access.
 *
 * process_vm_readv/writev is used when available (one syscall for a whole
 * path); PTRACE_PEEKDATA/POKEDATA is the fallback for kernels or seccomp
 * policies that do not allow process_vm_*.
 */
#include "xyzroot.h"
#include "arch.h"

#include <setjmp.h>
#include <signal.h>
#include <sys/ptrace.h>
#include <sys/syscall.h>
#include <sys/uio.h>

int xyz_mem_self = 0;
pid_t xyz_mem_self_pid;

/*
 * Guarded self-copies are executed by several guest threads at once.  The
 * engine TLS is the initial thread's block, so a C `__thread` variable would
 * be shared by all guest threads; use a small hash table keyed by the real
 * thread ID instead.  The entry is claimed once per thread and never removed.
 */
#define XYZ_MEM_CTX_SLOTS 1024
struct mem_copy_ctx {
	volatile pid_t owner;
	volatile sig_atomic_t active;
	jmp_buf jmp;
};
static struct mem_copy_ctx g_mem_ctx[XYZ_MEM_CTX_SLOTS];
static volatile sig_atomic_t g_mem_direct;
static int g_mem_lock;
static struct sigaction g_saved_sigsegv;
static struct sigaction g_saved_sigbus;
static int g_have_saved_sigsegv;
static int g_have_saved_sigbus;

static void mem_lock(void)
{
	while (__atomic_exchange_n(&g_mem_lock, 1, __ATOMIC_ACQUIRE) != 0) {
		__asm__ __volatile__("" ::: "memory");
	}
}

static void mem_unlock(void)
{
	__atomic_store_n(&g_mem_lock, 0, __ATOMIC_RELEASE);
}

static int mem_ctx_lookup(pid_t tid, int create)
{
	if (tid <= 0)
		return -1;
	unsigned int h = ((unsigned int)tid * 2654435761u) &
			 (unsigned int)(XYZ_MEM_CTX_SLOTS - 1);
	for (int i = 0; i < XYZ_MEM_CTX_SLOTS; i++) {
		int idx = (int)((h + (unsigned int)i) &
				 (unsigned int)(XYZ_MEM_CTX_SLOTS - 1));
		pid_t owner = __atomic_load_n(&g_mem_ctx[idx].owner,
					       __ATOMIC_ACQUIRE);
		if (owner == tid)
			return idx;
		if (owner == 0) {
			if (!create)
				return -1;
			pid_t zero = 0;
			if (__atomic_compare_exchange_n(&g_mem_ctx[idx].owner,
							 &zero, tid, 0,
							 __ATOMIC_ACQ_REL,
							 __ATOMIC_ACQUIRE))
				return idx;
			if (__atomic_load_n(&g_mem_ctx[idx].owner,
					     __ATOMIC_ACQUIRE) == tid)
				return idx;
		}
	}
	return -1;
}

static void mem_fault_handler(int sig, siginfo_t *si, void *uc)
{
	(void)si;
	struct xyz_regs regs;
	xyz_uc_get_regs(uc, &regs);
	pid_t tid = (pid_t)xyz_raw_syscall(SYS_gettid,
					0, 0, 0, 0, 0, 0);
	int idx = mem_ctx_lookup(tid, 0);
	if (idx >= 0 && g_mem_ctx[idx].active &&
	    xyz_is_engine_ip(xyz_regs_pc(&regs))) {
		uint64_t unblock = 1ULL << (sig - 1);
		g_mem_ctx[idx].active = 0;
		/* longjmp skips rt_sigreturn, so restore the fault signal's
		 * mask bit ourselves before resuming normal execution. */
		(void)xyz_raw_syscall(SYS_rt_sigprocmask, SIG_UNBLOCK,
				      (long)&unblock, 0,
				      sizeof(unblock), 0, 0);
		longjmp(g_mem_ctx[idx].jmp, 1);
	}
	/* Not one of our guarded copies.  Restore the handler that was
	 * installed before ours and return; the faulting instruction is
	 * retried, so the original handler (or the default action) runs
	 * exactly as if we had never replaced it. */
	if (sig == SIGSEGV && g_have_saved_sigsegv) {
		(void)sigaction(SIGSEGV, &g_saved_sigsegv, NULL);
	} else if (sig == SIGBUS && g_have_saved_sigbus) {
		(void)sigaction(SIGBUS, &g_saved_sigbus, NULL);
	}
}

int xyz_mem_enable_direct(void)
{
	mem_lock();
	struct sigaction sa;
	memset(&sa, 0, sizeof(sa));
	sa.sa_sigaction = mem_fault_handler;
	sa.sa_flags = SA_SIGINFO;
	sigemptyset(&sa.sa_mask);
	if (g_have_saved_sigsegv) {
		if (sigaction(SIGSEGV, &sa, NULL) != 0) {
			mem_unlock();
			return -1;
		}
	} else if (sigaction(SIGSEGV, &sa, &g_saved_sigsegv) == 0) {
		g_have_saved_sigsegv = 1;
	} else {
		mem_unlock();
		return -1;
	}
	if (g_have_saved_sigbus) {
		if (sigaction(SIGBUS, &sa, NULL) != 0) {
			if (g_have_saved_sigsegv)
				(void)sigaction(SIGSEGV, &g_saved_sigsegv, NULL);
			mem_unlock();
			return -1;
		}
	} else if (sigaction(SIGBUS, &sa, &g_saved_sigbus) == 0) {
		g_have_saved_sigbus = 1;
	} else {
		if (g_have_saved_sigsegv)
			(void)sigaction(SIGSEGV, &g_saved_sigsegv, NULL);
		mem_unlock();
		return -1;
	}
	__atomic_store_n(&g_mem_direct, 1, __ATOMIC_RELEASE);
	mem_unlock();
	return 0;
}

void xyz_mem_disable_direct(void)
{
	__atomic_store_n(&g_mem_direct, 0, __ATOMIC_RELEASE);
}

int xyz_mem_direct_active(void)
{
	return __atomic_load_n(&g_mem_direct, __ATOMIC_ACQUIRE) != 0;
}

void xyz_mem_restore_fault_handlers(void)
{
	mem_lock();
	__atomic_store_n(&g_mem_direct, 0, __ATOMIC_RELEASE);
	if (g_have_saved_sigsegv) {
		(void)sigaction(SIGSEGV, &g_saved_sigsegv, NULL);
		g_have_saved_sigsegv = 0;
	}
	if (g_have_saved_sigbus) {
		(void)sigaction(SIGBUS, &g_saved_sigbus, NULL);
		g_have_saved_sigbus = 0;
	}
	mem_unlock();
}

void xyz_mem_after_fork(void)
{
	/* Only the calling thread exists in a fresh fork child.  It has a
	 * new TID, so inherited copy contexts cannot belong to it; only a
	 * lock left held by a vanished parent thread must be released. */
	g_mem_lock = 0;
}

static int direct_copy(pid_t tid, void *dst, const void *src, size_t len)
{
	if (!__atomic_load_n(&g_mem_direct, __ATOMIC_ACQUIRE))
		return 1;
	int idx = mem_ctx_lookup(tid, 1);
	if (idx < 0)
		return 1;
	if (_setjmp(g_mem_ctx[idx].jmp) != 0)
		return -EFAULT;
	g_mem_ctx[idx].active = 1;
	memcpy(dst, src, len);
	g_mem_ctx[idx].active = 0;
	return 0;
}

static int peek_words(pid_t tid, unsigned long addr, void *buf, size_t len)
{
	unsigned char *out = buf;
	size_t done = 0;
	unsigned long word = sizeof(long);

	while (done < len) {
		unsigned long cur = addr + done;
		unsigned long base = cur & ~(word - 1);
		size_t off = (size_t)(cur - base);
		errno = 0;
		long val = ptrace(PTRACE_PEEKDATA, tid, (void *)base, NULL);
		if (val == -1 && errno != 0)
			return -EFAULT;
		unsigned char bytes[sizeof(long)];
		memcpy(bytes, &val, sizeof(bytes));
		size_t n = word - off;
		if (n > len - done)
			n = len - done;
		memcpy(out + done, bytes + off, n);
		done += n;
	}
	return 0;
}

static int poke_words(pid_t tid, unsigned long addr, const void *buf, size_t len)
{
	const unsigned char *in = buf;
	size_t done = 0;
	unsigned long word = sizeof(long);

	while (done < len) {
		unsigned long cur = addr + done;
		unsigned long base = cur & ~(word - 1);
		size_t off = (size_t)(cur - base);
		size_t n = word - off;
		if (n > len - done)
			n = len - done;

		unsigned char bytes[sizeof(long)];
		if (off != 0 || n != word) {
			errno = 0;
			long old = ptrace(PTRACE_PEEKDATA, tid, (void *)base, NULL);
			if (old == -1 && errno != 0)
				return -EFAULT;
			memcpy(bytes, &old, sizeof(bytes));
		}
		memcpy(bytes + off, in + done, n);
		long val;
		memcpy(&val, bytes, sizeof(val));
		if (ptrace(PTRACE_POKEDATA, tid, (void *)base, (void *)val) < 0)
			return -EFAULT;
		done += n;
	}
	return 0;
}

int xyz_mem_read(pid_t tid, unsigned long addr, void *buf, size_t len)
{
	if (len == 0)
		return 0;
	if (addr == 0)
		return -EFAULT;
	struct iovec li = { .iov_base = buf, .iov_len = len };
	struct iovec ri = { .iov_base = (void *)addr, .iov_len = len };
	if (xyz_mem_self) {
		int dc = direct_copy(tid, buf, (const void *)addr, len);
		if (dc <= 0)
			return dc;
		pid_t self = xyz_mem_self_pid > 0 ? xyz_mem_self_pid : getpid();
		long n;
		do {
			n = xyz_raw_syscall(SYS_process_vm_readv, self,
					      (long)&li, 1, (long)&ri, 1, 0);
		} while (n == -EINTR);
		return n == (long)len ? 0 : (n < 0 ? (int)n : -EFAULT);
	}
	long n;
	do {
		n = xyz_raw_syscall(SYS_process_vm_readv, tid,
				      (long)&li, 1, (long)&ri, 1, 0);
	} while (n == -EINTR);
	if (n == (long)len)
		return 0;
	return peek_words(tid, addr, buf, len);
}

int xyz_mem_write(pid_t tid, unsigned long addr, const void *buf, size_t len)
{
	if (len == 0)
		return 0;
	if (addr == 0)
		return -EFAULT;
	struct iovec li = { .iov_base = (void *)buf, .iov_len = len };
	struct iovec ri = { .iov_base = (void *)addr, .iov_len = len };
	if (xyz_mem_self) {
		int dc = direct_copy(tid, (void *)addr, buf, len);
		if (dc <= 0)
			return dc;
		pid_t self = xyz_mem_self_pid > 0 ? xyz_mem_self_pid : getpid();
		long n;
		do {
			n = xyz_raw_syscall(SYS_process_vm_writev, self,
					      (long)&li, 1, (long)&ri, 1, 0);
		} while (n == -EINTR);
		return n == (long)len ? 0 : (n < 0 ? (int)n : -EFAULT);
	}
	long n;
	do {
		n = xyz_raw_syscall(SYS_process_vm_writev, tid,
				      (long)&li, 1, (long)&ri, 1, 0);
	} while (n == -EINTR);
	if (n == (long)len)
		return 0;
	return poke_words(tid, addr, buf, len);
}

int xyz_read_cstr(pid_t tid, unsigned long addr, char *out, size_t cap,
		   size_t *len_out)
{
	if (!out || cap == 0)
		return -ENOMEM;
	if (addr == 0)
		return -EFAULT;

	static long page_size;
	if (page_size <= 0) {
		page_size = sysconf(_SC_PAGESIZE);
		if (page_size <= 0)
			page_size = 4096;
	}

	size_t off = 0;
	while (off < cap - 1) {
		unsigned long cur = addr + off;
		size_t page_left = (size_t)(page_size - (long)(cur % (unsigned long)page_size));
		size_t want = cap - 1 - off;
		if (want > page_left)
			want = page_left;
		/* Most paths are short.  Avoid copying a whole page (up to
		 * 4 KiB) from the tracee on every path syscall; read a small
		 * chunk first and only continue if no NUL was found. */
		if (want > 128)
			want = 128;
		int r = xyz_mem_read(tid, cur, out + off, want);
		if (r < 0) {
			out[0] = '\0';
			return r;
		}
		for (size_t i = 0; i < want; i++) {
			if (out[off + i] == '\0') {
				if (len_out)
					*len_out = off + i;
				return 0;
			}
		}
		off += want;
	}
	out[cap - 1] = '\0';
	return -ENAMETOOLONG;
}

int xyz_write_scratch(pid_t tid, unsigned long sp, const void *data,
		       size_t len, size_t align, unsigned long *addr_out)
{
	static const unsigned long offsets[] = {
		32768, 16384, 65536, 8192, 4096, 2048, 1024,
	};
	if (len == 0 || !sp)
		return -EFAULT;
	if (align == 0)
		align = 8;
	for (size_t i = 0; i < sizeof(offsets) / sizeof(offsets[0]); i++) {
		unsigned long off = offsets[i];
		if (sp <= off + len + 256)
			continue;
		unsigned long addr = sp - off - len;
		addr &= ~(unsigned long)(align - 1);
		if (xyz_mem_write(tid, addr, data, len) == 0) {
			if (addr_out)
				*addr_out = addr;
			return 0;
		}
	}
	return -EFAULT;
}

void xyz_patch_stat(pid_t tid, unsigned long addr, int kind,
		     const char *host_path)
{
	(void)kind;
	if (!addr)
		return;
	unsigned long long zero = 0;
#if defined(__x86_64__)
	/* st_uid @28, st_gid @32 */
	xyz_mem_write(tid, addr + 28, &zero, sizeof(zero));
#elif defined(__aarch64__)
	/* aarch64 LP64 stat: st_uid @24, st_gid @28. */
	xyz_mem_write(tid, addr + 24, &zero, sizeof(zero));
#else
#error "xyzroot: unsupported architecture"
#endif
	int extra = xyz_emulated_link_extra(host_path);
	if (extra > 0) {
#if defined(__x86_64__)
		unsigned long long nl = 0;
		if (xyz_mem_read(tid, addr + 16, &nl, sizeof(nl)) == 0) {
			nl += (unsigned long long)extra;
			(void)xyz_mem_write(tid, addr + 16, &nl, sizeof(nl));
		}
#elif defined(__aarch64__)
		unsigned int nl = 0;
		if (xyz_mem_read(tid, addr + 20, &nl, sizeof(nl)) == 0) {
			nl += (unsigned int)extra;
			(void)xyz_mem_write(tid, addr + 20, &nl, sizeof(nl));
		}
#else
#error "xyzroot: unsupported architecture"
#endif
	}
}

int xyz_patch_statx(pid_t tid, unsigned long addr, const char *host_path)
{
	if (!addr)
		return -EFAULT;
	int extra = xyz_emulated_link_extra(host_path);
	if (extra > 0) {
		unsigned int nl = 0;
		if (xyz_mem_read(tid, addr + 16, &nl, sizeof(nl)) == 0) {
			nl += (unsigned int)extra;
			(void)xyz_mem_write(tid, addr + 16, &nl, sizeof(nl));
		}
	}
	unsigned long long zero = 0;	/* stx_uid @20, stx_gid @24 */
	return xyz_mem_write(tid, addr + 20, &zero, sizeof(zero));
}
