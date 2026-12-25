# ADR 0008: the Rust core refuses data directories the Go host would open

- **Status:** Accepted (decided under the owner's authority, 2026-12-25)
- **Date:** 2026-12-25
- **Roadmap item:** FUG-603, under FUG-565

## Context

`docs/ports.md` rule 6 asks for a record of every change in behaviour or format. The Go host creates
the data directory with mode `0700`. When it serves, it also tightens that mode on the directory it
manages and refuses one owned by another user (`internal/hostapi/socket.go`); opening the store by
itself checks neither. The store follows a symlink at `fugue.lock` and `fugue.db`, cancels a query
whose caller's context ends, and passes driver errors, which can quote SQL, up the chain.

## Decision

The stored format, the schema bookkeeping and the lock are unchanged. `fugue-storage` differs:

- the data directory, after resolving its symlinks, belongs to the current user and its nine
  permission bits are exactly `0700`. The setgid bit a directory inherits from its parent is not
  looked at, as in Go. A broader mode is refused, not tightened;
- `fugue.lock`, `fugue.db` and a leftover `fugue.db-journal` or `fugue.db-wal` are regular files of
  the current user, never symlinks;
- `busy_timeout` is read back and verified with the other three settings;
- an error of the database carries SQLite's result code and none of the driver's text;
- a queued call runs, and may commit, after its caller is gone. The outcome of a dropped or timed
  out call is unknown, so a caller must not treat it as not done.

`fugue-hostd` takes the data directory lock through the same crate, so it now also refuses a network
filesystem, as the Go host does. Unlike the store and the Go host, `fugue-hostd` refuses a data
directory that is itself a symlink.

## Consequences

A data directory whose permissions were widened by hand, or whose database was replaced by a symlink
to another disk, is refused by the Rust host. A caller that needs to know whether a timed out write
happened has to read it back.

## Alternatives considered

Opening what Go opens: it would leave the database readable by others or written through a link.
Cancelling a queued call with its caller: a transaction could then be interrupted at any statement,
and the caller would still not know whether it had committed.
