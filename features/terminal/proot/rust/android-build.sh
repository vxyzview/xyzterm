#!/usr/bin/env bash
# Builds the Rust proot front door and its loaders for the ABIs the app
# ships, into a jniLibs tree:
#
#   <out>/arm64-v8a/libproot.so    the front door, 64-bit
#   <out>/arm64-v8a/libloader.so   the loader, 64-bit
#   <out>/arm64-v8a/libloader32.so the 32-bit loader (for 32-bit guests)
#   <out>/armeabi-v7a/libproot.so  the front door, 32-bit
#   <out>/armeabi-v7a/libloader.so the loader, 32-bit
#
# Usage: android-build.sh <NDK dir> <output dir> [api level, default 26]
#
# Needs the Rust targets for Android:
#   rustup target add aarch64-linux-android armv7-linux-androideabi
set -euo pipefail

ndk=$(cd "${1:?the NDK directory}" && pwd)
out=${2:?the output directory}
api=${3:-26}
here=$(cd "$(dirname "$0")" && pwd)
# The repository root, remapped out of the binaries (features/terminal/proot/rust).
repo=$(cd "$here/../../../.." && pwd)
toolchain="$ndk/toolchains/llvm/prebuilt/linux-x86_64/bin"

# cargo's per-target environment variable, from a Rust target triple.
env_target() {
	echo "$1" | tr 'a-z-' 'A-Z_'
}

# build <crate dir> <target> <clang prefix> [extra cargo args...]
build() {
	local dir=$1 target=$2 clang_prefix=$3
	shift 3
	local env_name
	env_name=$(env_target "$target")
	(
		cd "$dir"
		# Reproducible binaries: the build directory is not part of them.
		env \
			"RUSTFLAGS=${RUSTFLAGS:-} --remap-path-prefix=$repo=." \
			"CARGO_INCREMENTAL=0" \
			"CARGO_TARGET_${env_name}_LINKER=$toolchain/${clang_prefix}${api}-clang" \
			"CC_${target//-/_}=$toolchain/${clang_prefix}${api}-clang" \
			"AR_${target//-/_}=$toolchain/llvm-ar" \
			cargo build --release --locked --target "$target" "$@"
	)
}

# One Android ABI: the front door and its loader.
# install <abi> <target> <clang prefix>
install() {
	local abi=$1 target=$2 clang_prefix=$3
	build "$here/app" "$target" "$clang_prefix" --bin proot
	build "$here/loader-rs" "$target" "$clang_prefix"
	mkdir -p "$out/$abi"
	cp "$here/app/target/$target/release/proot" "$out/$abi/libproot.so"
	cp "$here/loader-rs/target/$target/release/loader-rs" "$out/$abi/libloader.so"
}

install arm64-v8a aarch64-linux-android aarch64-linux-android
install armeabi-v7a armv7-linux-androideabi armv7a-linux-androideabi

# A 64-bit proot also runs 32-bit guests, with a 32-bit loader.
build "$here/loader-rs" armv7-linux-androideabi armv7a-linux-androideabi
cp "$here/loader-rs/target/armv7-linux-androideabi/release/loader-rs" \
	"$out/arm64-v8a/libloader32.so"
