# shellcheck shell=bash
# The oldest macOS the app runs on: gpui compiles its Metal shaders for 12.0.
# shellcheck disable=SC2034 # read by the scripts that source this file
macos_min=12.0

# bundle_version <version>: macOS takes three numbers in Info.plist; the full
# version of a package is in its VERSION file.
bundle_version() {
    echo "${1%%-*}"
}
