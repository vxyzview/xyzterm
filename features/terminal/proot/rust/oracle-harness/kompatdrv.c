/* kompat.c's needs_kompat: (expected > actual && expected <= virtual). */
#include <stdio.h>
#include <stdbool.h>
bool needs_kompat(const void *config, int expected_release);
/* The Config struct is local to kompat.c; mirror its first fields. */
struct Config { int actual_release; int virtual_release; };
struct FullConfig { int actual_release; int virtual_release; };
int main(void)
{
	static const struct { int actual, virtual, expected; } cases[] = {
		{0, 0, 0}, {4, 5, 4}, {4, 5, 5}, {4, 5, 6}, {5, 5, 5}, {6, 5, 4}, {0, 10, 1},
	};
	for (unsigned i = 0; i < sizeof(cases)/sizeof(cases[0]); i++) {
		struct Config c = { cases[i].actual, cases[i].virtual };
		printf("{\"fn\":\"needs_kompat\",\"args\":[%d,%d,%d],\"ok\":%d}\n",
			cases[i].actual, cases[i].virtual, cases[i].expected,
			needs_kompat(&c, cases[i].expected) ? 1 : 0);
	}
	return 0;
}
