/*
 * seccomp-BPF filter installed in the tracee.
 *
 * The filter returns SECCOMP_RET_TRACE only for syscall numbers that
 * xyzroot actually intercepts; every other syscall returns
 * SECCOMP_RET_ALLOW and never stops in ptrace.  When seccomp cannot be
 * installed the engine still works by tracing every syscall.
 */
#include "xyzroot.h"

#include <linux/audit.h>
#include <linux/filter.h>
#include <linux/seccomp.h>
#include <sched.h>
#include <sys/prctl.h>
#include <sys/syscall.h>

#ifndef CLONE_VFORK
#define CLONE_VFORK 0x00004000
#endif

#ifndef SECCOMP_SET_MODE_FILTER
#define SECCOMP_SET_MODE_FILTER 1
#endif
#ifndef SECCOMP_MODE_FILTER
#define SECCOMP_MODE_FILTER 2
#endif
#ifndef SECCOMP_RET_KILL
#define SECCOMP_RET_KILL 0x00000000U
#endif
#ifndef SECCOMP_RET_TRACE
#define SECCOMP_RET_TRACE 0x7ff00000U
#endif
#ifndef SECCOMP_RET_TRAP
#define SECCOMP_RET_TRAP 0x00030000U
#endif
#ifndef SECCOMP_RET_ERRNO
#define SECCOMP_RET_ERRNO 0x00050000U
#endif
#ifndef SECCOMP_RET_ALLOW
#define SECCOMP_RET_ALLOW 0x7fff0000U
#endif
#ifndef SECCOMP_FILTER_FLAG_NO_NEW_PRIVS
#define SECCOMP_FILTER_FLAG_NO_NEW_PRIVS 2
#endif

#if defined(__aarch64__)
#define XYZ_AUDIT_ARCH AUDIT_ARCH_AARCH64
#elif defined(__arm__)
#define XYZ_AUDIT_ARCH AUDIT_ARCH_ARM
#elif defined(__x86_64__)
#define XYZ_AUDIT_ARCH AUDIT_ARCH_X86_64
#elif defined(__i386__)
#define XYZ_AUDIT_ARCH AUDIT_ARCH_I386
#else
#error "xyzroot: unsupported architecture"
#endif

#define XYZ_FILTER_MAX 2048
#define XYZ_FILTER_NR_MAX 1024

struct filter_decision {
	unsigned int nr;
	unsigned int action;
};

static int emit_filter_tree(struct sock_filter *prog, int max, int *pn,
			     const struct filter_decision *d,
			     int lo, int hi)
{
	if (lo > hi) {
		if (*pn + 1 > max)
			return -1;
		prog[(*pn)++] = (struct sock_filter)BPF_STMT(
			BPF_RET | BPF_K, SECCOMP_RET_ALLOW);
		return 0;
	}
	int mid = lo + (hi - lo) / 2;
	int base = *pn;
	if (base + 2 > max)
		return -1;
	prog[base] = (struct sock_filter)BPF_JUMP(
		BPF_JMP | BPF_JEQ | BPF_K, d[mid].nr, 0, 1);
	prog[base + 1] = (struct sock_filter)BPF_STMT(
		BPF_RET | BPF_K, d[mid].action);
	*pn = base + 2;
	int has_left = lo <= mid - 1;
	int has_right = mid + 1 <= hi;
	if (!has_left && !has_right) {
		if (*pn + 1 > max)
			return -1;
		prog[(*pn)++] = (struct sock_filter)BPF_STMT(
			BPF_RET | BPF_K, SECCOMP_RET_ALLOW);
		return 0;
	}
	if (has_left && has_right) {
		if (*pn + 1 > max)
			return -1;
		int jgt = *pn;
		prog[(*pn)++] = (struct sock_filter)BPF_JUMP(
			BPF_JMP | BPF_JGT | BPF_K, d[mid].nr, 0, 0);
		int left_start = *pn;
		if (emit_filter_tree(prog, max, pn, d, lo, mid - 1) < 0)
			return -1;
		int left_len = *pn - left_start;
		if (left_len > 255)
			return -1;
		if (emit_filter_tree(prog, max, pn, d, mid + 1, hi) < 0)
			return -1;
		prog[jgt].jt = (unsigned char)left_len;
		prog[jgt].jf = 0;
		return 0;
	}
	if (has_left) {
		if (*pn + 2 > max)
			return -1;
		prog[(*pn)++] = (struct sock_filter)BPF_JUMP(
			BPF_JMP | BPF_JGT | BPF_K, d[mid].nr, 0, 1);
		prog[(*pn)++] = (struct sock_filter)BPF_STMT(
			BPF_RET | BPF_K, SECCOMP_RET_ALLOW);
		return emit_filter_tree(prog, max, pn, d, lo, mid - 1);
	}
	if (*pn + 2 > max)
		return -1;
	prog[(*pn)++] = (struct sock_filter)BPF_JUMP(
		BPF_JMP | BPF_JGT | BPF_K, d[mid].nr, 1, 0);
	prog[(*pn)++] = (struct sock_filter)BPF_STMT(
		BPF_RET | BPF_K, SECCOMP_RET_ALLOW);
	return emit_filter_tree(prog, max, pn, d, mid + 1, hi);
}

int xyz_filter_build_mode(struct sock_filter *prog, int max, int use_trap,
			   const struct xyz_ip_range *ranges, int nranges)
{
	int n = 0;
	if (max < 8 || nranges < 0)
		return -1;

	/* Load and validate the architecture first.  A wrong ABI is killed
	 * (an attacker could otherwise use the x32 ABI to smuggle numbers). */
	prog[n++] = (struct sock_filter)BPF_STMT(
		BPF_LD | BPF_W | BPF_ABS,
		(unsigned int)offsetof(struct seccomp_data, arch));
	prog[n++] = (struct sock_filter)BPF_JUMP(
		BPF_JMP | BPF_JEQ | BPF_K, XYZ_AUDIT_ARCH, 1, 0);
	prog[n++] = (struct sock_filter)BPF_STMT(
		BPF_RET | BPF_K, SECCOMP_RET_KILL);

	/*
	 * In RET_TRAP mode the engine's own libc and syscall helpers run in
	 * the same process as the guest.  Allow syscalls whose instruction
	 * pointer lies in one of the engine's executable mappings so path
	 * resolution and raw-syscall emulation do not recursively trap.
	 */
	if (use_trap && ranges && nranges > 0) {
		for (int ri = 0; ri < nranges; ri++) {
			unsigned long start = ranges[ri].start;
			unsigned long end = ranges[ri].end;
			if (start >= end)
				continue;
#if !defined(__LP64__)
			/* 32-bit tasks only have a 32-bit instruction pointer; compare
			 * its low word and ignore the upper seccomp_data word. */
			if (n + 4 > max)
				return -1;
			int base = n;
			prog[base + 0] = (struct sock_filter)BPF_STMT(
				BPF_LD | BPF_W | BPF_ABS,
				(unsigned int)offsetof(struct seccomp_data,
							 instruction_pointer));
			prog[base + 1] = (struct sock_filter)BPF_JUMP(
				BPF_JMP | BPF_JGE | BPF_K,
				(unsigned int)start, 0, 2);
			prog[base + 2] = (struct sock_filter)BPF_JUMP(
				BPF_JMP | BPF_JGE | BPF_K,
				(unsigned int)end, 1, 0);
			prog[base + 3] = (struct sock_filter)BPF_STMT(
				BPF_RET | BPF_K, SECCOMP_RET_ALLOW);
			n += 4;
			continue;
#else
			if (n + 6 > max)
				return -1;
			unsigned int sh = (unsigned int)(start >> 32);
			unsigned int sl = (unsigned int)(start & 0xffffffffUL);
			unsigned int eh = (unsigned int)(end >> 32);
			unsigned int el = (unsigned int)(end & 0xffffffffUL);
			int base = n;
			int idx;
			/* Most mappings fit in one 4GB window; the high
			 * word only needs one equality check then. */
			if (sh == eh) {
				prog[base + 0] = (struct sock_filter)BPF_STMT(
					BPF_LD | BPF_W | BPF_ABS, 12);
				prog[base + 1] = (struct sock_filter)BPF_JUMP(
					BPF_JMP | BPF_JEQ | BPF_K, sh, 0, 4);
				prog[base + 2] = (struct sock_filter)BPF_STMT(
					BPF_LD | BPF_W | BPF_ABS, 8);
				prog[base + 3] = (struct sock_filter)BPF_JUMP(
					BPF_JMP | BPF_JGE | BPF_K, sl, 0, 2);
				prog[base + 4] = (struct sock_filter)BPF_JUMP(
					BPF_JMP | BPF_JGE | BPF_K, el, 1, 0);
				prog[base + 5] = (struct sock_filter)BPF_STMT(
					BPF_RET | BPF_K, SECCOMP_RET_ALLOW);
				n += 6;
				continue;
			}
			if (n + 11 > max)
				return -1;
			/* ip >= start */
			idx = base + 0;
			prog[idx] = (struct sock_filter)BPF_STMT(
				BPF_LD | BPF_W | BPF_ABS, 12);
			idx = base + 1;
			prog[idx] = (struct sock_filter)BPF_JUMP(
				BPF_JMP | BPF_JGT | BPF_K, sh,
				(unsigned char)((base + 5) - (idx + 1)), 0);
			idx = base + 2;
			prog[idx] = (struct sock_filter)BPF_JUMP(
				BPF_JMP | BPF_JEQ | BPF_K, sh, 0,
				(unsigned char)((base + 11) - (idx + 1)));
			idx = base + 3;
			prog[idx] = (struct sock_filter)BPF_STMT(
				BPF_LD | BPF_W | BPF_ABS, 8);
			idx = base + 4;
			prog[idx] = (struct sock_filter)BPF_JUMP(
				BPF_JMP | BPF_JGE | BPF_K, sl, 0,
				(unsigned char)((base + 11) - (idx + 1)));
			/* ip < end */
			idx = base + 5;
			prog[idx] = (struct sock_filter)BPF_STMT(
				BPF_LD | BPF_W | BPF_ABS, 12);
			idx = base + 6;
			prog[idx] = (struct sock_filter)BPF_JUMP(
				BPF_JMP | BPF_JGT | BPF_K, eh,
				(unsigned char)((base + 11) - (idx + 1)), 0);
			idx = base + 7;
			prog[idx] = (struct sock_filter)BPF_JUMP(
				BPF_JMP | BPF_JEQ | BPF_K, eh, 0,
				(unsigned char)((base + 10) - (idx + 1)));
			idx = base + 8;
			prog[idx] = (struct sock_filter)BPF_STMT(
				BPF_LD | BPF_W | BPF_ABS, 8);
			idx = base + 9;
			prog[idx] = (struct sock_filter)BPF_JUMP(
				BPF_JMP | BPF_JGE | BPF_K, el,
				(unsigned char)((base + 11) - (idx + 1)), 0);
			idx = base + 10;
			prog[idx] = (struct sock_filter)BPF_STMT(
				BPF_RET | BPF_K, SECCOMP_RET_ALLOW);
			n += 11;
#endif
		}
	}

	if (n + 1 > max)
		return -1;
	prog[n++] = (struct sock_filter)BPF_STMT(
		BPF_LD | BPF_W | BPF_ABS,
		(unsigned int)offsetof(struct seccomp_data, nr));
#if defined(__x86_64__)
	/* Reject the x32 ABI: it shares AUDIT_ARCH_X86_64 but uses the
	 * high syscall-number bit, which would otherwise bypass all rules. */
	if (n + 2 > max)
		return -1;
	prog[n++] = (struct sock_filter)BPF_JUMP(
		BPF_JMP | BPF_JGE | BPF_K, 0x40000000U, 0, 1);
	prog[n++] = (struct sock_filter)BPF_STMT(
		BPF_RET | BPF_K, SECCOMP_RET_KILL);
#endif

	/* Tiny fast path for the most common non-intercepted syscalls.
	 * They would otherwise traverse the whole decision tree just to
	 * reach the default ALLOW leaf.  Only add numbers that are not
	 * intercepted; the tree remains the fallback. */
	{
		const unsigned int hot[] = {
#ifdef SYS_rt_sigreturn
			SYS_rt_sigreturn,
#endif
#ifdef SYS_read
			SYS_read,
#endif
#ifdef SYS_write
			SYS_write,
#endif
#ifdef SYS_close
			SYS_close,
#endif
#ifdef SYS_futex
			SYS_futex,
#endif
		};
		for (size_t hi = 0; hi < sizeof(hot) / sizeof(hot[0]); hi++) {
			if (xyz_sc_from_nr((int)hot[hi]) >= 0)
				continue;
			if (n + 2 > max)
				return -1;
			prog[n++] = (struct sock_filter)BPF_JUMP(
				BPF_JMP | BPF_JEQ | BPF_K, hot[hi], 0, 1);
			prog[n++] = (struct sock_filter)BPF_STMT(
				BPF_RET | BPF_K, SECCOMP_RET_ALLOW);
		}
	}

	/*
	 * Special dynamic rules for in-process (RET_TRAP) mode.
	 */
	if (use_trap) {
		if (n + 5 > max)
			return -1;
		int base = n;
		prog[base + 0] = (struct sock_filter)BPF_JUMP(
			BPF_JMP | BPF_JEQ | BPF_K, (unsigned int)SYS_clone,
			0, 4);
		prog[base + 1] = (struct sock_filter)BPF_STMT(
			BPF_LD | BPF_W | BPF_ABS,
			(unsigned int)offsetof(struct seccomp_data, args[0]));
		prog[base + 2] = (struct sock_filter)BPF_JUMP(
			BPF_JMP | BPF_JSET | BPF_K,
			(unsigned int)CLONE_VFORK, 0, 1);
		prog[base + 3] = (struct sock_filter)BPF_STMT(
			BPF_RET | BPF_K, SECCOMP_RET_TRAP);
		prog[base + 4] = (struct sock_filter)BPF_STMT(
			BPF_RET | BPF_K, SECCOMP_RET_ALLOW);
		n += 5;
#ifdef SYS_vfork
		if (n + 2 > max)
			return -1;
		prog[n++] = (struct sock_filter)BPF_JUMP(
			BPF_JMP | BPF_JEQ | BPF_K, (unsigned int)SYS_vfork,
			0, 1);
		prog[n++] = (struct sock_filter)BPF_STMT(
			BPF_RET | BPF_K, SECCOMP_RET_TRAP);
#endif
#ifdef SYS_rt_sigaction
		if (n + 2 > max)
			return -1;
		prog[n++] = (struct sock_filter)BPF_JUMP(
			BPF_JMP | BPF_JEQ | BPF_K,
			(unsigned int)SYS_rt_sigaction, 0, 1);
		prog[n++] = (struct sock_filter)BPF_STMT(
			BPF_RET | BPF_K, SECCOMP_RET_TRAP);
#endif
#ifdef SYS_rt_sigprocmask
		if (n + 2 > max)
			return -1;
		prog[n++] = (struct sock_filter)BPF_JUMP(
			BPF_JMP | BPF_JEQ | BPF_K,
			(unsigned int)SYS_rt_sigprocmask, 0, 1);
		prog[n++] = (struct sock_filter)BPF_STMT(
			BPF_RET | BPF_K, SECCOMP_RET_TRAP);
#endif
#ifdef SYS_clone3
		/* Return ENOSYS instead of trapping: pthread_create can call
		 * clone3 while SIGSYS is blocked, and a blocked seccomp
		 * SIGSYS kills the process. */
		if (n + 2 > max)
			return -1;
		prog[n++] = (struct sock_filter)BPF_JUMP(
			BPF_JMP | BPF_JEQ | BPF_K, (unsigned int)SYS_clone3,
			0, 1);
		prog[n++] = (struct sock_filter)BPF_STMT(
			BPF_RET | BPF_K, SECCOMP_RET_ERRNO | ENOSYS);
#endif
	}

	/* Collect one decision per intercepted syscall number.
	 * Unlisted syscall numbers are ALLOW by default and terminate the
	 * search after O(log n) comparisons instead of scanning the whole
	 * table linearly. */
	struct filter_decision dec[XYZ_FILTER_NR_MAX];
	int ndec = 0;
	for (int nr = 0; nr < XYZ_FILTER_NR_MAX; nr++) {
		int id = xyz_sc_from_nr(nr);
		if (id < 0)
			continue;
		const struct xyz_sc_info *info =
			xyz_sc_info((enum xyz_sc_id)id);
		unsigned int action = use_trap ? SECCOMP_RET_TRAP :
						  SECCOMP_RET_TRACE;
		if (info && (info->fake_skip ||
			      info->post == XYZ_POST_RET0))
			action = SECCOMP_RET_ERRNO;
		dec[ndec].nr = (unsigned int)nr;
		dec[ndec].action = action;
		ndec++;
	}
	if (emit_filter_tree(prog, max, &n, dec, 0, ndec - 1) < 0)
		return -1;
	return n;
}

int xyz_filter_build(struct sock_filter *prog, int max)
{
	return xyz_filter_build_mode(prog, max, 0, NULL, 0);
}

int xyz_filter_install_mode(int use_trap, const struct xyz_ip_range *ranges,
			     int nranges)
{
	struct sock_filter prog[XYZ_FILTER_MAX];
	struct sock_fprog fp;
	int n;

	/* Required for unprivileged filter installation. */
	prctl(PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0);

	n = xyz_filter_build_mode(prog, XYZ_FILTER_MAX, use_trap,
				   ranges, nranges);
	if (n < 0)
		return -EINVAL;
	fp.len = (unsigned short)n;
	fp.filter = prog;

	if (syscall(SYS_seccomp, SECCOMP_SET_MODE_FILTER, 0, &fp) == 0)
		return 0;
	if (prctl(PR_SET_SECCOMP, SECCOMP_MODE_FILTER, &fp) == 0)
		return 0;
	return -errno;
}

int xyz_filter_install(void)
{
	return xyz_filter_install_mode(0, NULL, 0);
}
