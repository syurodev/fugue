#!/usr/bin/env bash
# check.sh <version> <directory of build.sh>: what a release package must hold,
# that no program needs a newer glibc than 2.35 (Ubuntu 22.04) or a library the
# .deb does not depend on, and that the host names this version.
set -euo pipefail
# shellcheck source=packaging/common.sh
. "$(dirname "$0")/../common.sh"
# shellcheck source=packaging/linux/libraries.sh
. "$(dirname "$0")/libraries.sh"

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
    needed=$(objdump -p "$work/$name/$program" | awk '$1 == "NEEDED" { print $2 }')
    [ -n "$needed" ] || die "$program: no linked library found"
    check_needed "$(dpkg-deb -f "$deb" Depends)" "$needed" || die "$program links a library it may not"
done
said=$("$work/$name/fugue-hostd" --version)
[ "$said" = "fugue-hostd rust-$version" ] || die "the host says '$said'"
dpkg-deb -c "$deb"
dpkg-deb -f "$deb"
tar -tzvf "$out/$name.tar.gz"
