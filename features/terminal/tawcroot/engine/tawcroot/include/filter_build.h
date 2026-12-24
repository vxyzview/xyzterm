/* Pure cBPF-program builder for the tawcroot seccomp filter, apart from
 * filter.c so the unit tests can build and interpret the program
 * without installing it. */

#pragma once

#include <stddef.h>
#include <stdint.h>

#include <linux/filter.h>

/* A trap that only applies to some argument values: it holds when the
 * low 32 bits of args[arg] are >= k (GE), == k (EQ) or have every bit
 * of k clear (BITS_CLEAR), or when the full 64-bit args[arg] is
 * non-NULL and outside [lo, hi)
 * (NONNULL_OUTSIDE: a guest pointer that isn't one of ours). lo and
 * hi - 1 must share their high 32 bits and lo must be non-zero. */
enum {
	TAWC_TRAP_ARG_GE = 1,
	TAWC_TRAP_ARG_EQ,
	TAWC_TRAP_ARG_NONNULL_OUTSIDE,
	TAWC_TRAP_ARG_BITS_CLEAR,
};
typedef struct {
	uint8_t  op;
	uint8_t  arg;
	uint32_t k;
	uint64_t lo, hi;
} tawcroot_trap_pred;

#define TAWCROOT_TRAP_PREDS 12

/* One trapped syscall: TRAP when any predicate holds, or always when
 * there are none. */
struct tawcroot_trap {
	int                nr;
	int                n_preds;
	tawcroot_trap_pred preds[TAWCROOT_TRAP_PREDS];
};

/* SECCOMP_RET_DATA of our TRAPs. The kernel hands it to the handler as
 * si_errno, which tells our traps from ones only a stacked filter
 * (Android's) asked for. Non-zero: Android's traps carry 0. */
#define TAWCROOT_TRAP_DATA 0x7477u

#define TAWCROOT_FILTER_MAX_IPS 2

/* Build the program into `prog` (capacity `prog_cap`). `traps` must be
 * sorted by nr, without duplicates. A trapped syscall issued from one
 * of `allow_ips` (addresses right after one of our own syscall
 * instructions, which the kernel reports as instruction_pointer) is
 * allowed; any other arch than `audit_arch` is KILL_PROCESS. Returns
 * the program length, -E2BIG when it does not fit (or exceeds
 * BPF_MAXINSNS), -EINVAL on bad input. */
long tawcroot_build_filter(struct sock_filter *prog, size_t prog_cap,
			   const struct tawcroot_trap *traps, size_t n_traps,
			   const uint64_t *allow_ips, size_t n_ips,
			   uint32_t audit_arch);
