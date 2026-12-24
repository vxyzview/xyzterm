# Security policy

## Supported versions

The latest release is supported. Fixes go into a new release on the current
line; older builds are not patched.

| Version | Supported |
| --- | --- |
| 1.0.2 (latest) | ✅ |

## Reporting a vulnerability

Please **do not open a public issue** for a security problem. Report it
privately through GitHub's
[security advisories](https://github.com/vxyzview/xyzterm/security/advisories/new)
("Report a vulnerability"), which keeps the report visible only to the
maintainer until a fix is released.

Include what you can: the version (Settings → About), the device and Android
version, what an attacker gains, and the steps or the smallest input that
reproduces it.

You can expect an acknowledgment within a few days. Once a fix is released,
the advisory is published and credit is given unless you ask otherwise.

## Scope

Things worth reporting:

- escaping the sandbox: a guest process reaching files outside its bindings,
  or gaining privileges the app's user does not have;
- the tawcroot engine (path translation, syscall emulation, seccomp/SIGSYS
  handling) - the vendored C sources under
  `features/terminal/tawcroot/engine/tawcroot` - mishandling a path,
  descriptor or register;
- the backup/restore format (encrypted exports), the SAF document provider,
  or anything that writes outside its intended directory;
- the release signing or update path.

Not in scope: bugs that need root, an unlocked bootloader or a modified
system; issues in the bundled Debian packages (report them upstream); and
social engineering.

## What the app does with your data

No telemetry, no analytics, no third-party crash reporting. Network traffic
is what you run yourself (apt, ssh, git, ...) plus the optional rootfs
downloads and package-manager actions you start. Backups are written where you
ask, optionally encrypted.
