# ADR 0017: the Rust work item store is stricter than the Go host

- **Status:** Accepted (decided under the owner's authority, 2026-12-26)
- **Date:** 2026-12-26
- **Roadmap item:** FUG-628, under FUG-565

## Context

`docs/ports.md` rule 6 asks for a record of every change in behaviour or format. Work items hold titles,
steps and notes sealed under the vault, and take text the host does not trust: what a tracker's tool
returned in a session, prompts and agent messages searched for keys, and the files of a repository. Both
hosts use the same tables. The Go host is frozen.

## Decision

The stored form does not change. The Rust store differs from the Go host only where it refuses or bounds
what Go accepts, withholds what a vault lock under way should withhold, or does not copy a defect. The
list, with each reason, is in the FUG-628 section of [ports.md](../ports.md).

## Consequences

- Each host reads what the other wrote, also past a bound: the bounds apply to writes and to what is
  parsed, not to stored rows.
- A client of the Rust host can get a refusal where the Go host accepted: a text past a bound, a step id
  used twice, or a write overtaken by a vault lock.
- The host follows the same rule for what it links by itself and reads of pull requests (part 3): a session can
  make and link only a bounded number of items, and a link the Go host would make from a failed tool call is not
  made.
