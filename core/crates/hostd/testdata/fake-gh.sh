#!/bin/sh
# A gh that answers from the .fake-gh directory of the repository it runs in, and notes there what
# it was asked. A directory without one is no repository to it.
d=.fake-gh
if [ ! -d "$d" ]; then
  if [ "$1" = auth ]; then exit 0; fi
  echo 'fatal: not a git repository' >&2
  exit 1
fi
# Once: the next call, or the next of a kind, waits until the test releases it. Claimed before the
# call is noted, so that a test that saw the note knows which call holds.
holds=
for what in any "$1-$2"; do
  if [ -f "$d/hold-$what" ]; then
    /bin/rm "$d/hold-$what"
    holds="$holds $what"
  fi
done
echo "$*" >>"$d/calls"
/usr/bin/env >"$d/env"
if [ -f "$d/hang" ]; then
  # Deaf: it notes an interrupt and goes on, and it and its child ignore TERM.
  if [ -f "$d/deaf" ]; then trap 'echo asked >"$d/asked"' INT; trap '' TERM; fi
  /bin/sleep 600 &
  echo $! >"$d/child"
  while ! wait; do :; done
  exit 0
fi
# Once: the next call takes the seconds named, and says when it has ended by itself.
slow() {
  if [ -f "$d/$1" ]; then
    seconds=$(/bin/cat "$d/$1")
    /bin/rm "$d/$1"
    /bin/sleep "$seconds"
    echo done >"$d/finished"
  fi
}
for what in $holds; do
  waited=0
  # Ends by itself after a minute, should the test be gone.
  while [ ! -f "$d/release-$what" ] && [ "$waited" -lt 3000 ]; do
    /bin/sleep 0.02
    waited=$((waited + 1))
  done
done
slow slow
# A repository that only the holder of the token in `private` sees.
case "$1 $2" in
  "pr view"|"pr list"|"repo view")
    # The directory is of another host than the one GH_HOST names.
    if [ -f "$d/other-host" ] && [ -n "${GH_HOST-}" ]; then
      echo 'none of the git remotes configured for this repository correspond to the GH_HOST environment variable.' >&2
      exit 1
    fi
    # The token of another account was taken back.
    if [ -f "$d/revoked" ] && [ -n "${GH_TOKEN-}" ]; then
      echo 'HTTP 401: Bad credentials' >&2
      exit 1
    fi
    # Another account that may not: a restriction of the organisation, or one that lost the repository.
    if [ -n "${GH_TOKEN-}" ]; then
      if [ -f "$d/forbidden" ]; then echo 'HTTP 403: Forbidden' >&2; exit 1; fi
      if [ -f "$d/lost" ]; then echo "GraphQL: Could not resolve to a Repository with the name 'acme/app'. (repository)" >&2; exit 1; fi
    fi
    if [ -f "$d/missing-$3" ]; then
      echo "GraphQL: Could not resolve to a Repository with the name 'acme/gone'. (repository)" >&2
      exit 1
    fi
    if [ -f "$d/private" ] && [ "${GH_TOKEN-}${GH_ENTERPRISE_TOKEN-}" != "$(/bin/cat "$d/private")" ]; then
      echo "GraphQL: Could not resolve to a Repository with the name 'acme/app'. (repository)" >&2
      exit 1
    fi ;;
esac
case "$1 $2" in
  "auth token")
    token="$d/token-${4#--user=}"
    if [ -f "$token" ]; then /bin/cat "$token"; else echo 'no oauth token found' >&2; exit 1; fi ;;
  "auth status")
    if [ "${3#--hostname=}" != "$3" ]; then
      if [ -f "$d/list-broken" ]; then echo 'HTTP 502' >&2; exit 1; fi
      if [ -f "$d/old-gh" ]; then echo 'unknown flag: --json' >&2; exit 1; fi
      if [ -f "$d/accounts.json" ]; then /bin/cat "$d/accounts.json"; else echo '{"hosts":{}}'; fi
      exit 0
    fi
    if [ -f "$d/auth-killed" ]; then kill -KILL $$; fi
    if [ "$3" = --active ]; then
      if [ -f "$d/old-gh" ]; then echo 'unknown flag: --json' >&2; exit 1; fi
      if [ -f "$d/auth.json" ]; then /bin/cat "$d/auth.json"
      elif [ -f "$d/logged-out" ]; then echo '{"hosts":{}}'
      else echo '{"hosts":{"github.com":[{"state":"success","active":true}]}}'; fi
      exit 0
    fi
    if [ -f "$d/logged-out" ]; then echo 'You are not logged into any GitHub hosts.' >&2; exit 1; fi
    exit 0 ;;
  "pr list")
    slow slow-list
    case "$4" in
      --head=*)
        name="head-$(printf '%s' "${4#--head=}" | /usr/bin/tr / _)"
        fewer=${5#--limit=}
        case "$5" in --limit=*) ;; *) fewer= ;; esac ;;
      *)
        name=list
        fewer=${4#--limit=}
        if [ "$fewer" = 100 ]; then fewer=; fi ;;
    esac
    answer="$d/$name.json"
    case " $* " in *" --author=@me "*) if [ -f "$d/$name-mine.json" ]; then answer="$d/$name-mine.json"; fi ;; esac
    if [ -n "$fewer" ] && [ -f "$d/$name-$fewer.json" ]; then answer="$d/$name-$fewer.json"; fi
    if [ -f "$d/broken" ]; then echo 'ghp_leaked_in_stderr' >&2; exit 1; fi
    if [ -f "$d/endless" ]; then
      /usr/bin/head -c 2000000 /dev/zero | /usr/bin/tr '\0' x
      exec /bin/sleep 600
    fi
    if [ -f "$answer" ]; then /bin/cat "$answer"; else echo '[]'; fi
    if [ -f "$d/killed" ]; then kill -KILL $$; fi ;;
  "pr view")
    slow slow-view
    if [ -f "$d/huge-view" ]; then
      /usr/bin/head -c 2000000 /dev/zero | /usr/bin/tr '\0' x
      exit 0
    fi
    if [ -f "$d/broken" ]; then echo 'ghp_leaked_in_stderr' >&2; exit 1; fi
    if [ -f "$d/no-repository" ]; then echo "GraphQL: Could not resolve to a Repository with the name 'acme/app'. (repository)" >&2; exit 1; fi
    if [ -f "$d/view-$3.json" ]; then /bin/cat "$d/view-$3.json"
    elif [ -f "$d/no-request-$3" ]; then echo "GraphQL: Could not resolve to a PullRequest with the number of $3. (repository.pullRequest)" >&2; exit 1
    else echo 'HTTP 502' >&2; exit 1; fi ;;
  "repo view")
    if [ -f "$d/elsewhere" ]; then echo 'none of the git remotes configured for this repository point to a known GitHub host' >&2; exit 1; fi
    if [ -f "$d/broken" ]; then exit 1; fi
    echo '{"defaultBranchRef":{"name":"trunk"}}' ;;
  *) exit 2 ;;
esac
