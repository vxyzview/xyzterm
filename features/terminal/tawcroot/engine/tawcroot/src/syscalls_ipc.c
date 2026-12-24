/* SysV IPC syscalls, answered by the IPC broker (include/ipc.h), and the
 * fork hook the broker's process accounting needs.
 *
 * Blocking calls get IPC_WOULD_BLOCK from the broker and wait in guest
 * context (tawcroot_ipc_wait); their post phase drains the wakeup and
 * retries, with a[5] = 1 so an object removed meanwhile reads -EIDRM,
 * as for the kernel's sleepers. */

#include <stddef.h>
#include <stdint.h>

#include <linux/ipc.h>
#include <linux/msg.h>
#include <asm/msgbuf.h>
#include <linux/sem.h>
#include <linux/shm.h>
#include <asm/sembuf.h>
#include <asm/shmbuf.h>

#include "arch.h"
#include "dispatch.h"
#include "errno_neg.h"
#include "ipc.h"
#include "loader_exec.h"
#include "path_scratch.h"
#include "raw_sys.h"
#include "resume.h"
#include "shm.h"
#include "sysnr.h"
#include "usercopy.h"

#define CLONE_VM_ 0x100

void tawcroot_socket_after_fork(void);

/* ---------- waits ---------- */

/* `rv` from a call that may have to wait: start the wait, or report a
 * missing wake slot as an early return. */
static long maybe_wait(ucontext_t *uc, long rv, int slot, int post,
		       uint64_t deadline)
{
	if (rv == IPC_WOULD_BLOCK) {
		/* No handoff slot at all: a wait may return early. */
		long w = tawcroot_ipc_wait(uc, slot, post, deadline);
		return w == TAWC_EAGAIN ? TAWC_EINTR : w;
	}
	return rv;
}

/* The trampoline's ppoll ended: a signal (-EINTR, the call's result) or
 * a wakeup/timeout (retry). */
static int wait_interrupted(long rv, void *scratch, size_t len)
{
	uint64_t deadline;
	(void)tawcroot_ipc_wait_expired(scratch, len, &deadline);
	return rv == TAWC_EINTR;
}

/* ---------- msg ---------- */

static long handle_msgget(const tawcroot_syscall_args *args, ucontext_t *uc)
{
	(void)uc;
	const int64_t a[6] = { (int)args->a, (int)args->b, 0, 0, 0, 0 };
	struct ipc_rep rep;
	return tawcroot_ipc_call(IPC_OP_MSGGET, a, 0, 0, 0, 0, &rep, 0);
}

static long do_msgsnd(ucontext_t *uc, const tawcroot_syscall_args *x,
		      int retry)
{
	long id = (int)x->a, sz = x->c, flg = (int)x->d;
	/* The kernel's order: read mtype, check sizes and mtype, then
	 * the body. */
	long mtype;
	if (tawc_copy_from_guest(&mtype, sizeof mtype,
				 (const void *)(uintptr_t)x->b) < 0)
		return TAWC_EFAULT;
	if (sz < 0 || sz > IPC_MSGMAX || id < 0 || mtype < 1)
		return TAWC_EINVAL;
	TAWCROOT_PATH_SCRATCH_AUTO(scratch);
	char *buf = scratch->buf[0];
	_Static_assert(sizeof scratch->buf >= IPC_MSGMAX + sizeof(long),
		       "msg buffer");
	if (tawc_copy_from_guest(buf, sizeof(long) + (size_t)sz,
				 (const void *)(uintptr_t)x->b) < 0)
		return TAWC_EFAULT;
	int slot = (flg & IPC_NOWAIT) ? IPC_NO_WAKE : tawcroot_ipc_wake_slot();
	const int64_t a[6] = { id, flg, slot, 0, 0, retry };
	struct ipc_rep rep;
	long rv = tawcroot_ipc_call(IPC_OP_MSGSND, a, buf,
				    sizeof(long) + (size_t)sz, 0, 0, &rep, 0);
	return maybe_wait(uc, rv, slot, TAWC_HANDOFF_POST_MSGSND, 0);
}

static long msgsnd_post(ucontext_t *uc, long rv,
			const tawcroot_syscall_args *orig, void *scratch,
			size_t len)
{
	if (wait_interrupted(rv, scratch, len)) return TAWC_EINTR;
	return do_msgsnd(uc, orig, 1);
}

static long handle_msgsnd(const tawcroot_syscall_args *args, ucontext_t *uc)
{
	return do_msgsnd(uc, args, 0);
}

static long do_msgrcv(ucontext_t *uc, const tawcroot_syscall_args *x,
		      int retry)
{
	long id = (int)x->a, sz = x->c, type = x->d, flg = (int)x->e;
	if (sz < 0 || id < 0) return TAWC_EINVAL;
	TAWCROOT_PATH_SCRATCH_AUTO(scratch);
	char *buf = scratch->buf[0];
	size_t cap = sizeof(long) + (size_t)(sz > IPC_MSGMAX ? IPC_MSGMAX : sz);
	int slot = (flg & IPC_NOWAIT) ? IPC_NO_WAKE : tawcroot_ipc_wake_slot();
	const int64_t a[6] = { id, sz, type, flg, slot, retry };
	struct ipc_rep rep;
	long rv = tawcroot_ipc_call(IPC_OP_MSGRCV, a, 0, 0, buf, cap, &rep, 0);
	if (rv >= 0) {
		/* Like the kernel, a message that can't be copied out is
		 * lost. */
		if (tawc_copy_to_guest((void *)(uintptr_t)x->b, buf,
				       sizeof(long) + (size_t)rv) < 0)
			return TAWC_EFAULT;
		return rv;
	}
	return maybe_wait(uc, rv, slot, TAWC_HANDOFF_POST_MSGRCV, 0);
}

static long msgrcv_post(ucontext_t *uc, long rv,
			const tawcroot_syscall_args *orig, void *scratch,
			size_t len)
{
	if (wait_interrupted(rv, scratch, len)) return TAWC_EINTR;
	return do_msgrcv(uc, orig, 1);
}

static long handle_msgrcv(const tawcroot_syscall_args *args, ucontext_t *uc)
{
	return do_msgrcv(uc, args, 0);
}

static long handle_msgctl(const tawcroot_syscall_args *args, ucontext_t *uc)
{
	(void)uc;
	long cmd = (int)args->b;
	void *gbuf = (void *)(uintptr_t)args->c;
	struct msqid64_ds ds;
	const void *in = 0;
	size_t in_len = 0, out_len = 0;
	switch (cmd) {
	case IPC_SET:
		if (tawc_copy_from_guest(&ds, sizeof ds, gbuf) < 0)
			return TAWC_EFAULT;
		in = &ds;
		in_len = sizeof ds;
		break;
	case IPC_STAT: case MSG_STAT: case MSG_STAT_ANY:
		out_len = sizeof(struct msqid64_ds);
		break;
	case IPC_INFO: case MSG_INFO:
		out_len = sizeof(struct msginfo);
		break;
	}
	union { struct msqid64_ds ds; struct msginfo mi; } out;
	const int64_t a[6] = { (int)args->a, cmd, 0, 0, 0, 0 };
	struct ipc_rep rep;
	long rv = tawcroot_ipc_call(IPC_OP_MSGCTL, a, in, in_len, &out,
				    sizeof out, &rep, 0);
	if (rv >= 0 && out_len && rep.data_len >= out_len &&
	    tawc_copy_to_guest(gbuf, &out, out_len) < 0)
		return TAWC_EFAULT;
	return rv;
}

/* ---------- sem ---------- */

struct ksembuf { uint16_t num; int16_t op; int16_t flg; };
struct kts { long sec, nsec; };

static uint64_t mono_ns(void)
{
	struct kts ts = { 0, 0 };
	TAWC_RAW(TAWC_SYS_clock_gettime, 1 /* MONOTONIC */, (long)&ts, 0, 0,
		 0, 0);
	return (uint64_t)ts.sec * 1000000000ULL + (uint64_t)ts.nsec;
}

static long handle_semget(const tawcroot_syscall_args *args, ucontext_t *uc)
{
	(void)uc;
	const int64_t a[6] = { (int)args->a, (int)args->b, (int)args->c, 0, 0,
			       0 };
	struct ipc_rep rep;
	return tawcroot_ipc_call(IPC_OP_SEMGET, a, 0, 0, 0, 0, &rep, 0);
}

/* semop/semtimedop. `deadline` is CLOCK_MONOTONIC (0: none); `expired`
 * makes a call that would block report the timeout instead. */
static long do_semop(ucontext_t *uc, const tawcroot_syscall_args *x,
		     int retry, uint64_t deadline, int expired)
{
	long id = (int)x->a, nsops = (long)(unsigned long)x->c;
	if (nsops < 1 || id < 0) return TAWC_EINVAL;
	if (nsops > IPC_SEMOPM) return TAWC_E2BIG;
	TAWCROOT_PATH_SCRATCH_AUTO(scratch);
	struct ksembuf *sops = (struct ksembuf *)scratch->buf[0];
	_Static_assert(sizeof scratch->buf[0] >= IPC_SEMOPM * 6, "sops");
	size_t len = sizeof sops[0] * (size_t)nsops;
	if (tawc_copy_from_guest(sops, len, (const void *)(uintptr_t)x->b) < 0)
		return TAWC_EFAULT;
	if (!retry && x->nr == TAWC_SYS_semtimedop && x->d) {
		struct kts ts;
		if (tawc_copy_from_guest(&ts, sizeof ts,
					 (const void *)(uintptr_t)x->d) < 0)
			return TAWC_EFAULT;
		if (ts.sec < 0 || ts.nsec < 0 || ts.nsec >= 1000000000L)
			return TAWC_EINVAL;
		deadline = mono_ns() + (uint64_t)ts.sec * 1000000000ULL +
			   (uint64_t)ts.nsec;
	}
	int slot = expired ? IPC_NO_WAKE : tawcroot_ipc_wake_slot();
	const int64_t a[6] = { id, nsops, slot, 0, 0, retry };
	struct ipc_rep rep;
	long rv = tawcroot_ipc_call(IPC_OP_SEMOP, a, sops, len, 0, 0, &rep, 0);
	/* The timeout has passed and the ops still can't complete. */
	if (expired && rv == IPC_WOULD_BLOCK) return TAWC_EAGAIN;
	return maybe_wait(uc, rv, slot, TAWC_HANDOFF_POST_SEMOP, deadline);
}

static long semop_post(ucontext_t *uc, long rv,
		       const tawcroot_syscall_args *orig, void *scratch,
		       size_t len)
{
	uint64_t deadline;
	int expired = tawcroot_ipc_wait_expired(scratch, len, &deadline);
	if (rv == TAWC_EINTR) return TAWC_EINTR;
	return do_semop(uc, orig, 1, deadline, expired);
}

static long handle_semop(const tawcroot_syscall_args *args, ucontext_t *uc)
{
	return do_semop(uc, args, 0, 0, 0);
}

/* Memory for a semctl array transfer: the scratch pool when it fits, a
 * mapping otherwise (sets of over 8K semaphores). */
static void *arr_get(struct tawcroot_path_scratch *sc, size_t n)
{
	if (n <= sizeof sc->buf) return sc->buf;
	long p = tawc_mmap(0, n, 3, 0x22, -1, 0);
	return p < 0 && p > -4096 ? 0 : (void *)p;
}

static void arr_put(struct tawcroot_path_scratch *sc, void *p, size_t n)
{
	if (p && p != (void *)sc->buf) tawc_munmap(p, n);
}

/* For the array size only: the broker checks SETALL/GETALL's own
 * permission. */
static long sem_nsems(long id)
{
	const int64_t a[6] = { id, 0, 0, 0, 0, 0 };
	struct ipc_rep rep;
	return tawcroot_ipc_call(IPC_OP_SEM_NSEMS, a, 0, 0, 0, 0, &rep, 0);
}

static long handle_semctl(const tawcroot_syscall_args *args, ucontext_t *uc)
{
	(void)uc;
	long id = (int)args->a, num = (int)args->b, cmd = (int)args->c;
	long arg = args->d;
	void *gp = (void *)(uintptr_t)arg;
	struct ipc_rep rep;
	int64_t a[6] = { id, num, cmd, 0, 0, 0 };
	switch (cmd) {
	case IPC_STAT: case SEM_STAT: case SEM_STAT_ANY:
	case IPC_INFO: case SEM_INFO: {
		union { struct semid64_ds ds; struct seminfo si; } o;
		size_t ol = (cmd == IPC_INFO || cmd == SEM_INFO)
			? sizeof o.si : sizeof o.ds;
		long rv = tawcroot_ipc_call(IPC_OP_SEMCTL, a, 0, 0, &o, sizeof o,
					    &rep, 0);
		if (rv >= 0 && tawc_copy_to_guest(gp, &o, ol) < 0)
			return TAWC_EFAULT;
		return rv;
	}
	case IPC_SET: {
		struct semid64_ds ds;
		if (tawc_copy_from_guest(&ds, sizeof ds, gp) < 0)
			return TAWC_EFAULT;
		return tawcroot_ipc_call(IPC_OP_SEMCTL, a, &ds, sizeof ds, 0, 0,
					 &rep, 0);
	}
	case SETVAL:
		a[3] = (int)arg;
		return tawcroot_ipc_call(IPC_OP_SEMCTL, a, 0, 0, 0, 0, &rep, 0);
	case GETALL: case SETALL: {
		long n = sem_nsems(id);
		if (n < 0) return n;
		size_t bytes = sizeof(uint16_t) * (size_t)n;
		TAWCROOT_PATH_SCRATCH_AUTO(sc);
		void *buf = arr_get(sc, bytes ? bytes : 1);
		if (!buf) return TAWC_ENOMEM;
		long rv;
		if (cmd == SETALL) {
			rv = tawc_copy_from_guest(buf, bytes, gp) < 0
				? TAWC_EFAULT
				: tawcroot_ipc_call(IPC_OP_SEMCTL, a, buf, bytes,
						    0, 0, &rep, 0);
		} else {
			rv = tawcroot_ipc_call(IPC_OP_SEMCTL, a, 0, 0, buf,
					       bytes, &rep, 0);
			if (rv >= 0 && tawc_copy_to_guest(gp, buf, bytes) < 0)
				rv = TAWC_EFAULT;
		}
		arr_put(sc, buf, bytes ? bytes : 1);
		return rv;
	}
	}
	/* GETVAL, GETPID, GETNCNT, GETZCNT, IPC_RMID, and anything the
	 * broker refuses. */
	return tawcroot_ipc_call(IPC_OP_SEMCTL, a, 0, 0, 0, 0, &rep, 0);
}

/* ---------- SysV shm ---------- */

/* This process's attaches, for shmdt and for re-registration in a fork
 * child. A guest munmap of an attach isn't seen (munmap isn't
 * trapped): it stays counted until shmdt or exit. */
#define N_ATTACH 256
static struct {
	uintptr_t addr;
	size_t len;
	int id;
} g_att[N_ATTACH];
static int g_att_lock;

static void att_lock(void)
{
	while (__atomic_exchange_n(&g_att_lock, 1, __ATOMIC_ACQUIRE))
		(void)TAWC_RAW(TAWC_SYS_futex, (long)&g_att_lock, 128, 1, 0, 0,
			       0);
}

static void att_unlock(void)
{
	__atomic_store_n(&g_att_lock, 0, __ATOMIC_RELEASE);
	(void)TAWC_RAW(TAWC_SYS_futex, (long)&g_att_lock, 128 | 1, 1, 0, 0, 0);
}

size_t tawcroot_ipc_shm_attached_ids(int *out, size_t cap)
{
	size_t n = 0;
	for (int i = 0; i < N_ATTACH; i++) {
		if (!g_att[i].addr) continue;
		if (!out) { n++; continue; }
		if (n == cap) break;
		out[n++] = g_att[i].id;
	}
	return n;
}

void tawcroot_ipc_shm_forget_all(void)
{
	g_att_lock = 0;
	for (int i = 0; i < N_ATTACH; i++) g_att[i].addr = 0;
}

/* A fork child: a parent thread may have held the table's lock. */
static void shm_after_fork(void)
{
	if (g_att_lock) g_att_lock = 0;
}

static long handle_shmget(const tawcroot_syscall_args *args, ucontext_t *uc)
{
	(void)uc;
	const int64_t a[6] = { (int)args->a, (long)(size_t)args->b,
			       (int)args->c, 0, 0, 0 };
	struct ipc_rep rep;
	return tawcroot_ipc_call(IPC_OP_SHMGET, a, 0, 0, 0, 0, &rep, 0);
}

#define SHM_RDONLY_ 010000
#define SHM_RND_    020000
#define SHM_REMAP_  040000
#define SHM_EXEC_   0100000

static void shm_undo_attach(long id)
{
	const int64_t a[6] = { id, 0, 0, 0, 0, 0 };
	struct ipc_rep rep;
	(void)tawcroot_ipc_call(IPC_OP_SHMDT, a, 0, 0, 0, 0, &rep, 0);
}

static long handle_shmat(const tawcroot_syscall_args *args, ucontext_t *uc)
{
	(void)uc;
	long id = (int)args->a, flags = (int)args->c;
	uintptr_t addr = (uintptr_t)args->b;
	uintptr_t lba = tawcroot_host_page_size();
	if (addr) {
		if (flags & SHM_RND_) addr &= ~(lba - 1);
		else if (addr & (lba - 1)) return TAWC_EINVAL;
	} else if (flags & SHM_REMAP_) {
		return TAWC_EINVAL;
	}
	const int64_t a[6] = { id, flags, 0, 0, 0, 0 };
	struct ipc_rep rep;
	int64_t size = 0;
	int fd = -1;
	long rv = tawcroot_ipc_call(IPC_OP_SHMAT, a, 0, 0, &size, sizeof size,
				    &rep, &fd);
	if (rv < 0) return rv;
	if (fd < 0) return TAWC_ENOMEM;
	int prot = (flags & SHM_RDONLY_) ? 1 : 3;
	if (flags & SHM_EXEC_) prot |= 4;
	int mflags = 0x01; /* MAP_SHARED */
	if (addr) mflags |= (flags & SHM_REMAP_) ? 0x10 : 0x100000;
	long m = tawc_mmap((void *)addr, (size_t)size, prot, mflags, fd, 0);
	tawc_close(fd);
	/* MAP_FIXED_NOREPLACE predates nothing we rely on, but a kernel
	 * that ignores it takes it as a hint. */
	if (m >= 0 && addr && (uintptr_t)m != addr) {
		tawc_munmap((void *)m, (size_t)size);
		m = TAWC_EINVAL;
	}
	if (m == TAWC_EEXIST) m = TAWC_EINVAL;
	if (m < 0 && m > -4096) {
		shm_undo_attach(id);
		return m;
	}
	att_lock();
	int slot = -1;
	for (int i = 0; i < N_ATTACH; i++)
		if (!g_att[i].addr) { slot = i; break; }
	if (slot >= 0) {
		g_att[slot].addr = (uintptr_t)m;
		g_att[slot].len = (size_t)size;
		g_att[slot].id = (int)id;
	}
	att_unlock();
	if (slot < 0) {
		tawc_munmap((void *)m, (size_t)size);
		shm_undo_attach(id);
		return TAWC_ENOMEM;
	}
	return m;
}

static long handle_shmdt(const tawcroot_syscall_args *args, ucontext_t *uc)
{
	(void)uc;
	uintptr_t addr = (uintptr_t)args->a;
	att_lock();
	int slot = -1;
	for (int i = 0; i < N_ATTACH; i++)
		if (g_att[i].addr && g_att[i].addr == addr) { slot = i; break; }
	size_t len = 0;
	int id = 0;
	if (slot >= 0) {
		len = g_att[slot].len;
		id = g_att[slot].id;
		g_att[slot].addr = 0;
	}
	att_unlock();
	if (slot < 0) return TAWC_EINVAL;
	tawc_munmap((void *)addr, len);
	shm_undo_attach(id);
	return 0;
}

static long handle_shmctl(const tawcroot_syscall_args *args, ucontext_t *uc)
{
	(void)uc;
	long cmd = (int)args->b;
	void *gp = (void *)(uintptr_t)args->c;
	const int64_t a[6] = { (int)args->a, cmd, 0, 0, 0, 0 };
	struct ipc_rep rep;
	switch (cmd) {
	case IPC_STAT: case SHM_STAT: case SHM_STAT_ANY:
	case IPC_INFO: case SHM_INFO: {
		union {
			struct shmid64_ds ds;
			struct shminfo64 si;
			struct shm_info in;
		} o;
		size_t ol = cmd == IPC_INFO ? sizeof o.si
			  : cmd == SHM_INFO ? sizeof o.in : sizeof o.ds;
		long rv = tawcroot_ipc_call(IPC_OP_SHMCTL, a, 0, 0, &o, sizeof o,
					    &rep, 0);
		if (rv >= 0 && tawc_copy_to_guest(gp, &o, ol) < 0)
			return TAWC_EFAULT;
		return rv;
	}
	case IPC_SET: {
		struct shmid64_ds ds;
		if (tawc_copy_from_guest(&ds, sizeof ds, gp) < 0)
			return TAWC_EFAULT;
		return tawcroot_ipc_call(IPC_OP_SHMCTL, a, &ds, sizeof ds, 0, 0,
					 &rep, 0);
	}
	}
	return tawcroot_ipc_call(IPC_OP_SHMCTL, a, 0, 0, 0, 0, &rep, 0);
}

/* ---------- fork ---------- */

/* A fork-like clone (no CLONE_VM) is trapped so that the child passes
 * through here before any guest code: it drops the copies of its
 * parent's broker connection, wake fds and handoff slots, and resets
 * locks a parent thread may have held at the fork. A plain fork runs
 * in the handler (the child returns through this frame). One with a
 * stack of its own, or CLONE_VFORK (the parent waits for the child's
 * exec), is a handoff: the child resumes on its stack, the parent's
 * wait answers signals. */
#define CLONE_FILES_ 0x400

static void child_reset(int parent_tid, long flags)
{
	tawcroot_handoff_fork_child(parent_tid);
	tawcroot_socket_after_fork();
	tawcroot_shm_after_fork();
	shm_after_fork();
	tawcroot_ipc_after_fork(!!(flags & CLONE_FILES_));
}

static long clone_post(ucontext_t *uc, long rv,
		       const tawcroot_syscall_args *orig, void *scratch,
		       size_t len)
{
	(void)scratch;
	(void)len;
	if (rv != 0) return rv;
	child_reset(tawcroot_handoff_finishing_tid(),
		    orig->nr == TAWC_SYS_clone ? orig->a : 0);
	if (orig->nr == TAWC_SYS_clone && orig->b)
		tawcroot_arch_set_sp(uc, (uintptr_t)orig->b);
	return 0;
}

#define CLONE_VFORK_ 0x4000

static long clone_handoff(ucontext_t *uc, const long a[6])
{
	if (a[1] || (a[0] & CLONE_VFORK_)) {
		long rv = tawcroot_handoff(uc, TAWC_SYS_clone, a,
					   TAWC_HANDOFF_POST_CLONE, 0, 0);
		/* No slot: a new stack can't run here. */
		if (rv != TAWC_EAGAIN || a[1]) return rv;
	}
	int tid = (int)TAWC_RAW(TAWC_SYS_gettid, 0, 0, 0, 0, 0, 0);
	long rv = TAWC_RAW(TAWC_SYS_clone, a[0], a[1], a[2], a[3], a[4], a[5]);
	if (rv == 0) child_reset(tid, a[0]);
	return rv;
}

static long handle_clone(const tawcroot_syscall_args *args, ucontext_t *uc)
{
	const long a[6] = { args->a, args->b, args->c, args->d, args->e,
			    args->f };
	return clone_handoff(uc, a);
}

#if defined(__x86_64__)
static long handle_fork(const tawcroot_syscall_args *args, ucontext_t *uc)
{
	(void)args;
	const long a[6] = { 17 /* SIGCHLD */, 0, 0, 0, 0, 0 };
	return clone_handoff(uc, a);
}
#endif

void tawcroot_ipc_register(void)
{
	tawcroot_dispatch_install(TAWC_SYS_msgget, handle_msgget);
	tawcroot_dispatch_install(TAWC_SYS_msgsnd, handle_msgsnd);
	tawcroot_dispatch_install(TAWC_SYS_msgrcv, handle_msgrcv);
	tawcroot_dispatch_install(TAWC_SYS_msgctl, handle_msgctl);
	tawcroot_handoff_register_post(TAWC_HANDOFF_POST_MSGSND, msgsnd_post);
	tawcroot_handoff_register_post(TAWC_HANDOFF_POST_MSGRCV, msgrcv_post);

	tawcroot_dispatch_install(TAWC_SYS_semget, handle_semget);
	tawcroot_dispatch_install(TAWC_SYS_semop, handle_semop);
	tawcroot_dispatch_install(TAWC_SYS_semtimedop, handle_semop);
	tawcroot_dispatch_install(TAWC_SYS_semctl, handle_semctl);
	tawcroot_handoff_register_post(TAWC_HANDOFF_POST_SEMOP, semop_post);

	tawcroot_dispatch_install(TAWC_SYS_shmget, handle_shmget);
	tawcroot_dispatch_install(TAWC_SYS_shmat, handle_shmat);
	tawcroot_dispatch_install(TAWC_SYS_shmdt, handle_shmdt);
	tawcroot_dispatch_install(TAWC_SYS_shmctl, handle_shmctl);

	tawcroot_dispatch_install(TAWC_SYS_clone, handle_clone);
	tawcroot_dispatch_trap_if(TAWC_SYS_clone, TAWC_TRAP_ARG_BITS_CLEAR, 0,
				  CLONE_VM_);
#if defined(__x86_64__)
	tawcroot_dispatch_install(TAWC_SYS_fork, handle_fork);
#endif
	tawcroot_handoff_register_post(TAWC_HANDOFF_POST_CLONE, clone_post);
}
