#!/usr/bin/env bash
# check.sh <version> <directory of build.sh>: the zip and the image hold a
# Fugue.app whose signature verifies, with the three programs for arm64.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
# shellcheck source=packaging/common.sh
. "$here/../common.sh"
# shellcheck source=packaging/macos/common.sh
. "$here/common.sh"

[ $# -eq 2 ] || die "usage: check.sh <version> <directory>"
version=$1
check_version "$version"
out=$(cd "$2" && pwd)
work=$(mktemp -d)
mounted=''
cleanup() {
    if [ -n "$mounted" ]; then hdiutil detach "$work/mnt" >/dev/null || true; fi
    rm -rf -- "$work"
}
trap cleanup EXIT

check_app() {
    local app=$1 program info file got linked
    codesign --verify --deep --strict --verbose=2 "$app"
    for program in "${programs[@]}"; do
        file=$app/Contents/MacOS/$program
        codesign --verify --strict "$file"
        info=$(codesign --display --verbose=2 "$file" 2>&1)
        grep -q 'Signature=adhoc' <<<"$info" || die "$program is not signed ad hoc"
        ! grep -q 'flags=.*runtime' <<<"$info" || die "$program has the hardened runtime"
        [ "$(lipo -archs "$file")" = arm64 ] || die "$program is not arm64"
        got=$(vtool -show-build "$file" | awk '$1 == "minos" { print $2; exit }')
        [ -n "$got" ] || die "$program names no minimum macOS"
        [ "$(printf '%s\n%s\n' "$got" "$macos_min" | sort -V | tail -n 1)" = "$macos_min" ] ||
            die "$program needs macOS $got"
        linked=$(otool -L "$file") || die "$program: its libraries cannot be listed"
        system_libraries_only "$linked" || die "$program links a library macOS lacks"
    done
    for file in LICENSE THIRD-PARTY-LICENSES.txt VERSION fugue.icns; do
        [ -s "$app/Contents/Resources/$file" ] || die "the app lacks $file"
    done
    grep -qxF "Fugue $version" "$app/Contents/Resources/VERSION" || die "VERSION does not name $version"
    for key in CFBundleShortVersionString="$(bundle_version "$version")" CFBundleVersion="$(bundle_version "$version")" CFBundleIdentifier=dev.fugue.desktop CFBundleName=Fugue LSMinimumSystemVersion="$macos_min"; do
        got=$(/usr/libexec/PlistBuddy -c "Print :${key%%=*}" "$app/Contents/Info.plist")
        [ "$got" = "${key#*=}" ] || die "${key%%=*} is $got"
    done
}

ditto -x -k "$out/Fugue-$version-arm64-mac.zip" "$work/zip"
check_app "$work/zip/Fugue.app"
hdiutil verify "$out/Fugue-$version-arm64.dmg"
hdiutil attach -nobrowse -readonly -mountpoint "$work/mnt" "$out/Fugue-$version-arm64.dmg" >/dev/null
mounted=1
check_app "$work/mnt/Fugue.app"
said=$("$work/zip/Fugue.app/Contents/MacOS/fugue-hostd" --version)
[ "$said" = "fugue-hostd rust-$version" ] || die "the host says '$said'"
cat "$work/zip/Fugue.app/Contents/Info.plist"
