#include <stdio.h>
#include <string.h>
#include <limits.h>
#include "path/path.h"
static int strip(const char *root, char path[PATH_MAX], int sanity_check)
{
	size_t prefix_length; ssize_t new_length;
	switch (compare_paths(root, path)) {
	case PATH1_IS_PREFIX:
		prefix_length = strlen(root);
		if (prefix_length == 1) prefix_length = 0;
		new_length = strlen(path) - prefix_length;
		memmove(path, path + prefix_length, new_length);
		path[new_length] = '\0';
		break;
	case PATHS_ARE_EQUAL:
		new_length = 1; strcpy(path, "/"); break;
	default:
		return sanity_check ? -1 : 0;
	}
	return new_length + 1;
}
int main(void) {
	char p[PATH_MAX]; strcpy(p, "/foo"); printf("eq: %d\n", strip("/foo", p, 1));
	strcpy(p, "/foobar"); printf("near: %d\n", strip("/foo", p, 1));
	strcpy(p, "/other"); printf("other: %d\n", strip("/foo", p, 1));
	return 0;
}
