# Marks prompts and commands for ottertty with OSC 133.
# Based on Ghostty's fish integration, which started as a copy of kitty's.
# Copyright Kovid Goyal and the Ghostty contributors. GPLv3.
#
# fish reads this file because XDG_DATA_DIRS contains its folder.

if set -q OTTERTTY_XDG_DIR
    if set -q XDG_DATA_DIRS
        set --function --path dirs "$XDG_DATA_DIRS"
        if set --function i (contains --index -- "$OTTERTTY_XDG_DIR" $dirs)
            set --erase --function dirs[$i]
        end
        if set -q dirs[1]
            set --global --export --unpath XDG_DATA_DIRS "$dirs"
        else
            set --erase --global XDG_DATA_DIRS
        end
    end
    set --erase OTTERTTY_XDG_DIR
end

status --is-interactive; or exit 0

function __ottertty_init --on-event fish_prompt
    functions --erase __ottertty_init
    # What only this shell knows, so that text from elsewhere can't pose as a typed command.
    set --global __ottertty_token "$OSC7577_TOKEN"
    # fish 4 marks prompts and commands by itself, but without our token.
    set --global __ottertty_marks 1
    string match -qr '^[0-3]\.' -- "$version"; or set --erase --global __ottertty_marks

    function __ottertty_prompt --on-event fish_prompt
        set -q __ottertty_marks; and printf '\e]133;A\a'
    end
    function __ottertty_preexec --on-event fish_preexec
        set --function url ''
        if test -n "$__ottertty_token"; and test (string length -- "$argv[1]") -le 2000
            set url ";cmdline_url=$__ottertty_token%20"(string escape --style=url -- "$argv[1]")
        end
        printf '\e]133;C%s\a' "$url"
    end
    function __ottertty_postexec --on-event fish_postexec
        set --function code $status
        # Next fish may mark a missing newline, which B keeps out of the command's output.
        printf '\e]133;D;%s;err=%s\a\e]133;B\a' $code "$__ottertty_token"
    end
    # Tells ottertty that this shell is ready.
    printf '\e]133;D;;err=%s\a' "$__ottertty_token"
    set -q __ottertty_marks; and printf '\e]133;A\a'
end
