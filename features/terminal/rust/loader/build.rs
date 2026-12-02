//! Link the loader as the C build does: freestanding, static, pinned at
//! LOADER_ADDRESS so PRoot can jump to a fixed entry point.

use std::env;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");

    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os != "android" {
        return;
    }

    let arch = env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default();
    let loader_address = match arch.as_str() {
        "aarch64" => "0x5400000000",
        "arm" => "0x20000000",
        "x86_64" => "0x600000000000",
        "x86" => "0xa0000000",
        other => panic!("unsupported loader architecture: {other}"),
    };

    // Equivalent of the CMake loader flags:
    //   -static -nostdlib -Ttext=<LOADER_ADDRESS>,--rosegment,-z,noexecstack
    println!("cargo:rustc-link-arg=-nostdlib");
    println!("cargo:rustc-link-arg=-nostartfiles");
    println!("cargo:rustc-link-arg=-static");
    println!("cargo:rustc-link-arg=-no-pie");
    println!("cargo:rustc-link-arg=-Wl,--build-id=none");
    println!("cargo:rustc-link-arg=-Wl,-z,noexecstack,--rosegment");
    println!("cargo:rustc-link-arg=-Wl,-Ttext={loader_address}");
}
