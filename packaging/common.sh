# shellcheck shell=bash
# Sourced by the build.sh of each system: the release build of the three
# programs, the licence file and the VERSION file. Bash 3.2 (macOS) or newer.

root=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
# shellcheck disable=SC2034 # read by the scripts that source this file
programs=(fugue-desktop-gpui fugue-hostd fugue-mcp-bridge)

die() {
    echo "error: $*" >&2
    exit 1
}

need() {
    local tool
    for tool in "$@"; do
        command -v "$tool" >/dev/null 2>&1 || die "$tool is not installed"
    done
}

# check_version <version>: the form version.sh prints.
check_version() {
    [[ $1 =~ ^[0-9]+\.[0-9]+\.[0-9]+(-(alpha|beta|rc|dev)\.[0-9a-f]+)?$ ]] || die "'$1' is not a version"
}

target_dir() {
    (cd "$root/$1" && cargo metadata --locked --no-deps --format-version 1 | jq -r .target_directory)
}

# The paths of the build machine (a home directory names a person) are replaced
# in what the compilers record. rustc takes the last prefix that matches.
remap_paths() {
    local cargo_home=${CARGO_HOME:-$HOME/.cargo} flag sep
    sep=$(printf '\037')
    flag="--remap-path-prefix=$HOME=/home"
    flag+="$sep--remap-path-prefix=$cargo_home=/cargo"
    flag+="$sep--remap-path-prefix=$root=/fugue"
    export CARGO_ENCODED_RUSTFLAGS=$flag
    # C compilers read a space-separated list, so only paths without one.
    case "$HOME$cargo_home$root" in
        *' '*) ;;
        *) export CFLAGS="${CFLAGS:-} -ffile-prefix-map=$HOME=/home -ffile-prefix-map=$cargo_home=/cargo -ffile-prefix-map=$root=/fugue" ;;
    esac
}

# home_paths <program>: the paths under the home directory that a program
# holds, without the one no flag reaches: the Metal compiler records where
# gpui's build script compiled its shaders, under the target directory.
home_paths() {
    # Only grep may find nothing: a program that cannot be read is not clean.
    (
        set -o pipefail
        LC_ALL=C strings -a "$1" | { grep -F -- "$HOME/" || true; } |
            { grep -vE -- '/build/gpui_platform_apple[-/]' || true; } | LC_ALL=C sort -u
    )
}

# build_programs <version> <destination>: builds and copies the three programs.
# The client is built without `dev-host`, so it knows no path of a repository.
build_programs() {
    local version=$1 dest=$2 client core program found
    need cargo jq strings
    remap_paths
    (cd "$root/desktop-gpui" && cargo build --release --locked --no-default-features -p fugue-app)
    (cd "$root/core" && FUGUE_BUILD_VERSION=$version cargo build --release --locked -p fugue-hostd -p fugue-mcp-bridge)
    client=$(target_dir desktop-gpui)
    core=$(target_dir core)
    install -m 755 "$client/release/fugue-desktop-gpui" "$dest/"
    install -m 755 "$core/release/fugue-hostd" "$core/release/fugue-mcp-bridge" "$dest/"
    for program in "${programs[@]}"; do
        found=$(home_paths "$dest/$program")
        if [ -n "$found" ]; then
            head -n 20 <<<"$found" | cut -c1-200 >&2
            die "$program holds a path under the home directory of this machine"
        fi
    done
}

# licence_files <directory>: the licence files a crate ships, in any case of
# letters (some ship a lowercase `license`).
licence_files() {
    find "$1" -maxdepth 1 -type f \( -iname 'licen[sc]e*' -o -iname 'copying*' -o -iname 'notice*' \) | LC_ALL=C sort
}

# write_licences <file>: every third-party crate of the two workspaces for this
# target with the licence files it ships, then the licences of the bundled fonts.
write_licences() {
    local out=$1 target workspace name version licence repository manifest file
    target=$(cd "$root/core" && rustc -vV | sed -n 's/^host: //p')
    {
        echo "Third-party crates of this build, with the licence files they ship."
        for workspace in desktop-gpui core; do
            (cd "$root/$workspace" && cargo metadata --locked --format-version 1 --filter-platform "$target")
        done | jq -rs '[.[].packages[] | select(.source != null)] | unique_by([.name, .version]) | .[]
            | [.name, .version, (.license // "see file"), (.repository // "-"), .manifest_path] | @tsv' |
            while IFS=$'\t' read -r name version licence repository manifest; do
                printf '\n==== %s %s (%s) %s\n' "$name" "$version" "$licence" "$repository"
                licence_files "${manifest%/*}" | while IFS= read -r file; do
                    printf -- '-- %s\n' "${file##*/}"
                    cat "$file"
                    echo
                done
            done
        for file in "$root"/desktop/src/kit/fonts/*-OFL.txt; do
            printf '\n==== bundled font: %s\n' "${file##*/}"
            cat "$file"
        done
    } >"$out"
}

# write_version <version> <file>
write_version() {
    local commit
    commit=$(git -C "$root" rev-parse HEAD)
    printf 'Fugue %s\ncommit %s\n' "$1" "$commit" >"$2"
}
