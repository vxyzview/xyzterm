#include <stdio.h>
#include <string.h>
#include <limits.h>
#include "path/path.h"
int main(void) {
	char p[PATH_MAX]; strcpy(p, "/foobar");
	printf("cmp(/foo,/foobar)=%d\n", compare_paths("/foo", p));
	return 0;
}
