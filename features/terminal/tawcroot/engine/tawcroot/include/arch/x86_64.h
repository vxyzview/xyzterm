/* x86_64 arch helpers. Kernel-syscall ABI: rax (nr) + rdi rsi rdx r10 r8 r9.
 *
 * `siginfo_t::si_call_addr` and `seccomp_data::instruction_pointer` both point
 * to the POST-syscall PC — the address of the instruction immediately after
 * SYSCALL — because the kernel populates them from `pt_regs->ip`, which the
 * syscall-entry asm has already advanced past the SYSCALL instruction. This
 * is the same value as `mcontext_t::gregs[REG_RIP]` for a SECCOMP_RET_TRAP
 * delivery. The IP allowlist in filter.c therefore matches against the
 * `_ret` label (post-SYSCALL), not the `_insn` label (the SYSCALL itself).
 * Empirically verified — see `src/filter.c` and the foundation smoke driver.
 */

#pragma once

#include <stdint.h>
#include <signal.h>
#include <ucontext.h>
#include <linux/audit.h>

#define TAWCROOT_AUDIT_ARCH AUDIT_ARCH_X86_64

static inline void tawcroot_arch_read_args(const ucontext_t *uc,
					   tawcroot_syscall_args *out)
{
	const greg_t *r = uc->uc_mcontext.gregs;
	out->nr = (long)r[REG_RAX];
	out->a  = (long)r[REG_RDI];
	out->b  = (long)r[REG_RSI];
	out->c  = (long)r[REG_RDX];
	out->d  = (long)r[REG_R10];
	out->e  = (long)r[REG_R8];
	out->f  = (long)r[REG_R9];
}

static inline void tawcroot_arch_write_return(ucontext_t *uc, long rv)
{
	uc->uc_mcontext.gregs[REG_RAX] = (greg_t)rv;
}

static inline uintptr_t tawcroot_arch_sp(const ucontext_t *uc)
{
	return (uintptr_t)uc->uc_mcontext.gregs[REG_RSP];
}

static inline uintptr_t tawcroot_arch_resume_pc(const ucontext_t *uc)
{
	return (uintptr_t)uc->uc_mcontext.gregs[REG_RIP];
}

/* Syscall argument register i (0..5) in the saved frame. */
static inline void tawcroot_arch_set_arg(ucontext_t *uc, int i, long v)
{
	static const int reg[6] = { REG_RDI, REG_RSI, REG_RDX,
				    REG_R10, REG_R8,  REG_R9 };
	uc->uc_mcontext.gregs[reg[i]] = (greg_t)v;
}

static inline void tawcroot_arch_set_pc(ucontext_t *uc, uintptr_t pc)
{
	uc->uc_mcontext.gregs[REG_RIP] = (greg_t)pc;
}

/* `syscall` is 0f 05. */
#define TAWCROOT_ARCH_SYSCALL_INSN_LEN 2
static inline int tawcroot_arch_is_syscall_insn(const unsigned char *p)
{
	return p[0] == 0x0f && p[1] == 0x05;
}

static inline void tawcroot_arch_set_sp(ucontext_t *uc, uintptr_t sp)
{
	uc->uc_mcontext.gregs[REG_RSP] = (greg_t)sp;
}

static inline void tawcroot_arch_set_nr(ucontext_t *uc, long nr)
{
	uc->uc_mcontext.gregs[REG_RAX] = (greg_t)nr;
}

/* Where the handoff trampoline leaves the call's result for the
 * marker trap (the marker's number overwrites rax). */
static inline long tawcroot_arch_handoff_result(const ucontext_t *uc)
{
	return (long)uc->uc_mcontext.gregs[REG_RDI];
}

/* Bytes below SP a signal or call may not touch (the ABI red zone). */
#define TAWCROOT_ARCH_RED_ZONE 128

/* The registers a handoff saves and restores: gregs[REG_R8..REG_EFL],
 * every GPR plus rip and eflags. */
#define TAWCROOT_ARCH_FRAME_WORDS 18
_Static_assert(REG_R8 == 0, "gregs layout");
_Static_assert(REG_EFL == 17, "gregs layout");

static inline void tawcroot_arch_frame_save(const ucontext_t *uc,
					    uint64_t *out)
{
	for (int i = 0; i < TAWCROOT_ARCH_FRAME_WORDS; i++)
		out[i] = (uint64_t)uc->uc_mcontext.gregs[i];
}

static inline void tawcroot_arch_frame_restore(ucontext_t *uc,
					       const uint64_t *in)
{
	for (int i = 0; i < TAWCROOT_ARCH_FRAME_WORDS; i++)
		uc->uc_mcontext.gregs[i] = (greg_t)in[i];
}

/* The handoff token's register: r12, which the trampoline doesn't use
 * (saved and restored with the frame). */
static inline void tawcroot_arch_set_handoff_reg(ucontext_t *uc, uint64_t v)
{
	uc->uc_mcontext.gregs[REG_R12] = (greg_t)v;
}

static inline uint64_t tawcroot_arch_handoff_reg(const ucontext_t *uc)
{
	return (uint64_t)uc->uc_mcontext.gregs[REG_R12];
}
