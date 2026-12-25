#!/bin/sh
# Stands in for `systemd-run --user --scope` in the tests of fugue-process: writes what the host
# reads about the new scope under the fake roots, then execs the command in place.
# FAKE_OLD_SYSTEMD=expands|literal stands in for one without --expand-environment, and FAKE_FAIL
# names a file that makes every run fail while it exists.
[ -n "$FAKE_FAIL" ] && [ -e "$FAKE_FAIL" ] && exit 1
given=$(printf '%s\n' "$@")
unit=
while [ "$#" -gt 0 ]; do
  case "$1" in
    --unit=*) unit=${1#--unit=} ;;
    --expand-environment=*) [ -n "$FAKE_OLD_SYSTEMD" ] && exit 1 ;;
    --) shift; break ;;
  esac
  shift
done
[ -n "$XDG_RUNTIME_DIR" ] || exit 1
[ "$*" = true ] && exit 0
if [ "$1" = /bin/echo ]; then
  [ "$FAKE_OLD_SYSTEMD" = expands ] && { echo '$'; exit 0; }
  exec "$@"
fi
uid=$(id -u)
manager="user.slice/user-$uid.slice/user@$uid.service"
scope="$FAKE_CGROUP_ROOT/$manager/app.slice/$unit"
# A real systemd-run refuses a unit whose scope still has processes.
[ -n "$FAKE_REFUSE_EXISTING_UNIT" ] && [ -d "$scope" ] && exit 1
mkdir -p "$scope" "$FAKE_PROC_ROOT/$$" || exit 1
printf '%s\n' "$$" >"$scope/cgroup.procs"
printf 'populated 1\nfrozen 0\n' >"$scope/cgroup.events"
printf '%s (vendor) S 1 %s %s 0 -1 4194304 0 0 0 0 0 0 0 0 20 0 1 0 98765 0 0\n' "$$" "$$" "$$" >"$FAKE_PROC_ROOT/$$/stat"
line=${FAKE_PROC_CGROUP_OVERRIDE:-"0::/$manager/app.slice/$unit"}
printf '%s\n' "$line" >"$FAKE_PROC_ROOT/$$/cgroup.tmp"
mv "$FAKE_PROC_ROOT/$$/cgroup.tmp" "$FAKE_PROC_ROOT/$$/cgroup"
printf '%s\n' "$given" >"$FAKE_PROC_ROOT/args"
if [ "$FAKE_OLD_SYSTEMD" = expands ]; then
  left=$#
  while [ "$left" -gt 0 ]; do
    argument=$(printf '%s' "$1" | sed 's/[$][$]/$/g')
    shift
    set -- "$@" "$argument"
    left=$((left - 1))
  done
fi
exec "$@"
