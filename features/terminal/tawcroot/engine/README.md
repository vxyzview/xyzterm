# tawcroot (vendored engine)

tawcroot is the rootless chroot engine from
[wmww/tawc](https://github.com/wmww/tawc): a freestanding C implementation
that uses seccomp `RET_TRAP` plus an in-process `SIGSYS` handler (the
"systrap" technique) instead of `ptrace`.

## Upstream provenance

- Repository: https://github.com/wmww/tawc
- Path: `tawcroot/`
- Commit: `dbbb0028b95c229b61c32f65f5d3138e68b210e1`
- License: MIT (`LICENSE.MIT` in this directory)

Only the production sources (`src/`, `include/`) and the build description
(`Makefile`) are vendored; the upstream test suite and `deps/` are not part
of this repository. `Makefile` is unmodified upstream and its `tests`,
`fixtures` and `tawcroot-testhost` targets need those missing pieces; only
the `tawcroot` target is used (via `android-build.sh`). It expects `tawcroot/`
under the repository root, which is why the sources live in `engine/tawcroot/`.

## Shipped ABI

`android-build.sh` builds only `aarch64` (`arm64-v8a`): tawcroot has no
32-bit ARM implementation. The upstream Makefile targets Android API 29
(Android 10), matching the app's `minSdk`.

## Build

The Gradle task in `features/terminal/tawcroot/build.gradle.kts` calls
`android-build.sh <NDK dir> <jniLibs dir>`; the result is
`<jniLibs dir>/arm64-v8a/libtawcroot.so`. The binary is a static non-PIE
`ET_EXEC` with a fixed image base (0x2000000000 on aarch64).
