/* The l2s directory operations (l2s_entry, symlink, lstat, unlink, rename):
 * PROOT_L2S_DIR is a fresh tree from L2S_BASE, and each operation prints its
 * result and what it left on disk. */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <limits.h>
#include <linux/limits.h>
#include <unistd.h>
#include <sys/stat.h>
#include <dirent.h>
int l2s_symlink(const char *target, const char *path);
int l2s_unlink(const char *path);
int l2s_rename(const char *old_path, const char *new_path);
int l2s_lstat(const char *path, struct stat *statl);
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
	const char *base = getenv("L2S_BASE");
	if (base == NULL) base = "/tmp";
	char tmpl[PATH_MAX];
	snprintf(tmpl, sizeof(tmpl), "%s/l2s-dir-XXXXXX", base);
	char *root = mkdtemp(tmpl);
	char l2s[PATH_MAX], plain[PATH_MAX];
	snprintf(l2s, sizeof(l2s), "%s/l2s", root); mkdir(l2s, 0700);
	snprintf(plain, sizeof(plain), "%s/plain", root); mkdir(plain, 0700);
	snprintf(tmpl, sizeof(tmpl), "%s/sub", l2s); mkdir(tmpl, 0700);
	setenv("PROOT_L2S_DIR", l2s, 1);

	char in_l2s[PATH_MAX], outside[PATH_MAX], target[PATH_MAX];
	snprintf(target, sizeof(target), "%s/target", root);
	FILE *f = fopen(target, "w"); if (f) fclose(f);

	snprintf(in_l2s, sizeof(in_l2s), "%s/.l2s.a0001.7", l2s);
	snprintf(outside, sizeof(outside), "%s/.l2s.a0001.8", plain);

	printf("{\"fn\":\"symlink\",\"args\":[\"in l2s\"],\"rc\":%d}\n", l2s_symlink(target, in_l2s));
	printf("{\"fn\":\"symlink\",\"args\":[\"outside\"],\"rc\":%d}\n", l2s_symlink(target, outside));
	printf("{\"fn\":\"symlink\",\"args\":[\"in l2s again\"],\"rc\":%d}\n", l2s_symlink(target, in_l2s));

	struct stat st;
	printf("{\"fn\":\"lstat\",\"args\":[\"in l2s\"],\"rc\":%d,\"is_link\":%d}\n",
		l2s_lstat(in_l2s, &st), S_ISLNK(st.st_mode) ? 1 : 0);
	printf("{\"fn\":\"lstat\",\"args\":[\"missing\"],\"rc\":%d}\n", l2s_lstat(outside, &st) < 0 ? -1 : 0);

	char renamed[PATH_MAX];
	snprintf(renamed, sizeof(renamed), "%s/.l2s.a0002.9", l2s);
	printf("{\"fn\":\"rename\",\"args\":[\"in l2s -> in l2s\"],\"rc\":%d}\n", l2s_rename(in_l2s, renamed));

	char moved_out[PATH_MAX];
	snprintf(moved_out, sizeof(moved_out), "%s/.l2s.a0002.9", plain);
	printf("{\"fn\":\"rename\",\"args\":[\"in l2s -> outside\"],\"rc\":%d}\n", l2s_rename(renamed, moved_out));

	snprintf(in_l2s, sizeof(in_l2s), "%s/.l2s.b0001.1", l2s);
	l2s_symlink(target, in_l2s);
	printf("{\"fn\":\"unlink\",\"args\":[\"in l2s\"],\"rc\":%d}\n", l2s_unlink(in_l2s));
	printf("{\"fn\":\"unlink\",\"args\":[\"missing\"],\"rc\":%d}\n", l2s_unlink(in_l2s));

	/* A path that does not lie directly in the l2s directory -- a
	 * subdirectory of it -- is used as it is: the descriptor is not
	 * involved. */
	snprintf(in_l2s, sizeof(in_l2s), "%s/sub/.l2s.c0001.3", l2s);
	printf("{\"fn\":\"symlink\",\"args\":[\"in l2s subdir\"],\"rc\":%d}\n", l2s_symlink(target, in_l2s));
	printf("{\"fn\":\"lstat\",\"args\":[\"in l2s subdir\"],\"rc\":%d,\"is_link\":%d}\n",
		l2s_lstat(in_l2s, &st), S_ISLNK(st.st_mode) ? 1 : 0);
	printf("{\"fn\":\"unlink\",\"args\":[\"in l2s subdir\"],\"rc\":%d}\n", l2s_unlink(in_l2s));

	/* what the l2s directory holds now */
	printf("{\"fn\":\"listing\",\"l2s\":[");
	int first = 1;
	DIR *dp = opendir(l2s); struct dirent *e;
	while ((e = readdir(dp))) {
		if (strcmp(e->d_name, ".") == 0 || strcmp(e->d_name, "..") == 0) continue;
		if (!first) printf(","); first = 0; jstr(e->d_name);
	}
	closedir(dp);
	printf("],\"plain\":[");
	first = 1; dp = opendir(plain);
	while ((e = readdir(dp))) {
		if (strcmp(e->d_name, ".") == 0 || strcmp(e->d_name, "..") == 0) continue;
		if (!first) printf(","); first = 0; jstr(e->d_name);
	}
	closedir(dp);
	printf("]}\n");
	return 0;
}
