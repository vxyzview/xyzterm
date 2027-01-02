#!/usr/bin/env bash
# Runs byte-unixbench through the execution models of the four Android terminals
# compared in the README:
#
#   native      no syscall translation (the Termux model)
#   reterminal  proot (the ReTerminal fallback on stock Android)
#   tawc        tawcroot (the TAWC app)
#   xyzterm     xyzroot (this app)
#
# All four run the same Debian rootfs and the same byte-unixbench checkout, one
# after another on the same runner, so the numbers differ only by the runtime.
#
# Usage: unixbench.sh <rootfs> <output-dir>
#
# Environment:
#   TAWCROOT    host tawcroot binary
#   XYZROOT     host xyzroot binary
#   PROOT        proot binary (default: proot)
#   ITERATIONS   UnixBench -i value (default: 1)
#   TESTS         UnixBench test selection (default: index)
set -euo pipefail

ROOTFS=${1:?usage: unixbench.sh <rootfs> <output-dir>}
OUTDIR=${2:?usage: unixbench.sh <rootfs> <output-dir>}
TAWCROOT=${TAWCROOT:?set TAWCROOT to the host tawcroot binary}
XYZROOT=${XYZROOT:?set XYZROOT to the host xyzroot binary}
PROOT=${PROOT:-proot}
ITERATIONS=${ITERATIONS:-1}
TESTS=${TESTS:-index}
GUEST_DIR=/opt/UnixBench

case "$ITERATIONS" in
    ''|*[!0-9]*)
        echo "unixbench.sh: ITERATIONS must be a positive integer" >&2
        exit 2
        ;;
esac
case "$TESTS" in
    ''|*[!A-Za-z0-9_-]*)
        echo "unixbench.sh: TESTS must be a UnixBench test name" >&2
        exit 2
        ;;
esac
if [ "$ITERATIONS" -lt 1 ]; then
    echo "unixbench.sh: ITERATIONS must be a positive integer" >&2
    exit 2
fi

mkdir -p "$OUTDIR"
ROOTFS=$(cd "$ROOTFS" && pwd)
OUTDIR=$(cd "$OUTDIR" && pwd)
TAWCROOT=$(cd "$(dirname "$TAWCROOT")" && pwd)/$(basename "$TAWCROOT")
XYZROOT=$(cd "$(dirname "$XYZROOT")" && pwd)/$(basename "$XYZROOT")

unmount_guest_fs() {
    for dir in sys dev proc; do
        if mountpoint -q "$ROOTFS/$dir"; then
            sudo umount "$ROOTFS/$dir" || true
        fi
    done
}
trap unmount_guest_fs EXIT

run_engine() {
    local name=$1
    shift
    echo "==> $name"
    local log="$OUTDIR/$name.log"
    if ! "$@" >"$log" 2>&1; then
        echo "unixbench.sh: $name failed" >&2
        tail -n 100 "$log" >&2
        exit 1
    fi
    if ! grep -q 'System Benchmarks Index Score' "$log"; then
        echo "unixbench.sh: $name produced no index score" >&2
        tail -n 100 "$log" >&2
        exit 1
    fi
    grep 'System Benchmarks Index Score' "$log" | tail -n 1
}

# Run always invokes `make check` / `make all` before testing. The rootfs image
# is compiled once by the workflow, so MAKE=/bin/true makes that check a no-op
# and every runtime executes the exact same prebuilt binaries.
echo "==> native (chroot, no syscall translation)"
for dir in proc dev sys; do
    sudo mount --bind "/$dir" "$ROOTFS/$dir"
done
run_engine native \
    sudo chroot "$ROOTFS" /usr/bin/env \
        MAKE=/bin/true \
        UB_RESULTDIR="$GUEST_DIR/results-native" \
        UB_TMPDIR="$GUEST_DIR/tmp-native" \
        /bin/bash -c "cd $GUEST_DIR && ./Run -i $ITERATIONS -c 1 -b $TESTS"
unmount_guest_fs
sudo chown -R "$(id -u):$(id -g)" "$ROOTFS"

echo "==> reterminal (proot)"
PROOT_CMD=()
for rootid in -0 ""; do
    for seccomp in 0 1; do
        candidate=()
        if [ "$seccomp" = 1 ]; then
            candidate+=(env PROOT_NO_SECCOMP=1)
        fi
        candidate+=("$PROOT")
        if [ -n "$rootid" ]; then
            candidate+=("$rootid")
        fi
        candidate+=(
            -r "$ROOTFS"
            -b /proc:/proc -b /dev:/dev -b /sys:/sys
            -w "$GUEST_DIR"
        )
        if "${candidate[@]}" /bin/true >/dev/null 2>&1; then
            PROOT_CMD=("${candidate[@]}")
            break 2
        fi
    done
done
if [ ${#PROOT_CMD[@]} -eq 0 ]; then
    echo "unixbench.sh: proot failed every probe invocation" >&2
    exit 1
fi
run_engine reterminal \
    "${PROOT_CMD[@]}" /usr/bin/env \
    MAKE=/bin/true \
    UB_RESULTDIR="$GUEST_DIR/results-reterminal" \
    UB_TMPDIR="$GUEST_DIR/tmp-reterminal" \
    /bin/bash -c "cd $GUEST_DIR && ./Run -i $ITERATIONS -c 1 -b $TESTS"

echo "==> tawc (tawcroot)"
run_engine tawc \
    "$TAWCROOT" -s -r "$ROOTFS" -b /proc:/proc -b /dev:/dev -b /sys:/sys -- /usr/bin/env \
    MAKE=/bin/true \
    UB_RESULTDIR="$GUEST_DIR/results-tawc" \
    UB_TMPDIR="$GUEST_DIR/tmp-tawc" \
    /bin/bash -c "cd $GUEST_DIR && ./Run -i $ITERATIONS -c 1 -b $TESTS"

echo "==> xyzterm (xyzroot)"
run_engine xyzterm \
    "$XYZROOT" -s -r "$ROOTFS" -b /proc:/proc -b /dev:/dev -b /sys:/sys -- /usr/bin/env \
    MAKE=/bin/true \
    UB_RESULTDIR="$GUEST_DIR/results-xyzterm" \
    UB_TMPDIR="$GUEST_DIR/tmp-xyzterm" \
    /bin/bash -c "cd $GUEST_DIR && ./Run -i $ITERATIONS -c 1 -b $TESTS"

python3 - "$OUTDIR" <<'PY'
import json
import pathlib
import re
import sys

out = pathlib.Path(sys.argv[1])
engines = [
    ("native", "Termux", "native"),
    ("reterminal", "ReTerminal", "proot"),
    ("tawc", "TAWC", "tawcroot"),
    ("xyzterm", "xyzterm", "xyzroot"),
]
score_re = re.compile(
    r"^\s*System Benchmarks Index Score(?:\s+\(Partial Only\))?\s+([0-9][0-9,]*\.?[0-9]*)\s*$", re.M
)
header_re = re.compile(r"^\s*System Benchmarks (?:Index Values|Partial Index)\b", re.M)
row_re = re.compile(
    r"^(.+?)\s{2,}([0-9][0-9,]*\.?[0-9]*)\s+([0-9][0-9,]*\.?[0-9]*)\s+([0-9][0-9,]*\.?[0-9]*)\s*$"
)

data = {}
for key, _, _ in engines:
    text = (out / f"{key}.log").read_text(errors="replace")
    scores = score_re.findall(text)
    if not scores:
        raise SystemExit(f"no index score in {key}.log")
    header = header_re.search(text)
    section = text[header.start() :] if header else ""
    tests = {}
    for line in section.splitlines():
        match = row_re.match(line)
        if match:
            tests[match.group(1).strip()] = {
                "baseline": float(match.group(2).replace(",", "")),
                "result": float(match.group(3).replace(",", "")),
                "index": float(match.group(4).replace(",", "")),
            }
    data[key] = {"index": float(scores[-1].replace(",", "")), "tests": tests}
(out / "results.json").write_text(json.dumps(data, indent=2, sort_keys=True) + "\n")

native = data["native"]["index"]
lines = [
    "| App | Runtime | UnixBench index | vs native |",
    "| --- | --- | ---: | ---: |",
]
for key, app, runtime in engines:
    value = data[key]["index"]
    lines.append(f"| {app} | {runtime} | {value:.1f} | {value / native:.2f}x |")
lines.append("")
lines.append("| Test | " + " | ".join(app for _, app, _ in engines) + " |")
lines.append("| --- | " + " | ".join("---:" for _ in engines) + " |")
names = []
for key, _, _ in engines:
    for test in data[key]["tests"]:
        if test not in names:
            names.append(test)
for test in names:
    row = [test]
    for key, _, _ in engines:
        entry = data[key]["tests"].get(test)
        row.append(f"{entry['index']:.1f}" if entry else "—")
    lines.append("| " + " | ".join(row) + " |")
lines.append("")
lines.append(
    "\n\nOverall index score: "
    + ", ".join(f"{app} {data[key]['index']:.1f}" for key, app, _ in engines)
)
(out / "summary.md").write_text("\n".join(lines) + "\n")
print("\n".join(lines))
PY
