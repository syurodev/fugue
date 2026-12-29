# Releases

Two things: the packages of a version tag (below), and the stage A release gate on a release
candidate (RC), design `activation §5–6` and `verification §6–7`. The registry of the gate is
[verification.md](verification.md); the gates are in [quality-gates.md](quality-gates.md).

## Release a version

1. Merge to `main` and wait for its checks to be green.
2. Tag a commit of `main` and push the tag:

   ```
   git tag -a v0.0.1-beta.13 -m "beta 13" && git push origin v0.0.1-beta.13
   ```

3. The `build` workflow runs the tests of `core/` (ubuntu and macOS), the gates of the client
   (it calls `gpui.yml`) and the gate tests, builds and starts the Linux and the macOS packages,
   and only when all passed makes the release. macOS has one job: the package first, then the
   core tests on the same runner. GitHub often has no free macOS runner ("the job was not
   acquired"): run `gh run rerun <id> --failed`.

What a tag does:

- The tag is `v<major>.<minor>.<patch>`, optionally with `-alpha.<n>`, `-beta.<n>` or `-rc.<n>`,
  on a commit of `main`. Anything else fails before a package is built.
- With `-alpha.<n>` or `-beta.<n>` the release is a **pre-release** and is public at once.
  Without a suffix it is a **draft**: publish it by hand. A release candidate (`-rc.<n>`) is a
  draft pre-release: publish it only after `release-check` passed on it.
- It holds `fugue-desktop_<v>_amd64.deb`, `Fugue-<v>-linux-x86_64.tar.gz`,
  `Fugue-<v>-arm64.dmg`, `Fugue-<v>-arm64-mac.zip` and `SHA256SUMS` over the four. The notes say
  how to install and list the changes since the previous `v*` tag.
- A tag that was moved while its run went on gets no release.
- A tag that has a release already, published or draft, gets nothing: cut the next number. A run
  that failed before the release job can be run again (`gh run rerun <id> --failed`). If the
  release job itself failed and left a draft behind, delete the draft before running it again.

## Build the packages by hand

From any branch, without a release, as artifacts of the run (kept 14 days):

```
gh workflow run build.yml --ref <branch>
gh run download <run id> -n package-linux -n package-macos
```

Their version is `0.0.0-dev.<short commit>`.

On a developer's machine, with `cargo` and `jq`:

```
packaging/linux/build.sh 0.0.0-dev.1 dist    # Linux x86_64
packaging/macos/build.sh 0.0.0-dev.1 dist    # Apple silicon Mac
```

Linux also needs `dpkg-deb` and the libraries GPUI links (`libfontconfig-dev libfreetype-dev
libwayland-dev libx11-xcb-dev libxcb1-dev libxkbcommon-dev libxkbcommon-x11-dev`). A package built
there needs that machine's glibc or newer; releases are built on Ubuntu 22.04, and
`packaging/linux/check.sh` fails on anything newer than glibc 2.35. A Mac needs the Xcode command
line tools and the Metal compiler (`xcodebuild -downloadComponent MetalToolchain` when
`xcrun metal` is missing). A Mac build records the path of its target directory in gpui's shader
library, so give a package built by hand to others only if that path may be seen.

`packaging/linux/smoke.sh tar <archive>` starts the packaged app once on empty data under Xvfb.
`smoke.sh deb` installs and removes the package with `sudo`, and `packaging/macos/smoke.sh` writes
to `/Applications` and the real data directory: both are for a throwaway machine and run only with
`CI=true`.

## Install a release

**Linux** (x86_64, glibc 2.35 or newer): `sudo apt install ./fugue-desktop_<v>_amd64.deb`, then
start Fugue from the application menu or with `fugue-desktop`. Or unpack the `.tar.gz` and run
`fugue` in it. On Ubuntu 22.04 without a graphics card (software Vulkan) the window stays black.

Before the first start after an install or update, on either system, close any running Fugue, also
its host in the background (`fugue-hostd`, or `fugue` for the Go host): the new client would talk to
the old one. The packaged app starts the Rust host beside it with no setting.

**macOS** (Apple silicon, macOS 12 or newer): open the `.dmg` and drag Fugue to Applications, or
unpack the `-mac.zip` and move `Fugue.app` there. The app is signed ad hoc and is not notarised
(there is no Apple Developer ID), so macOS blocks it the first time. Do one of these once:

- Open it, close the warning, then choose System Settings, Privacy & Security, **Open Anyway**.
  On macOS 14 and earlier, Control-click the app and choose **Open** instead.
- Or remove the quarantine flag: `xattr -dr com.apple.quarantine /Applications/Fugue.app`

**Logs.** The host logs are in `<dataDir>/logs/host-<n>.log` (private files of at most 20 MiB;
five are kept, and the highest number is the newest), at level `info`; `SYNX_FUGUE_LOG_LEVEL`
(`debug`, `info`, `warn` or `error`) sets another.
The data directory is `~/.config/Fugue` on Linux and `~/Library/Application Support/Fugue` on
macOS.

## What the gate checks

`task release-check` on the RC, on Linux and on macOS:

1. `check`: every PR gate.
2. `probes`, the full `mutation` and `drill` (the A-E08 upgrade and downgrade drills of the Go
   host): run by this task only, on the RC.
3. `release-evidence`:
   - `TestReleaseEvidence` (build tag `release`, `cmd/fuguegate`) requires that every row with
     gate `release` in the registry is `Done`, and that every live record a live row names is
     valid for the RC (below). It fails with the exact list of what blocks the release.
   - `fuguegate release-evidence` writes `release-evidence.md` (RC commit, release rows,
     live records, CI run) only when the test's checks pass.

The twenty-fold repetition of the `core/` tests stays in `nightly.yml`; check that its latest
run on the RC's commit is green before tagging.

The RC must be the checked-out commit with no tracked change: the gate refuses anything else,
because tests that ran on other code say nothing about the RC.

## Live records

Evidence that needs a real account or machine is a record the owner creates by hand
(`verification V-06`). The stage A binary has no verification command (`activation A-06`: `fugue`
has only `serve` and `mcp-bridge`), so records come from the repository tool `fuguegate`:

```
go run ./cmd/fuguegate verify-live -id VR-E04 -notes "all three vendors relayed"
```

The command prints the checklist of that ID for the machine it runs on and reads `y` or `n` for
each step. It fills the rest: `revision` (HEAD, which must have no tracked change), `fugue_version`
(`git describe`), `schema_version` (highest migration at HEAD), `protocol_version` (`-protocol-version`,
default `v1`), `os`, `arch`, the UTC times, `result` (`pass` only when every step is `y`) and `covers`.
It writes `quality/records/<ID>/<date>-<os>.json` and refuses to overwrite one. It never reads
vendor output, prompts or account details, and it refuses notes that look like a secret or an email
address. A failed check is recorded with `result: fail` and needs `-notes`.

| ID | Check | Where | Extra input |
| --- | --- | --- | --- |
| `VR-E04` | `approval-relay`: real Claude Code, Codex and agy logins relay approvals verbatim, allow and deny carry the message back, Fugue answers nothing itself | Linux or macOS | none |
| `DA-E01` | `ubuntu-performance-thresholds`: the thresholds of `desktop-app §9` on the owner's Ubuntu machine | Linux | `-measure machine=<label>` |
| `DA-E02` | `ime-telex`: Telex over IBus on Wayland and X11 (run on Ubuntu), and the macOS Telex input source (run on macOS) | both, one record each | none |
| `OR-E01` | `swarm-drill-8-agents`: 8 agents, RAM, CPU and UI response | Linux | `-measure ram_peak_mb=<n> -measure cpu_peak_percent=<n> -measure ui_response_ms=<n>` |

Then name the record in the `Evidence` column of its registry row (several records are separated
by commas) and set the row to `Done`, in the same PR as the record.

A record is valid for an RC when its `result` is `pass`, its `revision` is an ancestor of the RC, and
`git diff <revision>..<RC>` is empty for every glob in `covers`. A change to covered code means the
check runs again.

## Cut an RC

1. Merge everything that belongs in the release. Wait for CI on `main` to be green.
2. Run the live checks on your machines (above), commit the records and the registry update in
   one PR, and merge it.
3. Choose the RC commit: the tip of `main`. Tag it `v<version>-rc.<n>` so the tag is the RC.
4. Run the gate on both operating systems, either way:
   - By hand, on the machine: `git fetch --tags && git checkout v<version>-rc.<n> && go tool task release-check`.
     On the owner's macOS this needs the same toolchain as the CI runner: Go from `go.mod`, git, and
     network access for `govulncheck` and `buf`. Add `CI_RUN=<url>` to record a CI run.
   - In CI: run the `release` workflow from the RC tag (Actions, `release`, Run workflow, select
     the tag). It runs both operating systems and uploads `release-evidence.md` per OS.
5. If `TestReleaseEvidence` fails, its output lists each blocker. Fix them on `main` and cut the
   next RC; the evidence file of an earlier RC is never reused.
6. Attach `release-evidence.md` (both operating systems) to the release tag. The `stable` gate
   (`activation §6`) is a later owner decision and is not part of this gate.

## Running the check on its own

```
FUGUE_RC_COMMIT=$(git rev-parse HEAD) go test -tags release -count=1 -run '^TestReleaseEvidence$' ./cmd/fuguegate
```

An unset `FUGUE_RC_COMMIT` fails the test; it is never skipped.
