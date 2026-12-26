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
  stored it, and one in the name of the workspace, which the file carries. The refusal does not repeat an id
  that holds one. It names at most 20 entries, each id and label cut at 128 characters, and counts the rest.
- A preview shows no workspace name and no heading that holds a secret. Both are scanned whole, then cut.
- A restore passes the checks of a new write as they are today: a revision that is over a bound below, or has
  a secret in an anchor name, is not brought back.

### Bounds

- An invalidation reason is at most 4 KiB, a successor 1 KiB, an entry 32 anchors, a root name 256 bytes and
  an anchor path 4 KiB (`memory.too_large`).
- A search query is at most 4 KiB. It is matched by its first 16 words and its first 16 blank-separated
  terms that differ in more than case. The others are dropped, not refused: such a query can find more than
  in Go, and a word asked for twice scores once. A NUL is dropped from a term (FTS5 reads it as the end of
  the string).
- A search holds the database for at most 2 s. SQLite is then asked to stop, and the call is
  `deadline_exceeded`.
- An import file holds at most 20 000 entries. An imported id is at most 256 bytes and holds no whitespace
  and no control character. A content hash is at most 128 bytes, the metadata of an entry 1 MiB, the
  frontmatter 64 KiB and the name of the imported file 1 KiB. A heading or a workspace name is shown up to
  1024 bytes.
- The 21st keyword and the 33rd anchor are refused while the file is read, so such an entry has no id in the
  preview. On a write the two counts are checked before anything is scanned for secrets.
- A preview holds at most 128 MiB, and so do the kept previews together: the oldest ones that are not being
  applied make room. A preview over it is `memory.import_invalid`; when every kept one is being applied the
  next is `unavailable`.
- A host builds one preview at a time; another is `memory.rate_limited` meanwhile, because the bound on the
  kept previews does not cover what a build holds. A build goes on when its caller has gone.
- A preview waits five seconds, together, for the anchored files of the entries the workspace already has;
  then it is `deadline_exceeded` and the place is free. The thread that is stuck keeps the names and one of
  the few file calls of the workspace until the file system answers. Go waits, and so does an apply of
  either host: one whose files never answer keeps its preview claimed.
- After its writes an apply reads the anchored files once more, for its answer, and waits five seconds; then
  what is anchored is shown as stale.
- An apply whose workspace cannot be opened writes nothing, answers why and leaves the preview for another
  try. An anchor has an empty hash only when its own file cannot be read.
- An expired preview is freed when it expires, by a timer that exists only while one waits. Go frees it at
  the next preview or apply.

### Import

- A body is skipped by its length also when its metadata is refused: the length is the last line of the
  fence, `body_bytes: N` in plain digits, written once, and the closing marker stands right after the body.
  Go looks for the next marker from the start of the body, so a block quoted there is offered as an entry of
  the file, with the author and the `verified` flag the quote gives it.
- A block that cannot be skipped like that damages the file: no heading or fence, a fence that closes at
  once or never, a length that is missing, repeated, not last or wrong, or no closing marker. Nothing after
  it is read. The preview shows the entries up to it, says why, preselects none, and every apply of it is
  `memory.import_invalid`. Go reads on and applies what it takes.
- This holds for a file as a host writes it, with metadata a reader refuses or with any one of its lines
  outside the bodies damaged. A file changed in more places, so that text of a body stands where metadata
  and framing stood, cannot be told from a file that says so.
- An entry whose id another workspace uses is rejected in the preview. Go offers it, and the apply fails as a
  taken label.
- A rejected entry is named by its id, label and reason, and its content is neither kept nor sent back. Go
  sends it, unless it holds a secret.
- The YAML of a file is a plain subset of what Go reads: no alias, anchor, tag or second document, no deeper
  nesting than the format has, numbers in plain digits, `true` and `false` only, no carriage return alone,
  and no raw U+0085, U+2028 or U+2029 (YAML 1.1 breaks a line there and YAML 1.2 does not). What either host
  exports is in it, with two exceptions, each an entry the preview rejects:
  - a Go export with U+2028 or U+2029 in the metadata of an entry, named as the line separator;
  - an export of either host with a keyword, or the root, path or hash of an anchor, that holds a line break
    and starts with a space or a line feed. `go.yaml.in/yaml/v3`, and so the encoder here, which writes its
    bytes, indents such an item of a list less than its header states, so a reader refuses it or takes
    another text. This reader refuses every block below the top level of an entry that states an indentation.
    Such an entry stays in the workspace and is exported, but cannot be imported.
- An export writes a text with U+2028 or U+2029 double quoted and escaped. Go writes them raw. Both hosts
  read the Rust form.

### Agent tools

- The arguments of a tool are matched with their exact names. Go refuses an unknown name too, but takes a
  known one in any letter case.

## Consequences

- A write or an import the Go host accepts can be refused here, when a field is over its bound or a successor
  or anchor looks like a secret. An entry the Go host stored over a bound is still read, listed and exported.
- A file written by hand, or an export with one of the two texts under Import, can be refused.
