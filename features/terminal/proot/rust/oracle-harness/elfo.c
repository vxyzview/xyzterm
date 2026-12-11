/* Oracle for execve/elf.c's open_elf() and iterate_program_headers(), linked
 * against the real proot objects. Each result is one JSON line. */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
#include <fcntl.h>
#include <errno.h>
#include <limits.h>
#include "execve/elf.h"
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

struct seen {
	int count;
	uint32_t types[8];
	uint32_t flags[8];
	uint64_t offsets[8];
	int stop_at;
};

static int visit(const ElfHeader *elf_header, const ProgramHeader *phdr, void *data)
{
	struct seen *seen = data;
	if (seen->count < 8) {
		seen->types[seen->count] = PROGRAM_FIELD(*elf_header, *phdr, type);
		seen->flags[seen->count] = PROGRAM_FIELD(*elf_header, *phdr, flags);
		seen->offsets[seen->count] = PROGRAM_FIELD(*elf_header, *phdr, offset);
		seen->count++;
	}
	if (seen->stop_at == seen->count)
		return 42;
	return 0;
}

static void open_and_iterate(const char *path, const char *setup)
{
	ElfHeader elf_header;
	struct seen seen = {0};
	int status;
	int fd;

	fd = open_elf(path, &elf_header);
	printf("{\"fn\":\"open_elf\",\"args\":[");
	jstr(path);
	printf("]");
	if (setup != NULL)
		printf(",\"setup\":\"%s\"", setup);
	printf(",\"ok\":%d", fd < 0 ? fd : 0);
	if (fd >= 0) {
		printf(",\"class\":%d,\"type\":%d,\"machine\":%d,\"phnum\":%d,\"phentsize\":%d",
		       ELF_CLASS(elf_header), ELF_FIELD(elf_header, type),
		       ELF_FIELD(elf_header, machine), ELF_FIELD(elf_header, phnum),
		       ELF_FIELD(elf_header, phentsize));
	}
	printf("}\n");
	if (fd < 0)
		return;

	seen.stop_at = 0;
	status = iterate_program_headers(NULL, fd, &elf_header, visit, &seen);
	printf("{\"fn\":\"iterate\",\"args\":[");
	jstr(path);
	printf(",0]");
	if (setup != NULL)
		printf(",\"setup\":\"%s\"", setup);
	printf(",\"ok\":%d,\"count\":%d,\"types\":[", status, seen.count);
	for (int i = 0; i < seen.count; i++)
		printf("%s%u", i ? "," : "", seen.types[i]);
	printf("],\"flags\":[");
	for (int i = 0; i < seen.count; i++)
		printf("%s%u", i ? "," : "", seen.flags[i]);
	printf("],\"offsets\":[");
	for (int i = 0; i < seen.count; i++)
		printf("%s%llu", i ? "," : "", (unsigned long long)seen.offsets[i]);
	printf("]}\n");

	seen.count = 0;
	seen.stop_at = 1;
	status = iterate_program_headers(NULL, fd, &elf_header, visit, &seen);
	printf("{\"fn\":\"iterate\",\"args\":[");
	jstr(path);
	printf(",1]");
	if (setup != NULL)
		printf(",\"setup\":\"%s\"", setup);
	printf(",\"ok\":%d,\"count\":%d}\n", status, seen.count);

	close(fd);
}

/* Writes the temporary file in the state `setup` names: the same bytes the
 * Rust replay test writes for that name. */
static int write_setup(const char *path, const char *setup)
{
	ElfHeader eh;
	ProgramHeader ph;
	int fd;

	fd = open(path, O_WRONLY | O_TRUNC);
	if (fd < 0)
		return -1;

	if (strcmp(setup, "two-headers") == 0 || strcmp(setup, "one-header") == 0
	    || strcmp(setup, "bad-phentsize") == 0 || strcmp(setup, "big-phnum") == 0
	    || strcmp(setup, "many-headers") == 0 || strcmp(setup, "phoff-past-end") == 0
	    || strcmp(setup, "no-headers") == 0) {
		memset(&eh, 0, sizeof(eh));
		eh.class64.e_ident[0] = 0x7f;
		eh.class64.e_ident[1] = 'E';
		eh.class64.e_ident[2] = 'L';
		eh.class64.e_ident[3] = 'F';
		eh.class64.e_ident[4] = 2;
		eh.class64.e_type = 3;
		eh.class64.e_machine = 183;
		eh.class64.e_phoff = sizeof(ElfHeader64);
		eh.class64.e_phentsize = sizeof(ProgramHeader64);
		eh.class64.e_phnum = 2;
		if (strcmp(setup, "bad-phentsize") == 0)
			eh.class64.e_phentsize = 7;
		if (strcmp(setup, "big-phnum") == 0)
			eh.class64.e_phnum = 0xfffe;
		if (strcmp(setup, "phoff-past-end") == 0)
			eh.class64.e_phoff = 1 << 20;
		if (strcmp(setup, "no-headers") == 0)
			eh.class64.e_phnum = 0;
		if (strcmp(setup, "many-headers") == 0)
			eh.class64.e_phnum = 17;
		write(fd, &eh, sizeof(eh));
		if (strcmp(setup, "many-headers") == 0) {
			/* 17 headers: one full batch of 16, then one more. */
			for (int i = 0; i < 17; i++) {
				memset(&ph, 0, sizeof(ph));
				ph.class64.p_type = 1;
				ph.class64.p_flags = (i % 2) ? 4 : 5;
				ph.class64.p_offset = i * 8;
				write(fd, &ph, sizeof(ph));
			}
			close(fd);
			return 0;
		}
		if (strcmp(setup, "no-headers") == 0 || strcmp(setup, "phoff-past-end") == 0) {
			close(fd);
			return 0;
		}
		memset(&ph, 0, sizeof(ph));
		ph.class64.p_type = 1;
		ph.class64.p_flags = 5;
		ph.class64.p_offset = 0;
		write(fd, &ph, sizeof(ph));
		if (strcmp(setup, "two-headers") == 0) {
			ph.class64.p_type = 3;
			ph.class64.p_flags = 4;
			ph.class64.p_offset = 4096;
			write(fd, &ph, sizeof(ph));
		}
	} else if (strcmp(setup, "class32") == 0) {
		memset(&eh, 0, sizeof(eh));
		eh.class32.e_ident[0] = 0x7f;
		eh.class32.e_ident[1] = 'E';
		eh.class32.e_ident[2] = 'L';
		eh.class32.e_ident[3] = 'F';
		eh.class32.e_ident[4] = 1;
		eh.class32.e_type = 2;
		eh.class32.e_machine = 3;
		eh.class32.e_phoff = sizeof(ElfHeader32);
		eh.class32.e_phentsize = sizeof(ProgramHeader32);
		eh.class32.e_phnum = 1;
		/* The 32-bit sizes, not the union's: a real 32-bit ELF. */
		write(fd, &eh, sizeof(ElfHeader32));
		memset(&ph, 0, sizeof(ph));
		ph.class32.p_type = 1;
		ph.class32.p_flags = 6;
		ph.class32.p_offset = 8;
		write(fd, &ph, sizeof(ProgramHeader32));
	} else if (strcmp(setup, "unknown-class") == 0 || strcmp(setup, "truncated") == 0) {
		memset(&eh, 0, sizeof(eh));
		eh.class64.e_ident[0] = 0x7f;
		eh.class64.e_ident[1] = 'E';
		eh.class64.e_ident[2] = 'L';
		eh.class64.e_ident[3] = 'F';
		eh.class64.e_ident[4] = strcmp(setup, "truncated") == 0 ? 2 : 9;
		write(fd, &eh, strcmp(setup, "truncated") == 0 ? 16 : sizeof(eh));
	} else if (strcmp(setup, "script") == 0) {
		write(fd, "#!/bin/sh\necho hi\n", 18);
	} else {
		close(fd);
		return -1;
	}
	close(fd);
	return 0;
}

int main(void)
{
	char path[PATH_MAX];
	const char *tmp = getenv("TMPDIR") ? getenv("TMPDIR") : "/tmp";
	static const char *setups[] = {
		"two-headers", "one-header", "bad-phentsize", "big-phnum",
		"many-headers", "phoff-past-end", "no-headers",
		"class32", "unknown-class", "script", "truncated",
	};

	/* Stable error paths (no such file, not an ELF, a directory). */
	open_and_iterate("/nonexistent-elf-xyz", NULL);
	open_and_iterate("/etc/passwd", NULL);
	open_and_iterate("/tmp", NULL);

	/* A temporary file in each state write_setup() knows. */
	snprintf(path, sizeof(path), "%s/elf-fi-XXXXXX", tmp);
	int fd = mkstemp(path);
	if (fd < 0) { perror("mkstemp"); return 1; }
	close(fd);
	for (size_t i = 0; i < sizeof(setups) / sizeof(setups[0]); i++) {
		if (write_setup(path, setups[i]) < 0) {
			fprintf(stderr, "write_setup(%s) failed\n", setups[i]);
			continue;
		}
		open_and_iterate(path, setups[i]);
	}

	unlink(path);
	return 0;
}
