#!/bin/bash
# The build only runs debootstrap's first stage, so packages arrive unpacked and
# there is no /etc/passwd. Finish the second stage here, once, inside proot.
export DEBIAN_FRONTEND=noninteractive
MARK=/var/lib/dpkg/.xyz-configured
LOG=/var/log/xyz-setup.log

# Several sessions can start at once; only one may run dpkg.
exec 9>/var/lib/dpkg/.xyz-lock
flock 9

ensure_master_entries() {
    local master="$1" target="$2" line name
    [ -e "$target" ] || : > "$target" || return 1
    [ -s "$master" ] || return 0
    if [ ! -s "$target" ]; then
        cp "$master" "$target"
        return
    fi

    while IFS= read -r line || [ -n "$line" ]; do
        case "$line" in ''|'#'*) continue ;; esac
        name=${line%%:*}
        if ! grep -q "^${name}:" "$target"; then
            printf '%s\n' "$line" >> "$target"
        fi
    done < "$master"
}

ensure_root_record() {
    local target="$1" master="$2" kind="$3" line name password uid gid rest root_line
    while IFS= read -r line || [ -n "$line" ]; do
        IFS=: read -r name password uid gid rest <<< "$line"
        if [ "$name" = root ] && [ "$uid" = 0 ] && { [ "$kind" = group ] || [ "$gid" = 0 ]; }; then
            return 0
        fi
    done < "$target"

    if [ -r "$master" ]; then
        while IFS= read -r line || [ -n "$line" ]; do
            if [ "${line%%:*}" = root ]; then
                root_line=$line
                break
            fi
        done < "$master"
    fi
    if [ -z "$root_line" ]; then
        case "$kind" in
            passwd) root_line='root:x:0:0:root:/root:/bin/bash' ;;
            group) root_line='root:x:0:' ;;
            *) return 1 ;;
        esac
    fi

    {
        printf '%s\n' "$root_line"
        while IFS= read -r line || [ -n "$line" ]; do
            [ "${line%%:*}" = root ] || printf '%s\n' "$line"
        done < "$target"
    } > "$target.xyzterm"
    chmod 644 "$target.xyzterm"
    mv "$target.xyzterm" "$target"
}

ensure_apt_user() {
    local master=/usr/share/base-passwd/passwd.master line
    if grep -q '^_apt:' /etc/passwd 2>/dev/null; then
        return 0
    fi

    if [ -r "$master" ]; then
        while IFS= read -r line || [ -n "$line" ]; do
            if [ "${line%%:*}" = _apt ]; then
                printf '%s\n' "$line" >> /etc/passwd
                return 0
            fi
        done < "$master"
    fi

    # Keep apt's configured sandbox account resolvable even if the package
    # master files were lost along with /etc/passwd.
    printf '\n_apt:x:42:65534::/nonexistent:/usr/sbin/nologin\n' >> /etc/passwd
}

# Restore Debian's base users/groups even when an older setup left nonempty but
# incomplete files. Keep existing local records and add only missing names.
ensure_master_entries /usr/share/base-passwd/passwd.master /etc/passwd
ensure_master_entries /usr/share/base-passwd/group.master /etc/group
if ! ensure_root_record /etc/passwd /usr/share/base-passwd/passwd.master passwd \
    || ! ensure_root_record /etc/group /usr/share/base-passwd/group.master group \
    || ! ensure_apt_user \
    || ! grep -q '^root:[^:]*:0:0:' /etc/passwd \
    || ! grep -q '^root:[^:]*:0:' /etc/group \
    || ! grep -q '^_apt:' /etc/passwd; then
    echo "Unable to restore Debian root and _apt accounts; check /etc/passwd, /etc/group, and base-passwd files."
    exit 1
fi

# The rootfs manifest carries rwx permissions but not the sticky bit on /tmp.
mkdir -p /tmp
chmod 1777 /tmp

# proot cannot really drop privileges, so apt downloads as root. Recreate this
# even for an install with an existing setup marker.
mkdir -p /etc/apt/apt.conf.d /etc/tmpfiles.d
echo 'APT::Sandbox::User "root";' > /etc/apt/apt.conf.d/99xyz-sandbox

# A previous setup may have left the marker without a resolvable root account.
[ -f "$MARK" ] && exit 0

echo "Finishing first-time Debian setup (runs once)..."

[ -e /usr/bin/awk ] || ln -s mawk /usr/bin/awk

# Some builds shipped maintainer scripts without the exec bit; debconf needs it.
for script in /var/lib/dpkg/info/*.{config,preinst,postinst,prerm,postrm}; do
    [ -f "$script" ] && chmod +x "$script"
done

# Earlier builds shipped systemd units with the exec bit set.
[ -d /usr/lib/systemd/system ] &&
    find /usr/lib/systemd/system -type f -perm /111 -exec chmod a-x {} +

# Android filesystems reject journald's nodatacow attribute.
ln -sf /dev/null /etc/tmpfiles.d/journal-nocow.conf
# Debian's legacy.conf repeats a /run/lock line that another file already has.
[ -f /usr/lib/tmpfiles.d/legacy.conf ] &&
    sed '/^[dDL][+!]* *\/run\/lock[[:space:]]/d' /usr/lib/tmpfiles.d/legacy.conf > /etc/tmpfiles.d/legacy.conf

# These two fail harmlessly if already configured; "-a" decides success.
{
    dpkg --force-depends --configure base-passwd
    dpkg --force-depends --configure base-files
} >/dev/null 2>&1
if dpkg --configure -a >"$LOG" 2>&1; then
    touch "$MARK"
    echo "Setup complete."
else
    tail -n 20 "$LOG"
    echo "Setup failed. Full log: $LOG (it will retry in the next session)"
    exit 1
fi
