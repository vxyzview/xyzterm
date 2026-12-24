/* Pure cBPF builder; see filter_build.h. Kept free of raw_sys.h and
 * process globals so the unit tests can run its output through an
 * interpreter.
 *
 * Shape:
 *
 *     LD arch; wrong arch            → KILL_PROCESS
 *     LD nr;   x86_64 nr ≥ 2^30      → ERRNO(ENOSYS)   (x32 ABI)
 *     binary search on nr; untrapped → ALLOW
 *     trapped: predicates (if any) hold, else → ALLOW
 *     tail: ip == one of ours        → ALLOW, else TRAP(tag)
 *
 * Untrapped numbers reach ALLOW having loaded only arch and nr, which
 * is what lets the kernel's seccomp action cache (5.11+) skip the
 * filter for them; older kernels walk the tree, about 2 log2(n)
 * instructions (19 at most for x86_64's 120 traps; test_filter.c
 * prints the current figures).
 *
 * Inner nodes and matches jump with BPF_JA (32-bit offset), so jt/jf
 * stay tiny constants however large the trap set grows. */

#include <stddef.h>
#include <stdint.h>

#include <linux/audit.h>
#include <linux/filter.h>
#include <linux/seccomp.h>

#include "errno_neg.h"
#include "filter_build.h"

#define X32_SYSCALL_BIT 0x40000000u
#define ENOSYS_ERRNO    38
#define LEAF            4               /* linear scan below this */
#define TO_TAIL         0xffffffffu     /* JA placeholder, patched last */

struct bld {
	struct sock_filter *prog;
	size_t cap, n;
	int overflow;
};

static size_t emit(struct bld *b, uint16_t code, uint32_t k, uint8_t jt,
		   uint8_t jf)
{
	if (b->n >= b->cap) {
		b->overflow = 1;
		return b->n;
	}
	b->prog[b->n] = (struct sock_filter){ code, jt, jf, k };
	return b->n++;
}

#define LD(b, off)   emit(b, BPF_LD | BPF_W | BPF_ABS, (off), 0, 0)
#define RET(b, k)    emit(b, BPF_RET | BPF_K, (k), 0, 0)
#define JA(b, k)     emit(b, BPF_JMP | BPF_JA, (k), 0, 0)

/* Low and high words of args[i] (both arches are little-endian). */
#define ARG_LO(i)    (offsetof(struct seccomp_data, args) + 8 * (i))
#define ARG_HI(i)    (ARG_LO(i) + 4)

/* Jump offsets inside a predicate are patched once the predicate is
 * laid out; HOLD/NEXT name the two exits. */
enum { J_HOLD = 0xfe, J_NEXT = 0xff };

/* NONNULL_OUTSIDE: args[arg] != 0 and not in [lo, hi). lo != 0, so a
 * NULL is never inside; lo and hi share their high word (validated).
 *
 *     LD hi;  JEQ lo.hi ? in_h : not_in
 *  in_h:   LD lo;  JGE lo.lo ? +0 : below
 *          JGE hi.lo ? HOLD : NEXT
 *  below:  lo.hi != 0 ? HOLD : (JEQ 0 ? NEXT : HOLD)   (A = low word)
 *  not_in: lo.hi == 0 ? HOLD : (JEQ 0 ? +0 : HOLD; LD lo; JEQ 0 ? NEXT : HOLD)
 *  HOLD:   JA tail
 */
static void emit_outside(struct bld *b, const tawcroot_trap_pred *p)
{
	uint32_t lo_hi = (uint32_t)(p->lo >> 32), lo_lo = (uint32_t)p->lo;
	uint32_t hi_lo = (uint32_t)p->hi;
	size_t start = b->n;
	LD(b, ARG_HI(p->arg));
	size_t j_hi = emit(b, BPF_JMP | BPF_JEQ | BPF_K, lo_hi, 0, 0);
	LD(b, ARG_LO(p->arg));
	size_t j_below = emit(b, BPF_JMP | BPF_JGE | BPF_K, lo_lo, 0, 0);
	emit(b, BPF_JMP | BPF_JGE | BPF_K, hi_lo, J_HOLD, J_NEXT);
	size_t below = b->n;
	if (lo_hi != 0)
		JA(b, 0xffffffffu - 1);          /* → HOLD, patched below */
	else
		emit(b, BPF_JMP | BPF_JEQ | BPF_K, 0, J_NEXT, J_HOLD);
	size_t not_in = b->n;
	if (lo_hi == 0) {
		JA(b, 0xffffffffu - 1);
	} else {
		emit(b, BPF_JMP | BPF_JEQ | BPF_K, 0, 0, J_HOLD);
		LD(b, ARG_LO(p->arg));
		emit(b, BPF_JMP | BPF_JEQ | BPF_K, 0, J_NEXT, J_HOLD);
	}
	size_t hold = JA(b, TO_TAIL);
	size_t next = b->n;
	if (b->overflow) return;
	b->prog[j_hi].jf = (uint8_t)(not_in - j_hi - 1);
	b->prog[j_below].jf = (uint8_t)(below - j_below - 1);
	for (size_t i = start; i < hold; i++) {
		struct sock_filter *in = &b->prog[i];
		if (in->code == (BPF_JMP | BPF_JA)) {
			in->k = (uint32_t)(hold - i - 1);
			continue;
		}
		if (BPF_CLASS(in->code) != BPF_JMP) continue;
		if (in->jt == J_HOLD) in->jt = (uint8_t)(hold - i - 1);
		if (in->jt == J_NEXT) in->jt = (uint8_t)(next - i - 1);
		if (in->jf == J_HOLD) in->jf = (uint8_t)(hold - i - 1);
		if (in->jf == J_NEXT) in->jf = (uint8_t)(next - i - 1);
	}
}

static void emit_match(struct bld *b, const struct tawcroot_trap *t)
{
	if (t->n_preds == 0) {
		emit(b, BPF_JMP | BPF_JEQ | BPF_K, (uint32_t)t->nr, 0, 1);
		JA(b, TO_TAIL);
		return;
	}
	/* jf skips every predicate and the RET ALLOW; patched below. */
	size_t jeq = emit(b, BPF_JMP | BPF_JEQ | BPF_K, (uint32_t)t->nr, 0, 0);
	for (int i = 0; i < t->n_preds; i++) {
		const tawcroot_trap_pred *p = &t->preds[i];
		if (p->op == TAWC_TRAP_ARG_NONNULL_OUTSIDE) {
			emit_outside(b, p);
			continue;
		}
		LD(b, ARG_LO(p->arg));
		if (p->op == TAWC_TRAP_ARG_BITS_CLEAR) {
			/* Any bit set: next predicate; else trap. */
			emit(b, BPF_JMP | BPF_JSET | BPF_K, p->k, 1, 0);
		} else {
			uint16_t op = p->op == TAWC_TRAP_ARG_GE ? BPF_JGE
								: BPF_JEQ;
			emit(b, BPF_JMP | op | BPF_K, p->k, 0, 1);
		}
		JA(b, TO_TAIL);
	}
	RET(b, SECCOMP_RET_ALLOW);
	if (b->overflow) return;
	size_t skip = b->n - jeq - 1;
	if (skip > 255) {
		b->overflow = 1;
		return;
	}
	b->prog[jeq].jf = (uint8_t)skip;
}

static void emit_tree(struct bld *b, const struct tawcroot_trap *t, size_t n)
{
	if (n <= LEAF) {
		for (size_t i = 0; i < n; i++) emit_match(b, &t[i]);
		RET(b, SECCOMP_RET_ALLOW);
		return;
	}
	size_t mid = n / 2;
	emit(b, BPF_JMP | BPF_JGE | BPF_K, (uint32_t)t[mid].nr, 0, 1);
	size_t ja = JA(b, 0);
	emit_tree(b, t, mid);
	if (!b->overflow) b->prog[ja].k = (uint32_t)(b->n - ja - 1);
	emit_tree(b, t + mid, n - mid);
}

long tawcroot_build_filter(struct sock_filter *prog, size_t prog_cap,
			   const struct tawcroot_trap *traps, size_t n_traps,
			   const uint64_t *allow_ips, size_t n_ips,
			   uint32_t audit_arch)
{
	if (!prog || prog_cap == 0 || (n_traps && !traps) || !allow_ips ||
	    n_ips == 0 || n_ips > TAWCROOT_FILTER_MAX_IPS)
		return TAWC_EINVAL;
	for (size_t i = 0; i < n_traps; i++) {
		if (traps[i].nr < 0 || traps[i].n_preds > TAWCROOT_TRAP_PREDS ||
		    (i && traps[i].nr <= traps[i - 1].nr))
			return TAWC_EINVAL;
		for (int j = 0; j < traps[i].n_preds; j++) {
			const tawcroot_trap_pred *p = &traps[i].preds[j];
			if (p->arg > 5) return TAWC_EINVAL;
			if (p->op == TAWC_TRAP_ARG_NONNULL_OUTSIDE &&
			    (p->lo == 0 || p->hi <= p->lo ||
			     (p->lo >> 32) != ((p->hi - 1) >> 32)))
				return TAWC_EINVAL;
		}
	}

	struct bld b = { prog, prog_cap > BPF_MAXINSNS ? BPF_MAXINSNS
						       : prog_cap, 0, 0 };
	LD(&b, offsetof(struct seccomp_data, arch));
	emit(&b, BPF_JMP | BPF_JEQ | BPF_K, audit_arch, 1, 0);
	RET(&b, SECCOMP_RET_KILL_PROCESS);
	LD(&b, offsetof(struct seccomp_data, nr));
	if (audit_arch == AUDIT_ARCH_X86_64) {
		emit(&b, BPF_JMP | BPF_JGE | BPF_K, X32_SYSCALL_BIT, 0, 1);
		RET(&b, SECCOMP_RET_ERRNO | ENOSYS_ERRNO);
	}
	emit_tree(&b, traps, n_traps);

	/* Tail: one 4-instruction check per allowed IP, then TRAP. Each
	 * check falls through to the next on a mismatch. */
	size_t tail = b.n;
	const size_t ip = offsetof(struct seccomp_data, instruction_pointer);
	for (size_t i = 0; i < n_ips; i++) {
		uint64_t a = allow_ips[i];
		LD(&b, ip);
		emit(&b, BPF_JMP | BPF_JEQ | BPF_K, (uint32_t)a, 0, 3);
		LD(&b, ip + 4);
		emit(&b, BPF_JMP | BPF_JEQ | BPF_K, (uint32_t)(a >> 32), 0, 1);
		RET(&b, SECCOMP_RET_ALLOW);
	}
	RET(&b, SECCOMP_RET_TRAP | TAWCROOT_TRAP_DATA);
	if (b.overflow) return TAWC_E2BIG;

	for (size_t i = 0; i < tail; i++)
		if (prog[i].code == (BPF_JMP | BPF_JA) && prog[i].k == TO_TAIL)
			prog[i].k = (uint32_t)(tail - i - 1);
	return (long)b.n;
}
