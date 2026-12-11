/* C API of the Rust port of `execve/elf.c`. */
#ifndef ELF_RS_H
#define ELF_RS_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

/* The same layout as proot's ElfHeader union (64-bit member largest). */
typedef union {
	unsigned char bytes[64];
} ElfHeader;

int open_elf(const char *t_path, ElfHeader *elf_header);

/* The same functions under `rust_anything_` names, for shadow runs. */
int rust_anything_open_elf(const char *t_path, ElfHeader *elf_header);

#endif /* ELF_RS_H */
