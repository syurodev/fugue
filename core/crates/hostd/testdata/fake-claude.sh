#!/bin/sh
# Stands in for the Claude CLI in the tests of fugue-hostd. It runs only against a home made for a
# test: without the marker, such as against a real home, it does nothing.
[ -n "$HOME" ] && [ -e "$HOME/.fake-claude-home" ] || exit 97
# A test that made this file wants a CLI that only SIGKILL ends.
[ -e "$HOME/stubborn" ] && trap '' INT TERM
case "$1 $2" in
"--version ")
    echo "9.9.9 (Claude Code)"
    ;;
"auth status")
    echo run >>"$HOME/status-runs"
    echo "$$" >"$HOME/status.pid"
    # A test that made this pipe holds the command until it writes to it.
    if [ -p "$HOME/status-gate" ]; then read -r _ <"$HOME/status-gate"; fi
    if [ -e "$HOME/logged-in" ]; then
        echo '{"loggedIn":true,"email":"someone@example.com"}'
    else
        echo '{"loggedIn":false}'
        exit 1
    fi
    ;;
"auth login")
    echo "$$" >"$HOME/login.pid"
    # A test that made this pipe holds the prompt until it writes to it.
    if [ -p "$HOME/prompt-gate" ]; then read -r _ <"$HOME/prompt-gate"; fi
    echo 'Open https://example.test/oauth?a=1&b=2 and paste the code'
    while read -r code; do
        case "$code" in
        good-code)
            : >"$HOME/logged-in"
            exit 0
            ;;
        bad-code) exit 1 ;;
        *) echo 'try again' >&2 ;;
        esac
    done
    ;;
*)
    exit 64
    ;;
esac
