/* aarch64 arch helpers. Kernel-syscall ABI: x8 (nr) + x0..x5 (args).
 *
 * `siginfo_t::si_call_addr` and `seccomp_data::instruction_pointer` both point
 * to the POST-svc PC — the address of the instruction immediately after the
 * 4-byte `svc #0` — because the kernel populates them from `pt_regs->pc`,
 * which the syscall-entry asm has already advanced past the svc. This is the
 * same value as `mcontext_t::pc` for a SECCOMP_RET_TRAP delivery. The IP
 * allowlist in filter.c therefore matches against the `_ret` label, not the
 * `_insn` label. `mcontext.regs[0]` is x0 — both the first arg and the
 * return slot. Empirically verified — see `src/filter.c` and the foundation
 * smoke driver.
 */

#pragma once

#include <stdint.h>
#include <signal.h>
#include <ucontext.h>
#include <linux/audit.h>

#define TAWCROOT_AUDIT_ARCH AUDIT_ARCH_AARCH64

static inline void tawcroot_arch_read_args(const ucontext_t *uc,
					   tawcroot_syscall_args *out)
{
	const __u64 *r = uc->uc_mcontext.regs;
	out->nr = (long)uc->uc_mcontext.regs[8];
	out->a  = (long)r[0];
	out->b  = (long)r[1];
	out->c  = (long)r[2];
	out->d  = (long)r[3];
	out->e  = (long)r[4];
	out->f  = (long)r[5];
}

static inline void tawcroot_arch_write_return(ucontext_t *uc, long rv)
{
	uc->uc_mcontext.regs[0] = (__u64)rv;
}

static inline uintptr_t tawcroot_arch_sp(const ucontext_t *uc)
{
	return (uintptr_t)uc->uc_mcontext.sp;
}

static inline uintptr_t tawcroot_arch_resume_pc(const ucontext_t *uc)
{
	return (uintptr_t)uc->uc_mcontext.pc;
}

/* Syscall argument register i (0..5) in the saved frame. */
static inline void tawcroot_arch_set_arg(ucontext_t *uc, int i, long v)
{
	uc->uc_mcontext.regs[i] = (__u64)v;
}

static inline void tawcroot_arch_set_pc(ucontext_t *uc, uintptr_t pc)
{
	uc->uc_mcontext.pc = (__u64)pc;
}

/* `svc #imm16`: the kernel ignores the immediate. */
#define TAWCROOT_ARCH_SYSCALL_INSN_LEN 4
static inline int tawcroot_arch_is_syscall_insn(const unsigned char *p)
{
	uint32_t w = (uint32_t)p[0] | (uint32_t)p[1] << 8 |
		     (uint32_t)p[2] << 16 | (uint32_t)p[3] << 24;
	return (w & 0xffe0001fu) == 0xd4000001u;
}

static inline void tawcroot_arch_set_sp(ucontext_t *uc, uintptr_t sp)
{
	uc->uc_mcontext.sp = (__u64)sp;
}

static inline void tawcroot_arch_set_nr(ucontext_t *uc, long nr)
{
	uc->uc_mcontext.regs[8] = (__u64)nr;
}

/* The handoff trampoline's result stays in x0: the seccomp rollback
 * restores x0 to the marker's first argument, which is the result. */
static inline long tawcroot_arch_handoff_result(const ucontext_t *uc)
{
	return (long)uc->uc_mcontext.regs[0];
}

/* AAPCS64 has no red zone. */
#define TAWCROOT_ARCH_RED_ZONE 0

/* x0..x30, sp, pc, pstate. */
#define TAWCROOT_ARCH_FRAME_WORDS 34

static inline void tawcroot_arch_frame_save(const ucontext_t *uc,
					    uint64_t *out)
{
	for (int i = 0; i < 31; i++) out[i] = uc->uc_mcontext.regs[i];
	out[31] = uc->uc_mcontext.sp;
	out[32] = uc->uc_mcontext.pc;
	out[33] = uc->uc_mcontext.pstate;
}

static inline void tawcroot_arch_frame_restore(ucontext_t *uc,
					       const uint64_t *in)
{
	for (int i = 0; i < 31; i++) uc->uc_mcontext.regs[i] = in[i];
	uc->uc_mcontext.sp = in[31];
	uc->uc_mcontext.pc = in[32];
	uc->uc_mcontext.pstate = in[33];
}

/* The handoff token's register: x9, which the trampoline doesn't use
 * (saved and restored with the frame). */
static inline void tawcroot_arch_set_handoff_reg(ucontext_t *uc, uint64_t v)
{
	uc->uc_mcontext.regs[9] = v;
}

static inline uint64_t tawcroot_arch_handoff_reg(const ucontext_t *uc)
{
	return uc->uc_mcontext.regs[9];
}
