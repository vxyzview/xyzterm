#include <stdio.h>
#include <string.h>
#include <limits.h>
#include "path/path.h"
int main(void) {
	char p[PATH_MAX]; strcpy(p, "/foo/bar");
	printf("cmp(/foo,/foo/bar)=%d\n", compare_paths("/foo", p));
	strcpy(p, "/foo"); printf("cmp(/foo,/foo)=%d\n", compare_paths("/foo", p));
	return 0;
}
