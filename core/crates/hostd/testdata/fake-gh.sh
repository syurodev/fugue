#!/bin/sh
# A gh that answers from the .fake-gh directory of the repository it runs in, and notes there what
# it was asked. A directory without one is no repository to it.
d=.fake-gh
if [ ! -d "$d" ]; then
  if [ "$1" = auth ]; then exit 0; fi
  echo 'fatal: not a git repository' >&2
  exit 1
fi
echo "$*" >>"$d/calls"
/usr/bin/env >"$d/env"
if [ -f "$d/hang" ]; then
  /bin/sleep 60 &
  echo $! >"$d/child"
  wait
  exit 0
fi
case "$1 $2" in
  "auth status")
    if [ -f "$d/logged-out" ]; then echo 'You are not logged into any GitHub hosts.' >&2; exit 1; fi
    exit 0 ;;
  "pr list")
    case "$4" in
      --head=*) answer="$d/head-$(printf '%s' "${4#--head=}" | /usr/bin/tr / _).json" ;;
      *) answer="$d/list.json" ;;
    esac
    if [ -f "$d/broken" ]; then echo 'ghp_leaked_in_stderr' >&2; exit 1; fi
    if [ -f "$answer" ]; then /bin/cat "$answer"; else echo '[]'; fi ;;
  *) exit 2 ;;
esac
