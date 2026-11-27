#!/bin/sh
# Installer for the Claude Code skill `minimal-terminal-config`.
# Written by minimal-terminal to ~/.config/minimal-terminal/scripts/ and run in a terminal tab
# (first launch, or menu "Install Claude Code Skill..."). Do not edit: it is rewritten by the app.
#
# This is only a thin front end. Copying, content hashing, the "never overwrite / respect deletion"
# rules and the state file all live in the binary: `$MINIMAL_TERMINAL_BIN config skill ...`.
#
# usage: claude-skill-install.sh [--manual]
#   (default)  first-launch question. n = ask again after 7 days, never = never ask again.
#   --manual   from the menu: asks y/n but never touches the recorded "n"/"never" answer.
# Non-interactive (stdin is not a terminal): does nothing, exit 0.

manual=0
[ "$1" = "--manual" ] && manual=1

# Not a terminal: never prompt, never install.
[ -t 0 ] || exit 0

bin=${MINIMAL_TERMINAL_BIN:-minimal-terminal}
if ! "$bin" config skill path >/dev/null 2>&1; then
    echo "minimal-terminal command not found (set MINIMAL_TERMINAL_BIN)." >&2
    exit 1
fi
dir=$("$bin" config skill path)

pause() {
    printf '\nPress Enter to close this tab. '
    read -r _
}

state=$("$bin" config skill status 2>/dev/null | sed -n 's/^state: //p')
if [ "$state" = installed ]; then
    echo "The Claude Code skill is already installed and up to date:"
    echo "  $dir"
    pause
    exit 0
fi

echo "== Claude Code skill: minimal-terminal-config =="
echo
echo "Install a Claude Code skill that lets Claude change minimal-terminal's settings"
echo "(config.yaml, themes, keybindings, startup layout, ...) for you."
echo
echo "  skill      minimal-terminal-config"
echo "  location   $dir"
echo
echo "  - The files are written by minimal-terminal; nothing else in ~/.claude is touched."
echo "  - If you edit the skill, minimal-terminal will never overwrite it."
echo "  - When minimal-terminal is updated, an unedited skill is updated with it."
echo "  - To remove it: $bin config skill uninstall   (or just delete the directory)."
echo

if [ "$manual" = 1 ]; then
    printf 'Install now? [y]es / [n]o: '
else
    printf 'Install now? [y]es / [n]o (ask again in 7 days) / [N]ever ask again: '
fi
read -r answer || exit 0

case $answer in
    y | Y | yes | YES | Yes)
        echo
        if "$bin" config skill install; then
            echo
            echo "Done. In Claude Code, ask e.g. \"make minimal-terminal translucent\"."
        else
            echo
            echo "Not installed (see the message above)." >&2
        fi
        pause
        ;;
    N | never | Never | NEVER)
        if [ "$manual" = 1 ]; then
            echo "Skipped."
        else
            "$bin" config skill decline --never && echo "OK. You will not be asked again. (Install later: $bin config skill install)"
        fi
        pause
        ;;
    *)
        if [ "$manual" = 1 ]; then
            echo "Skipped."
        else
            "$bin" config skill decline && echo "OK. You will be asked again in 7 days."
        fi
        pause
        ;;
esac
exit 0
