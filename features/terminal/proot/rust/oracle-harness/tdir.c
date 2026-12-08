/* Oracle for get_temp_directory: one fresh process per scenario, since the C
 * function caches its answer in a static. The scenario comes from TSCEN. */
#include <stdio.h>
#include <stdlib.h>
#include <limits.h>
#include <unistd.h>
#include <sys/stat.h>
const char *get_temp_directory(void);
int main(void)
{
	const char *s = getenv("TSCEN");
	char buf[PATH_MAX];
	if (s != NULL && s[0] == 's') {          /* s: a symlink to a real dir */
		const char *base = getenv("L2S_BASE");
		if (base == NULL) base = "/tmp";
		char target[PATH_MAX];
		snprintf(target, sizeof(target), "%s/tdir-real-%d", base, (int)getpid());
		mkdir(target, 0700);
		char link[PATH_MAX];
		snprintf(link, sizeof(link), "%s/tdir-link-%d", base, (int)getpid());
		symlink(target, link);
		setenv("PROOT_TMP_DIR", link, 1);
	}
	else if (s != NULL && s[0] == 'm') {     /* m: a missing dir */
		setenv("PROOT_TMP_DIR", "/nonexistent-dir-xyz", 1);
	}
	else if (s != NULL && s[0] == 'e') {     /* e: set but empty */
		setenv("PROOT_TMP_DIR", "", 1);
	}
	else if (s != NULL && s[0] == 'd') {     /* d<path>: a real dir */
		setenv("PROOT_TMP_DIR", s + 1, 1);
	}
	else if (s != NULL && s[0] == 'u') {     /* u: unset */
		unsetenv("PROOT_TMP_DIR");
	}
	const char *r = get_temp_directory();
	snprintf(buf, sizeof(buf), "%s", r);
	printf("%s\n", buf);
	return 0;
}
