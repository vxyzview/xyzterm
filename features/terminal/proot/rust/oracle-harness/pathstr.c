/* Oracle for path/path.c's chop_finality and substitute_path_prefix. */
#include <stdio.h>
#include <string.h>
#include <limits.h>
#include <linux/limits.h>
void chop_finality(char *path);
size_t substitute_path_prefix(char path[PATH_MAX], size_t old_prefix_length,
			const char *new_prefix, size_t new_prefix_length);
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
	static const char *chop_cases[] = { "", "/", "/a", "/a/", "/a/.", "/a/b/.", "/./", "a", "a/", "/a/b", "//", "/.", "/a//" };
	size_t i;
	for (i = 0; i < sizeof(chop_cases)/sizeof(chop_cases[0]); i++) {
		char buf[PATH_MAX];
		snprintf(buf, sizeof(buf), "%s", chop_cases[i]);
		chop_finality(buf);
		printf("{\"fn\":\"chop_finality\",\"args\":["); jstr(chop_cases[i]);
		printf("],\"ok\":"); jstr(buf); printf("}\n");
	}
	struct { const char *path; size_t old_len; const char *new_prefix; } sub_cases[] = {
		{"/foo/bin", 4, "/"},
		{"/foo", 4, "/"},
		{"/foo/", 4, "/"},
		{"/bin", 1, "/foo"},
		{"/", 1, "/foo"},
		{"/foo/bin", 4, "/bar"},
		{"/foo", 4, "/bar"},
		{"/foo/bin/", 4, "/bar"},
		{"/bin", 1, "/"},
		{"/", 1, "/"},
		{"", 0, "/bar"},
		{"/foo/bin", 0, "/bar"},
		{"/foo/bin", 4, ""},
	};
	for (i = 0; i < sizeof(sub_cases)/sizeof(sub_cases[0]); i++) {
		char buf[PATH_MAX];
		snprintf(buf, sizeof(buf), "%s", sub_cases[i].path);
		size_t r = substitute_path_prefix(buf, sub_cases[i].old_len, sub_cases[i].new_prefix, strlen(sub_cases[i].new_prefix));
		printf("{\"fn\":\"substitute_path_prefix\",\"args\":["); jstr(sub_cases[i].path);
		printf(",%zu,", sub_cases[i].old_len); jstr(sub_cases[i].new_prefix);
		printf("],\"ok\":%zd,\"out\":", (ssize_t) r); jstr(buf); printf("}\n");
	}
	/* ENAMETOOLONG: a huge new prefix with old_prefix_length == 1 */
	{
		static char big[PATH_MAX];
		memset(big, 'a', sizeof(big) - 1); big[0] = '/';
		char buf[PATH_MAX];
		snprintf(buf, sizeof(buf), "/bin");
		size_t r = substitute_path_prefix(buf, 1, big, 4095);
		printf("{\"fn\":\"substitute_path_prefix\",\"args\":[\"/bin\",1,\"<huge>\"],\"ok\":%zd,\"out\":null}\n", (ssize_t) r);
	}
	return 0;
}
