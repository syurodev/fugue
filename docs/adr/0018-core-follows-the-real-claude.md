# ADR 0018: the Rust host follows the real Claude Code CLI where the Go host does not

- **Status:** Accepted (decided under the owner's authority, 2026-12-26)
- **Date:** 2026-12-26
- **Roadmap item:** FUG-660, under FUG-565

## Context

`docs/ports.md` rule 6 asks for a record of every change in behaviour or format. Until the first trial of
`fugue-hostd` with the real Claude Code CLI, both hosts were only run against scripted vendors. The trial
showed frames and timings the scripts did not have, and most of the resulting defects are in the Go host
too. The Go host is frozen.

## Decision

The stored form does not change. The Rust host differs from the Go host as follows; each was seen in the
trial unless it says otherwise.

- **The mode of a status frame is read.** `system/status` names `permissionMode`, also after the CLI left
  plan mode by itself. The session, its stored row and the composer follow it, read as the mode of
  `system/init`: an unknown value is kept as named and never sent back to a CLI.
- **A blank status that names a mode is no request.** It changes no activity.
- **A tool call that ran when its process ended is marked unknown**, at a close, an exit, a failure and a
  resume, as subagent runs and their calls already were.
- **A steered message is a row of the transcript**, stored when the vendor took it, under the turn it was
  steered into.
- **`[Request interrupted by user for tool use]` is silent**, as the other echo of an interrupt.
- **The command menu has the CLI's commands before the first turn**, from the answer to `initialize`,
  through the same filters and masks. That answer does not name the commands of the terminal alone, so
  the known built-in ones are left out until `system/init` names them.
- **A fold of file rows counts files**, not rows: an edit is a call and a change.
- **A model in angle brackets** (`<synthetic>`) is not named in a footer.
- **A stop interrupts before it closes stdin**, because the CLI does not heed the end of its input while a
  tool runs. The interrupt also cancels the queued messages. It has 1.5 seconds, taken out of the 10 of the
  interrupt step of the stop order, so the bound of a stop is the same.
- **A log line of an approval names the tool only when the name is letters alone**, or is a question. The
  names of MCP tools are chosen outside Fugue and may hold anything. The Go host's Claude relay writes no
  such line, and its Codex relay names the method.

## Consequences

- Each host reads what the other wrote. A transcript of the Rust host has a row for a steered message, and
  its calls can be in the state unknown, which the Go host already shows for runs.
- A steered message the user later cancels from the CLI's queue keeps its row.
- The list of built-in terminal commands is of CLI 2.1 and only stands until the first turn.
