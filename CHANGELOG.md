# Changelog

All notable changes to xyzterm are recorded here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the project
adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

The versioning was restarted at 1.0.0: this file starts there. Earlier builds
existed under the same numbers on another line, so an install over an old
build needs an uninstall first (the APK's `versionCode` repeats it).

## [Unreleased]

## [1.0.0] - 2026-12-18

The release that ships the Rust proot engine.

### Changed

- **proot is Rust now.** The whole native stack that sandboxes Debian is a
  Rust rewrite of proot: the front door, the freestanding loader, the path
  engine and bindings, the syscall enter/exit and chain stages, the
  seccomp/SIGSYS handler, the ptrace/wait emulation, the 32-on-64 ABI
  plumbing, and every extension - fake ids, hidden files, symlink size, port
  switch, kernel compatibility, hard links, SysV IPC, ashmem, netlink. The
  original C sources are gone from the tree.
- The native libraries are cross-built with cargo for both shipped ABIs
  (`arm64-v8a`, `armeabi-v7a`) as part of the Gradle build.

### Verified

- Every Rust crate: its test suite, `cargo fmt` and `clippy -D warnings`.
- The CLI replays 24 recorded invocations byte for byte, answered entirely
  by the Rust (no fallback), and 823 cases recorded from the original C are
  replayed against the ported units.
- The APK builds for both ABIs and is reproducible.

[Unreleased]: https://github.com/vxyzview/xyzterm/compare/v1.0.0...HEAD
[1.0.0]: https://github.com/vxyzview/xyzterm/releases/tag/v1.0.0
