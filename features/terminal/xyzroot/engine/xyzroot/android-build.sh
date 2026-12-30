#!/usr/bin/env bash
# Builds xyzroot for every supported Android ABI and stages a jniLibs tree:
#
#   <out>/arm64-v8a/libxyzroot.so    (aarch64)
#   <out>/armeabi-v7a/libxyzroot.so  (arm)
#   <out>/x86/libxyzroot.so          (i386)
#   <out>/x86_64/libxyzroot.so       (x86_64)
#
# Usage: android-build.sh <NDK dir> <output dir>
#
# The engine is a normal Android executable named libxyzroot.so so Android's
# package extractor ships it with the APK and the app can exec it directly.
# By default it is dynamically linked against the device's bionic (the normal
# Android executable layout, and the only one that works on older kernels:
# modern static bionic aborts with "arc4random data MADV_WIPEONFORK failed" on
# kernels before MADV_WIPEONFORK, i.e. many Android 8 devices).
#
# Set XYZROOT_STATIC=1 to build static ET_EXEC binaries instead (useful for
# running the bionic build on a Linux host in CI; not the Android default).
#
# Set XYZROOT_LEGACY_NAME=1 to also write libtawcroot.so (a drop-in name for
# apps that still hard-code the old engine filename).
#
# Android 8.0 (API 26) is the minimum target.
set -euo pipefail

ndk=$(cd "${1:?the NDK directory}" && pwd)
out=${2:?the output directory}
here=$(cd "$(dirname "$0")" && pwd)
api=${ANDROID_API:-26}
static=${XYZROOT_STATIC:-0}
opt=${ANDROID_OPT:--O3}

toolchain="$ndk/toolchains/llvm/prebuilt/linux-x86_64/bin"
readelf=""
if [ -x "$toolchain/llvm-readelf" ]; then
	readelf="$toolchain/llvm-readelf"
elif [ -x "$toolchain/llvm-readobj" ]; then
	# llvm-readelf is a symlink to llvm-readobj in newer NDKs.
	readelf="$toolchain/llvm-readobj"
elif command -v readelf >/dev/null 2>&1; then
	readelf=$(command -v readelf)
else
	echo "xyzroot: no readelf/llvm-readelf found" >&2
	exit 1
fi

sources=("$here"/src/*.c)

build_abi() {
	local abi=$1
	local triple=$2
	local cc="$toolchain/${triple}${api}-clang"
	if [ ! -x "$cc" ]; then
		echo "xyzroot: missing compiler $cc" >&2
		exit 1
	fi
	mkdir -p "$out/$abi"
	local target="$out/$abi/libxyzroot.so"
	local mode="dynamic"
	[ "$static" = "1" ] && mode="static"
	echo "  [$abi] ($mode) -> $target"

	# --hash-style=both keeps the SysV DT_HASH table: Android 5.x
	# linkers reject executables that only have DT_GNU_HASH.
	local flags=($opt -std=gnu23 -Wall -Wextra -Werror
		-Wdeprecated-declarations
		-fno-strict-aliasing -fno-omit-frame-pointer -flto
		-Wl,--hash-style=both
		-Wl,-z,max-page-size=16384 -Wl,--build-id=none -Wl,-s)
	if [ "$static" = "1" ]; then
		flags+=(-static)
		# Keep the static CI engine away from the conventional 0x400000
		# guest ET_EXEC address so the in-process loader can map static
		# guest binaries in the same address space.
		case "$abi" in
		arm64-v8a|armeabi-v7a|x86_64)
			flags+=(-Wl,--image-base=0x20000000)
			;;
		esac
	fi
	"$cc" "${flags[@]}" -o "$target" "${sources[@]}"

	# Verify the ELF shape for the selected mode.
	local hdr segs type
	if ! hdr=$("$readelf" -h "$target"); then
		echo "xyzroot: cannot read ELF header of $target" >&2
		exit 1
	fi
	type=$(printf '%s\n' "$hdr" | awk '/Type:/ {print $2}')
	if ! segs=$("$readelf" -l "$target"); then
		echo "xyzroot: cannot read ELF program headers of $target" >&2
		exit 1
	fi
	if [ "$static" = "1" ]; then
		case "$segs" in
		*INTERP*)
			echo "xyzroot: $target is not a static ET_EXEC (type=$type)" >&2
			exit 1
			;;
		esac
		if [ "$type" != "EXEC" ]; then
			echo "xyzroot: $target is not a static ET_EXEC (type=$type)" >&2
			exit 1
		fi
	else
		local interp
		interp=$(printf '%s\n' "$segs" | grep 'Requesting program interpreter' || true)
		if [ -z "$interp" ]; then
			echo "xyzroot: $target is missing PT_INTERP (not a dynamic Android executable)" >&2
			exit 1
		fi
		case "$interp" in
		*"/system/bin/linker"*)
			;;
		*)
			echo "xyzroot: $target has unexpected interpreter: $interp" >&2
			exit 1
			;;
		esac
	fi
	chmod 755 "$target"

	if [ "${XYZROOT_LEGACY_NAME:-0}" = "1" ]; then
		cp "$target" "$out/$abi/libtawcroot.so"
	fi
}

echo "xyzroot: building Android API $api"
build_abi arm64-v8a aarch64-linux-android
build_abi armeabi-v7a armv7a-linux-androideabi
build_abi x86 i686-linux-android
build_abi x86_64 x86_64-linux-android
echo "xyzroot: done"
