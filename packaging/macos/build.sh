#!/usr/bin/env bash
# build.sh <version> <output directory>: Fugue.app of this checkout for Apple
# silicon, signed ad hoc, as Fugue-<v>-arm64.dmg and Fugue-<v>-arm64-mac.zip.
# Needs cargo, jq, the Xcode command line tools and the Metal compiler.
set -euo pipefail
umask 022
here=$(cd "$(dirname "$0")" && pwd)
# shellcheck source=packaging/common.sh
. "$here/../common.sh"
# shellcheck source=packaging/macos/common.sh
. "$here/common.sh"

[ $# -eq 2 ] || die "usage: build.sh <version> <output directory>"
version=$1
check_version "$version"
[ "$(uname -s)-$(uname -m)" = Darwin-arm64 ] || die "this builds on an Apple silicon Mac"
need cargo jq codesign hdiutil ditto
xcrun -sdk macosx metal --version >/dev/null 2>&1 ||
    die "no Metal compiler: run xcodebuild -downloadComponent MetalToolchain"
export MACOSX_DEPLOYMENT_TARGET=$macos_min
mkdir -p "$2"
out=$(cd "$2" && pwd)
work=$(mktemp -d "$out/.build.XXXXXX")
trap 'rm -rf -- "$work"' EXIT

# The programs lie together: the client starts the host beside itself, and the
# host gives vendor sessions the bridge beside itself. Data files go to
# Resources, where codesign takes them as data.
app=$work/image/Fugue.app
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
build_programs "$version" "$app/Contents/MacOS"
write_licences "$app/Contents/Resources/THIRD-PARTY-LICENSES.txt"
write_version "$version" "$app/Contents/Resources/VERSION"
install -m 644 "$root/LICENSE" "$app/Contents/Resources/LICENSE"
install -m 644 "$root/brand/app-icon/fugue.icns" "$app/Contents/Resources/fugue.icns"
sed -e "s/@VERSION@/$(bundle_version "$version")/g" -e "s/@MACOS_MIN@/$macos_min/g" "$here/Info.plist" >"$app/Contents/Info.plist"
plutil -lint "$app/Contents/Info.plist"

# Ad hoc: there is no Developer ID. No hardened runtime (that is for
# notarisation). Every program first, then the bundle, which seals them.
for program in "${programs[@]}"; do
    codesign --force --sign - --timestamp=none "$app/Contents/MacOS/$program"
done
codesign --force --sign - --timestamp=none "$app"
codesign --verify --deep --strict --verbose=2 "$app"

ditto -c -k --sequesterRsrc --keepParent "$app" "$out/Fugue-$version-arm64-mac.zip"
ln -s /Applications "$work/image/Applications"
# hdiutil fails now and then with "Resource busy" on a loaded machine.
for attempt in 1 2 3; do
    if hdiutil create -volname Fugue -srcfolder "$work/image" -ov -format UDZO "$out/Fugue-$version-arm64.dmg"; then
        break
    fi
    [ "$attempt" -lt 3 ] || die "hdiutil could not make the image"
    sleep 5
done
ls -l "$out"
