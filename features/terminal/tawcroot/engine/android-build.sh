#!/usr/bin/env bash
# Builds the tawcroot engine for the ABI the app ships and stages it as a
# jniLibs tree:
#
#   <out>/arm64-v8a/libtawcroot.so
#
# Usage: android-build.sh <NDK dir> <output dir>
#
# tawcroot is a freestanding, static, non-PIE executable. It is named
# libtawcroot.so so Android's jniLib extractor ships it with the APK; the
# app execs it directly (see features/terminal/src/main/java/com/xyzterm/exec).
#
# The engine source is vendored from https://github.com/wmww/tawc
# (features/terminal/tawcroot/engine/README.md records the exact upstream
# commit). Only aarch64 is supported: tawcroot has no 32-bit ARM port.
set -euo pipefail

ndk=$(cd "${1:?the NDK directory}" && pwd)
out=${2:?the output directory}
here=$(cd "$(dirname "$0")" && pwd)

export ANDROID_NDK_HOME="$ndk"

# The upstream Makefile fixes the Android API level at 29 and names the
# output libtawcroot.so. OUT is kept out of the jniLibs tree so stale
# objects never ship.
make -s --no-print-directory \
	-C "$here/tawcroot" \
	-j"$(nproc)" \
	ABI=aarch64 \
	OUT="$here/build/tawcroot-aarch64" \
	tawcroot

mkdir -p "$out/arm64-v8a"
cp "$here/build/tawcroot-aarch64/libtawcroot.so" "$out/arm64-v8a/libtawcroot.so"
