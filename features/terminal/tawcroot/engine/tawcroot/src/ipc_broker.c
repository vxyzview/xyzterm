/* The IPC broker (include/ipc.h, notes/tawcroot/ipc-broker.md).
 *
 * One single-threaded process per rootfs, running tawcroot code only.
 * It owns every SysV object and POSIX shm name of the rootfs and
 * answers each request at once; nothing ever blocks it on a client.
 *
 * Clients are grouped by process (the SO_PEERCRED tgid of each
 * connection): a process with no connection left has exited, which is
 * when its SEM_UNDO adjustments are applied and its SysV shm attaches
 * dropped. A waiter registers its thread's wake eventfd with the
 * object it waits on; any change to that object writes the eventfd and
 * drops the registration, and the waiter retries.
 *
 * Exits once it has no connection and no object. Memory comes from
 * mmap and is never returned: the process is short-lived. */

#include <stddef.h>
#include <stdint.h>

#include <linux/ipc.h>
#include <linux/msg.h>
#include <linux/sem.h>
#include <linux/shm.h>
#include <asm/msgbuf.h>
#include <asm/sembuf.h>
#include <asm/shmbuf.h>

#include <sys/stat.h>

#include "errno_neg.h"
#include "io.h"
#include "ipc.h"
#include "raw_sys.h"
#include "stack_budget.h"
#include "sysnr.h"
#include "tawc_uapi.h"

/* Never on a guest stack. */
TAWCROOT_FRAME_CAP_EXEMPT

#define B_PROT  0x3          /* PROT_READ | PROT_WRITE */
#define B_MAP   0x4022       /* MAP_PRIVATE | MAP_ANONYMOUS | MAP_NORESERVE */
#define B_CLOEXEC 02000000
#define B_NONBLOCK 04000
#define MSG_DONTWAIT_ 0x40
#define MSG_NOSIGNAL_ 0x4000
#define MSG_CMSG_CLOEXEC_ 0x40000000
#define SOL_SOCKET_ 1
#define SO_PEERCRED_ 17
#define SCM_RIGHTS_ 1
#define EPOLLIN_ 1
#define EPOLLHUP_ 0x10
#define EPOLLERR_ 0x8
#define CLOCK_REALTIME_ 0

/* struct epoll_event: packed on x86_64 only. */
struct b_epev {
	uint32_t events;
	uint64_t data;
}
#if defined(__x86_64__)
__attribute__((packed))
#endif
;

/* ---------- memory ---------- */

static void *map(size_t n)
{
	long p = tawc_mmap(0, n, B_PROT, B_MAP, -1, 0);
	if (p < 0 && p > -4096) {
		tawc_io_str("tawcroot-ipc: out of memory\n");
		tawc_exit_group(70);
	}
	return (void *)p;
}

/* Size classes 32 B .. 128 KiB, free lists; a header word keeps the
 * class. Larger blocks are their own mappings. */
#define N_CLASSES 13
static void *g_free[N_CLASSES];
static char *g_chunk, *g_chunk_end;

static int class_of(size_t n)
{
	size_t c = 32;
	for (int i = 0; i < N_CLASSES; i++, c <<= 1)
		if (n <= c) return i;
	return -1;
}

static void *b_alloc(size_t n)
{
	n += 16;
	int c = class_of(n);
	if (c < 0) {
		size_t sz = (n + 4095) & ~(size_t)4095;
		uint64_t *h = map(sz);
		h[0] = 0xffffffffffffffffULL;
		h[1] = sz;
		return h + 2;
	}
	uint64_t *h;
	if (g_free[c]) {
		h = g_free[c];
		g_free[c] = *(void **)(h + 2);
	} else {
		size_t sz = (size_t)32 << c;
		if (!g_chunk || (size_t)(g_chunk_end - g_chunk) < sz) {
			size_t chunk = sz > (1u << 20) ? sz : (1u << 20);
			g_chunk = map(chunk);
			g_chunk_end = g_chunk + chunk;
		}
		h = (uint64_t *)g_chunk;
		g_chunk += sz;
	}
	h[0] = (uint64_t)c;
	return h + 2;
}

static void b_free(void *p)
{
	if (!p) return;
	uint64_t *h = (uint64_t *)p - 2;
	if (h[0] == 0xffffffffffffffffULL) {
		tawc_munmap(h, (size_t)h[1]);
		return;
	}
	int c = (int)h[0];
	*(void **)(h + 2) = g_free[c];
	g_free[c] = h;
}

static void bzero_(void *p, size_t n)
{
	volatile unsigned char *d = p;
	while (n--) *d++ = 0;
}

static void bcopy_(void *d, const void *s, size_t n)
{
	unsigned char *dd = d;
	const unsigned char *ss = s;
	while (n--) *dd++ = *ss++;
}

/* ---------- time ---------- */

static long now_sec(void)
{
	struct { long s, ns; } ts = { 0, 0 };
	TAWC_RAW(TAWC_SYS_clock_gettime, CLOCK_REALTIME_, (long)&ts, 0, 0, 0,
		 0);
	return ts.s;
}

/* ---------- processes and connections ---------- */

#define WAKE_SLOTS 32
#define MAX_CONNS  4096
#define MAX_PROCS  4096

enum { K_NONE, K_MSQ_SND, K_MSQ_RCV, K_SEM, K_COUNT };

struct wake {
	int efd;          /* -1: unregistered */
	int kind, idx;    /* what it waits on; K_NONE when not waiting */
};

struct conn {
	int used;
	int fd;
	int tgid;
	struct wake w[WAKE_SLOTS];
};

struct undo {             /* SEM_UNDO adjustment of one semaphore */
	struct undo *next;
	int idx;              /* set index */
	uint16_t seq;
	int num;
	int adj;
};

struct proc {
	int used;
	int tgid;
	int nconn;
	struct undo *undos;
};

static struct conn *g_conns;   /* [MAX_CONNS], by slot */
static struct proc *g_procs;   /* [MAX_PROCS] */
static int g_nconns;
static int g_conn_hi;      /* slots below this may be in use */
static long g_nobjects;
static int g_epfd, g_listen = -1;
static int g_served;       /* a client has connected */

static struct proc *proc_find(int tgid, int create)
{
	struct proc *free = 0;
	for (int i = 0; i < MAX_PROCS; i++) {
		if (g_procs[i].used && g_procs[i].tgid == tgid)
			return &g_procs[i];
		if (!g_procs[i].used && !free) free = &g_procs[i];
	}
	if (!create || !free) return 0;
	bzero_(free, sizeof *free);
	free->used = 1;
	free->tgid = tgid;
	return free;
}

/* Wake every waiter on (kind, idx). kind K_NONE: all kinds of idx's
 * object family are handled by the callers. */
static void wake_all(int kind, int idx)
{
	static const uint64_t one = 1;
	for (int i = 0; i < g_conn_hi; i++) {
		struct conn *c = &g_conns[i];
		if (!c->used) continue;
		for (int s = 0; s < WAKE_SLOTS; s++) {
			struct wake *w = &c->w[s];
			if (w->kind != kind || w->idx != idx) continue;
			w->kind = K_NONE;
			if (w->efd >= 0)
				(void)tawc_write(w->efd, &one, sizeof one);
		}
	}
}

/* Register the waiter's slot; without one the client polls. */
static long wait_on(struct conn *c, long slot, int kind, int idx)
{
	if (slot >= 0 && slot < WAKE_SLOTS && c->w[slot].efd >= 0) {
		c->w[slot].kind = kind;
		c->w[slot].idx = idx;
	}
	return IPC_WOULD_BLOCK;
}

/* ---------- common object bookkeeping ---------- */

struct kperm {
	int32_t  key;
	uint32_t uid, gid, cuid, cgid;
	uint32_t mode;     /* low 9 bits + SHM_DEST/SHM_LOCKED */
	uint16_t seq;
};

struct caller {
	int tgid;
	uint32_t euid, egid;
};

static int capable(const struct caller *cl) { return cl->euid == 0; }

/* ipcperms(): `flag` holds the requested S_IRWXUGO-style bits. */
static int perm_ok(const struct caller *cl, const struct kperm *p, int flag)
{
	int requested = ((flag >> 6) | (flag >> 3) | flag) & 7;
	int granted = (int)p->mode;
	if (cl->euid == p->uid || cl->euid == p->cuid)
		granted >>= 6;
	else if (cl->egid == p->gid || cl->egid == p->cgid)
		granted >>= 3;
	return !(requested & ~granted & 7) || capable(cl);
}

static int owner_ok(const struct caller *cl, const struct kperm *p)
{
	return cl->euid == p->uid || cl->euid == p->cuid || capable(cl);
}

static void perm_init(struct kperm *p, const struct caller *cl, int key,
		      int flags)
{
	p->key = key;
	p->uid = p->cuid = cl->euid;
	p->gid = p->cgid = cl->egid;
	p->mode = (uint32_t)flags & 0777;
}

static void perm_out(struct ipc64_perm *o, const struct kperm *p)
{
	bzero_(o, sizeof *o);
	o->key = p->key;
	o->uid = p->uid;
	o->gid = p->gid;
	o->cuid = p->cuid;
	o->cgid = p->cgid;
	o->mode = (__kernel_mode_t)p->mode;
	o->seq = p->seq;
}

/* ipc_update_perm: (uid_t)-1 / (gid_t)-1 are invalid ids. */
static int perm_valid(const struct ipc64_perm *in)
{
	return in->uid != 0xffffffffu && in->gid != 0xffffffffu;
}

static void perm_set(struct kperm *p, const struct ipc64_perm *in)
{
	p->uid = in->uid;
	p->gid = in->gid;
	p->mode = (p->mode & ~0777u) | (in->mode & 0777u);
}

static long make_id(int idx, uint16_t seq) { return (long)seq * IPC_MNI + idx; }

/* Shared id lookup over a table of objects whose first member is
 * `int used` and that embed `struct kperm perm` at `perm_off`. */
#define LOOKUP(tab, id, retry)                                          \
	({                                                              \
		long id_ = (id), r_;                                    \
		if (id_ < 0) r_ = TAWC_EINVAL;                         \
		else {                                                  \
			long ix_ = id_ % IPC_MNI;                        \
			if (!(tab)[ix_].used ||                         \
			    (tab)[ix_].perm.seq != (uint16_t)(id_ / IPC_MNI)) \
				r_ = (retry) ? TAWC_EIDRM : TAWC_EINVAL;\
			else r_ = ix_;                                  \
		}                                                       \
		r_;                                                     \
	})

/* ---------- message queues ---------- */

struct msg {
	struct msg *next;
	long mtype;
	size_t len;
	char text[];
};

struct msq {
	int used;
	struct kperm perm;
	long stime, rtime, ctime;
	unsigned long cbytes, qnum, qbytes;
	int lspid, lrpid;
	struct msg *head, *tail;
};

static struct msq *g_msq;  /* [IPC_MNI] */
static uint16_t g_msq_seq;

static void msq_free(int ix)
{
	struct msq *q = &g_msq[ix];
	for (struct msg *m = q->head; m;) {
		struct msg *n = m->next;
		b_free(m);
		m = n;
	}
	q->used = 0;
	g_nobjects--;
	wake_all(K_MSQ_SND, ix);
	wake_all(K_MSQ_RCV, ix);
}

static long msgget(const struct caller *cl, long key, long flags)
{
	int k = (int)key;
	if (k != IPC_PRIVATE) {
		for (int i = 0; i < IPC_MNI; i++) {
			struct msq *q = &g_msq[i];
			if (!q->used || q->perm.key != k) continue;
			if ((flags & IPC_CREAT) && (flags & IPC_EXCL))
				return TAWC_EEXIST;
			if (!perm_ok(cl, &q->perm, (int)flags & 0777))
				return TAWC_EACCES;
			return make_id(i, q->perm.seq);
		}
		if (!(flags & IPC_CREAT)) return TAWC_ENOENT;
	}
	for (int i = 0; i < IPC_MSGMNI; i++) {
		struct msq *q = &g_msq[i];
		if (q->used) continue;
		bzero_(q, sizeof *q);
		q->used = 1;
		perm_init(&q->perm, cl, k, (int)flags);
		q->perm.seq = g_msq_seq++;
		q->qbytes = IPC_MSGMNB;
		q->ctime = now_sec();
		g_nobjects++;
		return make_id(i, q->perm.seq);
	}
	return TAWC_ENOSPC;
}

static long msgsnd(struct conn *c, const struct caller *cl,
		   const struct ipc_req *rq, const char *data)
{
	long id = rq->a[0], flags = rq->a[1], slot = rq->a[2];
	int retry = (int)rq->a[5];
	if (rq->data_len < sizeof(long)) return TAWC_EINVAL;
	size_t len = rq->data_len - sizeof(long);
	long mtype;
	bcopy_(&mtype, data, sizeof mtype);
	if (len > IPC_MSGMAX || id < 0) return TAWC_EINVAL;
	if (mtype < 1) return TAWC_EINVAL;
	long ix = LOOKUP(g_msq, id, retry);
	if (ix < 0) return ix;
	struct msq *q = &g_msq[ix];
	if (!perm_ok(cl, &q->perm, 0222)) return TAWC_EACCES;
	if (len + q->cbytes > q->qbytes || 1 + q->qnum > q->qbytes) {
		if (flags & IPC_NOWAIT) return TAWC_EAGAIN;
		return wait_on(c, slot, K_MSQ_SND, (int)ix);
	}
	struct msg *m = b_alloc(sizeof *m + len);
	m->next = 0;
	m->mtype = mtype;
	m->len = len;
	bcopy_(m->text, data + sizeof(long), len);
	if (q->tail) q->tail->next = m;
	else q->head = m;
	q->tail = m;
	q->cbytes += len;
	q->qnum++;
	q->lspid = cl->tgid;
	q->stime = now_sec();
	wake_all(K_MSQ_RCV, (int)ix);
	return 0;
}

#define MSG_NOERROR_ 010000
#define MSG_EXCEPT_  020000
#define MSG_COPY_    040000

static long msgrcv(struct conn *c, const struct caller *cl,
		   const struct ipc_req *rq, char *out, size_t *out_len)
{
	long id = rq->a[0], size = rq->a[1], type = rq->a[2];
	long flags = rq->a[3], slot = rq->a[4];
	int retry = (int)rq->a[5];
	if (id < 0 || size < 0) return TAWC_EINVAL;
	if (flags & MSG_COPY_) {
		if ((flags & MSG_EXCEPT_) || !(flags & IPC_NOWAIT))
			return TAWC_EINVAL;
	}
	long ix = LOOKUP(g_msq, id, retry);
	if (ix < 0) return ix;
	struct msq *q = &g_msq[ix];
	if (!perm_ok(cl, &q->perm, 0444)) return TAWC_EACCES;

	struct msg *found = 0, *prev_found = 0, *prev = 0;
	long n = 0;
	for (struct msg *m = q->head; m; prev = m, m = m->next, n++) {
		int hit;
		if (flags & MSG_COPY_) hit = n == type;
		else if (type == 0) hit = 1;
		else if (type > 0)
			hit = (flags & MSG_EXCEPT_) ? m->mtype != type
						    : m->mtype == type;
		else    /* type < 0, LONG_MIN included: mtype >= 1 */
			hit = (unsigned long)m->mtype <=
				      0UL - (unsigned long)type &&
			      (!found || m->mtype < found->mtype);
		if (!hit) continue;
		if (type < 0 && !(flags & MSG_COPY_)) {
			found = m;
			prev_found = prev;
			continue;    /* keep looking for a lower mtype */
		}
		found = m;
		prev_found = prev;
		break;
	}
	if (!found) {
		if (flags & IPC_NOWAIT) return TAWC_ENOMSG;
		return wait_on(c, slot, K_MSQ_RCV, (int)ix);
	}
	if ((long)found->len > size && !(flags & MSG_NOERROR_))
		return TAWC_E2BIG;
	/* copy_msg: a copy never truncates. */
	if ((flags & MSG_COPY_) && (long)found->len > size)
		return TAWC_EINVAL;
	size_t take = (long)found->len > size ? (size_t)size : found->len;
	bcopy_(out, &found->mtype, sizeof(long));
	bcopy_(out + sizeof(long), found->text, take);
	*out_len = sizeof(long) + take;
	if (flags & MSG_COPY_) return (long)take;
	if (prev_found) prev_found->next = found->next;
	else q->head = found->next;
	if (q->tail == found) q->tail = prev_found;
	q->cbytes -= found->len;
	q->qnum--;
	q->lrpid = cl->tgid;
	q->rtime = now_sec();
	b_free(found);
	wake_all(K_MSQ_SND, (int)ix);
	return (long)take;
}

static int max_used(const void *tab, size_t stride)
{
	int m = -1;
	for (int i = 0; i < IPC_MNI; i++)
		if (*(const int *)((const char *)tab + (size_t)i * stride))
			m = i;
	return m;
}

static long msgctl(const struct caller *cl, const struct ipc_req *rq,
		   const char *data, char *out, size_t *out_len)
{
	long id = rq->a[0];
	long cmd = rq->a[1];
	/* 64-bit kernels take no IPC_64 flag (EINVAL as an unknown cmd). */
	if (id < 0 || cmd < 0) return TAWC_EINVAL;
	if (cmd == IPC_INFO || cmd == MSG_INFO) {
		struct msginfo mi;
		bzero_(&mi, sizeof mi);
		mi.msgmni = IPC_MSGMNI;
		mi.msgmax = IPC_MSGMAX;
		mi.msgmnb = IPC_MSGMNB;
		mi.msgssz = 16;
		mi.msgseg = 0xffff;
		if (cmd == MSG_INFO) {
			int nq = 0, nm = 0, nb = 0;
			for (int i = 0; i < IPC_MNI; i++) {
				if (!g_msq[i].used) continue;
				nq++;
				nm += (int)g_msq[i].qnum;
				nb += (int)g_msq[i].cbytes;
			}
			mi.msgpool = nq;
			mi.msgmap = nm;
			mi.msgtql = nb;
		} else {
			/* MSGPOOL, MSGMAP, MSGTQL (uapi/linux/msg.h) */
			mi.msgpool = IPC_MSGMNI * IPC_MSGMNB / 1024;
			mi.msgmap = IPC_MSGMNB;
			mi.msgtql = IPC_MSGMNB;
		}
		bcopy_(out, &mi, sizeof mi);
		*out_len = sizeof mi;
		int m = max_used(g_msq, sizeof *g_msq);
		return m < 0 ? 0 : m;
	}
	long ix;
	if (cmd == MSG_STAT || cmd == MSG_STAT_ANY) {
		if (id < 0 || id >= IPC_MNI || !g_msq[id].used)
			return TAWC_EINVAL;
		ix = id;
	} else {
		ix = LOOKUP(g_msq, id, 0);
		if (ix < 0) return ix;
	}
	struct msq *q = &g_msq[ix];
	switch (cmd) {
	case IPC_STAT:
	case MSG_STAT:
	case MSG_STAT_ANY: {
		if (cmd != MSG_STAT_ANY && !perm_ok(cl, &q->perm, 0444))
			return TAWC_EACCES;
		struct msqid64_ds ds;
		bzero_(&ds, sizeof ds);
		perm_out(&ds.msg_perm, &q->perm);
		ds.msg_stime = q->stime;
		ds.msg_rtime = q->rtime;
		ds.msg_ctime = q->ctime;
		ds.msg_cbytes = q->cbytes;
		ds.msg_qnum = q->qnum;
		ds.msg_qbytes = q->qbytes;
		ds.msg_lspid = q->lspid;
		ds.msg_lrpid = q->lrpid;
		bcopy_(out, &ds, sizeof ds);
		*out_len = sizeof ds;
		return cmd == IPC_STAT ? 0 : make_id((int)ix, q->perm.seq);
	}
	case IPC_SET: {
		if (rq->data_len < sizeof(struct msqid64_ds)) return TAWC_EFAULT;
		struct msqid64_ds ds;
		bcopy_(&ds, data, sizeof ds);
		if (!owner_ok(cl, &q->perm)) return TAWC_EPERM;
		if (!perm_valid(&ds.msg_perm)) return TAWC_EINVAL;
		if (ds.msg_qbytes > IPC_MSGMNB && !capable(cl))
			return TAWC_EPERM;
		q->qbytes = ds.msg_qbytes;
		perm_set(&q->perm, &ds.msg_perm);
		q->ctime = now_sec();
		wake_all(K_MSQ_SND, (int)ix);
		wake_all(K_MSQ_RCV, (int)ix);
		return 0;
	}
	case IPC_RMID:
		if (!owner_ok(cl, &q->perm)) return TAWC_EPERM;
		msq_free((int)ix);
		return 0;
	}
	return TAWC_EINVAL;
}

/* ---------- semaphores ---------- */

struct semval {
	int32_t val;
	int32_t pid;
};

struct semset {
	int used;
	struct kperm perm;
	long otime, ctime;
	int nsems;
	struct semval *sems;
};

static struct semset *g_sem;   /* [IPC_MNI] */
static uint16_t g_sem_seq;
static long g_sem_total;

struct ksembuf {
	uint16_t num;
	int16_t  op;
	int16_t  flg;
};
#define SEM_UNDO_ 0x1000

static void sem_free(int ix)
{
	struct semset *ss = &g_sem[ix];
	b_free(ss->sems);
	g_sem_total -= ss->nsems;
	ss->used = 0;
	g_nobjects--;
	wake_all(K_SEM, ix);
}

static long semget(const struct caller *cl, long key, long nsems, long flags)
{
	int k = (int)key;
	if (nsems < 0 || nsems > IPC_SEMMSL) return TAWC_EINVAL;
	if (k != IPC_PRIVATE) {
		for (int i = 0; i < IPC_MNI; i++) {
			struct semset *ss = &g_sem[i];
			if (!ss->used || ss->perm.key != k) continue;
			if ((flags & IPC_CREAT) && (flags & IPC_EXCL))
				return TAWC_EEXIST;
			if (!perm_ok(cl, &ss->perm, (int)flags & 0777))
				return TAWC_EACCES;
			if (nsems > ss->nsems) return TAWC_EINVAL;
			return make_id(i, ss->perm.seq);
		}
		if (!(flags & IPC_CREAT)) return TAWC_ENOENT;
	}
	if (nsems == 0) return TAWC_EINVAL;
	if (g_sem_total + nsems > IPC_SEMMNS) return TAWC_ENOSPC;
	for (int i = 0; i < IPC_SEMMNI; i++) {
		struct semset *ss = &g_sem[i];
		if (ss->used) continue;
		bzero_(ss, sizeof *ss);
		ss->sems = b_alloc(sizeof *ss->sems * (size_t)nsems);
		bzero_(ss->sems, sizeof *ss->sems * (size_t)nsems);
		ss->used = 1;
		ss->nsems = (int)nsems;
		perm_init(&ss->perm, cl, k, (int)flags);
		ss->perm.seq = g_sem_seq++;
		ss->ctime = now_sec();
		g_sem_total += nsems;
		g_nobjects++;
		return make_id(i, ss->perm.seq);
	}
	return TAWC_ENOSPC;
}

/* The SEM_UNDO record of (process, set, sem), created on demand. */
static struct undo *undo_find(struct proc *p, int ix, int num, int create)
{
	for (struct undo *u = p->undos; u; u = u->next)
		if (u->idx == ix && u->seq == g_sem[ix].perm.seq && u->num == num)
			return u;
	if (!create) return 0;
	struct undo *u = b_alloc(sizeof *u);
	u->idx = ix;
	u->seq = g_sem[ix].perm.seq;
	u->num = num;
	u->adj = 0;
	u->next = p->undos;
	p->undos = u;
	return u;
}

/* Drop every process's adjustment for `num` of set `ix` (-1: all). */
static void undo_clear(int ix, int num)
{
	for (int i = 0; i < MAX_PROCS; i++) {
		if (!g_procs[i].used) continue;
		for (struct undo *u = g_procs[i].undos; u; u = u->next)
			if (u->idx == ix && u->seq == g_sem[ix].perm.seq &&
			    (num < 0 || u->num == num))
				u->adj = 0;
	}
}

static long semop_(struct conn *c, const struct caller *cl,
		   const struct ipc_req *rq, const char *data)
{
	long id = rq->a[0], nsops = rq->a[1], slot = rq->a[2];
	int retry = (int)rq->a[5];
	if (nsops < 1 || id < 0) return TAWC_EINVAL;
	if (nsops > IPC_SEMOPM) return TAWC_E2BIG;
	if (rq->data_len != (size_t)nsops * sizeof(struct ksembuf))
		return TAWC_EINVAL;
	struct ksembuf sops[IPC_SEMOPM];
	bcopy_(sops, data, rq->data_len);
	long ix = LOOKUP(g_sem, id, retry);
	if (ix < 0) return ix;
	struct semset *ss = &g_sem[ix];
	int alter = 0, undo = 0;
	for (long i = 0; i < nsops; i++) {
		if (sops[i].num >= ss->nsems) return TAWC_EFBIG;
		if (sops[i].op) alter = 1;
		if (sops[i].flg & SEM_UNDO_) undo = 1;
	}
	if (!perm_ok(cl, &ss->perm, alter ? 0222 : 0444)) return TAWC_EACCES;
	struct proc *p = undo ? proc_find(cl->tgid, 0) : 0;
	if (undo && !p) return TAWC_ENOMEM;

	/* All or nothing: try on a copy of the touched values. */
	int32_t vals[IPC_SEMOPM];
	for (long i = 0; i < nsops; i++) vals[i] = ss->sems[sops[i].num].val;
	for (long i = 0; i < nsops; i++) {
		/* Earlier ops on the same sem in this call count. */
		int32_t v = ss->sems[sops[i].num].val;
		for (long j = 0; j < i; j++)
			if (sops[j].num == sops[i].num) v = vals[j];
		long nv = (long)v + sops[i].op;
		int block = (sops[i].op == 0 && v != 0) ||
			    (sops[i].op < 0 && nv < 0);
		if (block) {
			if (sops[i].flg & IPC_NOWAIT) return TAWC_EAGAIN;
			return wait_on(c, slot, K_SEM, (int)ix);
		}
		if (nv > IPC_SEMVMX) return TAWC_ERANGE;
		if (sops[i].flg & SEM_UNDO_) {
			struct undo *u = undo_find(p, (int)ix, sops[i].num, 0);
			long adj = (u ? u->adj : 0) - sops[i].op;
			for (long j = 0; j < i; j++)
				if (sops[j].num == sops[i].num &&
				    (sops[j].flg & SEM_UNDO_))
					adj -= sops[j].op;
			if (adj < -IPC_SEMAEM - 1 || adj > IPC_SEMAEM)
				return TAWC_ERANGE;
		}
		vals[i] = (int32_t)nv;
	}
	for (long i = 0; i < nsops; i++) {
		struct semval *sv = &ss->sems[sops[i].num];
		sv->val = vals[i];
		sv->pid = cl->tgid;
		if (sops[i].flg & SEM_UNDO_)
			undo_find(p, (int)ix, sops[i].num, 1)->adj -= sops[i].op;
	}
	ss->otime = now_sec();
	if (alter) wake_all(K_SEM, (int)ix);
	return 0;
}

/* Waiters on set `ix` blocked for sem `num`: by increase (op < 0) or
 * for zero. A waiter's blocking op is not kept; the broker counts the
 * registered waiters of the set instead, the closest it can know. */
static long sem_waiters(int ix)
{
	long n = 0;
	for (int i = 0; i < g_conn_hi; i++) {
		if (!g_conns[i].used) continue;
		for (int s = 0; s < WAKE_SLOTS; s++)
			n += g_conns[i].w[s].kind == K_SEM &&
			     g_conns[i].w[s].idx == ix;
	}
	return n;
}

static long semctl_(const struct caller *cl, const struct ipc_req *rq,
		    const char *data, char *out, size_t *out_len)
{
	long id = rq->a[0], num = rq->a[1], cmd = rq->a[2];
	long val = rq->a[3];
	if (id < 0 || cmd < 0) return TAWC_EINVAL;
	if (cmd == IPC_INFO || cmd == SEM_INFO) {
		struct seminfo si;
		bzero_(&si, sizeof si);
		si.semmni = IPC_SEMMNI;
		si.semmns = IPC_SEMMNS;
		si.semmsl = IPC_SEMMSL;
		si.semopm = IPC_SEMOPM;
		si.semvmx = IPC_SEMVMX;
		si.semmnu = IPC_SEMMNS;
		si.semmap = IPC_SEMMNS;
		si.semume = IPC_SEMOPM;
		si.semusz = 20;
		si.semaem = IPC_SEMAEM;
		if (cmd == SEM_INFO) {
			int used = 0;
			for (int i = 0; i < IPC_MNI; i++) used += g_sem[i].used;
			si.semusz = used;
			si.semaem = (int)g_sem_total;
		}
		bcopy_(out, &si, sizeof si);
		*out_len = sizeof si;
		int m = max_used(g_sem, sizeof *g_sem);
		return m < 0 ? 0 : m;
	}
	long ix;
	if (cmd == SEM_STAT || cmd == SEM_STAT_ANY) {
		if (id < 0 || id >= IPC_MNI || !g_sem[id].used)
			return TAWC_EINVAL;
		ix = id;
	} else {
		ix = LOOKUP(g_sem, id, 0);
		if (ix < 0) return ix;
	}
	struct semset *ss = &g_sem[ix];
	switch (cmd) {
	case IPC_STAT:
	case SEM_STAT:
	case SEM_STAT_ANY: {
		if (cmd != SEM_STAT_ANY && !perm_ok(cl, &ss->perm, 0444))
			return TAWC_EACCES;
		struct semid64_ds ds;
		bzero_(&ds, sizeof ds);
		perm_out(&ds.sem_perm, &ss->perm);
		ds.sem_otime = ss->otime;
		ds.sem_ctime = ss->ctime;
		ds.sem_nsems = (unsigned long)ss->nsems;
		bcopy_(out, &ds, sizeof ds);
		*out_len = sizeof ds;
		return cmd == IPC_STAT ? 0 : make_id((int)ix, ss->perm.seq);
	}
	case IPC_SET: {
		if (rq->data_len < sizeof(struct semid64_ds)) return TAWC_EFAULT;
		if (!owner_ok(cl, &ss->perm)) return TAWC_EPERM;
		struct semid64_ds ds;
		bcopy_(&ds, data, sizeof ds);
		if (!perm_valid(&ds.sem_perm)) return TAWC_EINVAL;
		perm_set(&ss->perm, &ds.sem_perm);
		ss->ctime = now_sec();
		return 0;
	}
	case IPC_RMID:
		if (!owner_ok(cl, &ss->perm)) return TAWC_EPERM;
		sem_free((int)ix);
		return 0;
	case GETVAL: case GETPID: case GETNCNT: case GETZCNT:
		if (num < 0 || num >= ss->nsems) return TAWC_EINVAL;
		if (!perm_ok(cl, &ss->perm, 0444)) return TAWC_EACCES;
		if (cmd == GETVAL) return ss->sems[num].val;
		if (cmd == GETPID) return ss->sems[num].pid;
		return sem_waiters((int)ix);
	case GETALL: {
		if (!perm_ok(cl, &ss->perm, 0444)) return TAWC_EACCES;
		uint16_t *o = (uint16_t *)out;
		for (int i = 0; i < ss->nsems; i++)
			o[i] = (uint16_t)ss->sems[i].val;
		*out_len = sizeof *o * (size_t)ss->nsems;
		return 0;
	}
	case SETVAL:
		if (num < 0 || num >= ss->nsems) return TAWC_EINVAL;
		if (val < 0 || val > IPC_SEMVMX) return TAWC_ERANGE;
		if (!perm_ok(cl, &ss->perm, 0222)) return TAWC_EACCES;
		ss->sems[num].val = (int32_t)val;
		ss->sems[num].pid = cl->tgid;
		undo_clear((int)ix, (int)num);
		ss->ctime = now_sec();
		wake_all(K_SEM, (int)ix);
		return 0;
	case SETALL: {
		if (!perm_ok(cl, &ss->perm, 0222)) return TAWC_EACCES;
		if (rq->data_len != sizeof(uint16_t) * (size_t)ss->nsems)
			return TAWC_EFAULT;
		const uint16_t *v = (const uint16_t *)data;
		for (int i = 0; i < ss->nsems; i++)
			if (v[i] > IPC_SEMVMX) return TAWC_ERANGE;
		for (int i = 0; i < ss->nsems; i++) {
			ss->sems[i].val = v[i];
			ss->sems[i].pid = cl->tgid;
		}
		undo_clear((int)ix, -1);
		ss->ctime = now_sec();
		wake_all(K_SEM, (int)ix);
		return 0;
	}
	}
	return TAWC_EINVAL;
}

/* ---------- SysV shm ---------- */

struct shmseg {
	int used;
	struct kperm perm;
	size_t size;
	int fd;                /* the broker's memfd */
	long atime, dtime, ctime;
	int cpid, lpid;
	unsigned long nattch;
};

#define SHM_DEST_   01000
#define SHM_LOCKED_ 02000
#define SHM_RDONLY_ 010000
#define SHM_EXEC_   0100000

static struct shmseg *g_shm;   /* [IPC_SHMMNI] */
static uint16_t g_shm_seq;

/* Per-process attach counts. */
struct attach {
	struct attach *next;
	int idx;
	uint16_t seq;
	unsigned long n;
};
static struct attach *g_attach[MAX_PROCS];

static void shm_destroy(int ix)
{
	struct shmseg *sg = &g_shm[ix];
	tawc_close(sg->fd);
	sg->used = 0;
	g_nobjects--;
}

static void shm_detach(int pi, int ix, unsigned long n, int tgid)
{
	struct shmseg *sg = &g_shm[ix];
	sg->nattch -= n > sg->nattch ? sg->nattch : n;
	sg->lpid = tgid;
	sg->dtime = now_sec();
	(void)pi;
	if (sg->nattch == 0 && (sg->perm.mode & SHM_DEST_)) shm_destroy(ix);
}

static int proc_index(const struct proc *p) { return (int)(p - g_procs); }

static struct attach *attach_find(int pi, int ix, int create)
{
	for (struct attach *a = g_attach[pi]; a; a = a->next)
		if (a->idx == ix && a->seq == g_shm[ix].perm.seq) return a;
	if (!create) return 0;
	struct attach *a = b_alloc(sizeof *a);
	a->idx = ix;
	a->seq = g_shm[ix].perm.seq;
	a->n = 0;
	a->next = g_attach[pi];
	g_attach[pi] = a;
	return a;
}

static void attach_drop_all(struct proc *p)
{
	int pi = proc_index(p);
	for (struct attach *a = g_attach[pi]; a;) {
		struct attach *n = a->next;
		if (g_shm[a->idx].used && g_shm[a->idx].perm.seq == a->seq)
			shm_detach(pi, a->idx, a->n, p->tgid);
		b_free(a);
		a = n;
	}
	g_attach[pi] = 0;
}

static long shmget(const struct caller *cl, long key, long size, long flags)
{
	int k = (int)key;
	if (k != IPC_PRIVATE) {
		for (int i = 0; i < IPC_SHMMNI; i++) {
			struct shmseg *sg = &g_shm[i];
			if (!sg->used || sg->perm.key != k) continue;
			if ((flags & IPC_CREAT) && (flags & IPC_EXCL))
				return TAWC_EEXIST;
			if (!perm_ok(cl, &sg->perm, (int)flags & 0777))
				return TAWC_EACCES;
			if ((unsigned long)size > sg->size) return TAWC_EINVAL;
			return make_id(i, sg->perm.seq);
		}
		if (!(flags & IPC_CREAT)) return TAWC_ENOENT;
	}
	if ((unsigned long)size < IPC_SHMMIN || (unsigned long)size > IPC_SHMMAX)
		return TAWC_EINVAL;
	for (int i = 0; i < IPC_SHMMNI; i++) {
		struct shmseg *sg = &g_shm[i];
		if (sg->used) continue;
		long fd = tawc_memfd_create("SYSV", 1 /* MFD_CLOEXEC */);
		if (fd < 0) return TAWC_ENOMEM;
		if (tawc_ftruncate((int)fd, size) < 0) {
			tawc_close((int)fd);
			return TAWC_ENOMEM;
		}
		bzero_(sg, sizeof *sg);
		sg->used = 1;
		sg->fd = (int)fd;
		sg->size = (size_t)size;
		perm_init(&sg->perm, cl, k, (int)flags);
		sg->perm.seq = g_shm_seq++;
		sg->cpid = cl->tgid;
		sg->ctime = now_sec();
		g_nobjects++;
		return make_id(i, sg->perm.seq);
	}
	return TAWC_ENOSPC;
}

static long shm_lookup(long id)
{
	if (id < 0) return TAWC_EINVAL;
	long ix = id % IPC_MNI;
	if (ix >= IPC_SHMMNI || !g_shm[ix].used ||
	    g_shm[ix].perm.seq != (uint16_t)(id / IPC_MNI))
		return TAWC_EINVAL;
	return ix;
}

static long shmat(const struct caller *cl, const struct ipc_req *rq,
		  int *out_fd, int64_t *size)
{
	long ix = shm_lookup(rq->a[0]);
	if (ix < 0) return ix;
	long flags = rq->a[1];
	struct shmseg *sg = &g_shm[ix];
	int want = (flags & SHM_RDONLY_) ? 0444 : 0666;
	if (flags & SHM_EXEC_) want |= 0111;
	if (!perm_ok(cl, &sg->perm, want)) return TAWC_EACCES;
	struct proc *p = proc_find(cl->tgid, 0);
	if (!p) return TAWC_ENOMEM;
	attach_find(proc_index(p), (int)ix, 1)->n++;
	sg->nattch++;
	sg->lpid = cl->tgid;
	sg->atime = now_sec();
	*out_fd = sg->fd;
	*size = (int64_t)sg->size;
	return 0;
}

/* The client's mmap failed after shmat, or it detached. */
static long shmdt_(const struct caller *cl, const struct ipc_req *rq)
{
	long ix = shm_lookup(rq->a[0]);
	if (ix < 0) return ix;
	struct proc *p = proc_find(cl->tgid, 0);
	struct attach *a = p ? attach_find(proc_index(p), (int)ix, 0) : 0;
	if (!a || !a->n) return TAWC_EINVAL;
	a->n--;
	shm_detach(proc_index(p), (int)ix, 1, cl->tgid);
	return 0;
}

/* A fork child holds its parent's attaches too. */
static long shm_inherit(const struct caller *cl, const struct ipc_req *rq,
			const char *data)
{
	struct proc *p = proc_find(cl->tgid, 0);
	if (!p) return TAWC_ENOMEM;
	const int32_t *ids = (const int32_t *)data;
	size_t n = rq->data_len / sizeof *ids;
	for (size_t i = 0; i < n; i++) {
		long ix = shm_lookup(ids[i]);
		if (ix < 0) continue;
		attach_find(proc_index(p), (int)ix, 1)->n++;
		g_shm[ix].nattch++;
	}
	return 0;
}

static long shmctl_(const struct caller *cl, const struct ipc_req *rq,
		    const char *data, char *out, size_t *out_len)
{
	long id = rq->a[0], cmd = rq->a[1];
	if (id < 0 || cmd < 0) return TAWC_EINVAL;
	if (cmd == IPC_INFO) {
		struct shminfo64 si;
		bzero_(&si, sizeof si);
		si.shmmax = IPC_SHMMAX;
		si.shmmin = IPC_SHMMIN;
		si.shmmni = IPC_SHMMNI;
		si.shmseg = IPC_SHMMNI;
		si.shmall = IPC_SHMALL;
		bcopy_(out, &si, sizeof si);
		*out_len = sizeof si;
		int m = -1;
		for (int i = 0; i < IPC_SHMMNI; i++) if (g_shm[i].used) m = i;
		return m < 0 ? 0 : m;
	}
	if (cmd == SHM_INFO) {
		struct shm_info si;
		bzero_(&si, sizeof si);
		int m = -1;
		for (int i = 0; i < IPC_SHMMNI; i++) {
			if (!g_shm[i].used) continue;
			m = i;
			si.used_ids++;
			si.shm_tot += (g_shm[i].size + 4095) / 4096;
		}
		bcopy_(out, &si, sizeof si);
		*out_len = sizeof si;
		return m < 0 ? 0 : m;
	}
	long ix;
	if (cmd == SHM_STAT || cmd == SHM_STAT_ANY) {
		if (id < 0 || id >= IPC_SHMMNI || !g_shm[id].used)
			return TAWC_EINVAL;
		ix = id;
	} else {
		ix = shm_lookup(id);
		if (ix < 0) return ix;
	}
	struct shmseg *sg = &g_shm[ix];
	switch (cmd) {
	case IPC_STAT:
	case SHM_STAT:
	case SHM_STAT_ANY: {
		if (cmd != SHM_STAT_ANY && !perm_ok(cl, &sg->perm, 0444))
			return TAWC_EACCES;
		struct shmid64_ds ds;
		bzero_(&ds, sizeof ds);
		perm_out(&ds.shm_perm, &sg->perm);
		ds.shm_segsz = sg->size;
		ds.shm_atime = sg->atime;
		ds.shm_dtime = sg->dtime;
		ds.shm_ctime = sg->ctime;
		ds.shm_cpid = sg->cpid;
		ds.shm_lpid = sg->lpid;
		ds.shm_nattch = sg->nattch;
		bcopy_(out, &ds, sizeof ds);
		*out_len = sizeof ds;
		return cmd == IPC_STAT ? 0 : make_id((int)ix, sg->perm.seq);
	}
	case IPC_SET: {
		if (rq->data_len < sizeof(struct shmid64_ds)) return TAWC_EFAULT;
		if (!owner_ok(cl, &sg->perm)) return TAWC_EPERM;
		struct shmid64_ds ds;
		bcopy_(&ds, data, sizeof ds);
		if (!perm_valid(&ds.shm_perm)) return TAWC_EINVAL;
		perm_set(&sg->perm, &ds.shm_perm);
		sg->ctime = now_sec();
		return 0;
	}
	case IPC_RMID:
		if (!owner_ok(cl, &sg->perm)) return TAWC_EPERM;
		/* Gone by key now; the segment lives while attached. */
		sg->perm.mode |= SHM_DEST_;
		sg->perm.key = IPC_PRIVATE;
		if (sg->nattch == 0) shm_destroy((int)ix);
		return 0;
	case SHM_LOCK:
	case SHM_UNLOCK:
		if (!owner_ok(cl, &sg->perm)) return TAWC_EPERM;
		if (cmd == SHM_LOCK) sg->perm.mode |= SHM_LOCKED_;
		else sg->perm.mode &= ~(uint32_t)SHM_LOCKED_;
		return 0;
	}
	return TAWC_EINVAL;
}

/* ---------- POSIX /dev/shm names ---------- */

/* Name → segment (a memfd, or the file shm.c migrated it to). Which
 * processes received a segment from us decides whether one of them may
 * migrate it (a read-only reopen, shm.c): only when it is the only one.
 * Processes that got it by fork or SCM_RIGHTS are invisible here, as to
 * shm.c's own checks.
 *
 * A migration holds every name of the segment (`hold`, a token begin
 * returns and end presents) for the few syscalls the client takes to
 * swap fds; any request on a held name is IPC_BUSY. A connection that
 * closes drops its holds, keeping the old segment. */
#define PSHM_OPENERS 4

struct pshm {
	int used;
	char name[IPC_PSHM_NAME + 1];
	int fd;
	uint64_t dev, ino;     /* the segment's, cached */
	uint32_t mode;
	int openers[PSHM_OPENERS];
	int more;              /* openers overflowed */
	uint32_t hold;         /* migration token, 0 */
	int hold_conn;
};

static struct pshm *g_pshm;   /* [IPC_PSHM_MAX] */
static uint32_t g_hold_seq;

static int name_eq(const char *a, const char *b)
{
	while (*a && *a == *b) a++, b++;
	return *a == *b;
}

/* `data`/`len` hold a name; copies it out, 0 or -errno. */
static long name_get(const char *data, size_t len, char *out)
{
	if (len == 0 || len > IPC_PSHM_NAME) return TAWC_EINVAL;
	for (size_t i = 0; i < len; i++) {
		if (!data[i] || data[i] == '/') return TAWC_EINVAL;
		out[i] = data[i];
	}
	out[len] = 0;
	if (out[0] == '.' && (!out[1] || (out[1] == '.' && !out[2])))
		return TAWC_EINVAL;
	return 0;
}

static struct pshm *pshm_find(const char *name)
{
	for (int i = 0; i < IPC_PSHM_MAX; i++)
		if (g_pshm[i].used && name_eq(g_pshm[i].name, name))
			return &g_pshm[i];
	return 0;
}

static struct pshm *pshm_new(const char *name)
{
	for (int i = 0; i < IPC_PSHM_MAX; i++) {
		struct pshm *e = &g_pshm[i];
		if (e->used) continue;
		bzero_(e, sizeof *e);
		e->used = 1;
		for (size_t k = 0; (e->name[k] = name[k]); k++) {}
		g_nobjects++;
		return e;
	}
	return 0;
}

static void pshm_drop(struct pshm *e)
{
	tawc_close(e->fd);
	e->used = 0;
	g_nobjects--;
}

static void pshm_note_opener(struct pshm *e, int tgid)
{
	for (int i = 0; i < PSHM_OPENERS; i++)
		if (e->openers[i] == tgid) return;
	for (int i = 0; i < PSHM_OPENERS; i++)
		if (!e->openers[i]) { e->openers[i] = tgid; return; }
	e->more = 1;
}

static int pshm_only_opener(const struct pshm *e, int tgid)
{
	if (e->more) return 0;
	for (int i = 0; i < PSHM_OPENERS; i++)
		if (e->openers[i] && e->openers[i] != tgid) return 0;
	return 1;
}

static int fd_inode(int fd, uint64_t *dev, uint64_t *ino)
{
	struct stat st;
	if (TAWC_RAW(TAWC_SYS_fstat, fd, (long)&st, 0, 0, 0, 0)) return 0;
	*dev = st.st_dev;
	*ino = st.st_ino;
	return 1;
}

static int same_segment(const struct pshm *a, const struct pshm *b)
{
	return a == b || (a->dev == b->dev && a->ino == b->ino);
}

static int pshm_nlink(const struct pshm *e)
{
	int n = 0;
	for (int i = 0; i < IPC_PSHM_MAX; i++)
		n += g_pshm[i].used && same_segment(&g_pshm[i], e);
	return n;
}

#define O_CREAT_ 0100
#define O_EXCL_  0200

static long pshm_open(const struct caller *cl, const struct ipc_req *rq,
		      const char *data, int peek, int *out_fd, int64_t v[2])
{
	char name[IPC_PSHM_NAME + 1];
	long e = name_get(data, rq->data_len, name);
	if (e < 0) return e;
	long flags = rq->a[0];
	struct pshm *p = pshm_find(name);
	if (p && p->hold) return IPC_BUSY;
	long created = 0;
	if (p) {
		if (!peek && (flags & O_CREAT_) && (flags & O_EXCL_))
			return TAWC_EEXIST;
	} else {
		if (peek || !(flags & O_CREAT_)) return TAWC_ENOENT;
		/* One recognisable name for every segment (shm.c refuses
		 * to migrate these behind our back; memfd names are
		 * capped below NAME_MAX). */
		long fd = tawc_memfd_create(IPC_PSHM_MEMFD_NAME,
					    2 /* MFD_ALLOW_SEALING */ |
					    1 /* MFD_CLOEXEC */);
		if (fd < 0) return fd;
		p = pshm_new(name);
		if (!p) {
			tawc_close((int)fd);
			return TAWC_ENOSPC;
		}
		p->fd = (int)fd;
		(void)fd_inode(p->fd, &p->dev, &p->ino);
		p->mode = (uint32_t)rq->a[1] & 07777;
		created = 1;
	}
	if (!peek) pshm_note_opener(p, cl->tgid);
	*out_fd = p->fd;
	v[0] = p->mode;
	v[1] = pshm_nlink(p);
	return created;
}

/* data: old (a[0] bytes) then new. */
static long pshm_two(const struct ipc_req *rq, const char *data, char *old,
		     char *nw)
{
	long ol = rq->a[0];
	if (ol < 0 || (size_t)ol > rq->data_len) return TAWC_EINVAL;
	long e = name_get(data, (size_t)ol, old);
	if (!e) e = name_get(data + ol, rq->data_len - (size_t)ol, nw);
	return e;
}

#define RENAME_NOREPLACE_ 1
#define RENAME_EXCHANGE_  2

static long pshm_link(const struct ipc_req *rq, const char *data, int rename)
{
	char old[IPC_PSHM_NAME + 1], nw[IPC_PSHM_NAME + 1];
	long e = pshm_two(rq, data, old, nw);
	if (e < 0) return e;
	long rflags = rename ? rq->a[1] : 0;
	struct pshm *o = pshm_find(old);
	struct pshm *n = pshm_find(nw);
	if ((o && o->hold) || (n && n->hold)) return IPC_BUSY;
	if (!o) return TAWC_ENOENT;
	if (!rename) {
		if (n) return TAWC_EEXIST;
		long fd = tawc_fcntl(o->fd, 1030 /* F_DUPFD_CLOEXEC */, 0);
		if (fd < 0) return fd;
		n = pshm_new(nw);
		if (!n) {
			tawc_close((int)fd);
			return TAWC_ENOSPC;
		}
		n->fd = (int)fd;
		n->dev = o->dev;
		n->ino = o->ino;
		n->mode = o->mode;
		for (int i = 0; i < PSHM_OPENERS; i++)
			n->openers[i] = o->openers[i];
		n->more = o->more;
		return 0;
	}
	if (rflags & RENAME_EXCHANGE_) {
		if (!n) return TAWC_ENOENT;
		struct pshm t = *o;
		for (size_t k = 0; (o->name[k] = n->name[k]); k++) {}
		for (size_t k = 0; (n->name[k] = t.name[k]); k++) {}
		return 0;
	}
	if (n && (rflags & RENAME_NOREPLACE_)) return TAWC_EEXIST;
	/* Two names of one segment: POSIX's no-op. */
	if (n && same_segment(o, n)) return 0;
	if (n) pshm_drop(n);
	for (size_t k = 0; (o->name[k] = nw[k]); k++) {}
	return 0;
}

static long pshm_unlink(const struct ipc_req *rq, const char *data)
{
	char name[IPC_PSHM_NAME + 1];
	long e = name_get(data, rq->data_len, name);
	if (e < 0) return e;
	struct pshm *p = pshm_find(name);
	if (!p) return TAWC_ENOENT;
	if (p->hold) return IPC_BUSY;
	pshm_drop(p);
	return 0;
}

/* Begin (a[0] = 1): the segment behind `name` is still (a[1], a[2]) and
 * the caller is the only process that received it, under every name
 * sharing it: hold them all, return the token. End (a[0] = 0, a[1] the
 * token): swap the passed fd in for every held name, or keep the old
 * segment when none comes; release. */
static long pshm_migrate(struct conn *c, const struct caller *cl,
			 const struct ipc_req *rq, const char *data, int in_fd)
{
	if (!rq->a[0]) {
		uint32_t tok = (uint32_t)rq->a[1];
		int old = -1;
		uint64_t ndev = 0, nino = 0;
		if (in_fd >= 0 && !fd_inode(in_fd, &ndev, &nino)) in_fd = -1;
		for (int i = 0; tok && i < IPC_PSHM_MAX; i++) {
			struct pshm *q = &g_pshm[i];
			if (!q->used || q->hold != tok) continue;
			q->hold = 0;
			if (in_fd < 0) continue;
			long d = tawc_fcntl(in_fd, 1030 /* F_DUPFD_CLOEXEC */,
					    0);
			if (d < 0) continue;
			if (old < 0) old = q->fd;
			else tawc_close(q->fd);
			q->fd = (int)d;
			q->dev = ndev;
			q->ino = nino;
		}
		if (old >= 0) tawc_close(old);
		return 0;
	}
	char name[IPC_PSHM_NAME + 1];
	long e = name_get(data, rq->data_len, name);
	if (e < 0) return e;
	struct pshm *p = pshm_find(name);
	if (!p) return TAWC_ENOENT;
	if ((int64_t)p->dev != rq->a[1] || (int64_t)p->ino != rq->a[2])
		return TAWC_EBUSY;
	for (int i = 0; i < IPC_PSHM_MAX; i++) {
		struct pshm *q = &g_pshm[i];
		if (q->used && same_segment(q, p) &&
		    (q->hold || !pshm_only_opener(q, cl->tgid)))
			return TAWC_EBUSY;
	}
	uint32_t tok = ++g_hold_seq ? g_hold_seq : ++g_hold_seq;
	for (int i = 0; i < IPC_PSHM_MAX; i++) {
		struct pshm *q = &g_pshm[i];
		if (q->used && same_segment(q, p)) {
			q->hold = tok;
			q->hold_conn = (int)(c - g_conns);
		}
	}
	return tok;
}

/* A connection that closed: release its holds (the old segment stays). */
static void pshm_conn_closed(int conn)
{
	for (int i = 0; i < IPC_PSHM_MAX; i++)
		if (g_pshm[i].used && g_pshm[i].hold &&
		    g_pshm[i].hold_conn == conn)
			g_pshm[i].hold = 0;
}

/* A process that left: it no longer counts as an opener. */
static void pshm_proc_exit(int tgid)
{
	for (int i = 0; i < IPC_PSHM_MAX; i++) {
		struct pshm *q = &g_pshm[i];
		if (!q->used) continue;
		for (int k = 0; k < PSHM_OPENERS; k++)
			if (q->openers[k] == tgid) q->openers[k] = 0;
	}
}

/* ---------- /proc/sysvipc ---------- */

struct txt { char *b; size_t n, cap; };

static void t_str(struct txt *t, const char *s)
{
	while (*s && t->n < t->cap) t->b[t->n++] = *s++;
}

/* `v` right-aligned in `w` columns, base 10 or 8. */
static void t_num(struct txt *t, unsigned long long v, int neg, int w,
		  int base)
{
	char d[24];
	int n = 0;
	do { d[n++] = (char)('0' + v % (unsigned)base); v /= (unsigned)base; }
	while (v);
	if (neg) d[n++] = '-';
	for (int i = n; i < w; i++) t_str(t, " ");
	while (n--) { char c[2] = { d[n], 0 }; t_str(t, c); }
}

static void t_dec(struct txt *t, long long v, int w)
{
	t_num(t, v < 0 ? (unsigned long long)-v : (unsigned long long)v,
	      v < 0, w, 10);
}

/* ipc/msg.c sysvipc_msg_proc_show and friends. */
static long proc_list(long kind, char *out, size_t cap, size_t *out_len)
{
	struct txt t = { out, 0, cap };
	if (kind == 0) {
		t_str(&t, "       key      msqid perms      cbytes       qnum "
			  "lspid lrpid   uid   gid  cuid  cgid      stime      "
			  "rtime      ctime\n");
		for (int i = 0; i < IPC_MNI; i++) {
			struct msq *q = &g_msq[i];
			if (!q->used) continue;
			t_dec(&t, q->perm.key, 10); t_str(&t, " ");
			t_dec(&t, make_id(i, q->perm.seq), 10); t_str(&t, "  ");
			t_num(&t, q->perm.mode & 0777, 0, 4, 8); t_str(&t, "  ");
			t_dec(&t, (long long)q->cbytes, 10); t_str(&t, " ");
			t_dec(&t, (long long)q->qnum, 10); t_str(&t, " ");
			t_dec(&t, q->lspid, 5); t_str(&t, " ");
			t_dec(&t, q->lrpid, 5); t_str(&t, " ");
			t_dec(&t, q->perm.uid, 5); t_str(&t, " ");
			t_dec(&t, q->perm.gid, 5); t_str(&t, " ");
			t_dec(&t, q->perm.cuid, 5); t_str(&t, " ");
			t_dec(&t, q->perm.cgid, 5); t_str(&t, " ");
			t_dec(&t, q->stime, 10); t_str(&t, " ");
			t_dec(&t, q->rtime, 10); t_str(&t, " ");
			t_dec(&t, q->ctime, 10); t_str(&t, "\n");
		}
	} else if (kind == 1) {
		t_str(&t, "       key      semid perms      nsems   uid   gid  "
			  "cuid  cgid      otime      ctime\n");
		for (int i = 0; i < IPC_MNI; i++) {
			struct semset *ss = &g_sem[i];
			if (!ss->used) continue;
			t_dec(&t, ss->perm.key, 10); t_str(&t, " ");
			t_dec(&t, make_id(i, ss->perm.seq), 10); t_str(&t, "  ");
			t_num(&t, ss->perm.mode & 0777, 0, 4, 8); t_str(&t, " ");
			t_dec(&t, ss->nsems, 10); t_str(&t, " ");
			t_dec(&t, ss->perm.uid, 5); t_str(&t, " ");
			t_dec(&t, ss->perm.gid, 5); t_str(&t, " ");
			t_dec(&t, ss->perm.cuid, 5); t_str(&t, " ");
			t_dec(&t, ss->perm.cgid, 5); t_str(&t, " ");
			t_dec(&t, ss->otime, 10); t_str(&t, " ");
			t_dec(&t, ss->ctime, 10); t_str(&t, "\n");
		}
	} else if (kind == 2) {
		t_str(&t, "       key      shmid perms                  size  cpid"
			  "  lpid nattch   uid   gid  cuid  cgid      atime      "
			  "dtime      ctime                   rss                  "
			  "swap\n");
		for (int i = 0; i < IPC_SHMMNI; i++) {
			struct shmseg *sg = &g_shm[i];
			if (!sg->used) continue;
			t_dec(&t, sg->perm.key, 10); t_str(&t, " ");
			t_dec(&t, make_id(i, sg->perm.seq), 10); t_str(&t, "  ");
			t_num(&t, sg->perm.mode, 0, 4, 8); t_str(&t, " ");
			t_dec(&t, (long long)sg->size, 21); t_str(&t, " ");
			t_dec(&t, sg->cpid, 5); t_str(&t, " ");
			t_dec(&t, sg->lpid, 5); t_str(&t, "  ");
			t_dec(&t, (long long)sg->nattch, 5); t_str(&t, " ");
			t_dec(&t, sg->perm.uid, 5); t_str(&t, " ");
			t_dec(&t, sg->perm.gid, 5); t_str(&t, " ");
			t_dec(&t, sg->perm.cuid, 5); t_str(&t, " ");
			t_dec(&t, sg->perm.cgid, 5); t_str(&t, " ");
			t_dec(&t, sg->atime, 10); t_str(&t, " ");
			t_dec(&t, sg->dtime, 10); t_str(&t, " ");
			t_dec(&t, sg->ctime, 10); t_str(&t, " ");
			t_dec(&t, (long long)sg->size, 21); t_str(&t, " ");
			t_dec(&t, 0, 21); t_str(&t, "\n");
		}
	} else {
		return TAWC_EINVAL;
	}
	*out_len = t.n;
	return 0;
}

/* ---------- process exit ---------- */

static void proc_exit(struct proc *p)
{
	for (struct undo *u = p->undos; u;) {
		struct undo *n = u->next;
		struct semset *ss = &g_sem[u->idx];
		if (u->adj && ss->used && ss->perm.seq == u->seq &&
		    u->num < ss->nsems) {
			long v = (long)ss->sems[u->num].val + u->adj;
			if (v < 0) v = 0;
			if (v > IPC_SEMVMX) v = IPC_SEMVMX;
			ss->sems[u->num].val = (int32_t)v;
			ss->sems[u->num].pid = p->tgid;
			wake_all(K_SEM, u->idx);
		}
		b_free(u);
		u = n;
	}
	p->undos = 0;
	attach_drop_all(p);
	pshm_proc_exit(p->tgid);
	p->used = 0;
}

static int is_eventfd(int fd)
{
	char path[32], link[24];
	size_t pos = 0;
	if (tawc_str_append(path, sizeof path, &pos, "/proc/self/fd/") ||
	    tawc_str_append_dec(path, sizeof path, &pos, fd))
		return 0;
	long n = tawc_readlinkat(-100, path, link, sizeof link);
	static const char want[] = "anon_inode:[eventfd]";
	if (n != (long)sizeof want - 1) return 0;
	for (long i = 0; i < n; i++)
		if (link[i] != want[i]) return 0;
	return 1;
}

/* ---------- requests ---------- */

static char *g_in, *g_out;   /* [IPC_MAX_PAYLOAD + header] */

static long dispatch(struct conn *c, const struct ipc_req *rq,
		     const char *data, int in_fd, char *out, size_t *out_len,
		     int *out_fd)
{
	struct caller cl = { c->tgid, rq->euid, rq->egid };
	*out_len = 0;
	*out_fd = -1;
	switch (rq->op) {
	case IPC_OP_HELLO:
		return 0;
	case IPC_OP_WAKE_REGISTER: {
		/* Only an eventfd, never blocking us when written. */
		if (in_fd < 0 || !is_eventfd(in_fd)) return TAWC_EINVAL;
		long fl = tawc_fcntl(in_fd, 3 /* F_GETFL */, 0);
		if (fl < 0 ||
		    tawc_fcntl(in_fd, 4 /* F_SETFL */, fl | B_NONBLOCK) < 0)
			return TAWC_EINVAL;
		for (int s = 0; s < WAKE_SLOTS; s++) {
			if (c->w[s].efd >= 0) continue;
			c->w[s].efd = in_fd;
			c->w[s].kind = K_NONE;
			return s;
		}
		return TAWC_ENOSPC;
	}
	case IPC_OP_WAKE_DROP: {
		long sl = rq->a[0];
		if (sl < 0 || sl >= WAKE_SLOTS || c->w[sl].efd < 0)
			return TAWC_EINVAL;
		tawc_close(c->w[sl].efd);
		c->w[sl].efd = -1;
		c->w[sl].kind = K_NONE;
		return 0;
	}
	case IPC_OP_EXEC: {
		/* The old image's threads, wake fds and attaches are gone. */
		for (int s = 0; s < WAKE_SLOTS; s++) {
			if (c->w[s].efd >= 0) tawc_close(c->w[s].efd);
			c->w[s].efd = -1;
			c->w[s].kind = K_NONE;
		}
		struct proc *p = proc_find(c->tgid, 0);
		if (p) attach_drop_all(p);
		return 0;
	}
	case IPC_OP_MSGGET:
		return msgget(&cl, rq->a[0], rq->a[1]);
	case IPC_OP_MSGSND:
		return msgsnd(c, &cl, rq, data);
	case IPC_OP_MSGRCV:
		return msgrcv(c, &cl, rq, out, out_len);
	case IPC_OP_MSGCTL:
		return msgctl(&cl, rq, data, out, out_len);
	case IPC_OP_SEMGET:
		return semget(&cl, rq->a[0], rq->a[1], rq->a[2]);
	case IPC_OP_SEMOP:
		return semop_(c, &cl, rq, data);
	case IPC_OP_SEMCTL:
		return semctl_(&cl, rq, data, out, out_len);
	case IPC_OP_SEM_NSEMS: {
		long ix = LOOKUP(g_sem, rq->a[0], 0);
		return ix < 0 ? ix : g_sem[ix].nsems;
	}
	case IPC_OP_SHMGET:
		return shmget(&cl, rq->a[0], rq->a[1], rq->a[2]);
	case IPC_OP_SHMAT: {
		int64_t size = 0;
		long rv = shmat(&cl, rq, out_fd, &size);
		if (rv == 0) {
			bcopy_(out, &size, sizeof size);
			*out_len = sizeof size;
		}
		return rv;
	}
	case IPC_OP_SHMDT:
		return shmdt_(&cl, rq);
	case IPC_OP_SHMCTL:
		return shmctl_(&cl, rq, data, out, out_len);
	case IPC_OP_SHM_INHERIT:
		return shm_inherit(&cl, rq, data);
	case IPC_OP_PSHM_OPEN:
	case IPC_OP_PSHM_PEEK: {
		int64_t v[2] = { 0, 0 };
		long rv = pshm_open(&cl, rq, data, rq->op == IPC_OP_PSHM_PEEK,
				    out_fd, v);
		if (rv >= 0) {
			bcopy_(out, v, sizeof v);
			*out_len = sizeof v;
		}
		return rv;
	}
	case IPC_OP_PSHM_UNLINK:
		return pshm_unlink(rq, data);
	case IPC_OP_PSHM_LINK:
		return pshm_link(rq, data, 0);
	case IPC_OP_PSHM_RENAME:
		return pshm_link(rq, data, 1);
	case IPC_OP_PSHM_MIGRATE:
		return pshm_migrate(c, &cl, rq, data, in_fd);
	case IPC_OP_PROC_LIST:
		return proc_list(rq->a[0], out, IPC_MAX_PAYLOAD, out_len);
	}
	return TAWC_ENOSYS;
}

struct b_iov { void *base; size_t len; };
struct b_msghdr {
	void *name;
	uint32_t namelen, pad;
	struct b_iov *iov;
	size_t iovlen;
	void *control;
	size_t controllen;
	int flags, pad2;
};
struct b_cmsg {
	size_t len;
	int level, type;
	int fd[2];   /* CMSG_SPACE(2 ints) == CMSG_SPACE(1 int) */
};

static void conn_close(struct conn *c)
{
	struct proc *p = proc_find(c->tgid, 0);
	for (int s = 0; s < WAKE_SLOTS; s++)
		if (c->w[s].efd >= 0) tawc_close(c->w[s].efd);
	TAWC_RAW(TAWC_SYS_epoll_ctl, g_epfd, 2 /* DEL */, c->fd, 0, 0, 0);
	tawc_close(c->fd);
	pshm_conn_closed((int)(c - g_conns));
	c->used = 0;
	g_nconns--;
	if (p && --p->nconn == 0) proc_exit(p);
}

static void conn_serve(struct conn *c)
{
	struct b_iov iov = { g_in, sizeof(struct ipc_req) + IPC_MAX_PAYLOAD };
	struct b_cmsg cm;
	struct b_msghdr mh = { 0, 0, 0, &iov, 1, &cm, sizeof cm, 0, 0 };
	bzero_(&cm, sizeof cm);
	long n = TAWC_RAW(TAWC_SYS_recvmsg, c->fd, (long)&mh,
			  MSG_DONTWAIT_ | MSG_CMSG_CLOEXEC_, 0, 0, 0);
	if (n == TAWC_EAGAIN || n == TAWC_EINTR) return;
	int in_fd = -1;
	if (n > 0 && mh.controllen >= 16 + sizeof(int) &&
	    cm.level == SOL_SOCKET_ && cm.type == SCM_RIGHTS_) {
		in_fd = cm.fd[0];
		/* One fd per request; close any second one. */
		if (cm.len >= 16 + 2 * sizeof(int)) tawc_close(cm.fd[1]);
	}
	if (n < (long)sizeof(struct ipc_req)) {
		if (in_fd >= 0) tawc_close(in_fd);
		conn_close(c);
		return;
	}
	const struct ipc_req *rq = (const struct ipc_req *)g_in;
	if ((long)(sizeof *rq + rq->data_len) != n) {
		if (in_fd >= 0) tawc_close(in_fd);
		conn_close(c);
		return;
	}
	struct ipc_rep *rp = (struct ipc_rep *)g_out;
	size_t out_len = 0;
	int out_fd = -1;
	long rv = dispatch(c, rq, g_in + sizeof *rq, in_fd,
			   g_out + sizeof *rp, &out_len, &out_fd);
	if (in_fd >= 0 && rq->op != IPC_OP_WAKE_REGISTER) tawc_close(in_fd);
	if (rq->op == IPC_OP_WAKE_REGISTER && rv < 0 && in_fd >= 0)
		tawc_close(in_fd);
	bzero_(rp, sizeof *rp);
	rp->seq = rq->seq;
	rp->rv = rv;
	rp->data_len = (uint32_t)out_len;
	struct b_iov oiov = { g_out, sizeof *rp + out_len };
	struct b_cmsg ocm = { sizeof(size_t) + 2 * sizeof(int) + sizeof(int),
			      SOL_SOCKET_, SCM_RIGHTS_, { out_fd, -1 } };
	struct b_msghdr omh = { 0, 0, 0, &oiov, 1, 0, 0, 0, 0 };
	if (out_fd >= 0) {
		omh.control = &ocm;
		omh.controllen = sizeof ocm;
	}
	long s = TAWC_RAW(TAWC_SYS_sendmsg, c->fd, (long)&omh,
			  MSG_DONTWAIT_ | MSG_NOSIGNAL_, 0, 0, 0);
	if (s < 0) conn_close(c);
}

static void conn_accept(void)
{
	for (;;) {
		long fd = TAWC_RAW(TAWC_SYS_accept4, g_listen, 0, 0,
				   B_CLOEXEC, 0, 0);
		if (fd < 0) return;
		struct { int32_t pid; uint32_t uid, gid; } cr = { 0, 0, 0 };
		uint32_t crl = sizeof cr;
		int slot = -1;
		for (int i = 0; i < MAX_CONNS; i++)
			if (!g_conns[i].used) { slot = i; break; }
		struct proc *p = 0;
		if (slot < 0 ||
		    TAWC_RAW(TAWC_SYS_getsockopt, fd, SOL_SOCKET_, SO_PEERCRED_,
			     (long)&cr, (long)&crl, 0) < 0 ||
		    cr.uid != (uint32_t)tawc_getuid() ||
		    !(p = proc_find(cr.pid, 1))) {
			tawc_close((int)fd);
			continue;
		}
		struct conn *c = &g_conns[slot];
		if (slot >= g_conn_hi) g_conn_hi = slot + 1;
		bzero_(c, sizeof *c);
		c->used = 1;
		c->fd = (int)fd;
		c->tgid = cr.pid;
		for (int s = 0; s < WAKE_SLOTS; s++) c->w[s].efd = -1;
		p->nconn++;
		g_nconns++;
		struct b_epev ev = { EPOLLIN_, (uint64_t)slot };
		if (TAWC_RAW(TAWC_SYS_epoll_ctl, g_epfd, 1 /* ADD */, fd,
			     (long)&ev, 0, 0) < 0) {
			/* Never served: the client must see it closed. */
			g_conns[slot].used = 0;
			g_nconns--;
			p->nconn--;
			if (p->nconn == 0) proc_exit(p);
			tawc_close((int)fd);
			continue;
		}
		g_served = 1;
	}
}

static long g_start;

static int startup_over(void)
{
	return now_sec() - g_start > 5;
}

/* Hold none of the spawner's fds: its stdio and pipes would never see
 * EOF while we live (a `$(...)` around the first SysV user, an adb
 * shell, the app's log pipe). */
static void drop_inherited_fds(int keep)
{
	long nul = tawc_openat(-100, "/dev/null", 2 /* O_RDWR */, 0);
	for (int fd = 0; fd < 3; fd++) {
		if (fd == keep) continue;
		if (nul >= 0) TAWC_RAW(TAWC_SYS_dup3, nul, fd, 0, 0, 0, 0);
		else tawc_close(fd);
	}
	if (nul > 2) tawc_close((int)nul);
	long dfd = tawc_openat(-100, "/proc/self/fd",
			       0200000 /* O_DIRECTORY */ | B_CLOEXEC, 0);
	if (dfd < 0) {
		for (int fd = 3; fd < 4096; fd++)
			if (fd != keep) tawc_close(fd);
		return;
	}
	char buf[2048];
	for (;;) {
		long n = tawc_getdents64((int)dfd, buf, sizeof buf);
		if (n <= 0) break;
		for (long off = 0; off < n;) {
			unsigned short rl;
			bcopy_(&rl, buf + off + 16, sizeof rl);
			const char *name = buf + off + 19;
			long fd = 0;
			int digits = 0;
			for (const char *c = name; *c >= '0' && *c <= '9'; c++) {
				fd = fd * 10 + (*c - '0');
				digits++;
			}
			if (digits && fd > 2 && fd != keep && fd != dfd)
				tawc_close((int)fd);
			off += rl;
		}
	}
	tawc_close((int)dfd);
}

void tawcroot_ipc_broker_main(int listen_fd)
{
	g_start = now_sec();
	drop_inherited_fds(listen_fd);
	/* Pin no directory of the spawner's. */
	(void)TAWC_RAW(TAWC_SYS_chdir, (long)"/", 0, 0, 0, 0, 0);
	/* A clean slate: nothing blocked, the terminal's signals ignored
	 * (setsid'd already, but stray pgrp signals), SIGPIPE ignored. */
	uint64_t none = 0;
	TAWC_RAW(TAWC_SYS_rt_sigprocmask, 2 /* SET */, (long)&none, 0, 8, 0, 0);
	struct { unsigned long handler, flags, restorer, mask; } ign =
		{ 1 /* SIG_IGN */, 0, 0, 0 };
	(void)tawc_rt_sigaction(1 /* SIGHUP */, &ign, 0, 8);
	(void)tawc_rt_sigaction(2 /* SIGINT */, &ign, 0, 8);
	(void)tawc_rt_sigaction(13 /* SIGPIPE */, &ign, 0, 8);

	g_listen = listen_fd;
	long fl = tawc_fcntl(listen_fd, 3 /* F_GETFL */, 0);
	tawc_fcntl(listen_fd, 4 /* F_SETFL */, fl | B_NONBLOCK);
	tawc_fcntl(listen_fd, 2 /* F_SETFD */, 1 /* FD_CLOEXEC */);

	g_conns = map(sizeof *g_conns * MAX_CONNS);
	g_procs = map(sizeof *g_procs * MAX_PROCS);
	g_msq = map(sizeof *g_msq * IPC_MNI);
	g_sem = map(sizeof *g_sem * IPC_MNI);
	g_shm = map(sizeof *g_shm * IPC_SHMMNI);
	g_pshm = map(sizeof *g_pshm * IPC_PSHM_MAX);
	g_in = map(sizeof(struct ipc_req) + IPC_MAX_PAYLOAD);
	g_out = map(sizeof(struct ipc_rep) + IPC_MAX_PAYLOAD);

	g_epfd = (int)TAWC_RAW(TAWC_SYS_epoll_create1, B_CLOEXEC, 0, 0, 0, 0,
			       0);
	if (g_epfd < 0) tawc_exit_group(71);
	struct b_epev lev = { EPOLLIN_, 0xffffffffULL };
	TAWC_RAW(TAWC_SYS_epoll_ctl, g_epfd, 1, listen_fd, (long)&lev, 0, 0);

	for (;;) {
		conn_accept();
		/* The spawner connects once we run (it waits for our
		 * exec): give it a few seconds before idling out. */
		if (g_nconns == 0 && g_nobjects == 0 &&
		    (g_served || startup_over())) {
			/* Idle: give the name up. A client that connected
			 * since the last accept sees a reset and, like one
			 * refused after the close, starts a new broker. */
			tawc_close(g_listen);
			g_listen = -1;
			tawc_exit_group(0);
		}
		struct b_epev evs[64];
		long n = TAWC_RAW(TAWC_SYS_epoll_pwait, g_epfd, (long)evs, 64,
				  g_served ? -1 : 500, 0, 8);
		for (long i = 0; i < n; i++) {
			if (evs[i].data == 0xffffffffULL) continue;
			struct conn *c = &g_conns[evs[i].data];
			if (!c->used) continue;
			if (evs[i].events & EPOLLIN_) conn_serve(c);
			else if (evs[i].events & (EPOLLHUP_ | EPOLLERR_))
				conn_close(c);
		}
	}
}
