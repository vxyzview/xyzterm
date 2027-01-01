/*
 * Virtual path resolution.
 *
 * The guest sees rootfs as "/" plus a set of bind mounts.  Every path the
 * guest passes to the kernel is resolved here into a host absolute path:
 * components are walked inside the virtual tree, symlinks are resolved with
 * guest-root semantics, bind mounts are switched at their destination, and
 * ".." is clamped at "/" so the guest can never escape.
 *
 * System mounts (/proc, /sys, /dev, /system, ...) are passthrough: once a
 * path enters one of them the kernel resolves the remainder, which keeps
 * procfs magic links (self/exe, self/fd/N) and device nodes working.
 */
#include "xyzroot.h"
#include "arch.h"

#include <fcntl.h>
#include <sys/file.h>
#include <sys/mman.h>
#include <sys/stat.h>
#include <sys/syscall.h>
#include <time.h>

struct xyz_rootfs xyz_root;

static void cache_gen_map(const char *rootfs);

struct xyz_resolve_work {
	char key[XYZ_CACHE_KEY_MAX];
	char canon[XYZ_PATH_MAX];
	char todo[XYZ_PATH_MAX * 2];
	char host[XYZ_PATH_MAX];
	char target[XYZ_PATH_MAX];
	char newtodo[XYZ_PATH_MAX * 2];
	char comps[XYZ_PATH_MAX];
};

struct xyz_scratch {
	struct xyz_resolve_work resolve;
	char *base;
	size_t cap;
	size_t used;
};

static char g_main_scratch_arena[XYZ_SCRATCH_BYTES];
static struct xyz_scratch g_main_scratch = {
	.base = g_main_scratch_arena,
	.cap = sizeof(g_main_scratch_arena),
	.used = 0,
};

struct xyz_scratch *xyz_main_scratch(void)
{
	return &g_main_scratch;
}

struct xyz_scratch *xyz_scratch_new(void)
{
	size_t total = sizeof(struct xyz_scratch) + XYZ_SCRATCH_BYTES;
	long r = xyz_raw_syscall(SYS_mmap, 0, (long)total,
				  PROT_READ | PROT_WRITE,
				  MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
	if (r < 0 && r > -4096)
		return NULL;
	struct xyz_scratch *sc =
		(struct xyz_scratch *)(unsigned long)r;
	sc->base = (char *)(sc + 1);
	sc->cap = XYZ_SCRATCH_BYTES;
	sc->used = 0;
	return sc;
}

void xyz_scratch_free(struct xyz_scratch *sc)
{
	if (!sc || sc == &g_main_scratch)
		return;
	size_t total = sizeof(struct xyz_scratch) + XYZ_SCRATCH_BYTES;
	(void)xyz_raw_syscall(SYS_munmap, (long)sc, (long)total, 0, 0, 0, 0);
}

void xyz_scratch_reset(struct xyz_scratch *sc)
{
	if (sc)
		sc->used = 0;
}

void *xyz_scratch_alloc(struct xyz_scratch *sc, size_t n)
{
	if (!sc || n == 0)
		return NULL;
	n = (n + 15) & ~(size_t)15;
	if (n > sc->cap || sc->used > sc->cap - n)
		return NULL;
	void *p = sc->base + sc->used;
	sc->used += n;
	return p;
}

static int path_too_long(const char *s, size_t cap)
{
	return strlen(s) >= cap;
}

static void strip_trailing_slashes(char *s)
{
	size_t n = strlen(s);
	while (n > 1 && s[n - 1] == '/') {
		s[n - 1] = '\0';
		n--;
	}
}

static int copy_string(char *dst, size_t cap, const char *src)
{
	size_t n = strlen(src);
	if (n + 1 > cap)
		return -ENAMETOOLONG;
	/* src can point inside dst (e.g. xyz_resolve advancing `rest`). */
	memmove(dst, src, n + 1);
	return 0;
}

static int join_path(char *dst, size_t cap, const char *a, const char *b)
{
	size_t al = strlen(a);
	size_t bl = strlen(b);
	if (al + bl + 1 > cap)
		return -ENAMETOOLONG;
	memcpy(dst, a, al);
	memcpy(dst + al, b, bl + 1);
	return 0;
}

static long raw_lstat(const char *path, struct stat *st)
{
	return xyz_raw_syscall(SYS_newfstatat, AT_FDCWD, (long)path,
				(long)st, AT_SYMLINK_NOFOLLOW, 0, 0);
}

static long raw_readlink(const char *path, char *buf, size_t cap)
{
	return xyz_raw_syscall(SYS_readlinkat, AT_FDCWD, (long)path,
				(long)buf, (long)cap, 0, 0);
}

void xyz_normalize_guest(const char *in, char *out, size_t cap,
			  struct xyz_scratch *sc)
{
	if (!sc)
		sc = xyz_main_scratch();
	char *comps = sc->resolve.comps;
	size_t clen = 0;
	size_t olen = 0;
	const char *p = in ? in : "/";

	while (*p) {
		while (*p == '/')
			p++;
		if (!*p)
			break;
		const char *start = p;
		while (*p && *p != '/')
			p++;
		size_t n = (size_t)(p - start);
		if (n == 1 && start[0] == '.')
			continue;
		if (n == 2 && start[0] == '.' && start[1] == '.') {
			while (clen > 0 && comps[clen - 1] != '/')
				clen--;
			if (clen > 0)
				clen--;
			continue;
		}
		if (clen + 1 + n >= XYZ_PATH_MAX)
			break;
		comps[clen++] = '/';
		memcpy(comps + clen, start, n);
		clen += n;
	}

	if (cap < 2)
		return;
	if (clen == 0) {
		out[0] = '/';
		out[1] = '\0';
		return;
	}
	olen = clen < cap - 1 ? clen : cap - 1;
	memcpy(out, comps, olen);
	out[olen] = '\0';
}

int xyz_path_init(const char *rootfs, char *err, size_t errcap)
{
	char real[XYZ_PATH_MAX];
	struct stat st;

	if (!rootfs || !rootfs[0]) {
		snprintf(err, errcap, "no rootfs given");
		return -1;
	}
	if (!realpath(rootfs, real)) {
		snprintf(err, errcap, "rootfs %s: %s", rootfs, strerror(errno));
		return -1;
	}
	strip_trailing_slashes(real);
	if (stat(real, &st) != 0 || !S_ISDIR(st.st_mode)) {
		snprintf(err, errcap, "rootfs %s is not a directory", real);
		return -1;
	}
	if (path_too_long(real, sizeof(xyz_root.host))) {
		snprintf(err, errcap, "rootfs path too long");
		return -1;
	}
	copy_string(xyz_root.host, sizeof(xyz_root.host), real);
	xyz_root.host_len = (int)strlen(xyz_root.host);
	xyz_root.nbinds = 0;
	cache_gen_map(xyz_root.host);
	xyz_cache_clear();
	return 0;
}

static int is_system_passthrough(const char *src)
{
	static const char *const system_mounts[] = {
		"/proc", "/sys", "/dev", "/system", "/system_ext",
		"/vendor", "/product", "/odm", "/apex", "/linkerconfig",
	};
	for (size_t i = 0; i < sizeof(system_mounts) / sizeof(system_mounts[0]); i++) {
		size_t n = strlen(system_mounts[i]);
		if (strncmp(src, system_mounts[i], n) == 0 &&
		    (src[n] == '\0' || src[n] == '/'))
			return 1;
	}
	return 0;
}

int xyz_bind_add(const char *spec, char *err, size_t errcap)
{
	char buf[XYZ_PATH_MAX * 2];
	char src_in[XYZ_PATH_MAX];
	char dst_in[XYZ_PATH_MAX];
	char src_real[XYZ_PATH_MAX];
	char dst_norm[XYZ_PATH_MAX];
	int ro = 0;

	if (!spec || path_too_long(spec, sizeof(buf))) {
		snprintf(err, errcap, "bind spec too long");
		return -1;
	}
	copy_string(buf, sizeof(buf), spec);

	char *p = buf;
	char *colon = strchr(p, ':');
	char *src = p;
	char *dst = NULL;
	if (colon) {
		*colon = '\0';
		dst = colon + 1;
		char *colon2 = strchr(dst, ':');
		if (colon2) {
			*colon2 = '\0';
			if (strcmp(colon2 + 1, "ro") == 0)
				ro = 1;
		}
	}
	if (!src[0]) {
		snprintf(err, errcap, "empty bind source");
		return -1;
	}
	if (!dst || !dst[0])
		dst = src;
	if (copy_string(src_in, sizeof(src_in), src) ||
	    copy_string(dst_in, sizeof(dst_in), dst)) {
		snprintf(err, errcap, "bind path too long");
		return -1;
	}
	strip_trailing_slashes(src_in);
	strip_trailing_slashes(dst_in);

	if (!realpath(src_in, src_real)) {
		snprintf(err, errcap, "bind source %s: %s", src_in, strerror(errno));
		return -1;
	}
	strip_trailing_slashes(src_real);
	struct stat st;
	if (stat(src_real, &st) != 0 || !S_ISDIR(st.st_mode)) {
		snprintf(err, errcap, "bind source %s is not a directory", src_real);
		return -1;
	}
	if (dst_in[0] != '/') {
		char tmp[XYZ_PATH_MAX];
		if (snprintf(tmp, sizeof(tmp), "/%s", dst_in) >= (int)sizeof(tmp)) {
			snprintf(err, errcap, "bind destination too long");
			return -1;
		}
		copy_string(dst_in, sizeof(dst_in), tmp);
	}
	xyz_normalize_guest(dst_in, dst_norm, sizeof(dst_norm),
			      xyz_main_scratch());

	int slot = -1;
	for (int i = 0; i < xyz_root.nbinds; i++) {
		if (strcmp(xyz_root.binds[i].dst, dst_norm) == 0) {
			slot = i;
			break;
		}
	}
	if (slot < 0) {
		if (xyz_root.nbinds >= XYZ_MAX_BINDS) {
			snprintf(err, errcap, "too many binds (max %d)", XYZ_MAX_BINDS);
			return -1;
		}
		slot = xyz_root.nbinds++;
	}

	struct xyz_bind *b = &xyz_root.binds[slot];
	memset(b, 0, sizeof(*b));
	copy_string(b->src, sizeof(b->src), src_real);
	copy_string(b->dst, sizeof(b->dst), dst_norm);
	b->src_len = (int)strlen(b->src);
	b->dst_len = (int)strlen(b->dst);
	b->ro = ro;
	b->passthrough = (strcmp(b->src, b->dst) == 0 &&
			   is_system_passthrough(b->src));
	xyz_cache_clear();
	return 0;
}

/* Length of `prefix` if it is a component-wise prefix of `path`, else -1. */
static int prefix_len(const char *prefix, const char *path)
{
	size_t n = strlen(prefix);
	if (n == 1 && prefix[0] == '/')
		return 0;
	if (strncmp(prefix, path, n) != 0)
		return -1;
	if (path[n] == '\0' || path[n] == '/')
		return (int)n;
	return -1;
}

static int find_bind_for_guest(const char *guest)
{
	int best = -1;
	int best_len = -1;
	for (int i = 0; i < xyz_root.nbinds; i++) {
		int n = prefix_len(xyz_root.binds[i].dst, guest);
		if (n > best_len) {
			best_len = n;
			best = i;
		}
	}
	return best;
}

/* Is this guest prefix only a virtual parent directory of a bind mount?
 * Example: /dev may not exist in the rootfs while /dev/shm is a bind. */
static int is_bind_ancestor(const char *guest)
{
	size_t glen = strlen(guest);
	for (int i = 0; i < xyz_root.nbinds; i++) {
		const struct xyz_bind *b = &xyz_root.binds[i];
		if (strlen(b->dst) > glen && prefix_len(guest, b->dst) >= 0)
			return 1;
	}
	return 0;
}

static int map_guest_to_host(const char *guest, char *host, size_t cap,
			      int *loc_out, int *passthrough_out)
{
	int idx = find_bind_for_guest(guest);
	if (idx >= 0) {
		const struct xyz_bind *b = &xyz_root.binds[idx];
		if (b->dst_len == 1 && b->dst[0] == '/') {
			if (guest[1] == '\0') {
				if (copy_string(host, cap, b->src))
					return -ENAMETOOLONG;
			} else if (join_path(host, cap, b->src, guest) < 0) {
				return -ENAMETOOLONG;
			}
		} else {
			const char *suffix = guest + b->dst_len;
			if (join_path(host, cap, b->src, suffix) < 0)
				return -ENAMETOOLONG;
		}
		if (loc_out)
			*loc_out = idx;
		if (passthrough_out)
			*passthrough_out = b->passthrough;
		return 0;
	}
	if (strcmp(guest, "/") == 0) {
		if (copy_string(host, cap, xyz_root.host))
			return -ENAMETOOLONG;
	} else if (strcmp(xyz_root.host, "/") == 0) {
		if (copy_string(host, cap, guest))
			return -ENAMETOOLONG;
	} else {
		if (join_path(host, cap, xyz_root.host, guest) < 0)
			return -ENAMETOOLONG;
	}
	if (loc_out)
		*loc_out = -1;
	if (passthrough_out)
		*passthrough_out = 0;
	return 0;
}

/* Match `src` against `host`.  First try a normal prefix match.  If that
 * fails, look for `src` at a component boundary later in `host`: inside an
 * outer sandbox, /proc magic links expose the outer process's real host
 * path (which has the sandbox root prepended), while every path this
 * process itself passes to the kernel is in its own namespace.  Returns the
 * number of leading bytes of `host` covered, or -1. */
static int source_match(const char *src, const char *host, int allow_suffix)
{
	int n = prefix_len(src, host);
	if (n >= 0)
		return n;
	if (!allow_suffix)
		return -1;
	size_t sl = strlen(src);
	const char *p = host;
	while ((p = strstr(p, src)) != NULL) {
		if (p[sl] == '\0' || p[sl] == '/')
			return (int)((p - host) + sl);
		p++;
	}
	return -1;
}

int xyz_map_host_to_guest(const char *host, char *guest, size_t cap)
{
	int best_len = -1;
	int best_kind = -1;	/* -1 rootfs, >=0 bind */
	int n;

	n = source_match(xyz_root.host, host, 0);
	if (n >= 0) {
		best_len = n;
		best_kind = -1;
	}
	for (int i = 0; i < xyz_root.nbinds; i++) {
		n = source_match(xyz_root.binds[i].src, host, 0);
		if (n > best_len) {
			best_len = n;
			best_kind = i;
		}
	}
	if (best_len < 0) {
		/* Retry allowing a leading outer-sandbox prefix. */
		n = source_match(xyz_root.host, host, 1);
		if (n >= 0) {
			best_len = n;
			best_kind = -1;
		}
		for (int i = 0; i < xyz_root.nbinds; i++) {
			n = source_match(xyz_root.binds[i].src, host, 1);
			if (n > best_len) {
				best_len = n;
				best_kind = i;
			}
		}
	}
	if (best_len < 0)
		return -1;

	const char *suffix = host + best_len;
	if (best_kind < 0) {
		if (!*suffix) {
			if (copy_string(guest, cap, "/"))
				return -1;
		} else {
			if (copy_string(guest, cap, suffix))
				return -1;
		}
		return 0;
	}
	const struct xyz_bind *b = &xyz_root.binds[best_kind];
	if (!*suffix) {
		if (copy_string(guest, cap, b->dst))
			return -1;
	} else if (strcmp(b->dst, "/") == 0) {
		if (copy_string(guest, cap, suffix))
			return -1;
	} else {
		if (join_path(guest, cap, b->dst, suffix) < 0)
			return -1;
	}
	return 0;
}

/* ------------------------------------------------------------------ */
/* Resolution cache                                                   */
/* ------------------------------------------------------------------ */

struct cache_entry {
	uint32_t hash;
	uint64_t gen;
	uint32_t stamp;
	unsigned char follow;
	int loc;
	int passthrough;
	char key[XYZ_CACHE_KEY_MAX];
	char host[XYZ_PATH_MAX];
};

#define XYZ_CACHE_WAYS 2
#define XYZ_CACHE_SETS (XYZ_CACHE_SIZE / XYZ_CACHE_WAYS)

/* Small direct-mapped cache of verified real (non-symlink) directories.
 * Clearing the main cache (on any mutation) also invalidates this one. */
#define XYZ_DIR_CACHE_SIZE 1024
struct dir_cache_entry {
	uint32_t hash;
	uint64_t gen;
	char path[XYZ_CACHE_KEY_MAX];
};

/* The cache lives in MAP_SHARED anonymous memory so fork children inherit
 * both the entries and the locks.  A child that resolves a library path
 * makes it available to its siblings and parent instead of each command
 * starting cold. */
struct path_cache_shared {
	struct cache_entry entries[XYZ_CACHE_SIZE];
	struct dir_cache_entry dirs[XYZ_DIR_CACHE_SIZE];
	int locks[XYZ_CACHE_SETS];
	uint64_t gen;
	uint32_t tick;
};

/* A small file-backed page shared by every xyzroot process using the same
 * cache directory (terminal tabs).  A generation bump invalidates all
 * processes' in-memory entries without wiping any arrays. */
#define XYZ_CACHE_GEN_MAGIC 0x58595a43u
#define XYZ_CACHE_GEN_VERSION 1u
struct cache_gen_page {
	uint32_t magic;
	uint32_t version;
	uint64_t gen;
};

static struct cache_gen_page *g_cache_gen;

static void cache_gen_map(const char *rootfs)
{
	char path[XYZ_PATH_MAX + 64];
	const char *dir = getenv("XYZROOT_CACHE_DIR");
	g_cache_gen = NULL;
	if (dir && dir[0]) {
		if (snprintf(path, sizeof(path), "%s/xyzroot.cache.gen",
			     dir) >= (int)sizeof(path))
			return;
	} else {
		if (snprintf(path, sizeof(path), "%s/.xyzroot-cache.gen",
			     rootfs) >= (int)sizeof(path))
			return;
	}
	int fd = open(path, O_RDWR | O_CREAT | O_CLOEXEC | O_NOFOLLOW,
		      0600);
	if (fd < 0)
		return;
	if (flock(fd, LOCK_EX) != 0) {
		close(fd);
		return;
	}
	if (ftruncate(fd, 4096) != 0) {
		flock(fd, LOCK_UN);
		close(fd);
		return;
	}
	void *m = mmap(NULL, 4096, PROT_READ | PROT_WRITE, MAP_SHARED,
			fd, 0);
	flock(fd, LOCK_UN);
	close(fd);
	if (m == MAP_FAILED)
		return;
	struct cache_gen_page *g = (struct cache_gen_page *)m;
	if (g->magic != XYZ_CACHE_GEN_MAGIC ||
	    g->version != XYZ_CACHE_GEN_VERSION || g->gen == 0) {
		g->magic = XYZ_CACHE_GEN_MAGIC;
		g->version = XYZ_CACHE_GEN_VERSION;
		__atomic_store_n(&g->gen, 1, __ATOMIC_RELEASE);
	}
	g_cache_gen = g;
}

static uint64_t cache_gen_value(struct path_cache_shared *c)
{
	if (g_cache_gen)
		return __atomic_load_n(&g_cache_gen->gen, __ATOMIC_ACQUIRE);
	return __atomic_load_n(&c->gen, __ATOMIC_ACQUIRE);
}

static struct path_cache_shared g_cache_fallback;
static struct path_cache_shared *g_cache;
static int g_cache_shared;
static pid_t g_cache_pid;
static int g_cache_init_lock;

static uint32_t hash_str(const char *s)
{
	uint32_t h = 2166136261u;
	while (*s) {
		h ^= (unsigned char)*s++;
		h *= 16777619u;
	}
	return h;
}

static struct path_cache_shared *cache_get(void)
{
	struct path_cache_shared *c =
		__atomic_load_n(&g_cache, __ATOMIC_ACQUIRE);
	if (c)
		return c;
	while (__atomic_exchange_n(&g_cache_init_lock, 1,
				    __ATOMIC_ACQUIRE) != 0)
		__asm__ __volatile__("" ::: "memory");
	c = __atomic_load_n(&g_cache, __ATOMIC_ACQUIRE);
	if (!c) {
		void *m = mmap(NULL, sizeof(struct path_cache_shared),
				PROT_READ | PROT_WRITE,
				MAP_SHARED | MAP_ANONYMOUS, -1, 0);
		if (m != MAP_FAILED) {
			c = (struct path_cache_shared *)m;
			g_cache_shared = 1;
		} else {
			c = &g_cache_fallback;
			g_cache_shared = 0;
		}
		c->gen = 1;
		c->tick = 1;
		g_cache_pid = getpid();
		__atomic_store_n(&g_cache, c, __ATOMIC_RELEASE);
	}
	__atomic_store_n(&g_cache_init_lock, 0, __ATOMIC_RELEASE);
	return c;
}

static void cache_set_lock(struct path_cache_shared *c, int set)
{
	if (g_cache_pid <= 0)
		g_cache_pid = getpid();
	for (;;) {
		int zero = 0;
		if (__atomic_compare_exchange_n(&c->locks[set], &zero,
						 g_cache_pid, 0,
						 __ATOMIC_ACQUIRE,
						 __ATOMIC_ACQUIRE))
			return;
		int owner = __atomic_load_n(&c->locks[set],
					     __ATOMIC_ACQUIRE);
		if (owner != 0 && owner != g_cache_pid) {
			long alive = xyz_raw_syscall(SYS_kill, owner, 0,
						      0, 0, 0, 0);
			if (alive == -ESRCH) {
				int expected = owner;
				(void)__atomic_compare_exchange_n(
					&c->locks[set], &expected, 0, 0,
					__ATOMIC_ACQ_REL,
					__ATOMIC_ACQUIRE);
			}
		}
		__asm__ __volatile__("" ::: "memory");
	}
}

static void cache_set_unlock(struct path_cache_shared *c, int set)
{
	__atomic_store_n(&c->locks[set], 0, __ATOMIC_RELEASE);
}

void xyz_cache_clear(void)
{
	struct path_cache_shared *c = cache_get();
	uint64_t gen = g_cache_gen
		? __atomic_add_fetch(&g_cache_gen->gen, 1, __ATOMIC_ACQ_REL)
		: __atomic_add_fetch(&c->gen, 1, __ATOMIC_ACQ_REL);
	if (gen != 0)
		return;
	/* Wrapped after 2^64 invalidations; wipe under all set locks. */
	for (int i = 0; i < XYZ_CACHE_SETS; i++)
		cache_set_lock(c, i);
	memset(c->entries, 0, sizeof(c->entries));
	memset(c->dirs, 0, sizeof(c->dirs));
	if (g_cache_gen)
		__atomic_store_n(&g_cache_gen->gen, 1, __ATOMIC_RELEASE);
	__atomic_store_n(&c->gen, 1, __ATOMIC_RELEASE);
	for (int i = 0; i < XYZ_CACHE_SETS; i++)
		cache_set_unlock(c, i);
}

void xyz_cache_after_fork(pid_t pid, int unstable)
{
	struct path_cache_shared *c = cache_get();
	g_cache_pid = pid > 0 ? pid : getpid();
	if (g_cache_shared)
		return;
	if (unstable) {
		for (int i = 0; i < XYZ_CACHE_SETS; i++)
			__atomic_store_n(&c->locks[i], 0,
					  __ATOMIC_RELEASE);
		(void)__atomic_add_fetch(&c->gen, 1,
					  __ATOMIC_ACQ_REL);
	}
}

static int cache_lookup(const char *key, int follow, struct xyz_resolved *out)
{
	struct path_cache_shared *c = cache_get();
	uint32_t h = hash_str(key);
	int set = (int)(h % XYZ_CACHE_SETS);
	cache_set_lock(c, set);
	uint64_t gen = cache_gen_value(c);
	struct cache_entry *base = &c->entries[set * XYZ_CACHE_WAYS];
	for (int w = 0; w < XYZ_CACHE_WAYS; w++) {
		struct cache_entry *e = &base[w];
		if (e->gen != gen || e->hash != h ||
		    e->follow != (unsigned char)follow)
			continue;
		if (strcmp(e->key, key) != 0)
			continue;
		e->stamp = __atomic_add_fetch(&c->tick, 1,
						__ATOMIC_RELAXED);
		out->loc = e->loc;
		out->passthrough = e->passthrough;
		copy_string(out->host, sizeof(out->host), e->host);
		cache_set_unlock(c, set);
		return 1;
	}
	cache_set_unlock(c, set);
	return 0;
}

static void cache_store(const char *key, int follow,
			 const struct xyz_resolved *res)
{
	if (strlen(key) >= XYZ_CACHE_KEY_MAX)
		return;
	struct path_cache_shared *c = cache_get();
	uint32_t h = hash_str(key);
	int set = (int)(h % XYZ_CACHE_SETS);
	cache_set_lock(c, set);
	uint64_t gen = cache_gen_value(c);
	struct cache_entry *base = &c->entries[set * XYZ_CACHE_WAYS];
	struct cache_entry *e = &base[0];
	for (int w = 0; w < XYZ_CACHE_WAYS; w++) {
		if (base[w].gen != gen) {
			e = &base[w];
			break;
		}
		if (base[w].stamp < e->stamp)
			e = &base[w];
	}
	e->gen = gen;
	e->hash = h;
	e->stamp = __atomic_add_fetch(&c->tick, 1, __ATOMIC_RELAXED);
	e->follow = (unsigned char)follow;
	e->loc = res->loc;
	e->passthrough = res->passthrough;
	copy_string(e->key, sizeof(e->key), key);
	copy_string(e->host, sizeof(e->host), res->host);
	cache_set_unlock(c, set);
}

static int dir_cache_lookup(const char *canon)
{
	struct path_cache_shared *c = cache_get();
	uint32_t h = hash_str(canon);
	int idx = (int)(h & (XYZ_DIR_CACHE_SIZE - 1));
	int set = idx;
	cache_set_lock(c, set);
	uint64_t gen = cache_gen_value(c);
	int hit = c->dirs[idx].gen == gen &&
		  c->dirs[idx].hash == h &&
		  strcmp(c->dirs[idx].path, canon) == 0;
	cache_set_unlock(c, set);
	return hit;
}

static void dir_cache_store(const char *canon)
{
	if (strlen(canon) >= XYZ_CACHE_KEY_MAX)
		return;
	struct path_cache_shared *c = cache_get();
	uint32_t h = hash_str(canon);
	int idx = (int)(h & (XYZ_DIR_CACHE_SIZE - 1));
	int set = idx;
	cache_set_lock(c, set);
	uint64_t gen = cache_gen_value(c);
	c->dirs[idx].hash = h;
	copy_string(c->dirs[idx].path,
		     sizeof(c->dirs[idx].path), canon);
	__atomic_store_n(&c->dirs[idx].gen, gen, __ATOMIC_RELEASE);
	cache_set_unlock(c, set);
}

/* ------------------------------------------------------------------ */
/* Path walk                                                           */
/* ------------------------------------------------------------------ */

static void canon_append(char *canon, size_t cap, const char *comp)
{
	size_t n = strlen(canon);
	size_t c = strlen(comp);
	if (n == 1 && canon[0] == '/') {
		if (n + c >= cap)
			return;
		memcpy(canon + 1, comp, c);
		canon[1 + c] = '\0';
		return;
	}
	if (n + 1 + c >= cap)
		return;
	canon[n] = '/';
	memcpy(canon + n + 1, comp, c);
	canon[n + 1 + c] = '\0';
}

static void canon_pop(char *canon)
{
	size_t n = strlen(canon);
	if (n <= 1)
		return;
	while (n > 1 && canon[n - 1] != '/')
		n--;
	if (n > 1)
		canon[n - 1] = '\0';
	else
		canon[1] = '\0';
}

int xyz_resolve(const char *cwd_guest, const char *path, int follow_final,
		 struct xyz_resolved *out, struct xyz_scratch *sc)
{
	if (!sc)
		sc = xyz_main_scratch();
	char *key = sc->resolve.key;
	char *canon = sc->resolve.canon;
	char *todo = sc->resolve.todo;
	char *host = sc->resolve.host;
	char *target = sc->resolve.target;
	char *newtodo = sc->resolve.newtodo;
	int use_cache = 0;
	int trailing_slash;
	int hops = 0;

	if (!path || !path[0])
		return -ENOENT;
	if (!cwd_guest || cwd_guest[0] != '/')
		cwd_guest = "/";

	/* Cache key: raw absolute textual path (before symlink/.. resolution). */
	if (path[0] == '/') {
		if (strlen(path) < XYZ_CACHE_KEY_MAX) {
			copy_string(key, XYZ_CACHE_KEY_MAX, path);
			use_cache = 1;
		}
	} else {
		size_t clen = strlen(cwd_guest);
		size_t plen = strlen(path);
		if (clen + 1 + plen < XYZ_CACHE_KEY_MAX) {
			memcpy(key, cwd_guest, clen);
			key[clen] = '/';
			memcpy(key + clen + 1, path, plen + 1);
			use_cache = 1;
		}
	}
	if (use_cache && cache_lookup(key, follow_final, out))
		return 0;

	if (path[0] == '/') {
		copy_string(canon, XYZ_PATH_MAX, "/");
		const char *p = path;
		while (*p == '/')
			p++;
		if (strlen(p) >= (XYZ_PATH_MAX * 2))
			return -ENAMETOOLONG;
		if (copy_string(todo, (XYZ_PATH_MAX * 2), p) < 0)
			return -ENAMETOOLONG;
	} else {
		xyz_normalize_guest(cwd_guest, canon, XYZ_PATH_MAX, sc);
		if (strlen(path) >= (XYZ_PATH_MAX * 2))
			return -ENAMETOOLONG;
		if (copy_string(todo, (XYZ_PATH_MAX * 2), path) < 0)
			return -ENAMETOOLONG;
	}

	trailing_slash = strlen(path) > 1 && path[strlen(path) - 1] == '/';

	while (1) {
		char *p = todo;
		while (*p == '/')
			p++;
		if (!*p)
			break;

		char comp[256];
		const char *start = p;
		while (*p && *p != '/')
			p++;
		size_t clen = (size_t)(p - start);
		if (clen >= sizeof(comp))
			return -ENAMETOOLONG;
		memcpy(comp, start, clen);
		comp[clen] = '\0';

		/* `rest` is the part of todo after this component. */
		const char *rest = p;
		while (*rest == '/')
			rest++;

		if (strcmp(comp, ".") == 0) {
			if (strlen(rest) >= (XYZ_PATH_MAX * 2))
				return -ENAMETOOLONG;
			copy_string(todo, (XYZ_PATH_MAX * 2), rest);
			continue;
		}
		if (strcmp(comp, "..") == 0) {
			canon_pop(canon);
			if (strlen(rest) >= (XYZ_PATH_MAX * 2))
				return -ENAMETOOLONG;
			copy_string(todo, (XYZ_PATH_MAX * 2), rest);
			continue;
		}

		size_t need = strlen(canon) + 1 + clen + 1;
		if (need >= XYZ_PATH_MAX)
			return -ENAMETOOLONG;
		canon_append(canon, XYZ_PATH_MAX, comp);

		int is_final = (*rest == '\0');
		int want_follow = follow_final || trailing_slash;

		/* Never resolve the final component when the caller asked not to. */
		if (is_final && !want_follow) {
			if (strlen(rest) >= (XYZ_PATH_MAX * 2))
				return -ENAMETOOLONG;
			copy_string(todo, (XYZ_PATH_MAX * 2), rest);
			continue;
		}

		int loc = -1, pt = 0;
		int mr = map_guest_to_host(canon, host, XYZ_PATH_MAX, &loc, &pt);
		if (mr < 0) {
			/* Keep walking textually; the real syscall will report. */
			if (strlen(rest) >= (XYZ_PATH_MAX * 2))
				return -ENAMETOOLONG;
			copy_string(todo, (XYZ_PATH_MAX * 2), rest);
			continue;
		}
		if (pt) {
			/* Passthrough system mount: the kernel resolves the rest. */
			if (strlen(rest) >= (XYZ_PATH_MAX * 2))
				return -ENAMETOOLONG;
			copy_string(todo, (XYZ_PATH_MAX * 2), rest);
			continue;
		}

		/* For an intermediate component, a previously verified real
		 * directory needs no further lstat. */
		int cached_dir = *rest != '\0' && dir_cache_lookup(canon);
		struct stat st;
		memset(&st, 0, sizeof(st));
		if (cached_dir)
			st.st_mode = S_IFDIR;
		int lst_rc = cached_dir ? 0 : (int)raw_lstat(host, &st);
		if (lst_rc != 0 && *rest != '\0' &&
		    !is_bind_ancestor(canon))
			return lst_rc;
		if (!cached_dir && lst_rc == 0 &&
		    S_ISDIR(st.st_mode) && *rest != '\0')
			dir_cache_store(canon);
		if (lst_rc == 0 && S_ISLNK(st.st_mode)) {
			long n = raw_readlink(host, target, XYZ_PATH_MAX - 1);
			if (n <= 0)
				return n < 0 ? (int)n : -EIO;
			if ((size_t)n >= XYZ_PATH_MAX - 1)
				return -ENAMETOOLONG;
			target[n] = '\0';
			if (++hops > 40)
				return -ELOOP;

			canon_pop(canon);
			if (target[0] == '/')
				copy_string(canon, XYZ_PATH_MAX, "/");

			size_t tlen = strlen(target);
			size_t rlen = strlen(rest);
			if (tlen + 1 + rlen >= (XYZ_PATH_MAX * 2))
				return -ENAMETOOLONG;
			memcpy(newtodo, target, tlen);
			if (rlen > 0) {
				newtodo[tlen] = '/';
				memcpy(newtodo + tlen + 1, rest, rlen);
				newtodo[tlen + 1 + rlen] = '\0';
			} else {
				newtodo[tlen] = '\0';
			}
			copy_string(todo, (XYZ_PATH_MAX * 2), newtodo);
			continue;
		} else if (lst_rc == 0 && !S_ISDIR(st.st_mode) &&
			   *rest != '\0') {
			/* A regular file component followed by more components:
			 * the kernel would report ENOTDIR, and so must we before
			 * appending to the path. */
			return -ENOTDIR;
		}

		/* Advance to the rest. */
		if (strlen(rest) >= (XYZ_PATH_MAX * 2))
			return -ENAMETOOLONG;
		copy_string(todo, (XYZ_PATH_MAX * 2), rest);
	}

	int loc = -1, pt = 0;
	if (map_guest_to_host(canon, out->host, sizeof(out->host), &loc, &pt) < 0)
		return -ENAMETOOLONG;
	out->loc = loc;
	out->passthrough = pt;
	/* Preserve a trailing slash so the kernel still enforces "is a dir". */
	if (trailing_slash && strcmp(canon, "/") != 0) {
		size_t hl = strlen(out->host);
		if (hl + 1 < sizeof(out->host) && out->host[hl - 1] != '/') {
			out->host[hl] = '/';
			out->host[hl + 1] = '\0';
		}
	}

	if (use_cache)
		cache_store(key, follow_final, out);
	return 0;
}
