/* ioctl: the termios2 and netdevice fallbacks for Android's ioctl
 * allowlist. Everything else passes through. */

#include <stddef.h>
#include <stdint.h>

#include "dispatch.h"
#include "errno_neg.h"
#include "fdtab.h"
#include "ioctl_cmds.h"
#include "io.h"
#include "raw_sys.h"
#include "resume.h"
#include "sysnr.h"
#include "tawc_uapi.h"
#include "usercopy.h"

/* termios2 ioctls: Android's tty xperm allowlist covers TCGETS/TCSETS*
 * but on some policies (the Android 15 emulator) not the termios2
 * family, which SELinux refuses with EACCES. glibc's tcgetattr only
 * falls back on EINVAL, so bash decides stdin is no tty (no prompt).
 * The native ioctl goes first (other devices allow it); only EACCES
 * falls back to the legacy one. The first 36 bytes are shared; termios2
 * adds c_ispeed/c_ospeed, zeroed on get and dropped on set — CBAUD in
 * c_cflag still carries the speed. */
#define TAWC_KERN_TERMIOS_SIZE   36  /* asm/termbits.h: 4*4 + 1 + 19 */
#define TAWC_KERN_TERMIOS2_TAIL   8  /* speed_t c_ispeed + speed_t c_ospeed */

static long handle_tcgets2_fallback(long fd, unsigned int legacy, long arg)
{
	unsigned char buf[TAWC_KERN_TERMIOS_SIZE + TAWC_KERN_TERMIOS2_TAIL] =
		{0};
	long rv = TAWC_RAW(TAWC_SYS_ioctl, fd,
	                   (long)legacy, (long)buf, 0, 0, 0);
	if (rv < 0) return rv;
	long e = tawc_copy_to_guest((void *)(uintptr_t)arg, buf, sizeof buf);
	return e < 0 ? TAWC_EFAULT : rv;
}

static long handle_tcsets2_fallback(long fd, unsigned int legacy, long arg)
{
	unsigned char buf[TAWC_KERN_TERMIOS_SIZE];
	long e = tawc_copy_from_guest(buf, sizeof buf,
	                              (const void *)(uintptr_t)arg);
	if (e < 0) return TAWC_EFAULT;
	return TAWC_RAW(TAWC_SYS_ioctl, fd,
	                (long)legacy, (long)buf, 0, 0, 0);
}

/* Read-only netdevice ioctls answer the same on any socket family, but
 * Android allows them only on inet sockets; glibc's if_indextoname uses
 * AF_UNIX (libtorrent then skips every tracker). On EACCES, retry on a
 * transient AF_INET socket. */
static long netdev_ioctl_on_inet(unsigned int cmd, long arg)
{
	long s = TAWC_RAW(TAWC_SYS_socket, 2 /* AF_INET */,
			  2 /* SOCK_DGRAM */ | O_CLOEXEC, 0, 0, 0, 0);
	if (s < 0) return TAWC_EACCES;
	long rv = TAWC_RAW(TAWC_SYS_ioctl, s, (long)cmd, arg, 0, 0, 0);
	tawc_close((int)s);
	return rv;
}

enum { TERMIOS2_GET, TERMIOS2_SET, NETDEV_GET };

static const struct ioctl_cmd {
	uint32_t cmd;
	uint8_t  kind;
	uint32_t legacy;
} g_cmds[] = {
#define ENTRY(cmd, kind, legacy) { cmd, kind, legacy },
	TAWC_IOCTL_TRAPPED(ENTRY)
#undef ENTRY
};
#define N_CMDS (sizeof g_cmds / sizeof g_cmds[0])

static const struct ioctl_cmd *find_cmd(unsigned int cmd)
{
	for (size_t i = 0; i < N_CMDS; i++)
		if (g_cmds[i].cmd == cmd) return &g_cmds[i];
	return 0;
}

/* The termios2 sets run as handoffs (resume.h): the drain variants
 * wait for the tty's output, and every set from a background job must
 * meet SIGTTOU, which the handler's blocked mask would let through. The
 * EACCES fallback to the legacy cmd is chained from the post phase. */
static long tcsets2_post(ucontext_t *uc, long rv,
			 const tawcroot_syscall_args *orig, void *scratch,
			 size_t len)
{
	(void)scratch;
	(void)len;
	const struct ioctl_cmd *c = find_cmd((unsigned int)orig->b);
	if (rv != TAWC_EACCES || !c || c->kind != TERMIOS2_SET) return rv;
	unsigned char buf[TAWC_KERN_TERMIOS_SIZE];
	if (tawc_copy_from_guest(buf, sizeof buf,
				 (const void *)(uintptr_t)orig->c) < 0)
		return TAWC_EFAULT;
	struct tawc_handoff h;
	if (tawcroot_handoff_begin(&h) < 0)
		return TAWC_RAW(TAWC_SYS_ioctl, orig->a, (long)c->legacy,
				(long)buf, 0, 0, 0);
	__builtin_memcpy(h.scratch, buf, sizeof buf);
	const long a[6] = { orig->a, (long)c->legacy,
			    (long)(uintptr_t)h.scratch, 0, 0, 0 };
	return tawcroot_handoff_commit(uc, &h, TAWC_SYS_ioctl, a,
				       TAWC_HANDOFF_POST_NONE, sizeof buf);
}

static long handle_ioctl(const tawcroot_syscall_args *args, ucontext_t *uc)
{
	long fd  = args->a;
	unsigned int cmd = (unsigned int)args->b;
	long arg = args->c;

	const struct ioctl_cmd *ent = find_cmd(cmd);
	if (ent && ent->kind == TERMIOS2_SET) {
		const long a[6] = { args->a, args->b, args->c,
				    args->d, args->e, args->f };
		long h = tawcroot_handoff(uc, TAWC_SYS_ioctl, a,
					  TAWC_HANDOFF_POST_TCSETS2, 0, 0);
		if (h == TAWCROOT_RV_RESUMED) return h;
	}

	long rv = TAWC_RAW(TAWC_SYS_ioctl, fd, args->b, arg,
	                   args->d, args->e, args->f);
	if (rv != TAWC_EACCES) return rv;
	/* Only g_cmds trap; anything else (a rescue re-run, a hosted
	 * test) is forwarded as is. */
	for (size_t i = 0; i < N_CMDS; i++) {
		if (g_cmds[i].cmd != cmd) continue;
		switch (g_cmds[i].kind) {
		case TERMIOS2_GET:
			return handle_tcgets2_fallback(fd, g_cmds[i].legacy, arg);
		case TERMIOS2_SET:
			return handle_tcsets2_fallback(fd, g_cmds[i].legacy, arg);
		case NETDEV_GET:   return netdev_ioctl_on_inet(cmd, arg);
		}
	}
	return rv;
}

void tawcroot_ioctl_register(void)
{
	tawcroot_dispatch_install(TAWC_SYS_ioctl, handle_ioctl);
	tawcroot_handoff_register_post(TAWC_HANDOFF_POST_TCSETS2, tcsets2_post);
	/* Trap only g_cmds: GPU, binder and tty ioctls are hot and would
	 * otherwise each pay a trap. */
	for (size_t i = 0; i < N_CMDS; i++)
		tawcroot_dispatch_trap_if(TAWC_SYS_ioctl, TAWC_TRAP_ARG_EQ, 1,
					  g_cmds[i].cmd);
}
