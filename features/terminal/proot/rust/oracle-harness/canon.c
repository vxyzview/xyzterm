/* Oracle for path/canon.c's pop_component and next_component. */
#include <stdio.h>
#include <stdlib.h>
#include <limits.h>
#include <linux/limits.h>
#include <errno.h>
void pop_component(char *path);
int next_component(char component[NAME_MAX], const char **cursor);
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
	static const char *pop_cases[] = { "/", "/a", "/a/b", "/a/b/", "/a/b//", "/a//b", "/a/b/c", "/ab" };
	size_t i;
	for (i = 0; i < sizeof(pop_cases)/sizeof(pop_cases[0]); i++) {
		char buf[PATH_MAX];
		snprintf(buf, sizeof(buf), "%s", pop_cases[i]);
		pop_component(buf);
		printf("{\"fn\":\"pop_component\",\"args\":["); jstr(pop_cases[i]);
		printf("],\"ok\":"); jstr(buf); printf("}\n");
	}
	static const char *next_cases[] = { "/a/b", "a/b", "/a/b/", "/a//b", "//", "/", "", "a", "/a", "/a/b/c", "/ab/cd" };
	for (i = 0; i < sizeof(next_cases)/sizeof(next_cases[0]); i++) {
		const char *cursor = next_cases[i];
		char component[NAME_MAX];
		for (;;) {
			int st = next_component(component, &cursor);
			printf("{\"fn\":\"next_component\",\"args\":["); jstr(next_cases[i]);
			printf("],\"ok\":%d,\"component\":", st); jstr(component);
			printf(",\"rest\":"); jstr(cursor); printf("}\n");
			if (st != 0) break;
		}
	}
	return 0;
}
