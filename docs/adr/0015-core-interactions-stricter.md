# ADR 0015: approvals and UI actions in the Rust core are stricter than in the Go host

- **Status:** Accepted (decided under the owner's authority, 2026-12-26)
- **Date:** 2026-12-26
- **Roadmap item:** FUG-623, under FUG-565

## Context

`docs/ports.md` rule 6 asks for a record of every change in behaviour or format. `internal/interaction` and the approval
cards decide what a user's click allows. An answer must apply to exactly the request that was shown, and a card must not
read differently from what runs. The Go host is frozen.

## Decision

### Requests and answers

- The request id is the identity of what was shown. The content of a request never changes; other content is another
  request with another id. A vendor's answer is taken by that id, not by the operation id.
- A vendor request id used again with other content ends the earlier request, answered or not, and is refused. Go keeps
  the earlier card open, and its answer reaches the reused id.
- A stopped turn drops the answers to vendor requests not yet delivered, and every stopped turn is remembered (up to
  1024), not only the last of a session. A withdrawn request, a vault lock and the host stopping drop undelivered
  answers too.
- An answer not delivered before the deadline of its request is dropped.
- An answer without the host's incarnation is refused, also when it is empty.
- Whether a decision may still be delivered is asked when its write is next, under the session's write lock: a stop,
  a close, a turn that ended, a vault lock (undone or not) since the decision was taken hold it back.
- A vendor request id is never open twice: used again while its request waits, in the same turn or another, both are
  refused; used again after its answer, it is refused at once. Answering a request the vendor withdrew does nothing.
  A decision that cannot be written to a session that runs closes the session, so that the vendor does not wait.
- A workspace configuration change stops a request that still waits from recording a session grant, and ends the
  receipts a grant gave.
- A deadline passes when either the wall clock or the time since boot (suspended time included) says so: setting the
  clock back keeps nothing open.
- Taking back an answer that was not delivered is an event ("cancelled", or "expired"), so no list goes on saying it was
  answered. All state is changed before the first event is emitted.
- A replacement of a vendor request that is itself refused (too large, malformed) ends the earlier one too.
- The receipt of a question of Fugue's own tools carries its secret values: it is the one place they are handed out.
- A selection carries no questions, and its body has the limit of a question's.
- One session may hold 32 open vendor requests; Go bounds them only per host. Resolved requests are bounded to 256.
- One request holds at most 512 KiB of content, the requests that wait 3 MiB together, and all that is kept 16 MiB; past
  the last, what nothing can use any more goes first and an answer not yet fetched last, the oldest first. The requests
  that wait in one session hold at most 1.5 MiB, so that it cannot keep the others from asking.
- A result ages out after 10 minutes, as in Go, on either the wall clock or the time since boot. A receipt nobody
  claimed before its deadline ends as "expired", with an event, and its answers are dropped.
- An option whose label is blank, or reads as another's (invisible characters, composed form and blanks aside), is
  refused. An option chosen twice in one answer is refused.

- Every request of the vendor that has a usable id is answered. One that nobody can be asked about (a dialog, a
  subtype without a card such as an elicitation, an input over 256 KiB, a malformed body) is refused at arrival.
- A tool that needs the person is a question only when its questions can be shown. Without them it is allowed or denied
  like any other tool, with its whole input and no session grant, and the host refuses a question without questions.

### A grant for the session

"Allow for session" hands the vendor permission updates that then run with no card, so it grants what the card says
and nothing else:

- The vendor's suggestions are read into a closed type: rules that allow, added directories and the mode `acceptEdits`.
  The destination is the session. What is sent is built from what was read; nothing is passed through.
- Every effect is in the option's text, so it is part of what identifies the request and of the recorded decision.
- What is offered is listed, and anything else is no session grant; allowing once stays:
  - a whole tool only for `WebSearch` and one MCP tool named in full: a bare `Read`, `Glob`, `Grep` or `LS` reaches
    every file of the machine;
  - a `Bash` rule of one command without shell operators, whose program is named plainly and is not one `shellrules`
    knows to run what it is given (shells, interpreters, wrappers, package runners; `.exe` and letter case aside).
    `git:*`, `npm:*`, `cargo:*`, `make:*`, `docker`, `kubectl`, `go`, `yarn` and `pnpm` are offered although each can run
    any command: the card shows the rule as written, and the user decides;
  - a `WebFetch` rule of one host;
  - a rule or directory of files that is not `/`, the home directory or above it (in any letter case), above the working
    directory, or in `/proc`, `/dev` or `/sys`;
  - words that fit untruncated.
- `acceptEdits` is named by what the CLI does under it, not only "edits": it also runs its file commands (`mkdir`,
  `touch`, `rm`, `rmdir`, `mv`, `cp`, `sed`) in the working directory and the added ones. An added directory is read,
  and changed when edits are allowed.
- The mode the grant set is recorded like any mode change. The line of mode changes is held from the moment the answer
  is in until the grant is written, so a mode the user asks for after answering follows it. A hung answer holds back
  nothing that could be sent: a change needs the same session actor and the same input of the CLI, and one that waits too
  long gives up, says nothing was sent and can be asked again.
- What was granted lives in the CLI's process. Neither a change of the workspace policy nor a vault lock takes it back,
  and the adapter knows no request that does. Changing the permission mode ends the `acceptEdits` grant; rules and
  directories end with the process, so the user closes the session and resumes it.

### Defects of the Go host

Found by the review of the port; it keeps them, being frozen.

- It sends Claude's `permission_suggestions` back with only the destination forced, behind one fixed sentence: a
  suggestion can turn the permission checks off, open any directory, allow all of `Bash` or remove a deny rule, and the
  card shows none of it.
- A tool that needs the person and has no readable questions (`ExitPlanMode`, a tool of an MCP server, a malformed
  `AskUserQuestion`) becomes a question made of the tool's name, without the input, and every answer to it allows the
  call, "no" included.
- A request it cannot relay (over 32 KiB, an unknown subtype) gets a notice and no answer: the CLI waits for ever.

### Cards

- The card of `ExitPlanMode` shows the plan itself, and above it what the plan asks to run without asking
  (`allowedPrompts`), each entry readable. A card that cannot show the whole input says so, with its size.
- A run of 8 or more line breaks, or of 80 or more blanks on a line, is written as `\u{A*500}` or `\u{20*400}`, spaces
  and tabs counted apart, and counts as a hidden character. So does layout that keeps content off the first screen: many near-empty or comment lines, one
  line again and again, wide gaps that add up to 80 columns. A long input of varied lines is not padding: it is shown in
  its place, said to be cut where it is, and has to be read through.
- Two buttons or options that would read the same, cut or not and runs of blanks aside, are numbered.
- A title, a button label or an explanation that is cut ends in an ellipsis. A known option whose vendor words differ
  from ours, or that shares its kind with another, shows both: `Allow once (Yes, and run the hooks)`. An unknown option
  that takes one of our labels shows its id too.
- Hidden and right-to-left characters in the description of a grant's scope are flagged, and it is read for mixed scripts.
- Also flagged or escaped: full-width and mathematical letters, a Cyrillic or Greek word that reads as a Latin one, more
  than four combining marks on a character, U+1D159 and U+16FE4. A `\u{` typed in the input is written `\u{5C}u{`, so
  that it reads apart from an escape.
- The risk of a relayed command is the higher of its input and its summary, and never lower than the Go host's. The shell
  rules of ADR 0012 raise it: a push, a download piped to a shell, a deploy, a removal outside or `sudo` is high.
- A command the shell rules cannot read is read again, leniently, for the label alone. A high action named in the
  readable words is high whatever else is unreadable. It is medium when the unreadable part can itself run or choose a
  command (a substitution, `eval`, `bash -c` or `python3 -c` with a computed text, a variable as the program or the
  subcommand, a pipe into a shell, `xargs` of a command that changes things) or changes which program runs (`PATH`,
  `LD_*`, `GIT_*`). It is left as the Go host has it when the unreadable part is data: a variable as an argument, a
  leading comment, a continued line, a here-document into a program that is no shell, a loop over readable commands.
  `$(cat <<'EOF' … EOF)` is data too, in exactly that form: `cat` without arguments, a quoted delimiter and nothing
  after the here-document.
- The label knows a fixed set of programs that run others or their own code (shells, interpreters, wrappers, `watch`,
  `find`, `xargs`, `awk`, `git` hooks of a command, containers, package runners). A command can still hide from it;
  further programs are not findings against the pull request that brought this label.
- Plain redirections are read and not raised; one that writes outside is high.
- The Unicode tables are those of the crates (16 and 17); a code point a table does not know is escaped.

### UI actions

- A prefilled value may not hold a character that shows nothing, such as U+3164 or U+2800. `passwd`, `api_key`,
  `private_key` and `credential` are secret names too.

## Consequences

- A user who was asked once may be asked again where Go would have reused an answer.
- "Medium risk" appears on a few more vendor commands than in the Go host.
- The label is a hint on a card that is shown anyway. It reads text and runs nothing, so a command can hide what it does
  from it; only the card's own text says what is approved.
- A vendor that sends one request id for two different requests gets neither allowed.
