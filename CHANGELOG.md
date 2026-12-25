# Changelog

All notable changes to xyzterm are recorded here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the project
adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

The version lineage starts at 1.0.0 for this fresh release. Older builds used
repeated versionCodes, so uninstall any previous xyzterm before installing.

## [1.0.0] - 2026-12-25

First release of the tawcroot-based xyzterm lineage: a real Debian Linux
shell on Android with no root, no unlock and no telemetry.

### Added

- **Real Debian Linux on Android** through vendored
  [tawcroot](https://github.com/wmww/tawc): seccomp `RET_TRAP` plus an
  in-process `SIGSYS` handler (systrap), with no ptrace and no root. The
  Debian rootfs is bundled in the APK and installed on first launch.
- **tawcroot engine** under `features/terminal/tawcroot/engine`, built for
  `arm64-v8a`. ARM64 is the only supported ABI and Android 10 (`minSdk 29`)
  is the minimum version.
- **Material 3 Expressive UI**: expressive motion and typography, symmetric
  shapes, justified text, the M3Y OmColor default theme, theme preview
  swatches, RTL support with an LTR terminal grid, and state-based Compose
  text fields.
- **Sessions**: lazy non-active session restore (the active shell starts
  first, others on demand), opt-in "Restore all sessions on launch", named
  sessions, command snippets, extra keys and scrollback search.
- **Terminal commands as real commands**: New session (`Ctrl+Shift+T`),
  Search scrollback (`Ctrl+Shift+F`), Paste, Reset font size, Toggle extra
  keys, Manage backups and Settings. The command palette and hardware
  keybindings share one command list.
- **Backups**: full and light backups, scheduled auto-backup, SAF export,
  encryption, an explicit close-sessions flow for full backups while shells
  are running, last-backup time and mode in the UI, and tawcroot's hardlink
  store in backups.
- **Terminal health diagnostics** with Copy report and Retry actions.
- **Rootfs installer** that streams large entries directly from the bundled
  zip, verifies the manifest, seeds base users and creates guest bind mount
  points.
- **Baseline Profile** measured on an emulator by
  `.github/workflows/baseline-profile.yml` and committed for startup/scroll.
- **Quality CI**: Android lint, Roborazzi/Robolectric Compose screenshot
  tests, unit tests, release builds and reproducible builds.

### Changed

- Replaced the Rust proot port with tawcroot.
- Refreshed the toolchain to current stable versions: AGP 9.5, Kotlin 2.5,
  Compose BOM 2026.12, Material 3 1.5, JDK 25 and `compileSdk` 37.2.
- Release and PR rootfs builds are pinned to the Debian snapshot in
  `gradle/debian-snapshot.txt`.
- Removed unused resources, strings and the unused `commons-net` dependency.
- Reset the version lineage to `versionName = "1.0.0"` with
  `BASE_VERSION_CODE = 1` (`arm64` versionCode 2).

### Fixed

- All Android lint warnings and Kotlin compiler warnings.
- Replaced the deprecated ktfmt Gradle plugin with in-repo `JavaExec` tasks
  using the same ktfmt formatter.
- Fixed backup/restore validation, SAF handling, paste confirmation,
  notification coloring, crash log persistence, RTL behavior and terminal
  startup paths.
- Added explicit `ACCESS_NETWORK_STATE` and `VIBRATE` declarations to the
  terminal module and the required document-picker query.

### Verified

- Android CI: unit tests and release APK build.
- Android lint: no issues in the app, core and terminal modules.
- Roborazzi/Robolectric Compose screenshot tests.
- Baseline Profile generation on an emulator.
- Reproducible build verification and tawcroot host/Android builds.

[1.0.0]: https://github.com/vxyzview/xyzterm/releases/tag/v1.0.0
