#!/bin/bash
# The build only runs debootstrap's first stage, so packages arrive unpacked and
# there is no /etc/passwd. Finish the second stage here, once, inside proot.
export DEBIAN_FRONTEND=noninteractive
MARK=/var/lib/dpkg/.xyz-configured
LOG=/var/log/xyz-setup.log

# Several sessions can start at once; only one may run dpkg.
exec 9>/var/lib/dpkg/.xyz-lock
flock 9
[ -f "$MARK" ] && exit 0

echo "Finishing first-time Debian setup (runs once)..."

# Same order as debootstrap: users and groups must exist before base-files.
[ -s /etc/passwd ] || cp /usr/share/base-passwd/passwd.master /etc/passwd
[ -s /etc/group ] || cp /usr/share/base-passwd/group.master /etc/group
[ -e /usr/bin/awk ] || ln -s mawk /usr/bin/awk

# Some builds shipped maintainer scripts without the exec bit; debconf needs it.
# One batched chmod instead of one exec per script: under proot every exec is
# expensive and there are hundreds of them.
find /var/lib/dpkg/info -maxdepth 1 -type f \
    \( -name '*.config' -o -name '*.preinst' -o -name '*.postinst' -o -name '*.prerm' -o -name '*.postrm' \) \
    -exec chmod +x {} +

# proot cannot really drop privileges, so apt downloads as root.
mkdir -p /etc/apt/apt.conf.d /etc/tmpfiles.d
echo 'APT::Sandbox::User "root";' > /etc/apt/apt.conf.d/99xyz-sandbox

# Follow the device timezone instead of asking: tzdata's debconf questions are
# preseeded from $TZ (exported by the app) so the upgrade never blocks on the
# interactive city picker. Only a real zone with an area/zone split is used.
if [ -n "${TZ:-}" ] && [ -e "/usr/share/zoneinfo/$TZ" ] && [ "${TZ#*/}" != "$TZ" ]; then
    area=${TZ%%/*}
    zone=${TZ#*/}
    if command -v debconf-set-selections >/dev/null 2>&1; then
        printf 'tzdata tzdata/Areas select %s\ntzdata tzdata/Zones/%s select %s\n' \
            "$area" "$area" "$zone" | debconf-set-selections
    fi
fi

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
# Stream dpkg's "Setting up ..." lines so the session shows progress while it
# runs, and keep the full log for the failure summary below.
dpkg --configure -a 2>&1 | tee "$LOG"
if [ "${PIPESTATUS[0]}" -eq 0 ]; then
    touch "$MARK"
    echo "Setup complete."
else
    tail -n 20 "$LOG"
    echo "Setup failed. Full log: $LOG (it will retry in the next session)"
    exit 1
fi
