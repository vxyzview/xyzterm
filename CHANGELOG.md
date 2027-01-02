# Changelog

All notable changes to xyzterm are recorded here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the project
adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

The version lineage starts at 1.0.0 for this fresh release. Uninstall any older
xyzterm build (including the previous 1.1.x builds) before installing; this
fresh lineage starts at versionCode 2. Updates from 1.0.0 onward install in
place.

## [Unreleased]

### Added

- Added a byte-unixbench GitHub Actions workflow comparing xyzterm's xyzroot
  runtime against Termux (native), ReTerminal (proot), and TAWC (tawcroot),
  and documented the measured results in the README.
- Added a canvas fullscreen mode to the terminal for portrait and landscape. It
  hides the top bar, session tabs, snippets, extra keys, and system bars so the
  terminal fills the display; reveal the hidden interface by tapping or
  pulling down the top handle, or press Back. The state survives rotation.

### Changed

- Hardened the vendored xyzroot's `SIGSYS` handling for Android's outer seccomp
  filter: unblock `SIGSYS` at startup, keep the guest from replacing the
  engine's `SIGSYS` handler, and strip `SIGSYS` from guest signal masks and
  handler masks.
- Added a copy-based fallback for `link()`/`linkat()` in xyzroot when Android's
  SELinux policy denies hard links for untrusted apps, fixing dpkg's
  `status-old` backup failure during first-time Debian setup.
- Fixed xyzroot's in-process `vfork` emulation: when `CLONE_VM|CLONE_VFORK` is
  converted to a fork-like clone, the child now continues the `SIGSYS` handler
  on its COW copy of the engine stack instead of the guest stack. This fixes
  `Bus error` exits from `dash` child commands such as
  `debian-archive-keyring`'s `dpkg-maintscript-helper` during Debian setup.
- In-process exec now closes all `FD_CLOEXEC` descriptors before jumping to the
  new image, matching `execve()`. This fixes the first-time setup hang at
  `Setting up debconf`, where Perl's `IPC::Open3` waited forever for its
  close-on-exec status pipe to close.
- The vendored xyzroot `SIGSYS` handler no longer uses `SA_ONSTACK` or replaces
  the guest alternate signal stack. Programs such as `grep` install a small
  `sigaltstack()` and could overflow the engine handler's stack, causing
  spurious `Segmentation fault` exits during Debian setup.
- Updated the vendored xyzroot engine to commit `6190ed5`, which includes the
  upstreamed Android integration fixes, logical `st_nlink` tracking for the
  SELinux hard-link copy fallback, direct guest-memory copies on Android,
  faster readlink path handling, path-cache retention across failed mutations,
  and preserving guest `rt_sigprocmask()` changes across `rt_sigreturn` (fixing
  bash job control and `SIGTTIN`/`SIGTTOU` stops).
- Added per-ABI APKs for `armeabi-v7a` (`arm`) and `x86` alongside `arm64-v8a`
  (`arm64`), each with its matching Debian rootfs and `libtermux.so` /
  `libxyzroot.so`; the update checker and release workflows now handle all
  three ABIs.
- Updated Roborazzi to 1.85.0 so Android lint's `NewerVersionAvailable` check is clean.
- Replaced the vendored tawcroot engine with [xyzroot](https://github.com/vxyzview/xyzroot),
  vendored under `features/terminal/xyzroot/engine/xyzroot`. The app now executes
  `libxyzroot.so` (passed through `XYZROOT`), and the module, Gradle task, CI
  workflow and diagnostics use the xyzroot name.
- Removed the tawcroot hardlink-store handling from rootfs installation, backups
  and uninstall: xyzroot uses real kernel hardlinks.

### Performance

- Reduced terminal memory and CPU use: the default scrollback is now 2000 rows
  (was 5000), the bundled default fonts actually preload off the main thread,
  and the parsed font cache is a 4-entry LRU keyed by path and asset/file
  source. The live log viewer hoists its tag regex, scans lines without
  splitting the whole string, caps its tail at 200 KB and batches updates at
  250 ms; the developer memory readout polls at 1 Hz and only updates when the
  values change.
- Stopped retaining finished shells: the static visible-session reference is
  cleared when a shell finishes or the activity is destroyed, and an in-flight
  CWD poll can no longer reinsert a finished `TerminalSession` into the
  process-wide live-state map. Scrollback search now copies the transcript once
  when opened and scans it with a cancellation checkpoint per line.
- Reduced terminal health check cost from six xyzroot starts to three by
  sharing one sandbox probe between the xyzroot and Linux checks and combining
  the `/tmp` touch/remove into one guest shell.
- Reduced APK and device storage: rootfs man pages are pruned except those
  registered by maintainer scripts (about 3.3 MiB off every APK),
  `setup-vanilla` cleans apt archives/lists and disables the pip cache, update
  downloads are written atomically through a `.part` file and failed,
  mismatched or abandoned update APKs and leftover backup rollback trees are
  deleted.

### Fixed

- The bundled rootfs now points apt at the official `deb.debian.org` suites for
  the Debian release codename (`main`, `-updates`, `-backports` and
  `-security` with `main contrib non-free non-free-firmware`) instead of
  debootstrap's dated `snapshot.debian.org` entry with a single `stable`
  suite. This fixes `apt upgrade` finding nothing and
  `apt install -t trixie-backports ...` failing with "The value
  'trixie-backports' is invalid for APT::Default-Release as such a release is
  not available in the sources". Existing terminals installed from an older
  rootfs are migrated on the next sandbox start when their `sources.list`
  still holds the stock snapshot line; customized sources are left untouched.

## [1.0.0] - 2026-12-28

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
  shapes, the M3Y OmColor default theme, light/dark/AMOLED modes, dynamic
  color, theme preview swatches, RTL support with an LTR terminal grid, and
  state-based Compose text fields.
- **Material 3 Expressive redesign**: dynamic settings hub, expressive
  buttons with press shape morphing, cookie icon tiles, refreshed onboarding,
  gear settings entry, exact design app icon, and terminal canvas colors that
  follow the active theme.
- **Quick Settings tile**: opens the terminal, reports the number of running
  sessions, shows "Open terminal" when none are running, and creates/attaches
  a session on a cold start.
- **Sessions**: lazy non-active session restore (the active shell starts
  first, others on demand), opt-in "Restore all sessions on launch", named
  sessions, a drawer with pinned footer actions, command snippets, extra keys
  and scrollback search.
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
- Reset the version lineage to `versionName = "1.0.0"` with
  `BASE_VERSION_CODE = 1` (`arm64` versionCode 2).
- Removed unused files, components, resources, strings, icons, drawables,
  dependencies and duplicated helper code; shared the remaining preference,
  brand-header and add-action components.
- Replaced the deprecated ktfmt Gradle plugin with in-repo `JavaExec` tasks
  using the same ktfmt formatter.
- SessionService caches the parsed saved-session map by its raw preference value,
  avoiding repeated JSON parsing when reading session cwd/restore state.
- Added unit coverage for canonical sandbox/home/local cwd mapping and Compose
  coverage for parent-rejected text input.

### Fixed

- Settings and all preference screens can scroll again: the fixed top bar no
  longer consumes vertical drags or lets rows scroll underneath it.
- The session drawer footer stays pinned to the bottom, and Close saved
  sessions / Delete session are shown only when they apply.
- Interactive terminal sessions always run inside the tawcroot Debian sandbox.
  Removed the persistent Failsafe mode that could silently switch new sessions
  to the Android host shell (`/data/data/.../local`) without Debian or apt.
- Terminal prompt now reads `xyz@term` instead of `xyz@localhost` (including the
  Appearance and Snippets previews).
- Launcher long-press shortcuts (Add session, Settings) now use filled dark
  shortcut icons with the tan prompt and a proper cog glyph instead of blank
  white circles; all shortcut colors are fixed brand colors, not theme attrs.
- Session cwd titles now resolve canonical `/data/data` / `/data/user/0` paths
  before mapping host bind paths back into guest paths.
- State-based text fields now pull back to the parent value when the parent
  rejects or normalizes input instead of desyncing.
- The new-session UI action enforces the 32-session limit, and Terminal clears
  its static activity reference in onDestroy.
- FileProvider now exposes only the update APK directory and terminal text share
  cache instead of all app files, cache and external storage.
- Quick Settings tile text and cold-start session attachment work from the
  tile.
- Snackbar no longer replays old messages on a new host, keeps its text during
  the exit animation, and does not render twice behind dialogs.
- Dialogs opened through the dialog host no longer paint an opaque rectangular
  background inside the transparent dialog window; only the rounded dialog card
  is shown.
- Text fields use the app font for non-monospace input; switches no longer
  share their interaction source with their row; sliders hit the real track
  and expose an accessibility progress action; preference rows no longer add
  a phantom trailing spacer.
- Settings search respects feature toggles and includes App Backup.
- All Android lint warnings and Kotlin compiler warnings are clean.
- Fixed backup/restore validation, SAF handling, paste confirmation,
  notification coloring, crash log persistence, RTL behavior and terminal
  startup paths.
- Added explicit `ACCESS_NETWORK_STATE` and `VIBRATE` declarations to the
  terminal module and the required document-picker query.

### Verified

- Android lint: no issues in the app, core and terminal modules.
- JVM unit tests: all passing.
- Compose screenshot/UI tests: 56 tests, 0 failures.
- Release APK build through GitHub Actions.
- Baseline Profile generation on an emulator.
- Reproducible build verification and tawcroot host/Android builds.

[1.0.0]: https://github.com/vxyzview/xyzterm/releases/tag/v1.0.0
