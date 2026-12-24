/* SysV IPC and POSIX /dev/shm names through a per-rootfs broker
 * (notes/tawcroot/ipc-broker.md).
 *
 * Android kernels have no CONFIG_SYSVIPC, and tawcroot's handler only
 * sees one process. The broker is a tawcroot process (`--ipc-broker`)
 * that plays the kernel's part for the objects every guest process of
 * a rootfs shares: message queues, semaphore sets, shared memory, and
 * the /dev/shm namespace.
 * Clients talk to it over a SOCK_SEQPACKET connection on an abstract
 * socket named after the rootfs (ipc_client.c); requests are answered
 * at once, never parked. A call that must wait gets IPC_WOULD_BLOCK and
 * the client waits on its thread's wake eventfd in guest context (a
 * handoff, resume.h), then retries: the broker only ever notifies a
 * waiter, it never commits an operation to one that may be gone. */

#pragma once

#include <stddef.h>
#include <stdint.h>

/* Limits, the kernel's defaults (ipc/util.h, include/uapi/linux/msg.h,
 * sem.h, shm.h). */
#define IPC_MNI       32768   /* id slots per kind; the seq multiplier */
#define IPC_MSGMNI    32000
#define IPC_SEMMNI    32000
#define IPC_MSGMAX    8192
#define IPC_MSGMNB    16384
#define IPC_SEMMSL    32000
#define IPC_SEMMNS    (IPC_SEMMSL * IPC_SEMMNI)
#define IPC_SEMOPM    500
#define IPC_SEMVMX    32767
#define IPC_SEMAEM    IPC_SEMVMX
#define IPC_SHMMIN    1
#define IPC_SHMMNI    4096
#define IPC_SHMMAX    (0x7fffffffffffffffUL - (1UL << 24))
#define IPC_SHMALL    (0x7fffffffffffffffUL - (1UL << 24))
#define IPC_PSHM_MAX  4096    /* /dev/shm names */
#define IPC_PSHM_NAME 255
/* The memfd name of every /dev/shm segment, so shm.c can tell one. */
#define IPC_PSHM_MEMFD_NAME "tawcroot-shm"

/* rv of a /dev/shm request on a name another process is migrating
 * (shm.c): retry shortly. */
#define IPC_BUSY (-100001L)

/* The largest request or reply payload (semctl SETALL/GETALL of a full
 * set, IPC_SEMMSL shorts, plus slack). */
#define IPC_MAX_PAYLOAD (2 * IPC_SEMMSL + 4096)

enum ipc_op {
	IPC_OP_HELLO = 1,
	IPC_OP_WAKE_REGISTER,   /* SCM_RIGHTS eventfd -> rv slot */
	IPC_OP_WAKE_DROP,       /* slot (a thread gone) */
	IPC_OP_EXEC,            /* the process execs: drop shm attaches, wakes */
	IPC_OP_MSGGET,          /* key, flags */
	IPC_OP_MSGSND,          /* id, flags, wake; data: long mtype + text */
	IPC_OP_MSGRCV,          /* id, size, type, flags, wake */
	IPC_OP_MSGCTL,          /* id, cmd; data in/out: msqid64_ds */
	IPC_OP_SEMGET,          /* key, nsems, flags */
	IPC_OP_SEMOP,           /* id, nsops, wake; data: struct sembuf[] */
	IPC_OP_SEMCTL,          /* id, semnum, cmd, val; data in/out */
	IPC_OP_SHMGET,          /* key, size, flags */
	IPC_OP_SHMAT,           /* id, flags -> fd (SCM_RIGHTS), v[0] size */
	IPC_OP_SHMDT,           /* id */
	IPC_OP_SHMCTL,          /* id, cmd; data in/out */
	IPC_OP_SHM_INHERIT,     /* data: int ids[] attached in a fork child */
	IPC_OP_SEM_NSEMS,       /* id -> nsems, no permission check */
	IPC_OP_PSHM_OPEN,       /* flags, mode; data: name -> fd, rv 1 created;
				 * out: int64 mode, nlink */
	IPC_OP_PSHM_PEEK,       /* data: name -> fd and out, not an open */
	IPC_OP_PSHM_UNLINK,     /* data: name */
	IPC_OP_PSHM_LINK,       /* a[0] old len; data: old new */
	IPC_OP_PSHM_RENAME,     /* a[0] old len, a[1] noreplace; data: old new */
	IPC_OP_PSHM_MIGRATE,    /* begin: a[0] 1, a[1] dev, a[2] ino, data:
				 * name -> token; end: a[0] 0, a[1] token,
				 * SCM_RIGHTS the new fd or none */
	IPC_OP_PROC_LIST,       /* a[0] kind -> data: /proc/sysvipc text */
	IPC_OP_COUNT_
};

/* rv of a request that must wait: the caller waits on its wake slot (or
 * polls, without one) and retries. Never seen by guests. */
#define IPC_WOULD_BLOCK (-100000L)

/* No wake slot: a request that would block fails -EAGAIN instead. */
#define IPC_NO_WAKE (-1)

struct ipc_req {
	uint32_t op;
	uint32_t seq;
	int32_t  pid;           /* the caller's tgid */
	uint32_t euid, egid;    /* the caller's virtual identity */
	uint32_t data_len;
	int64_t  a[6];
};

struct ipc_rep {
	uint32_t seq;           /* the request's */
	uint32_t data_len;
	int64_t  rv;
	int64_t  v[2];
};

/* The abstract socket name: "\0tawcroot-ipc<N>-<uid>-<dev>-<ino>" of
 * the top-level rootfs dir, N the protocol version: bump it whenever
 * the protocol changes, so builds that differ (an app update during a
 * session) never share a broker. The client refuses guest binds and
 * connects with this prefix. */
#define IPC_SOCK_PREFIX "tawcroot-ipc2-"

/* ---- broker (ipc_broker.c) ---- */

/* `tawcroot --ipc-broker <fd>`: serve the listening socket `fd`. */
__attribute__((noreturn)) void tawcroot_ipc_broker_main(int listen_fd);

/* ---- client (ipc_client.c) ---- */

/* The rootfs this process's IPC namespace belongs to: set at top-level
 * init, carried across exec (exec_state) and chroot. */
void tawcroot_ipc_set_key(uint64_t dev, uint64_t ino);
void tawcroot_ipc_get_key(uint64_t *dev, uint64_t *ino);

/* One request/reply round trip on the process connection. `out_fd`
 * (may be NULL) receives an SCM_RIGHTS fd, or -1. Returns the reply rv
 * (-errno, IPC_WOULD_BLOCK, or a result) and fills `rep`. */
long tawcroot_ipc_call(uint32_t op, const int64_t a[6], const void *data,
		       size_t len, void *out, size_t out_cap,
		       struct ipc_rep *rep, int *out_fd);

/* The same, passing `pass_fd` (-1: none) by SCM_RIGHTS. */
long tawcroot_ipc_call_fd(uint32_t op, const int64_t a[6], const void *data,
			  size_t len, int pass_fd, struct ipc_rep *rep);

/* A CLONE_VM child of this process (one connection per call). */
int tawcroot_ipc_foreign(void);

/* The calling thread's wake slot, registering one if needed;
 * IPC_NO_WAKE when none can be had. */
int tawcroot_ipc_wake_slot(void);

/* Wait for the calling thread's wake eventfd in guest context, then
 * call `retry_post` (a TAWC_HANDOFF_POST_* id) with the guest's original
 * args. `deadline_ns` is CLOCK_MONOTONIC, 0 = none. */
long tawcroot_ipc_wait(void *uc, int slot, int retry_post,
		       uint64_t deadline_ns);

/* Deadline of the wait whose post phase is running (0 = none), and
 * whether it has passed. For semtimedop. */
int tawcroot_ipc_wait_expired(const void *scratch, size_t len,
			      uint64_t *deadline_ns);

/* Fork child (after a fork-like clone; `shared_files`: CLONE_FILES):
 * drop the parent's connection and wake slots, re-register inherited
 * SysV shm attaches. */
void tawcroot_ipc_after_fork(int shared_files);

/* exec: the connection fd to carry in the exec state, or -1 (none, or
 * not this process's: a vfork child). before_exec makes it inheritable
 * right before the execveat; exec_failed undoes that. */
int tawcroot_ipc_conn_fd(void);
void tawcroot_ipc_before_exec(void);
/* --exec-child: adopt the carried connection and tell the broker the
 * old image is gone (its wake fds, its SysV shm attaches). */
void tawcroot_ipc_after_exec(int fd);
/* The exec failed after tawcroot_ipc_before_exec. */
void tawcroot_ipc_exec_failed(void);

/* True for an abstract sun_path the guest may not bind or connect. */
int tawcroot_ipc_reserved_name(const char *sun_path, long len);

/* SysV shm attach table (syscalls_ipc.c), for fork re-registration;
 * out == NULL counts. */
size_t tawcroot_ipc_shm_attached_ids(int *out, size_t cap);
void tawcroot_ipc_shm_forget_all(void);

void tawcroot_ipc_register(void);
