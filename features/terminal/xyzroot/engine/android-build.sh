#!/usr/bin/env bash
# Builds the vendored xyzroot engine for the ABIs the app ships and stages them
# as a jniLibs tree:
#
#   <out>/arm64-v8a/libxyzroot.so
#   <out>/armeabi-v7a/libxyzroot.so
#   <out>/x86/libxyzroot.so
#
# Usage: android-build.sh <NDK dir> <output dir>
#
# xyzroot is a normal Android executable named libxyzroot.so so Android's jniLib
# extractor ships it with the APK; the app execs it directly (see
# features/terminal/src/main/java/com/xyzterm/exec).
#
# The engine source is vendored from https://github.com/vxyzview/xyzroot
# (features/terminal/xyzroot/engine/README.md records the exact upstream
# commit). Upstream builds all four Android ABIs; this app ships arm64-v8a,
# armeabi-v7a and x86, so x86_64 is built in a temporary directory and dropped.
set -euo pipefail

ndk=$(cd "${1:?the NDK directory}" && pwd)
out=${2:?the output directory}
here=$(cd "$(dirname "$0")" && pwd)

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

"$here/xyzroot/android-build.sh" "$ndk" "$tmp"

for abi in arm64-v8a armeabi-v7a x86; do
	mkdir -p "$out/$abi"
	cp "$tmp/$abi/libxyzroot.so" "$out/$abi/libxyzroot.so"
done
