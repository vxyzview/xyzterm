/* See include/resume.h. */

#include <stddef.h>
#include <stdint.h>

#include "arch.h"
#include "errno_neg.h"
#include "resume.h"
#include "usercopy.h"

long tawcroot_rewind(ucontext_t *uc)
{
	uintptr_t pc = tawcroot_arch_resume_pc(uc) -
		       TAWCROOT_ARCH_SYSCALL_INSN_LEN;
	unsigned char insn[TAWCROOT_ARCH_SYSCALL_INSN_LEN];
	/* The guest jumped here by trapping, so the bytes are its own
	 * code; still read them guarded (execute-only text faults). */
	if (tawc_copy_from_guest(insn, sizeof insn, (const void *)pc) < 0 ||
	    !tawcroot_arch_is_syscall_insn(insn))
		return TAWC_ENOSYS;
	tawcroot_arch_set_pc(uc, pc);
	return TAWCROOT_RV_RESUMED;
}

/* ---------- handoff ---------- */

#include "handoff_nr.h"
#include "identity.h"
#include "raw_sys.h"
#include "rescue.h"

/* Save blocks live here, not on the guest stack: a native syscall
 * writes nothing below SP, and runtimes like Go only guarantee ~128
 * bytes there. A slot is claimed by the thread starting a handoff and
 * freed at its marker; the slot's token rides in a register the
 * trampoline doesn't touch (TAWCROOT_ARCH_HANDOFF_REG).
 *
 * A guest that siglongjmps out of a handler interrupting the wait, or a
 * thread that exits there, abandons its slot. Bounded: a thread holds
 * at most PER_THREAD slots (legitimate nesting, a handler interrupting
 * a wait making a blocking call itself, is shallow), its oldest goes
 * when it needs another, and slots of exited threads are reclaimed when
 * the pool runs out. */
#define N_SLOTS    256
#define PER_THREAD 8
#define TOKEN_MAGIC 0x7477ULL

enum { S_FREE, S_FILLING, S_LIVE };

/* What claims and fork children scan, kept compact: the bulky part of a
 * slot (g_data) is only touched for the slots in use. */
/* `sg` is the generation (high word) and state (low word), changed
 * only together by CAS: a slot freed and reclaimed never shows a new
 * owner the old generation. */
struct slot {
	uint64_t sg;
	int32_t  tgid, tid;
	uint64_t seq;
};

#define SG(gen, st) ((uint64_t)(gen) << 32 | (uint32_t)(st))
#define SG_STATE(v) ((uint32_t)(v))
#define SG_GEN(v)   ((uint32_t)((v) >> 32))

struct slot_data {
	uint32_t post;
	uint32_t len;
	tawcroot_syscall_args orig;
	uint64_t frame[TAWCROOT_ARCH_FRAME_WORDS];
	_Alignas(16) unsigned char scratch[TAWCROOT_HANDOFF_SCRATCH_MAX];
};

static struct slot g_slots[N_SLOTS];
static struct slot_data g_data[N_SLOTS];
static uint64_t g_slot_seq;
static int g_finishing = -1;   /* the slot a fork child is finishing */

static tawcroot_handoff_post_fn g_post[TAWC_HANDOFF_POST_COUNT_];

void tawcroot_handoff_register_post(int id, tawcroot_handoff_post_fn fn)
{
	if (id > 0 && id < TAWC_HANDOFF_POST_COUNT_) g_post[id] = fn;
}

static void slot_free(int i, uint32_t gen, uint32_t from)
{
	uint64_t want = SG(gen, from);
	(void)__atomic_compare_exchange_n(&g_slots[i].sg, &want,
					  SG(gen + 1, S_FREE), 0,
					  __ATOMIC_ACQ_REL, __ATOMIC_RELAXED);
}

static uint64_t slot_sg(int i)
{
	return __atomic_load_n(&g_slots[i].sg, __ATOMIC_ACQUIRE);
}

static int slot_claim(void)
{
	int tid = (int)TAWC_RAW(TAWC_SYS_gettid, 0, 0, 0, 0, 0, 0);
	int tgid = (int)tawc_getpid();
	/* This thread's oldest, past the cap. Only this thread claims
	 * for itself, so its count can't grow under us. */
	int mine = 0, oldest = -1;
	uint32_t oldest_gen = 0;
	for (int i = 0; i < N_SLOTS; i++) {
		struct slot *s = &g_slots[i];
		uint64_t v = slot_sg(i);
		if (SG_STATE(v) != S_LIVE || s->tid != tid || s->tgid != tgid)
			continue;
		mine++;
		if (oldest < 0 || s->seq < g_slots[oldest].seq) {
			oldest = i;
			oldest_gen = SG_GEN(v);
		}
	}
	if (mine >= PER_THREAD) slot_free(oldest, oldest_gen, S_LIVE);
	for (int round = 0; round < 2; round++) {
		for (int i = 0; i < N_SLOTS; i++) {
			uint64_t v = slot_sg(i);
			if (SG_STATE(v) != S_FREE ||
			    !__atomic_compare_exchange_n(
				    &g_slots[i].sg, &v,
				    SG(SG_GEN(v), S_FILLING), 0,
				    __ATOMIC_ACQ_REL, __ATOMIC_RELAXED))
				continue;
			struct slot *s = &g_slots[i];
			s->tid = tid;
			s->tgid = tgid;
			s->seq = __atomic_add_fetch(&g_slot_seq, 1,
						    __ATOMIC_RELAXED);
			return i;
		}
		/* Full: reclaim the slots of threads that have exited. */
		for (int i = 0; i < N_SLOTS; i++) {
			struct slot *s = &g_slots[i];
			uint64_t v = slot_sg(i);
			if (SG_STATE(v) != S_LIVE) continue;
			if (TAWC_RAW(TAWC_SYS_tgkill, s->tgid, s->tid, 0, 0, 0,
				     0) == TAWC_ESRCH)
				slot_free(i, SG_GEN(v), S_LIVE);
		}
	}
	return -1;
}

long tawcroot_handoff_begin(struct tawc_handoff *h)
{
	/* A DAC-override rescue widens modes only while the handler
	 * runs: its re-runs complete in the handler. */
	if (tawcroot_rescue_active()) return TAWC_EAGAIN;
	int i = slot_claim();
	if (i < 0) return TAWC_EAGAIN;
	h->idx = i;
	h->scratch = g_data[i].scratch;
	return 0;
}

void tawcroot_handoff_cancel(struct tawc_handoff *h)
{
	if (h->idx >= 0)
		slot_free(h->idx, SG_GEN(slot_sg(h->idx)), S_FILLING);
	h->idx = -1;
}

long tawcroot_handoff_commit(ucontext_t *uc, struct tawc_handoff *h, long nr,
			     const long args[6], int post, size_t len)
{
	if (len > TAWCROOT_HANDOFF_SCRATCH_MAX || post < 0 ||
	    post >= TAWC_HANDOFF_POST_COUNT_) {
		tawcroot_handoff_cancel(h);
		return TAWC_EINVAL;
	}
	struct slot *s = &g_slots[h->idx];
	struct slot_data *d = &g_data[h->idx];
	tawcroot_arch_read_args(uc, &d->orig);
	d->post = (uint32_t)post;
	d->len = (uint32_t)len;
	tawcroot_arch_frame_save(uc, d->frame);
	/* Only the claimer touches a FILLING slot: its generation is
	 * stable until the slot is freed again. */
	uint32_t gen = SG_GEN(slot_sg(h->idx));
	uint64_t token = TOKEN_MAGIC << 48 | (uint64_t)(gen & 0xffffffffu) << 16 |
			 (uint64_t)h->idx;
	__atomic_store_n(&s->sg, SG(gen, S_LIVE), __ATOMIC_RELEASE);

	tawcroot_arch_set_nr(uc, nr);
	for (int i = 0; i < 6; i++) tawcroot_arch_set_arg(uc, i, args[i]);
	tawcroot_arch_set_handoff_reg(uc, token);
	tawcroot_arch_set_pc(uc, (uintptr_t)tawcroot_handoff_insn);
	h->idx = -1;
	return TAWCROOT_RV_RESUMED;
}

long tawcroot_handoff(ucontext_t *uc, long nr, const long args[6],
		      int post, const void *scratch, size_t len)
{
	if (len > TAWCROOT_HANDOFF_SCRATCH_MAX) return TAWC_EINVAL;
	struct tawc_handoff h;
	long e = tawcroot_handoff_begin(&h);
	if (e < 0) return e;
	const unsigned char *src = scratch;
	unsigned char *dst = h.scratch;
	for (size_t i = 0; i < len; i++) dst[i] = src[i];
	return tawcroot_handoff_commit(uc, &h, nr, args, post, len);
}

int tawcroot_handoff_finish(ucontext_t *uc)
{
	uint64_t token = tawcroot_arch_handoff_reg(uc);
	int i = (int)(token & 0xffff);
	uint32_t gen = (uint32_t)(token >> 16);   /* low 32 bits of gen */
	if (token >> 48 != TOKEN_MAGIC || i >= N_SLOTS) return 0;
	uint64_t v = slot_sg(i);
	if (SG_STATE(v) != S_LIVE || SG_GEN(v) != gen) return 0;
	gen = SG_GEN(v);
	struct slot_data *d = &g_data[i];
	long rv = tawcroot_arch_handoff_result(uc);
	tawcroot_arch_frame_restore(uc, d->frame);
	tawcroot_handoff_post_fn fn = d->post < TAWC_HANDOFF_POST_COUNT_ &&
				      d->post ? g_post[d->post] : 0;
	if (fn) {
		g_finishing = i;
		rv = fn(uc, rv, &d->orig, d->scratch, d->len);
		g_finishing = -1;
	}
	slot_free(i, gen, S_LIVE);
	if (rv != TAWCROOT_RV_RESUMED) tawcroot_arch_write_return(uc, rv);
	return 1;
}

void tawcroot_handoff_fork_child(int parent_tid)
{
	/* The forking thread's slots are this thread's now (a handler that
	 * interrupted one of its waits may have forked); the other
	 * threads' copies belong to threads the child doesn't have. */
	int tid = (int)TAWC_RAW(TAWC_SYS_gettid, 0, 0, 0, 0, 0, 0);
	int tgid = (int)tawc_getpid();
	for (int i = 0; i < N_SLOTS; i++) {
		struct slot *s = &g_slots[i];
		uint64_t v = s->sg;
		if (SG_STATE(v) == S_FREE) continue;
		if (s->tid == parent_tid && SG_STATE(v) == S_LIVE) {
			s->tid = tid;
			s->tgid = tgid;
			continue;
		}
		s->sg = SG(SG_GEN(v) + 1, S_FREE);
	}
}

int tawcroot_handoff_finishing_tid(void)
{
	return g_finishing >= 0 ? g_slots[g_finishing].tid : -1;
}
