#!/usr/bin/env bash
# Build the PRoot and loader binaries for every Android ABI with Cargo.
set -euo pipefail

out=${1:?output directory}
ndk=${2:?Android NDK directory}
api=${3:-26}
root=$(cd "$(dirname "$0")" && pwd)
bindir="$ndk/toolchains/llvm/prebuilt/linux-x86_64/bin"
crate=${4:-proot}
export RUSTFLAGS="${RUSTFLAGS:-} --remap-path-prefix=$root=. -C debuginfo=0 -C link-arg=-Wno-unused-command-line-argument"

build_abi() {
    abi=$1
    triple=$2
    clang_prefix=$3
    clang="$bindir/${clang_prefix}${api}-clang"
    upper=$(printf '%s' "$triple" | tr 'a-z-' 'A-Z_')
    mkdir -p "$out/$abi"
    if [ "$crate" = proot ]; then
        env "CARGO_TARGET_${upper}_LINKER=$clang" \
            cargo build --release --manifest-path "$root/Cargo.toml" --target "$triple" -p proot
        cp "$root/target/$triple/release/proot" "$out/$abi/libproot.so"
        env "CARGO_TARGET_${upper}_LINKER=$clang" \
            cargo build --release --manifest-path "$root/Cargo.toml" --target "$triple" -p loader
        if [ "$abi" = arm64-v8a ]; then
            cp "$root/target/$triple/release/loader" "$out/$abi/libloader.so"
        elif [ "$abi" = armeabi-v7a ]; then
            cp "$root/target/$triple/release/loader" "$out/$abi/libloader.so"
        elif [ "$abi" = x86_64 ]; then
            cp "$root/target/$triple/release/loader" "$out/$abi/libloader.so"
        else
            cp "$root/target/$triple/release/loader" "$out/$abi/libloader.so"
        fi
    else
        env "CARGO_TARGET_${upper}_LINKER=$clang" \
            cargo build --release --manifest-path "$root/Cargo.toml" --target "$triple" -p link2symlink
        cp "$root/target/$triple/release/liblink2symlink.so" "$out/$abi/liblink2symlink.so"
    fi
}

build_abi arm64-v8a aarch64-linux-android aarch64-linux-android
build_abi armeabi-v7a armv7-linux-androideabi armv7a-linux-androideabi
build_abi x86 i686-linux-android i686-linux-android
build_abi x86_64 x86_64-linux-android x86_64-linux-android

if [ "$crate" = proot ]; then
    # 32-bit loader, as the CMake build produced for 64-bit ABIs.
    env CARGO_TARGET_ARMV7_LINUX_ANDROIDEABI_LINKER="$bindir/armv7a-linux-androideabi${api}-clang" \
        cargo build --release --manifest-path "$root/Cargo.toml" \
        --target armv7-linux-androideabi -p loader
    cp "$root/target/armv7-linux-androideabi/release/loader" "$out/arm64-v8a/libloader32.so"
    env CARGO_TARGET_I686_LINUX_ANDROID_LINKER="$bindir/i686-linux-android${api}-clang" \
        cargo build --release --manifest-path "$root/Cargo.toml" \
        --target i686-linux-android -p loader
    cp "$root/target/i686-linux-android/release/loader" "$out/x86_64/libloader32.so"
fi
