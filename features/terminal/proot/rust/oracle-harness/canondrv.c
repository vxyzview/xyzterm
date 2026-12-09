/* canonicalize() over a set of paths with a tracee that has no bindings and
 * the host rootfs as guest rootfs: the component loop of canonicalize_in()
 * alone, with real lstat/readlink. */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <limits.h>
#include <linux/limits.h>
#include "tracee/tracee.h"
#include "path/binding.h"
#include <unistd.h>
#include <sys/stat.h>

int canonicalize(Tracee *tracee, const char *user_path, bool deref_final,
		 char guest_path[PATH_MAX], unsigned int recursion_level);

static void jstr(const char *s)
{
	putchar('"');
	for (; *s; s++) {
		unsigned char c = *s;
		if (c == '"' || c == '\\') printf("\\%c", c);
		else if (c < 0x20) printf("\\u%04x", c);
		else putchar(c);
	}
	putchar('"');
}

int main(void)
{
	Tracee t;
	memset(&t, 0, sizeof(t));
	FileSystemNameSpace fs;
	memset(&fs, 0, sizeof(fs));
	/* get_root(tracee): the last guest binding is the rootfs, "/" bound
	 * to "/", so every guest path is its own host path here. */
	static Binding root_binding;
	static Bindings guest_bindings;
	CIRCLEQ_INIT(&guest_bindings);
	strcpy(root_binding.guest.path, "/");
	strcpy(root_binding.host.path, "/");
	CIRCLEQ_INSERT_TAIL(&guest_bindings, &root_binding, link.guest);
	fs.bindings.guest = &guest_bindings;
	t.fs = &fs;

	/* A tree under the current directory: files, a dir, a symlink. */
	char base[PATH_MAX];
	if (getcwd(base, sizeof(base)) == NULL) return 1;
	mkdir("canondrv-tree", 0700);
	char p[PATH_MAX];
	snprintf(p, sizeof(p), "%s/canondrv-tree/file.txt", base);
	FILE *f = fopen(p, "w"); if (f) fclose(f);
	snprintf(p, sizeof(p), "%s/canondrv-tree/sub", base);
	mkdir(p, 0700);
	snprintf(p, sizeof(p), "%s/canondrv-tree/link", base);
	symlink("file.txt", p);
	snprintf(p, sizeof(p), "%s/canondrv-tree/abs-link", base);
	symlink("/etc", p);
	snprintf(p, sizeof(p), "%s/canondrv-tree/dir-link", base);
	symlink("sub", p);
	snprintf(p, sizeof(p), "%s/canondrv-tree/loop", base);
	symlink("loop", p);

	struct { const char *user; bool deref; } cases[] = {
		{"@B@/canondrv-tree/file.txt", true},
		{"@B@/canondrv-tree/file.txt", false},
		{"@B@/canondrv-tree/link", true},
		{"@B@/canondrv-tree/link", false},
		{"@B@/canondrv-tree/abs-link", true},
		{"@B@/canondrv-tree/dir-link", true},
		{"@B@/canondrv-tree/dir-link/", true},
		{"@B@/canondrv-tree/loop", true},
		{"@B@/canondrv-tree/missing", true},
		{"@B@/canondrv-tree/./sub/../file.txt", true},
		{"@B@/canondrv-tree//sub//", true},
		{"@B@/canondrv-tree/sub/.", true},
		{"@B@/canondrv-tree/sub/..", true},
		{"/proc/self", true},
		{"relative/path", true},
		{"", true},
	};
	for (size_t i = 0; i < sizeof(cases)/sizeof(cases[0]); i++) {
		char user[PATH_MAX], guest[PATH_MAX];
		const char *q = cases[i].user;
		const char *at = strstr(q, "@B@");
		if (at) snprintf(user, sizeof(user), "%.*s%s%s", (int)(at - q), q, base, at + 3);
		else snprintf(user, sizeof(user), "%s", q);
		strcpy(guest, "/");
		int st = canonicalize(&t, user, cases[i].deref, guest, 0);
		printf("{\"fn\":\"canonicalize\",\"base\":"); jstr(base);
		printf(",\"args\":["); jstr(q); printf(",%d],\"ok\":%d,\"out\":", cases[i].deref ? 1 : 0, st);
		jstr(st == 0 ? guest : NULL); printf("}\n");
	}
	return 0;
}
