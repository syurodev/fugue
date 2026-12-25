# ADR 0008: the Rust core refuses data directories the Go host would open

- **Status:** Proposed in FUG-603; accepted when its PR merges
- **Date:** 2026-12-25
- **Roadmap item:** FUG-603, under FUG-565

## Context

`docs/ports.md` rule 6 asks for a record of every change in behaviour or format. The Go host creates
the data directory with mode `0700` but opens an existing one whatever its mode or owner, follows a
symlink at `fugue.lock` and `fugue.db`, and passes driver errors, which can quote SQL, up the chain.

## Decision

The stored format, the schema bookkeeping and the lock are unchanged. `fugue-storage` opens less:

- the data directory, after resolving its symlinks, belongs to the current user and has mode `0700`;
- `fugue.lock`, `fugue.db` and a leftover `fugue.db-journal` or `fugue.db-wal` are regular files of
  the current user, never symlinks;
- `busy_timeout` is read back and verified with the other three settings;
- an error of the database carries SQLite's result code and none of the driver's text.

`fugue-hostd` takes the data directory lock through the same crate, so it now also refuses a network
filesystem, as the Go host does.

## Consequences

A data directory whose permissions were widened by hand, or whose database was replaced by a symlink
to another disk, opens in the Go host and not in the Rust one.

## Alternatives considered

Opening what Go opens: it would leave the database readable by others or written through a link.
