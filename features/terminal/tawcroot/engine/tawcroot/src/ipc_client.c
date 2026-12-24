/* The guest-process side of the IPC broker (include/ipc.h).
 *
 * Each process holds one connection (a reserved fd), opened on first
 * use. Requests and replies go over it under a process-wide lock; the
 * broker answers at once, so the lock is never held across a wait.
 * Each thread that waits has its own wake eventfd, registered with the
 * broker once (a wake slot); a wait is a handoff (resume.h) that polls
 * it in guest context, so signals interrupt it like the kernel's own
 * SysV waits (-EINTR after a handler, restarted otherwise).
 *
 * Processes: the broker groups connections by tgid, and a tgid with no
 * connection left has exited. So a fork child must not keep its
 * parent's connection: fork-like clones are handoffs too, and the
 * child's post phase drops the inherited one (tawcroot_ipc_after_fork).
 * exec keeps it (SEM_UNDO survives exec), carried in the exec state. A
 * CLONE_VM child (vfork, posix_spawn) shares our memory but not our
 * process: it gets a connection of its own per call and cannot wait.
 *
 * The broker is started on demand: the first client binds the
 * rootfs's abstract name, connects to it (the connection queues in the
 * backlog), and only then spawns `tawcroot --ipc-broker` on the
 * listening fd, so there is no window where the name is unserved. Two
 * first clients race on the bind; the loser connects to the winner. */

#include <stddef.h>
#include <stdint.h>

#include "errno_neg.h"
#include "fdtab.h"
#include "identity.h"
#include "io.h"
#include "ipc.h"
#include "path.h"
#include "path_scratch.h"
#include "raw_sys.h"
#include "resume.h"
#include "sysnr.h"
#include "tawc_string.h"
#include "tawc_uapi.h"
#include "usercopy.h"

#define C_CLOEXEC   02000000
#define C_NONBLOCK  04000
#define C_SEQPACKET 5
#define C_AF_UNIX   1
#define C_MSG_NOSIGNAL 0x4000
#define C_MSG_CMSG_CLOEXEC 0x40000000
#define C_SOL_SOCKET 1
#define C_SCM_RIGHTS 1
#define C_WCLONE 0x80000000
#define C_POLLIN 1

static uint64_t g_key_dev, g_key_ino;
static int g_conn = -1;
static long g_conn_pid;
/* This process: set at init, exec and fork. A CLONE_VM child (vfork,
 * posix_spawn) shares our memory, not our process. */
static long g_self_pid;
/* Fds being set up that a fork child must close (it doesn't know them
 * yet): the connection before it is reserved, a new wake eventfd. */
static int g_pending[2] = { -1, -1 };
static uint32_t g_seq;
static int g_lock;

#define N_WAKE 32
static struct {
	int used;
	int tid;
	int efd;
	int slot;
} g_wake[N_WAKE];

void tawcroot_ipc_set_key(uint64_t dev, uint64_t ino)
{
	g_key_dev = dev;
	g_key_ino = ino;
	g_self_pid = tawc_getpid();
}

void tawcroot_ipc_get_key(uint64_t *dev, uint64_t *ino)
{
	*dev = g_key_dev;
	*ino = g_key_ino;
}

/* ---------- lock ---------- */

static void lock(void)
{
	int expected = 0;
	if (__atomic_compare_exchange_n(&g_lock, &expected, 1, 0,
					__ATOMIC_ACQUIRE, __ATOMIC_RELAXED))
		return;
	for (;;) {
		if (__atomic_exchange_n(&g_lock, 2, __ATOMIC_ACQUIRE) == 0)
			return;
		(void)TAWC_RAW(TAWC_SYS_futex, (long)&g_lock, 128 | 0, 2, 0, 0,
			       0);
	}
}

static void unlock(void)
{
	if (__atomic_exchange_n(&g_lock, 0, __ATOMIC_RELEASE) == 2)
		(void)TAWC_RAW(TAWC_SYS_futex, (long)&g_lock, 128 | 1, 1, 0, 0,
			       0);
}

/* ---------- names ---------- */

struct c_sun {
	uint16_t family;
	char path[108];
};

static long sock_name(struct c_sun *sa)
{
	sa->family = C_AF_UNIX;
	size_t pos = 1;
	sa->path[0] = 0;
	long e = tawc_str_append(sa->path, sizeof sa->path, &pos,
				 IPC_SOCK_PREFIX);
	if (!e) e = tawc_str_append_dec(sa->path, sizeof sa->path, &pos,
					tawc_getuid());
	if (!e) e = tawc_str_append(sa->path, sizeof sa->path, &pos, "-");
	if (!e) e = tawc_str_append_dec(sa->path, sizeof sa->path, &pos,
					(long)g_key_dev);
	if (!e) e = tawc_str_append(sa->path, sizeof sa->path, &pos, "-");
	if (!e) e = tawc_str_append_dec(sa->path, sizeof sa->path, &pos,
					(long)g_key_ino);
	if (e) return e;
	return (long)(sizeof sa->family + pos);
}

int tawcroot_ipc_reserved_name(const char *sun_path, long len)
{
	static const char pfx[] = IPC_SOCK_PREFIX;
	if (len < (long)sizeof pfx || sun_path[0] != 0) return 0;
	for (size_t i = 0; i + 1 < sizeof pfx; i++)
		if (sun_path[1 + i] != pfx[i]) return 0;
	return 1;
}

/* ---------- transport ---------- */

struct c_iov { const void *base; size_t len; };
struct c_msghdr {
	void *name;
	uint32_t namelen, pad;
	struct c_iov *iov;
	size_t iovlen;
	void *control;
	size_t controllen;
	int flags, pad2;
};
struct c_cmsg {
	size_t len;
	int level, type;
	int fd;
	int pad;
};

static long send_req(int fd, const struct ipc_req *rq, const void *data,
		     size_t len, int pass_fd)
{
	struct c_iov iov[2] = { { rq, sizeof *rq }, { data, len } };
	struct c_cmsg cm = { sizeof(size_t) + 3 * sizeof(int), C_SOL_SOCKET,
			     C_SCM_RIGHTS, pass_fd, 0 };
	struct c_msghdr mh = { 0, 0, 0, iov, len ? 2 : 1, 0, 0, 0, 0 };
	if (pass_fd >= 0) {
		mh.control = &cm;
		mh.controllen = sizeof cm;
	}
	long n = TAWC_RAW(TAWC_SYS_sendmsg, fd, (long)&mh, C_MSG_NOSIGNAL, 0,
			  0, 0);
	return n == (long)(sizeof *rq + len) ? 0 : (n < 0 ? n : TAWC_EIO);
}

/* The reply to `seq`, its data into `out` (truncated to out_cap). */
static long recv_rep(int fd, uint32_t seq, struct ipc_rep *rep, void *out,
		     size_t out_cap, int *out_fd)
{
	for (;;) {
		struct c_iov iov[2] = { { rep, sizeof *rep }, { out, out_cap } };
		struct c_cmsg cm = { 0, 0, 0, -1, 0 };
		struct c_msghdr mh = { 0, 0, 0, iov, 2, &cm, sizeof cm, 0, 0 };
		long n;
		do {
			n = TAWC_RAW(TAWC_SYS_recvmsg, fd, (long)&mh,
				     C_MSG_CMSG_CLOEXEC, 0, 0, 0);
		} while (n == TAWC_EINTR);
		if (n <= 0) return n == 0 ? TAWC_ECONNRESET : n;
		int got_fd = -1;
		if (mh.controllen >= sizeof cm && cm.level == C_SOL_SOCKET &&
		    cm.type == C_SCM_RIGHTS)
			got_fd = cm.fd;
		if (n < (long)sizeof *rep || rep->seq != seq) {
			if (got_fd >= 0) tawc_close(got_fd);
			continue;
		}
		if (out_fd) *out_fd = got_fd;
		else if (got_fd >= 0) tawc_close(got_fd);
		return 0;
	}
}

static void identity(struct ipc_req *rq)
{
	tawc_identity id;
	tawcroot_identity_get(&id);
	rq->euid = id.euid;
	rq->egid = id.egid;
	rq->pid = (int32_t)tawc_getpid();
}

static long round_trip(int fd, uint32_t op, const int64_t a[6],
		       const void *data, size_t len, int pass_fd, void *out,
		       size_t out_cap, struct ipc_rep *rep, int *out_fd)
{
	struct ipc_req rq;
	for (size_t i = 0; i < sizeof rq; i++) ((char *)&rq)[i] = 0;
	rq.op = op;
	rq.seq = ++g_seq ? g_seq : ++g_seq;
	identity(&rq);
	rq.data_len = (uint32_t)len;
	if (a) for (int i = 0; i < 6; i++) rq.a[i] = a[i];
	long e = send_req(fd, &rq, data, len, pass_fd);
	if (e < 0) return e;
	e = recv_rep(fd, rq.seq, rep, out, out_cap, out_fd);
	return e;
}

/* ---------- broker start ---------- */

static long new_socket(void)
{
	return TAWC_RAW(TAWC_SYS_socket, C_AF_UNIX, C_SEQPACKET | C_CLOEXEC, 0,
			0, 0, 0);
}

/* Start a broker serving `sa`: fork twice (the middle child with no
 * exit signal, so the guest never sees a SIGCHLD for it); the middle
 * one binds and listens, so the guest process never holds the
 * listener, then execs the broker on it in a session of its own and
 * reports through a CLOEXEC pipe whether the exec happened. 0 (serving,
 * by us or by a racing spawner), or -ENOSYS: no broker can run. */
static long spawn_broker(const struct c_sun *sa, long sl)
{
	long pid = TAWC_RAW(TAWC_SYS_clone, 0, 0, 0, 0, 0, 0);
	if (pid < 0) return TAWC_ENOSYS;
	if (pid == 0) {
		(void)tawc_setsid();
		long lfd = new_socket();
		if (lfd < 0) tawc_exit_group(1);
		long r = TAWC_RAW(TAWC_SYS_bind, lfd, (long)sa, sl, 0, 0, 0);
		if (r == TAWC_EADDRINUSE) tawc_exit_group(0);
		if (r == 0) r = TAWC_RAW(TAWC_SYS_listen, lfd, 128, 0, 0, 0, 0);
		int p[2];
		if (r < 0 ||
		    TAWC_RAW(TAWC_SYS_pipe2, (long)p, C_CLOEXEC, 0, 0, 0, 0) < 0)
			tawc_exit_group(1);
		long g = TAWC_RAW(TAWC_SYS_clone, 17 /* SIGCHLD */, 0, 0, 0, 0,
				  0);
		if (g == 0) {
			char fdbuf[16];
			size_t pos = 0;
			(void)tawc_str_append_dec(fdbuf, sizeof fdbuf, &pos, lfd);
			(void)tawc_fcntl((int)lfd, 2 /* F_SETFD */, 0);
			const char *argv[] = { "tawcroot-ipc", "--ipc-broker",
					       fdbuf, 0 };
			const char *envp[] = { 0 };
			TAWC_RAW(TAWC_SYS_execve, (long)tawcroot_self_host_path,
				 (long)argv, (long)envp, 0, 0, 0);
			(void)tawc_write(p[1], "x", 1);
			tawc_exit_group(127);
		}
		tawc_close(p[1]);
		char c;
		long n = g < 0 ? 1 : tawc_read(p[0], &c, 1);
		tawc_exit_group(n == 0 ? 0 : 1);
	}
	int status = 0;
	long w = TAWC_RAW(TAWC_SYS_wait4, pid, (long)&status, C_WCLONE, 0, 0, 0);
	return w == pid && status == 0 ? 0 : TAWC_ENOSYS;
}

/* A connected, greeted socket, starting the broker when nobody serves
 * the name. Not being able to reach one at all reads as a kernel
 * without SysV IPC: -ENOSYS. */
static long open_conn(void)
{
	struct c_sun sa;
	long sl = sock_name(&sa);
	if (sl < 0) return TAWC_ENOSYS;
	for (int attempt = 0; attempt < 8; attempt++) {
		long fd = new_socket();
		if (fd < 0) return fd == TAWC_EMFILE || fd == TAWC_ENFILE
				? fd : TAWC_ENOSYS;
		g_pending[0] = (int)fd;
		long r = TAWC_RAW(TAWC_SYS_connect, fd, (long)&sa, sl, 0, 0, 0);
		if (r == TAWC_ECONNREFUSED) {
			r = spawn_broker(&sa, sl);
			if (r == 0)
				r = TAWC_RAW(TAWC_SYS_connect, fd, (long)&sa, sl,
					     0, 0, 0);
		}
		if (r == 0) {
			struct ipc_rep rep;
			r = round_trip((int)fd, IPC_OP_HELLO, 0, 0, 0, -1, 0, 0,
				       &rep, 0);
			if (r == 0) return fd;   /* still pending */
		}
		g_pending[0] = -1;
		tawc_close((int)fd);
		/* A broker shutting down as we connected: try again. */
		if (r != TAWC_ECONNRESET && r != TAWC_EPIPE &&
		    r != TAWC_ECONNREFUSED)
			return TAWC_ENOSYS;
	}
	return TAWC_ENOSYS;
}

/* A CLONE_VM child of this process: not our process. */
static int foreign_process(void)
{
	return g_self_pid && g_self_pid != tawc_getpid();
}

/* The process connection, opening it. -errno. Caller holds the lock. */
static long conn_locked(void)
{
	if (g_conn >= 0) return g_conn;
	long fd = open_conn();
	if (fd < 0) return fd;
	long r = tawcroot_fd_reserve((int)fd);
	g_pending[0] = -1;
	if (r < 0) {
		tawc_close((int)fd);
		return r;
	}
	g_conn = (int)r;
	g_conn_pid = tawc_getpid();
	return g_conn;
}

static void drop_conn_locked(void)
{
	if (g_conn < 0) return;
	tawcroot_fd_forget_reserved(g_conn);
	tawc_close(g_conn);
	g_conn = -1;
	static const uint64_t one = 1;
	for (int i = 0; i < N_WAKE; i++) {
		if (!g_wake[i].used) continue;
		/* Wake a thread polling it: it retries and sees the broker
		 * gone instead of waiting forever. */
		(void)tawc_write(g_wake[i].efd, &one, sizeof one);
		tawcroot_fd_forget_reserved(g_wake[i].efd);
		tawc_close(g_wake[i].efd);
		g_wake[i].used = 0;
	}
}

static long call(uint32_t op, const int64_t a[6], const void *data,
		 size_t len, int pass_fd, void *out, size_t out_cap,
		 struct ipc_rep *rep, int *out_fd)
{
	if (out_fd) *out_fd = -1;
	long fd, r;
	if (foreign_process()) {
		/* A vfork/posix_spawn child: a connection of its own, for
		 * this call only. */
		fd = open_conn();
		if (fd < 0) return fd;
		r = round_trip((int)fd, op, a, data, len, pass_fd, out, out_cap,
			       rep, out_fd);
		g_pending[0] = -1;
		tawc_close((int)fd);
		return r < 0 ? TAWC_EIDRM : rep->rv;
	}
	lock();
	fd = conn_locked();
	r = fd < 0 ? fd : round_trip((int)fd, op, a, data, len, pass_fd, out,
				     out_cap, rep, out_fd);
	if (fd >= 0 && r < 0) {
		/* The broker is gone, and with it every object. */
		drop_conn_locked();
		r = TAWC_EIDRM;
	}
	unlock();
	return r < 0 ? r : rep->rv;
}

long tawcroot_ipc_call(uint32_t op, const int64_t a[6], const void *data,
		       size_t len, void *out, size_t out_cap,
		       struct ipc_rep *rep, int *out_fd)
{
	return call(op, a, data, len, -1, out, out_cap, rep, out_fd);
}

long tawcroot_ipc_call_fd(uint32_t op, const int64_t a[6], const void *data,
			  size_t len, int pass_fd, struct ipc_rep *rep)
{
	return call(op, a, data, len, pass_fd, 0, 0, rep, 0);
}

int tawcroot_ipc_foreign(void)
{
	return foreign_process();
}

/* ---------- wake slots ---------- */

int tawcroot_ipc_wake_slot(void)
{
	if (foreign_process()) return IPC_NO_WAKE;
	int tid = (int)TAWC_RAW(TAWC_SYS_gettid, 0, 0, 0, 0, 0, 0);
	lock();
	int freei = -1;
	for (int i = 0; i < N_WAKE; i++) {
		if (g_wake[i].used && g_wake[i].tid == tid) {
			int s = g_wake[i].slot;
			unlock();
			return s;
		}
		if (!g_wake[i].used && freei < 0) freei = i;
	}
	long pid = tawc_getpid();
	if (freei < 0) {
		/* Reclaim the slots of threads that have exited. */
		for (int i = 0; i < N_WAKE; i++) {
			if (TAWC_RAW(TAWC_SYS_tgkill, pid, g_wake[i].tid, 0, 0,
				     0, 0) != TAWC_ESRCH)
				continue;
			int64_t a[6] = { g_wake[i].slot, 0, 0, 0, 0, 0 };
			struct ipc_rep rep;
			if (g_conn >= 0)
				(void)round_trip(g_conn, IPC_OP_WAKE_DROP, a, 0,
						 0, -1, 0, 0, &rep, 0);
			tawcroot_fd_forget_reserved(g_wake[i].efd);
			tawc_close(g_wake[i].efd);
			g_wake[i].used = 0;
			if (freei < 0) freei = i;
		}
	}
	int slot = IPC_NO_WAKE;
	long fd = freei < 0 ? -1 : conn_locked();
	long efd = fd < 0 ? -1 : TAWC_RAW(TAWC_SYS_eventfd2, 0,
					  C_CLOEXEC | C_NONBLOCK, 0, 0, 0, 0);
	if (efd >= 0) g_pending[1] = (int)efd;
	if (efd >= 0) {
		struct ipc_rep rep;
		long r = round_trip((int)fd, IPC_OP_WAKE_REGISTER, 0, 0, 0,
				    (int)efd, 0, 0, &rep, 0);
		long rv = r < 0 ? r : rep.rv;
		long res = rv >= 0 ? tawcroot_fd_reserve((int)efd) : -1;
		g_pending[1] = -1;
		if (rv >= 0 && res >= 0) {
			g_wake[freei].used = 1;
			g_wake[freei].tid = tid;
			g_wake[freei].efd = (int)res;
			g_wake[freei].slot = (int)rv;
			slot = (int)rv;
		} else if (res < 0) {
			tawc_close((int)efd);
		}
		if (r < 0) drop_conn_locked();
	}
	unlock();
	return slot;
}

/* The calling thread's wake fd for `slot`, or -1 (slot gone, or no
 * longer this thread's: a stale number must not be read). */
static int wake_fd(int slot)
{
	if (slot < 0) return -1;
	int tid = (int)TAWC_RAW(TAWC_SYS_gettid, 0, 0, 0, 0, 0, 0);
	for (int i = 0; i < N_WAKE; i++)
		if (g_wake[i].used && g_wake[i].slot == slot &&
		    g_wake[i].tid == tid)
			return g_wake[i].efd;
	return -1;
}

/* ---------- waits ---------- */

struct wait_scratch {
	struct { int32_t fd; int16_t events, revents; } pfd;
	struct { long sec, nsec; } ts;
	uint64_t deadline;
	int32_t slot;
	int32_t pad;
};

/* Without a wake slot (more threads waiting than slots, a CLONE_VM
 * child) a wait polls: it sleeps this long and retries. */
#define POLL_NS 10000000ULL

static uint64_t mono_ns(void)
{
	struct { long s, ns; } ts = { 0, 0 };
	TAWC_RAW(TAWC_SYS_clock_gettime, 1 /* MONOTONIC */, (long)&ts, 0, 0,
		 0, 0);
	return (uint64_t)ts.s * 1000000000ULL + (uint64_t)ts.ns;
}

long tawcroot_ipc_wait(void *ucv, int slot, int retry_post,
		       uint64_t deadline_ns)
{
	ucontext_t *uc = ucv;
	int efd = wake_fd(slot);
	struct tawc_handoff h;
	if (tawcroot_handoff_begin(&h) < 0) return TAWC_EAGAIN;
	struct wait_scratch *sc = h.scratch;
	for (size_t i = 0; i < sizeof *sc; i++) ((char *)sc)[i] = 0;
	sc->pfd.fd = efd;
	sc->pfd.events = C_POLLIN;
	sc->deadline = deadline_ns;
	sc->slot = efd >= 0 ? slot : -1;
	long tsp = 0;
	uint64_t left = ~0ULL;
	if (deadline_ns) {
		uint64_t now = mono_ns();
		left = deadline_ns > now ? deadline_ns - now : 0;
	}
	if (efd < 0 && left > POLL_NS) left = POLL_NS;
	if (left != ~0ULL) {
		sc->ts.sec = (long)(left / 1000000000ULL);
		sc->ts.nsec = (long)(left % 1000000000ULL);
		tsp = (long)(uintptr_t)&sc->ts;
	}
	const long a[6] = { efd >= 0 ? (long)(uintptr_t)&sc->pfd : 0,
			    efd >= 0, tsp, 0, 8, 0 };
	return tawcroot_handoff_commit(uc, &h, TAWC_SYS_ppoll, a, retry_post,
				       sizeof *sc);
}

int tawcroot_ipc_wait_expired(const void *scratch, size_t len,
			      uint64_t *deadline_ns)
{
	struct wait_scratch sc;
	*deadline_ns = 0;
	if (len < sizeof sc) return 0;
	__builtin_memcpy(&sc, scratch, sizeof sc);
	/* Drain the wakeup that ended the wait, if any. */
	int efd = wake_fd(sc.slot);
	if (efd >= 0) {
		uint64_t v;
		(void)tawc_read(efd, &v, sizeof v);
	}
	*deadline_ns = sc.deadline;
	return sc.deadline && mono_ns() >= sc.deadline;
}

/* ---------- fork and exec ---------- */

void tawcroot_ipc_after_fork(int shared_files)
{
	/* Every fork comes here: write only what changes (each first
	 * write is a copy-on-write fault). */
	if (g_lock) g_lock = 0;
	g_self_pid = tawc_getpid();
	/* The parent's connection and wake fds: closing our copies keeps
	 * the parent's process alive in the broker only as long as the
	 * parent itself. With CLONE_FILES they are the parent's own:
	 * forget them instead. */
	for (int i = 0; i < 2; i++) {
		if (g_pending[i] < 0) continue;
		if (!shared_files) tawc_close(g_pending[i]);
		g_pending[i] = -1;
	}
	if (shared_files) {
		g_conn = -1;
		for (int i = 0; i < N_WAKE; i++) g_wake[i].used = 0;
	} else {
		drop_conn_locked();
	}
	if (g_conn_pid) g_conn_pid = 0;
	if (!tawcroot_ipc_shm_attached_ids(0, 0)) return;
	TAWCROOT_PATH_SCRATCH_AUTO(scratch);
	int *ids = (int *)scratch->buf[0];
	size_t n = tawcroot_ipc_shm_attached_ids(
		ids, sizeof scratch->buf[0] / sizeof *ids);
	if (n) {
		struct ipc_rep rep;
		if (tawcroot_ipc_call(IPC_OP_SHM_INHERIT, 0, ids,
				      n * sizeof ids[0], 0, 0, &rep, 0) < 0)
			tawcroot_ipc_shm_forget_all();
	}
}

int tawcroot_ipc_conn_fd(void)
{
	return g_conn >= 0 && !foreign_process() ? g_conn : -1;
}

void tawcroot_ipc_before_exec(void)
{
	int fd = tawcroot_ipc_conn_fd();
	if (fd >= 0) (void)tawc_fcntl(fd, 2 /* F_SETFD */, 0);
}

void tawcroot_ipc_exec_failed(void)
{
	int fd = tawcroot_ipc_conn_fd();
	if (fd >= 0) (void)tawc_fcntl(fd, 2, 1 /* FD_CLOEXEC */);
}

void tawcroot_ipc_after_exec(int fd)
{
	if (fd < TAWCROOT_RESERVED_FD_BASE ||
	    tawcroot_fd_record_reserved(fd) < 0)
		return;
	(void)tawc_fcntl(fd, 2, 1 /* FD_CLOEXEC */);
	g_conn = fd;
	g_conn_pid = tawc_getpid();
	g_self_pid = g_conn_pid;
	struct ipc_rep rep;
	(void)tawcroot_ipc_call(IPC_OP_EXEC, 0, 0, 0, 0, 0, &rep, 0);
}
