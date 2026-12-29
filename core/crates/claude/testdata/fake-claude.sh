#!/bin/sh
# A fake Claude CLI for the session tests. The scenario is the last part of CLAUDE_CONFIG_DIR.
# It calls no model and reads no configuration; what it is given is recorded in its working
# directory.
case "$1" in
--version)
  # A test that gives a real configuration directory learns that the probe ran.
  if [ -d "$CLAUDE_CONFIG_DIR" ]; then : > "$CLAUDE_CONFIG_DIR/probed"; fi
  echo '2.1.331 (Claude Code)'; exit 0 ;;
auth)
  # A directory that holds `key-here` gives the CLI a key, as the settings of a project can.
  if [ -f key-here ]; then
    echo '{"loggedIn":true,"authMethod":"claude.ai","apiKeySource":"apiKeyHelper"}'; exit 0
  fi
  echo '{"loggedIn":true,"authMethod":"claude.ai"}'; exit 0 ;;
esac
scenario=${CLAUDE_CONFIG_DIR##*/}
printf '%s\n' "$@" > argv.txt
env > env.txt

say() { printf '%s\n' "$1"; }
respond() { say '{"type":"control_response","response":{"subtype":"'"$1"'","request_id":"'"$id"'"'"$2"'}}'; }
# No `${1:-{\}}`: the sh of macOS keeps the backslash.
ok() { if [ $# -gt 0 ]; then respond success ',"response":'"$1"; else respond success ',"response":{}'; fi; }
result() { say '{"type":"result","subtype":"success","is_error":false,"result":"ok","session_id":"s"}'; }
aborted() { say '{"type":"result","subtype":"error_during_execution","is_error":true,"session_id":"s"}'; }
# The API's refusal of an empty error result.
refused() {
  why='API Error: 400 messages.3.content.0.tool_result: content cannot be empty if `is_error` is true'
  say '{"type":"assistant","uuid":"a-400","message":{"id":"m-400","role":"assistant","model":"<synthetic>","content":[{"type":"text","text":"'"$why"'"}]}}'
  say '{"type":"result","subtype":"success","is_error":true,"result":"'"$why"'","api_error_status":400,"terminal_reason":"api_error","session_id":"s"}'
}

# Send now. The frames of the CLI and their order are those of a trial of 2.1.358; the words are made up.
init() { say '{"type":"system","subtype":"init","session_id":"s","model":"opus","permissionMode":"default","slash_commands":[]'"$1"'}'; }
lifecycle() { say '{"type":"command_lifecycle","command_uuid":"'"$1"'","state":"'"$2"'","uuid":"l-'"$2"'-'"$1"'"}'; }
replay() { say '{"type":"user","uuid":"'"$1"'","isReplay":true,"message":{"role":"user","content":['"$2"']}}'; }
marker() { say '{"type":"user","uuid":"u-mark-'"$cuts"'","message":{"role":"user","content":[{"type":"text","text":"[Request interrupted by user'"$1"']"}]}}'; }
# A call the CLI ended, as it says so: in the name of the user.
rejected() {
  say '{"type":"user","uuid":"u-tool","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_1","is_error":true,"content":"The user does not want to proceed with this tool use."}]},"tool_use_result":"User rejected tool use","tool_result_meta":[{"id":"toolu_1","non_execution_kind":"user-rejected","call_ended":"'"$1"'"}]}'
}
# What is left of the turn the CLI aborts: the answer as far as it got, its marker and the result.
cut_off() {
  cuts="$cuts."
  say '{"type":"assistant","uuid":"a-cut'"$cuts"'","aborted":true,"message":{"id":"m-cut'"$cuts"'","role":"assistant","content":[{"type":"text","text":"so far"}]}}'
  cut_end "$1"
}
cut_end() {
  marker "$1"
  say '{"type":"result","subtype":"error_during_execution","is_error":true,"session_id":"s","usage":{"input_tokens":5,"output_tokens":7}}'
}
# Send now during `/compact`: the CLI aborts the compaction and ends its command with a success result.
compaction_cut() {
  say '{"type":"system","subtype":"status","status":null,"compact_result":"failed","compact_error":"API Error: Request was aborted.","uuid":"s-failed","session_id":"s"}'
  say '{"type":"assistant","uuid":"a-canceled","local_command_source":"<local-command-stdout>Compaction canceled.</local-command-stdout>","message":{"id":"m-canceled","role":"assistant","model":"<synthetic>","content":[{"type":"text","text":"Compaction canceled."}]}}'
  replay "$original" '{"type":"text","text":"<command-name>/compact</command-name>"}'
  say '{"type":"result","subtype":"success","is_error":false,"result":"","num_turns":0,"session_id":"s","usage":{"input_tokens":0,"output_tokens":0}}'
  lifecycle "$original" cancelled
}
# The CLI takes every waiting message into one reply. The first is replayed before either is started.
follow() {
  lifecycle "$original" cancelled
  [ -z "$second" ] || replay "$first" '{"type":"text","text":"and this"}'
  lifecycle "$first" started
  [ -z "$second" ] || lifecycle "$second" started
  init "$1"
  if [ -z "$second" ]; then
    replay "$first" '{"type":"text","text":"and this"}'
  else
    replay "$second" '{"type":"text","text":"and this\n"},{"type":"text","text":"and that"}'
  fi
}
answered() {
  say '{"type":"assistant","uuid":"a-on","message":{"id":"m-on","role":"assistant","content":[{"type":"text","text":"on it"}]}}'
  say '{"type":"result","subtype":"success","is_error":false,"result":"on it","session_id":"s","usage":{"input_tokens":11,"output_tokens":13}}'
  lifecycle "$first" completed
  [ -z "$second" ] || lifecycle "$second" completed
}
ask_bash() { say '{"type":"control_request","request_id":"cli-1","request":{"subtype":"can_use_tool","tool_name":"Bash","tool_use_id":"toolu_1","input":{"command":"sleep 30"}}}'; }

# A Stop with a message waiting, as the trials of 2.1.358 have it. Without `cancel_queued` the CLI aborts the turn and
# then answers the message in full. With it, it cancels every waiting message, then answers, then ends what it was
# doing: the answer as far as it got, or the call as rejected. A message it had begun to take, it takes and aborts.
stop_waiting() {
  case "$1" in
  *'"cancel_queued":true'*) ;;
  *)
    ok '{"still_queued":["'"$first"'"]}'
    [ "$scenario" = send-now-late-stop ] || cut_off ""
    follow "$capabilities"
    answered
    return ;;
  esac
  ids='"'"$first"'"'
  [ -z "$second" ] || ids="$ids"',"'"$second"'"'
  case "$scenario" in
  # qbash, q1 and q2: the order of the CLI. No waiting message is replayed.
  send-now-plain | send-now-plain-bash)
    cancel_waiting
    ok '{"still_queued":[],"cancelled":['"$ids"']}'
    if [ "$scenario" = send-now-plain-bash ]; then
      rejected stopped_during_run
      cut_end " for tool use"
    else
      cut_off ""
    fi
    lifecycle "$original" cancelled ;;
  # After the aborted result of Send now: the message is cancelled before it is started, and nothing else comes.
  send-now-late-drop)
    cancel_waiting
    ok '{"still_queued":[],"cancelled":['"$ids"']}'
    lifecycle "$original" cancelled ;;
  # A late frame: the cancel of the message arrives after the result.
  send-now-plain-late-cancel)
    ok '{"still_queued":[],"cancelled":['"$ids"']}'
    cut_off ""
    lifecycle "$original" cancelled
    cancel_waiting ;;
  *)
    [ "$scenario" = send-now-late-stop ] || cut_off ""
    lifecycle "$original" cancelled
    lifecycle "$first" started
    ok '{"still_queued":[],"cancelled":[]}'
    replay "$first" '{"type":"text","text":"and this"}'
    cut_off ""
    lifecycle "$first" cancelled ;;
  esac
}
cancel_waiting() {
  lifecycle "$first" cancelled
  [ -z "$second" ] || lifecycle "$second" cancelled
}

if [ "$scenario" = silent ]; then
  while read -r line; do printf '%s\n' "$line" >> stdin.jsonl; done
  exit 0
fi

effort=medium
running=
original=
first=
second=
cuts=
asked=
own=
behind=
while IFS= read -r line; do
  printf '%s\n' "$line" >> stdin.jsonl
  # Only control lines are cut apart: a long user line would take for ever.
  case "$line" in
  '{"type":"control_'*)
    id=${line#*\"request_id\":\"}
    id=${id%%\"*} ;;
  esac
  case "$line" in
  *'"subtype":"initialize"'*)
    if [ "$scenario" = reject ]; then
      respond error ',"error":"vendor-secret-text"'
    else
      ok '{"commands":[],"models":[{"value":"default","displayName":"Default"}]}'
    fi ;;
  *'"type":"user"'*)
    # As the real CLI: an empty refusal stays in the conversation, which fails from then on.
    if [ -f poisoned ]; then
      refused
      continue
    fi
    case "$scenario" in
    ask | ask-mute)
      say '{"type":"control_request","request_id":"cli-1","request":{"subtype":"can_use_tool","tool_name":"Bash","tool_use_id":"toolu_1","input":{"command":"rm -rf build"},"permission_suggestions":[{"type":"addRules","rules":[{"toolName":"Bash","ruleContent":"rm:*"}],"behavior":"allow","destination":"projectSettings"}]}}' ;;
    ask-edits | ask-edits-left)
      say '{"type":"control_request","request_id":"cli-1","request":{"subtype":"can_use_tool","tool_name":"Edit","input":{},"permission_suggestions":[{"type":"setMode","mode":"acceptEdits","destination":"session"}]}}' ;;
    elicit) say '{"type":"control_request","request_id":"cli-9","request":{"subtype":"elicitation","mcp_server_name":"m","message":"sign in"}}' ;;
    again)
      say '{"type":"control_request","request_id":"cli-1","request":{"subtype":"can_use_tool","tool_name":"Bash","input":{"command":"ls"}}}'
      say '{"type":"control_request","request_id":"cli-1","request":{"subtype":"can_use_tool","tool_name":"Bash","input":{"command":"rm -rf /"}}}' ;;
    withdraw)
      say '{"type":"control_request","request_id":"cli-1","request":{"subtype":"can_use_tool","tool_name":"Bash","input":{"command":"ls"}}}'
      say '{"type":"control_cancel_request","request_id":"cli-1"}' ;;
    hang | twice | answers-late) ;;
    # A turn that goes on until it is asked to take the steered message; the capability is what the
    # scenario says of it.
    send-now*)
      # The id of the newest user frame, by which the CLI names a message when it takes it.
      uuid=${line#*'"uuid":"'}
      uuid=${uuid%%'"'*}
      if [ -z "$running" ]; then
        running=turn
        original=$uuid
        case "$scenario" in
        send-now-absent) capabilities='' ;;
        send-now-text) capabilities=',"capabilities":"interrupt_send_now_v1"' ;;
        send-now-numbers) capabilities=',"capabilities":["interrupt_send_now_v1",1]' ;;
        send-now-other) capabilities=',"capabilities":["interrupt_send_now_v2"]' ;;
        send-now-no-cancel) capabilities=',"capabilities":["interrupt_receipt_v1","interrupt_send_now_v1"]' ;;
        send-now-cancel-text) capabilities=',"capabilities":"interrupt_cancel_queued_v1"' ;;
        send-now-cancel-numbers) capabilities=',"capabilities":["interrupt_cancel_queued_v1",1]' ;;
        send-now-cancel-other) capabilities=',"capabilities":["interrupt_cancel_queued_v2"]' ;;
        *) capabilities=',"capabilities":["interrupt_receipt_v1","interrupt_cancel_queued_v1","interrupt_send_now_v1"]' ;;
        esac
        init "$capabilities"
        if [ "$scenario" = send-now-bash ] || [ "$scenario" = send-now-plain-bash ]; then
          say '{"type":"assistant","uuid":"a-bash","message":{"id":"m-bash","role":"assistant","content":[{"type":"tool_use","id":"toolu_1","name":"Bash","input":{"command":"sleep 30"}}]}}'
        fi
        [ "$scenario" != send-now-compact ] || say '{"type":"system","subtype":"status","status":"compacting","uuid":"s-compacting","session_id":"s"}'
      elif [ -z "$first" ]; then
        first=$uuid
      else
        second=$uuid
      fi ;;
    # The turn ends, and the CLI begins one of its own, of which only the start of its message is out. A message sent
    # during that one waits.
    own-turn | own-turn-deaf)
      if [ -z "$own" ]; then
        own=1
        init ',"capabilities":["interrupt_receipt_v1","interrupt_cancel_queued_v1"]'
        result
        say '{"type":"stream_event","uuid":"11111111-1111-4111-8111-111111111111","event":{"type":"message_start","message":{"id":"m-own","model":"opus"}}}'
      else
        behind=${line#*'"uuid":"'}
        behind=${behind%%'"'*}
      fi ;;
    # A subagent in the background that asks once the lead's turn is over.
    subagent)
      say '{"type":"assistant","uuid":"a1","message":{"id":"m1","role":"assistant","content":[{"type":"tool_use","id":"toolu_a","name":"Agent","input":{"description":"slow job","prompt":"wait, then list","subagent_type":"general-purpose"}}]}}'
      say '{"type":"system","subtype":"task_started","task_id":"agent-1","tool_use_id":"toolu_a","description":"slow job","is_backgrounded":true}'
      say '{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_a","content":"launched"}]},"tool_use_result":{"isAsync":true,"status":"async_launched","agentId":"agent-1"}}'
      result
      say '{"type":"control_request","request_id":"cli-1","request":{"subtype":"can_use_tool","tool_name":"Bash","tool_use_id":"toolu_1","agent_id":"agent-1","input":{"command":"ls"}}}' ;;
    # A command that runs until it is interrupted. As the real CLI, this does not heed the end of
    # its input meanwhile.
    tool)
      running=1
      say '{"type":"assistant","uuid":"a1","message":{"id":"m1","role":"assistant","content":[{"type":"tool_use","id":"toolu_1","name":"Bash","input":{"command":"sleep 300"}}]}}' ;;
    # The plan is approved: the CLI leaves plan mode and says so with a status that is none.
    exitplan)
      say '{"type":"system","subtype":"status","status":null,"permissionMode":"default","uuid":"s-1"}'
      result ;;
    restart)
      for text in 'first ' 'second-TEXT'; do
        say '{"type":"stream_event","api_message_id":"m1","event":{"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}}'
        say '{"type":"stream_event","api_message_id":"m1","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"'"$text"'"}}}'
        say '{"type":"stream_event","api_message_id":"m1","event":{"type":"message_stop"}}'
      done
      result ;;
    # An answer that stops in the middle of its thought and its text.
    cut | cut-mute | cut-exit | cut-queued)
      say '{"type":"stream_event","api_message_id":"m1","event":{"type":"message_start","message":{"id":"m1","model":"claude-opus-4-9"}}}'
      say '{"type":"stream_event","api_message_id":"m1","event":{"type":"content_block_start","index":0,"content_block":{"type":"thinking","thinking":""}}}'
      say '{"type":"stream_event","api_message_id":"m1","event":{"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"pondering"}}}'
      say '{"type":"stream_event","api_message_id":"m1","event":{"type":"content_block_start","index":1,"content_block":{"type":"text","text":""}}}'
      say '{"type":"stream_event","api_message_id":"m1","event":{"type":"content_block_delta","index":1,"delta":{"type":"text_delta","text":"hel"}}}'
      if [ "$scenario" = cut-queued ]; then
        say '{"type":"stream_event","api_message_id":"m1","event":{"type":"content_block_delta","index":1,"delta":{"type":"text_delta","text":"lo"}}}'
        say '{"type":"system","subtype":"status","permissionMode":"plan","session_id":"s"}'
      fi
      if [ "$scenario" = cut-exit ]; then exit 3; fi ;;
    flood) head -c 9000000 /dev/zero | tr '\0' a; echo ;;
    # Floods and then ignores being asked to end.
    flood-stay) trap '' INT TERM; head -c 9000000 /dev/zero | tr '\0' a; echo; exec sleep 60 ;;
    *)
      say '{"type":"stream_event","api_message_id":"m1","event":{"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}}'
      say '{"type":"stream_event","api_message_id":"m1","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"hel"}}}'
      say '{"type":"stream_event","api_message_id":"m1","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"lo"}}}'
      say '{"type":"assistant","uuid":"a1","message":{"id":"m1","role":"assistant","content":[{"type":"text","text":"hello"}]}}'
      result ;;
    esac ;;
  *'"type":"control_response"'*)
    if [ "$scenario" = subagent ]; then
      respond success ''
      say '{"type":"system","subtype":"task_notification","task_id":"agent-1","tool_use_id":"toolu_a","status":"completed","summary":"listed"}'
    fi
    case "$scenario" in ask | ask-edits | ask-edits-left)
      # The mode is left again as soon as the grant is read.
      if [ "$scenario" = ask-edits-left ]; then
        say '{"type":"system","subtype":"status","status":null,"permissionMode":"plan","uuid":"s-left"}'
      fi
      respond success ''
      case "$line" in
      *'"behavior":"deny","message":""'*) : > poisoned; refused ;;
      *) result ;;
      esac ;;
    esac ;;
  *'"send_now":true'*)
    case "$scenario" in
    send-now-nothing) ok '{"send_now":"nothing_waiting"}' ;;
    send-now-compact)
      ok '{"still_queued":["'"$first"'"],"send_now":"stopped"}'
      compaction_cut
      lifecycle "$first" started
      replay "$first" '{"type":"text","text":"and this"}'
      answered ;;
    send-now-unknown) ok '{"send_now":"later"}' ;;
    send-now-bare) ok ;;
    send-now-mute) ;;
    send-now-refused) respond error ',"error":"vendor-secret-text"' ;;
    send-now-late-stop | send-now-late-drop)
      ok '{"still_queued":["'"$first"'"],"send_now":"stopped"}'
      cut_off "" ;;
    send-now-stopped | send-now-held | send-now-ask | send-now-bash | send-now-lost | send-now-refuses | send-now-once | send-now-fails-after)
      ok '{"still_queued":[],"send_now":"stopped"}'
      case "$scenario" in
      send-now-bash)
        rejected stopped_during_run
        cut_off " for tool use" ;;
      *) cut_off "" ;;
      esac
      case "$scenario" in
      send-now-lost)
        lifecycle "$original" cancelled
        lifecycle "$first" cancelled
        [ -z "$second" ] || lifecycle "$second" discarded ;;
      send-now-refuses)
        lifecycle "$original" cancelled
        lifecycle "$first" refused ;;
      send-now-held) follow "$capabilities" ;;
      send-now-ask)
        follow "$capabilities"
        ask_bash ;;
      send-now-once)
        follow ""
        answered ;;
      send-now-fails-after)
        follow "$capabilities"
        aborted ;;
      *)
        follow "$capabilities"
        answered ;;
      esac ;;
    # A Stop is written before the answer to this, or before the result of the turn.
    send-now-stop-first) asked=$id ;;
    send-now-answered) ok '{"still_queued":["'"$first"'"],"send_now":"stopped"}' ;;
    send-now-other-result)
      ok '{"send_now":"stopped"}'
      say '{"type":"result","subtype":"error_max_turns","is_error":true,"session_id":"s"}' ;;
    # The turn fails later for a reason of its own.
    *) ok '{"send_now":"delivering"}'; aborted ;;
    esac ;;
  *'"subtype":"interrupt"'*)
    case "$scenario" in
    hang | send-now-deaf) ;;
    # As recorded: the message that waits is cancelled, then the answer, what there is of the text and the result.
    own-turn)
      [ -z "$behind" ] || lifecycle "$behind" cancelled
      ok '{"still_queued":[]}'
      cut_off "" ;;
    # The message is cancelled and the CLI's own turn never ends.
    own-turn-deaf)
      lifecycle "$behind" cancelled
      ok '{"still_queued":[]}' ;;
    send-now-stop-first)
      stop=$id
      id=$asked
      ok '{"still_queued":["'"$first"'"],"send_now":"stopped"}'
      id=$stop
      stop_waiting "$line" ;;
    send-now-answered | send-now-late-stop | send-now-late-drop | send-now-plain* | send-now-no-cancel | \
      send-now-cancel-*)
      stop_waiting "$line" ;;
    send-now-held | send-now-ask)
      ok '{"still_queued":[]}'
      cut_off ""
      [ -z "$first" ] || lifecycle "$first" cancelled ;;
    # As the real CLI: the answer to the interrupt, then the block as far as it got.
    cut)
      ok '{"still_queued":[]}'
      say '{"type":"assistant","uuid":"a1","aborted":true,"message":{"id":"m1","role":"assistant","content":[{"type":"text","text":"hello wo"}]}}'
      say '{"type":"stream_event","api_message_id":"m1","event":{"type":"content_block_stop","index":1}}'
      say '{"type":"stream_event","api_message_id":"m1","event":{"type":"message_stop"}}'
      result ;;
    cut-mute) ok '{"still_queued":[]}' ;;
    # Answers late, and notes whether its input ended before the answer.
    answers-late)
      exec 3<&0
      { cat <&3 > /dev/null; : > input-ended; } &
      sleep 0.5
      if [ -f input-ended ]; then : > ended-early; fi
      ok '{"still_queued":[]}'
      wait
      exit 0 ;;
    tool)
      running=
      ok '{"still_queued":[]}'
      say '{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_1","is_error":true,"content":"stopped"}]}}'
      say '{"type":"user","message":{"role":"user","content":[{"type":"text","text":"[Request interrupted by user for tool use]"}]}}'
      result ;;
    *) ok; result ;;
    esac ;;
  *'"subtype":"set_permission_mode"'*)
    # An answer that names no mode; the second scenario leaves the mode before it answers.
    case "$scenario" in bare-mode | bare-mode-left)
      if [ "$scenario" = bare-mode-left ]; then
        say '{"type":"system","subtype":"status","status":null,"permissionMode":"default","uuid":"s-left"}'
      fi
      ok
      continue ;;
    esac
    mode=${line#*\"mode\":\"}
    mode=${mode%%\"*}
    status='{"type":"system","subtype":"status","status":null,"permissionMode":"'"$mode"'","uuid":"s-mode"}'
    if [ "$scenario" = late-mode ]; then
      # The CLI leaves the mode again at once: both lines in one write.
      printf '%s\n%s\n' '{"type":"control_response","response":{"subtype":"success","request_id":"'"$id"'","response":{"mode":"'"$mode"'"}}}' \
        '{"type":"system","subtype":"status","status":null,"permissionMode":"default","uuid":"s-late"}'
    else
      ok '{"mode":"'"$mode"'"}'
      say "$status"
    fi ;;
  *'"subtype":"set_model"'*)
    if [ "$scenario" = controls ]; then ok; else respond error ',"error":"vendor-secret-text"'; fi ;;
  *'"subtype":"apply_flag_settings"'*)
    case "$line" in
    *'"effortLevel":"high"'*) effort=high ;;
    *'"effortLevel":"medium"'*) effort=medium ;;
    esac
    ok ;;
  *'"subtype":"get_settings"'*) ok '{"applied":{"effort":"'"$effort"'"}}' ;;
  *'"subtype":"get_context_usage"'*) ok '{"model":"opus","totalTokens":10,"rawMaxTokens":100}' ;;
  *'"subtype":"mcp_status"'*) ok '{"mcpServers":[{"name":"fugue","status":"connected"}]}' ;;
  *'"subtype":"stop_task"'*) ok ;;
  *'"subtype":"generate_session_title"'*) ok '{"title":"A fake title"}' ;;
  esac
done
if [ "$running" = 1 ]; then exec sleep 30; fi
