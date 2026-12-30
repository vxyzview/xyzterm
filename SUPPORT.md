# Support

## Before asking

- Read the [README](README.md) - the first-launch notes and the build steps
  answer most setup questions.
- Check [KEYBINDS.md](docs/KEYBINDS.md) for the shortcuts.
- The [CHANGELOG](CHANGELOG.md) says what changed in each release, and the
  release notes of the build you run list its APKs.

## Where to ask

| What | Where |
| --- | --- |
| A bug in the app or the xyzroot engine | [Open an issue](https://github.com/vxyzview/xyzterm/issues/new/choose) - the bug template asks for the version, the device and the steps |
| A feature you miss | The feature-request template in the same place |
| A security problem | [Privately](SECURITY.md), never a public issue |
| A question about the bundled Debian system | The shell's own `man` pages, or Debian's docs - xyzterm ships Debian as it is |

## What to include

- The xyzterm version (Settings → About) and the ABI (`arm64-v8a`, `armeabi-v7a` or `x86`).
- The Android version and the device model.
- What you ran and what happened - a command line, the output, and the
  smallest way to reproduce it.
- For crashes or hangs: whether it happens in a fresh session, and any
  message the terminal printed.

## What is not supported

- Installing on devices without one of the shipped ABIs (`arm64-v8a`, `armeabi-v7a`, `x86`; Android 10+).
- Upgrading from an older build without uninstalling first - this fresh 1.0.0
  release restarts the lineage at `versionCode` 2, so uninstall any previous
  xyzterm (including the withdrawn 1.1.x builds) before installing. Builds
  from 1.0.0 onward install in place.
- Rooted-system-specific setups: xyzterm is designed to need no root.
