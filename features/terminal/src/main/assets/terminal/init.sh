# shellcheck disable=SC2034
force_color_prompt=yes
shopt -s checkwinsize

export PATH=/bin:/sbin:/usr/bin:/usr/sbin:/usr/games:/usr/local/bin:/usr/local/sbin:$LOCAL/bin:$PATH
export SHELL="${DEFAULT_SHELL:-bash}"

# archm helpers (utils.sh refuses to run inside the Android shell).
export TERMINAL_MODE=archm
source "$LOCAL/bin/utils"

if [ -f "$LOCAL/.sandbox_degraded" ]; then
    warn "Running in degraded mode. Some features may not work. Please reinstall the terminal"
fi

# Follow the device timezone when the app exports one (archm defaults to UTC).
# Skip the `ln` exec when the link already points at the right zone: execs are
# the expensive part under proot, and this runs on every session start.
if [ -n "${TZ:-}" ] && [ -e "/usr/share/zoneinfo/$TZ" ] && ! [ /etc/localtime -ef "/usr/share/zoneinfo/$TZ" ]; then
    ln -snf "/usr/share/zoneinfo/$TZ" /etc/localtime
fi


if [[ -f ~/.bashrc ]]; then
    # shellcheck disable=SC1090
    source ~/.bashrc
fi

# Keep archm's native prompt from /etc/bash.bashrc (root@archm). The shell is
# the product; no branded PS1 override here.


alias ls='ls --color=auto'
alias grep='grep --color=auto'
alias egrep='egrep --color=auto'
alias fgrep='fgrep --color=auto'
alias pkg='pacman'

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
cd "$WKDIR" || cd "$HOME"

# Enable programmable completion if available (bash)
if [ -n "$BASH_VERSION" ]; then
  if [ -r /usr/share/bash-completion/bash_completion ]; then
    # shellcheck disable=SC1091
    . /usr/share/bash-completion/bash_completion
  elif [ -r /etc/bash_completion ]; then
    # shellcheck disable=SC1091
    . /etc/bash_completion
  fi
fi
