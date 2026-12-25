# ADR 0010: the Rust URL policy and transcript projection are stricter than the Go host

- **Status:** Accepted (decided under the owner's authority, 2026-12-25)
- **Date:** 2026-12-25
- **Roadmap item:** FUG-619, under FUG-565

## Context

`docs/ports.md` rule 6 asks for a record of every change in behaviour or format. `internal/urlpolicy`
and `internal/transcript` read vendor output, which is untrusted, and the Go host is frozen. Porting
them showed places where the Go code accepts an address it means to refuse, or where hostile input
costs more than it should.

## Decision

The URL policy of `fugue-urlpolicy` accepts nothing the Go package refuses, and refuses more:

- a host is checked for non-ASCII letters before it is lower-cased. Go lower-cases first, so the
  Kelvin sign and the capital dotted I pass as `k` and `i`;
- a host that still holds `%` after unescaping is not public;
- a link badge never shows a control, bidi or invisible character, written or percent-encoded. To
  the set Go names this adds U+061C, the soft hyphen, the Hangul and Mongolian fillers, the line and
  paragraph separators, the format characters up to U+206F, the variation selectors, the interlinear
  marks and the tags. The same set is dropped from image descriptions, and an address with a literal
  U+061C is not openable;
- schemes and hosts are matched in ASCII only, so `MAİLTO:` and `localhoſt` are not read as `mailto:`
  and `localhost`;
- a `file:` URL whose path is not UTF-8 or holds a NUL names no path.

`fugue-transcript` differs from the Go package:

- the address of a fetched page and the path of a diff without headers pass the redactor. Go leaves
  both unmasked, so a secret that the stored text writes with JSON escapes shows there;
- a count too large to read is unreadable where Go's wraps around, and durations, counts and token
  sums saturate;
- a number of a tool input outside the 64-bit range reads as Go reads it on x86-64, on every platform;
- a stored time is read as RFC 3339 only;
- the live view publisher holds a bounded number of pending and completed items and drops the oldest;
- command titles are read in linear time, and table cells under a repeated column name share one copy
  of their text. Both give the same result as Go.

The Unicode tables differ: U+A7CE, U+A7D2 and U+16EA0, for example, are letters to Go and not to the
pinned regex, which only changes the verb shown for a tool name that holds one.

Parity vectors written by Go tests hold everything else the same. Each difference in the URL policy
is marked in its vectors or covered by a Rust test.

## Consequences

A link that the Go host opens can be refused by the Rust host, for hosts no ordinary page uses. The Go
behaviour listed first is a defect there; it is reported, not fixed, because the Go core is frozen.

A requirement for the host port: `project()` and `extract_subagents()` take no redactor, as in Go, so
row labels, commands and subagent text are read from the stored text as written. A secret that the
stored text writes with JSON escapes is decoded there and not masked. The host has to mask what it
shows from a projection, or give the projection a redactor, before it serves rows.

## Alternatives considered

Keeping Go's reading exactly: the Rust host would carry known ways past the public-address rules.
