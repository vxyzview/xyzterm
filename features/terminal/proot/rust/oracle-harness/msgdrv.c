/* sysvipc_msg_match: receiver_filter == 0, or sender == filter, or a
 * negative filter matching sender <= -filter; MSG_EXCEPT inverts. */
#include <stdio.h>
#include <stdbool.h>
#define MSG_EXCEPT 020000
bool sysvipc_msg_match(int sender_type, int receiver_filter, int receiver_flag);
int main(void)
{
	static const int cases[][3] = {
		{1, 1, 0}, {1, 0, 0}, {1, 2, 0}, {2, -1, 0}, {1, -2, 0},
		{-3, -2, 0}, {1, 1, MSG_EXCEPT}, {1, 2, MSG_EXCEPT}, {5, 0, MSG_EXCEPT},
		{0, 0, 0}, {-1, 1, 0},
	};
	for (unsigned i = 0; i < sizeof(cases)/sizeof(cases[0]); i++) {
		printf("{\"fn\":\"sysvipc_msg_match\",\"args\":[%d,%d,%d],\"ok\":%d}\n",
			cases[i][0], cases[i][1], cases[i][2],
			sysvipc_msg_match(cases[i][0], cases[i][1], cases[i][2]) ? 1 : 0);
	}
	return 0;
}
