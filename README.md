<div align="center">

<img src="docs/assets/xyzterm-banner-top.webp" width="100%" alt="xyzterm - A real Debian Linux shell in your pocket" />

<br />

[![Latest release](https://img.shields.io/badge/release-v1.1.3-D4AB88?style=for-the-badge&labelColor=1A1816)](https://github.com/vxyzview/xyzterm/releases/tag/v1.1.3)
[![Android 10+](https://img.shields.io/badge/Android-10%2B-9CCFD8?style=for-the-badge&labelColor=1A1816)](https://www.android.com/)
[![engine: tawcroot](https://img.shields.io/badge/engine-tawcroot-D4AB88?style=for-the-badge&labelColor=1A1816)](features/terminal/tawcroot/engine/tawcroot)
[![License](https://img.shields.io/badge/license-GPL--3.0--or--later-D3C4B4?style=for-the-badge&labelColor=1A1816)](https://www.gnu.org/licenses/gpl-3.0.en.html)

[![F-Droid pending](https://img.shields.io/badge/F--Droid-pending-FFB4AB?style=flat-square&labelColor=1A1816)](https://gitlab.com/fdroid/fdroiddata/-/merge_requests/46623)
[![UI: Material 3 Expressive](https://img.shields.io/badge/ui-Material%203%20Expressive-D4AB88?style=flat-square&labelColor=1A1816)](#design-language)
[![Architecture: arm64-v8a](https://img.shields.io/badge/arch-arm64--v8a-9CCFD8?style=flat-square&labelColor=1A1816)](#the-engine-tawcroot)
[![CI](https://github.com/vxyzview/xyzterm/actions/workflows/android.yml/badge.svg?style=flat-square)](https://github.com/vxyzview/xyzterm/actions/workflows/android.yml)
[![tawcroot engine](https://github.com/vxyzview/xyzterm/actions/workflows/tawcroot.yml/badge.svg?style=flat-square)](https://github.com/vxyzview/xyzterm/actions/workflows/tawcroot.yml)
[![Reproducible](https://img.shields.io/badge/builds-reproducible-D4AB88?style=flat-square&labelColor=1A1816)](.github/workflows/reproducible.yml)
[![No telemetry](https://img.shields.io/badge/telemetry-none-9CCFD8?style=flat-square&labelColor=1A1816)](#privacy)

<br />

<a href="https://github.com/vxyzview/xyzterm/releases/download/v1.0.0/xyzterm-showcase.mp4" title="Watch the full xyzterm showcase video">
  <img src="docs/assets/xyzterm-showcase.gif" width="100%" alt="xyzterm showcase — a real Debian shell, sessions and Material You themes" />
</a>

<sub>▶ <a href="https://github.com/vxyzview/xyzterm/releases/download/v1.0.0/xyzterm-showcase.mp4"><b>Watch the full showcase video</b></a></sub>

<br />

<h3>Tap the icon. You're in a shell.</h3>
<p>Nothing sits between you and the prompt.<br />
<b>No root. No unlock. No custom ROM. No telemetry.</b></p>

<sub>Copyright © 2026 vxyzview · free software, GPL-3.0-or-later</sub>

</div>

---

<div align="center">
<p>
  <a href="#what-is-xyzterm"><b>What it is</b></a> ·
  <a href="#design-language"><b>Design</b></a> ·
  <a href="#highlights"><b>Highlights</b></a> ·
  <a href="#the-engine-tawcroot"><b>Engine</b></a> ·
  <a href="#get-started"><b>Get started</b></a> ·
  <a href="#build"><b>Build</b></a> ·
  <a href="#quality"><b>Quality</b></a> ·
  <a href="#privacy"><b>Privacy</b></a>
</p>
</div>

## What is xyzterm?

**xyzterm** is a minimal, terminal-only Android app that runs a real **Debian Linux**
environment through **[tawcroot](https://github.com/wmww/tawc)** — no root, no unlock,
no custom ROM — with a full terminal emulator on top.

Tap the icon and you are in a shell.
No code editor, no file manager, no extension marketplace — nothing between you and the command line.
A pocket Linux box that respects your attention as much as your privacy.

> **The shell is the product.**
> Everything else stays out of the way.

| Layer | Built with |
| --- | --- |
| The sandbox engine | **tawcroot**, a freestanding C engine using seccomp + `SIGSYS` — see [the engine](#the-engine-tawcroot) |
| The app | Kotlin, Jetpack Compose, Material 3 Expressive |
| The guest system | **Debian**, bundled for arm64 and installed on first launch |

---

## Design language

xyzterm uses one visual system from the first launch screen to the last settings page: **Material 3 Expressive**, with a warm dark palette that stays legible on OLED and adapts to light mode and Material You wallpaper colors.

| Token | Value |
| --- | --- |
| Background | `#121110` Onyx |
| Card surface | `#23201D` Espresso |
| Primary accent | `#D4AB88` Sand |
| Secondary text | `#D3C4B4` Linen |
| Teal surface | `#1E4D52` |
| Sky accent | `#9CCFD8` |
| Primary text | `#E6E1DA` Cloud |
| Shape scale | `10 / 14 / 20 / 28 / 36 dp` |
| Cards and grouped lists | `28 dp` |
| Sheets | `32 dp` top corners |
| Dialogs | `32 dp` |
| Fields | `28 dp` |
| Modal drawer | `32 dp` on the content-facing edge |
| Motion | `MotionScheme.expressive()` |
| Icon tiles | MaterialShapes `Cookie6Sided` / `Cookie9Sided` / `Cookie12Sided` |

The Compose theme uses `MaterialExpressiveTheme` with emphasized type variants, `MotionScheme.expressive()` spring motion, flexible top app bars, shape-morphing buttons and toggles, wavy progress indicators and tactile press feedback.
Settings are organized as single grouped tonal cards rather than a stack of separate rows, and the same token set drives onboarding, the terminal shell, the session drawer, the command palette, dialogs and the crash screen.
The platform XML theme stays on `Theme.Material3` so platform widgets remain stable on older Android versions.

### Onboarding flow

| Screen | What it does |
| --- | --- |
| **1 — Terms** | One grouped terms card with four risk sections and a teal consent block; a scroll-to-end gate keeps Accept disabled until the terms are read. |
| **2 — Terms read** | The consent block is reached; the hint switches to “You’ve reached the end” and Accept unlocks. |
| **3 — Permissions** | Optional File access and Notifications cards with organic MaterialShapes icon tiles and a granted state; Continue works without granting either. |
| **4 — Installing** | A cookie-shaped prompt hero, a Material 3 wavy progress bar with a live percentage badge and an “Installing…” status. |
| **5 — Success** | A check mark in a hero cookie shape, summary chips and a full-width **Open terminal** action. Shown once after the first install. |

The theme picker shows live miniature scheme previews for Dynamic colors and every built-in theme, uses expressive toggle buttons for light / dark / auto mode, and a grouped list for the rest of the settings.

---

## Highlights

### The terminal

| Feature | What you get |
| --- | --- |
| **Real Debian Linux, no root** | A tawcroot userspace rootfs (`arm64`), bundled inside the APK and installed on first launch. No privileged binaries, no unlocked bootloader, no warranty voided. |
| **Full terminal emulator** | Configurable font, font size, cursor style, scrollback buffer and colors, with in-terminal scrollback search. |
| **Searchable command palette** | Open terminal actions from one list, with a filter field and each action's current keyboard shortcut. |
| **Extra-keys row** | ESC / CTRL / ALT / arrows / TAB / HOME / END / PGUP / PGDN one tap away, fully customizable in [Termux extra-keys JSON format](https://wiki.termux.com/wiki/Touch_Keyboard#Extra_Keys_Row) with live validation. |
| **Hardware keyboard, mouse, gamepad** | Ctrl/Alt/Shift pass through, mouse reporting works in TUI apps, controller buttons map to Enter/Esc/Tab/Page keys. Default shortcuts are in [KEYBINDS.md](docs/KEYBINDS.md). |
| **Clipboard, done safely** | Ctrl+Shift+C/V keybindings, multi-line pastes ask before running, huge scrollback is copied and shared through a file instead of crashing on a binder limit. |

### Sessions & data

| Feature | What you get |
| --- | --- |
| **Multiple named sessions** | Add, rename, delete, switch from the drawer or the tab strip; sessions persist across restarts and survive backgrounding. Only the active saved shell starts on launch; saved sessions show their working directory and start when selected. |
| **Snippets** | One-tap command chips with `$CWD`, `$CLIP` and `$DATE` expanded at insertion time. |
| **SSH profiles** | Save `user@host:port` destinations and open a session running `ssh` with one tap. |
| **Custom binds** | Expose any host folder inside the Debian environment at a guest path of your choosing (Settings → Terminal → Custom binds). |
| **Backup & restore** | Export the whole sandbox as a `.tar.gz` (optionally encrypted), restore it on a new device, and auto-backup with a configurable interval and retention plus an optional SAF mirror that survives uninstall. Light mode backs up your home and the package list only. |
| **Package manager** | Run `apt-get update`, `apt-get upgrade` and `dpkg-query -l` from the settings UI and read the output in place. |
| **Expose to other apps** | An optional SAF document provider lets file managers reach your home directory. |

### Look & feel

| Feature | What you get |
| --- | --- |
| **Terminal themes** | Including pure-black **AMOLED** and Android **dynamic color (Material You)**. |
| **Material 3 Expressive** | Full five-screen onboarding flow and app-wide expressive shapes, emphasized type, flexible app bars, MaterialShapes icon tiles, motion and tactile components. |
| **App-wide theming** | Light / dark / auto, multiple built-in themes. |
| **Minimal by design** | Settings screens contain exactly what a terminal needs. Nothing else. |

### Trust

| Feature | What you get |
| --- | --- |
| **Zero telemetry** | No analytics, no third-party crash reporting, no network calls you didn't make yourself. |
| **Verified rootfs** | CI bootstraps a vanilla Debian base rootfs for arm64 with the official `debootstrap` from deb.debian.org, using the pinned snapshot in [`gradle/debian-snapshot.txt`](gradle/debian-snapshot.txt) for release and PR builds, and bundles it in the APK. No rootfs is downloaded at runtime. |
| **Stable release signing** | Every GitHub release is signed with the same key, so updates install in place. |
| **Reproducible builds** | Verify our APKs match the source with [apksigcopier + diffoscope](docs/CONTRIBUTING.md). Release builds pin the Debian snapshot, while unpinned local builds track Debian's stable suite. |

---

## The engine: tawcroot

[tawcroot](https://github.com/wmww/tawc) is a userspace `chroot` built on seccomp `RET_TRAP` and an in-process `SIGSYS` handler (the “systrap” technique) instead of `ptrace`: one process, no tracer round trips.
It translates paths through bindings, fakes root identity and what Android would not allow, emulates hardlinks through a link store, provides `/dev/shm` over memfds, brokers SysV IPC, and loads the guest ELF in-process.
The engine is vendored under [`features/terminal/tawcroot/engine/tawcroot`](features/terminal/tawcroot/engine/tawcroot) from [wmww/tawc](https://github.com/wmww/tawc) (MIT).

```text
┌──────────────────────────────────────────────┐
│  Compose UI · Material 3 Expressive        │
├──────────────────────────────────────────────┤
│  Termux terminal-view + terminal-emulator  │
├──────────────────────────────────────────────┤
│  tawcroot engine (C)                       │
├──────────────────────────────────────────────┤
│  Debian arm64 rootfs · bundled in the APK  │
└──────────────────────────────────────────────┘
```

| | |
| --- | --- |
| **Engine** | `libtawcroot.so` — a static, non-PIE, freestanding C executable built with the NDK's clang |
| **Architecture** | `arm64-v8a` (aarch64) only — tawcroot has no 32-bit ARM port |
| **Platform** | Android 10+ (`minSdk 29`) |
| **Isolation model** | No real sandboxing beyond Android's app sandbox: a guest running under the same uid can escape the view |
| **Tests** | The vendored engine builds for both the host and Android in CI (`tawcroot.yml`) |

---

## Quality

Everything that can be checked is checked in CI:

| Check | Workflow |
| --- | --- |
| The app builds, the APK is packaged and signed | [`android.yml`](.github/workflows/android.yml) |
| tawcroot builds for the host and for Android (aarch64, static `ET_EXEC` check) | [`tawcroot.yml`](.github/workflows/tawcroot.yml) |
| Kotlin formatting | [`ktfmt-check.yml`](.github/workflows/ktfmt-check.yml) |
| The APK rebuilds bit-identically | [`reproducible.yml`](.github/workflows/reproducible.yml) |
| Pull requests build and test | [`pr-check.yml`](.github/workflows/pr-check.yml) |
| Android lint and Compose screenshot tests | [`quality.yml`](.github/workflows/quality.yml) |
| Baseline Profile generation | [`baseline-profile.yml`](.github/workflows/baseline-profile.yml) |

---

## Get started

1. **Install** [v1.1.3 from GitHub Releases](https://github.com/vxyzview/xyzterm/releases/tag/v1.1.3) — download the `arm64` APK (Android 10+ only in this engine) — or [build it yourself](#build).
2. **Open xyzterm** — the bundled Debian rootfs installs automatically on first launch (a one-time local setup, no download).
3. **You're in a real Debian Linux shell.**

```sh
apt-get update && apt-get upgrade   # if that's your thing
```

<details>
<summary><b>First-launch tips</b></summary>

- Debian installs **automatically** on first launch from the bundled asset — no network needed
- Run `setup-vanilla` in the shell to install python3, pip, venv, Node.js, npm, ripgrep, fd, uv, ffmpeg, ImageMagick, git, gh, openssh-client and build-essential (needs network, a few minutes)
- Long-press / drawer (<kbd>☰</kbd>) manages sessions — spin up one per project
- The gear icon opens terminal settings: fonts, cursor, scrollback, backups
- Broken your extra-keys JSON?
The editor validates live and *Reset all* restores defaults

</details>

---

## Build

<details open>
<summary><b>Option 1 — Build locally</b></summary>

Requires JDK 25, the Android SDK (with NDK 30.0.16248370) and `make`:

```bash
./gradlew assembleDebug
```

The APK lands at `app/build/outputs/apk/debug/app-debug.apk`.

</details>

<details>
<summary><b>Option 2 — Build with Docker</b></summary>

No Android SDK or JDK 25 installed?
Build in a container:

```bash
DOCKER_BUILDKIT=1 docker build --target export-stage --output ./out .
```

The debug APK ends up at `out/debug/app-debug.apk`.

</details>

> Releases on GitHub Actions are built reproducibly — see [`reproducible.yml`](.github/workflows/reproducible.yml) to verify a release APK against source.

> Release and PR workflows pin the bundled Debian rootfs to the snapshot in [`gradle/debian-snapshot.txt`](gradle/debian-snapshot.txt); local builds follow the current Debian stable suite.
Pass `-Pxyzterm.debianSnapshot=YYYYMMDDTHHMMSSZ` to reproduce a pinned rootfs.

---

## Repository layout

| Path | What lives there |
| --- | --- |
| `app/` | The Android application: terminal UI, sessions, settings, packaging |
| `features/terminal/` | The terminal feature — including the tawcroot engine under `features/terminal/tawcroot` |
| `core/` | Shared Compose UI, settings and utilities |
| `docs/` | [Contributing](docs/CONTRIBUTING.md), [keybinds](docs/KEYBINDS.md), brand banners |
| `fastlane/`, `fdroid/` | Store metadata |
| `buildSrc/`, `gradle/` | Build logic and the version catalog |

---

## Docs

| Doc | What's inside |
| --- | --- |
| [Keybinds](docs/KEYBINDS.md) | Every default shortcut and how to remap them |
| [Contributing](docs/CONTRIBUTING.md) | Dev setup, commit hooks, reproducible-build verification |
| [Changelog](CHANGELOG.md) | What changed, release by release |
| [Security](SECURITY.md) | How to report a vulnerability |

---

## Privacy

> **Your shell is your business.**

xyzterm is built for the privacy-first crowd.
It is licensed **GPL-3.0-or-later** and contains **no telemetry** and **no third-party analytics**.

---

<div align="center">
<h3>Support the project</h3>
<p>If xyzterm is useful to you, consider buying me a coffee on Ko-fi.</p>
<p><a href="https://ko-fi.com/vxyzview"><b>Buy me a coffee on Ko-fi</b></a></p>
</div>

---

## Credits & thanks

- [Xed-Editor](https://github.com/Xed-Editor/Xed-Editor) — xyzterm started as a stripped-down fork; the shared infrastructure (settings, theming) is inherited from it
- [tawcroot](https://github.com/wmww/tawc) by Sophie Winter — the rootless chroot engine, vendored under `features/terminal/tawcroot/engine` (MIT)
- [Termux](https://github.com/termux) — the terminal emulation stack
- All contributors and translators

---

## License

Copyright © 2026 vxyzview.

Distributed under the [GNU General Public License v3.0](LICENSE), inherited from the upstream [Xed-Editor](https://github.com/Xed-Editor/Xed-Editor) project.
See [COPYRIGHT](COPYRIGHT) for the copyright notice.

The vendored tawcroot engine is licensed under the MIT License; see [`features/terminal/tawcroot/engine/LICENSE.MIT`](features/terminal/tawcroot/engine/LICENSE.MIT).

<div align="center">

<img src="docs/assets/xyzterm-banner-bottom.webp" width="100%" alt="Your shell is your business.
Support on Ko-fi.
GPL-3.0-or-later." />

</div>
