# ADR 0019: the Rust host keeps a write-ahead log

- **Status:** Accepted (FUG-564)
- **Date:** 2026-12-29
- **Roadmap item:** FUG-564, under FUG-565

## Context

Every acknowledged event is one commit with `synchronous=FULL`. With the rollback journal a commit
writes the journal and the database, flushes several times and makes and removes a file. A scratch
measurement (FUG-562) put a write-ahead log at about a third fewer bytes a commit, and more when
what the file system writes for itself is counted.

## Decision

`fugue-storage` opens `fugue.db` with `journal_mode=WAL` and `synchronous=FULL`. The specification is
storage-security §2.

- `NORMAL` is refused: it flushes the log only at a checkpoint.
- Where the log cannot be had (another program holds the database, or the file system lacks the
  shared memory) the host stays on `DELETE` with `FULL` and tries again at the next start.
  Refusing would stop the app where it works today and gain nothing in durability.
- `-wal` and `-shm` are checked as `-journal` is and made `0600` before SQLite takes them up.
- A change that removes or overwrites what must not be found again calls `erase_log` after its
  commit, which empties the log or reports that it is not done. The storage thread tries again after
  each later call, at the stop and at the start.

## Consequences

Whoever copies `fugue.db` while a host runs, or after one was killed, needs the `-wal` too. A
program that keeps a read transaction open lets the log grow until it ends, and holds off the
removal of what a purge removed. A host that knows only the rollback journal opens the data: its own
setting folds the log in.

## Alternatives considered

`locking_mode=EXCLUSIVE` needs no `-shm` and no program could hold up a checkpoint, but it locks
every other program out of the database for as long as the host runs. Staying on `DELETE` keeps one
file and pays for it at every commit.
