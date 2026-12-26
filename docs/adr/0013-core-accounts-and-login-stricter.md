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
- A check records nothing when a check begun after it, or a failed turn that asked for a login,
  already set the account. So a slow check cannot undo a login that ended meanwhile. The Go host
  records whichever ends last.

### Login

- A caller that goes away before `StartLogin` has answered stops the login: nobody holds its id. The
  Go host leaves it running.
- A cancel that arrives while the CLI is still being started ends the start and reports the login as
  cancelled. The Go host lets the start finish, then stops the process.
- The `login` snapshot lists a login once its process has started, because a start that fails
  publishes nothing. The Go host lists it from the moment the vendor is reserved.
- The outcome of a login is published before anything of the next login of that vendor. The Go host
  does not order the two.
- A `command_id` and a `login_id` of a login code are at most 128 bytes each, because the host
  keeps them.
- Writing a pasted code is bounded to 12 seconds, so that a CLI that does not read its stdin cannot
  hold later codes. Codes are written one at a time, and a command is remembered even when its
  caller went away.

### Stopping the host

- A host that closes kills every login and check at once and waits until they are gone, also a login
  being cancelled and a check started for a caller that left.
- An exit that does not close (a second stop signal, the stop deadline, a failed server) first sends
  `SIGKILL` to the process group of every CLI still running, and does not wait for them to end.
  Nothing is started after that. A CLI being forked at that moment is waited for, for at most one
  second; one that takes longer is not reached if the host is gone before the fork returns. A
  process that left its group is reached through the scope (`cgroup.kill`) or, without a scope,
  when the host can still tell that it descends from a CLI (FUG-621); otherwise it is not reached.
  A host ended by a signal it does not handle, `SIGKILL` among them, stops nothing.

### Secrets

- A change is masked in text written after it before it is answered. A repeat of a command that is
  under way waits for the first and gets its answer, after the masking; it does not run while the
  first is under way or after the first has answered, so it cannot bring back a value that a later
  command replaced. One case is left: a first that ends with no answer, by a panic after its write,
  frees the command, and a repeat then runs it again. The Go host remembers a command before it
  masks, and so may answer a repeat before the value is masked.
- A transcript response of several items is built again when a protected value changes while it is
  built, and is refused as unavailable after three such builds. The Go host returns it as built.
- When the values cannot be read again after a change, the change is still answered, and everything
  the redactor covers is withheld until a read succeeds. The Go host keeps serving with the old
  values.
- A value over 64 KiB is refused before the command takes a write slot.

## Consequences

`ListAccounts`, the `quota` topic and a `CheckAccounts` without vendors show one account where the Go
host shows three, and `CheckAccounts` and `StartLogin` refuse Codex and agy until they are ported.

A requirement for the session runtime: it takes the adapter's registry from the accounts service and
reports rate limits and failures there; until then only checks and logins change an account.
