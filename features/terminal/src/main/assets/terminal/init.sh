# shellcheck disable=SC2034
force_color_prompt=yes
shopt -s checkwinsize

export PATH=/bin:/sbin:/usr/bin:/usr/sbin:/usr/games:/usr/local/bin:/usr/local/sbin:$LOCAL/bin:$PATH
export SHELL="${DEFAULT_SHELL:-bash}"

# Debian helpers (utils.sh refuses to run inside the Android shell).
export TERMINAL_MODE=debian
source "$LOCAL/bin/utils"

# Configure the base system before anything reads users or runs apt. Older
# installs can have a setup marker despite incomplete account files or /tmp.
if [ ! -f /var/lib/dpkg/.xyz-configured ] \
    || ! grep -q '^root:[^:]*:0:0:' /etc/passwd 2>/dev/null \
    || ! grep -q '^root:[^:]*:0:' /etc/group 2>/dev/null \
    || ! grep -q '^_apt:' /etc/passwd 2>/dev/null \
    || [ ! -k /tmp ]; then
    bash "$LOCAL/bin/setup-base"
fi

if [ -f "$LOCAL/.sandbox_degraded" ]; then
    warn "Running in degraded mode. Some features may not work. Please reinstall the terminal"
fi

# Follow the device timezone when the app exports one (Debian defaults to UTC).
# Skip the `ln` exec when the link already points at the right zone: execs are
# the expensive part under proot, and this runs on every session start.
if [ -n "${TZ:-}" ] && [ -e "/usr/share/zoneinfo/$TZ" ] && ! [ /etc/localtime -ef "/usr/share/zoneinfo/$TZ" ]; then
    ln -snf "/usr/share/zoneinfo/$TZ" /etc/localtime
fi


if [[ -f ~/.bashrc ]]; then
    # shellcheck disable=SC1090
    source ~/.bashrc
fi

# Keep core Debian commands available if a user's .bashrc replaces PATH.
export PATH="/bin:/sbin:/usr/bin:/usr/sbin:/usr/games:/usr/local/bin:/usr/local/sbin:$LOCAL/bin:${PATH:-}"

# Show debian@xyz instead of user@host; custom prompts without \u@\h are kept.
PS1="${PS1//\\u@\\h/debian@xyz}"

# Starship prompt (installed in the rootfs) with the bundled compact config:
# single line, ASCII only, so missing Nerd Font glyphs cannot leave gaps.
# A user's own config ($STARSHIP_CONFIG or ~/.config/starship.toml) wins.
if command -v starship >/dev/null 2>&1; then
    if [ -z "${STARSHIP_CONFIG:-}" ] && [ ! -f "$HOME/.config/starship.toml" ]; then
        export STARSHIP_CONFIG="$LOCAL/bin/starship.toml"
    fi
    eval "$(starship init bash)"
else
    warn "Starship is missing. Install it with apt-get install starship"
fi

alias ls='ls --color=auto'
alias grep='grep --color=auto'
alias egrep='egrep --color=auto'
alias fgrep='fgrep --color=auto'
alias pkg='apt-get'
if ! command -v apt >/dev/null 2>&1 && command -v apt-get >/dev/null 2>&1; then
    alias apt='apt-get'
fi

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

# shellcheck disable=SC2164
cd "$WKDIR" || cd $HOME
