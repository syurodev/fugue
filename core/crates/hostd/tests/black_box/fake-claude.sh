#!/bin/sh
# A scripted claude for the tests of the host as a process. It calls no model and reads no
# configuration. What it does with a turn is chosen by a word of the prompt; what a test reads
# of it is written into the scratch home, which is the parent of this script's directory.
case "$1" in
--version) echo '2.1.331 (Claude Code)'; exit 0 ;;
auth) echo '{"loggedIn":true,"authMethod":"claude.ai"}'; exit 0 ;;
esac
at=${0%/bin/claude}

# Whole or not at all, for a test that waits for the file.
publish() { printf '%s\n' "$2" > "$at/$1.tmp" && mv "$at/$1.tmp" "$at/$1"; }
# A child of this process says Hello, as a client on this machine would.
knock() {
  publish "$1" "$(curl -s --unix-socket "$(cat "$at/socket")" -H 'Content-Type: application/json' \
    -d '{"clientName":"knock","supportedApiVersions":["v1"],"clientKind":"CLIENT_KIND_CLI"}' \
    http://fugue/fugue.host.v1.HostService/Hello)"
}
say() { printf '%s\n' "$1"; }
ok() { say '{"type":"control_response","response":{"subtype":"success","request_id":"'"$id"'","response":'"$1"'}}'; }
reply() {
  say '{"type":"assistant","message":{"id":"m'"$$-$turns"'","role":"assistant","content":[{"type":"text","text":"'"$1"'"}]},"session_id":"'"$handle"'"}'
  say '{"type":"result","subtype":"success","is_error":false,"result":"'"$1"'","session_id":"'"$handle"'"}'
}

handle=3f2504e0-4f89-41d3-9a0c-0305e82c3301
turns=0
# As stubborn as a vendor can be: it ignores being asked to end, and so does what it starts, and
# it stays after its input is closed. Only SIGKILL ends it; a minute ends what a failed run left.
if [ -f "$at/stubborn" ]; then
  trap '' INT TERM
  sleep 60 </dev/null >/dev/null 2>&1 &
  publish stubborn.pid "$!"
fi
publish vendor.pid "$$"
publish nofile "$(ulimit -n)"
[ ! -f "$at/knock-at-start" ] || knock knocked-at-start

while IFS= read -r line; do
  case "$line" in
  '{"type":"control_'*)
    id=${line#*\"request_id\":\"}
    id=${id%%\"*} ;;
  esac
  case "$line" in
  # A start that stays under way, with a command of its own.
  *'"subtype":"initialize"'*)
    if [ -f "$at/hang-initialize" ]; then
      sleep 60 </dev/null >/dev/null 2>&1 &
      publish child.pid "$!"
      continue
    fi
    ok '{"commands":[],"models":[{"value":"default","displayName":"Default"}]}' ;;
  *'"subtype":"generate_session_title"'*) ok '{"title":null}' ;;
  *'"subtype":"interrupt"'*) ok '{}'; reply stopped ;;
  *'"subtype":'*) ok '{}' ;;
  *'"type":"user"'*)
    turns=$((turns + 1))
    say '{"type":"system","subtype":"init","session_id":"'"$handle"'","model":"opus","permissionMode":"default","slash_commands":[]}'
    case "$line" in
    # What the vendor was given, for a test to read.
    *'keep the line'*) publish line "$line"; reply done ;;
    # A child in a session of its own, whose parent is gone at once.
    *'start detached'*)
      setsid sh -c 'sleep 60 </dev/null >/dev/null 2>&1 & echo $! > "$0.tmp" && mv "$0.tmp" "$0"' "$at/detached.pid"
      reply detached ;;
    # The same with nothing of this process left to tell whose child it is.
    *'start bare'*)
      env -i /usr/bin/setsid /bin/sh -c 'PATH=/usr/bin:/bin; sleep 60 </dev/null >/dev/null 2>&1 & echo $! > "$0.tmp" && mv "$0.tmp" "$0"' "$at/bare.pid"
      reply detached ;;
    *'knock now'*) knock knocked-in-turn; reply knocked ;;
    # A child of this process that is this test binary: a client written in Rust, with the token
    # this session was given. The turn goes on as long as it does.
    *'run the child'*)
      FUGUE_BLACK_BOX_HOME="$at" "$(cat "$at/test-binary")" child::a_child_of_a_session --exact --ignored \
        > "$at/child.log" 2>&1 </dev/null &
      publish child.pid "$!" ;;
    # A turn that never ends, with a command of its own still running.
    *'hold the turn'*)
      sleep 60 </dev/null >/dev/null 2>&1 &
      publish child.pid "$!" ;;
    # Changes a file of the root when the test says so.
    *'edit the file'*)
      publish editing yes
      while [ -d "$at" ] && [ ! -f "$at/edit-now" ]; do sleep 0.05; done
      printf 'two' > changed
      reply done ;;
    *) reply done ;;
    esac ;;
  esac
done
[ ! -f "$at/stubborn" ] || exec sleep 60
