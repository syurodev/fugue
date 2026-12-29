#!/usr/bin/env bash
# release.sh <directory>: makes the GitHub release of the tag $TAG from the four
# package files of version $VERSION in the directory, with SHA256SUMS. A version
# with a suffix (-beta.1) is a pre-release; one without, and a release candidate
# (-rc.1), is left as a draft for the owner to publish. A tag that has a release
# already, published or draft, is refused: a release is never overwritten. So is
# a tag that no longer names the commit that was built ($GITHUB_SHA). Needs gh
# (GH_TOKEN, GH_REPO) and git.
set -euo pipefail

die() {
    echo "error: $*" >&2
    exit 1
}

[ $# -eq 1 ] || die "usage: release.sh <directory>"
: "${TAG:?}" "${VERSION:?}" "${GH_REPO:?}" "${GITHUB_SHA:?}"
[ "$TAG" = "v$VERSION" ] || die "the tag is not the version"
cd "$1"
files=(
    "fugue-desktop_${VERSION}_amd64.deb"
    "Fugue-$VERSION-linux-x86_64.tar.gz"
    "Fugue-$VERSION-arm64.dmg"
    "Fugue-$VERSION-arm64-mac.zip"
)
for file in "${files[@]}"; do
    [ -s "$file" ] || die "$file is missing"
done

# Listed, not asked for by tag: a failed request must not read as "none".
tags=$(gh api "repos/$GH_REPO/releases" --paginate --jq '.[].tag_name')
if grep -qxF -- "$TAG" <<<"$tags"; then
    die "there is a release of $TAG already"
fi

# A Mac without coreutils has shasum, which writes the same lines.
if command -v sha256sum >/dev/null; then
    sha256sum -- "${files[@]}" >SHA256SUMS
else
    shasum -a 256 -- "${files[@]}" >SHA256SUMS
fi
cat SHA256SUMS

case $VERSION in
    *-rc.*) state=(--draft --prerelease) ;;
    *-*) state=(--prerelease) ;;
    *) state=(--draft) ;;
esac
args=("${state[@]}" --verify-tag --title "$TAG" --generate-notes)
previous=$(git describe --tags --abbrev=0 --match 'v*' "$TAG^" 2>/dev/null || true)
if [ -n "$previous" ]; then
    args+=(--notes-start-tag "$previous")
fi
notes="Native desktop client with the Rust host. Files: Linux x86_64 \`.deb\` and \`.tar.gz\` (glibc 2.35 or newer),
macOS Apple silicon \`.dmg\` and \`-mac.zip\`, and \`SHA256SUMS\` for all four.

**Linux:** \`sudo apt install ./fugue-desktop_${VERSION}_amd64.deb\`, or unpack the archive and run \`fugue\` in it.

**macOS:** the app is signed ad hoc and not notarised, so macOS blocks it the first time. Move \`Fugue.app\` to
\`/Applications\`, open it once, then choose System Settings, Privacy & Security, **Open Anyway**; or run
\`xattr -dr com.apple.quarantine /Applications/Fugue.app\`."
# Asked for last: the files are of the commit this run built.
tagged=$(gh api "repos/$GH_REPO/commits/refs/tags/$TAG" --jq .sha)
[ "$tagged" = "$GITHUB_SHA" ] || die "$TAG names another commit than the one built"
gh release create "$TAG" "${args[@]}" --notes "$notes" "${files[@]}" SHA256SUMS
