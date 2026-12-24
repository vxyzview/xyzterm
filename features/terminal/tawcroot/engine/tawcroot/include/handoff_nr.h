/* The handoff marker's syscall number, shared by the stub (asm) and
 * resume.c. Any number tawcroot traps unconditionally works: the
 * marker's IP is not allowlisted, so it always traps, and the handler
 * recognises it by si_call_addr before dispatch. getuid is trapped for
 * the virtual identity; filter.c refuses to install if it ever gains
 * predicates. */

#pragma once

#if defined(__x86_64__)
# define TAWC_HANDOFF_MARKER_NR 102   /* __NR_getuid */
#elif defined(__aarch64__)
# define TAWC_HANDOFF_MARKER_NR 174   /* __NR_getuid */
#else
# error "unsupported arch"
#endif
