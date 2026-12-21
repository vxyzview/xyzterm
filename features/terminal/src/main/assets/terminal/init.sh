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
    current_tz=
    [ -r /etc/timezone ] && current_tz=$(< /etc/timezone)
    if [ "$current_tz" != "$TZ" ]; then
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

# Prompt: xyz@localhost:<dir>> with the name in bold green, the directory in blue
# and ">" green on success / red on failure - the same look as the bundled
# starship config, drawn purely in bash. Starship is a multi-MB binary that
# would run on every prompt; under proot that is the dominant per-command lag,
# so it is only started when the user brings their own config
# ($STARSHIP_CONFIG or ~/.config/starship.toml).
if command -v starship >/dev/null 2>&1 &&
    { [ -n "${STARSHIP_CONFIG:-}" ] || [ -f "$HOME/.config/starship.toml" ]; }; then
    eval "$(starship init bash)"
else
    # Both PS1 values stay literal: assembling one from variables leaves a
    # stray \001 marker in the prompt output.
    xyz_prompt() {
        if [ $? -eq 0 ]; then
            PS1='\[\e[1;32m\]xyz@localhost\[\e[0m\]:\[\e[1;34m\]\w\[\e[0m\]\[\e[1;32m\]>\[\e[0m\] '
        else
            PS1='\[\e[1;32m\]xyz@localhost\[\e[0m\]:\[\e[1;34m\]\w\[\e[0m\]\[\e[1;31m\]>\[\e[0m\] '
        fi
    }
    PROMPT_COMMAND=xyz_prompt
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
