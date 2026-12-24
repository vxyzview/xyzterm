/* Finishing a trapped call in guest context instead of in the handler
 * (notes/tawcroot/sigsys-handler.md "Blocking calls"). A dispatch
 * handler that set the saved frame up itself returns
 * TAWCROOT_RV_RESUMED, and the SIGSYS handler then leaves the return
 * register alone. */

#pragma once

#include <limits.h>
#include <ucontext.h>

#include "arch.h"

/* Never a syscall result: not -errno, and in the kernel half on both
 * arches. */
#define TAWCROOT_RV_RESUMED LONG_MIN

/* Rewind: move the saved PC back onto the guest's own syscall
 * instruction, so sigreturn re-executes it with the frame's (possibly
 * rewritten) argument registers, the guest's mask and stack. The
 * kernel's seccomp rollback already restored the number and first
 * argument. Only argument registers within the syscall's arity may
 * have been changed, and only to point at byte-identical, immutable
 * memory (the register rule). Returns TAWCROOT_RV_RESUMED, or -errno
 * when the instruction before the PC is not a syscall (nothing is
 * changed then). */
long tawcroot_rewind(ucontext_t *uc);

/* Handoff: run a (possibly rewritten) call from a trampoline in guest
 * context, then finish it in the handler.
 *
 *  1. tawcroot_handoff_begin claims a save slot (tawcroot memory, never
 *     the guest stack); the caller may fill its scratch area, which
 *     the call's arguments may point into.
 *  2. tawcroot_handoff_commit saves the guest's registers and original
 *     arguments in the slot, loads `nr`/`args` into the syscall
 *     registers and the slot's token into a spare register, and points
 *     the PC at the trampoline. SP is untouched.
 *  3. sigreturn runs the call at tawcroot_handoff_insn, an allowlisted
 *     IP, with the guest's own mask and stack: signals, SA_RESTART,
 *     stop/continue and nesting behave as the kernel makes them.
 *  4. A marker syscall traps back; tawcroot_handoff_finish runs the post
 *     phase, restores the registers and returns the result at the
 *     guest's resume PC.
 *
 * begin fails (-EAGAIN) during a DAC-override rescue (whose widened
 * modes only last while the handler runs) and when no slot is left;
 * the caller then completes the call in the handler.
 *
 * Divergence: during the wait the guest's async handlers see a
 * tawcroot PC and registers (pthread_cancel of a thread blocked there
 * acts when the call returns). */

#define TAWCROOT_HANDOFF_SCRATCH_MAX 4096

enum {
	TAWC_HANDOFF_POST_NONE = 0,
	TAWC_HANDOFF_POST_SELECT,     /* syscalls_legacy_x86.c */
	TAWC_HANDOFF_POST_OPEN,       /* syscalls_fs.c */
	TAWC_HANDOFF_POST_TCSETS2,    /* syscalls_ioctl.c */
	TAWC_HANDOFF_POST_SOCK,       /* syscalls_socket.c */
	TAWC_HANDOFF_POST_CLONE,      /* syscalls_ipc.c */
	TAWC_HANDOFF_POST_MSGSND,
	TAWC_HANDOFF_POST_MSGRCV,
	TAWC_HANDOFF_POST_SEMOP,
	TAWC_HANDOFF_POST_COUNT_ = 16,
};

/* Post phase, at the marker, with `uc` already restored to the guest's
 * original trap frame: `rv` is the trampoline call's result, `orig` the
 * guest's original call, `scratch` the slot's scratch area. Returns the
 * guest's result, or chains: starts another handoff from `uc` and
 * returns its TAWCROOT_RV_RESUMED (a fallback that must wait too). Must
 * not wait without bound (a broker round trip is bounded). */
typedef long (*tawcroot_handoff_post_fn)(ucontext_t *uc, long rv,
					 const tawcroot_syscall_args *orig,
					 void *scratch, size_t len);

/* Init-time registration of post phase `id` (1..COUNT_-1). */
void tawcroot_handoff_register_post(int id, tawcroot_handoff_post_fn fn);

struct tawc_handoff {
	int   idx;
	void *scratch;     /* TAWCROOT_HANDOFF_SCRATCH_MAX bytes, 16-aligned */
};

long tawcroot_handoff_begin(struct tawc_handoff *h);
/* Returns TAWCROOT_RV_RESUMED; the slot is the trampoline's now. */
long tawcroot_handoff_commit(ucontext_t *uc, struct tawc_handoff *h, long nr,
			     const long args[6], int post, size_t len);
void tawcroot_handoff_cancel(struct tawc_handoff *h);

/* begin + copy `len` bytes of scratch + commit, for calls whose
 * arguments don't point into the scratch. -EAGAIN as begin. */
long tawcroot_handoff(ucontext_t *uc, long nr, const long args[6],
		      int post, const void *scratch, size_t len);

/* At a trap from tawcroot_handoff_marker_ret: finish the handoff whose
 * token is in the spare register. Returns 0 when there is no such
 * handoff (a guest jumped to the marker), and the trap is then
 * dispatched as an ordinary call. */
int tawcroot_handoff_finish(ucontext_t *uc);

/* In a fork child: adopt the slots of `parent_tid`, the thread that
 * forked, and drop the copies of the other threads' slots. */
void tawcroot_handoff_fork_child(int parent_tid);

/* During a post phase: the tid that started the handoff. */
int tawcroot_handoff_finishing_tid(void);

extern char tawcroot_handoff_insn[];
extern char tawcroot_handoff_ret[];
extern char tawcroot_handoff_marker_ret[];
