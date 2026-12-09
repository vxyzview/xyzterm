/* The root-stripping tail of detranslate_path() (path/path.c), with the real
 * compare_paths() from the proot objects, over a table of (path, root). */
#include <stdio.h>
#include <string.h>
#include <limits.h>
#include <linux/limits.h>
#include "path/path.h"
#include <errno.h>

static int strip(const char *root, char path[PATH_MAX], bool sanity_check)
{
	size_t prefix_length;
	ssize_t new_length;

	switch (compare_paths(root, path)) {
	case PATH1_IS_PREFIX:
		prefix_length = strlen(root);
		if (prefix_length == 1)
			prefix_length = 0;
		new_length = strlen(path) - prefix_length;
		memmove(path, path + prefix_length, new_length);
		path[new_length] = '\0';
		break;
	case PATHS_ARE_EQUAL:
		new_length = 1;
		strcpy(path, "/");
		break;
	default:
		if (sanity_check)
			return -EPERM;
		else
			return 0;
	}
	return new_length + 1;
}

static void jstr(const char *s)
{
	if (s == NULL) { printf("null"); return; }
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
	static const struct { const char *root, *path; int sanity; } cases[] = {
		{"/", "/etc/passwd", 1},
		{"/foo", "/foo/bar", 1},
		{"/foo", "/foo", 1},
		{"/foo", "/foobar", 1},
		{"/foo", "/other", 1},
		{"/foo", "/other", 0},
		{"/foo/", "/foo/bar", 1},
		{"/foo", "/foo/", 1},
		{"/foo", "/", 1},
		{"/", "/", 0},
	};
	for (size_t i = 0; i < sizeof(cases)/sizeof(cases[0]); i++) {
		fprintf(stderr, "case %zu: root=%s path=%s\n", i, cases[i].root, cases[i].path);
		char path[PATH_MAX];
		snprintf(path, sizeof(path), "%s", cases[i].path);
		fprintf(stderr, "  path copy [%s]\n", path);
		fprintf(stderr, "  cmp=%d\n", compare_paths(cases[i].root, path));
		int st = strip(cases[i].root, path, cases[i].sanity != 0);
		printf("{\"fn\":\"strip_root\",\"args\":["); jstr(cases[i].root);
		printf(","); jstr(cases[i].path);
		printf(",%d],\"ok\":%d,\"out\":", cases[i].sanity, st);
		jstr(st > 0 ? path : NULL); printf("}\n");
	}
	return 0;
}
