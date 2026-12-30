# ADR 0018: the Rust host follows the real Claude Code CLI where the Go host does not

- **Status:** Accepted (decided under the owner's authority, 2026-12-26)
- **Date:** 2026-12-26
- **Roadmap item:** FUG-660 and FUG-666, under FUG-565

## Context

`docs/ports.md` rule 6 asks for a record of every change in behaviour or format. Until the first trial of
`fugue-hostd` with the real Claude Code CLI, both hosts were only run against scripted vendors. The trial
showed frames and timings the scripts did not have, and most of the resulting defects are in the Go host
too. The Go host is frozen.

## Decision

The stored form of the Go host changes in two places: a field that may be absent (the prompt of a subagent), and the
status of a steered message, in the metadata field that other kinds use. Such a message takes a new sequence and turn
when it is placed; the schema keeps a stored row where it is, so the move takes the row out and puts it back in the same
transaction. The Rust host differs from the Go host as follows; each was seen in the
trial unless it says otherwise.

- **The mode of a status frame is read.** `system/status` names `permissionMode`, also after the CLI left
  plan mode by itself. The session, its stored row and the composer follow it, read as the mode of
  `system/init`: an unknown value is kept as named and never sent back to a CLI. Neither a grant of edits
  nor a switch whose answer names no mode writes over a report that came after it, and a mode reported as
  a session ends is stored before its end.
- **A blank status that names a mode is no request.** It changes no activity.
- **A tool call that ran when its process ended is marked unknown**, at a close, an exit, a failure, a
  resume and at the start of the host, as subagent runs and their calls already were. At its start the
  host does this only for a session whose old process tree is confirmed gone, never for one in doubt.
- **A steered message is a row of the transcript, where the CLI took it** (FUG-666, measured with CLI 2.1.358).
  The CLI names that moment with the uuid it was sent under: `command_lifecycle` `started`, or the replay of the
  message, whichever comes first. It is after the text that streamed when the message was sent, after the result of a
  tool that ran then, and, for an answer without a tool, after the turn, in a turn of its own. Until then the message
  is stored with the status `awaiting_vendor` and drawn after everything else (it is written to the CLI first
  and stored right after). Then the same item takes the place and the turn the CLI named, in one journal append;
  the end of the message's command says the same where nothing said it before. One the CLI cancels or refuses
  goes to the end as `not_delivered`. One it had not taken when its process ended (close, exit, stop or death of
  the host), or whose process the next host cannot confirm gone, goes to the end as `delivery_unknown`: it says
  that Claude may not have got it, as a closing session drops what the CLI still writes. No footer counts the
  time of a message that is not taken. At most 256 messages of a session wait; a further one is refused.
- **A message that waits can be asked for at once** ("Send now", FUG-684; CLI 2.1.358). A process whose
  `system/init` lists `interrupt_send_now_v1` takes `interrupt` with `send_now: true` and a `message_uuid`. It takes
  every waiting message all the same, into one reply with one result, so the control says "your waiting messages".
  Any other CLI reads the request as a plain interrupt, so nothing is written to one that did not list it. The
  answer is `nothing_waiting`, `delivering` (also what a missing or unknown answer counts as) or `stopped`: the CLI
  aborts what it is doing, a running command included, and the result that follows is `error_during_execution`.
  That result does not end the turn while a message still waits to be taken: the turn goes on through the replays
  and the reply, so Stop, a vault lock, permission requests and another Send now work in it as before. Its usage is
  a second usage item of the turn. The turn ends without a further result only when the CLI cancels, discards or
  refuses every message it was to take, or exits. A plain Stop ends in the same subtype, so only the mark
  the adapter keeps tells them apart, and a Stop clears it. A call the CLI says it did not run to its end
  (`non_execution_kind: "user-rejected"`) during that abort is stored as `unknown` with the host's own
  words: the CLI's text says that the user refused it.
- **A Stop and a vault lock stop everything** (CLI 2.1.358). A plain interrupt leaves a waiting message with
  the CLI, which aborts the turn and then answers the message in full, in a turn of its own that nobody
  stopped (a trial of a plain interrupt shows the message started and replayed after the answer to it). So
  while a steered message is still awaited, the interrupt is written with `cancel_queued: true`, to a process
  whose `system/init` lists `interrupt_cancel_queued_v1`. The CLI then cancels each waiting message, answers,
  and only then ends what it was doing with one `error_during_execution`; a cancelled message is not replayed.
  The CLI may have started to take the message by then: it replays it, aborts that too and reports a second
  `error_during_execution`. The first result does not end the turn while a message is neither started nor
  cancelled; the turn ends once, with the last result or with the cancel of a message it never started. A
  message cancelled unstarted reads "Not delivered" and keeps its text; one the CLI replayed is in its
  conversation and reads as sent. A message pressed after the Stop is not written at all. A CLI without the
  capability is stopped as before, and answers the waiting message afterwards. A call a killed foreground
  subagent got no result for is stored as `unknown`. A Send now during `/compact` does not end in an aborted
  result: the CLI reports the compaction as aborted, answers `Compaction canceled.` and ends the command with a
  `success` result before it starts the waiting message. That report, after a Send now the CLI answered with
  `stopped` and while a message is still awaited, stands for the aborted result, so the turn goes on. A `success`
  result that raced with the press has no such report: the turn ends as completed, and the CLI answers the message
  in a turn of its own. An aborted result closes an open compaction's row, also when the turn goes on (not seen
  from the CLI without its report).
- **`[Request interrupted by user for tool use]` is silent**, as the other echo of an interrupt. A replayed
  message in the same words is the user's own and is not dropped.
- **The command menu has the CLI's commands before the first turn**, from the answer to `initialize`,
  through the same filters and masks. That answer does not name the commands of the terminal alone, so
  the known built-in ones are left out until `system/init` names them.
- **A fold of file rows counts files**, not rows: an edit is a call and a change.
- **A compaction is one row** (FUG-687, measured with CLI 2.1.358). The CLI reports `compact_result` in a blank
  status before `compact_boundary`, which the Go host takes as the end of the status: its "Compacting" row stays for
  ever and the boundary adds a second one. Here the open row is kept, through output too, and becomes the compacted
  row or the failed one with its reason; a turn's result closes one that nothing ended. The answer of no model that
  repeats the reason is not stored. Rows stored before are drawn hidden beside their turn's compacted row, else as
  not finished once the turn is over; nothing is migrated.
- **A refused command is a notice.** The CLI answers it as a message of the model `<synthetic>` with
  `local_command_outcome.kind` `failed`; it is stored as a warning notice, not as a reply of Claude.
- **A model in angle brackets** (`<synthetic>`) is not named in a footer.
- **A stop interrupts before it closes stdin**, because the CLI does not heed the end of its input while a
  tool runs. The interrupt also cancels the queued messages. It has 1.5 seconds, taken out of the 10 of the
  interrupt step of the stop order, so the bound of a stop is the same.
- **A denial never has an empty message.** Where the user gave no note, or one that shows nothing, the CLI
  is told "The user declined this request." The Go host sends an empty message: the CLI makes an empty
  error result of it, and the API then refuses that and every later turn of the conversation, also after
  a resume. Every other answer without the user's words already carried a fixed text.
- **A turn the CLI started by itself names no duration in its footer.** It is known from its first output
  on (47 ms were named for a turn of 1.4 s), and the earlier `requesting` status is no sure sign of a new
  turn, as a turn that runs sends it too.
- **The start-of-turn copy of a file is looked up by name**, so a file that is gone is not refused with
  `workspace.file_not_found`; the path is confined to the root as before. The answer is what is kept, and
  `none` when nothing is. Neither host keeps a copy for a deletion, and here a turn whose snapshots saw the
  file deleted also drops what an earlier turn kept of it. A file removed between turns, or in a turn
  without snapshots, still answers with the copy of the last turn that changed it, which is what the call
  is defined to give.
- **A subagent in the background may ask when the lead's turn is over** (FUG-665). The CLI starts subagents
  in the background by default, and names the one that asks (`agent_id`). Its request is bound to that run
  and not to a turn: it opens a card with or without a turn, outlives the end of the turn it was shown in,
  and is not disturbed by a later turn. It ends with the user's answer, the CLI's own cancel, the run's end,
  a Stop, the end of the session or a lock of the vault. After a Stop or the end of its run it asks under a
  new name, so what was asked before stays ended, also an answer that was on its way. A run that ended is
  refused, and so is the lead without a turn. A run the CLI never announced, as a forked skill is, asks as
  the lead does: in the lead's running turn, with which the request ends, and is refused without one. The
  decision is recorded in the turn that started the subagent. The Go host, in both its Claude and its Codex relay, refuses every request
  while no turn is active. The turn that started the run is not used as the binding, because an ended turn
  is remembered as cancelled and everything it asks is refused; keeping it open for this would let a late
  request of a stopped turn through.
- **A card of a subagent names it** by what it was started to do, cut to a line and in quotes, in the place
  of the label of a worker. A model wrote those words.
- **The "Prompt" row of a subagent shows its prompt.** The item keeps it in its protected content
  (`Prompt`, cut to 4 KiB, which is as much as the row shows: the item is sealed and stored again at each
  progress of the run); an item without one, from the Go host or from before, shows its description.
- **A turn whose last item was settled as unknown names no duration.** That item was written by the host
  that settled it, so the time the first host was down would count as work.
- **A log line of an approval names the tool only when it is one of the CLI's own**, from a list, or is a
  question. Other names, those of MCP tools for one, are chosen outside Fugue and may hold anything. The Go
  host's Claude relay writes no such line, and its Codex relay names the method.
- **A user message keeps what it was sent with** (FUG-683). Its sealed content has the user's own text, the
  names of the files (the field the Go host reads) and, in a field of the Rust host, each file's name, type
  and size. The type kept is one of the known ones (every `text/` type as `text/plain`, anything else as
  `application/octet-stream`), so nothing of the declared string, which is free text, is stored or served. The
  text files inlined for the vendor are not in the stored text. The bytes of a PNG, JPEG, GIF or
  WebP image are sealed in pieces of at most 1 MiB under the payload kind `message_attachment`, in one commit
  before the item that names them, while the session's payloads stay within 512 MiB of its 1 GiB. No schema
  change: a purge removes them as every payload of the session. Keeping them is best effort: over the budget,
  with a locked vault or a failed write the message is stored without bytes, and nothing is sent again. A
  lock that overtakes the delivery drops the whole content, as before, names included.
  `TranscriptService.ReadMessageAttachment` reads one image back, only through an item of the session asked
  about and only to the app client; `TranscriptRowSpec.attachments` names the files. The Go host ignores the new
  field. A PNG too large for the app to decode (192 MiB decoded) is kept without bytes.
- **A file or folder can go by its path alone** (FUG-704). `files` of Send, Steer and QueuePrompt carry a full path
  each, at most 32. The host opens none of them: it refuses a path with hidden or control characters or with an `@` the
  CLI could read as a mention, writes each one quoted on a line of its own after the user's text, under words that say
  it is data, and keeps it with the sealed message. It grants no access to the file. A later native harness reads the
  same references. The host says `takes_file_references` in the composer state; to a host that does not, the client
  writes the paths into the text.

## Consequences

- Each host reads what the other wrote. A transcript of the Rust host has a row for a steered message, and
  its calls can be in the state unknown, which the Go host already shows for runs.
- The Go host reads a message the Rust host left as `awaiting_vendor`, `not_delivered` or `delivery_unknown` as an
  ordinary message of the person:
  it does not read the status.
- A block of text is one row. What the CLI writes into the block that streamed when the message was sent stands above
  the message, as the CLI has it.
- A conversation that an empty denial already broke stays broken: the user has to start a new one.
- A session stays `ready` while a turn the CLI started by itself runs, as in the Go host.
- A session is `ready` while only a subagent waits for the user. The session list says that it needs the
  user and the card stands in the transcript; the composer takes a new message as between any two turns.
- A row of a user message of the Go host, or one stored before FUG-683, shows nothing of what was attached to it.
- A file git ignores is in no turn snapshot, so the diff of a turn does not name it, as in the Go host.
- A tool the CLI adds later is named by its method alone in the log until it is put on the list.
- The list of built-in terminal commands is of CLI 2.1 and only stands until the first turn.
