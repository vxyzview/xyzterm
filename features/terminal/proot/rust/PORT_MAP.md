# Port map: cpp

4 of 22 units have a Rust port; no original changed since it was recorded.

## Ports

| Unit | Crate | In Rust | Kept in the original | Cases | Last diff | Original | Last change |
| --- | --- | --- | --- | ---: | ---: | --- | --- |
| `execve/ldso.c` | `/home/xyzterm/features/terminal/proot/rust/ldso-rs` | `is_env_name` | `compare_xpointee_env`, `ldso_env_passthru`, `rebuild_host_ldso_paths` | 234 | 234/234 | unchanged | none |
| `path/path.c` | `/home/xyzterm/features/terminal/proot/rust/path-rs` | `compare_paths` | `join_paths`, `which`, `realpath2`, `getcwd2`, `chop_finality`, `guest_canonicalize`, `readlink_proc_pid_fd`, `remember_fd_path`, `forget_fd_path`, `forget_closed_fd_paths`, `get_fd_guest_path`, `translate_path`, `translate_path_guest`, `detranslate_path`, `belongs_to_guestfs`, `compare_paths2`, `list_open_fd`, `substitute_path_prefix` | 432 | 432/432 | unchanged | none |
| `syscall/sysnum.c` | `/home/xyzterm/features/terminal/proot/rust/sysnum-rs` | `detranslate_sysnum` | `get_sysnum`, `set_sysnum`, `stringify_sysnum` | 154 | 154/154 | unchanged | none |
| `tracee/event.c` | `/home/xyzterm/features/terminal/proot/rust/event-rs` | `event_loop`, `seccomp_event_happens_after_enter_sigtrap`, `seccomp_ptrace_event_is_supported` | `launch_process`, `handle_tracee_event`, `restart_tracee` | 3 | 2/3 | unchanged | none |

## Not ported yet

In the order `analyze` suggests.

| Unit | Status | Lines | Exports | Readiness |
| --- | --- | ---: | ---: | ---: |
| `extension/fake_id0/` | caution | 2463 | 33 | 0 |
| `extension/fix_symlink_size/` | caution | 85 | 1 | 85 |
| `compat.h` | ready | 259 | 0 | 78 |
| `arch.h` | ready | 123 | 0 | 75 |
| `extension/hidden_files/` | caution | 120 | 1 | 66 |
| `attribute.h` | ready | 8 | 0 | 84 |
| `extension/mountinfo/` | caution | 151 | 1 | 43 |
| `loader/` | caution | 427 | 1 | 50 |
| `extension/port_switch/` | caution | 174 | 3 | 51 |
| `extension/ashmem_memfd/` | caution | 208 | 0 | 43 |
| `extension/` | caution | 87 | 3 | 43 |
| `cli/` | caution | 740 | 3 | 0 |
| `extension/link2symlink/` | caution | 1768 | 1 | 0 |
| `talloc/` | keep | 3540 | 69 | 0 |
| `extension/kompat/` | caution | 798 | 1 | 0 |
| `extension/sysvipc/` | caution | 1883 | 23 | 0 |
| `ptrace/` | caution | 797 | 7 | 0 |
| `talloc/system/` | caution | 906 | 0 | 0 |

1 of these units has no port on purpose (0 blocked, 1 kept in the original), so 17 units are left to port:

- `talloc/`: keep, Depends on the target (hardware registers, memory layout, inline assembly): keep in C, since a recording on this machine cannot vouch for the target

Regenerate with `rust-anything map src/main/cpp --write`. Commit this file: when the original changes upstream, the next map marks every port whose recording it outdated.
