# shellcheck shell=bash
# Sourced by check.sh: the libraries a program may link, each with the package
# that brings it. A library that is not here, or whose package the .deb does not
# name, fails the check. (libvulkan1 is loaded at run time, so it is not linked.)

# package_of <soname>
package_of() {
    case $1 in
        libc.so.6 | libm.so.6 | libdl.so.2 | libpthread.so.0 | librt.so.1 | ld-linux-x86-64.so.2) echo libc6 ;;
        libgcc_s.so.1) echo libgcc-s1 ;;
        libfontconfig.so.1) echo libfontconfig1 ;;
        libfreetype.so.6) echo libfreetype6 ;;
        libxcb.so.1) echo libxcb1 ;;
        libxkbcommon.so.0) echo libxkbcommon0 ;;
        libxkbcommon-x11.so.0) echo libxkbcommon-x11-0 ;;
        libwayland-client.so.0) echo libwayland-client0 ;;
        *) return 1 ;;
    esac
}

# check_needed <Depends of the package> <sonames, one a line>
check_needed() {
    local depends=", $1," soname package bad=0
    while IFS= read -r soname; do
        if ! package=$(package_of "$soname"); then
            echo "not an allowed library: $soname" >&2
            bad=1
        elif [[ $depends != *", $package,"* && $depends != *", $package ("* ]]; then
            echo "$soname needs $package, which Depends lacks" >&2
            bad=1
        fi
    done <<<"$2"
    return $bad
}
