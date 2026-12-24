# Changelog

All notable changes to xyzterm are recorded here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the project
adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

The versioning was restarted at 1.0.0: this file starts there. Earlier builds
existed under the same numbers on another line, so an install over an old
build needs an uninstall first (the APK's `versionCode` repeats it).

## [Unreleased]

### Changed

- **Engine: tawcroot** - the sandbox engine is now
  [tawcroot](https://github.com/wmww/tawc) (vendored under
  `features/terminal/tawcroot/engine`), a freestanding C implementation using seccomp
  `RET_TRAP` and an in-process `SIGSYS` handler instead of the Rust proot port.
- **arm64 only, Android 10+** - tawcroot has no 32-bit ARM port and upstream requires
  Android 10, so the `armeabi-v7a` flavor is removed and `minSdk` is 29.
- Terminal backups now include tawcroot's hardlink store (`tawcroot/`); restoring a
  backup restores it too, and uninstall/reset clears it.
- Removed the proot-only SECCOMP setting and file-based binds. Custom bind sources must be
  directories, and `/dev/shm` is emulated by tawcroot over memfds.

## [1.0.2] - 2026-12-20

Performance release: the shell answers faster and the first-run setup stops hiding its work.

### Changed

- **Faster prompt** - the default prompt is drawn by bash itself instead of running the starship
  binary on every command. Starship still starts when you bring your own config
  (`$STARSHIP_CONFIG` or `~/.config/starship.toml`).
- **Faster first-run setup** - the one-time Debian setup fixes maintainer-script permissions with
  one batched `chmod` instead of hundreds of execs, and streams dpkg's "Setting up ..." progress
  instead of staying silent for a minute.
- Session start reads `/etc/timezone` with a bash builtin instead of forking `cat`.
- **Rust proot** - LTO release builds, O(1) syscall dispatch and a lazy scrollback search.

### Fixed

- Terminal: the device timezone is followed without prompting, the base users are seeded before
  the guest runs, the shell scripts (`init` included) survive updates, the guest gets a Debian
  `PATH` and its own `TMPDIR`, the session starts in `$HOME` when no directory is requested, and
  external-storage bind mount points are created.
- The Amber theme no longer crashes the terminal when applied; ongoing notifications recolor with
  the theme; a crash persists its full stack trace to `crash.log`.
- **Rust proot**: audit findings across the syscall path, the live loop, the exit stage,
  port-switch, sysvipc, auxv, netlink-msg and statx; canonicalized binding hosts; 39-bit-safe
  ARM64 PIC addresses; the loader now reports why it exits instead of dying silently.

## [1.0.1] - 2026-12-19

Maintenance release: the fixes from a whole-repo audit, a new theme and a quieter setup flow.

### Added

- **Amber theme** - a black terminal theme with warm red-amber accents.
- The first-run/setup flow is redesigned in a minimalist Material 3 Expressive style: the translucent
  ambient backdrop is gone, the step pills are one thin progress track, and the install screen is calmer.

### Fixed

- **Backup/restore** - archives are validated before extraction (unsafe member names, writes through
  links, hard links); an unrelated tar can no longer replace the rootfs; tree deletion never follows
  symlinks; backups and restores are mutually exclusive; both refuse while shells are running, checked
  on the foreground service instead of the activity.
- Restoring a settings file with no known keys no longer wipes every setting.
- Opening an SSH profile while the terminal is already running opens the session instead of dropping
  it (and no longer runs it later by accident).
- Picking a file named `document*` no longer resolves to a different path.
- The home-directory SAF provider is off unless enabled, cannot be queried before the app is ready,
  and refuses documents once the setting is off.
- Multi-line paste asks for confirmation on every paste path; extra-key auto-repeat no longer touches
  the UI from a background thread; snippet expansions with shell syntax do not auto-run; the log screen
  keeps only a bounded tail.
- **Rust proot**: seccomp stop ordering, the SIGSYS rewrite switch, register-buffer bounds, netlink
  route relay, statx fd emulation, non-UTF-8 path joins and Thumb trap rewinds.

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

[Unreleased]: https://github.com/vxyzview/xyzterm/compare/v1.0.2...HEAD
[1.0.2]: https://github.com/vxyzview/xyzterm/releases/tag/v1.0.2
[1.0.1]: https://github.com/vxyzview/xyzterm/releases/tag/v1.0.1
[1.0.0]: https://github.com/vxyzview/xyzterm/releases/tag/v1.0.0
