#!/usr/bin/env bash
# Rebuild the C proot, regenerate the oracle cases from the real C code, and
# save them where each crate's replay test reads them. Run it on a normal Linux
# machine (or CI): it needs cmake, a C compiler and the proot sources, and it
# writes the .l2s entries and nested links a sandboxed session mangles.
set -euo pipefail

HERE=$(cd "$(dirname "$0")" && pwd)
PROOT=$(cd "$HERE/../.." && pwd)
CPP="$PROOT/src/main/cpp"
RUST="$PROOT/rust"
BUILD=${BUILD:-$(mktemp -d)}
WORK=$(mktemp -d)

# glibc's strerror_r returns char*, the XSI (musl, bionic) one returns int.
# talloc/config.h is generated for glibc; tell it when the libc is XSI.
LIBC_FLAGS=()
if printf '#include <string.h>\n_Static_assert(__builtin_types_compatible_p(__typeof__(strerror_r(1, 0, 0)), int), "xsi");\nint main(void) { return 0; }\n' |
	gcc -x c - -c -o /dev/null 2>/dev/null; then
	LIBC_FLAGS+=(-DSTRERROR_R_XSI_NOT_GNU)
fi

CFLAGS_COMMON=(-O0 -g -D_GNU_SOURCE -D_FILE_OFFSET_BITS=64 -D__STDC_WANT_LIB_EXT1__=1 "${LIBC_FLAGS[@]}"
	-DPROOT_UNBUNDLE_LOADER -I"$BUILD" -I"$CPP" -I"$CPP/talloc")

echo "== building the C proot in $BUILD"
cmake -S "$CPP" -B "$BUILD" -DCMAKE_BUILD_TYPE=Release -DCMAKE_C_FLAGS="${LIBC_FLAGS[*]}" >/dev/null
cmake --build "$BUILD" -j"$(nproc)" >/dev/null

# Every proot object except the two that define main/_start.
mapfile -t ALL_OBJECTS < <(find "$BUILD/CMakeFiles/proot.dir" -name '*.o' |
	grep -v '/cli/cli.c.o$' | grep -v '/cli/proot.c.o$')

# <output> [<excluded original object>] <main source> <extra source>...
# The excluded objects are the ones an oracle's own copy of a file replaces
# (only needed when the helper is static there); they are skipped, not linked.
link_oracle() {
	local out=$1
	shift 1
	local excluded=()
	while [ "${1:-}" != "" ] && [ "${1%.o}" != "$1" ]; do
		excluded+=("$1")
		shift
	done
	local main=$1
	shift 1
	local objects=()
	local object
	for object in "${ALL_OBJECTS[@]}"; do
		local skip=""
		local ex
		for ex in "${excluded[@]}"; do
			case "$object" in
			*"/$ex") skip=1 ;;
			esac
		done
		[ -n "$skip" ] || objects+=("$object")
	done
	gcc "${CFLAGS_COMMON[@]}" "$main" "$@" "${objects[@]}" -o "$out" -ldl
}

echo "== link2symlink, path/proc, path/path helpers (oracle.c + l2s_test.c)"
link_oracle "$WORK/oracle" extension/link2symlink/link2symlink.c.o \
	"$HERE/oracle.c" "$HERE/l2s_test.c" "$HERE/proc_test.c"
(cd "$WORK" && ./oracle) >"$WORK/oracle.jsonl"
# readlink_proc and readlink_proc2 cases belong to path-proc-rs. They are
# recorded for the oracle's own pid (the "pid" field and /proc/<pid> paths):
# mask it (the crate's test puts its pid back) so the file only changes when an
# answer does. A literal /proc/<that pid> in an argument would be masked too;
# no case uses one.
PID=$(awk 'match($0, /"pid":[0-9]+/) { print substr($0, RSTART + 6, RLENGTH - 6); exit }' "$WORK/oracle.jsonl")
grep -E '"fn": ?"(readlink_proc|readlink_proc2)"' "$WORK/oracle.jsonl" \
	| sed -E "s#/proc/$PID([^0-9]|\$)#/proc/@PID@\1#g; s#\"pid\":$PID#\"pid\":0#g" \
	>"$RUST/path-proc-rs/tests/oracle-cases.jsonl" || true
# link2symlink-rs replays only what it ports: the file is filtered below.
# The random l2s-XXXXXX trees appear in the arguments (under $TMPDIR, or
# L2S_BASE): their directory and name are masked (the crate's test replays the
# scenario in its own tree) so the file only changes when an answer does.
grep -vE '"fn": ?"(is_internal_file|resolve_faked_hard_link|readlink_proc|readlink_proc2)"' "$WORK/oracle.jsonl" \
	| sed -E 's#(/[^"/]*)*/l2s-(mi|se|sd|mv|rf|rs|fs|fi|dir)-[A-Za-z0-9]{6}#/tmp/l2s-\2-NNNN#g' \
	>"$RUST/link2symlink-rs/tests/oracle-cases.jsonl"

echo "== execve/elf (elfo.c)"
link_oracle "$WORK/elfo" "$HERE/elfo.c"
# The temporary ELF file's random suffix is masked (the crate's test makes its own).
(cd "$WORK" && ./elfo) \
	| sed -E 's#elf-fi-[A-Za-z0-9]{6}#elf-fi-NNNN#g' \
	>"$RUST/elf-rs/tests/oracle-cases.jsonl"

echo "== path/canon helpers (canon.c + canon_test.c)"
link_oracle "$WORK/canon" path/canon.c.o "$HERE/canon.c" "$HERE/canon_test.c"
(cd "$WORK" && ./canon) >"$RUST/path-canon-rs/tests/oracle-cases.jsonl"

echo "== which, realpath2, getcwd2 (pathpath.c)"
link_oracle "$WORK/pathpath" "$HERE/pathpath.c"
# The temporary tree's directory and random name are masked (the crate's test
# makes its own and maps the recorded one onto it).
(cd "$WORK" && ./pathpath) \
	| sed -E 's#(/[^"/]*)*/pp-fi-[A-Za-z0-9]{6}#/tmp/pp-fi-NNNN#g' \
	>"$RUST/path-rs/tests/pathpath-cases.jsonl"

echo "== path/path string helpers (pathstr.c)"
link_oracle "$WORK/pathstr" "$HERE/pathstr.c"
(cd "$WORK" && ./pathstr) >"$RUST/path-string-rs/tests/oracle-cases.jsonl"

# The helpers below stay out of the C ABI (they take a Tracee or a binding
# table), so their oracles are separate programs whose output is appended.
echo "== binding table (binding_test.c)"
mkdir -p "$RUST/binding-rs/tests"
link_oracle "$WORK/binding" "$HERE/binding_test.c"
(cd "$WORK" && ./binding) >"$RUST/binding-rs/tests/oracle-cases.jsonl"

echo "== strip_root (strip_root.c)"
link_oracle "$WORK/strip_root" "$HERE/strip_root.c"
(cd "$WORK" && ./strip_root) >>"$RUST/path-string-rs/tests/oracle-cases.jsonl"

echo "== get_temp_directory (tdir.c)"
link_oracle "$WORK/tdir" "$HERE/tdir.c"
# One fresh process per scenario: the C caches its answer in a static.
{
	echo '{"scenario": "unset", "value": null, "ok": '"$( (cd "$WORK" && TSCEN=u ./tdir) | python3 -c 'import json,sys; print(json.dumps(sys.stdin.read().strip()))')"'}'
	echo '{"scenario": "dir", "value": "/home/xyzterm", "ok": '"$( (cd "$WORK" && TSCEN=d/home/xyzterm ./tdir) | python3 -c 'import json,sys; print(json.dumps(sys.stdin.read().strip()))')"'}'
	echo '{"scenario": "missing", "value": "/nonexistent-dir-xyz", "ok": '"$( (cd "$WORK" && TSCEN=m ./tdir) | python3 -c 'import json,sys; print(json.dumps(sys.stdin.read().strip()))')"'}'
	echo '{"scenario": "empty", "value": "", "ok": '"$( (cd "$WORK" && TSCEN=e ./tdir) | python3 -c 'import json,sys; print(json.dumps(sys.stdin.read().strip()))')"'}'
} >"$RUST/path-temp-rs/tests/oracle-cases.jsonl"

echo "== temp entries (tcreate.c)"
link_oracle "$WORK/tcreate" "$HERE/tcreate.c"
(cd "$WORK" && ./tcreate) >"$RUST/path-temp-rs/tests/temp-entries.jsonl"

echo "== l2s directory operations (l2sdir.c)"
cp "$CPP/extension/link2symlink/link2symlink.c" "$WORK/l2sdir_test.c"
sed -i -E 's/^static int (l2s_symlink|l2s_unlink|l2s_rename|l2s_lstat)\(/int \1(/' "$WORK/l2sdir_test.c"
link_oracle "$WORK/l2sdir" extension/link2symlink/link2symlink.c.o "$HERE/l2sdir.c" "$WORK/l2sdir_test.c"
(cd "$WORK" && ./l2sdir) >"$WORK/l2sdir.jsonl"
# The crate notes these in tests/l2s_directory.rs; the run output is kept as
# the reference next to the oracle.
cp "$WORK/l2sdir.jsonl" "$HERE/cases/l2sdir-cases.jsonl"

echo "== execve/ldso (ldso_harness.c, includes ldso.c for its static helpers)"
link_oracle "$WORK/ldso" execve/ldso.c.o "$HERE/ldso_harness.c"
(cd "$WORK" && ./ldso) >"$RUST/ldso-rs/tests/oracle-cases.jsonl"

echo "== done: cases written under $RUST"
