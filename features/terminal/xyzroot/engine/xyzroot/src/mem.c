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
#include <sys/uio.h>

int xyz_mem_self = 0;
pid_t xyz_mem_self_pid;

static jmp_buf g_mem_jmp;
static volatile sig_atomic_t g_mem_fault_active;
static volatile sig_atomic_t g_mem_direct;
static struct sigaction g_saved_sigsegv;
static struct sigaction g_saved_sigbus;
static int g_have_saved_sigsegv;
static int g_have_saved_sigbus;

static void mem_fault_handler(int sig, siginfo_t *si, void *uc)
{
	(void)si;
	struct xyz_regs regs;
	xyz_uc_get_regs(uc, &regs);
	if (g_mem_fault_active && xyz_is_engine_ip(xyz_regs_pc(&regs))) {
		g_mem_fault_active = 0;
		longjmp(g_mem_jmp, 1);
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
	struct sigaction sa;
	memset(&sa, 0, sizeof(sa));
	sa.sa_sigaction = mem_fault_handler;
	sa.sa_flags = SA_SIGINFO;
	sigemptyset(&sa.sa_mask);
	if (g_have_saved_sigsegv) {
		if (sigaction(SIGSEGV, &sa, NULL) != 0)
			return -1;
	} else if (sigaction(SIGSEGV, &sa, &g_saved_sigsegv) == 0) {
		g_have_saved_sigsegv = 1;
	} else {
		return -1;
	}
	if (g_have_saved_sigbus) {
		if (sigaction(SIGBUS, &sa, NULL) != 0) {
			if (g_have_saved_sigsegv)
				(void)sigaction(SIGSEGV, &g_saved_sigsegv, NULL);
			return -1;
		}
	} else if (sigaction(SIGBUS, &sa, &g_saved_sigbus) == 0) {
		g_have_saved_sigbus = 1;
	} else {
		if (g_have_saved_sigsegv)
			(void)sigaction(SIGSEGV, &g_saved_sigsegv, NULL);
		return -1;
	}
	__atomic_store_n(&g_mem_direct, 1, __ATOMIC_RELEASE);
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
	__atomic_store_n(&g_mem_direct, 0, __ATOMIC_RELEASE);
	if (g_have_saved_sigsegv) {
		(void)sigaction(SIGSEGV, &g_saved_sigsegv, NULL);
		g_have_saved_sigsegv = 0;
	}
	if (g_have_saved_sigbus) {
		(void)sigaction(SIGBUS, &g_saved_sigbus, NULL);
		g_have_saved_sigbus = 0;
	}
}

static int direct_copy(void *dst, const void *src, size_t len)
{
	if (!__atomic_load_n(&g_mem_direct, __ATOMIC_ACQUIRE))
		return 1;
	if (_setjmp(g_mem_jmp) != 0) {
		(void)xyz_mem_enable_direct();
		return -EFAULT;
	}
	g_mem_fault_active = 1;
	memcpy(dst, src, len);
	g_mem_fault_active = 0;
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
		int dc = direct_copy(buf, (const void *)addr, len);
		if (dc <= 0)
			return dc;
		pid_t self = xyz_mem_self_pid > 0 ?
xyz_mem_self_pid : getpid();
		ssize_t n;
		do {
			n = process_vm_readv(self, &li, 1, &ri, 1, 0);
		} while (n < 0 && errno == EINTR);
		return n == (ssize_t)len ? 0 : -EFAULT;
	}
	ssize_t n = process_vm_readv(tid, &li, 1, &ri, 1, 0);
	if (n == (ssize_t)len)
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
		int dc = direct_copy((void *)addr, buf, len);
		if (dc <= 0)
			return dc;
		pid_t self = xyz_mem_self_pid > 0 ?
xyz_mem_self_pid : getpid();
		ssize_t n;
		do {
			n = process_vm_writev(self, &li, 1, &ri, 1, 0);
		} while (n < 0 && errno == EINTR);
		return n == (ssize_t)len ?
0 : -EFAULT;
	}
	ssize_t n = process_vm_writev(tid, &li, 1, &ri, 1, 0);
	if (n == (ssize_t)len)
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
#else
	/* aarch64 LP64 stat and 32-bit stat64: st_uid @24, st_gid @28. */
	xyz_mem_write(tid, addr + 24, &zero, sizeof(zero));
#endif
	int extra = xyz_emulated_link_extra(host_path);
	if (extra > 0) {
#if defined(__x86_64__)
		unsigned long long nl = 0;
		if (xyz_mem_read(tid, addr + 16, &nl, sizeof(nl)) == 0) {
			nl += (unsigned long long)extra;
			(void)xyz_mem_write(tid, addr + 16, &nl, sizeof(nl));
		}
#else
		unsigned int nl = 0;
		if (xyz_mem_read(tid, addr + 20, &nl, sizeof(nl)) == 0) {
			nl += (unsigned int)extra;
			(void)xyz_mem_write(tid, addr + 20, &nl, sizeof(nl));
		}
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
