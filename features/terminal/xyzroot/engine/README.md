# xyzroot (vendored engine)

xyzroot is the rootless Linux userland engine from
[vxyzview/xyzroot](https://github.com/vxyzview/xyzroot): a C23 sandbox that
uses seccomp `RET_TRAP` plus an in-process `SIGSYS` handler (systrap) with no
`ptrace` on the default path.

## Upstream provenance

- Repository: https://github.com/vxyzview/xyzroot
- Commit: `88c4f8f725dd284dc64d37a0b724d628ca0fe137`
- License: Apache-2.0 OR MIT OR GPL-3.0-or-later (see `LICENSE`,
  `LICENSE-APACHE`, `LICENSE-MIT` and `LICENSE-GPL-3.0` under `xyzroot/`)

The production sources (`src/`), build description (`Makefile`,
`android-build.sh`) and license texts are vendored under `engine/xyzroot/`;
the upstream tests are not part of this repository. The upstream build expects
`src/` next to its `Makefile`, which is why the sources live in
`engine/xyzroot/`.

## Android integration notes

The upstream commit above includes these safeguards for running inside an Android
app, whose process already runs under the platform's seccomp filter that traps
disallowed syscalls with `SECCOMP_RET_TRAP`:

- `setup_systrap_handler()` unblocks `SIGSYS` in case it was inherited blocked.
- `rt_sigaction()` cannot replace the engine's `SIGSYS` handler, and `SIGSYS` is
  stripped from the signal mask of other guest signal handlers.
- `rt_sigprocmask()` cannot block `SIGSYS`; its guest-visible blocked state is
  shadowed and reported back on query, and non-`SIGSYS` mask changes are applied
  to the saved signal context so they survive `rt_sigreturn`.
- Direct guest-memory copies chain over the runtime-installed `SIGSEGV`/`SIGBUS`
  handler (such as Android's debuggerd handler) instead of being disabled, and
  restore that handler for faults outside the engine's guarded copies.
- `link()`/`linkat()` falls back to a copy when Android's SELinux policy denies
  hard links for untrusted apps (`neverallow untrusted_app file_type:file link`).
  This keeps dpkg's atomic `status-old` backup and other link-based package
  operations working.
- `CLONE_VFORK` clones are converted to fork-like clones without `CLONE_VM` and
  with a null child stack. Keeping the guest's `child_stack` resumed the
  `SIGSYS` handler on the guest stack and corrupted its frame before
  `rt_sigreturn`, which killed `dash` child commands (such as package
  maintainer scripts) with `SIGBUS`.
- In-process exec closes every descriptor marked `FD_CLOEXEC`, matching
  `execve()`. Without this, `IPC::Open3`'s exec-status pipe stayed open and
  debconf's frontend blocked forever waiting for EOF.
- The engine's `SIGSYS` handler no longer runs with `SA_ONSTACK` and no longer
  owns the process alternate signal stack. Guest programs such as `grep`
  install a small alternate stack with `sigaltstack()`; the engine handler's
  path resolution needs more than that (about 100 KiB in the host test), so it
  overflowed into the guest's code mapping and raised `SIGSEGV`. The handler now
  runs on the guest's normal stack, leaves the guest alternate stack untouched,
  and disables the alternate stack on in-process exec like `execve()`.
- Path-cache generations are shared across engine processes through
  `$XYZROOT_CACHE_DIR/xyzroot.cache.gen`, so a guest mutation in one terminal
  tab invalidates the caches of the others. `SandboxEnv` passes the app's
  private cache directory so that file stays outside the guest tree.

## Shipped ABI

Upstream xyzroot supports `arm64-v8a` and `x86_64` (Android API 26 minimum).
The app ships `arm64-v8a` only, so `engine/android-build.sh` builds the
upstream tree and stages only `arm64-v8a`. The Android binary is a dynamic
executable linked against the device's bionic, not a static executable.

## Build

The Gradle task in `features/terminal/xyzroot/build.gradle.kts` calls
`engine/android-build.sh <NDK dir> <jniLibs dir>`; the results are
`<jniLibs dir>/arm64-v8a/libxyzroot.so`. The binary is named `libxyzroot.so`
so Android's package extractor ships it with the APK; the app execs it directly
(see `features/terminal/src/main/java/com/xyzterm/exec`).
