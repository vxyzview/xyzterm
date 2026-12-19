# shellcheck disable=SC2034
force_color_prompt=yes
shopt -s checkwinsize

export PATH=/bin:/sbin:/usr/bin:/usr/sbin:/usr/games:/usr/local/bin:/usr/local/sbin:$LOCAL/bin:$PATH
export SHELL="${DEFAULT_SHELL:-bash}"

# The base rootfs ships neither a dialog-like program nor Term::ReadLine, so
# debconf tries Dialog, then Readline and prints a wall of errors before using
# Teletype anyway. Ask for Teletype up front instead; an installed dialog
# program still wins.
if [ -z "${DEBIAN_FRONTEND:-}" ] &&
    ! command -v whiptail >/dev/null 2>&1 && ! command -v dialog >/dev/null 2>&1; then
    export DEBIAN_FRONTEND=teletype
fi

# Debian helpers (utils.sh refuses to run inside the Android shell).
export TERMINAL_MODE=debian
source "$LOCAL/bin/utils"

# Configure the base system before anything reads users or runs apt.
[ -f /var/lib/dpkg/.xyz-configured ] || bash "$LOCAL/bin/setup-base"

if [ -f "$LOCAL/.sandbox_degraded" ]; then
    warn "Running in degraded mode. Some features may not work. Please reinstall the terminal"
fi

# Follow the device timezone when the app exports one (Debian defaults to UTC).
# Skip the `ln` exec when the link already points at the right zone: execs are
# the expensive part under proot, and this runs on every session start.
if [ -n "${TZ:-}" ] && [ -e "/usr/share/zoneinfo/$TZ" ]; then
    if [ "$(cat /etc/timezone 2>/dev/null)" != "$TZ" ]; then
        echo "$TZ" > /etc/timezone
        # Keep tzdata's debconf answer in step too, or the next apt upgrade
        # asks for a city interactively (setup-base only preseeded the first run).
        if [ "${TZ#*/}" != "$TZ" ] && command -v debconf-set-selections >/dev/null 2>&1; then
            area=${TZ%%/*}
            zone=${TZ#*/}
            printf 'tzdata tzdata/Areas select %s\ntzdata tzdata/Zones/%s select %s\n' \
                "$area" "$area" "$zone" | debconf-set-selections
        fi
    fi
    if ! [ /etc/localtime -ef "/usr/share/zoneinfo/$TZ" ]; then
        ln -snf "/usr/share/zoneinfo/$TZ" /etc/localtime
    fi
fi

# A fresh install has an empty home: give it Debian's skel .bashrc so
# ~/.bashrc (sourced below) exists like on any normal account.
if [[ ! -e ~/.bashrc && -f /etc/skel/.bashrc ]]; then
    cp /etc/skel/.bashrc ~/.bashrc
fi

if [[ -f ~/.bashrc ]]; then
    # shellcheck disable=SC1090
    source ~/.bashrc
fi

# Show debian@xyz instead of user@host; custom prompts without \u@\h are kept.
# /etc/bash.bashrc normally sets PS1, but an unconfigured rootfs may not have
# one yet: give the substitutions below something to rewrite.
[ -n "${PS1:-}" ] || PS1='\u@\h:\w\$ '
PS1="${PS1//'\u@\h'/debian@xyz}"
# A not-yet-configured rootfs has no /etc/passwd entry for the current uid
# ("I have no name!") and \h is the kernel hostname ("localhost"), so replace
# whatever is left of them too: the identity is always debian@xyz.
PS1="${PS1//'\u'/debian}"
PS1="${PS1//'\h'/xyz}"
PS1="${PS1//'\H'/xyz}"

# Starship prompt (installed in the rootfs) with the bundled compact config:
# single line, ASCII only, so missing Nerd Font glyphs cannot leave gaps.
# A user's own config ($STARSHIP_CONFIG or ~/.config/starship.toml) wins.
if command -v starship >/dev/null 2>&1; then
    if [ -z "${STARSHIP_CONFIG:-}" ] && [ ! -f "$HOME/.config/starship.toml" ]; then
        export STARSHIP_CONFIG="$LOCAL/bin/starship.toml"
    fi
    eval "$(starship init bash)"
fi

alias ls='ls --color=auto'
alias grep='grep --color=auto'
alias egrep='egrep --color=auto'
alias fgrep='fgrep --color=auto'
alias pkg='apt-get'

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

# Start in the requested directory, else in $HOME. An empty WKDIR (one-shot
# commands pass none) must be tested for: `cd ""` succeeds without moving, which
# used to leave the session in / (proot's -w /) instead of $HOME.
if [ -n "${WKDIR:-}" ] && [ -d "$WKDIR" ]; then
    cd "$WKDIR" || cd "$HOME"
else
    cd "$HOME"
fi
