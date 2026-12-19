//! Links the loader where proot expects it: the C build passes
//! `-Wl,-Ttext=${LOADER_ADDRESS},--rosegment,-z,noexecstack` with
//! `-static -nostdlib` (CMakeLists.txt, `build_loader`), the address coming
//! from `arch.h`.

fn main() {
    let arch = std::env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default();
    // arch.h's LOADER_ADDRESS per architecture.
    let address = match arch.as_str() {
        "x86_64" => "0x600000000000",
        "aarch64" => "0x5400000000",
        "arm" => "0x20000000",
        "x86" => "0xa0000000",
        other => panic!("no LOADER_ADDRESS for architecture `{other}`"),
    };
    println!("cargo:rustc-link-arg-bins=-nostdlib");
    println!("cargo:rustc-link-arg-bins=-static");
    // -static already yields a non-PIE EXEC, and rustc forces -pie for Android
    // targets, which clang ignores (and warns about) while linking statically.
    // Forward -no-pie to the linker for real and silence the unused -pie warning.
    println!("cargo:rustc-link-arg-bins=-Wl,-no-pie");
    println!("cargo:rustc-link-arg-bins=-Wno-unused-command-line-argument");
    println!("cargo:rustc-link-arg-bins=-Wl,-Ttext={address},--rosegment,-z,noexecstack");
    println!("cargo:rustc-link-arg-bins=-Wl,--build-id=none");
    println!("cargo:rerun-if-changed=build.rs");
}
