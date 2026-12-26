# ADR 0016: workspace memory in the Rust core is stricter than in the Go host

- **Status:** Accepted (decided under the owner's authority, 2026-12-26)
- **Date:** 2026-12-26
- **Roadmap item:** FUG-627, under FUG-565

## Context

`docs/ports.md` rule 6 asks for a record of every change in behaviour or format. Memory entries, an imported
file and a search query are text the host does not trust, and what is stored reaches a model and an exported
file. Both hosts use the same tables and the same `fugue-memory/1` exchange file. The Go host is frozen.

## Decision

### Secrets

- The successor, the root name and the path of an anchor are refused like the other fields, on a write and in
  an imported entry. An import file name that holds a secret is refused.
- An export also refuses a stored secret in an id, a successor or an anchor, as an older host could have
  stored it. The refusal does not repeat an id that holds one.

### Bounds

- An invalidation reason is at most 4 KiB, a successor 1 KiB, an entry 32 anchors, a root name 256 bytes and
  an anchor path 4 KiB (`memory.too_large`).
- A search query is at most 4 KiB and 128 tokens.
- An import file holds at most 20 000 entries. An imported id is at most 256 bytes, a content hash 128, the
  metadata of an entry 1 MiB and the frontmatter 64 KiB. A heading is shown up to 1024 bytes.

### Import

- An entry whose id another workspace uses is rejected in the preview. Go offers it, and the apply fails as a
  taken label.
- The YAML of a file is a plain subset of what Go reads: no alias, anchor, tag or second document, no deeper
  nesting than the format has, numbers in plain digits, `true` and `false` only, and no raw U+0085, U+2028 or
  U+2029 (YAML 1.1 breaks a line there and YAML 1.2 does not). Every file either host exports is in it,
  except a Go export of an entry with U+2028 or U+2029 in its metadata, which the preview rejects as invalid
  metadata.
- An export writes a text with U+2028 or U+2029 double quoted and escaped. Go writes them raw. Both hosts
  read the Rust form.

### Agent tools

- The arguments of a tool are matched with their exact names. Go refuses an unknown name too, but takes a
  known one in any letter case.

## Consequences

- A write or an import the Go host accepts can be refused here, when a field is over its bound or a successor
  or anchor looks like a secret. An entry the Go host stored over a bound is still read, listed and exported.
- A file written by hand, or an export of Go with a line separator in the metadata of an entry, can be refused.
