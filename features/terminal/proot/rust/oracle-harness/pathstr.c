/* Oracle for path/path.c's chop_finality and substitute_path_prefix. */
#include <stdio.h>
#include <string.h>
#include <limits.h>
#include <linux/limits.h>
int join_paths(int number_paths, char result[PATH_MAX], ...);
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
	/* join_paths: the variadic concatenation canonicalize() and
	 * translate_path_guest() use. */
	static const char *join_cases[][3] = {
		{"/", "etc", NULL},
		{"/", "etc", "passwd"},
		{"/etc", "passwd", NULL},
		{"", "/etc", NULL},
		{"/", "/etc", NULL},
		{"/etc/", "/passwd", NULL},
		{"/etc", "passwd/", NULL},
		{"", "", NULL},
		{NULL, "etc", NULL},
		{"/a", NULL, "b"},
		{"/a", NULL, NULL},
		{"relative", "path", NULL},
		{"/", ".", NULL},
		{"/foo", "bar", "baz"},
		{"foo", "/bar", NULL},
		{"foo/", "bar", NULL},
		{"", NULL, NULL},
	};
	for (i = 0; i < sizeof(join_cases)/sizeof(join_cases[0]); i++) {
		char result[PATH_MAX];
		int number = 2 + (join_cases[i][2] != NULL);
		int st = join_paths(number, result, join_cases[i][0], join_cases[i][1], join_cases[i][2]);
		printf("{\"fn\":\"join_paths\",\"args\":[%d,", number);
		if (join_cases[i][0]) jstr(join_cases[i][0]); else printf("null"); printf(",");
		if (join_cases[i][1]) jstr(join_cases[i][1]); else printf("null"); printf(",");
		if (join_cases[i][2]) jstr(join_cases[i][2]); else printf("null");
		printf("],\"ok\":%d,\"out\":", st); jstr(result); printf("}\n");
	}
	/* ENAMETOOLONG: two huge paths, then a huge one and "/". */
	{
		static char big[PATH_MAX];
		char result[PATH_MAX];
		memset(big, 'a', sizeof(big) - 1); big[sizeof(big) - 1] = '\0';
		int st = join_paths(2, result, big, big);
		printf("{\"fn\":\"join_paths\",\"args\":[2,\"<huge>\",\"<huge>\"],\"ok\":%d,\"out\":", st); jstr(result); printf("}\n");
		st = join_paths(2, result, big, "/");
		printf("{\"fn\":\"join_paths\",\"args\":[2,\"<huge>\",\"/\"],\"ok\":%d,\"out\":", st); jstr(result); printf("}\n");
	}
	return 0;
}
