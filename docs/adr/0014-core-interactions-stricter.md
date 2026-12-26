# ADR 0014: approvals and UI actions in the Rust core are stricter than in the Go host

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
- A stopped turn drops the answers not yet delivered, and every stopped turn is remembered (up to 1024), not only the
  last of a session. A withdrawn request, a vault lock and the host stopping drop undelivered answers too.
- An answer not delivered before the deadline of its request is dropped.
- An answer without the host's incarnation is refused, also when it is empty.
- A workspace configuration change stops a request that still waits from recording a session grant.
- One session may hold 32 open vendor requests; Go bounds them only per host. Resolved requests are bounded to 256.
- An option chosen twice in one answer is refused.

### Cards

- A run of 8 or more line breaks, or of 80 or more blanks on a line, is written as `\u{A*500}` or `\u{20*400}` and counts
  as a hidden character: padding cannot push the rest of a command out of sight.
- A title, a button label or an explanation that is cut ends in an ellipsis.
- Hidden characters in the description of a grant's scope are flagged.
- The shell rules of ADR 0012 raise the risk of a relayed command and never lower it: a push, a download piped to a
  shell, a deploy, a removal outside or `sudo` is high; a line that cannot be read in one way (expansions, redirections,
  non-ASCII outside quotes, more than 4096 bytes) or that sets a variable is medium, where Go shows no risk.
- The Unicode tables are those of the crates (16 and 17); a code point a table does not know is escaped.

## Consequences

- A user who was asked once may be asked again where Go would have reused an answer.
- "Medium risk" appears on more vendor commands than in the Go host.
- A vendor that sends one request id for two different requests gets neither allowed.
