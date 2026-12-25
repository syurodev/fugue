# ADR 0007: the Rust vault never waits for a key derivation to lock

- **Status:** Accepted (decided under the owner's authority, 2026-12-24)
- **Date:** 2026-12-24
- **Roadmap item:** FUG-602, under FUG-565

## Context

`docs/ports.md` rule 6 asks for a record of every change in behaviour. The Go vault holds one mutex across
`Setup`, `Unlock` and `Lock`, so `Lock` waits out a running Argon2id derivation. The Go host's vault service
adds the one-attempt-at-a-time rule and the backoff above it. In an async host a lock that waits can be
dropped by its caller before it has happened, and a derivation whose caller is gone keeps running.

## Decision

- `lock` is synchronous and does not wait for a derivation or a store call. A setup or unlock that began
  before it never installs its key. It still succeeds where Go's does (setup returns the recovery key),
  and the vault ends locked as in Go; subscribers and guards do not see the short unlocked state Go shows.
- Setup and unlock run whole on a tracked blocking thread. A caller that goes away neither frees the
  attempt slot nor escapes the failure count. `shutdown` locks, refuses new work and drains.
- After a lock overtakes an unlock, that derivation still holds the attempt slot until it ends: the next
  attempt meanwhile is `vault.rate_limited` for 1 s. The overtaken unlock returns `Ok` while the vault is
  locked, so the host answers from `snapshot()`, never from `Ok(())`.
- A setup whose caller is gone before the keyring is stored stores nothing (`canceled`): the recovery key
  could never be shown. The SQL store asks again on the storage thread, right before the insert. A window
  remains: a caller that goes away during the insert, or after it and before it reads the result, leaves a
  stored keyring whose recovery key is lost. The Master Password still opens it.
  The host awaits a setup in the request's own future and never spawns it: a disconnect then drops the
  future, which is how the vault sees that the caller is gone.
- The one-attempt rule and the backoff are part of the vault, not of the host service above it.
- The store creates a keyring and never replaces one. A setup that finds a keyring in a vault that
  believed it had none moves it to locked.
- A lock guard that panics does not stop the other guards or the wiping of the key.
- The backoff reads the injected wall clock. A clock set back restarts the current delay; Go's monotonic
  reading has no such case. A clock set forward ends the delay early.
- Ending a purge barrier that never began does nothing; in Go it cancels out the next barrier.

## Consequences

Stored formats are unchanged. The host service that ports `app.VaultService` keeps the principal check and
maps `permission_denied` to `vault.invalid_passphrase` and a missing keyring to `vault.not_configured`; it
reads `vault.rate_limited` delays from the vault instead of counting itself.

## Alternatives considered

Holding the lifecycle across the derivation as Go does: it needs an async `lock` that a dropped caller can
cancel, or a blocking one that stalls a runtime thread for a whole derivation.
