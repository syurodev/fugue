# ADR 0006: the Rust core reads stored crypto JSON strictly

- **Status:** Accepted (decided under the owner's authority, 2026-12-24)
- **Date:** 2026-12-24
- **Roadmap item:** FUG-601, under FUG-565

## Context

`docs/ports.md` rule 6 asks for a record of every change in behaviour or format. The Go crypto code
reads envelopes and keyrings with `encoding/json`, which ignores unknown fields, lets a repeated
field overwrite or merge, matches field names without regard to case, leaves a missing or `null`
field at zero and never checks the keyring version. No Fugue writer produces any of those forms.

## Decision

The formats and every written byte are unchanged. `fugue-crypto` reads less than Go does:

- an envelope, its keyring and its KDF parameters are JSON objects holding every field exactly once
  under its exact name, and no other field; `null` is refused;
- a `[]byte` field is canonical padded base64 in a string: no array of numbers, line breaks or set
  trailing bits;
- every string is valid Unicode. Go reads invalid UTF-8 and a lone surrogate escape as U+FFFD, so
  it opens such an envelope for a caller whose key ID holds U+FFFD there;
- the keyring version is 1, checked when parsing and again when unlocking, and the unwrapped data
  key is 32 bytes;
- envelope JSON is at most 1,500,000 bytes, keyring JSON at most 16 KiB, and an envelope key ID at
  most 1,024 bytes (also refused when sealing).

Each of these refusals is `invalid_argument`, whatever Go answers for the same value: Go may open
it, or go on and answer `permission_denied` (a version 2 keyring with a wrong password, an envelope
with an unknown field and a changed tag). A value in none of these forms gets the same code from
both, and everything Go refuses stays refused.

A keyring that does not parse is `internal` in the Go keyring store, not `invalid_argument`. The
Rust keyring store must wrap the error of `Keyring::from_json` as `internal` in the same way.

## Consequences

A stored value edited by hand into one of these forms opens in the Go host and not in the Rust host.
The cases are listed with what Go does with them in `core/crates/crypto/testdata/parity.json` and in
`core/crates/crypto/tests/crypto/strictness.rs`.

## Alternatives considered

Reproducing Go's matching in Rust: it needs Go's case folding and merge rules for input that nothing
writes, and keeps two readings of one stored value.
