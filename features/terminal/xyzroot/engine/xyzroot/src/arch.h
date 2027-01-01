/*
 * Per-ABI register access and raw syscall entry.
 *
 * Supported ABIs: arm64-v8a (aarch64) and x86_64.  Register layout follows
 * the kernel's NT_PRSTATUS payload for each ABI; the user_regs_struct layouts
 * of bionic and glibc match the kernel.
 */
#ifndef XYZ_ARCH_H
#define XYZ_ARCH_H

#include "xyzroot.h"

#include <elf.h>
#include <stdint.h>
#include <sys/ptrace.h>
#include <sys/syscall.h>
#include <sys/uio.h>
#include <ucontext.h>

#if defined(__aarch64__)

struct xyz_raw_regs {
	uint64_t regs[31];
	uint64_t sp;
	uint64_t pc;
	uint64_t pstate;
};

#elif defined(__x86_64__)

#include <sys/user.h>

struct xyz_raw_regs {
	struct user_regs_struct u;
};

#else
#error "xyzroot: unsupported architecture"
#endif

struct xyz_regs {
	struct xyz_raw_regs raw;
};

#if defined(__aarch64__)

#define XYZ_SC_NR(r)		((r)->raw.regs[8])
#define XYZ_SC_RET(r)		((r)->raw.regs[0])
#define XYZ_SC_SP(r)		((r)->raw.sp)
#define XYZ_SC_PC(r)		((r)->raw.pc)

static inline unsigned long xyz_regs_arg(const struct xyz_regs *r, int i)
{
	return (i >= 0 && i < 6) ? (unsigned long)r->raw.regs[i] : 0;
}

static inline void xyz_regs_set_arg(struct xyz_regs *r, int i, unsigned long v)
{
	if (i >= 0 && i < 6) r->raw.regs[i] = (uint64_t)v;
}

#elif defined(__x86_64__)

#define XYZ_SC_NR(r)		((r)->raw.u.orig_rax)
#define XYZ_SC_RET(r)		((r)->raw.u.rax)
#define XYZ_SC_SP(r)		((r)->raw.u.rsp)
#define XYZ_SC_PC(r)		((r)->raw.u.rip)

static inline unsigned long xyz_regs_arg(const struct xyz_regs *r, int i)
{
	switch (i) {
	case 0: return (unsigned long)r->raw.u.rdi;
	case 1: return (unsigned long)r->raw.u.rsi;
	case 2: return (unsigned long)r->raw.u.rdx;
	case 3: return (unsigned long)r->raw.u.r10;
	case 4: return (unsigned long)r->raw.u.r8;
	case 5: return (unsigned long)r->raw.u.r9;
	default: return 0;
	}
}

static inline void xyz_regs_set_arg(struct xyz_regs *r, int i, unsigned long v)
{
	switch (i) {
	case 0: r->raw.u.rdi = v; break;
	case 1: r->raw.u.rsi = v; break;
	case 2: r->raw.u.rdx = v; break;
	case 3: r->raw.u.r10 = v; break;
	case 4: r->raw.u.r8 = v; break;
	case 5: r->raw.u.r9 = v; break;
	}
}

#else
#error "xyzroot: unsupported architecture"
#endif

static inline int xyz_getregs(pid_t tid, struct xyz_regs *r)
{
	struct iovec iov;
	iov.iov_base = &r->raw;
	iov.iov_len = sizeof(r->raw);
	if (ptrace(PTRACE_GETREGSET, tid, (void *)(uintptr_t)NT_PRSTATUS,
		   &iov) < 0)
		return -errno;
	return 0;
}

static inline int xyz_setregs(pid_t tid, const struct xyz_regs *r)
{
	struct iovec iov;
	iov.iov_base = (void *)&r->raw;
	iov.iov_len = sizeof(r->raw);
	if (ptrace(PTRACE_SETREGSET, tid, (void *)(uintptr_t)NT_PRSTATUS,
		   &iov) < 0)
		return -errno;
	return 0;
}

static inline long xyz_regs_nr(const struct xyz_regs *r)
{
	return (long)XYZ_SC_NR(r);
}

static inline void xyz_regs_set_nr(struct xyz_regs *r, long nr)
{
	XYZ_SC_NR(r) = (unsigned long)nr;
}

static inline long xyz_regs_ret(const struct xyz_regs *r)
{
	return (long)XYZ_SC_RET(r);
}

static inline void xyz_regs_set_ret(struct xyz_regs *r, long ret)
{
	XYZ_SC_RET(r) = (unsigned long)ret;
}

static inline unsigned long xyz_regs_sp(const struct xyz_regs *r)
{
	return (unsigned long)XYZ_SC_SP(r);
}

static inline unsigned long xyz_regs_pc(const struct xyz_regs *r)
{
	return (unsigned long)XYZ_SC_PC(r);
}

/* Raw syscall entry for use in the child after its seccomp filter is active. */
static inline long xyz_raw_syscall(long nr, long a0, long a1, long a2,
				    long a3, long a4, long a5)
{
#if defined(__aarch64__)
	register long x8 __asm__("x8") = nr;
	register long x0 __asm__("x0") = a0;
	register long x1 __asm__("x1") = a1;
	register long x2 __asm__("x2") = a2;
	register long x3 __asm__("x3") = a3;
	register long x4 __asm__("x4") = a4;
	register long x5 __asm__("x5") = a5;
	__asm__ volatile("svc #0"
			 : "+r"(x0)
			 : "r"(x8), "r"(x1), "r"(x2), "r"(x3), "r"(x4), "r"(x5)
			 : "memory");
	return x0;
#elif defined(__x86_64__)
	long ret;
	register long r10 __asm__("r10") = a3;
	register long r8 __asm__("r8") = a4;
	register long r9 __asm__("r9") = a5;
	__asm__ volatile("syscall"
			 : "=a"(ret)
			 : "a"(nr), "D"(a0), "S"(a1), "d"(a2),
			   "r"(r10), "r"(r8), "r"(r9)
			 : "rcx", "r11", "memory");
	return ret;
#else
#error "xyzroot: unsupported architecture"
#endif
}

#define xyz_raw0(nr) xyz_raw_syscall((nr), 0, 0, 0, 0, 0, 0)
#define xyz_raw1(nr, a) xyz_raw_syscall((nr), (a), 0, 0, 0, 0, 0)
#define xyz_raw2(nr, a, b) xyz_raw_syscall((nr), (a), (b), 0, 0, 0, 0)
#define xyz_raw3(nr, a, b, c) xyz_raw_syscall((nr), (a), (b), (c), 0, 0, 0)

/*
 * In-process seccomp-RET_TRAP register access.  The handler runs with the
 * guest's register state in the signal ucontext and must write the syscall
 * result back there.
 */
static inline void xyz_uc_get_regs(void *ucp, struct xyz_regs *r)
{
	memset(r, 0, sizeof(*r));
#if defined(__x86_64__)
	ucontext_t *uc = (ucontext_t *)ucp;
	greg_t *g = uc->uc_mcontext.gregs;
	r->raw.u.r8 = (unsigned long)g[REG_R8];
	r->raw.u.r9 = (unsigned long)g[REG_R9];
	r->raw.u.r10 = (unsigned long)g[REG_R10];
	r->raw.u.r11 = (unsigned long)g[REG_R11];
	r->raw.u.r12 = (unsigned long)g[REG_R12];
	r->raw.u.r13 = (unsigned long)g[REG_R13];
	r->raw.u.r14 = (unsigned long)g[REG_R14];
	r->raw.u.r15 = (unsigned long)g[REG_R15];
	r->raw.u.rdi = (unsigned long)g[REG_RDI];
	r->raw.u.rsi = (unsigned long)g[REG_RSI];
	r->raw.u.rbp = (unsigned long)g[REG_RBP];
	r->raw.u.rbx = (unsigned long)g[REG_RBX];
	r->raw.u.rdx = (unsigned long)g[REG_RDX];
	r->raw.u.rax = (unsigned long)g[REG_RAX];
	r->raw.u.rcx = (unsigned long)g[REG_RCX];
	r->raw.u.rsp = (unsigned long)g[REG_RSP];
	r->raw.u.rip = (unsigned long)g[REG_RIP];
	r->raw.u.eflags = (unsigned long)g[REG_EFL];
	/* At SIGSYS delivery the kernel rolled rax back to orig_ax, which is
	 * the syscall number. */
	r->raw.u.orig_rax = (unsigned long)g[REG_RAX];
#elif defined(__aarch64__)
	ucontext_t *uc = (ucontext_t *)ucp;
	for (int i = 0; i < 31; i++)
		r->raw.regs[i] = (uint64_t)uc->uc_mcontext.regs[i];
	r->raw.sp = (uint64_t)uc->uc_mcontext.sp;
	r->raw.pc = (uint64_t)uc->uc_mcontext.pc;
	r->raw.pstate = (uint64_t)uc->uc_mcontext.pstate;
#else
	(void)ucp;
#endif
}

#ifndef NT_ARM_SYSTEM_CALL
#define NT_ARM_SYSTEM_CALL 0x404
#endif

/* arm64 keeps the active syscall number in pt_regs::syscallno, separate from
 * x8/ptrace user_regs.  Update it so the ptrace skip trick (nr = -1) works. */
static inline int xyz_set_syscall_no(pid_t tid, long nr)
{
#if defined(__aarch64__)
	int v = (int)nr;
	struct iovec iov;
	iov.iov_base = &v;
	iov.iov_len = sizeof(v);
	if (ptrace(PTRACE_SETREGSET, tid,
		   (void *)(uintptr_t)NT_ARM_SYSTEM_CALL, &iov) < 0)
		return -errno;
	return 0;
#else
	(void)tid;
	(void)nr;
	return 0;
#endif
}

static inline void xyz_uc_set_ret(void *ucp, long ret)
{
#if defined(__x86_64__)
	ucontext_t *uc = (ucontext_t *)ucp;
	uc->uc_mcontext.gregs[REG_RAX] = (greg_t)ret;
#elif defined(__aarch64__)
	ucontext_t *uc = (ucontext_t *)ucp;
	uc->uc_mcontext.regs[0] = (unsigned long)ret;
#else
	(void)ucp;
	(void)ret;
#endif
}

/* Set at systrap startup when FSGSBASE is usable; avoids two arch_prctl
 * syscalls per intercepted syscall on x86_64. */
extern int xyz_use_fsgsbase;

/* Save/switch the thread pointer so an in-process SIGSYS handler can run
 * engine libc code while the guest's libc owns the normal TLS slot. */
static inline unsigned long xyz_tls_get(void)
{
#if defined(__x86_64__)
	if (xyz_use_fsgsbase) {
		unsigned long v;
		__asm__ volatile("rdfsbase %0" : "=r"(v));
		return v;
	}
	unsigned long v = 0;
	(void)xyz_raw_syscall(SYS_arch_prctl, 0x1003, (long)&v, 0, 0, 0, 0);
	return v;
#elif defined(__aarch64__)
	unsigned long v;
	__asm__ volatile("mrs %0, tpidr_el0" : "=r"(v));
	return v;
#else
	return 0;
#endif
}

static inline void xyz_tls_set(unsigned long v)
{
#if defined(__x86_64__)
	if (xyz_use_fsgsbase) {
		__asm__ volatile("wrfsbase %0" :: "r"(v));
		return;
	}
	(void)xyz_raw_syscall(SYS_arch_prctl, 0x1002, (long)v, 0, 0, 0, 0);
#elif defined(__aarch64__)
	__asm__ volatile("msr tpidr_el0, %0" :: "r"(v));
#else
	(void)v;
#endif
}

#endif /* XYZ_ARCH_H */
