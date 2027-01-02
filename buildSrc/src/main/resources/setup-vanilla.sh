#!/bin/sh
# setup-vanilla: install the common development tools into this vanilla Debian rootfs.
# Run it inside the xyzterm shell with:  setup-vanilla
# Needs network access and a few minutes on first run.
set -eu
export DEBIAN_FRONTEND=noninteractive

echo "==> Configuring the base system (first run finishes package setup)..."
dpkg --configure -a || echo "warning: some base packages could not be configured, continuing"

echo "==> Updating package indexes..."
apt-get update

echo "==> Installing packages..."
# Name notes: Debian calls fd "fd-find" and the GitHub CLI "gh".
apt-get install -y --no-install-recommends \
    python3 python3-pip python3-venv \
    nodejs npm \
    grep ripgrep fd-find \
    ffmpeg imagemagick \
    git gh openssh-client \
    libgl1 libsndfile1 libopenblas-dev \
    build-essential

# Debian ships fd-find as "fdfind"; provide the usual "fd" name too.
if command -v fdfind >/dev/null 2>&1 && ! command -v fd >/dev/null 2>&1; then
    ln -sf "$(command -v fdfind)" /usr/local/bin/fd
fi

# uv is not packaged in Debian stable yet; install the upstream wheel via pip.
if ! command -v uv >/dev/null 2>&1; then
    echo "==> Installing uv via pip..."
    pip3 install --no-cache-dir --break-system-packages uv
fi

# The downloaded .debs and apt lists are only needed while installing; keeping
# them leaves hundreds of MB on a phone. The packages themselves stay installed.
apt-get clean
rm -rf /var/lib/apt/lists/*

echo "==> Done. python3, pip3, node, npm, rg, fd, uv, ffmpeg, git, gh and ssh are ready."
