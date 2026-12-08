/* Oracle for create_temp_name/directory/file and open_temp_file: one run,
 * PROOT_TMP_DIR set to a fresh dir, names normalized to @TMP@/@PID@/@RND@. */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <limits.h>
#include <unistd.h>
#include <sys/stat.h>
#include <dirent.h>
#include <talloc.h>
const char *create_temp_name(TALLOC_CTX *context, const char *prefix);
const char *create_temp_directory(TALLOC_CTX *context, const char *prefix);
const char *create_temp_file(TALLOC_CTX *context, const char *prefix);
FILE *open_temp_file(TALLOC_CTX *context, const char *prefix);

static void normalize(const char *in, char *out)
{
	char tmp[PATH_MAX];
	snprintf(tmp, sizeof(tmp), "%s", in);
	char pid[32];
	snprintf(pid, sizeof(pid), "-%d-", (int)getpid());
	char *p = strstr(tmp, pid);
	if (p) memmove(p + 1, p + strlen(pid) - 1, strlen(p + strlen(pid) - 1) + 1), memcpy(p + 1, "@PID@-", 6);
	char *t = getenv("PROOT_TMP_DIR");
	if (t && strncmp(tmp, t, strlen(t)) == 0) {
		char buf[PATH_MAX];
		snprintf(buf, sizeof(buf), "@TMP@%s", tmp + strlen(t));
		snprintf(tmp, sizeof(tmp), "%s", buf);
	}
	/* the random XXXXXX suffix of a mkstemp/mkdtemp name */
	if (strcmp(strrchr(tmp, '-') + 1, "XXXXXX") != 0) {
		char *dash = strrchr(tmp, '-');
		if (dash) { strcpy(dash + 1, "@RND@"); }
	}
	snprintf(out, PATH_MAX, "%s", tmp);
}

int main(void)
{
	/* /tmp normally; L2S_BASE overrides it where /tmp is not usable. */
	const char *base = getenv("L2S_BASE");
	if (base == NULL) base = "/tmp";
	char tmpl[PATH_MAX];
	snprintf(tmpl, sizeof(tmpl), "%s/tcreate-XXXXXX", base);
	char *dir = mkdtemp(tmpl);
	setenv("PROOT_TMP_DIR", dir, 1);
	char norm[PATH_MAX];
	struct stat st;

	TALLOC_CTX *ctx = NULL;
	const char *n = create_temp_name(ctx, "name");
	normalize(n, norm); printf("{\"fn\":\"create_temp_name\",\"ok\":%s,\"shape\":", n ? "true" : "false"); printf("\"%s\"}\n", norm);
	talloc_free((char *)n);

	const char *d = create_temp_directory(ctx, "dir");
	normalize(d, norm); printf("{\"fn\":\"create_temp_directory\",\"ok\":%s,\"shape\":", d ? "true" : "false"); printf("\"%s\",\"dir\":%d,\"mode\":%d,", norm, d && stat(d, &st) == 0 && S_ISDIR(st.st_mode), d && stat(d, &st) == 0 ? (int)(st.st_mode & 07777) : -1);
	int before = d && access(d, F_OK) == 0;
	talloc_free((char *)d);
	printf("\"exists_before\":%d,\"exists_after\":%d}\n", before, d && access(d, F_OK) == 0);
	(void)before;

	const char *f = create_temp_file(ctx, "file");
	normalize(f, norm); printf("{\"fn\":\"create_temp_file\",\"ok\":%s,\"shape\":", f ? "true" : "false"); printf("\"%s\",\"file\":%d,\"mode\":%d,", norm, f && stat(f, &st) == 0 && S_ISREG(st.st_mode), f && stat(f, &st) == 0 ? (int)(st.st_mode & 07777) : -1);
	int fbefore = f && access(f, F_OK) == 0;
	talloc_free((char *)f);
	printf("\"exists_before\":%d,\"exists_after\":%d}\n", fbefore, f && access(f, F_OK) == 0);

	FILE *stream = open_temp_file(ctx, "open");
	int found = 0; char found_name[PATH_MAX] = "";
	if (stream) {
		DIR *dp = opendir(dir); struct dirent *e;
		while (dp && (e = readdir(dp))) {
			if (strncmp(e->d_name, "open-", 5) == 0) { found++; snprintf(found_name, sizeof(found_name), "%s/%s", dir, e->d_name); }
		}
		if (dp) closedir(dp);
		fputs("stream-data", stream); fflush(stream);
	}
	char content[64] = "";
	if (found == 1) {
		FILE *r = fopen(found_name, "r");
		if (r) { if (fgets(content, sizeof(content), r) == NULL) content[0] = 0; fclose(r); }
	}
	normalize(found_name, norm);
	printf("{\"fn\":\"open_temp_file\",\"ok\":%s,\"count\":%d,\"shape\":\"%s\",\"content\":\"%s\"}\n", stream ? "true" : "false", found, norm, content);
	if (stream) fclose(stream);
	return 0;
}
