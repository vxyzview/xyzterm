/* C API of the Rust port of `execve/auxv.c`.
 *
 * `ElfAuxVector` is proot's ABI-independent in-memory form of an ELF
 * auxiliary vector: two words of the *host* (`word_t`), not of the tracee.
 * The tracee's word size (a 32-bit tracee on a 64-bit host, for instance)
 * is handled by the implementation when it reads or writes the vectors,
 * through sizeof_word(tracee) -- this struct is always two host words.
 */
#ifndef AUXV_RS_H
#define AUXV_RS_H

#include <stddef.h>

/* proot's arch.h and tracee.h define these; when they are not included
 * yet, define the same types so this header works on its own. Identical
 * typedef redefinitions are accepted when the proot headers come later. */
#ifndef ARCH_H
typedef unsigned long word_t;
#endif

struct tracee;
#ifndef TRACEE_H
typedef struct tracee Tracee;
#endif

/* The same layout as proot's `ElfAuxVector` (execve/auxv.h). When both
 * headers are included, include the C one first: it defines the struct. */
#ifndef AUXV
typedef struct elf_aux_vector {
	word_t type;
	word_t value;
} ElfAuxVector;
#endif

word_t get_elf_aux_vectors_address(const Tracee *tracee);
ElfAuxVector *fetch_elf_aux_vectors(const Tracee *tracee, word_t address);
int add_elf_aux_vector(ElfAuxVector **vectors, word_t type, word_t value);
int push_elf_aux_vectors(Tracee *tracee, ElfAuxVector *vectors, word_t address);

/* The same functions under `rust_anything_` names, for shadow runs. */
word_t rust_anything_get_elf_aux_vectors_address(const Tracee *tracee);
ElfAuxVector *rust_anything_fetch_elf_aux_vectors(const Tracee *tracee, word_t address);
int rust_anything_add_elf_aux_vector(ElfAuxVector **vectors, word_t type, word_t value);
int rust_anything_push_elf_aux_vectors(Tracee *tracee, ElfAuxVector *vectors, word_t address);

#endif /* AUXV_RS_H */
