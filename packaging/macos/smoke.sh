#!/usr/bin/env bash
# smoke.sh <Fugue .dmg>: copies the app from the image to /Applications and
# opens it as Finder does, on the real data directory, which must not exist:
# for a throwaway machine (CI) only. Waits for the host and the accepted client,
# ends both, starts the bridge once, removes the app and the data directory. It signals only the processes it started.
set -euo pipefail

die() {
    echo "error: $*" >&2
    exit 1
}

[ $# -eq 1 ] || die "usage: smoke.sh <dmg>"
[ "${CI:-}" = true ] || die "this writes to /Applications, the shell's profile and the real data directory: CI only"
dmg=$1
app=/Applications/Fugue.app
data="$HOME/Library/Application Support/Fugue"
[ ! -e "$app" ] || die "$app exists"
[ ! -e "$data" ] || die "$data exists"

work=$(mktemp -d)
# Replaced below, once there is more to undo than this directory.
trap 'rm -rf -- "$work"' EXIT
marker=$work/from-the-login-shell
mkdir "$marker"
# The app asks the user's own shell: its login profile gets the marker.
shell=$(dscl . -read "/Users/$(id -un)" UserShell | awk '{ print $2 }')
case $shell in
    */zsh) profile=$HOME/.zprofile ;;
    */bash)
        # The first of these that exists is the one bash reads.
        profile=$HOME/.profile
        for file in "$HOME/.bash_profile" "$HOME/.bash_login"; do
            if [ -e "$file" ]; then
                profile=$file
                break
            fi
        done
        ;;
    *) die "no profile is known for the shell $shell" ;;
esac
saved=$work/profile
client='' host='' mounted='' copied='' opened=''

alive() {
    [ -n "$1" ] && kill -0 "$1" 2>/dev/null
}

cleanup() {
    status=$?
    if [ $status -ne 0 ]; then
        # Nothing here may end the trap: what follows restores the machine.
        echo "--- host logs" && cat "$data"/logs/host-*.log 2>/dev/null || true
        echo "--- crash reports" && ls "$HOME/Library/Logs/DiagnosticReports" 2>/dev/null || true
    fi
    # A host may run although the client was not found: host.json of this run
    # names it.
    if [ -z "$host" ] && [ -n "$opened" ] && [ -s "$data/host.json" ]; then
        local named
        # A host that ends removes the file: nothing here may end the trap.
        named=$(sed -n 's/.*"pid":\([0-9]*\).*/\1/p' "$data/host.json" 2>/dev/null || true)
        case $(ps -ww -o command= -p "${named:-0}" 2>/dev/null || true) in
            "$app/Contents/MacOS/fugue-hostd serve"*) host=$named ;;
        esac
    fi
    local pid
    for pid in "$client" "$host"; do
        if alive "$pid"; then kill -KILL "$pid" 2>/dev/null || true; fi
    done
    if [ -n "$mounted" ]; then hdiutil detach "$work/mnt" >/dev/null || true; fi
    if [ -n "$copied" ]; then rm -rf -- "$app"; fi
    # It did not exist before: the tests that follow on this machine start clean.
    if [ -n "$opened" ]; then rm -rf -- "$data"; fi
    if [ -e "$saved" ]; then cp "$saved" "$profile"; else rm -f -- "$profile"; fi
    rm -rf -- "$work"
    exit $status
}
if [ -e "$profile" ]; then cp "$profile" "$saved"; fi
trap cleanup EXIT
# Finder gives a process a bare PATH: the app must ask the login shell.
echo "export PATH=\"$marker:\$PATH\"" >>"$profile"

wait_for() {
    local end=$((SECONDS + $1)) what=$2
    shift 2
    until "$@"; do
        [ $SECONDS -lt $end ] || die "timed out waiting for $what"
        sleep 0.5
    done
}
gone() {
    ! alive "$1"
}

hdiutil attach -nobrowse -readonly -mountpoint "$work/mnt" "$dmg" >/dev/null
mounted=1
copied=1
ditto "$work/mnt/Fugue.app" "$app"
hdiutil detach "$work/mnt" >/dev/null
mounted=''

opened=1
open -n "$app"
find_client() {
    client=$(pgrep -f "^$app/Contents/MacOS/fugue-desktop-gpui" | head -n 1 || true)
    [ -n "$client" ]
}
accepted() {
    grep -qs 'client hello accepted' "$data"/logs/host-*.log
}
wait_for 60 "the client" find_client
wait_for 120 "host.json" test -s "$data/host.json"
host=$(sed -n 's/.*"pid":\([0-9]*\).*/\1/p' "$data/host.json")
[ -n "$host" ] || die "host.json names no process"
wait_for 60 "the accepted client" accepted
sleep 10
alive "$client" || die "the client ended"
alive "$host" || die "the host ended"
command=$(ps -ww -o command= -p "$host")
case $command in
    "$app/Contents/MacOS/fugue-hostd serve"*) ;;
    *) die "the running host is not the packaged fugue-hostd: $command" ;;
esac
# -E adds the environment; it is not printed.
grep -qF -- "$marker" <<<"$(ps -E -ww -o command= -p "$host")" || die "the host did not get the PATH of the login shell"
echo "opened app, host and accepted client: ok"

kill -TERM "$client"
wait_for 20 "the client to end" gone "$client"
kill -TERM "$host" 2>/dev/null || true
wait_for 60 "the host to end" gone "$host"
grep -qs 'fugue-hostd stopped' "$data"/logs/host-*.log || die "the host did not stop cleanly"
echo "clean end: ok"

# The bridge starts: without arguments it says how it is called and exits 2.
status=0
said=$(env -i "$app/Contents/MacOS/fugue-mcp-bridge" 2>&1) || status=$?
[[ $status -eq 2 && $said == *"usage: fugue-mcp-bridge"* ]] || die "the bridge did not start: $status $said"
echo "bridge: ok"
