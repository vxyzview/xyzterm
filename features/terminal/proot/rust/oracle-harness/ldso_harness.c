/* Oracle for execve/ldso.c's is_env_name(), ldso_env_passthru(),
 * add_host_ldso_paths() and the DT_R*PATH concatenation of add_xpaths(),
 * linked against the real proot objects. ldso.c is included so its static
 * helpers are callable; its own object is excluded at link time.
 * Each result is one JSON line. */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
#include <fcntl.h>
#include <errno.h>
#include <limits.h>
#include <linux/limits.h>
#include <linux/binfmts.h>
#include <stdbool.h>

/* glibc only defines ARG_MAX in <limits.h> for POSIX compilations, and
 * <linux/limits.h> never does; ldso.c relies on the build passing
 * -D_GNU_SOURCE. Use the kernel's value when it is not defined. */
#ifndef ARG_MAX
#define ARG_MAX 131072
#endif
#include <talloc.h>

#include "tracee/tracee.h"
#include "execve/ldso.h"

/* The XPointer fields jarray() and make_array() fill are private to aoxp.c;
 * this is its definition, before aoxp.h's opaque typedef. */
struct mixed_pointer {
	word_t remote;
	void *local;
};

#include "execve/aoxp.h"

#include "execve/ldso.c"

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

/* Like jstr(), but for len bytes that may contain NULs. */
static void jbytes(const char *data, size_t len)
{
	size_t i;
	putchar('"');
	for (i = 0; i < len; i++) {
		unsigned char c = data[i];
		if (c == '"' || c == '\\') printf("\\%c", c);
		else if (c < 0x20) printf("\\u%04x", c);
		else putchar(c);
	}
	putchar('"');
}

static void joptstr(const char *s)
{
	if (s == NULL) printf("null");
	else jstr(s);
}

/* The entries of a NULL-terminated C array, the terminator included. */
static void jentries(char *const entries[])
{
	size_t i;
	printf("[");
	for (i = 0; ; i++) {
		if (i) printf(",");
		joptstr(entries[i]);
		if (entries[i] == NULL)
			break;
	}
	printf("]");
}

/* The local copies of an ArrayOfXPointers, NULL pointees included. */
static void jarray(ArrayOfXPointers *array)
{
	size_t i;
	printf("[");
	for (i = 0; i < array->length; i++) {
		if (i) printf(",");
		joptstr(array->_xpointers[i].local);
	}
	printf("]");
}

/* An array of string pointers whose local copies are already there: the
 * harness never reads the tracee's memory. */
static ArrayOfXPointers *make_array(char *const entries[])
{
	size_t length = 0;
	ArrayOfXPointers *array;
	size_t i;

	while (entries[length] != NULL)
		length++;
	length++; /* the NULL terminator is an entry too */

	array = talloc_zero(NULL, ArrayOfXPointers);
	array->_xpointers = talloc_zero_array(array, XPointer, length);
	array->length = length;
	for (i = 0; i < length; i++) {
		if (entries[i] == NULL) {
			array->_xpointers[i].remote = 0;
			array->_xpointers[i].local = NULL;
		}
		else {
			/* Non-zero, but never read: local is set. */
			array->_xpointers[i].remote = 1;
			array->_xpointers[i].local = talloc_strdup(array, entries[i]);
		}
	}
	array->read_xpointee = (read_xpointee_t) read_xpointee_as_string;
	array->sizeof_xpointee = sizeof_xpointee_as_string;
	array->write_xpointee = (write_xpointee_t) write_xpointee_as_string;
	array->compare_xpointee = compare_xpointee_generic;
	return array;
}

static void case_is_env_name(const char *variable, const char *name)
{
	printf("{\"fn\":\"is_env_name\",\"args\":[");
	jstr(variable);
	printf(",");
	jstr(name);
	printf("],\"ok\":%s}\n", is_env_name(variable, name) ? "true" : "false");
}

struct passthru_case {
	const char *host;
	const char *guest;
	const char *envp[8];
	const char *argv[8];
	const char *define;
	const char *undefine;
	size_t offset;
};

static void case_passthru(const struct passthru_case *test)
{
	Tracee tracee;
	ArrayOfXPointers *envp;
	ArrayOfXPointers *argv;
	int status;

	memset(&tracee, 0, sizeof(tracee));
	tracee.host_ldso_paths = test->host;
	tracee.guest_ldso_paths = test->guest;

	envp = make_array((char *const *) test->envp);
	argv = make_array((char *const *) test->argv);

	status = ldso_env_passthru(&tracee, envp, argv, test->define, test->undefine,
				  test->offset);

	printf("{\"fn\":\"ldso_env_passthru\",\"host\":");
	joptstr(test->host);
	printf(",\"guest\":");
	joptstr(test->guest);
	printf(",\"envp\":");
	jentries((char *const *) test->envp);
	printf(",\"argv\":");
	jentries((char *const *) test->argv);
	printf(",\"define\":");
	jstr(test->define);
	printf(",\"undefine\":");
	jstr(test->undefine);
	printf(",\"offset\":%zu,\"ok\":%d,\"out_envp\":", test->offset, status);
	jarray(envp);
	printf(",\"out_argv\":");
	jarray(argv);
	printf("}\n");
}

/*
 * The huge arguments are printed as their token: the reader expands them the
 * same way. <huge-list> is 200 entries of 1000 'a's separated by ':'.
 */
static const char *expand(const char *text)
{
	static char buf[2][ARG_MAX + 16];
	static int which;
	static char huge_list[200 * 1000 + 200];
	char *out = buf[which++ % 2];

	if (strcmp(text, "<huge-abs>") == 0) {
		out[0] = '/';
		memset(out + 1, 'a', ARG_MAX - 1);
		out[ARG_MAX] = '\0';
	}
	else if (strcmp(text, "<huge-rel>") == 0) {
		memset(out, 'a', ARG_MAX - 1);
		out[ARG_MAX - 1] = '\0';
	}
	else if (strcmp(text, "<huge-init>") == 0) {
		memset(out, 'a', ARG_MAX - 2);
		out[ARG_MAX - 2] = '\0';
	}
	else if (strcmp(text, "<huge-list>") == 0) {
		size_t at = 0;
		int i;
		for (i = 0; i < 200; i++) {
			if (i)
				huge_list[at++] = ':';
			memset(huge_list + at, 'a', 1000);
			at += 1000;
		}
		huge_list[at] = '\0';
		return huge_list;
	}
	else
		strcpy(out, text);
	return out;
}

static void case_add_host_ldso_paths(const char *init_text, const char *paths_text)
{
	char host_ldso_paths[ARG_MAX];
	int status;

	strcpy(host_ldso_paths, expand(init_text));
	status = add_host_ldso_paths(host_ldso_paths, expand(paths_text));

	printf("{\"fn\":\"add_host_ldso_paths\",\"init\":");
	jstr(init_text);
	printf(",\"paths\":");
	jstr(paths_text);
	printf(",\"ok\":%d", status);
	/* The huge outputs are not printed: their length is the point. */
	if (status == 0 && strlen(host_ldso_paths) < 4096) {
		printf(",\"out\":");
		jstr(host_ldso_paths);
	}
	if (status == 0)
		printf(",\"outlen\":%zu", strlen(host_ldso_paths));
	printf("}\n");
}

struct xpaths_case {
	const char *content;	/* the file's bytes */
	size_t length;
	const char *fd_kind;	/* "pipe", "write-only", or NULL */
	const char *init;	/* NULL: xpaths is a NULL pointer */
	size_t calls[4];
	int nb_calls;
};

static void case_add_xpaths(const struct xpaths_case *test)
{
	Tracee tracee;
	char *xpaths = NULL; /* *xpaths: NULL, or an allocated string */
	int fd;
	int status = 0;
	int i;

	memset(&tracee, 0, sizeof(tracee));
	tracee.ctx = talloc_new(NULL);

	if (test->init != NULL)
		xpaths = talloc_strdup(tracee.ctx, test->init);

	if (test->fd_kind != NULL && strcmp(test->fd_kind, "pipe") == 0) {
		int fds[2];
		if (pipe(fds) < 0)
			exit(1);
		fd = fds[0];
	}
	else if (test->fd_kind != NULL && strcmp(test->fd_kind, "write-only") == 0) {
		fd = open("/dev/null", O_WRONLY);
		if (fd < 0)
			exit(1);
	}
	else {
		char tmpl[] = "ldso-XXXXXX";
		fd = mkstemp(tmpl);
		if (fd < 0)
			exit(1);
		/* add_xpaths() strnlen()s the bytes it read: give the file a NUL
		 * terminator so it never inspects memory past the data (which
		 * would make the result depend on the heap's leftovers). */
		if (write(fd, test->content, test->length) != (ssize_t) test->length)
			exit(1);
		if (write(fd, "", 1) != 1)
			exit(1);
		unlink(tmpl);
	}

	for (i = 0; i < test->nb_calls; i++) {
		status = add_xpaths(&tracee, fd, test->calls[i], &xpaths);
		if (status < 0)
			break;
	}
	close(fd);

	printf("{\"fn\":\"add_xpaths\",");
	if (test->fd_kind != NULL) {
		printf("\"fd\":");
		jstr(test->fd_kind);
	}
	else {
		printf("\"content\":");
		jbytes(test->content, test->length);
	}
	printf(",\"calls\":[");
	for (i = 0; i < test->nb_calls; i++)
		printf("%s%zu", i ? "," : "", test->calls[i]);
	printf("],\"init\":");
	joptstr(test->init);
	printf(",\"ok\":%d", status);
	if (status == 0) {
		printf(",\"out\":");
		jstr(xpaths);
	}
	printf("}\n");

	talloc_free(tracee.ctx);
}

int main(void)
{
	static const struct passthru_case passthru_cases[] = {
		/* A plain LD_PRELOAD, with a non-zero argv offset. */
		{ NULL, NULL, { "PATH=/bin", "LD_PRELOAD=x.so", NULL },
		  { "qemu", NULL }, "-E", "-U", 1 },
		/* LD_LIBRARY_PATH is seen: no final undefine. */
		{ NULL, NULL, { "LD_LIBRARY_PATH=/guest/lib", NULL },
		  { "qemu", NULL }, "-E", "-U", 0 },
		/* The host value is swapped back to the guest one. */
		{ "LD_LIBRARY_PATH=/host/lib", "LD_LIBRARY_PATH=/guest/lib",
		  { "LD_LIBRARY_PATH=/host/lib", NULL },
		  { "qemu", NULL }, "-E", "-U", 0 },
		/* ... only when both are known. */
		{ "LD_LIBRARY_PATH=/host/lib", NULL,
		  { "LD_LIBRARY_PATH=/host/lib", NULL },
		  { "qemu", NULL }, "-E", "-U", 0 },
		/* NULL, non-LD_, bare "LD_" and non-matching names are skipped. */
		{ NULL, NULL, { NULL, "HOME=/", "LD_", "LD_PRELOAD", "ld_preload=x", NULL },
		  { "qemu", NULL }, "-E", "-U", 0 },
		/* Several LD_ variables, at offset 2. */
		{ NULL, NULL, { "LD_DEBUG=files", "LD_AUDIT=lib.so", "LD_BIND_NOW=1", NULL },
		  { "qemu", "-cpu", "x", NULL }, "-E", "-U", 2 },
		/* An empty environment: only the undefine. */
		{ NULL, NULL, { NULL }, { "qemu", NULL }, "-E", "-U", 0 },
		/* An empty LD_LIBRARY_PATH value still counts as seen. */
		{ NULL, NULL, { "LD_LIBRARY_PATH=", NULL }, { "qemu", NULL }, "-E", "-U", 0 },
		/* A name that only starts like LD_LIBRARY_PATH. */
		{ NULL, NULL, { "LD_LIBRARY_PATHX=1", NULL }, { "qemu", NULL }, "-E", "-U", 0 },
		/* Two LD_LIBRARY_PATH entries: both are passed through. */
		{ NULL, NULL, { "LD_LIBRARY_PATH=/a", "LD_LIBRARY_PATH=/b", NULL },
		  { "qemu", NULL }, "-E", "-U", 0 },
		/* The guest value itself is a full "name=value" string. */
		{ "LD_LIBRARY_PATH=/host/lib", "LD_LIBRARY_PATH=/guest/lib",
		  { "LD_LIBRARY_PATH=/host/lib", "LD_DEBUG=all", NULL },
		  { "qemu", NULL }, "-E", "-U", 1 },
	};
	/* 2000 'a's, then the NUL: two 1024-byte reads. */
	static char long_content[2002];
	static const struct xpaths_case xpaths_cases[] = {
		{ "a:b", 3, NULL, NULL, { 0 }, 1 },
		{ "/lib:/usr/lib:", 14, NULL, NULL, { 0 }, 1 },
		/* Two entries read at two offsets, concatenated with ':'. */
		{ "a:b\0c:d", 8, NULL, NULL, { 0, 4 }, 2 },
		/* An empty xpaths is replaced, a non-empty one appended to. */
		{ "a:b", 3, NULL, "", { 0 }, 1 },
		{ "a:b", 3, NULL, "x:y", { 0 }, 1 },
		/* An empty list still adds the separator to a non-empty xpaths. */
		{ "", 0, NULL, "x", { 0 }, 1 },
		/* A read past the end is not recorded: read(2) returns 0 and the C
		 * then strnlen()s uninitialized memory, so its result is whatever
		 * the heap holds. add_xpaths() in Rust treats it as the end of the
		 * list (a zero-filled buffer), as the C intends. */
		/* A failing seek is -errno; a failing read is read(2)'s -1. */
		{ NULL, 0, "pipe", NULL, { 0 }, 1 },
		{ NULL, 0, "write-only", NULL, { 0 }, 1 },
	};
	static const struct {
		const char *variable;
		const char *name;
	} env_name_cases[] = {
		{ "HELLO", "LO" },
		{ "LD_LIBRARY_PATH=/x", "LD_LIBRARY_PATH" },
		{ "LD_LIBRARY_PATH=", "LD_LIBRARY_PATH" },
		{ "LD_LIBRARY_PATH", "LD_LIBRARY_PATH" },
		{ "", "" },
		{ "=x", "" },
		{ "a=1", "a" },
		{ "a=1", "ab" },
		{ "abc", "ab" },
		{ "X", "X" },
		{ "X=", "X" },
		{ "x=", "X" },
		{ "LD_PRELOAD=x", "LD_LIBRARY_PATH" },
		{ "héllo=wörld", "héllo" },
		{ "😀=x", "😀" },
	};
	static const struct {
		const char *init;
		const char *paths;
	} host_cases[] = {
		{ "", "/lib:/usr/lib" },
		{ "", "/lib:" },
		{ "", "lib:./x" },
		{ "", "" },
		{ "", ":::" },
		{ "/a", "/b" },
		{ "", "<huge-abs>" },
		{ "", "<huge-rel>" },
		{ "", "<huge-list>" },
		{ "<huge-init>", "b" },
	};
	size_t i;

	memset(long_content, 'a', 2000);
	long_content[2000] = '\0';

	for (i = 0; i < sizeof(env_name_cases) / sizeof(env_name_cases[0]); i++)
		case_is_env_name(env_name_cases[i].variable, env_name_cases[i].name);

	for (i = 0; i < sizeof(passthru_cases) / sizeof(passthru_cases[0]); i++)
		case_passthru(&passthru_cases[i]);

	for (i = 0; i < sizeof(host_cases) / sizeof(host_cases[0]); i++)
		case_add_host_ldso_paths(host_cases[i].init, host_cases[i].paths);

	for (i = 0; i < sizeof(xpaths_cases) / sizeof(xpaths_cases[0]); i++)
		case_add_xpaths(&xpaths_cases[i]);

	{
		struct xpaths_case long_case = { long_content, 2001, NULL, NULL, { 0 }, 1 };
		case_add_xpaths(&long_case);
	}

	return 0;
}
