# shellcheck disable=SC2034
force_color_prompt=yes

# mksh creates here-document temp files under TMPDIR, rejects a non-directory
# (Android has no /tmp) and then falls back to an unwritable default. Point it
# at a host-writable dir for this script; the guest gets TMPDIR=/tmp back
# right before exec. The dir must exist before the assignment: mksh validates
# TMPDIR when it is set.
mkdir -p "$LOCAL/tmp" 2>/dev/null
TMPDIR="$LOCAL/tmp"
export TMPDIR

TAWCROOT="${TAWCROOT:-$NATIVE_LIB_DIR/libtawcroot.so}"

# Build tawcroot arguments as an argv array, not a string: custom bind paths may
# contain spaces, and unquoted expansion would split them into broken args.
# /system/bin/sh is mksh, which supports `set -A name -- ...`.
# -s makes tawcroot a session leader; -r names the rootfs.
set -A ARGS -- -s -r "$LOCAL/sandbox"

# Resolve symlinks only when the path (or one of its parents) really is one.
# `$(realpath ...)` forks a process per mount on every session start; the
# builtin `[ -L ]` checks below do not. Result is returned in RESOLVED.
resolve_mnt() {
  RESOLVED="$1"
  _rm_link=0
  _rm_dir="$1"
  [ -L "$1" ] && _rm_link=1
  while [ "$_rm_link" = 0 ] && [ -n "$_rm_dir" ]; do
    _rm_dir="${_rm_dir%/*}"
    [ -n "$_rm_dir" ] && [ -L "$_rm_dir" ] && _rm_link=1
  done
  if [ "$_rm_link" = 1 ]; then
    RESOLVED=$(realpath "$1")
  fi
}

# tawcroot only accepts directory bind sources, and its bind spec is always
# SRC:DST. File binds (/dev/urandom, individual /linkerconfig files, ...) are
# not possible; /linkerconfig is bound as a directory below instead.
for system_mnt in /apex /odm /product /system /system_ext /vendor \
 /linkerconfig; do

 if [ -d "$system_mnt" ]; then
  resolve_mnt "$system_mnt"
  set -A ARGS -- "${ARGS[@]}" -b "$RESOLVED:$RESOLVED"
 fi
done
unset system_mnt RESOLVED _rm_link _rm_dir

# Only bind paths that actually exist as directories.
bind_if_exists() {
  local spec="$1"
  local src="${spec%%:*}"
  [ -n "$src" ] && [ -d "$src" ] || return 0
  case "$spec" in
    *:*) set -A ARGS -- "${ARGS[@]}" -b "$spec" ;;
    *) set -A ARGS -- "${ARGS[@]}" -b "$spec:$spec" ;;
  esac
}

bind_if_exists /sdcard
bind_if_exists /dev
# Respect sandbox mode: raw /data stays invisible to the guest, matching
# getDefaultBindings() in sandboxProcess.kt. Failsafe mode keeps the binding.
[ "$SANDBOX" = "true" ] || bind_if_exists /data

bind_if_exists /proc
[ -d "$EXT_HOME" ] && set -A ARGS -- "${ARGS[@]}" -b "$EXT_HOME:/home"
[ -d "$EXT_HOME" ] && set -A ARGS -- "${ARGS[@]}" -b "$EXT_HOME:/root"
bind_if_exists "$PRIVATE_DIR"
bind_if_exists /sys

# /dev/shm is emulated by tawcroot over memfds (src/shm.c): no host directory
# is bound there. /tmp inside the rootfs still has to exist and be 1777.
if [ ! -d "$LOCAL/sandbox/tmp" ]; then
 mkdir -p "$LOCAL/sandbox/tmp"
 chmod 1777 "$LOCAL/sandbox/tmp"
fi

# User-defined binds from the Custom Binds setting (CUSTOM_BINDS env var,
# newline-separated entries of "outside" or "outside:inside"). Sources that
# do not exist are skipped, matching bind_if_exists behavior above.
# Kept last so custom binds match getDefaultBindings() ordering in sandboxProcess.kt.
while IFS= read -r user_bind || [ -n "$user_bind" ]; do
  [ -n "$user_bind" ] && bind_if_exists "$user_bind"
done <<__CUSTOM_BINDS__
$CUSTOM_BINDS
__CUSTOM_BINDS__

# Exec bits only need restoring once; scripts are written a single time by
# the app (setupAssetFile skips existing files), so they persist across spawns.
if [ ! -f "$LOCAL/.bin_chmod_done" ]; then
  chmod -R +x "$LOCAL/bin"
  touch "$LOCAL/.bin_chmod_done"
fi

DEFAULT_SHELL=${DEFAULT_SHELL:-bash}
case "$DEFAULT_SHELL" in
  /*) SHELL_BIN=$DEFAULT_SHELL ;;
  *) SHELL_BIN=/bin/$DEFAULT_SHELL ;;
esac

INIT="$LOCAL/bin/init"
if [ ! -f "$INIT" ]; then
  echo "xyzterm: $INIT is missing; Debian setup and the prompt will not load. Restart the app to reinstall it." >&2
fi

# A selected shell may not be installed; never strand a session in exec failure.
if [ ! -e "$LOCAL/sandbox$SHELL_BIN" ] && [ ! -L "$LOCAL/sandbox$SHELL_BIN" ]; then
  SHELL_BIN=/bin/bash
fi

# Everything above needs Android's PATH; the guest must not inherit it (it
# has no /usr/bin, so apt and friends would be "command not found").
# init.sh refines this, but a session that fails to source init keeps a
# working shell. Export last so no host command below sees the guest PATH.
export PATH=/bin:/sbin:/usr/bin:/usr/sbin:/usr/games:/usr/local/bin:/usr/local/sbin:$LOCAL/bin
# The guest's own /tmp (TMPDIR above was only for this script's mksh).
export TMPDIR=/tmp TMP_DIR=/tmp

# tawcroot has no -w flag: the process cwd inside the rootfs is the guest's
# initial working directory. Start at /; init.sh then switches to WKDIR or $HOME.
cd "$LOCAL/sandbox" || exit 1

if [ "${SHELL_BIN##*/}" = bash ]; then
  if [ $# -gt 0 ]; then
    exec "$TAWCROOT" "${ARGS[@]}" -- "$SHELL_BIN" --rcfile "$INIT" -i -c "$*"
  else
    exec "$TAWCROOT" "${ARGS[@]}" -- "$SHELL_BIN" --rcfile "$INIT" -i
  fi
elif [ $# -gt 0 ]; then
  exec "$TAWCROOT" "${ARGS[@]}" -- "$SHELL_BIN" -c "$*"
else
  exec "$TAWCROOT" "${ARGS[@]}" -- "$SHELL_BIN" -i
fi
