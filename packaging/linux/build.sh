#!/usr/bin/env bash
# build.sh <version> <output directory>: the Linux x86_64 packages of this
# checkout, fugue-desktop_<v>_amd64.deb and Fugue-<v>-linux-x86_64.tar.gz.
# The programs need the glibc of the machine that builds them or newer: releases
# are built on Ubuntu 22.04 (check.sh). Needs cargo, jq, dpkg-deb and the
# development packages GPUI links (docs/release.md).
set -euo pipefail
umask 022
# shellcheck source=packaging/common.sh
. "$(dirname "$0")/../common.sh"

[ $# -eq 2 ] || die "usage: build.sh <version> <output directory>"
version=$1
check_version "$version"
[ "$(uname -s)-$(uname -m)" = Linux-x86_64 ] || die "this builds on Linux x86_64"
need cargo jq dpkg-deb md5sum tar gzip
mkdir -p "$2"
out=$(cd "$2" && pwd)
work=$(mktemp -d "$out/.build.XXXXXX")
trap 'rm -rf -- "$work"' EXIT
chmod 755 "$work"

# Linuxbrew's pkg-config cannot see the system libraries gpui links.
if [ -z "${PKG_CONFIG:-}" ] && [ -x /usr/bin/pkg-config ]; then
    export PKG_CONFIG=/usr/bin/pkg-config
fi

name=Fugue-$version-linux-x86_64
tree=$work/$name
mkdir "$tree"
build_programs "$version" "$tree"
write_licences "$tree/THIRD-PARTY-LICENSES.txt"
write_version "$version" "$tree/VERSION"
install -m 644 "$root/LICENSE" "$tree/LICENSE"
install -m 755 "$root/packaging/linux/fugue" "$tree/fugue"
tar -C "$work" --owner=0 --group=0 --sort=name -czf "$out/$name.tar.gz" "$name"

deb=$work/deb
mkdir "$deb"
install -d "$deb"/{DEBIAN,opt/Fugue,usr/share/applications,usr/share/doc/fugue-desktop}
for program in fugue "${programs[@]}"; do
    install -m 755 "$tree/$program" "$deb/opt/Fugue/"
done
install -m 644 "$tree/VERSION" "$deb/opt/Fugue/"
{
    printf 'Fugue is distributed under this licence. Third-party licences: THIRD-PARTY-LICENSES.txt.gz\n\n'
    cat "$tree/LICENSE"
} >"$deb/usr/share/doc/fugue-desktop/copyright"
gzip -9n <"$tree/THIRD-PARTY-LICENSES.txt" >"$deb/usr/share/doc/fugue-desktop/THIRD-PARTY-LICENSES.txt.gz"
install -m 644 "$root/packaging/linux/fugue-desktop.desktop" "$deb/usr/share/applications/"
for size in 16 24 32 48 64 128 256 512; do
    install -D -m 644 "$root/brand/app-icon/linux/${size}x$size/fugue.png" \
        "$deb/usr/share/icons/hicolor/${size}x$size/apps/fugue-desktop.png"
done
install -m 755 "$root/packaging/linux/postinst" "$root/packaging/linux/postrm" "$deb/DEBIAN/"

# Debian sorts `~` before the release: 0.0.1~beta.1 is older than 0.0.1.
tilde='~'
cat >"$deb/DEBIAN/control" <<CONTROL
Package: fugue-desktop
Version: ${version/-/$tilde}
Architecture: amd64
Maintainer: Fugue
Installed-Size: $(du -sk --exclude=DEBIAN "$deb" | cut -f1)
Depends: libc6 (>= 2.35), libgcc-s1, libfontconfig1, libfreetype6, libxcb1, libxkbcommon0, libxkbcommon-x11-0, libwayland-client0, libvulkan1
Recommends: git, mesa-vulkan-drivers, hicolor-icon-theme
Section: devel
Priority: optional
Homepage: https://github.com/syurodev/fugue
Description: Fugue desktop client (GPUI) with the Rust host
 Native client for coding agent sessions.
CONTROL
(cd "$deb" && find opt usr -type f -print0 | sort -z | xargs -0 md5sum >DEBIAN/md5sums)
dpkg-deb --root-owner-group -Zzstd -b "$deb" "$out/fugue-desktop_${version}_amd64.deb"
ls -l "$out"
