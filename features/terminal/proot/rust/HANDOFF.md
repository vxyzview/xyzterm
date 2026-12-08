# Handoff: proot C -> Rust port

Where the port stands, for a fresh session. The measured state is `PORT_MAP.md`;
this file is the narrative around it.

## Tooling facts (non-obvious, cost real digging)

- rust-anything detects the whole repo as Java because of the module's `build.gradle.kts`.
  Always pass the C root explicitly: `rust-anything analyze src/main/cpp --lang c`, unit ids
  relative to it (`path/path.c`), bridge with `--force` for caution units, and put crates in
  `-o rust/<name>-rs`.
- Recording the C original needs these CFLAGS (CMake generates `build.h` and `loader-info.c`):
  `-I/tmp -D_GNU_SOURCE -D__STDC_WANT_LIB_EXT1__=1 -DPROOT_UNBUNDLE_LOADER /tmp/loader-info.c`
  with `/tmp/build.h` (VERSION, HAVE_PROCESS_VM) and `/tmp/loader-info.c`
  (`const ssize_t offset_to_pokedata_workaround = 0;`). They are not saved anywhere, so keep
  them per crate.
- `bench` and `report` cannot link these units: proot's `cli.c` and `loader.c` define `main`
  and `_start`. `diff` and `gate` are the proof.
- Nested proot is impossible on this host: the session already runs under proot's ptrace
  (TracerPid set). proot itself cannot be run or tested here; use a device or the CI build.
- The host C proot builds (musl portability fixes were made to the sources in this module).
- The sandbox also mangles symlinks and files with l2s-shaped names (`.l2s.`), and silently
  drops symlinks in /tmp: test such things outside it, or in CI.
- CI: `.github/workflows/proot-rust.yml` runs every crate's tests, fmt and clippy on push and
  pull request, and gates the rust-anything units once `RUST_ANYTHING_BIN` is a repo variable.
  It caught a real bug the local umask (0077) hid: mkdtemp must chmod 0700 itself.

## Units done (gate passed)

| Unit | Crate | Cases |
| --- | --- | ---: |
| `path/path.c` `compare_paths` | `rust/path-rs` | 432/432 |
| `execve/ldso.c` `is_env_name` | `rust/ldso-rs` | 234/234 |
| `syscall/sysnum.c` `detranslate_sysnum` | `rust/sysnum-rs` | 154/154 |
| `tracee/event.c` `seccomp_*` (2 of 3) | `rust/event-rs` | 2/3, open on `event_loop` |

`event-rs` is open on purpose: `event_loop` is the whole ptrace event loop and belongs to
the C tracee layer; no input space can reach it (fuzz is dry), so its one case only sees a
return value. Do not write a fake version to turn the case green.

`rust/link2symlink-rs` is hand-ported, outside rust-anything's per-unit loop: the pure
helpers of link2symlink.c (get_link_count, is_intermediate_of,
have_same_directory_name, name_link_count, is_final_name_of, is_name_of_chain,
hash_lost_intermediate, replace_symlink, in_same_directory, find_moved_final), checked by `cargo test` against 91 cases the real C code produced
via a C oracle harness (a copy of link2symlink.c with the helpers made non-static,
linked against the proot build objects). Oracle sources: /tmp/l2s-oracle (temporary).

Not trusted on this host: cases that need real `.l2s.` entries on disk (is_internal_file,
find_intermediate...). This session runs under proot with --link2symlink, and the host's
sandbox mangles symlinks/entries with l2s-shaped names: symlink() succeeds but the entry
comes back as a regular file and readlink fails with EINVAL, so the C original itself
misbehaves. Record those on a device or outside the sandbox. The oracle's is_internal_file
lines were filtered out of tests/oracle-cases.jsonl for that reason.

`rust/path-proc-rs` ports the pid-only part of path/proc.c's readlink_proc
(/proc/self substitution, /proc/<pid>/fd pass-through), depending on path-rs for
compare_paths, checked by 14 oracle cases. The /proc/<pid>/{exe,cwd,root}
substitutions need the global tracee list and stay in C.

`rust/path-temp-rs` ports get_temp_directory (PROOT_TMP_DIR or P_tmpdir,
then realpath, unresolved on failure) plus the cached TempDirectory form,
checked by 5 oracle scenarios (unset, dir, symlink, missing, empty), and the
creating helpers (create_temp_name/directory/file, open_temp_file) with a
TempEntry drop guard in place of the talloc destructor, checked against the C
profile (shape, 0700 dir / 0600 file, removal on drop, stream content).

`rust/path-canon-rs` ports pop_component and next_component from path/canon.c,
checked by 26 oracle cases (canon.c compiled with the two helpers made
non-static, linked against the proot objects).

`rust/path-string-rs` ports chop_finality and substitute_path_prefix from
path/path.c, checked by 27 oracle cases.

## What blocks a bigger port

`bridge` keeps an export in C when it passes `Tracee*`/`Extension*`, a struct pointer, a
variadic, or a buffer without a size. Nearly every proot export is like that, so most files
have nothing bridgeable. Making progress means wrappers that take plain arguments and are
still faithful, or porting whole units by hand with the cases as the check.

## References the user gave

- https://github.com/termux/proot: upstream of the vendored C code.
- https://github.com/proot-me/proot-rs: an existing Rust rewrite (v0.1.0). Its open issues
  are the known gaps: #43 (`getdents64` does not reflect binds; this is link2symlink's
  `handle_getdents_exit`), #42 (`unshare(CLONE_FS)` breaks cwd emulation), #68/#62 (Android
  seccomp/install problems), #71 (ENOEXEC child init).

## Verified how

- Host recordings are exact. Android uses bionic, not musl: any function whose result
  depends on libc (strerror text, path limits) needs a device recording before being
  trusted. Target widths (`long` 64-bit on arm64, 32-bit on armv7) were checked by reading
  the code; this rustc has no Android targets installed to cross-check.
