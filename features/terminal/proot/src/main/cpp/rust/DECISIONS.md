# Decisions

## ADR-0001: sysnum.c is larger than 3x in Rust

The unit `syscall/sysnum.c` is 92 lines of C, but it drives `sysnum.h`, the
`Sysnum` enum of every syscall PRoot knows, and `sysnums-*.h`, one sparse
table per architecture. The Rust port spells both out as generated data
(`sysnum-rs/src/sysnum.rs`, `src/tables.rs`), so it is 21x the C's lines.
The check does not count C headers as part of the unit's implementation, and
the data cannot shrink without hiding the mapping or reading the C headers at
build time. The user approved the size decision on 2026-12-15.

## ADR-0002: ldso.c is larger than 3x in Rust

The unit `execve/ldso.c` is 365 lines of C and 570 lines of Rust. The check
also counts the Rust of the `elf-rs` path dependency (691 lines), which is a
port of `execve/elf.c` - a file the C unit calls but that the C side of the
check does not count. The port itself is within 1.6x. The user approved the
size decision on 2026-12-15.
