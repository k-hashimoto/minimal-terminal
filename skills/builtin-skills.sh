#!/bin/sh
# Terminal front end for the built-in Claude Code skills (menu "Manage Built-in Skills…").
# Written by minimal-terminal to ~/.config/minimal-terminal/scripts/ and run in a terminal tab. Do not
# edit: it is rewritten by the app.
#
# It only lets you tick skills; copying, hashing, the summary / consent step and the "never overwrite
# what is not ours" rules all live in the binary: `$MINIMAL_TERMINAL_BIN skills ...`.
# Non-interactive (stdin is not a terminal): does nothing, exit 0.

[ -t 0 ] || exit 0
bin=${MINIMAL_TERMINAL_BIN:-minimal-terminal}
if ! "$bin" skills list >/dev/null 2>&1; then
    echo "minimal-terminal command not found (set MINIMAL_TERMINAL_BIN)." >&2
    printf 'Press Enter to close this tab. '
    read -r _
    exit 1
fi

list=$("$bin" skills list --tsv)
[ -n "$list" ] || { echo "No built-in skills."; printf 'Press Enter to close this tab. '; read -r _; exit 0; }
n=$(printf '%s\n' "$list" | wc -l | tr -d ' ')
sel=" " # space-separated numbers currently ticked

while :; do
    printf '\033[2J\033[H'
    echo "== Built-in Claude Code skills =="
    echo "Copied to ~/.claude/skills/<name>/ only when you ask. Nothing is installed or updated by itself."
    echo
    i=0
    printf '%s\n' "$list" | while IFS='	' read -r name state version desc; do
        i=$((i + 1))
        case "$sel" in *" $i "*) box="[x]" ;; *) box="[ ]" ;; esac
        printf ' %s %d  %-30s %-17s v%s\n        %s\n' "$box" "$i" "$name" "$state" "$version" "$desc"
    done
    echo
    echo "Tick with a number (again to untick), a = all, c = clear."
    echo "i = Install ticked   u = Update ticked   r = Remove ticked   q = close"
    printf '> '
    read -r cmd || exit 0
    case $cmd in
        q | Q | "") exit 0 ;;
        a) sel=" "; k=1; while [ "$k" -le "$n" ]; do sel="$sel$k "; k=$((k + 1)); done ;;
        c) sel=" " ;;
        [0-9]*)
            for k in $cmd; do
                case $k in *[!0-9]*) continue ;; esac
                [ "$k" -ge 1 ] && [ "$k" -le "$n" ] || continue
                case "$sel" in *" $k "*) sel=$(printf '%s' "$sel" | sed "s/ $k / /") ;; *) sel="$sel$k " ;; esac
            done
            ;;
        i | u | r)
            names=""
            for k in $sel; do
                names="$names $(printf '%s\n' "$list" | sed -n "${k}p" | cut -f1)"
            done
            if [ -z "$names" ]; then
                printf 'Nothing is ticked. Press Enter. '
                read -r _
                continue
            fi
            echo
            case $cmd in
                i) "$bin" skills install $names ;;
                u) "$bin" skills update $names ;;
                r) "$bin" skills uninstall $names ;;
            esac
            printf '\nPress Enter to go back. '
            read -r _
            list=$("$bin" skills list --tsv)
            sel=" "
            ;;
    esac
done
