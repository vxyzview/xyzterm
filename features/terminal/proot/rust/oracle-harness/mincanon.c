#include <stdio.h>
#include <string.h>
#include <limits.h>
#include <linux/limits.h>
#include "tracee/tracee.h"
#include "path/binding.h"
#include "path/canon.h"
int main(void)
{
	Tracee t; memset(&t, 0, sizeof(t));
	FileSystemNameSpace fs; memset(&fs, 0, sizeof(fs));
	static Binding root_binding; static Bindings guest_bindings;
	CIRCLEQ_INIT(&guest_bindings);
	strcpy(root_binding.guest.path, "/"); strcpy(root_binding.host.path, "/");
	CIRCLEQ_INSERT_TAIL(&guest_bindings, &root_binding, link.guest);
	fs.bindings.guest = &guest_bindings;
	t.fs = &fs;
	char guest[PATH_MAX]; strcpy(guest, "/");
	int st = canonicalize(&t, "/etc/hostname", true, guest, 0);
	printf("st=%d guest=[%s]\n", st, guest);
	return 0;
}
