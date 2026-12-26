# Changelog

All notable changes to xyzterm are recorded here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the project
adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

The version lineage starts at 1.0.0 for this fresh release. Pre-1.0.0 builds
used repeated versionCodes, so uninstall those before installing. Updates from
1.0.0 onward install in place.

## [1.1.3] - 2026-12-26

### Fixed

- Fixed `IllegalFormatConversionException: d != [Ljava.lang.Object;` when a terminal session ended with a non-zero exit code or a signal.
`Res.fillPlaceholders` now spreads its vararg array into `String.format`, so the session-ended message and every other `getFilledString` caller format correctly.
- Added unit tests for exit codes, signals and multiple placeholders in `FillPlaceholdersTest`.
- Version bumped to `1.1.3` with `BASE_VERSION_CODE = 5` (arm64 versionCode 6).

### Verified

- Android lint: no errors or warnings.
- JVM unit tests: 169 tests, 0 failures.
- Compose screenshot/UI tests: 21 tests, 0 failures.

## [1.1.2] - 2026-12-26

Withdrawn: session-exit formatting crash fixed in 1.1.3.

### Fixed

- Removed the deprecated `Settings.System.HAPTIC_FEEDBACK_ENABLED` lookup from
  the virtual-keys view.
`View.performHapticFeedback` now lets the platform apply the user's
  touch-feedback preference, which also clears the Java compiler deprecation
  note for `VirtualKeysView`.
- Version bumped to `1.1.2` with `BASE_VERSION_CODE = 4` (arm64 versionCode 5).

### Verified

- Android lint: no errors or warnings.
- JVM unit tests: 166 tests, 0 failures.
- Compose screenshot/UI tests: 21 tests, 0 failures.

## [1.1.1] - 2026-12-26

Hotfix for the 1.1.0 platform theme change.

### Fixed

- Reverted the Android XML theme parent from `Theme.Material3Expressive.*` to
  `Theme.Material3.*`.
  On Android 13, creating the platform `Button` views used by the extra-keys row
  could fail with `Failed to resolve attribute` under the Expressive XML theme.
  The Compose UI still uses `MaterialExpressiveTheme`, `MotionScheme.expressive()`,
  expressive shapes and emphasized typography.
- Reduced the adaptive launcher glyph and matching store icon to stay inside the icon safe zone.
- Kept the supplied top and bottom README banners as static WebP images.
- Redesigned the README with a Material 3 Expressive design-language section, onboarding flow overview, architecture diagram and tighter feature tables.

### Verified

- Android lint: no errors or warnings.
- JVM unit tests: 166 tests, 0 failures.
- Compose screenshot/UI tests: 21 tests, 0 failures.

## [1.1.0] - 2026-12-26

Completes the five-screen onboarding flow and carries the same Material 3
Expressive language through the rest of the app.

### Added

- **Material 3 Expressive onboarding**: Terms → Permissions → Installing →
  Success, with scroll-to-end acceptance, optional file-access and notification
  cards, wavy terminal and check artwork, a wavy progress bar, flexible pill
  buttons and a full-width Open terminal action.
- **Shared onboarding design system** in `OnboardingComponents.kt`: fixed warm
  dark palette, 40/34/44sp display type, three-step pill progress, organic wavy
  blobs, Material 3 glyphs, chips and a progress bar with an end dot.
- **App-wide Material 3 Expressive styling**: 8/12/16/24/32dp shape scale,
  emphasized typography variants, MaterialShapes cookie icon tiles, flexible
  `LargeFlexibleTopAppBar` / `MediumFlexibleTopAppBar`, press-scale feedback
  on preference rows, and theme-aware system bar icon contrast.
- **Screenshot and interaction coverage**: onboarding terms, permissions,
  installing and success goldens; settings-hub phone and expanded goldens; an
  empty-state golden; and Compose tests for the terms scroll gate, optional
  permissions and Open terminal action.
- **Brand update**: new xyzterm app icon (adaptive, monochrome and store icon)
  and README top/bottom banners matching the onboarding palette.

### Changed

- The default `M3Y OmColor` dark scheme now matches onboarding: `#121110`
  background, `#23201D` cards, `#D4AB88` accent and `#1E4D52` teal.
- The platform theme now inherits `Theme.Material3Expressive.Light/Dark.NoActionBar`;
  the typing scale uses Material 3 Expressive emphasis instead of justified text.
- Version bumped to `1.1.0` with `BASE_VERSION_CODE = 2` (arm64 versionCode 3).
- Package metadata reads use the API 33 `PackageInfoFlags` overloads, the
  quick-settings tile uses `TileServiceCompat`, and primary storage uses
  `StorageManager` on Android 11+. Legacy overloads are isolated to private
  Android 10 / pre-Android 13 fallbacks.
- Removed stale deprecation/ktlint suppressions, the unused `ZipFileObject`,
  duplicate drawables, empty local folders and the unused `SetupSecondaryAction`.

### Fixed

- The onboarding Success screen is shown once after the first rootfs install;
  returning users now go straight to the terminal (persisted `shown_success`).
- Disabled preference rows no longer animate on press.
- Setup previews now use the fixed dark app theme.
- Command-palette and setup icons resolve from the intended `core/resources`
  drawables.
- Remaining compiler and Android lint warnings were cleaned; the build still
  enforces `allWarningsAsErrors` and lint `warningsAsErrors`.

### Verified

- Android lint: no errors or warnings.
- JVM unit tests: 166 tests, 0 failures.
- Compose screenshot/UI tests: 21 tests, 0 failures.
- Baseline Profile generation and connected arm64 debug smoke test.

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
[1.1.0]: https://github.com/vxyzview/xyzterm/releases/tag/v1.1.0
[1.1.1]: https://github.com/vxyzview/xyzterm/releases/tag/v1.1.1
[1.1.2]: https://github.com/vxyzview/xyzterm/releases/tag/v1.1.2
[1.1.3]: https://github.com/vxyzview/xyzterm/releases/tag/v1.1.3
