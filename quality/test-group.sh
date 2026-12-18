#!/usr/bin/env bash
# One shard of the PR test run (docs/quality-gates.md section 6): prints the
# `go test -json` stream of `task test-pkg` for GROUP, so a job can tee it.
#
#   GROUP     rest-1 | rest-2   every package except cmd/fugue and internal/app,
#                               split in two by package
#             e2e               cmd/fugue, the real-host end-to-end tests
#             app-1 .. app-3    the test functions of internal/app, split in
#                               three by name
#   COVERPROFILE  a file name: the shard also writes its cover profile there
#             (-covermode=atomic, with -race and -shuffle=on as always), for
#             `task coverage-merge` to merge; unset writes no profile
#   SELFTESTS true to include the self-tests of quality/ and cmd/fuguegate
#             (false leaves them to the job that runs when their inputs change)
#
# Together the groups run every test function of every package once. The shard
# of a group is decided here and never by a skipped test: a test that is not in
# the shard is not selected, and the three shards of internal/app partition its sorted test names.
set -euo pipefail

group="${GROUP:?GROUP is required}"
selftests="${SELFTESTS:-true}"
module="$(go list -m)"

# shard_run prints the -run pattern of shard $1 of $2 over the test and fuzz
# functions of package $3, taken round-robin from the sorted names.
shard_run() {
  local index="$1" count="$2" pkg="$3" names
  names="$(go test -list '^(Test|Fuzz)' "$pkg" | grep -E '^(Test|Fuzz)' | LC_ALL=C sort | awk -v i="$index" -v n="$count" '(NR - 1) % n == i - 1' | paste -sd'|' -)"
  if [ -z "$names" ]; then
    echo "no test functions in shard $index of $pkg" >&2
    return 1
  fi
  printf '^(%s)$' "$names"
}

pkgs=""
run=""
case "$group" in
  rest-1 | rest-2)
    index="${group#rest-}"
    exclude="^${module}/(cmd/fugue|internal/app)$"
    if [ "$selftests" != "true" ]; then
      exclude="^${module}/(cmd/fugue|internal/app|quality|cmd/fuguegate)$"
    fi
    pkgs="$(go list ./... | grep -Ev "$exclude" | awk -v i="$index" '(NR - 1) % 2 == i - 1' | paste -sd' ' -)"
    ;;
  e2e)
    pkgs="./cmd/fugue"
    ;;
  app-*)
    pkgs="./internal/app"
    run="$(shard_run "${group#app-}" 3 "$pkgs")"
    ;;
  *)
    echo "unknown GROUP $group" >&2
    exit 2
    ;;
esac

cover=()
if [ -n "${COVERPROFILE:-}" ]; then
  cover=(-covermode=atomic "-coverprofile=${COVERPROFILE}")
fi

go tool task test-pkg PKG="$pkgs" RUN="$run" -- -json ${cover[@]+"${cover[@]}"}
