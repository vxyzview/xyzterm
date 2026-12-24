/* Masked waits: ppoll, pselect6, epoll_pwait, epoll_pwait2,
 * rt_sigsuspend, io_pgetevents.
 *
 * A guest wait mask with SIGSYS set must never reach the kernel: a
 * handler interrupting the wait would run with SIGSYS blocked and its
 * first trapped syscall would kill the process (wmww/tawc#27). Each of
 * these traps only when its mask (or {mask, size} pack) pointer is
 * non-NULL and outside g_masks. The handler copies the mask, clears
 * SIGSYS, finds or adds the result in g_masks, points the argument
 * register at that entry and rewinds (resume.h): the guest re-executes
 * its own syscall at its own PC, which the filter now allows. So the
 * call blocks natively, and restarts, cancellation and signal delivery
 * are the kernel's.
 *
 * g_masks entries are immutable once published: a rewound register
 * may still point at one after the call (the register rule), and a
 * signal handler running between the rewind and the re-execution may
 * make the same kind of call. They differ from the guest's mask only
 * in SIGSYS. Entry 0 is the {NULL, 8} pack for a pselect6/io_pgetevents
 * pack whose mask pointer is NULL. When the table is full (or the
 * instruction can't be re-read for a rewind), the call is handed off
 * (resume.h) with its mask in the slot's scratch: still in guest
 * context, but at a tawcroot PC. With no slot either, -EINTR: a wait
 * may always return early, and the caller retries. */

#include <stddef.h>
#include <stdint.h>

#include "arch.h"
#include "dispatch.h"
#include "errno_neg.h"
#include "io.h"
#include "raw_sys.h"
#include "resume.h"
#include "syscalls_wait.h"
#include "sysnr.h"
#include "usercopy.h"

#define SIGSYS_BIT (1ULL << (31 - 1))
#define N_MASKS 128

struct sigset_pack {
	uint64_t p;     /* const sigset_t * */
	uint64_t n;     /* sigsetsize */
};

struct wait_mask {
	uint64_t mask;
	struct sigset_pack pack;   /* { &mask, 8 } */
	uint32_t ready;
	uint32_t pad_;
};

/* One page, read-only except while an entry is appended (under
 * g_add_lock): a guest that reuses a rewound register as its own
 * pointer can't write through it. */
static struct wait_mask g_masks[N_MASKS] __attribute__((aligned(4096)));
_Static_assert(sizeof g_masks == 4096, "one page");
static uint32_t g_n_masks = 1;   /* entry 0 is the NULL pack */
static int g_add_lock;

static void table_writable(int w)
{
	(void)tawc_mprotect(g_masks, sizeof g_masks, w ? 3 : 1);
}

/* The published entry holding `m`, or NULL when the table is full. */
static struct wait_mask *mask_entry(uint64_t m)
{
	uint32_t n = __atomic_load_n(&g_n_masks, __ATOMIC_ACQUIRE);
	if (n > N_MASKS) n = N_MASKS;
	for (uint32_t i = 1; i < n; i++)
		if (__atomic_load_n(&g_masks[i].ready, __ATOMIC_ACQUIRE) &&
		    g_masks[i].mask == m)
			return &g_masks[i];
	if (n >= N_MASKS) return 0;
	/* Adders serialize (rare: one per distinct mask). A fork child
	 * of a holder sees the lock taken: it reuses what is there. */
	if (__atomic_exchange_n(&g_add_lock, 1, __ATOMIC_ACQUIRE)) return 0;
	struct wait_mask *e = 0;
	n = __atomic_load_n(&g_n_masks, __ATOMIC_ACQUIRE);
	for (uint32_t i = 1; i < n && !e; i++)
		if (g_masks[i].mask == m) e = &g_masks[i];
	if (!e && n < N_MASKS) {
		table_writable(1);
		e = &g_masks[n];
		e->mask = m;
		e->pack.p = (uint64_t)(uintptr_t)&e->mask;
		e->pack.n = sizeof e->mask;
		__atomic_store_n(&e->ready, 1, __ATOMIC_RELEASE);
		table_writable(0);
		__atomic_store_n(&g_n_masks, n + 1, __ATOMIC_RELEASE);
	}
	__atomic_store_n(&g_add_lock, 0, __ATOMIC_RELEASE);
	return e;
}

static void args_array(const tawcroot_syscall_args *a, long out[6])
{
	out[0] = a->a; out[1] = a->b; out[2] = a->c;
	out[3] = a->d; out[4] = a->e; out[5] = a->f;
}

/* Fetch a guest sigset of `size` bytes with SIGSYS cleared. */
static long fetch_mask(long guest, long size, uint64_t *out)
{
	if (size != (long)sizeof *out) return TAWC_EINVAL;
	if (tawc_copy_from_guest(out, sizeof *out,
				 (const void *)(uintptr_t)guest) < 0)
		return TAWC_EFAULT;
	*out &= ~SIGSYS_BIT;
	return 0;
}

/* Mask pointer in argument `mi`, size in `si`. */
static long wait_direct(const tawcroot_syscall_args *args, ucontext_t *uc,
			int mi, int si)
{
	long a[6];
	args_array(args, a);
	uint64_t m;
	long e = fetch_mask(a[mi], a[si], &m);
	if (e < 0) return e;
	struct wait_mask *ent = mask_entry(m);
	if (ent && tawcroot_rewind(uc) == TAWCROOT_RV_RESUMED) {
		tawcroot_arch_set_arg(uc, mi, (long)(uintptr_t)&ent->mask);
		return TAWCROOT_RV_RESUMED;
	}
	struct tawc_handoff h;
	if (tawcroot_handoff_begin(&h) < 0) return TAWC_EINTR;
	__builtin_memcpy(h.scratch, &m, sizeof m);
	a[mi] = (long)(uintptr_t)h.scratch;
	return tawcroot_handoff_commit(uc, &h, args->nr, a,
				       TAWC_HANDOFF_POST_NONE, sizeof m);
}

/* {mask, size} pack pointer in argument 5. */
static long wait_packed(const tawcroot_syscall_args *args, ucontext_t *uc)
{
	long a[6];
	args_array(args, a);
	struct sigset_pack pk;
	if (tawc_copy_from_guest(&pk, sizeof pk,
				 (const void *)(uintptr_t)a[5]) < 0)
		return TAWC_EFAULT;
	const struct sigset_pack *target = &g_masks[0].pack;
	uint64_t m = 0;
	if (pk.p) {
		long e = fetch_mask((long)pk.p, (long)pk.n, &m);
		if (e < 0) return e;
		struct wait_mask *ent = mask_entry(m);
		target = ent ? &ent->pack : 0;
	}
	if (target && tawcroot_rewind(uc) == TAWCROOT_RV_RESUMED) {
		tawcroot_arch_set_arg(uc, 5, (long)(uintptr_t)target);
		return TAWCROOT_RV_RESUMED;
	}
	struct tawc_handoff h;
	if (tawcroot_handoff_begin(&h) < 0) return TAWC_EINTR;
	struct { uint64_t mask; struct sigset_pack pack; } *sp = h.scratch;
	sp->mask = m;
	sp->pack.p = pk.p ? (uint64_t)(uintptr_t)&sp->mask : 0;
	sp->pack.n = sizeof sp->mask;
	a[5] = (long)(uintptr_t)&sp->pack;
	return tawcroot_handoff_commit(uc, &h, args->nr, a,
				       TAWC_HANDOFF_POST_NONE, sizeof *sp);
}

static long handle_ppoll(const tawcroot_syscall_args *args, ucontext_t *uc)
{
	return wait_direct(args, uc, 3, 4);
}

static long handle_epoll_pwait(const tawcroot_syscall_args *args,
			       ucontext_t *uc)
{
	return wait_direct(args, uc, 4, 5);
}

static long handle_rt_sigsuspend(const tawcroot_syscall_args *args,
				 ucontext_t *uc)
{
	return wait_direct(args, uc, 0, 1);
}

static long handle_packed(const tawcroot_syscall_args *args, ucontext_t *uc)
{
	return wait_packed(args, uc);
}

void tawcroot_wait_register(void)
{
	table_writable(1);
	g_masks[0].pack.p = 0;
	g_masks[0].pack.n = sizeof g_masks[0].mask;
	g_masks[0].ready = 1;
	table_writable(0);
	uintptr_t lo = (uintptr_t)&g_masks[0];
	uintptr_t hi = (uintptr_t)&g_masks[N_MASKS];
	static const struct { int nr, arg; tawcroot_handler_fn fn; } T[] = {
		{ TAWC_SYS_ppoll,         3, handle_ppoll },
		{ TAWC_SYS_epoll_pwait,   4, handle_epoll_pwait },
		{ TAWC_SYS_epoll_pwait2,  4, handle_epoll_pwait },
		{ TAWC_SYS_rt_sigsuspend, 0, handle_rt_sigsuspend },
		{ TAWC_SYS_pselect6,      5, handle_packed },
		{ TAWC_SYS_io_pgetevents, 5, handle_packed },
	};
	for (size_t i = 0; i < sizeof T / sizeof T[0]; i++) {
		tawcroot_dispatch_install(T[i].nr, T[i].fn);
		tawcroot_dispatch_trap_if_outside(T[i].nr, T[i].arg, lo, hi);
	}
}
