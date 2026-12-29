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
- A recorded file that a rule comes to cover is dropped from the shadow repository, its baselines are
  forgotten, and its old content is pruned as soon as no snapshot taken before holds it: when the last
  such turn ends, else at the next start of a turn. The shadow repository keeps a mark until the
  prune has run, so a host that ends first leaves it to the next one or to a clean-up.
- A file the user's index tracks is recorded whatever a rule or the deny list says. The index is read
  from a copy in the shadow directory.
- A denied directory name (`build`, `node_modules` and so on) stays out, silently, where the user's
  index tracks nothing under it. Where it does, the directory's untracked files that no rule ignores
  are recorded too; a denied name below it stays out. A directory that a rule ignores by itself is
  not looked into. Over 1,000 such files, over 512 such directories or over 64 KiB of their paths,
  what is over stays out and the turn says `partial`.
- The enclosing repository is found without running git in it. A `.git` directory needs `HEAD`,
  `objects`, `refs` and the owner of the session's directory. One of another owner is passed over,
  and the turn says `partial`, since git uses it where the user says it is safe. A `.git` file is
  followed only to a linked working tree that points back, or to a submodule's directory under a
  repository above.
- A repository that ignores the whole directory and tracks nothing in it is not taken as its
  repository, but its rules are still asked, as if the directory were its top, so that the files it
  names as secret stay out. Where they ignore any name there, nothing is recorded and the turn says
  `partial`. The rules of a home directory or the file system root that ignores the directory, such
  as a repository of dot files, do not apply at all.
- Of the user's global configuration only the excludes and attributes settings are read, included
  files too. A conditional include is evaluated outside any repository, so one that depends on the
  repository does not apply.

### What a turn says

- `complete` means every change is listed. It is `partial` when a name git refuses or a directory
  that cannot be opened was left out, when the user's index or a rules file above the directory
  could not be read as git reads it, when an ignore rule changed during the turn, or when a
  repository appeared inside the directory. Files of a repository that stopped being one during the
  turn are counted, not listed as added. A linked working tree inside the directory, one whose git
  directory points back to it, is left out on purpose: one that was there when the turn began is not
  counted, one that appeared during the turn is. A file that both snapshots left out for the same
  reason and that the turn did not touch is not counted (FUG-675; `docs/ports.md` says how that is
  told); a directory that cannot be opened is always counted, and so is a file left out as too large,
  unreadable or for its name, or a repository inside, that the turn deleted or moved away.
- The end of a turn reports whether the secret scan covered every added line, also when it found
  nothing. A file git takes for binary is not read, so it makes the scan incomplete. No attribute of
  the tree can hide a file's lines from the scan.
- The whole end of a turn has one time cap.
- The list of changed files is bounded by 2,000 entries and by 512 KiB once encoded; the rest is
  counted as skipped. The Go host bounds it by count alone, and a list of long paths is then over the
  payload limit of an item.
- A notice escapes every control and format character of a file name and the line and paragraph
  separators.

### Repositories inside a session's directory

- The host finds them with `Turns::nested_repositories` (submodules included; linked working trees,
  bare repositories, links and denied directories left out; bounded in depth and to 64) and passes
  each as a directory of its own. The outer directory leaves out what is below another directory of
  the call, so nothing is reported twice. The Go host skips such a repository.
- A directory and one inside it count as one for the overlap of sessions.
- The files listed and the baselines kept are shared over the directories, and the bound of
  directories worked on at once is the host's, not one call's.

### Robustness

- A FIFO or a device where git reads its rules is refused before git runs, and so is a rules file in
  the tree over 1 MiB or a `HEAD` or `commondir` over 4 KiB, since git holds such a file in memory.
  A rules file above the directory is refused over 16 MiB.
- A directory that used a whole cap, in a turn or while it was primed, is left out of turns for a
  while, longer each time, and the reason is given to the host. Waiting for the repository or for a
  place does not count.
- A turn's start waits a quarter of its cap for a directory that is being primed, then leaves it out.
  It gives the same part of its time to naming a directory, so one that does not answer leaves the
  others theirs.
- What reads a work tree runs off the async threads: at most one call per directory of each kind
  (naming it, searching it, reading it, following the dot links of a home) and 32 in all, so a mount that does not answer does not use
  up the threads that others need. A call that has been out for a whole cap makes the next of its
  kind fail without a wait.
- The shadow repository of a project that is gone is removed only after seven days without use. A
  directory that cannot be asked about is not gone. The Go host removes it at once, when its clean-up
  is called.
- One call does not take every place (with three or more), and priming never does (with two or
  more), so that a turn does not wait behind a cold directory.
- A shadow repository that fails is checked by itself (`git fsck --connectivity-only` and a read of
  every object) and made anew only when that finds damage and no turn holds a snapshot in it. A
  project that changes under a snapshot keeps its shadow. A turn gives that check a quarter of its
  cap; one that did not end is left to priming and the clean-up.
- The temporary files of a killed git are removed, and a clean-up that outlived its host is locked
  out.
- A session's directory must be given by its canonical path, checked where it is used. git stores
  nothing it read by a path of its own: the files are read through the directory that was checked,
  go to `fast-import` as blobs, and the index takes them by their hashes. git still follows a path to
  list the files, read the ignore rules and compare, also when started inside that directory (on
  Linux), so a directory swapped for a link can change which names are recorded, not whose bytes.
- A shadow repository still over its disk ceiling when packed is kept and reported: a new one would
  be as large. The Go host removes it.
- The shadow repository is readable by its owner only.

### In the host

The Go host records whatever its ignore rules leave, credentials included.

- Where the user's directory holds them, the known places of credentials are not read:
  `services/snapshots/credentials.rs` lists them. They are keys and keyrings, cloud, package and
  container registry logins, password stores, the files and transcripts of the vendor CLIs, browser
  profiles and shell histories, and on macOS the keychains and browser profiles under `Library`.
- For a session in the home directory, or above it, the snapshot of that directory records no dot
  entry at the top of the home, and nothing below it that a link among them leads to. A repository
  inside is a directory of its own, recorded by its own rules, also a file such a link names (a
  `~/.tool-token` that leads into a repository of dot files). A project under a dot entry that is a
  session's directory itself, such as `~/.config/nvim`, is recorded, without the listed places.
- `CLAUDE_CONFIG_DIR`, `CODEX_HOME`, `CLOUDSDK_CONFIG`, `GH_CONFIG_DIR` and `GNUPGHOME` are not read
  as a whole, so a session inside one gets no diff; where one of them resolves to the home directory
  or holds it, only its known credential files are left out. That is decided when the host starts. Of
  the directory `XDG_CONFIG_HOME` names, the credential places are left out.
- A relative value of those variables is taken against each directory of a turn, as a program started
  there takes it, and one of dots alone (`.`) leaves out the known files only. A program that a
  session starts in another directory reads a place that is not left out.
- Links among the protected places are resolved at every call, those of the home's dot entries only
  for a call on the home or above it. A link that does not answer stops the snapshots that need it: a
  listed place every snapshot, since what it covers is then unknown, a dot link of the home those of
  the home. A home that is there and cannot be listed is not recorded, since where its dot links lead
  is then unknown.
- This is a list: a credential kept anywhere else in a session's directory, in a file its ignore rules
  do not cover, is recorded. The secret scan warns of those it recognises in added lines.
- The clean-up runs. The Go host never calls it, so its shadow repositories only grow.
- One start of a turn has 8 s for the search for repositories and the snapshot together, under the
  session runtime's 10 s, so that a slow directory is left out and the others are recorded.
- A stop or a close ends the wait for a start.
- A turn that ends because the host stops gets no end snapshot and says `unavailable`, so it has no
  secret notice either. The turns that end with their session share one cap.
- The priming of a session that ends is stopped and not waited for. The Go host waits.
- A secret scan that was incomplete and found nothing is logged, not shown: a warning on every turn that
  adds a binary file would teach the user to ignore the notice.

## Consequences

- Trees differ from the Go host's where a cached file becomes ignored, or the user tracks a hidden
  one or files under a denied directory name. The parity vectors do not cover those cases; `core/crates/snapshot/src/tests` does.
- A session directory reached through a link gives no diff until the host passes the resolved path.
- A snapshot walks the directory once before git does, and reads the user's index when it changed.
