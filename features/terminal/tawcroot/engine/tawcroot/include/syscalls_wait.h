/* Masked waits: keep SIGSYS out of every wait mask (syscalls_wait.c). */

#pragma once

#include <stdint.h>

void tawcroot_wait_register(void);

