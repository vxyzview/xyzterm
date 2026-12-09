#include <stdio.h>
#include <string.h>
#include <limits.h>
#include <linux/limits.h>
#include "tracee/tracee.h"
#include "path/binding.h"
#include "path/canon.h"
#include <sys/stat.h>
int main(void)
{
	struct stat st;
	int ls = lstat("/etc/hostname", &st);
	printf("lstat(/etc/hostname)=%d isdir=%d islink=%d\\n", ls, ls == 0 && S_ISDIR(st.st_mode), ls == 0 && S_ISLNK(st.st_mode));
	Tracee t; memset(&t, 0, sizeof(t));
	FileSystemNameSpace fs; memset(&fs, 0, sizeof(fs));
	static Binding root_binding; static Bindings guest_bindings;
	CIRCLEQ_INIT(&guest_bindings);
	strcpy(root_binding.guest.path, "/"); strcpy(root_binding.host.path, "/");
	CIRCLEQ_INSERT_TAIL(&guest_bindings, &root_binding, link.guest);
	fs.bindings.guest = &guest_bindings;
	t.fs = &fs;
	char guest[PATH_MAX]; strcpy(guest, "/");
	int cst = canonicalize(&t, "/etc/hostname", true, guest, 0);
	printf("st=%d guest=[%s]\\n", st, guest);
	return 0;
}
