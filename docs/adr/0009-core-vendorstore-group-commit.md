# ADR 0009: the Rust vendor store commits queued appends together

- **Status:** Accepted (decided under the owner's authority, 2026-12-25)
- **Date:** 2026-12-25
- **Roadmap item:** FUG-604, FUG-563, under FUG-565

## Context

`docs/ports.md` rule 6 asks for a record of every change in behaviour or format. The Go store runs each
append in its own transaction, one commit and its fsyncs per vendor event. The owner decided to build
group commit in the Rust store (FUG-563).

## Decision

Tables, rows and sealed bytes are unchanged. `fugue-vendorstore` differs:

- appends wait in a queue of 64. When the storage thread is free it takes what is queued and writes it in
  one `BEGIN IMMEDIATE` transaction, with a savepoint per request, so a refused request is undone alone.
  There is no timer. No request is answered before the commit;
- a batch takes no further request once it holds 8 MiB of plaintext, which bounds how long the storage
  thread, and a vault lock waiting for the commit, are held. A payload over the size limit is refused
  before it is queued;
- a resume (`VendorSessionStateChanged` to `starting`) writes the state before it seals anything, so it
  may carry a payload, a title or an item. Go seals first: the row of a closed session refuses the
  payload count and the resume always fails. No current producer sends one;
- a batch commits under the vault epoch read at its start when it holds a protected request. If the vault
  locked in between, nothing of that attempt is committed; the batch is written again without the
  protected requests, which fail closed;
- if SQLite rolls the whole transaction back, or the commit fails, every request that was not refused on
  its own fails;
- a request whose caller leaves before the writer takes it is not written. One that was taken runs to its
  end, and its outcome is unknown to a caller that left;
- `close` refuses new appends and commits the queued ones;
- reads run on the storage thread of `fugue-storage`, so `session_changes_since` refuses a limit outside
  1 to 4096, which Go passes to SQLite;
- the plaintext of payloads, contents, raw events and titles crosses the API as `redact::Secret`.

The team tables and `team_*.go` are not ported.

## Consequences

Events of different sessions that are queued together become durable together. On a disk, four
sessions that append one event at a time cost about 0.25 commits per event; one session that appends
one at a time still costs one. The session host therefore appends the transcript facts that wait for
one session together (FUG-668, `docs/ports.md`).

## Alternatives considered

A timer that collects appends: it adds latency to a lone append. A commit per request on the storage
thread, as Go: it keeps the cost FUG-563 is about.
