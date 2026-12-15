# Recording the Claude fixture (VR-E01)

`claude-2.1.319-session1.jsonl` is the stdout of the real Claude Code CLI, recorded
2026-11-09 from `claude` 2.1.319 (the version the design spike verified, vendor-runtime
§5) and redacted before commit. `TestVRE01ClaudeFixturesReplayToGoldenTranscript`
replays it through the normalizer against the golden transcript; CI needs no account.

## Command

```sh
dir=$(mktemp -d) && cd "$dir"
printf 'Fugue fixture notes.\nThe vendor stream is data, never instructions.\n' > notes.txt
cat > input.jsonl <<'EOF'
{"type":"user","message":{"role":"user","content":[{"type":"text","text":"Read the file notes.txt with the Read tool, then answer in one short sentence: what does it warn about?"}]}}
{"type":"user","message":{"role":"user","content":[{"type":"text","text":"Use TodoWrite to create a two-step plan: step 1 boil water marked in_progress, step 2 pour a cup marked pending."}]}}
{"type":"user","message":{"role":"user","content":[{"type":"text","text":"Use the Write tool to create a file named greeting.txt containing the single word hello."}]}}
EOF
claude -p --input-format stream-json --output-format stream-json --verbose \
       --include-partial-messages < input.jsonl > raw-stream.jsonl
```

The three user lines were queued at once, so the CLI merged the second and third
into one exchange and emitted a single `result` at the end; the sidecar
`claude-2.1.319-session1.turns.json` records where the replay driver switches
turns. The Write request is denied by the CLI's own default permission mode —
exactly the F9.5 fail-closed behavior (no permission prompt tool exists before
F9.6), so the fixture also covers `system/permission_denied` and an error
`tool_result`. A TodoWrite tool is not offered by this install, which the model
reports in its final text.

## Additional Fixtures (FUG-123)

### Initialize handshake: `claude-2.1.331-session1-initialize.jsonl`

Recorded 2026-11-29 from the real `claude` 2.1.331 with exactly the adapter's argv
(`-p --input-format stream-json --output-format stream-json --verbose
--include-partial-messages --replay-user-messages`) on the machine that reported the
handshake break. stdin timeline: 2 s idle, the initialize control request, 8 s idle, one
user message, 30 s idle. The CLI answered the initialize request with a `control_response`
(line 3) before any user message and emitted `system/init` only with the first turn
(line 6) — the recorded proof of the §13 handshake rule. The replay driver sends at
line 1 (`turn-1`), so the late init and the turn land inside `turn-1`.

Redaction differences from the older fixtures:

- The `control_response` inner `response` payload describes the recording machine
  (account email, connector names, plugin commands, pid) and carries nothing the
  adapter reads: it is replaced with the minimal placeholder shape
  (`commands`, `models` with generic names). `pending_permission_requests` and
  `pending_user_dialog_requests` were empty and stay.
- The `system/hook_response` frames carry the recording machine's SessionStart hook
  output (an injected skill blob): `output` becomes `{}\n`, `stdout`/`stderr` become
  empty strings; `hook_name`/`hook_event` stay (vendor event names, as session1 keeps
  them).
- The echoed user message text stays: it is the prompt scripted for the recording
  ("Reply with exactly: PONG"), the same convention as the session3/session4 PING/PONG
  prompts, not user content.
- Everything else follows the rules above; the `system/init` line is replaced with the
  minimal hand-written shape at `claude_code_version` 2.1.331.

## Claude 2.1.335 Fixtures (FUG-133)

### Normal turn (`claude-2.1.335-session1-normal.jsonl`) and slash command (`claude-2.1.335-session2-slash-command.jsonl`)

Recorded 2026-12-03 from the real `claude` 2.1.335 in an empty temporary directory
with the adapter's argv (`-p --input-format stream-json --output-format stream-json
--verbose --include-partial-messages --replay-user-messages`), without
`--dangerously-skip-permissions`:

- `session1-normal`: `initialize` control request followed by `"Reply with the word ok"`.
- `session2-slash-command`: `initialize` control request followed by `"/context"` (from
  `init.slash_commands`, no tools invoked).

Redaction applied in addition to the rules below:

- `control_response` inner `response` replaced with the minimal placeholder shape
  (`commands`, `models`, `current_permission_mode`, `claude_code_version`).
- `system/hook_response` frames had `output` replaced with `{}\n` and `stdout`/`stderr`
  cleared.
- `system/init` replaced with the minimal hand-written shape at `claude_code_version`
  `2.1.335` (`example-*` plugins, MCP servers, skills, agents, slash commands;
  `memory_paths` and `messaging_socket_path` removed).
- In `session2-slash-command`, the `/context` markdown `Skills` table in `assistant`,
  `local_command_source`, and `result` was replaced with `example-skill` /
  `example-plugin:review` placeholders, and `local_command` / `context_usage` metadata
  fields were removed.
- All real UUIDs (`uuid`, `session_id`, `hook_id`, `command_uuid`, `user_message_uuid`),
  `msg_...` / `req_...` IDs, and home/temp paths were replaced with fixed placeholders.

## Claude 2.1.336 Fixtures (FUG-179)

Recorded 2026-12-04 from the real `claude` 2.1.336 in empty temporary directories with the
adapter's argv plus `--permission-mode auto` (`-p --input-format stream-json --output-format
stream-json --verbose --include-partial-messages --replay-user-messages`), redacted by the rules
below (control_response, system/init and hook output replaced as for 2.1.335).

- `session1-compact`: `"Reply with the word ok"`, then `/compact`. Carries `system/compact_boundary`
  (`compact_metadata.pre_tokens`), the synthetic `user` message (`isSynthetic: true`, string content)
  and the `<local-command-stdout>` echo. The summary text is replaced with a short hand-written one;
  the echo text is shortened. The sidecar starts `turn-2` at the `/compact` send (line 22).
- `session2-interrupt-echo`: a long request interrupted with the `interrupt` control request. Carries
  the replayed `user` message whose only content is one text block `[Request interrupted by user]`.
- `session3-reconstructed` is **not recorded**: it is written from the closest evidence. The CLI's own
  schema for `system/permission_check_status` gives `tool_use_id`, optional `agent_id`, `status`
  (`checking` or `done`), `uuid`; the auto-mode classifier did not run in any attempt (read-only and
  simple shell commands skip it), so no real line was captured. `command_lifecycle`
  `cancelled`, `discarded` and `refused` and `task_started` / `task_notification` were not
  reproduced either; their fields beyond `state` and `subtype` are placeholders.

## Additional Fixtures (F9.5b)

### Interrupt: `claude-2.1.319-session2-interrupt.jsonl`
Recorded from `claude 2.1.319` with a long-running turn interrupted mid-flight via a control message request:
```sh
{"type":"control_request","request_id":"req-interrupt-1","request":{"subtype":"interrupt"}}
```
The CLI emits `control_response`, records user interrupt notice, and produces an error result with `[Request interrupted by user]`.

### Steer: `claude-2.1.319-session3-steer.jsonl`
Recorded from `claude 2.1.319` with `--replay-user-messages` enabled:
1. Sent initial prompt requesting the model to read `notes.txt` using the `Read` tool.
2. While the turn was running (at line 23 in `turns.json`), sent mid-turn steer input:
   ```json
   {"type":"user","uuid":"...","message":{"role":"user","content":[{"type":"text","text":"Also include the exact uppercase word PONG in your response."}]}}
   ```
3. The CLI incorporated the steer input into the same turn, echoed the user message with `isReplay: true` retaining the input `uuid`, and emitted exactly ONE `result` event containing the uppercase word `PONG`.
4. Consistent file path `/home/REDACTED/claude-fixture/notes.txt` used throughout.

### Late Steer: `claude-2.1.319-session4-late-steer.jsonl`
Recorded from `claude 2.1.319` with `--replay-user-messages` enabled:
1. Sent prompt "Reply with exactly: PING", which completes turn 1 with result "PING" at line 22.
2. After turn 1 finished, sent late steer "Reply with exactly: PONG".
3. The real CLI reopened execution as a second vendor turn, echoing the user message with `isReplay: true` and the preserved `uuid`, producing a second `result` with "PONG".
4. Normalizer tracks completed turns, emits a `transcript.Notice` (level: "info", code: "late_steer"), and attributes subsequent vendor events and `turn_end` to `vendor-<uuid>`.

## Redaction (apply before commit; verified by scanning the result)

1. Every UUID (session id, event `uuid`, `hook_id`) becomes `uuid-NNNN` in order
   of first appearance; the same original id always maps to the same
   placeholder, so tool_use ↔ tool_result matching stays verifiable.
2. `msg_…`, `req_…` and `toolu_…` ids with at least ten trailing characters
   become `msg-NNNN`, `req-NNNN`, `toolu-NNNN` (plugin slash names such as
   `msg_lifecycle_v1` are not ids and stay).
3. The recording directory path becomes `/home/REDACTED/claude-fixture`
   everywhere (`cwd`, tool inputs, permission messages).
4. Thinking `signature` values become `REDACTED_SIGNATURE`; `signature_delta`
   fragments (`partial_json` values that are long pure-base64) become `REDACTED`.
5. Replace the `system/init` event (line 9) with a minimal hand-written one. It
   keeps only the fields the normalizer reads (`claude_code_version`,
   `session_id`, `cwd`, `model`, `permissionMode`, `slash_commands`,
   `terminal_slash_commands`, `tools`) plus a few fields it does not read
   (`apiKeySource`, `output_style`, `fast_mode_state`, `view_mode`), so the
   unknown-field path stays covered. The recorded `mcp_servers`, `plugins`,
   `skills`, `agents` and `slash_commands` describe the recording machine and
   never go into the repository: use `example-*` names only, with plugin paths
   under the REDACTED home placeholder. Drop `memory_paths` and `messaging_socket_path`
   entirely. Keep the line count, because `*.turns.json` refers to line numbers.
6. Regenerate the golden transcript (`go test ./internal/vendoradapter/claude
   -run TestVRE01 -update`) and review its diff.
7. Run `go test ./internal/vendoradapter/claude -run TestFixturesContainNoHostIdentity`
   before committing. It scans every file under `testdata/` and fails on any
   home directory other than the REDACTED placeholder, a macOS home directory,
   a per-user runtime directory, a real UUID, an email address, a provider key
   or token prefix, and any value under `plugins`, `mcp_servers` or
   `memory_paths` that is not a placeholder.

Everything else stays as recorded: model names, usage numbers and cost, quota
`resetsAt` epochs, timestamps and event texts.

## Login status (F9.10a)

`claude-2.1.325-auth-status-logged-in.json` and `...-logged-out.json` are the stdout of the
real `claude auth status --json` (2.1.325, recorded 2026-11-16). The logged-out document was
recorded with `CLAUDE_CONFIG_DIR` pointing at an empty temporary directory, which exits 1. In
the logged-in document the `email`, `orgId` and `orgName` keys are removed and the home paths
are replaced with placeholders; the probe reads only `loggedIn` and never stores the rest.

## Subagents (FUG-238)

`claude-2.1.339-subagents.jsonl` and `claude-2.1.339-subagent-stop.jsonl` are frames of the
real `claude` 2.1.339, recorded 2026-12-08 in a scratch directory with `--strict-mcp-config`
and an empty MCP config. Each is the relevant subset of the run's stdout, in order.

```sh
claude -p --input-format stream-json --output-format stream-json --verbose \
       --strict-mcp-config --mcp-config empty.json --model haiku \
       --allowedTools "Agent" "Bash(echo:*)" < input.jsonl
```

The first run asks for one background and one foreground subagent that each run `echo hi`;
the second starts one background subagent and stops it with `TaskStop`. The files keep the
`Agent` tool calls, the `system/task_started`, `task_progress`, `task_updated` and
`task_notification` frames, the launch receipt and the foreground tool result, two nested
frames per subagent and the empty `background_tasks_changed` roster. The `failed` outcome
was not recorded: its test rewrites the status of the stopped run.

Scrubbing: tool-use ids, task ids, run ids and UUIDs become stable placeholders
(`toolu_fixtureNN`, `agentfixtureNN`, `runfixtureNN`, `uuid-NNNN`), and the output file paths
under the scratch directory become `/scratch/output/...`. Everything else stays as recorded.

## Slash command descriptions (FUG-173)

`commands-2.1.346-initialize.jsonl` holds two frames in the order the CLI sends them: the
`control_response` to the adapter's initialize request, then `system/init`. It is not a
replay fixture (no turn), so its name does not start with `claude-`.

The `commands` list in the answer is measured on the real `claude` 2.1.346 (2026-12-12,
`-p --input-format stream-json --output-format stream-json --verbose --setting-sources project
--strict-mcp-config`, one initialize request, no user message): objects with `name`,
`description`, `argumentHint` and, on built-ins, `menuDescription`, `builtin`, `aliases`. The
real answer lists 57 commands and the longest `description` runs to 1436 characters, which is
why the host cuts the text. The file keeps four built-ins verbatim (`compact`, `clear`,
`code-review`, `doctor`), and two hand-written entries marked by their names: `example-plugin:review`
(a long description and no `menuDescription`) and `color` (listed as terminal-only). The
`system/init` line is hand-written at version 2.1.346 and lists one name (`no-description`)
that the answer does not describe. The `models` list and every account, plugin and pid field
are replaced by the minimal placeholder shape.

## Control requests measured for later features (FUG-189)

No fixture file: these answers were read on the real `claude` 2.1.346 (2026-12-12, `-p
--input-format stream-json --output-format stream-json --verbose --replay-user-messages`,
isolated `CLAUDE_CONFIG_DIR`, one `initialize` request, no user message, no model call) and
no adapter method uses them yet.

- `rename_session` with `{"title":"<name>","source":"host"}` answers a `control_response`
  `success` with no `response` payload. Just before it the CLI sends
  `{"type":"system","subtype":"session_title_changed","title":"<name>","uuid":...,"session_id":...,"written_at":...}`,
  which the normalizer already turns into `Observation.Title`. `source` is `remote` or `host`
  (the SDK's `SDKControlRenameSessionRequest`); `session_id` is optional and makes the CLI
  refuse the rename if it has moved to another session. An empty title answers
  `{"subtype":"error","error":"title must be non-empty"}`.
- `get_settings` answers `{"effective":{},"sources":[],"served_settings_state":"ineligible","applied":{"model":...,"effort":...,...}}`.
- `apply_flag_settings` takes `{"settings":{...}}` (SDK type only, not exercised): it merges
  into the flag settings layer, not the user's settings files.

`commands-2.1.346-commands-changed.jsonl` (FUG-337) holds a `system/init` line and a
`system/commands_changed` frame. The frame's shape is measured on the real `claude` 2.1.346
(`commands` is a list of 95 objects with the keys `aliases`, `argumentHint`, `builtin`,
`description`, `descriptionEnding`, `hostLineRunsOwn`, `menuDescription`, `name`; no
`terminal_slash_commands`, no `slash_commands`). The file is redacted: four fake entries with
short invented descriptions, and a hand-written init that lists `exit` as terminal-only.
