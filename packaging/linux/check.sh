#!/usr/bin/env bash
# check.sh <version> <directory of build.sh>: what a release package must hold,
# and that no program needs a newer glibc than 2.35 (Ubuntu 22.04).
set -euo pipefail
# shellcheck source=packaging/common.sh
. "$(dirname "$0")/../common.sh"

[ $# -eq 2 ] || die "usage: check.sh <version> <directory>"
version=$1
check_version "$version"
out=$(cd "$2" && pwd)
need dpkg-deb tar objdump
max_glibc=2.35
deb=$out/fugue-desktop_${version}_amd64.deb
name=Fugue-$version-linux-x86_64
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT

tar -C "$work" -xzf "$out/$name.tar.gz"
dpkg-deb -x "$deb" "$work/deb"
for file in fugue "${programs[@]}" VERSION; do
    cmp "$work/$name/$file" "$work/deb/opt/Fugue/$file" || die "$file differs between the packages"
done
for file in LICENSE THIRD-PARTY-LICENSES.txt VERSION; do
    [ -s "$work/$name/$file" ] || die "the archive lacks $file"
done
for file in copyright THIRD-PARTY-LICENSES.txt.gz; do
    [ -s "$work/deb/usr/share/doc/fugue-desktop/$file" ] || die "the .deb lacks $file"
done
grep -qxF "Fugue $version" "$work/$name/VERSION" || die "VERSION does not name $version"
for program in "${programs[@]}"; do
    newest=$(objdump -T "$work/$name/$program" | grep -oE 'GLIBC_[0-9]+(\.[0-9]+)+' | sed 's/^GLIBC_//' | sort -uV | tail -n 1)
    [ -n "$newest" ] || die "$program: no glibc version found"
    echo "$program needs glibc $newest"
    [ "$(printf '%s\n%s\n' "$newest" "$max_glibc" | sort -V | tail -n 1)" = "$max_glibc" ] ||
        die "$program needs glibc $newest, newer than $max_glibc"
done
dpkg-deb -c "$deb"
dpkg-deb -f "$deb"
tar -tzvf "$out/$name.tar.gz"
