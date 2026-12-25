# ADR 0013: the Rust accounts and login are stricter than the Go host

- **Status:** Accepted (decided under the owner's authority, 2026-12-26)
- **Date:** 2026-12-26
- **Roadmap item:** FUG-626, under FUG-565

## Context

`docs/ports.md` rule 6 asks for a record of every change in behaviour. Porting the accounts, secrets
and login services of `internal/app` showed places where a lost caller or a failed step leaves the Go
host in a worse state than it needs. The secret store and redactor are ADR 0011.

## Decision

### Accounts

- A vendor has one account: the one its own CLI is signed in to. There is no per-role choice of an
  account. `fugue-hostd` registers the Claude account only.
- A login succeeds only when the check run after it says the CLI is signed in. The Go host also
  accepts the last known state when that check fails.

### Login

- A caller that goes away before `StartLogin` has answered stops the login: nobody holds its id. The
  Go host leaves it running.
- A `command_id` of a login code is at most 128 bytes, because the host keeps it.
- Writing a pasted code is bounded to 12 seconds, so that a CLI that does not read its stdin cannot
  hold later codes. Codes are written one at a time, and a command is remembered even when its
  caller went away.

### Secrets

- A change is masked in text written after it before it is answered, and a command is remembered only
  then, so that a repeat is not answered earlier. The Go host remembers it first.
- When the values cannot be read again after a change, the change is still answered, and everything
  the redactor covers is withheld until a read succeeds. The Go host keeps serving with the old
  values.
- A value over 64 KiB is refused before the command takes a write slot.

### The accounts book

- Refreshing tokens runs in a task of its own: a caller that goes away cannot lose tokens the
  provider has already rotated.

## Consequences

`ListAccounts`, the `quota` topic and a `CheckAccounts` without vendors show one account where the Go
host shows three, and `CheckAccounts` and `StartLogin` refuse Codex and agy until they are ported.

A requirement for the session runtime: it takes the adapter's registry from the accounts service and
reports rate limits and failures there; until then only checks and logins change an account.
