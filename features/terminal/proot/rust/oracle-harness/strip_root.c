/* Oracle for the pure helpers of path/path.c that stay out of the C ABI:
 * strip_root() (the tail of detranslate_path()) with its binding switch
 * decided by the driver. */
#include <stdbool.h>
#include <errno.h>
#include <stdio.h>
#include <string.h>
#include <limits.h>
#include <linux/limits.h>
#include <sys/types.h>

#include "path/path.h"

/* The tail of detranslate_path(): path is updated in place.  Returns the C
 * length (with the NUL) of the new path, 0 when nothing was done, or -EPERM. */
ssize_t strip_root(char path[PATH_MAX], const char *root, bool sanity_check)
{
	size_t prefix_length;
	ssize_t new_length;

	switch (compare_paths(root, path)) {
	case PATH1_IS_PREFIX:
		/* Remove the leading part, that is, the "root".  */
		prefix_length = strlen(root);
		/* Special case when path to the guest rootfs == "/". */
		if (prefix_length == 1)
			prefix_length = 0;
		new_length = strlen(path) - prefix_length;
		memmove(path, path + prefix_length, new_length);
		path[new_length] = '\0';
		break;
	case PATHS_ARE_EQUAL:
		/* Special case when path == root. */
		new_length = 1;
		strcpy(path, "/");
		break;
	default:
		/* Ensure the path is within the new root.  */
		if (sanity_check)
			return -EPERM;
		else
			return 0;
	}
	return new_length + 1;
}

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
	static const struct { const char *path; const char *root; bool sanity; } cases[] = {
		{"/rootfs/etc/passwd", "/rootfs", true},
		{"/rootfs", "/rootfs", true},
		{"/rootfs/", "/rootfs", true},
		{"/rootfs", "/rootfs/", true},
		{"/", "/rootfs", true},
		{"/", "/", true},
		{"/etc/passwd", "/", true},
		{"/etc/passwd", "/", false},
		{"/other/etc", "/rootfs", true},
		{"/other/etc", "/rootfs", false},
		{"/rootfs2/x", "/rootfs", true},
		{"/rootfs2/x", "/rootfs", false},
		{"/rootfs/etc", "/rootfs", false},
		{"/proc/self/fd/3", "/rootfs", false},
		{"/", "", true},
		{"/a/b", "/a/b/c", true},
	};
	size_t i;
	for (i = 0; i < sizeof(cases)/sizeof(cases[0]); i++) {
		char path[PATH_MAX];
		snprintf(path, sizeof(path), "%s", cases[i].path);
		ssize_t status = strip_root(path, cases[i].root, cases[i].sanity);
		printf("{\"fn\":\"strip_root\",\"args\":[");
		jstr(cases[i].root);
		printf(",");
		jstr(cases[i].path);
		printf(",%s],\"ok\":%zd,\"out\":", cases[i].sanity ? "true" : "false", status);
		jstr(path);
		printf("}\n");
	}
	return 0;
}
