#!/usr/bin/env bash
# Installs the pinned Blood compiler release used by the preblood experiment.
set -euo pipefail

version=0.0.30
machine=$(uname -m)
case "$machine" in
  x86_64)
    asset="blood-${version}-linux-x86_64.tar.gz"
    sha256="634709a5df3dcea0b6922ad6d48c426cfe92987f1457c4a13e678ab4915cf1ab"
    ;;
  aarch64|arm64)
    asset="blood-${version}-linux-arm64.tar.gz"
    sha256="db755c912a1de54152ba1cb7bebcc0cf7266356416df4f29e650df3bae96a387"
    ;;
  *)
    echo "Unsupported host architecture for Blood: $machine" >&2
    exit 1
    ;;
esac

root="${RUNNER_TEMP:-/tmp}/blood-${version}"
bin="$root/blood"
if [ ! -x "$bin" ]; then
  mkdir -p "$root"
  archive="$root/$asset"
  url="https://github.com/anomalyco/blood/releases/download/v${version}/${asset}"
  if command -v curl >/dev/null 2>&1; then
    curl -fsSL "$url" -o "$archive"
  elif command -v wget >/dev/null 2>&1; then
    wget -q "$url" -O "$archive"
  else
    echo "curl or wget is required to download Blood" >&2
    exit 1
  fi
  printf '%s  %s\n' "$sha256" "$archive" | sha256sum -c -
  tar -xzf "$archive" -C "$root"
  rm -f "$archive"
fi

if [ -n "${GITHUB_PATH:-}" ]; then
  printf '%s\n' "$root" >> "$GITHUB_PATH"
fi
if [ -n "${GITHUB_ENV:-}" ]; then
  printf 'BLOOD=%s\n' "$bin" >> "$GITHUB_ENV"
fi
"$bin" --version
