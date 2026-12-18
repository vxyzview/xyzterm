<div align="center">

<img src="docs/assets/hero.svg" width="900" alt="xyzterm - a real Debian Linux shell in your pocket" />

<br />

[![Latest release](https://img.shields.io/badge/release-v1.0.0-D4AB88?style=for-the-badge&labelColor=1A1816)](https://github.com/vxyzview/xyzterm/releases/latest)
[![Android 8.0+](https://img.shields.io/badge/Android-8.0%2B-9CCFD8?style=for-the-badge&labelColor=1A1816)](https://www.android.com/)
[![proot in Rust](https://img.shields.io/badge/proot-Rust-D4AB88?style=for-the-badge&labelColor=1A1816)](features/terminal/proot/rust)
[![License](https://img.shields.io/badge/license-GPL--3.0--or--later-D3C4B4?style=for-the-badge&labelColor=1A1816)](https://www.gnu.org/licenses/gpl-3.0.en.html)

[![F-Droid pending](https://img.shields.io/badge/F--Droid-pending-FFB4AB?style=flat-square&labelColor=1A1816)](https://gitlab.com/fdroid/fdroiddata/-/merge_requests/46623)
[![CI](https://github.com/vxyzview/xyzterm/actions/workflows/android.yml/badge.svg?style=flat-square)](https://github.com/vxyzview/xyzterm/actions/workflows/android.yml)
[![proot Rust port](https://github.com/vxyzview/xyzterm/actions/workflows/proot-rust.yml/badge.svg?style=flat-square)](https://github.com/vxyzview/xyzterm/actions/workflows/proot-rust.yml)
[![Reproducible](https://img.shields.io/badge/builds-reproducible-D4AB88?style=flat-square&labelColor=1A1816)](.github/workflows/reproducible.yml)
[![No telemetry](https://img.shields.io/badge/telemetry-none-9CCFD8?style=flat-square&labelColor=1A1816)](#privacy)

<sub>Copyright © 2026 vxyzview · free software, GPL-3.0-or-later</sub>

</div>

---

<div align="center">
<h3>Tap the icon. You're in a shell.</h3>
<p>Nothing sits between you and the prompt.</p>

<p>
  <a href="#what-is-xyzterm">What it is</a> ·
  <a href="#highlights">Highlights</a> ·
  <a href="#the-engine-proot-in-rust">The engine</a> ·
  <a href="#screenshots">Screenshots</a> ·
  <a href="#get-started">Get started</a> ·
  <a href="#build">Build</a> ·
  <a href="#repository-layout">Layout</a> ·
  <a href="#privacy">Privacy</a>
</p>
</div>

## What is xyzterm?

**xyzterm** is a minimal, terminal-only Android app that runs a real **Debian Linux**
environment through **[proot](https://github.com/termux/proot)** - no root, no unlock,
no custom ROM - with a full terminal emulator on top.

Tap the icon and you are in a shell. No code editor, no file manager, no extension
marketplace - nothing between you and the command line. A pocket Linux box that
respects your attention as much as your privacy.

> **The shell is the product.** Everything else stays out of the way.

| Layer | Built with |
| --- | --- |
| The sandbox engine | **proot**, written in **Rust** - the whole native stack, see [the engine](#the-engine-proot-in-rust) |
| The app | Kotlin, Jetpack Compose, Material 3 Expressive |
| The guest system | **Debian**, bundled per ABI and installed on first launch |

---

## Highlights

### The terminal

| | |
|---|---|
| **Real Debian Linux, no root** | A proot userspace rootfs per ABI (`arm64`, `arm`), bundled inside the APK and installed on first launch. No privileged binaries, no unlocked bootloader, no warranty voided. |
| **Full terminal emulator** | Configurable font, font size, cursor style, scrollback buffer and colors, with in-terminal scrollback search. |
| **Extra-keys row** | ESC / CTRL / ALT / arrows / TAB / HOME / END / PGUP / PGDN one tap away, fully customizable in [Termux extra-keys JSON format](https://wiki.termux.com/wiki/Touch_Keyboard#Extra_Keys_Row) with live validation. |
| **Hardware keyboard, mouse, gamepad** | Ctrl/Alt/Shift pass through, mouse reporting works in TUI apps, controller buttons map to Enter/Esc/Tab/Page keys. Default shortcuts are in [KEYBINDS.md](docs/KEYBINDS.md). |
| **Clipboard, done safely** | Ctrl+Shift+C/V keybindings, multi-line pastes ask before running, huge scrollback is copied and shared through a file instead of crashing on a binder limit. |

### Sessions & data

| | |
|---|---|
| **Multiple named sessions** | Add, rename, delete, switch from the drawer or the tab strip; sessions persist across restarts and survive backgrounding. |
| **Snippets** | One-tap command chips with `$CWD`, `$CLIP` and `$DATE` expanded at insertion time. |
| **SSH profiles** | Save `user@host:port` destinations and open a session running `ssh` with one tap. |
| **Custom binds** | Expose any host folder inside the Debian environment at a guest path of your choosing (Settings → Terminal → Custom binds). |
| **Backup & restore** | Export the whole sandbox as a `.tar.gz` (optionally encrypted), restore it on a new device, and auto-backup with pruning plus an optional SAF mirror that survives uninstall. Light mode backs up your home and the package list only. |
| **Package manager** | Run `apt-get update`, `apt-get upgrade` and `dpkg-query -l` from the settings UI and read the output in place. |
| **Expose to other apps** | An optional SAF document provider lets file managers reach your home directory. |

### Look & feel

| | |
|---|---|
| **Terminal themes** | Including pure-black **AMOLED** and Android **dynamic color (Material You)**. |
| **Material 3 Expressive** | Expressive motion, bold type and springy, tactile components throughout. |
| **App-wide theming** | Light / dark / auto, multiple built-in themes. |
| **Minimal by design** | Settings screens contain exactly what a terminal needs. Nothing else. |

### Trust

| | |
|---|---|
| **Zero telemetry** | No analytics, no third-party crash reporting, no network calls you didn't make yourself. |
| **Verified rootfs** | CI bootstraps a vanilla Debian base rootfs per ABI with the official `debootstrap` from deb.debian.org, always tracking the latest stable suite, and bundles one per ABI. No rootfs is downloaded at runtime. |
| **Stable release signing** | Every GitHub release is signed with the same key, so updates install in place. |
| **Reproducible builds** | Verify our APKs match the source with [apksigcopier + diffoscope](docs/CONTRIBUTING.md). The rootfs tracks Debian's latest stable suite, so rebuilds after a Debian point release differ in the bundled packages. |

---

<div align="center">
<h3 id="the-engine-proot-in-rust">The engine: proot, in Rust</h3>
<p>Debian runs without root because proot makes it so - and proot itself is Rust now.</p>
</div>

[proot](https://github.com/termux/proot) is a userspace <code>chroot</code>: it traces the
guest's syscalls with <code>ptrace</code>, rewrites their paths through bindings, and fakes
what Android would not allow. This project carries a complete Rust port of it, under
[`features/terminal/proot/rust`](features/terminal/proot/rust): the front door, the
freestanding loader, and every extension (fake ids, hidden files, symlink size, port
switch, kernel compatibility, hard links, SysV IPC, ashmem, netlink), plus the
seccomp/SIGSYS handler, the ptrace/wait emulation and the 32-on-64 ABI plumbing.

| | |
| --- | --- |
| **Memory** | Owned values; `unsafe` only at the OS boundary, each block with its `SAFETY:` reason |
| **Errors** | `Result<T, i32>` carrying the C's own errno - and the same message text |
| **Tests** | Every crate has its own suite; 823 cases recorded from the original C are replayed byte for byte |
| **Proof** | Per unit, <code>rust-anything gate</code>: every export covered, every recorded case matching, fmt, clippy, and no <code>unwrap</code>/<code>panic!</code> where the C returns an error |
| **The whole CLI** | <code>app replay</code>: 24 recorded invocations, byte-exact output, answered entirely by the Rust |

---

## Quality

Everything that can be checked is checked in CI:

| Check | Workflow |
| --- | --- |
| The app builds, the APK is packaged and signed | [`android.yml`](.github/workflows/android.yml) |
| Every Rust crate: tests, `fmt`, `clippy -D warnings`; the loader path; Android ABI checks; app replay | [`proot-rust.yml`](.github/workflows/proot-rust.yml) |
| Kotlin formatting | [`ktfmt-check.yml`](.github/workflows/ktfmt-check.yml) |
| The APK rebuilds bit-identically | [`reproducible.yml`](.github/workflows/reproducible.yml) |
| Pull requests build and test | [`pr-check.yml`](.github/workflows/pr-check.yml) |

---

## Screenshots

<div align="center">
<table>
  <tr>
    <td align="center"><img src="https://i.postimg.cc/rwCBBcbG/Screenshot-20261208-003132615.jpg" width="200" alt="xyzterm screenshot" /></td>
    <td align="center"><img src="https://i.postimg.cc/FH9WJSWf/Screenshot-20261208-003142252.jpg" width="200" alt="xyzterm screenshot" /></td>
    <td align="center"><img src="https://i.postimg.cc/VkYGbtGJ/Screenshot-20261208-003145742.jpg" width="200" alt="xyzterm screenshot" /></td>
    <td align="center"><img src="https://i.postimg.cc/XYVHy5Hq/Screenshot-20261208-003151520.jpg" width="200" alt="xyzterm screenshot" /></td>
    <td align="center"><img src="https://i.postimg.cc/pLq0Qd48/Screenshot-20261208-003512277.jpg" width="200" alt="xyzterm screenshot" /></td>
  </tr>
  <tr>
    <td align="center"><img src="https://i.postimg.cc/Mpds0GNQ/Screenshot-20261208-003516440.jpg" width="200" alt="xyzterm screenshot" /></td>
    <td align="center"><img src="https://i.postimg.cc/rwQhGp3x/Screenshot-20261208-003531493.jpg" width="200" alt="xyzterm screenshot" /></td>
    <td align="center"><img src="https://i.postimg.cc/vZ3P7mk5/Screenshot-20261208-003546023.jpg" width="200" alt="xyzterm screenshot" /></td>
    <td align="center"><img src="https://i.postimg.cc/cLXD7J2F/Screenshot-20261208-003557453.jpg" width="200" alt="xyzterm screenshot" /></td>
    <td align="center"><img src="https://i.postimg.cc/W12WJZWk/Screenshot-20261208-031224507.jpg" width="200" alt="xyzterm screenshot" /></td>
  </tr>
</table>
</div>

---

## Get started

1. **Install** [v1.0.0 from GitHub Releases](https://github.com/vxyzview/xyzterm/releases/tag/v1.0.0) - pick the APK matching your device's ABI - or [build it yourself](#build).
2. **Open xyzterm** - the bundled Debian rootfs installs automatically on first launch (a one-time local setup, no download).
3. **You're in a real Debian Linux shell.**

```sh
apt-get update && apt-get upgrade   # if that's your thing
```

<details>
<summary><b>First-launch tips</b></summary>

- Debian installs **automatically** on first launch from the bundled asset - no network needed
- Run `setup-vanilla` in the shell to install python3, pip, venv, Node.js, npm, ripgrep, fd, uv, ffmpeg, ImageMagick, git, gh, openssh-client and build-essential (needs network, a few minutes)
- Long-press / drawer (<kbd>☰</kbd>) manages sessions - spin up one per project
- The gear icon opens terminal settings: fonts, cursor, scrollback, backups
- Broken your extra-keys JSON? The editor validates live and *Reset all* restores defaults

</details>

---

## Build

<details open>
<summary><b>Option 1 - Build locally</b></summary>

Requires JDK 21, the Android SDK (with NDK 30.0.16248370), Rust, and the Rust Android targets:

```bash
rustup target add aarch64-linux-android armv7-linux-androideabi
./gradlew assembleDebug
```

The APK lands at `app/build/outputs/apk/debug/app-debug.apk`.

</details>

<details>
<summary><b>Option 2 - Build with Docker</b></summary>

No Android SDK or JDK 21 installed? Build in a container:

```bash
DOCKER_BUILDKIT=1 docker build --target export-stage --output ./out .
```

The debug APK ends up at `out/debug/app-debug.apk`.

</details>

> Releases on GitHub Actions are built reproducibly - see [`reproducible.yml`](.github/workflows/reproducible.yml) to verify a release APK against source.

---

## Repository layout

| Path | What lives there |
| --- | --- |
| `app/` | The Android application: terminal UI, sessions, settings, packaging |
| `features/terminal/` | The terminal feature - including the Rust proot engine under `features/terminal/proot/rust` |
| `core/` | Shared Compose UI, settings and utilities |
| `docs/` | [Contributing](docs/CONTRIBUTING.md), [keybinds](docs/KEYBINDS.md), assets |
| `fastlane/`, `fdroid/` | Store metadata |
| `buildSrc/`, `gradle/` | Build logic and the version catalog |

---

## Docs

- [Keybinds](docs/KEYBINDS.md) - every default shortcut and how to remap them
- [Contributing](docs/CONTRIBUTING.md) - dev setup, commit hooks, reproducible-build verification
- [Changelog](CHANGELOG.md) - what changed, release by release
- [Security](SECURITY.md) - how to report a vulnerability

---

## Privacy

xyzterm is built for the privacy-first crowd. It is licensed **GPL-3.0-or-later**
and contains **no telemetry** and **no third-party analytics**. Your shell is your business.

---

## Support the project

If xyzterm is useful to you, consider [buying me a coffee on Ko-fi](https://ko-fi.com/vxyzview).

---

## Credits & thanks

- [Xed-Editor](https://github.com/Xed-Editor/Xed-Editor) - xyzterm started as a stripped-down fork; the shared infrastructure (settings, theming) is inherited from it
- [proot](https://github.com/termux/proot) & [Termux](https://github.com/termux) - userspace rootfs magic and the terminal emulation stack
- [rust-anything](https://github.com/erkamyaman/rust-anything) - the tooling that drove, recorded and verified the Rust port of proot
- All contributors and translators

---

## License

Copyright © 2026 vxyzview.

Distributed under the [GNU General Public License v3.0](LICENSE), inherited from the upstream [Xed-Editor](https://github.com/Xed-Editor/Xed-Editor) project. See [COPYRIGHT](COPYRIGHT) for the copyright notice.

<div align="center">

<sub><b>Your shell is your business.</b></sub>

</div>
