# ADR 0012: the Rust workspace model and shell rules are stricter than the Go host

- **Status:** Accepted (decided under the owner's authority, 2026-12-25)
- **Date:** 2026-12-25
- **Roadmap item:** FUG-624, under FUG-565

## Context

`docs/ports.md` rule 6 asks for a record of every change in behaviour or format. `internal/shellrules`
decides what may run without asking and `internal/workspace` decides which files a client, a model or
a vendor process reaches. Both read hostile input. The Go host is frozen.

## Decision

### Shell rules

The Rust reader reads a small whitelist of shell syntax. It asks, as unparsable, about everything
else: `$` and backquote expansion, grouping and braces, here-documents and here-strings, process
substitution, `<>`, `&>` (bash redirects, `sh` runs the rest as a command; Go reads it as bash and
lets `go test &>f rm -rf /` pass), comments, an `=` or `#` that starts a word, control characters, non-ASCII outside
quotes, line continuation, globbed or altered redirection targets, empty commands and trailing
operators, and input fed to a shell or interpreter. In addition:

- wrappers (`env`, `sudo`, `timeout` and the like) are read only with the flags listed for them; an
  unknown flag, or a wrapper with no command, asks, as does a glob or altered word among those the
  wrapper takes, and a program name that starts with `-`. GNU `time`'s `-o`, `-f` and their long
  forms write files and are not listed. For `env` and `sudo` every word with `=` before the command is
  an assignment, also after `--`;
- only one digit glued to `<` or `>` is a descriptor (`dash` reads longer numbers as words). `>|&`,
  `!` after an output operator (zsh) and `>& -word` (bash closes and keeps `word`) ask;
- a shell or interpreter fed by a pipe or file is recognised behind option values (`-o errexit`,
  `--rcfile f`, `-W x`, `-r mod`, `-I dir`) and `+` options; `rbash`, `rzsh`, `static-sh`, `mksh` and
  `tclsh` are shells; `fish -C` is inline code;
- programs and options that run other text ask: reserved words, `find -exec` and `-delete`, inline
  interpreter code (also `php -B`, `-R`, `-E`), the wrappers this reader does not unwrap (`taskset`,
  `setarch`, `setpriv`, `coreutils`, `ssh-agent`, `emulate` and the like), and `go` with `-exec`,
  `-toolexec` or `-vettool`;
- `>>&` asks, and input duplicated from another descriptor (`<&3`) counts as fed input. A shell or
  interpreter also reads its input behind any long option that could take the next word, with
  `python -i`, `node -i` and the prompt modules (`-m code`, `asyncio`, `pdb`, IPython and the like);
- `let` asks, as do `unset` and `wait` with a `[`, and `test -v` or `-R` with one: the subscript is
  evaluated;
- `sed` brackets are read as GNU reads them, and what cannot be read exactly asks; `sed -i` outside
  the roots is destructive; `awk` redirecting to a string that starts with `/`, `~` or `..` asks;
- `docker` and `podman` with `type=registry` or `push=true` push;
- `git` asks for `-c` before the subcommand, `clone -c`, `-u`, `--config` and `--template`,
  `submodule foreach`, `rebase -x`, `bisect run`, `filter-branch`, `difftool -x`, `grep -O`,
  `--exec`, `--upload-pack`, `--receive-pack`, and `config` unless it plainly reads;
- `sed` asks unless every script can be read and holds no `e`, `w` or `W`; `-f` asks. `awk` asks when
  its program text holds `system`, `getline`, `@` or a single `|`, or is not all on the line;
- `hash` with a name, `read`, `getopts` and `printf -v` ask as assignments;
- `npm publish` under any abbreviation and `docker build --push` are remote pushes; every spelling of
  `cp`, `mv`, `ln` and `install`'s target directory counts; `chgrp` changes files; `chdir`, and a
  `cd` into `.git`, leave the roots;
- destructive targets also include `..`, `.git`, dot globs, more file commands and redirections, and
  writes after a `cd` out of the roots;
- `sudo`, `doas` and environment assignments ask on their own;
- an allow entry permits a command only if it matches both as Go's text prefix and word by word, and
  the command has no wrapper, assignment, altered word or glob.

### Workspaces and files

- A path is resolved one component at a time from the open root. A link that leaves the root on the
  way is refused even if it ends inside, as is an absolute target that reaches the root by another
  spelling. Only a regular file is opened.
- Protected directories are compared by device and inode, so another spelling of one is still
  protected. Nothing in the data directory or in Fugue's own part of the runtime directory (`<runtime>/fugue`,
  the whole `fugue-<uid>` directory the host makes when `XDG_RUNTIME_DIR` is not set, and the directory of
  the host's socket) is read, listed, searched or watched through a root that contains it. The rest of the
  runtime directory holds other programs' files, such as mounted shares, and is read like any other; as in
  Go, nothing writes it and it is not shown as a local file or image.
- A root marked invalid on load is refused by every file call. An open file is re-resolved inside its
  root on each poll, and is dropped when its root is revoked.
- Images are never served from a Fugue directory, also through a root that contains one.
- A `..` in a `~` path is refused; Go cleans it away first.
- Configuration files are read once, bounded to 1 MiB, from a regular file and not through a link.
  Keys match in their exact case. TOML 1.0 only.
- A change of `session.scratch_dir` or `teams.approve_every_diff_step` made outside Fugue waits for
  confirmation.
- A root written as one path that leads to another, through a link, is a change of the roots: it waits
  for confirmation, which writes where it leads. Every commit writes canonical paths. An accepted root
  that no longer canonicalizes to itself is invalid, never followed. The confirmation is bound to the
  file's hash and to the changes that were shown: `confirm_config` takes them, resolves the roots
  once and accepts nothing when they differ. This also holds for an unchanged file, so an accepted
  root that became a link, or an accepted copy the Go host wrote with one, waits.
- While an edit waits, `patch_config`, `add_root`, `remove_root` and `update_root` are refused; a
  patch over an edited file that cannot be read is refused too. `update_config` is refused while an
  accepted root leads elsewhere.
- A name in `fugue.toml` has at most 200 characters, no control character and no backquote. An error
  never carries a configuration key that looks like a secret, and at most 128 characters of one.
- `.gitignore` is bounded: patterns of more than 256 bytes or 16 wildcards are left out, and one walk
  has a fixed matching budget, after which the remaining rules do not apply. `files.exclude` has no
  such bound.
- A moved workspaces directory is protected like the Fugue home.
- A save is refused when the encoded file would pass 1 MiB, and looks at the file again before the
  rename. An editor that writes in the moment between still loses its edit, as in Go.
- A watched file that is notified is compared by content.
- `host.workspaces_dir` with a blank around it is refused when read.
- A workspace whose directories are too deep or cross a device keeps its record on delete. Delete
  gives a directory of its own tree the owner bits it lacks.
- The policy hook is called as soon as the new policy is stored, before `WORKSPACE.md` is written.
- A workspace name is bounded and holds no control character or backquote; in `WORKSPACE.md` such
  characters read as spaces. A root path holds none either, nor `|`.
- A private key header is a secret without its closing line.
- A failed database read is an internal error, never "not found".
- A directory listing leaves out names that are not UTF-8. A search stops after 500000 entries.
- Deleting a workspace follows no link and crosses no device.

Ignore patterns with non-ASCII characters match; in Go they match nothing.

An `awk` program that writes through a variable or a computed path is not asked about, as in Go.

## Consequences

The Rust host asks about more commands than the Go host, including ordinary ones that use variables or
grouping. A root whose files are links that leave and return stops resolving.

A requirement for the host port: these crates authorize nothing. The service decides who may call, runs
lifecycle calls on blocking threads, one at a time for a workspace, with each database step inside
`Store::call` (no file system work runs there), wires the policy hook to the session grants, drives the
watcher and timers, and calls `OpenFiles::retain_roots` after a configuration change.

## Alternatives considered

A full shell parser: every construct it accepts is one the rules must understand, and a gap allows a
command. `openat2` with `RESOLVE_BENEATH`: Linux only, and it does not report the directories passed.
