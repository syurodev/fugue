# ADR 0014: the Rust turn snapshots are stricter than the Go host's

- **Status:** Accepted (decided under the owner's authority, 2026-12-26)
- **Date:** 2026-12-26
- **Roadmap item:** FUG-622, under FUG-565

## Context

`docs/ports.md` rule 6 asks for a record of every change in behaviour or format. A turn snapshot
copies the files of a session's working directory into the data directory, diffs them, scans the
added lines for secrets and serves the start-of-turn content of changed files. The directory is
hostile input, and it can hold secrets that the user's git ignores. The Go host is frozen.

## Decision

### What is recorded

- The ignore rules of the user's repository apply also from above the session's directory: the
  `.gitignore` files of the directories up to the top of the enclosing repository and its
  `info/exclude`, next to the global excludes file. The Go host sees only what is inside the
  directory.
- A recorded file that a rule comes to cover is dropped from the shadow repository and its old
  content is pruned at once. A turn that already started keeps its start tree until it ends.
- A file the user's index tracks is recorded whatever a rule or the deny list says. The index is read
  from a copy in the shadow directory. An untracked file under a denied directory name stays out and
  is not counted.
- The enclosing repository is found without running git in it. A `.git` file is followed only to a
  linked working tree that points back, or to a submodule's directory under a repository above. A
  home directory, or the file system root, that ignores the whole tree is not taken as its
  repository.
- Of the user's global configuration only the excludes and attributes settings written in the files
  themselves are read; an included file is not.

### What a turn says

- `complete` means every change is listed. It is `partial` when a name git refuses or a directory
  that cannot be opened was left out, when the user's index could not be read, when an ignore rule
  changed during the turn, or when a repository appeared inside the directory. Files of a repository
  that stopped being one during the turn are counted, not listed as added.
- The end of a turn reports whether the secret scan covered every added line, also when it found
  nothing. No attribute of the tree can hide a file's lines from the scan.
- The whole end of a turn has one time cap.

### Repositories inside a session's directory

- The host finds them with `Turns::nested_repositories` (submodules included; linked working trees,
  bare repositories, links and denied directories left out; bounded in depth and number) and passes
  each as a directory of its own. The outer directory leaves out what is below another directory of
  the call, so nothing is reported twice. The Go host skips such a repository.
- A directory and one inside it count as one for the overlap of sessions.
- The files listed and the baselines kept are shared over the directories, and the bound of
  directories worked on at once is the host's, not one call's.

### Robustness

- A FIFO or a device where git reads its rules is refused before git runs, and a directory that used a
  whole cap is left out of turns for a while, longer each time.
- A shadow repository that fails in a way damage would explain is made anew when no turn holds a
  snapshot in it. The temporary files of a killed git are removed, and a clean-up that outlived its
  host is locked out.
- A session's directory must be given by its canonical path, checked where it is used.
- The shadow repository is readable by its owner only.

## Consequences

- Trees differ from the Go host's where a cached file becomes ignored, or the user tracks a hidden
  one. The parity vectors do not cover those cases; `core/crates/snapshot/src/tests` does.
- A session directory reached through a link gives no diff until the host passes the resolved path.
- A snapshot walks the directory once before git does, and reads the user's index when it changed.
