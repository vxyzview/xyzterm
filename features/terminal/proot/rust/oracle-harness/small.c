/* kompat.c's parse_kernel_release and hidden_files.c's hasprefix. */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <limits.h>
#include <linux/version.h>
int parse_kernel_release(const char *release);
int hasprefix(char *prefix, char *str);

static void jstr(const char *s)
{
	if (s == NULL) { printf("null"); return; }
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
	static const char *release_cases[] = {
		"", "5", "4.19", "4.19.0", "5.10.0-android", "x", " 6.1",
		"99999999999999999999.1", "6..1", "6.1.", "3.12.10", "-1.2",
	};
	for (size_t i = 0; i < sizeof(release_cases)/sizeof(release_cases[0]); i++) {
		printf("{\"fn\":\"parse_kernel_release\",\"args\":["); jstr(release_cases[i]);
		printf("],\"ok\":%d}\n", parse_kernel_release(release_cases[i]));
	}

	static const char *prefix_cases[][2] = {
		{".l2s.", ".l2s.foo"}, {".l2s.", ".l2s."}, {".l2s.", ".l2s"},
		{".l2s.", "x.l2s."}, {".l2s.", ""}, {"", "abc"}, {"abc", "ab"},
		{"abc", "abcd"}, {"long-prefix", "long-prefix-and-more"},
	};
	for (size_t i = 0; i < sizeof(prefix_cases)/sizeof(prefix_cases[0]); i++) {
		char a[PATH_MAX], b[PATH_MAX];
		snprintf(a, sizeof(a), "%s", prefix_cases[i][0]);
		snprintf(b, sizeof(b), "%s", prefix_cases[i][1]);
		printf("{\"fn\":\"hasprefix\",\"args\":["); jstr(a); printf(","); jstr(b);
		printf("],\"ok\":%d}\n", hasprefix(a, b));
	}
	return 0;
}
