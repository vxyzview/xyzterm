/* Oracle for path/path.c's which(), realpath2() and getcwd2() with no
 * tracee: they are the nominal case, where the guest file-system is the
 * host one. The tree they work on is made here, so the answers do not
 * depend on the machine. */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <limits.h>
#include <linux/limits.h>
#include <unistd.h>
#include <sys/stat.h>
#include <errno.h>
#include "path/path.h"
#include "tracee/tracee.h"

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

static void jpart(const char *s)
{
	if (s) jstr(s); else printf("null");
}

static void touch(const char *path, mode_t mode)
{
	FILE *file = fopen(path, "w");
	if (file) fclose(file);
	chmod(path, mode);
}

int main(void)
{
	char base[PATH_MAX];
	const char *tmp = getenv("TMPDIR") ? getenv("TMPDIR") : "/tmp";
	char entry[PATH_MAX];
	size_t i;

	snprintf(base, sizeof(base), "%s/pp-fi-XXXXXX", tmp);
	if (mkdtemp(base) == NULL) { perror("mkdtemp"); return 1; }

	snprintf(entry, sizeof(entry), "%s/plain", base); touch(entry, 0644);
	snprintf(entry, sizeof(entry), "%s/exec", base); touch(entry, 0755);
	snprintf(entry, sizeof(entry), "%s/dir", base); mkdir(entry, 0755);
	snprintf(entry, sizeof(entry), "%s/link", base);
	if (symlink("exec", entry) != 0) { perror("symlink"); return 1; }
	snprintf(entry, sizeof(entry), "%s/broken", base);
	if (symlink("missing", entry) != 0) { perror("symlink"); return 1; }

	/* The search path is the tree, and $PATH too for the null case. */
	setenv("PATH", base, 1);
	if (chdir(base) != 0) { perror("chdir"); return 1; }

	{
		static const char *commands[] = {
			"exec", "plain", "dir", "link", "broken", "missing",
			"PLAIN", "no-such-command-xyz",
		};
		static const char *paths_list[] = {
			NULL, ".:/nonexistent", ":/nonexistent", "/nonexistent", "",
		};
		size_t j;

		for (i = 0; i < sizeof(commands)/sizeof(commands[0]); i++)
			for (j = 0; j < sizeof(paths_list)/sizeof(paths_list[0]); j++) {
				char guest_path[PATH_MAX];
				int status;
				memset(guest_path, 0, sizeof(guest_path));
				status = which(NULL, paths_list[j], guest_path, commands[i]);
				printf("{\"fn\":\"which\",\"args\":[");
				jpart(commands[i]); putchar(',');
				jpart(paths_list[j]);
				printf("],\"ok\":%d,\"out\":", status);
				jstr(guest_path);
				printf("}\n");
			}
	}

	/* Explicit commands: a regular executable, a plain file, a directory. */
	{
		static const char *explicit[] = { "exec", "plain", "dir", "link", "broken", "missing" };
		for (i = 0; i < sizeof(explicit)/sizeof(explicit[0]); i++) {
			char guest_path[PATH_MAX];
			char command[PATH_MAX];
			int status;
			snprintf(command, sizeof(command), "%s/%s", base, explicit[i]);
			memset(guest_path, 0, sizeof(guest_path));
			status = which(NULL, NULL, guest_path, command);
			printf("{\"fn\":\"which\",\"args\":[");
			jstr(command); printf(",null],\"ok\":%d,\"out\":", status);
			jstr(guest_path);
			printf("}\n");
		}
	}

	/* realpath2: files, directories, a symlink as the final component (kept
	 * when deref_final is false), missing names, ".." and a trailing slash. */
	{
		static const char *real_cases[][2] = {
			{"exec", "true"}, {"exec", "false"},
			{"link", "true"}, {"link", "false"},
			{"dir", "true"}, {"dir", "false"},
			{"dir/..", "true"}, {"dir/", "true"},
			{"missing", "true"}, {"broken", "true"}, {"broken", "false"},
			{".", "true"}, {"./", "false"}, {"..", "true"},
		};
		size_t k;
		for (k = 0; k < sizeof(real_cases)/sizeof(real_cases[0]); k++) {
			char host_path[PATH_MAX];
			int status;
			int deref = (strcmp(real_cases[k][1], "true") == 0);
			memset(host_path, 0, sizeof(host_path));
			status = realpath2(NULL, host_path, real_cases[k][0], deref);
			printf("{\"fn\":\"realpath2\",\"args\":[");
			jpart(real_cases[k][0]);
			printf(",%s],\"ok\":%d,\"out\":", real_cases[k][1], status);
			jstr(host_path);
			printf("}\n");
		}
	}

	/* getcwd2 in the nominal case is getcwd(). */
	{
		char cwd[PATH_MAX];
		int status = getcwd2(NULL, cwd);
		printf("{\"fn\":\"getcwd2\",\"args\":[],\"ok\":%d,\"out\":", status);
		jstr(status == 0 ? cwd : "");
		printf("}\n");
	}

	/* Clean up. */
	snprintf(entry, sizeof(entry), "%s/link", base); unlink(entry);
	snprintf(entry, sizeof(entry), "%s/broken", base); unlink(entry);
	snprintf(entry, sizeof(entry), "%s/dir", base); rmdir(entry);
	snprintf(entry, sizeof(entry), "%s/plain", base); unlink(entry);
	snprintf(entry, sizeof(entry), "%s/exec", base); unlink(entry);
	if (rmdir(base) != 0) { perror("rmdir"); return 1; }
	return 0;
}
