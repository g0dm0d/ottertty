# Marks prompts and commands for ottertty with OSC 133.
# Based on Ghostty's bash integration, parts of which come from kitty.
# Copyright Kovid Goyal and the Ghostty contributors. GPLv3.
#
# bash reads this file through ENV because it was started in POSIX mode, the only way to load
# something without touching the user's files. The normal startup is made up for here.

if [[ $- != *i* ]]; then builtin return; fi
if [ -n "$OTTERTTY_BASH" ]; then
  builtin unset ENV OTTERTTY_BASH
  builtin set +o posix
  builtin shopt -u inherit_errexit 2>/dev/null
  if [[ -n "$OTTERTTY_BASH_HISTFILE" ]]; then
    builtin export -n HISTFILE
    builtin unset OTTERTTY_BASH_HISTFILE
  fi
  if builtin shopt -q login_shell; then
    [ -r /etc/profile ] && builtin source /etc/profile
    for __ottertty_file in "$HOME/.bash_profile" "$HOME/.bash_login" "$HOME/.profile"; do
      [ -r "$__ottertty_file" ] && { builtin source "$__ottertty_file"; builtin break; }
    done
    builtin unset __ottertty_file
  fi
fi

if (( BASH_VERSINFO[0] > 4 || (BASH_VERSINFO[0] == 4 && BASH_VERSINFO[1] >= 4) )); then
  # 1: a command runs. 0: it doesn't.
  __ottertty_state=0
  # What only this shell knows, so that text from elsewhere can't pose as a typed command.
  __ottertty_token="$OSC7577_TOKEN"

  __ottertty_preexec() {
    builtin local line url="" c i LC_ALL=C
    line=$(HISTTIMEFORMAT='' builtin history 1)
    # No new entry: bash was told not to keep this command, so we don't know it.
    if [[ "$line" == "$__ottertty_last" ]]; then line=""; fi
    line="${line#*[[:digit:]][* ] }"
    if [[ -n "$__ottertty_token" ]] && (( ${#line} <= 2000 )); then
      for (( i = 0; i < ${#line}; i++ )); do
        c="${line:i:1}"
        case "$c" in
          [a-zA-Z0-9/._-]) url+="$c" ;;
          *) builtin printf -v c '%d' "'$c"; builtin printf -v c '%%%02X' "$(( c & 255 ))"; url+="$c" ;;
        esac
      done
      url=";cmdline_url=$__ottertty_token%20$url"
    fi
    builtin printf '\e]133;C%s\a' "$url"
  }

  __ottertty_precmd() {
    # Without a code if nothing ran. The token says that it really was this shell.
    builtin local code="$1"
    if [[ "$__ottertty_state" != 1 ]]; then code=""; fi
    builtin printf '\e]133;D;%s;err=%s\a' "$code" "$__ottertty_token"
    # Marks that are still there are ours; a theme that sets the prompt again gets new ones.
    if [[ "$PS1" != *'133;P;k=i'* ]]; then
      PS1='\[\e]133;P;k=i\a\]'"$PS1"'\[\e]133;B\a\]'
    fi
    if [[ "$PS2" != *'133;P;k=s'* ]]; then
      PS2='\[\e]133;P;k=s\a\]'"$PS2"'\[\e]133;B\a\]'
    fi
    # PS0 is shown before a command runs. The assignment has to happen in this shell, and an
    # index of an array is computed here, while what it prints is empty.
    if [[ "$PS0" != *__ottertty_preexec* ]]; then
      PS0+='$(__ottertty_preexec >/dev/tty)${PS0:$((__ottertty_state=1,0)):0}'
    fi
    builtin printf '\e]133;A\a'
    __ottertty_state=0
    __ottertty_last=$(LC_ALL=C HISTTIMEFORMAT='' builtin history 1)
  }

  __ottertty_status() { __ottertty_code=$?; builtin return "$__ottertty_code"; }

  # First to keep the exit code, last to see the final prompt.
  if [[ $(builtin declare -p PROMPT_COMMAND 2>/dev/null) == "declare -a"* ]]; then
    PROMPT_COMMAND=(__ottertty_status "${PROMPT_COMMAND[@]}" '__ottertty_precmd "$__ottertty_code" 2>/dev/null')
  else
    PROMPT_COMMAND="__ottertty_status"$'\n'"${PROMPT_COMMAND}"$'\n''__ottertty_precmd "$__ottertty_code" 2>/dev/null'
  fi
fi
