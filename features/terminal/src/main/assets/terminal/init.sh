# shellcheck disable=SC2034
force_color_prompt=yes
shopt -s checkwinsize

export PATH=/bin:/sbin:/usr/bin:/usr/sbin:/usr/games:/usr/local/bin:/usr/local/sbin:$LOCAL/bin:$PATH
export SHELL="${DEFAULT_SHELL:-bash}"

# Alpine helpers (utils.sh refuses to run inside the Android shell).
export TERMINAL_MODE=alpine
source "$LOCAL/bin/utils"

if [ -f "$LOCAL/.sandbox_degraded" ]; then
    warn "Running in degraded mode. Some features may not work. Please reinstall the terminal"
fi

# Follow the device timezone when the app exports one (Alpine defaults to UTC).
# Skip the `ln` exec when the link already points at the right zone: execs are
# the expensive part under proot, and this runs on every session start.
if [ -n "${TZ:-}" ] && [ -e "/usr/share/zoneinfo/$TZ" ] && ! [ /etc/localtime -ef "/usr/share/zoneinfo/$TZ" ]; then
    ln -snf "/usr/share/zoneinfo/$TZ" /etc/localtime
fi

# pacman under proot. These are patched once per rootfs (marker file below):
#  - DisableSandbox*: pacman >= 7 confines its download process with Landlock
#    and seccomp. Android kernels (this device: 5.4) have no Landlock and proot
#    cannot emulate it, so every sync/install dies with "restricting
#    filesystem access failed".
#  - DownloadUser: the download child setuid()s to `alpm`; under proot's fake
#    root that user switch is pointless and only adds failure modes.
#  - CheckSpace: derives mount points from Android's /proc/mounts, which does
#    not describe the proot rootfs, and aborts with bogus "not enough space".
# Only directives this pacman actually knows are added, so no config warnings.
_xyz_patch_pacman() {
    local conf=/etc/pacman.conf opt
    [[ -w $conf && -x /usr/bin/pacman ]] || return 0
    for opt in DisableSandbox DisableSandboxFilesystem DisableSandboxSyscalls; do
        grep -aqw "$opt" /usr/bin/pacman 2>/dev/null || continue
        grep -q "^$opt" "$conf" || sed -i "/^\[options\]/a $opt" "$conf"
    done
    sed -i -e 's/^DownloadUser/#DownloadUser/' -e 's/^CheckSpace/#CheckSpace/' "$conf"
    : > /etc/.xyzterm-pacman-patched
}
[[ -e /etc/.xyzterm-pacman-patched ]] || _xyz_patch_pacman 2>/dev/null
unset -f _xyz_patch_pacman

# TAB completion for commands such as pacman and git. --rcfile replaces
# /etc/bash.bashrc, which is where Arch normally loads bash-completion.
if ! declare -F _init_completion >/dev/null 2>&1 && [[ -r /usr/share/bash-completion/bash_completion ]]; then
    # shellcheck disable=SC1091
    source /usr/share/bash-completion/bash_completion
fi

if [[ -f ~/.bashrc ]]; then
    # shellcheck disable=SC1090
    source ~/.bashrc
fi

# Starship prompt (installed in the rootfs) with the bundled compact config:
# single line, ASCII only, so missing Nerd Font glyphs cannot leave gaps.
# A user's own config ($STARSHIP_CONFIG or ~/.config/starship.toml) wins.
if command -v starship >/dev/null 2>&1; then
    if [ -z "${STARSHIP_CONFIG:-}" ] && [ ! -f "$HOME/.config/starship.toml" ]; then
        export STARSHIP_CONFIG="$LOCAL/bin/starship.toml"
    fi
    eval "$(starship init bash)"
fi

# Keep Alpine's native prompt. The shell is
# the product; no branded PS1 override here.


alias ls='ls --color=auto'
alias grep='grep --color=auto'
alias egrep='egrep --color=auto'
alias fgrep='fgrep --color=auto'
alias pkg='apk'

# Ring the bell when a command ends so the app can notify the session.
note() {
    "$@"
    local status=$?
    printf '\a' >&2
    return $status
}

if [[ -f /initrc ]]; then
    # shellcheck disable=SC1090
    source /initrc
fi

# Start in the requested directory, else in $HOME. Never rely on the inherited
# cwd: proot starts the guest in "/" (-w /), and an empty WKDIR makes a bare
# `cd ""` succeed without moving, which used to leave sessions sitting in "/".
if [[ -n ${WKDIR:-} && -d $WKDIR ]]; then
    cd "$WKDIR" || cd "$HOME" || cd /
else
    cd "$HOME" 2>/dev/null || cd /
fi
