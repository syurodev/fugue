# ADR 0011: the Rust secret store and redactor are stricter than the Go host

- **Status:** Accepted (decided under the owner's authority, 2026-12-25)
- **Date:** 2026-12-25
- **Roadmap item:** FUG-640, under FUG-565

## Context

`docs/ports.md` rule 6 asks for a record of every change in behaviour. Porting `internal/secrets`
and `internal/secretstore` showed places where a lost caller, a lock or hostile input leaves the Go
host in a worse state than it needs.

## Decision

- A write of a secret or its removal commits only while the vault is still in the unlocked epoch the
  call started in.
- A secret command runs in a task of its own: a caller that goes away leaves nothing unmasked,
  unannounced or unremembered.
- A `command_id` of a secret command is at most 128 bytes, because the host keeps it.
- The matcher of known values is sized by the values it holds and wiped on drop. A known value that
  is not UTF-8 masks whole characters.
- The detector has no list of allowed keys or paths. Nothing in the Go host sets one, so a port of
  it would be an untested way to stop masking.
- A stored row that does not open is left out of the known values, and the rebuild installs the
  others before it reports the error. The Go host gives up on the whole set.
- A vendor session can read neither the `secrets` snapshot nor its changes.
- Secret writes are tracked, at most 32 at once, and the host can wait for them at shutdown.
- A key of a `KEY=value` line may hold characters this Unicode version does not assign, and its
  name counts with and without the camel-case split.

## Consequences

- The case and letter tables are those of the Rust toolchain and `regex`, not of the Go host. For a
  character one of them knows and the other does not, the two may still differ: a key that is
  refused here because the character is assigned as something other than a letter or digit, or a
  name whose upper case differs.
- A redaction already running when the vault locks finishes with the values it started with, and
  holds them until it returns. Making the lock wait for scans would delay the wipe of the key.
