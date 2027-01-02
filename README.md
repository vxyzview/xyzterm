<img src="docs/assets/xyzterm-banner-top.webp" width="100%" alt="xyzterm - A real Debian Linux shell in your pocket" />

# xyzterm

A terminal-only Android app that runs a real **Debian Linux** userland through **[xyzroot](https://github.com/vxyzview/xyzroot)** — no root, no unlocked bootloader, no custom ROM.

[![Build](https://img.shields.io/github/actions/workflow/status/vxyzview/xyzterm/android.yml?branch=main&style=flat-square&label=build&labelColor=1A1816&color=D4AB88)](https://github.com/vxyzview/xyzterm/actions/workflows/android.yml)
[![Release](https://img.shields.io/github/v/release/vxyzview/xyzterm?style=flat-square&label=release&labelColor=1A1816&color=D4AB88)](https://github.com/vxyzview/xyzterm/releases/latest)
[![License](https://img.shields.io/github/license/vxyzview/xyzterm?style=flat-square&label=license&labelColor=1A1816&color=D4AB88)](LICENSE)
[![Android](https://img.shields.io/badge/android-10%2B-D4AB88?style=flat-square&labelColor=1A1816)](#install)
[![Architecture](https://img.shields.io/badge/arch-arm64--v8a-D4AB88?style=flat-square&labelColor=1A1816)](#install)

## Showcase

<a href="https://github.com/vxyzview/xyzterm/releases/download/v1.0.0/xyzterm-showcase.mp4" title="Watch the full xyzterm showcase video">
  <img src="docs/assets/xyzterm-showcase.gif" width="100%" alt="xyzterm showcase — a real Debian shell, sessions and Material You themes" />
</a>

[Watch the full showcase video](https://github.com/vxyzview/xyzterm/releases/download/v1.0.0/xyzterm-showcase.mp4)

## Overview

xyzterm is a pocket Linux shell: a full terminal emulator on top of a Debian rootfs bundled inside the arm64-v8a APK. The rootfs is installed on first launch without a network connection. There is no code editor, file manager, or extension marketplace.

| Layer | Implementation |
| --- | --- |
| App | Kotlin, Jetpack Compose, Material 3 |
| Terminal | Termux `terminal-view` and `terminal-emulator` |
| Sandbox | xyzroot (C23, seccomp `RET_TRAP` plus in-process `SIGSYS`) |
| Guest | Debian rootfs (`arm64`), bundled in the APK and installed on first launch |

## Features

- **Terminal:** Configurable font, font size, cursor style, scrollback buffer, and colors, with in-terminal scrollback search.
- **Sessions:** Named sessions in a drawer and tab strip. Sessions persist across restarts; only the active saved shell starts on launch, and the others start when selected.
- **Input:** Searchable command palette, customizable extra-keys row in Termux JSON format with live validation, hardware keyboard, mouse, and gamepad support, and safe clipboard paste for multi-line text and oversized scrollback.
- **Snippets:** One-tap commands with `$CWD`, `$CLIP`, and `$DATE` expanded at insertion time.
- **SSH:** Saved `user@host:port` profiles open a session running `ssh`.
- **Storage:** Custom host-folder binds inside Debian, plus optional SAF access to the home directory.
- **Backups:** Manual full or light `.tar.gz` backups, optional encryption, cross-device restore, auto-backup with interval and retention, and an optional SAF mirror. Light mode backs up the home directory and package list only.
- **Package management:** `apt-get update`, `apt-get upgrade`, and `dpkg-query -l` from settings with in-place output.
- **Appearance:** Light, dark, and auto modes, pure-black AMOLED, Material You dynamic color, and Material 3 Expressive shapes and motion.
- **Privacy:** No telemetry, no analytics, and no third-party crash reporting.

## Architecture

[xyzroot](https://github.com/vxyzview/xyzroot) is a userspace `chroot` built on seccomp `RET_TRAP` and an in-process `SIGSYS` handler instead of `ptrace`. It translates paths through bindings with guest-root semantics, fakes root identity where Android would refuse, provides a writable `/dev/shm`, emulates hardlinks when Android's SELinux policy denies `link()`/`linkat()`, and loads the guest ELF in-process.

The engine is vendored from [vxyzview/xyzroot](https://github.com/vxyzview/xyzroot) under `features/terminal/xyzroot/engine/xyzroot`.

```text
Compose UI (Material 3)
  └─ Termux terminal-view / terminal-emulator
       └─ xyzroot (C23, seccomp + SIGSYS)
            └─ Debian rootfs (arm64, bundled in the APK)
```

| Item | Value |
| --- | --- |
| Engine | `libxyzroot.so` — dynamically linked C23 Android executable built with the NDK clang |
| ABI | `arm64-v8a` |
| Platform | Android 10+ (`minSdk 29`) |
| Isolation | xyzroot is a userspace view, not a security boundary against code running under the same Android UID; Android's app sandbox still applies |
| Engine CI | The vendored engine builds for the host and for Android in [`.github/workflows/xyzroot.yml`](.github/workflows/xyzroot.yml) |

## Benchmarks

[byte-unixbench](https://github.com/kdlucas/byte-unixbench) 6.0.1 · Debian 13 (trixie) · 1 copy · 1 iteration · GitHub Actions `ubuntu-latest` (x86_64) · [run 53221253592](https://github.com/vxyzview/xyzterm/actions/runs/53221253592)

Each terminal is represented by the runtime it uses on stock Android, all running the same Debian 13 userland on the same runner: **Termux** natively (no syscall translation), **ReTerminal** through **proot**, **TAWC** through **tawcroot**, and **xyzterm** through **xyzroot**. Higher is better.

| Terminal | Runtime | UnixBench index | vs native |
| --- | --- | ---: | ---: |
| Termux | native | 2346.0 | 1.00× |
| **xyzterm** | xyzroot | **1662.1** | **0.71×** |
| TAWC | tawcroot | 1652.7 | 0.70× |
| ReTerminal | proot | 275.7 | 0.12× |

xyzterm reaches **0.71× native** and is **6.0× ReTerminal's proot score**, 0.6% ahead of TAWC overall: it scores much higher on System Call Overhead (1020.6 vs 264.4) and Execl Throughput (865.5 vs 501.7), and lower on Process Creation (129.9 vs 410.1).

<details>
<summary>Per-test index scores</summary>

| Test | Termux | ReTerminal | TAWC | xyzterm |
| --- | ---: | ---: | ---: | ---: |
| Dhrystone 2 using register variables | 5287.1 | 5194.6 | 5226.4 | 5133.1 |
| Double-Precision Whetstone | 1800.5 | 1807.2 | 1835.6 | 1835.7 |
| Execl Throughput | 1136.8 | 202.4 | 501.7 | 865.5 |
| File Copy 1024 bufsize 2000 maxblocks | 4284.5 | 120.4 | 4018.1 | 3877.0 |
| File Copy 256 bufsize 500 maxblocks | 2984.9 | 73.8 | 2758.4 | 2663.7 |
| File Copy 4096 bufsize 8000 maxblocks | 7723.0 | 340.3 | 7204.3 | 7411.8 |
| Pipe Throughput | 2252.3 | 40.0 | 2007.6 | 1965.8 |
| Pipe-based Context Switching | 538.5 | 100.6 | 517.8 | 506.8 |
| Process Creation | 628.2 | 402.8 | 410.1 | 129.9 |
| Shell Scripts (1 concurrent) | 3673.7 | 978.9 | 2165.7 | 1587.6 |
| Shell Scripts (8 concurrent) | 7591.6 | 1595.4 | 4429.1 | 3396.8 |
| System Call Overhead | 1223.8 | 13.3 | 264.4 | 1020.6 |

</details>

<sub>One sequential run per runtime with `-c 1 -i 1`; this measures runtime overhead, not terminal UI rendering. Absolute scores vary with the GitHub-hosted runner, so compare within the run. Raw logs and JSON are in the `unixbench-results` artifact of the linked run.</sub>

## Install

1. Download `xyzterm-<version>-arm64.apk` from [GitHub Releases](https://github.com/vxyzview/xyzterm/releases/latest).
2. Open xyzterm. The bundled Debian rootfs installs on first launch; no network is needed.
3. The shell is ready. `apt-get update` is optional.

Requirements: Android 10 or newer and `arm64-v8a`. If you have an older xyzterm build installed, uninstall it first: this fresh 1.0.0 release restarts the version lineage at `versionCode` 2.

First-run notes:

- Run `setup-vanilla` in the shell to install python3, pip, venv, Node.js, npm, ripgrep, fd, uv, ffmpeg, ImageMagick, git, gh, openssh-client, and build-essential. It needs network access.
- The drawer (`☰`) manages sessions; the gear icon opens terminal settings.
- Invalid extra-keys JSON is validated live; **Reset all** restores the defaults.

## Build

Requirements: JDK 25 and the Android SDK with NDK `30.0.16248370`.

```bash
./gradlew assembleDebug
```

The APK is written to `app/build/outputs/apk/debug/app-debug.apk`.

Build in Docker instead:

```bash
DOCKER_BUILDKIT=1 docker build --target export-stage --output ./out .
```

The debug APK is written to `out/debug/app-debug.apk`.

Reproducible builds:

- Release and pull-request workflows pin the Debian rootfs bootstrap to the snapshot in [`gradle/debian-snapshot.txt`](gradle/debian-snapshot.txt); local builds use the current Debian stable suite. Pass `-Pxyzterm.debianSnapshot=YYYYMMDDTHHMMSSZ` to pin it. The packaged rootfs still points apt at the official `deb.debian.org` release, `-updates`, `-backports` and `-security` suites, so the terminal updates from Debian rather than staying on the build snapshot.
- Verify an APK against the source with the steps in [`docs/CONTRIBUTING.md`](docs/CONTRIBUTING.md) and [`.github/workflows/reproducible.yml`](.github/workflows/reproducible.yml).

## Testing and CI

Run the main checks locally:

```bash
./gradlew test
./gradlew lintDebug :app:lintArm64Debug
./gradlew ktfmtCheck
```

| Workflow | Purpose |
| --- | --- |
| [`android.yml`](.github/workflows/android.yml) | Build, run unit tests, and publish a signed release on `v*` tags |
| [`pr-check.yml`](.github/workflows/pr-check.yml) | Build and run unit tests for pull requests |
| [`quality.yml`](.github/workflows/quality.yml) | Android lint, JVM unit tests, and Compose screenshot tests |
| [`ktfmt-check.yml`](.github/workflows/ktfmt-check.yml) | Kotlin formatting |
| [`xyzroot.yml`](.github/workflows/xyzroot.yml) | Build the engine for the host and Android (`arm64-v8a` dynamic executable check) |
| [`reproducible.yml`](.github/workflows/reproducible.yml) | Verify a build against a reference APK, or build twice and compare |
| [`baseline-profile.yml`](.github/workflows/baseline-profile.yml) | Generate the Baseline Profile and refresh it |
| [`macrobenchmark.yml`](.github/workflows/macrobenchmark.yml) | Cold startup, first-launch install, and session scroll benchmarks |
| [`unixbench.yml`](.github/workflows/unixbench.yml) | byte-unixbench comparison of Termux (native), ReTerminal (proot), TAWC (tawcroot), and xyzterm (xyzroot) |

## Repository layout

| Path | Contents |
| --- | --- |
| `app/` | Android application entry point, manifest, and packaging |
| `features/terminal/` | Terminal UI, sessions, settings, backups, and the vendored xyzroot engine |
| `core/` | Shared Compose UI components, settings, theme, file helpers, and resources |
| `docs/` | [Contributing](docs/CONTRIBUTING.md), [keybinds](docs/KEYBINDS.md), and brand assets |
| `fastlane/`, `fdroid/` | Store metadata |
| `buildSrc/`, `gradle/` | Build logic, rootfs packaging task, and the version catalog |

## Documentation

| Document | Contents |
| --- | --- |
| [Keybinds](docs/KEYBINDS.md) | Default shortcuts and how to remap them |
| [Contributing](docs/CONTRIBUTING.md) | Development setup, commit hooks, and reproducible-build verification |
| [Changelog](CHANGELOG.md) | Changes by release |
| [Security](SECURITY.md) | How to report a vulnerability |

## Privacy and security

xyzterm does not collect or transmit telemetry. It has no analytics and no third-party crash reporting. The optional update checker is off by default (`check_update`).

xyzterm is licensed under **GPL-3.0-or-later**. See [SECURITY.md](SECURITY.md) for vulnerability reports.

## Credits

- [Xed-Editor](https://github.com/Xed-Editor/Xed-Editor) — xyzterm started as a stripped-down fork; settings and theming infrastructure is inherited from it.
- [xyzroot](https://github.com/vxyzview/xyzroot) — the rootless chroot engine, vendored under `features/terminal/xyzroot/engine` (Apache-2.0 OR MIT OR GPL-3.0-or-later).
- [Termux](https://github.com/termux) — the terminal emulation stack.
- All contributors and translators.

## License

Copyright © 2026 vxyzview.

Distributed under the [GNU General Public License v3.0](LICENSE), inherited from the upstream [Xed-Editor](https://github.com/Xed-Editor/Xed-Editor) project. See [COPYRIGHT](COPYRIGHT) for the copyright notice.

The vendored xyzroot engine is licensed under your choice of Apache-2.0, MIT or GPL-3.0-or-later; see [`features/terminal/xyzroot/engine/xyzroot/LICENSE`](features/terminal/xyzroot/engine/xyzroot/LICENSE) and the other `LICENSE-*` files in that directory.

Support: [ko-fi.com/vxyzview](https://ko-fi.com/vxyzview)

<img src="docs/assets/xyzterm-banner-bottom.webp" width="100%" alt="Your shell is your business. Support on Ko-fi. GPL-3.0-or-later." />
