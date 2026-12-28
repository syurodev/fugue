#!/usr/bin/env bash
# smoke.sh tar|deb <package>: starts the packaged app once on empty data, as a
# launcher does (no variable of Fugue, a bare PATH), under Xvfb: the window, the
# host, the accepted client, a clean end, and the bridge. `deb` installs the
# package first and removes it after, with sudo: for a throwaway machine (CI)
# only.
# Needs Xvfb, xwininfo and a Vulkan driver (mesa-vulkan-drivers). It signals
# only the processes it started. Pixels are not looked at: with software Vulkan
# on 22.04 the window is black.
set -euo pipefail
umask 022

die() {
    echo "error: $*" >&2
    exit 1
}

[ $# -eq 2 ] || die "usage: smoke.sh tar|deb <package>"
kind=$1
package=$(readlink -f "$2")
[ -f "$package" ] || die "no package $2"
[ "$kind" != deb ] || [ "${CI:-}" = true ] || die "deb installs and removes a package with sudo: CI only"
for tool in Xvfb xwininfo; do
    command -v "$tool" >/dev/null || die "$tool is not installed"
done

work=$(mktemp -d /tmp/fugue-smoke.XXXXXX)
home=$work/home
data=$home/.config/Fugue
marker=$work/from-the-login-shell
mkdir -m 700 "$home" "$work/run"
mkdir "$marker"
# A launcher's PATH lacks what the login shell adds; the app must ask the shell.
echo "PATH=\"$marker:\$PATH\"" >"$home/.profile"
client='' host='' xvfb='' dir='' installed_here=''

alive() {
    [ -n "$1" ] && kill -0 "$1" 2>/dev/null
}

cleanup() {
    status=$?
    if [ $status -ne 0 ]; then
        # Nothing here may end the trap: the processes are still to be ended.
        echo "--- client output" && cat "$work/client.log" 2>/dev/null || true
        echo "--- host logs" && cat "$data"/logs/host-*.log 2>/dev/null || true
        # The app refuses a host under a directory that others may write to.
        echo "--- directories of the host" && ls -ld / /opt "${dir:-/opt/Fugue}" 2>/dev/null || true
    fi
    # A host may run although its window never came: host.json of this run's
    # own home names it.
    if [ -z "$host" ] && [ -s "$data/host.json" ]; then
        local named
        # A host that ends removes the file: nothing here may end the trap.
        named=$(sed -n 's/.*"pid":\([0-9]*\).*/\1/p' "$data/host.json" 2>/dev/null || true)
        if [ -n "$named" ] && [ "$(readlink "/proc/$named/exe" 2>/dev/null)" = "$dir/fugue-hostd" ]; then
            host=$named
        fi
    fi
    local pid
    for pid in "$client" "$host" "$xvfb"; do
        if alive "$pid"; then kill -KILL "$pid" 2>/dev/null || true; fi
    done
    if [ -n "$installed_here" ]; then sudo apt-get remove -y fugue-desktop >/dev/null || true; fi
    rm -rf -- "$work"
    exit $status
}
trap cleanup EXIT

# wait_for <seconds> <what> <command...>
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

case $kind in
    tar)
        tar -C "$work" -xzf "$package"
        dir=$(echo "$work"/Fugue-*-linux-x86_64)
        launch=$dir/fugue
        ;;
    deb)
        [ ! -e /opt/Fugue ] || die "Fugue is installed already"
        # A GitHub runner leaves /opt writable by everybody, which no desktop
        # system does; the app rightly refuses to start a host under it.
        sudo chmod go-w /opt
        installed_here=1
        sudo apt-get install -y --no-install-recommends "$package"
        dir=/opt/Fugue
        # What the application menu runs.
        launch=$(sed -n 's/^Exec=//p' /usr/share/applications/fugue-desktop.desktop)
        [ -L /usr/bin/fugue-desktop ] || die "no fugue-desktop on PATH"
        if command -v desktop-file-validate >/dev/null; then
            desktop-file-validate /usr/share/applications/fugue-desktop.desktop
        fi
        ;;
    *) die "the kind is tar or deb" ;;
esac

exec 3>"$work/display"
Xvfb -displayfd 3 -screen 0 1400x900x24 >"$work/xvfb.log" 2>&1 &
xvfb=$!
exec 3>&-
wait_for 20 "Xvfb" test -s "$work/display"
display=:$(cat "$work/display")

env -i HOME="$home" PATH=/usr/bin:/bin DISPLAY="$display" XDG_RUNTIME_DIR="$work/run" LANG=C.UTF-8 \
    "$launch" >"$work/client.log" 2>&1 &
client=$!

window() {
    grep -q '"Fugue' <<<"$(xwininfo -display "$display" -root -tree)"
}
accepted() {
    grep -qs 'client hello accepted' "$data"/logs/host-*.log
}
wait_for 60 "the window titled Fugue" window
wait_for 60 "host.json" test -s "$data/host.json"
host=$(sed -n 's/.*"pid":\([0-9]*\).*/\1/p' "$data/host.json")
[ -n "$host" ] || die "host.json names no process"
wait_for 60 "the accepted client" accepted
sleep 10
alive "$client" || die "the client ended"
alive "$host" || die "the host ended"
[ "$(readlink "/proc/$host/exe")" = "$dir/fugue-hostd" ] || die "the running host is not the packaged fugue-hostd"
grep -qF -- "$marker" <<<"$(tr '\0' '\n' <"/proc/$host/environ" | grep '^PATH=')" ||
    die "the host did not get the PATH of the login shell"
echo "window, host and accepted client: ok"

kill -TERM "$client"
wait_for 20 "the client to end" gone "$client"
kill -TERM "$host" 2>/dev/null || true
wait_for 60 "the host to end" gone "$host"
grep -qs 'fugue-hostd stopped' "$data"/logs/host-*.log || die "the host did not stop cleanly"
if grep -i 'panicked' "$work/client.log" "$data"/logs/host-*.log; then die "a program panicked"; fi
echo "clean end: ok"

# The bridge starts: without arguments it says how it is called and exits 2.
status=0
said=$(env -i "$dir/fugue-mcp-bridge" 2>&1) || status=$?
[[ $status -eq 2 && $said == *"usage: fugue-mcp-bridge"* ]] || die "the bridge did not start: $status $said"
echo "bridge: ok"

if [ "$kind" = deb ]; then
    installed=$(dpkg -L fugue-desktop)
    sudo apt-get remove -y fugue-desktop
    installed_here=''
    left=0
    while IFS= read -r path; do
        # Directories shared with other packages stay; Fugue's own must not.
        if [ -d "$path" ] && [ ! -L "$path" ]; then
            case $path in */Fugue | */Fugue/* | */fugue-desktop) ;; *) continue ;; esac
        fi
        if [ -e "$path" ] || [ -L "$path" ]; then
            echo "left behind: $path" >&2
            left=1
        fi
    done <<<"$installed"
    for path in /opt/Fugue /usr/bin/fugue-desktop; do
        if [ -e "$path" ] || [ -L "$path" ]; then
            echo "left behind: $path" >&2
            left=1
        fi
    done
    [ $left -eq 0 ] || die "the removal left files"
    echo "removal: ok"
fi
