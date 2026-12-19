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

# Build proot arguments as an argv array, not a string: custom bind paths may
# contain spaces, and unquoted expansion would split them into broken args.
# /system/bin/sh is mksh, which supports `set -A name -- ...`.
set -A ARGS -- --kill-on-exit -w /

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

for system_mnt in /apex /odm /product /system /system_ext /vendor \
 /linkerconfig/ld.config.txt \
 /linkerconfig/com.android.art/ld.config.txt \
 /plat_property_contexts /property_contexts; do

 if [ -e "$system_mnt" ]; then
  resolve_mnt "$system_mnt"
  set -A ARGS -- "${ARGS[@]}" -b "$RESOLVED"
 fi
done
unset system_mnt RESOLVED _rm_link _rm_dir

# Only bind paths that actually exist — proot errors on a missing bind source,
# and /sdcard (and friends) is absent on some tablets / secondary profiles.
bind_if_exists() {
  local src="${1%%:*}"
  [ -n "$src" ] && [ -e "$src" ] && set -A ARGS -- "${ARGS[@]}" -b "$1"
}

bind_if_exists /sdcard
bind_if_exists /storage
bind_if_exists /dev
# Respect sandbox mode: raw /data stays invisible to the guest, matching
# getDefaultBindings() in sandboxProcess.kt. Failsafe mode keeps the binding.
[ "$SANDBOX" = "true" ] || bind_if_exists /data
bind_if_exists /dev/urandom:/dev/random

bind_if_exists /proc
[ -e "$EXT_HOME" ] && set -A ARGS -- "${ARGS[@]}" -b "$EXT_HOME:/home"
[ -e "$EXT_HOME" ] && set -A ARGS -- "${ARGS[@]}" -b "$EXT_HOME:/root"
bind_if_exists "$PRIVATE_DIR"

if [ -e "/proc/self/fd" ]; then
  set -A ARGS -- "${ARGS[@]}" -b /proc/self/fd:/dev/fd
fi

if [ -e "/proc/self/fd/0" ]; then
  set -A ARGS -- "${ARGS[@]}" -b /proc/self/fd/0:/dev/stdin
fi

if [ -e "/proc/self/fd/1" ]; then
  set -A ARGS -- "${ARGS[@]}" -b /proc/self/fd/1:/dev/stdout
fi

if [ -e "/proc/self/fd/2" ]; then
  set -A ARGS -- "${ARGS[@]}" -b /proc/self/fd/2:/dev/stderr
fi


bind_if_exists /sys

if [ ! -d "$LOCAL/sandbox/tmp" ]; then
 mkdir -p "$LOCAL/sandbox/tmp"
 chmod 1777 "$LOCAL/sandbox/tmp"
fi

# The Rust proot has no glue for bindings (path/glue.c): a guest path whose
# parent directories are missing from the rootfs can't be traversed, the
# PRIVATE_DIR binding is dropped, and bash then silently ignores --rcfile
# init. Create the guest path here; the binding shadows it once proot starts.
[ -n "$PRIVATE_DIR" ] && mkdir -p "$LOCAL/sandbox$PRIVATE_DIR" 2>/dev/null

set -A ARGS -- "${ARGS[@]}" -b "$LOCAL/sandbox/tmp:/dev/shm"

# User-defined binds from the Custom Binds setting (CUSTOM_BINDS env var,
# newline-separated entries of "outside" or "outside:inside"). Sources that
# do not exist are skipped, matching bind_if_exists behavior above.
# Kept last so custom binds match getDefaultBindings() ordering in sandboxProcess.kt.
while IFS= read -r user_bind || [ -n "$user_bind" ]; do
  [ -n "$user_bind" ] && bind_if_exists "$user_bind"
done <<__CUSTOM_BINDS__
$CUSTOM_BINDS
__CUSTOM_BINDS__

set -A ARGS -- "${ARGS[@]}" -r "$LOCAL/sandbox" -0 --link2symlink --sysvipc -L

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

if [ "${SHELL_BIN##*/}" = bash ]; then
  if [ $# -gt 0 ]; then
    exec "$PROOT" "${ARGS[@]}" "$SHELL_BIN" --rcfile "$INIT" -i -c "$*"
  else
    exec "$PROOT" "${ARGS[@]}" "$SHELL_BIN" --rcfile "$INIT" -i
  fi
elif [ $# -gt 0 ]; then
  exec "$PROOT" "${ARGS[@]}" "$SHELL_BIN" -c "$*"
else
  exec "$PROOT" "${ARGS[@]}" "$SHELL_BIN" -i
fi
