# xyzroot (vendored engine)

xyzroot is the rootless Linux userland engine from
[vxyzview/xyzroot](https://github.com/vxyzview/xyzroot): a C23 sandbox that
uses seccomp `RET_TRAP` plus an in-process `SIGSYS` handler (systrap) with no
`ptrace` on the default path.

## Upstream provenance

- Repository: https://github.com/vxyzview/xyzroot
- Commit: `42544751af535ed1438035270724f1c2de5943e7`
- License: Apache-2.0 OR MIT OR GPL-3.0-or-later (see `LICENSE`,
  `LICENSE-APACHE`, `LICENSE-MIT` and `LICENSE-GPL-3.0` under `xyzroot/`)

The production sources (`src/`), build description (`Makefile`,
`android-build.sh`) and license texts are vendored under `engine/xyzroot/`;
the upstream tests are not part of this repository. The upstream build expects
`src/` next to its `Makefile`, which is why the sources live in
`engine/xyzroot/`.

## Shipped ABI

Upstream xyzroot supports `arm64-v8a`, `armeabi-v7a`, `x86` and `x86_64`
(Android API 26 minimum). The app ships only `arm64-v8a`, so
`engine/android-build.sh` builds the upstream tree and stages only
`arm64-v8a/libxyzroot.so`. The Android binary is a dynamic executable linked
against the device's bionic, not a static executable.

## Build

The Gradle task in `features/terminal/xyzroot/build.gradle.kts` calls
`engine/android-build.sh <NDK dir> <jniLibs dir>`; the result is
`<jniLibs dir>/arm64-v8a/libxyzroot.so`. The binary is named `libxyzroot.so`
so Android's package extractor ships it with the APK; the app execs it directly
(see `features/terminal/src/main/java/com/xyzterm/exec`).
