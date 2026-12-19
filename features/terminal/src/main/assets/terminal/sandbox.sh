# shellcheck disable=SC2034
force_color_prompt=yes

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

set -A ARGS -- "${ARGS[@]}" -b "$LOCAL/sandbox/tmp:/dev/shm"

# User-defined binds are newline-separated entries of "outside" or
# "outside:inside". Avoid a here-document: Android's /system/bin/sh creates a
# temporary file for it under /data/local, which app processes cannot write.
# Parameter expansion keeps spaces in bind paths intact and runs in this shell
# so additions to ARGS are preserved.
custom_bind_newline='
'
remaining_custom_binds=$CUSTOM_BINDS
while [ -n "$remaining_custom_binds" ]; do
  user_bind=${remaining_custom_binds%%"$custom_bind_newline"*}
  if [ "$user_bind" = "$remaining_custom_binds" ]; then
    remaining_custom_binds=
  else
    remaining_custom_binds=${remaining_custom_binds#*"$custom_bind_newline"}
  fi
  [ -n "$user_bind" ] && bind_if_exists "$user_bind"
done
unset custom_bind_newline remaining_custom_binds user_bind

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

# A selected shell may not be installed; never strand a session in exec failure.
if [ ! -e "$LOCAL/sandbox$SHELL_BIN" ] && [ ! -L "$LOCAL/sandbox$SHELL_BIN" ]; then
  SHELL_BIN=/bin/bash
fi

# Debian commands must resolve in the guest during setup-base as well as in
# the eventual interactive shell.
export PATH="/bin:/sbin:/usr/bin:/usr/sbin:/usr/games:/usr/local/bin:/usr/local/sbin:$LOCAL/bin:${PATH:-}"

# Repair an incomplete Debian bootstrap before the selected guest shell starts.
# Bash's rcfile keeps a second guard for shells started outside this launcher.
if {
  [ ! -f "$LOCAL/sandbox/var/lib/dpkg/.xyz-configured" ] \
    || ! grep -q '^root:[^:]*:0:0:' "$LOCAL/sandbox/etc/passwd" 2>/dev/null \
    || ! grep -q '^root:[^:]*:0:' "$LOCAL/sandbox/etc/group" 2>/dev/null \
    || ! grep -q '^_apt:' "$LOCAL/sandbox/etc/passwd" 2>/dev/null \
    || [ ! -k "$LOCAL/sandbox/tmp" ]
}; then
  if ! "$PROOT" "${ARGS[@]}" /bin/bash "$LOCAL/bin/setup-base"; then
    echo "Debian setup failed. Check /var/log/xyz-setup.log and start a new session after fixing the error."
    exit 1
  fi
fi

if [ "${SHELL_BIN##*/}" = bash ]; then
  if [ $# -gt 0 ]; then
    exec "$PROOT" "${ARGS[@]}" "$SHELL_BIN" --rcfile "$LOCAL/bin/init" -i -c "$*"
  else
    exec "$PROOT" "${ARGS[@]}" "$SHELL_BIN" --rcfile "$LOCAL/bin/init" -i
  fi
elif [ $# -gt 0 ]; then
  exec "$PROOT" "${ARGS[@]}" "$SHELL_BIN" -c "$*"
else
  exec "$PROOT" "${ARGS[@]}" "$SHELL_BIN" -i
fi
