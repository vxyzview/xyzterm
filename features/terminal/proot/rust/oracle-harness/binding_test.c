/* Oracle for the binding table of path/binding.c (binding-rs): builds bindings
 * on a hand-made Tracee and prints one JSON line per case, so the Rust port
 * replays exactly what the C does.
 *
 * The Tracee is only what the binding helpers need: a file-system name-space
 * whose three binding lists are initialized, and a talloc context. The
 * bindings are inserted with insort_binding3() and free_binding() (which
 * handle the tmpfs bookkeeping), and looked up with get_binding(),
 * get_root() and substitute_binding(). */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <limits.h>
#include <linux/limits.h>
#include <assert.h>
#include <talloc.h>
#include <sys/queue.h>
#include "tracee/tracee.h"
#include "path/binding.h"
#include "path/path.h"

static void jstr(const char *s)
{
	if (s == NULL) {
		fputs("null", stdout);
		return;
	}
	putchar('"');
	for (; *s; s++) {
		unsigned char c = *s;
		if (c == '"' || c == '\\')
			printf("\\%c", c);
		else if (c < 0x20)
			printf("\\u%04x", c);
		else
			putchar(c);
	}
	putchar('"');
}

static void jbindings(const Tracee *t, Side side)
{
	const Binding *binding;
	bool first = true;
	const char *side_name = side == GUEST ? "guest" : (side == HOST ? "host" : "pending");

	printf("\"%s\":[", side_name);
	for (binding = CIRCLEQ_FIRST(side == GUEST ? t->fs->bindings.guest
			       : (side == HOST ? t->fs->bindings.host : t->fs->bindings.pending));
	     binding != (void *) (side == GUEST ? t->fs->bindings.guest
			       : (side == HOST ? t->fs->bindings.host : t->fs->bindings.pending));
	     binding = side == GUEST ? CIRCLEQ_NEXT(binding, link.guest)
		     : (side == HOST ? CIRCLEQ_NEXT(binding, link.host)
			: CIRCLEQ_NEXT(binding, link.pending))) {
		if (!first)
			putchar(',');
		first = false;
		printf("{\"host\":");
		jstr(binding->host.path);
		printf(",\"guest\":");
		jstr(binding->guest.path);
		printf(",\"subst\":%s}", binding->need_substitution ? "true" : "false");
	}
	putchar(']');
}

static void jlists(const Tracee *t)
{
	putchar('{');
	jbindings(t, GUEST);
	putchar(',');
	jbindings(t, HOST);
	putchar('}');
}

/* A new table: an empty file-system name-space with its three lists. */
static Tracee *new_table(void)
{
	Tracee *t = talloc_zero(NULL, Tracee);
	t->fs = talloc_zero(t, FileSystemNameSpace);
	t->fs->bindings.pending = talloc_zero(t->fs, Bindings);
	t->fs->bindings.guest = talloc_zero(t->fs, Bindings);
	t->fs->bindings.host = talloc_zero(t->fs, Bindings);
	CIRCLEQ_INIT(t->fs->bindings.pending);
	CIRCLEQ_INIT(t->fs->bindings.guest);
	CIRCLEQ_INIT(t->fs->bindings.host);
	return t;
}

static void add(Tracee *t, const char *host, const char *guest)
{
	assert(insort_binding3(t, t->fs, host, guest) != NULL);
}

/* Print the table after each binding of a scenario. */
static void scenario_insert(const char *name, const char *const *pairs, int n)
{
	Tracee *t = new_table();
	int i;

	printf("{\"fn\":\"insert\",\"name\":\"%s\",\"steps\":[", name);
	for (i = 0; i < n; i++) {
		if (i > 0)
			putchar(',');
		add(t, pairs[2 * i], pairs[2 * i + 1]);
		printf("{\"host\":");
		jstr(pairs[2 * i]);
		printf(",\"guest\":");
		jstr(pairs[2 * i + 1]);
		printf(",\"lists\":");
		jlists(t);
		printf("}");
	}
	printf("]}\n");
	talloc_free(t);
}

/* Print what get_binding()/get_path_binding()/get_root()/substitute_binding()
 * answer for a path of a table. */
static void scenario_lookup(const char *name, const char *const *pairs, int n, const char *path)
{
	Tracee *t = new_table();
	const Binding *b;
	char buffer[PATH_MAX];
	int status;
	int i;

	for (i = 0; i < n; i++)
		add(t, pairs[2 * i], pairs[2 * i + 1]);

	b = get_binding(t, GUEST, path);
	printf("{\"fn\":\"lookup\",\"name\":\"%s\",\"path\":", name);
	jstr(path);
	printf(",\"bindings\":[");
	for (i = 0; i < n; i++) {
		if (i > 0)
			putchar(',');
		printf("{\"host\":");
		jstr(pairs[2 * i]);
		printf(",\"guest\":");
		jstr(pairs[2 * i + 1]);
		putchar('}');
	}
	printf("],\"lists\":");
	jlists(t);
	printf(",\"root\":");
	/* With no binding, get_root() reads past the empty list head (its
	 * assert is compiled out with NDEBUG): that memory is undefined,
	 * there is no root. */
	jstr(CIRCLEQ_EMPTY(t->fs->bindings.guest) ? NULL : get_root(t));
	printf(",\"guest_binding\":");
	jstr(b == NULL ? NULL : b->guest.path);
	printf(",\"guest_path_binding\":");
	jstr(get_path_binding(t, GUEST, path));
	b = get_binding(t, HOST, path);
	printf(",\"host_binding\":");
	jstr(b == NULL ? NULL : b->host.path);
	printf(",\"host_path_binding\":");
	jstr(get_path_binding(t, HOST, path));

	strcpy(buffer, path);
	status = substitute_binding(t, GUEST, buffer);
	printf(",\"guest_subst_status\":%d,\"guest_subst\":", status);
	jstr(status < 0 ? NULL : buffer);
	strcpy(buffer, path);
	status = substitute_binding(t, HOST, buffer);
	printf(",\"host_subst_status\":%d,\"host_subst\":", status);
	jstr(status < 0 ? NULL : buffer);
	printf("}\n");
	talloc_free(t);
}

int main(void)
{
	/* Longest prefix first, whatever the insertion order. */
	{
		const char *pairs[] = {
			"/", "/",
			"/usr", "/usr",
			"/usr/bin", "/usr/bin",
			"/usr/local", "/usr/local",
		};
		scenario_insert("longest-first", pairs, 4);
	}
	{
		const char *pairs[] = {
			"/usr/local", "/usr/local",
			"/usr/bin", "/usr/bin",
			"/usr", "/usr",
			"/", "/",
		};
		scenario_insert("shortest-first", pairs, 4);
	}
	/* Nested asymmetric bindings, from insort_binding()'s comment. */
	{
		const char *pairs[] = {
			"/", "/",
			"/foo/bin", "/bin",
			"/foo/bin/more", "/usr/bin/more",
		};
		scenario_insert("nested", pairs, 3);
	}
	/* Equal guest paths: the last binding replaces the old one. */
	{
		const char *pairs[] = {
			"/", "/",
			"/old", "/same",
			"/new", "/same",
		};
		scenario_insert("duplicate-guest", pairs, 3);
	}
	/* Equal host paths: both stay, the first inserted stays first. */
	{
		const char *pairs[] = {
			"/", "/",
			"/same", "/first",
			"/same", "/second",
		};
		scenario_insert("duplicate-host", pairs, 3);
	}
	/* Lookups on overlapping bindings. */
	{
		const char *pairs[] = {
			"/", "/",
			"/usr", "/usr",
			"/usr/bin", "/usr/bin",
		};
		scenario_lookup("overlap-usr-bin", pairs, 3, "/usr/bin/ls");
		scenario_lookup("overlap-usr-share", pairs, 3, "/usr/share/doc");
		scenario_lookup("overlap-etc", pairs, 3, "/etc/passwd");
		scenario_lookup("overlap-string-prefix", pairs, 3, "/usrbi");
		scenario_lookup("overlap-exact", pairs, 3, "/usr/bin");
		scenario_lookup("overlap-trailing-slash", pairs, 3, "/usr/");
	}
	/* The rootfs false-positive guard: a prefix of the rootfs used as an
	 * asymmetric binding, ex. proot -m /usr:/location /usr/local/slackware. */
	{
		const char *pairs[] = {
			"/usr/local/slackware", "/",
			"/usr", "/location",
		};
		scenario_lookup("rootfs-guard-inside", pairs, 2, "/usr/local/slackware/etc");
		scenario_lookup("rootfs-guard-outside", pairs, 2, "/usr/share");
		scenario_lookup("rootfs-guard-guest", pairs, 2, "/location/x");
	}
	/* Symmetric and asymmetric substitution. */
	{
		const char *pairs[] = {
			"/", "/",
			"/home/user", "/mnt",
		};
		scenario_lookup("subst-guest", pairs, 2, "/mnt/file");
		scenario_lookup("subst-host", pairs, 2, "/home/user/file");
		scenario_lookup("subst-root", pairs, 2, "/etc");
		scenario_lookup("subst-exact", pairs, 2, "/mnt");
	}
	/* No binding at all. */
	{
		const char *pairs[] = {};
		scenario_lookup("empty", pairs, 0, "/");
	}
	/* A non-root binding only: no root, and only its own paths match. */
	{
		const char *pairs[] = {
			"/usr", "/usr",
		};
		scenario_lookup("no-root", pairs, 1, "/etc/passwd");
		scenario_lookup("no-root-match", pairs, 1, "/usr/bin/ls");
	}

	return 0;
}
