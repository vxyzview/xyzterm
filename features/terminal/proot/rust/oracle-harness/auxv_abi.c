/*
 * C ABI check for the Rust port of execve/auxv.c: includes the crate's
 * auxv_rs.h and checks the ElfAuxVector layout and the function types.
 *
 * Not wired into run.sh (it is edited concurrently); run it by hand:
 *
 *   gcc -std=c11 -Wall -Wextra -D_GNU_SOURCE \
 *       -I features/terminal/proot/rust/auxv-rs/include \
 *       features/terminal/proot/rust/oracle-harness/auxv_abi.c -o /tmp/auxv_abi
 *   /tmp/auxv_abi
 *
 * Cross-check against proot's own declaration by including the C header
 * first (it must come first: both define ElfAuxVector):
 *
 *   gcc -std=c11 -Wall -Wextra -D_GNU_SOURCE -DAUXV_ABI_WITH_C_HEADER \
 *       -I features/terminal/proot/rust/auxv-rs/include \
 *       -I features/terminal/proot/src/main/cpp \
 *       -I features/terminal/proot/src/main/cpp/talloc \
 *       features/terminal/proot/rust/oracle-harness/auxv_abi.c -o /tmp/auxv_abi_c
 *   /tmp/auxv_abi_c
 *
 * The static assertions are the whole check; add -DAUXV_ABI_WITH_RUST and
 * link the auxv-rs staticlib/cdylib to also resolve the exported symbols.
 */

#include <stddef.h>
#include <stdio.h>

#ifdef AUXV_ABI_WITH_C_HEADER
#include "execve/auxv.h"
#endif
#include "auxv_rs.h"

/* word_t is the host word: unsigned long, matching proot's arch.h. */
_Static_assert(sizeof(word_t) == sizeof(unsigned long), "word_t is unsigned long");
_Static_assert((word_t) -1 > 0, "word_t is unsigned");

/* ElfAuxVector: two host words, type first. */
_Static_assert(sizeof(ElfAuxVector) == 2 * sizeof(word_t), "ElfAuxVector is two words");
_Static_assert(offsetof(ElfAuxVector, type) == 0, "type is first");
_Static_assert(offsetof(ElfAuxVector, value) == sizeof(word_t), "value follows type");
_Static_assert(sizeof(((ElfAuxVector *) 0)->type) == sizeof(word_t), "type is a word");
_Static_assert(sizeof(((ElfAuxVector *) 0)->value) == sizeof(word_t), "value is a word");

/* The exported functions have exactly the C signatures. */
_Static_assert(__builtin_types_compatible_p(
	__typeof__(&get_elf_aux_vectors_address), word_t (*)(const Tracee *)),
	"get_elf_aux_vectors_address signature");
_Static_assert(__builtin_types_compatible_p(
	__typeof__(&fetch_elf_aux_vectors), ElfAuxVector *(*)(const Tracee *, word_t)),
	"fetch_elf_aux_vectors signature");
_Static_assert(__builtin_types_compatible_p(
	__typeof__(&add_elf_aux_vector), int (*)(ElfAuxVector **, word_t, word_t)),
	"add_elf_aux_vector signature");
_Static_assert(__builtin_types_compatible_p(
	__typeof__(&push_elf_aux_vectors), int (*)(Tracee *, ElfAuxVector *, word_t)),
	"push_elf_aux_vectors signature");

/* The shadow names have the same signatures. */
_Static_assert(__builtin_types_compatible_p(
	__typeof__(&rust_anything_get_elf_aux_vectors_address), word_t (*)(const Tracee *)),
	"rust_anything_get_elf_aux_vectors_address signature");
_Static_assert(__builtin_types_compatible_p(
	__typeof__(&rust_anything_fetch_elf_aux_vectors), ElfAuxVector *(*)(const Tracee *, word_t)),
	"rust_anything_fetch_elf_aux_vectors signature");
_Static_assert(__builtin_types_compatible_p(
	__typeof__(&rust_anything_add_elf_aux_vector), int (*)(ElfAuxVector **, word_t, word_t)),
	"rust_anything_add_elf_aux_vector signature");
_Static_assert(__builtin_types_compatible_p(
	__typeof__(&rust_anything_push_elf_aux_vectors), int (*)(Tracee *, ElfAuxVector *, word_t)),
	"rust_anything_push_elf_aux_vectors signature");

int main(void)
{
#ifdef AUXV_ABI_WITH_RUST
	/* Resolve the exports; calling them needs a real Tracee, so just make
	 * sure the linker finds them. */
	word_t (*const get_address)(const Tracee *) = rust_anything_get_elf_aux_vectors_address;
	ElfAuxVector *(*const fetch)(const Tracee *, word_t) = rust_anything_fetch_elf_aux_vectors;
	int (*const add)(ElfAuxVector **, word_t, word_t) = rust_anything_add_elf_aux_vector;
	int (*const push)(Tracee *, ElfAuxVector *, word_t) = rust_anything_push_elf_aux_vectors;

	(void) get_address;
	(void) fetch;
	(void) add;
	(void) push;
#endif

	printf("{\"word_t\": %zu, \"ElfAuxVector\": %zu, \"type\": %zu, \"value\": %zu, "
	       "\"static_assertions\": true, \"rust_symbols\": %s}\n",
	       sizeof(word_t), sizeof(ElfAuxVector),
	       offsetof(ElfAuxVector, type), offsetof(ElfAuxVector, value),
#ifdef AUXV_ABI_WITH_RUST
	       "true"
#else
	       "false"
#endif
	);
	return 0;
}
