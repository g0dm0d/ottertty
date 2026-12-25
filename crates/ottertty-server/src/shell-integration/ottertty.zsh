# Marks prompts and commands for ottertty with OSC 133.
# Based on Ghostty's zsh integration, which started as a copy of kitty's.
# Copyright Kovid Goyal and the Ghostty contributors. GPLv3.

'builtin' 'typeset' '-ag' precmd_functions
# After the user's startup files, so that their themes are there already.
precmd_functions+=(_ottertty_init)

_ottertty_init() {
    builtin emulate -L zsh -o no_warn_create_global -o no_aliases
    precmd_functions=(${precmd_functions:#_ottertty_init})
    builtin unfunction _ottertty_init
    builtin autoload -Uz is-at-least && is-at-least 5.1 || builtin return 0

    # 1: a command runs. 0: it doesn't.
    builtin typeset -gi _ottertty_state=0
    # Before the precmd functions zsh may mark a missing newline with its %. B keeps that out
    # of the command's output.
    if [[ -n ${PROMPT_EOL_MARK-default} ]]; then
        builtin typeset -g PROMPT_EOL_MARK=$'%{\e]133;B\a%}'${PROMPT_EOL_MARK-'%B%S%#%s%b'}
    fi
    # What only this shell knows, so that text from elsewhere can't pose as a typed command.
    builtin typeset -g _ottertty_token=${OSC7577_TOKEN-}
    # The terminal, even while the output goes elsewhere. Not inherited by programs.
    builtin typeset -gi _ottertty_fd=1
    {
        builtin zmodload zsh/system && builtin sysopen -o cloexec -wu _ottertty_fd -- $TTY
    } 2>/dev/null || (( _ottertty_fd = 1 ))

    _ottertty_precmd() {
        builtin local -i code=$?
        builtin emulate -L zsh -o no_warn_create_global -o no_aliases
        # Some plugins call this from the line editor to redraw the prompt.
        builtin zle && builtin return

        # Without a code if nothing ran. The token says that it really was this shell.
        (( _ottertty_state == 1 )) || code=-1
        builtin print -nu $_ottertty_fd '\e]133;D;'${code/#%-1/}';err='$_ottertty_token'\a'
        (( _ottertty_state = 0 ))

        if [[ ! -o prompt_percent || ${precmd_functions[-1]} != _ottertty_precmd ]]; then
            # A later hook may set the prompt, so this time the mark goes before it.
            precmd_functions=(${precmd_functions:#_ottertty_precmd} _ottertty_precmd)
            builtin print -nu $_ottertty_fd '\e]133;A\a'
            builtin return
        fi
        # In the prompt itself, so that the marks are there whenever zsh draws it again.
        if [[ -n ${_ottertty_ps1+x} && $PS1 == $_ottertty_marked ]]; then
            PS1=$_ottertty_ps1 PS2=$_ottertty_ps2
        fi
        builtin typeset -g _ottertty_ps1=$PS1 _ottertty_ps2=$PS2
        builtin local a=$'%{\e]133;A\a%}' b=$'%{\e]133;B\a%}' more=$'%{\e]133;P;k=s\a%}'
        # A % at the end would join the mark that follows.
        [[ $PS1 == *[^%]% || $PS1 == % ]] && PS1=$PS1%
        [[ $PS2 == *[^%]% || $PS2 == % ]] && PS2=$PS2%
        PS1=$a$PS1$b PS2=$more$PS2$b
        builtin typeset -g _ottertty_marked=$PS1
    }

    _ottertty_preexec() {
        builtin emulate -L zsh -o no_warn_create_global -o no_aliases -o no_multibyte -o extended_glob
        # Other hooks see the prompt as it was.
        if [[ -n ${_ottertty_ps1+x} && $PS1 == $_ottertty_marked ]]; then
            PS1=$_ottertty_ps1 PS2=$_ottertty_ps2
        fi
        builtin local line=$1 url= c
        if [[ -n $_ottertty_token ]] && (( $#line <= 2000 )); then
            for c in ${(s::)line}; do
                if [[ $c == [a-zA-Z0-9/._-] ]]; then url+=$c; else url+=%${(l:2::0:)$(( [##16] #c ))}; fi
            done
            url=";cmdline_url=$_ottertty_token%20$url"
        fi
        builtin print -rnu $_ottertty_fd -- $'\e]133;C'$url$'\a'
        (( _ottertty_state = 1 ))
    }

    precmd_functions+=(_ottertty_precmd)
    builtin typeset -ag preexec_functions
    preexec_functions+=(_ottertty_preexec)
    _ottertty_precmd
}
