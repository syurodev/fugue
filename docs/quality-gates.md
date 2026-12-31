# Quality gates

This page defines every code-quality rule in the repository and **how a machine enforces** each
one. A rule without an enforcement mechanism is not a rule yet: either add the mechanism or drop
the rule.

General principles:

1. **Gates come before code.** Every gate on this page is switched on in phase F0, on a nearly
   empty repository. There is no "enable gradually" phase and no `only-new-issues`.
2. **Every gate has a negative test.** Each gate has a deliberately violating fixture and a test
   proving the gate catches it. A gate that misses its violation counts as broken.
3. **Tighten only, never loosen.** Thresholds and baselines move only toward stricter. Loosening
   anything requires the user's decision (see [§10](#10-changing-a-gate)).
4. **Local covers CI.** `task check` runs every PR CI gate of the Go code and the gate tools
   (the Go tests and coverage too, which CI no longer runs, §9); `task core:check` runs those of
   `core/`. Its Rust part (`gpui:check-changed`) runs `gpui:check` when a Rust input changed against
   `origin/main` (§9) and then needs a Rust toolchain and the libraries of §9.

## 1. Formatting

| Rule | Enforcement |
| --- | --- |
| Code is formatted with `gofumpt` and `goimports` (import groups: stdlib, third party, this module) | golangci-lint formatters; CI fails if `task fmt` produces a diff |
| Generated code (proto, mocks if any) is never edited by hand | The `generate` job reruns generators and fails on any diff |

## 2. Lint (golangci-lint v2)

`.golangci.yml` uses `default: none` and enables an explicit list; **test files are linted**; no
`only-new-issues`; `max-issues-per-linter: 0`, `max-same-issues: 0`.

| Group | Linters | Notes |
| --- | --- | --- |
| Correctness | `govet` (every analyzer except `fieldalignment`), `staticcheck` (all checks), `errcheck` (including `check-blank`, `check-type-assertions`), `ineffassign`, `nilerr`, `nilnil`, `bodyclose`, `sqlclosecheck`, `rowserrcheck`, `contextcheck`, `noctx`, `copyloopvar`, `durationcheck`, `makezero`, `reassign`, `recvcheck` | `errcheck` is fully on; a `Close` error on a write path must be handled, read paths use a clearly named `closeQuietly` helper |
| Errors | `errorlint`, `err113`, `wrapcheck` (package boundaries only; the sanctioned unwrapped conversions are `errcode` constructors and `connect.NewError(`) | No dynamic `errors.New` inside functions; use sentinels or typed errors with codes |
| Enums and structs | `exhaustive` (`default-signifies-exhaustive: false`), `exhaustruct` (only for `kernel` and `hostapi` types whose names end in `Command`, `Event`, `Request`) | Adding an event and forgetting a `switch` branch fails |
| Complexity | `cyclop` (12), `gocognit` (15), `nestif` (4), `funlen` (60 lines, 40 statements), `maintidx` | No per-function threshold bumps; split the function |
| Junk code | `unused`, `unparam`, `dupl` (100 tokens), `goconst`, `gocritic` (with `commentedOutCode`, `deferInLoop`, `hugeParam`, `rangeValCopy`), `unconvert`, `wastedassign`, `prealloc`, `intrange`, `usestdlibvars`, `perfsprint` | Commented-out code is caught by `commentedOutCode` |
| Global state | `gochecknoglobals`, `gochecknoinits` | Only exceptions: error sentinels and read-only constant tables, listed in the linter allowlist |
| Concurrency | `containedctx`, `fatcontext` | `context.Context` is the first parameter and is never stored in a struct |
| Security | `gosec` (all rules; each exception needs a reason), `forbidigo` (table in §3) | |
| Tests | `paralleltest`, `tparallel`, `thelper`, `usetesting`, `testableexamples` | Tests use `t.Context()`, `t.TempDir()`, `t.Setenv()` |
| Docs and comments | `revive` (`package-comments`, `exported`, `var-naming`, `receiver-naming`, `indent-error-flow`, `early-return`, `unexported-return`), `godot`, `misspell` | Every package comment states **purpose and owner** |
| `nolint` discipline | `nolintlint` (`require-explanation`, `require-specific`, `allow-unused: false`) | The number of `nolint` directives is ratcheted (§8) |
| Imports | `depguard` | Bans `testify`, `pkg/errors`, `log`, third-party loggers; new modules go through [§7](#7-dependencies) |

## 3. Forbidden calls (`forbidigo`)

| Pattern | Forbidden in | Use instead |
| --- | --- | --- |
| `time.Now`, `time.Since`, `time.Until`, `time.Sleep`, `time.After`, `time.Tick`, `time.NewTimer`, `time.NewTicker` | Everywhere except `internal/platform/clock` | Injected `clock.Clock`; tests use the fake clock |
| `math/rand`, direct `crypto/rand.Read` | Everywhere except `internal/platform/ids` and `internal/crypto` | Injected ID and randomness ports |
| `os.Getenv`, `os.LookupEnv` | Everywhere except `internal/config` | Explicit config structs |
| `fmt.Print*`, `log.*`, `println` | Everywhere except `cmd/*/main.go` | `log/slog` with a redacting handler |
| `panic(` | Non-test code, except `must*` helpers in `cmd` | Typed errors |
| `t.Skip`, `testing.Short` | Tests | Make the test runnable or delete it; OS-specific tests use build tags |
| `context.Background`, `context.TODO` | Everywhere except `cmd/*/main.go` and tests | Context passed in by the caller |
| `reflect.` | `internal/kernel` | Explicit type switches |

## 4. Custom analyzers (`tools/fuguevet`)

Written with `golang.org/x/tools/go/analysis` and run through `go vet -vettool`. Each analyzer
has `analysistest` cases with valid and violating fixtures.

| Analyzer | Rule |
| --- | --- |
| `kernelpure` | `internal/kernel` imports only allowlisted stdlib (no `os`, `io`, `net`, `sync`, `time` beyond the `time.Duration`/`time.Time` types, `runtime`, `reflect`, `unsafe`); no writable package variables; no `go` statements |
| `nobarego` | `go` statements are allowed only in `internal/platform/supervise`; everything else calls `supervise.Go(ctx, name, fn)` so every goroutine has an owner, a name and a stop path |
| `secretlog` | Values of type `redact.Secret`, `[]byte` key material, or fields and variables whose names match `(?i)token\|secret\|password\|apikey\|credential\|privatekey` must not reach `slog`, `fmt`, `errors` or error messages directly; only through `redact` |
| `todoref` | To-do comments use `TODO(FUG-<n>): ...` or `TODO(F<phase>.<n>): ...`, with an optional lowercase suffix on spec item IDs. The analyzer checks syntax and rejects `FIXME`, `HACK` and `XXX`. |
| `realclock` | Test files read no wall clock and time nothing: no `clock.Real`, `time.Now`, `time.Since`, `time.Until`, `testing.Benchmark` or `testing.B.Elapsed` outside `internal/perf` (the speed budgets, §6) and the `clock` package that tests its own real clock. A hang-only deadline goes through `testutil.Await` or `testutil.Poll`; a test that drives a real process gets real timers from `testutil.OSClock()`. No allowlist |
| `boundedwait` | A test loop that can only end when its condition holds (a bare `for`, a `for` with only a condition, or a counted or ranged loop that can `return`, `break` or `goto`) calls neither `runtime.Gosched` nor `time.Sleep`: such a wait has no deadline and, if the state never comes, spins until the package timeout kills every test in the package with one panic. The wait goes through `testutil.Await`, `testutil.Poll` or `testutil.Spin` (§6); `internal/testutil` itself is exempt. `t.Context()` and a context the test cancels at its end are not deadlines. A loop with no way out early is bounded work and may yield. No allowlist |
| `cheapvault` | Test files outside `internal/vault` and `internal/crypto` call neither `vault.Service.Setup` nor `crypto.NewKeyring` (three Argon2id derivations at 64 MiB and three passes each, which dominate run time under `-race`); a fixture takes the minimum-cost keyring from `internal/testutil/cheapvault`. No allowlist |
| `noprotoleak` | Packages outside `internal/hostapi`, `pkg/client` and `cmd/*` do not import code generated from proto, the protobuf runtime or Connect (ADR 0002, Q-31 3A) |

## 5. Architecture (`internal/arch`)

Ordinary Go tests that read the package graph with `go list -deps -json` and the AST.

| Test | Rule |
| --- | --- |
| `TestLayerGraph` | Every `internal/*` package has a row in the layer table (ADR F0.2); a reverse import or an undeclared new package fails |
| `TestCoreNeverImportsDesktop` | `desktop/` holds no Go file and no Go module, so the core module can never import it and it reaches the core only through the Host API (ES-01, ADR 0003) |
| `TestGPUIWorkspaceStructure` | The GPUI client (`desktop-gpui/`, ADR 0004) is a Cargo workspace read as text and TOML, never built (the `gpui` job builds it, §9): the crate graph follows the crate table (kit, hostlink, store, modules/*, docview, app; `fugue-docview` uses only the store and the kit, and rule 9 on hand-built controls holds for it as for the modules; path and workspace renames resolved); every crate sits under `crates/` and the root manifest has no package or dependencies; `fugue-hostlink` has no GPUI crate; RPC paths appear only in the hostlink; every row of the hostlink allowlist (`allowlist.rs`) names a method declared in `proto/` with the matching unary or server-stream kind (FUG-407); no `.rs` file over 400 lines; every `.rs` file under `crates/` is a cargo target (automatic or declared, `build.rs` included) or is reached from one by a `mod` declaration, so no file is orphaned (FUG-583); a declared file behind a `cfg` or a feature that no job enables (macOS code, the `shots` feature of `fugue-app`) is still not compiled; each crate doc names `Purpose:`, `Owner:` and `Callers:`; no colour value outside `fugue-kit`; no animation built outside `ui-kit`, so every one honours reduced motion (FUG-571); every to-do marker names a `FUG-<n>`; the workspace lints are set, every crate opts in, and a lint exception is a reasoned attribute on an item (FUG-389) |
| `TestGPUIScaledSizes` | The views of the GPUI client (`fugue-modules/*`, `fugue-docview`, `fugue-app`) never use gpui's `px` (path, import or glob, at any visibility): a size is `ui_kit::px` (design pixels that follow the text size). `ui_kit::screen_px` is for screen pixels (window geometry, measured values); where it is used is not checked (FUG-572) |
| `TestGPUIOSCalls` | The views of the GPUI client (`fugue-modules/*`, `fugue-docview`, `fugue-app`) never call gpui's file dialogs, reveal, open or clipboard directly: the `ui-kit` helpers hold the path checks and ask for the host's approval before a file opens. `fugue-store` may not depend on `ui-kit` and is not checked; `open_url` is not listed (FUG-452) |
| `TestTableOwnership` | `CREATE TABLE` appears only in `internal/storage` migrations; each table has exactly one owning package; only the owner has SQL touching that table; `database/sql` is imported only by an allowlist |
| `TestPackageDocs` | Every package has a `doc.go` whose package comment states purpose, owner and allowed callers |
| `TestGoleakEverywhere` | Every package with tests has a `TestMain` calling `goleak.VerifyTestMain` |
| `TestDependencyAllowlist` | Every module in `go.mod` has a row in `docs/dependencies.md` (reason, license, approver) |
| `TestErrorCodesPublished` | Every error code returned through the Host API is in the public registry or in the deliberately-hidden list with a reason |
| `TestVerificationEvidence` | In `docs/verification.md`, tests named as evidence for completed code gates exist and build for both Linux and macOS. Referenced probes and live verification records are checked. |
| `TestFileSize` | Non-test files at most 500 lines; test files at most 800 lines; exceptions only through the ratchet |
| `TestNoPlaceholderCode` | No function that only returns `nil, nil`, `errors.New("not implemented")` or has an empty body, except no-op interface implementations named `Nop*` |
| `TestNewDeterministicIsTestOnly` | `ids.NewDeterministic` appears only in test files; production uses `ids.CryptoRandom` (the deterministic stream is not random and must never feed a key) |

## 6. Tests

| Rule | Enforcement |
| --- | --- |
| Go tests run with `-race -shuffle=on -count=1` | `task test`, `task test-pkg` |
| No `time.Sleep` in tests; time goes through the fake clock | `forbidigo` |
| Statement coverage: `kernel`, `codec`, `execstore`, `coordinator`, `crypto`, `vault` **≥ 90%**; other `internal/*` packages **≥ 80%**; `cmd` and generated code excluded | Per-package `quality/coverage.json`; a drop of more than 0.5 points below baseline fails. `task coverage`, by hand and in the release gate; no CI job since FUG-691 |
| Mutation score (`gremlins`) **≥ 85%** for `kernel`, `codec`, `execstore`, `coordinator` guards, `crypto`, `vault` | `task mutation-changed` by hand (paused in CI since 2026-11-05, §11); `task mutation` in the release gate; discovery and each package have a separate 20-minute default timebox |
| Property-based tests (`pgregory.net/rapid`) for the kernel: random command sequences, invariant checker after every batch, replaying twice yields the same state | Required test of F2.2 |
| Fuzzing for every decoder and parser: codec, payload envelope, provider stream converters, path validation | Go: PR, 20 s per target, only for the changed packages that declare a fuzz target (FUG-381); the `testdata/fuzz` corpus runs as ordinary tests. The Rust parsers have no fuzz target yet |
| Golden files for traces and provider streams, updated with `-update`; a golden change needs a reason in the PR | Review; the `generate` job blocks stale golden files |
| Fault injection: the store has named, injectable crash points | F3 tests |
| A flaky test is a bug: no quarantine, no automatic retry, no `t.Skip` | Nightly repeats (below); the policy below |
| Tests do not measure time: the fake clock drives time, a hang-only deadline is a generous fixed `testutil.Await` or `testutil.Poll`, and a speed or speed-ratio assertion lives in `internal/perf` | `realclock` (§4) |
| No loop in a test waits with `runtime.Gosched` or `time.Sleep` and no deadline: a wait is `testutil.Await` (a signal), `testutil.Poll` (state outside the process) or `testutil.Spin` (state inside it, such as a fake-clock timer), each of which fails the one test after a generous hang timeout instead of spinning until the package timeout. `t.Context()` is not a deadline. A loop that cannot leave early (a fixed count with no `return` or `break`) is bounded work and may yield | `boundedwait` (§4); `TestBoundedwaitAnalyzerFlagsUnboundedWaitLoops` |
| Per-test time budget (FUG-236): a unit test runs under 1 s and a real-host e2e test (`cmd/fugue`) under 15 s, under `-race`. `fuguegate slowtests -json test.json -max 1s -e2e-pkg cmd/fugue -e2e-max 15s` lists every test of a `go test -json` run above its budget; report only, run by hand since FUG-691. A test over the budget says why in a comment, or is made smaller (keeping the property it checks), or its full-size variant moves under the `perf` build tag, as `TestTranscriptPageIsStableAcrossPagesWithoutDuplicatesOrGaps` (637 items; 10,000 under `perf`) did | `fuguegate slowtests`; `TestSlowtestsReportsEveryTestAboveTheBudget`; rules in `docs/testing.md` |
| Speed budgets are measured by hand (`task perf`), as the median of several measurements against each budget with every number in the log; CI checks correctness only | Tests under the `perf` build tag (`internal/perf`); `TestPerfBudgetsRunOnlyByHand` |
| Nightly: every test of `core/`, twenty repetitions on ubuntu, a failed run fails the job; `core/` is built and tested once on macOS | `repeat-tests` and `test-macos` jobs of `nightly.yml`; `TestNightlyRepeatsTheCoreTests`, `TestNightlyAndTagRunTheRustCoreTests` |
| Fixtures use the cheap vault and the shared helpers (`internal/testutil`), never production-cost vault setup or an unsafe fake-executable writer | `TestEveryFixtureUsesTheCheapVault`, `TestFakeExecutableWriterHoldsTheForkLock` |
| OS-specific tests (sandbox) run on the right OS | CI matrix of macOS and Linux |
| Only stdlib `testing` and `github.com/google/go-cmp` for comparisons | `depguard` |

### Flaky tests

A flaky test is a bug in the test or in the code, not a property of the runner.

- A test that needed a CI rerun is fixed within a week of the first failure, or the commit that
  made it flaky is reverted. The first failure is logged in the "known flaky" list in
  [§11](#known-flaky-tests) the day it is seen, and the entry stays until the fix merges.
- Still no `t.Skip`, no quarantine and no automatic retry: a rerun is how a human learns that a
  test is flaky, never a way to turn a red check green.
- A local gate needs no network. `task proto` reaches the buf schema registry for the pinned
  remote TypeScript plugin; see [§11](#11-gate-change-log) (2026-11-16) for what runs offline.

The mutation gate's `-budget` (default 20 minutes) applies separately to discovery/tool
preparation and each selected package. Packages run sequentially and every package must
meet the 85% score; a failure still stops the gate. A three-package run can therefore take
up to 60 minutes for mutation plus discovery. Caller cancellation still stops the run.

### Local resource defaults

`task test`, `task check`, fuzz, mutation and other Task commands automatically use
`GOMAXPROCS=2`, `GOFLAGS=-p=1` and `GREMLINS_UNLEASH_WORKERS=1` on local machines.
This limits Go execution to two processors per process, package build/test concurrency to
one, and mutation workers to one. Test and fuzz parallelism defaults to `GOMAXPROCS`.
These settings reduce aggregate CPU pressure; they are not a hard CPU quota across all
child processes. Runs can take longer, especially mutation tests within the existing time box.

A nonempty `CI` environment variable disables these defaults, leaving runner settings
unchanged. Explicit shell values for each setting are preserved; an existing `GOFLAGS`
value replaces the default `-p=1`, so include `-p=1` there to retain that limit.
The same tests, race/shuffle/count flags, fuzz duration, mutation selection and thresholds
still apply locally and in CI. No per-invocation configuration is required.

The heavy tasks (`test`, `test-pkg`, `coverage`, `fuzz-short`, `mutation-changed`,
`mutation`, `lint`, `vet`) also run at low local priority through the `HEAVY_WRAP` task
variable (`taskpolicy -c utility` on macOS, `nice -n 10` on Linux, inherited by every
child process) and behind the machine-wide heavy lock through the `HEAVY_LOCK` variable
(`go run ./cmd/fuguegate exclusive --`): at most one heavy task runs per machine at a
time, two on Linux from 24 GB of memory, so heavy work from several worktrees queues instead of swapping the machine. Both
variables are empty under `CI`, leaving runner settings untouched, and on other
platforms, which have no equivalent in the base install. The wrappers sit at exactly one
level — on the heavy tasks' own commands, never on `check`, whose composed tasks would
nest the same flock and deadlock. `task arch` stays unwrapped on purpose: it is a single
light package. Measured on an 11-core, 18 GB macOS machine under a saturating bare
`go test -race ./internal/...` (peak single-process RSS 3.2-4.4 GB): the priority wrap
left the gate's wall time unchanged within run-to-run noise and shortened a foreground
stall about 10 %; `-b` (background) measured the same with the added risk of background
I/O throttling inside the mutation time box, so `utility` is the setting. `quality/`
pins both expansions and that every heavy task carries both wrappers while no other
task does.

Targeted runs use `task test-pkg PKG=<pattern> RUN=<regex> [COUNT=<n>]`: exactly the
`task test` flags (`-race -shuffle=on -count=1`) with the same local limits, wrappers
included, but no cover profile of its own (a partial profile would fail the coverage baselines).
A bare `go test` is never used — `AGENTS.md` requires `task test-pkg` or `task arch`.

Heavy commands no task covers go through the machine-wide heavy lock directly:
`go run ./cmd/fuguegate exclusive -- <cmd...>`. It takes an exclusive `flock` on
`os.UserCacheDir()/fugue/heavy.lock`, or `heavy-2.lock` where the machine has two slots (created on first use through an `os.Root`, never
unlinked), logs once that it is waiting when no slot is free, retries on
the injected clock until a holder dies, then runs the command with inherited stdio,
propagating its exit code (128+signal for a signal death) and forwarding Interrupt and
Term to it. The kernel releases the flock when the process dies, so a crash never
leaves the machine queued. `exclusive` fails closed on platforms without `flock`; CI
behavior is unchanged either way.

## 7. Dependencies

| Rule | Enforcement |
| --- | --- |
| Every module has a reason, a license (MIT, BSD, Apache-2.0, ISC; anything else needs user approval) and an approver | `TestDependencyAllowlist`, `go-licenses check` |
| `go.mod` is tidy and verified | `go mod tidy -diff`, `go mod verify` |
| No known vulnerability on a reachable path | `govulncheck ./...` |
| Dev tools are version-pinned | `tool` directives in `go.mod`; golangci-lint version pinned in CI and the Taskfile |
| Toolchain is pinned | `go` and `toolchain` in `go.mod` |

## 8. Dead code and ratchets

| Rule | Enforcement |
| --- | --- |
| No function unreachable from `cmd/*` or tests | `deadcode -test ./...` must be empty |
| No exported symbol used only inside its own package | `unused` with `exported-fields-are-used: false`, plus review |
| The counts of `nolint` directives, file-size exceptions and `gosec` exceptions never grow | `quality/ratchet.json`; when a count improves the PR must lower the baseline |

## 9. CI

**PR (must pass to merge):** `fmt`, `lint`, `vet` (including `fuguevet`), `arch`, `deadcode`, `mod`
(tidy, verify, govulncheck, licenses), `proto` (`buf lint`, `buf breaking` against `main`, generate
without diff), `fuzz-short`, `gpui` (§9, Rust), `core` (Rust), `gate-guard`, `commit-lint`.
`core` (format, clippy and tests of `core/`) is a required status check of `main` since
2026-12-28: it alone guards the Rust core on a pull request (`TestCoreJobRunsTheRustCoreGates`).

**The Go suite runs in no job (FUG-691).** The Go core is frozen and is deleted after the ports, so
no workflow runs its tests or measures their coverage. The required check `test (ubuntu-latest)`
runs the gate tests (`quality/`, `cmd/fuguegate`, `tools/`) on every pull request
(`TestPRRunsTheGateTests`). Three required checks only report under their names, with no work:
`test (macos-latest)`, `coverage` and
`mutation-changed` (`TestEmptyRequiredChecksStillReport`); they stay until the owner drops them
from the ruleset. The gate tests and `internal/arch` also run on every release tag and nightly
(`gate-tests` job), and `arch` on every pull request. The `core` job
runs no Go test: what drives `fugue-hostd` as a process or over its socket is Rust, under
`core/crates/hostd`.

**Scope (2026-11-08).** `pr.yml` runs the code gates on pushes only (`opened`, `synchronize`,
`reopened`); `gate-guard` and `commit-lint` live in `pr-meta.yml`, which also reacts to labels
and title edits, so applying a label reruns only those two. A `changes` job
(`fuguegate changes`) reads the change set and fails safe (an unreadable diff runs everything):

- **Path filter (FUG-381, 2026-12-17).** A change that touches only `desktop-gpui/**`, Markdown
  (`**/*.md`) or `docs/adr/**` skips every Go job: `lint`, `vet`,
  `fuzz-short`, `deadcode`, `mod`, and `proto`. `fmt`, `arch` and the gate tests
  (`test (ubuntu-latest)`) always run.
  Markdown under `testdata` is a fixture and counts as code. These documents are read by Go tests
  (found by grepping the tests for the paths they open) and so stay Go-relevant:
  `docs/quality-gates.md` (`cmd/fuguegate` `review_test.go`), `docs/verification.md`
  (`internal/arch` `verification_test.go`, the release evidence of `cmd/fuguegate`),
  `docs/dependencies.md` (`deps_test.go`), `docs/error-codes.md` (`errcodes_test.go`) and
  `docs/adr/0001-package-layout.md` and `docs/adr/0002-vendor-domain.md` (`layers_test.go`,
  `tables_test.go`); the other ADRs and every other Markdown file skip the Go jobs. Since FUG-407 the frozen
  `desktop/` tree is also a no-Go tree (a Go file there still counts as a Go input). Each gated job also runs when the `changes` job itself fails, so a
  broken filter never skips a gate. A skipped job requests no runner and reports under its literal
  name, and a skipped check counts as success for required status checks (ruleset `main`), so every
  required check still reports on every PR;
- **Fuzz (FUG-381).** `fuzz-short` no longer fuzzes every package on a PR (10 to 11 minutes, the
  longest job). `fuguegate changes` prints `fuzz_pkgs`: the directories of the changed Go files (and
  of changed `testdata/fuzz` corpus entries) whose `*_test.go` files declare a `func Fuzz`; the job
  runs `task fuzz-short PKG=<those packages>` (20 s per target) and is skipped when there are none.
  `task fuzz-short` without `PKG` still fuzzes everything, as `task check` does;
- **macOS off pull requests and merges (FUG-381, FUG-412, FUG-691).** Every `v*` tag (`build.yml`)
  and the nightly (`nightly.yml` `test-macos`) build and test `core/` on macOS; the owner also tests
  on a Mac. The job `test (macos-latest)` stays in `pr.yml` on ubuntu because the required check of
  that name must still report on a PR;
- **Release tag (FUG-691, FUG-694).** `build.yml` runs `task core:test` on ubuntu, the gate
  tests and, by calling `gpui.yml`, the client's gates; its one macOS job builds, checks and starts
  the macOS packages and then runs `core:build` and `core:test` on the same runner. The pinned
  toolchain is installed before cargo runs (FUG-679). A red tag build is not a release;
- the `desktop/` project (the Electron client, ADR 0003) is frozen (FUG-407, 2026-12-18) and has no
  CI job: `desktop.yml` (typecheck, Biome, Vitest, build, the macOS platform tests, the Playwright
  `e2e` job and the `bun audit` job) is deleted, `fuguegate changes` no longer prints `desktop=`,
  and `proto/buf.gen.yaml` no longer generates `desktop/src/gen`. The tree stays as a behaviour
  reference until the cutover parity audit. `desktop/` still holds no Go
  (`TestCoreNeverImportsDesktop`);

**Rust gates of `desktop-gpui/` (FUG-583).** The `gpui` job runs `task gpui:fmt`
(`cargo fmt --check`), `task gpui:clippy` (`cargo clippy --locked --workspace --all-targets
--features fugue-store/shots -- -D warnings`, then `cargo clippy --locked -p fugue-app -- -D warnings`:
the client as it ships, since the test targets turn the test support of every crate on) and `task gpui:test` (`cargo test --locked --workspace
--no-fail-fast`); `task gpui:check` runs the three locally, and `task check` runs it when `fuguegate
changes` sees a Rust input in the diff against `origin/main`, uncommitted files included. The toolchain is pinned in
`desktop-gpui/rust-toolchain.toml`; a runner installs the system libraries GPUI links
(fontconfig, FreeType, Wayland, XCB, xkbcommon development packages). Linux only, no display.

- **On a pull request** (`pr.yml`) the job runs when `fuguegate changes` prints `rust=true`: a change
  under `desktop-gpui/` (Markdown and `shots/` excepted), a `.proto` under `proto/` (the hostlink
  build script compiles them), `desktop/src/kit/fonts/` (embedded), the transcript fixture a Rust test
  embeds (`internal/transcript/testdata/format_duration.json`), `.cargo/` or the job's definition
  (`Taskfile.yml`, `pr.yml`, `gpui.yml`). It also runs when the `changes` job fails. Otherwise it is
  skipped, which satisfies the required check.
- **Outside pull requests** (`gpui.yml`) the same steps run on a push to `main` that changes one of
  those inputs (the same list, pinned by a test), on every `v*` tag and daily.
- **Caching.** The job builds without debug info or incremental data and caches the cargo registry
  index and crates, the git database and `desktop-gpui/target`, keyed on the toolchain file,
  `Cargo.lock` and the manifests. Only `gpui.yml` saves it; a pull request restores it.
- The capture code of `fugue-app` (feature `shots`) is not built: it uses a macOS-only gpui API, and
  macOS has no pull request job. The sample data of `fugue-store` behind its `shots` feature is linted.

**Release packages (FUG-694).** A `v*` tag runs `build.yml`: the tests above, then
`package-linux` (Ubuntu 22.04, `.deb` and `.tar.gz`, no program may need a newer glibc than 2.35)
and `package-macos` (Apple silicon, `Fugue.app` signed ad hoc without hardened runtime, `.dmg` and
`.zip`, `codesign --verify --deep --strict`), built `--release --locked` by the scripts in
`packaging/`. Each job starts its package once on empty data with no variable of Fugue (window,
`fugue-hostd`, "client hello accepted", clean end; removal of the `.deb` leaves nothing). The job
`release` makes the release only when every other job passed. Run by hand on a branch, the same
workflow leaves the packages as artifacts and releases nothing. Properties pinned by `quality/`:

- only `release` may write (`contents: write`), it needs every other job, and its condition (a
  pushed tag) is the only one of the workflow (`TestOnlyTheReleaseJobWritesAndItNeedsEveryOtherJob`);
- no run step holds a `${{ }}` expression; scripts get the tag through `env`
  (`TestBuildWorkflowPutsNoExpressionInAScript`), and it must be a version
  (`TestPackageVersionRefusesOtherTags`);
- actions are GitHub's own, pinned by commit (`TestPackageJobsCheckAndStartThePackages`,
  `TestActionsArePinnedToCommits`);
- an existing release of the tag, published or draft, is never touched
  (`TestReleaseIsRefused`).

See [release.md](release.md).

**Nightly:** only what guards the Rust product (FUG-691): every test of `core/` twenty times on
ubuntu (`repeat-tests`), `core/` built and tested on macOS (`test-macos`) and the gate tests
(`gate-tests`); `gpui.yml` runs the client's gates daily.

**Release (by hand, new 2026-11-23):** `release.yml` runs `task release-check` on the chosen RC on
ubuntu and macOS. The task runs `check`, `probes`, the full `mutation`, `drill` and `release-evidence`:
`TestReleaseEvidence` under the `release` build tag, then `release-evidence.md`. No other
job runs any of it (`TestReleaseEvidenceRunsOnlyInRelease`). See [release.md](release.md).

`main` has branch protection: the checks above are required, squash merge only, no direct push
and no force push.

## 10. Changing a gate

Gate-defining files: `.golangci.yml`, `tools/fuguevet/**`, `internal/arch/**`, `quality/**`,
`docs/quality-gates.md`, `docs/dependencies.md`, `.github/workflows/**`, `packaging/**` (what a
release is built, checked and published with), `Taskfile.yml`,
`desktop-gpui/rustfmt.toml`, `desktop-gpui/clippy.toml`, `desktop-gpui/rust-toolchain.toml`,
`desktop-gpui/.cargo/config.toml` and `.cargo/config.toml`.

The guard also covers the other names the Rust tools read for the same settings: a nested or dotted
`rustfmt.toml` or `clippy.toml`, a suffixless `rust-toolchain` and a `.cargo/config` anywhere under
`desktop-gpui/`.

- `CODEOWNERS` assigns these files to the user.
- The `gate-guard` job fails when a PR touches these files without the `gate-change-approved`
  label. Only the user applies that label.
- Tightening (enabling a linter, lowering a threshold, lowering a baseline) still needs the
  label but no long justification. Loosening anything needs a row in
  [§11](#11-gate-change-log).
- Agents never edit generated code, baselines or fixtures to get past a gate.

## 11. Gate change log

| Date | Change | Reason | Approver |
| --- | --- | --- | --- |
| 2026-11-01 | Initial version | — | user |
| 2026-11-01 | `depguard`: `log/slog` is allowed explicitly (the ban on `log` matched it by prefix) | Correction: the gate bans `log`, not `log/slog`; `lint:ok depguard` fixture added | user (label on the F0.8 PR) |
| 2026-11-01 | `wrapcheck`: `internal/platform/errcode` is ignored as a package boundary | Its constructors are how the repository wraps errors; flagging them would force a wrapper around every typed error. Narrow exception, fixture for `wrapcheck` unchanged | user (label on the F0.8 PR) |
| 2026-11-02 | `go-licenses check`: `--ignore=modernc.org/mathutil` | `modernc.org/mathutil@v1.7.1` is BSD-3-Clause (`Copyright (c) 2014 The mathutil Authors`), but its third clause words "the authors" instead of "the copyright holder", scoring ~0.88 in `google/licenseclassifier` below the 0.90 default; `--ignore` still checks its dependencies (`bigfft`) | user (label on the F1.3 PR) |
| 2026-11-05 | Mutation budget: 20 minutes per package instead of one shared 20-minute deadline | PR #52 completed crypto at 98.1% and execstore at 88.4%, leaving vault only 6.9 seconds. Vault passes separately at 96.1%. Give discovery and each package their own budget; preserve the 85% threshold, selected packages, per-mutant timeout coefficient and CPU limits. Regression: `TestMutationPackageBudgetDoesNotCancelNextPackage` | user (chat approval; owner-applied `gate-change-approved` on PR #52) |
| 2026-11-05 | Mutation on changed packages **paused**: the PR job `mutation-changed` reports success without running, and `task check` no longer runs it. Threshold (85 %), package selection, budgets and the nightly `mutation-full` job are unchanged; `task mutation-changed` still runs by hand | It made every PR and local check too slow for the current pace of work. Temporary: re-enable by restoring the job step and the `task check` step together, at the latest before F8.1 (`task release-check`). Until then, a nightly `mutation-full` failure is fixed like a broken build. Guard: `TestTaskfileRunsEveryGate` requires the task to exist and the pause to be explicit | user (chat request) |
| 2026-11-06 | Local heavy tasks run at low priority (`HEAVY_WRAP`: `taskpolicy -c utility` on macOS, `nice -n 10` on Linux) and behind the machine-wide heavy lock (`HEAVY_LOCK`: `fuguegate exclusive`), both empty under `CI`; `task test-pkg` added for targeted runs; `docs/plans` commands use `task test-pkg` instead of bare `go test` | Several agents running gates in separate worktrees swapped and froze an 18 GB machine: a bare `go test` ran 11 race binaries in parallel at about 1 GB each, and concurrent `task check` runs had no machine-wide cap. Measured: a saturating bare race run peaks at 3.2-4.4 GB RSS; under it the `utility` wrap kept gate wall time unchanged and cut a foreground stall about 10 %, `-b` measured the same with added throttling risk, so `utility` won. Concurrent `task check` pairs queue one heavy task at a time; the numbers are in the PR description. No threshold moved and no ratchet baseline changed; guards: `TestHeavyTasksRunWrappedAndQueued`, `TestHeavyWrapExpansion` | user (`gate-change-approved` on this PR) |
| 2026-11-07 | `wrapcheck`: `internal/hostapi/listener.go` is exempt from wrapping by a path-scoped exclusion rule | The transport must return accept and connection-close errors unchanged: `http.Server.Serve` recovers from a temporary `net.Error` by type assertion and detects `net.ErrClosed`; wrapping turned a recoverable accept failure (EMFILE) into a fatal `Serve` exit. The file is the only place that passes `net.Listener`/`net.Conn` errors through. Regression: `TestAcceptReturnsTheInnerErrorUnchanged` | user (`gate-change-approved` on PR #63) |
| 2026-11-08 | CI scope: documentation-only PRs skip `test`, `coverage` and `fuzz-short`; macOS tests run on PRs only for platform-specific changes and on every push to `main` (`main.yml`; since FUG-412 on neither, see the 2026-12-18 row); `gate-guard` and `commit-lint` move to `pr-meta.yml` so labels and title edits no longer rerun the code gates (§9) | The macOS test job (5–6 min) was the longest PR job and ran even for roadmap-only PRs, and every label or title edit cancelled and restarted the whole run. No threshold moved and no gate was removed: Linux tests still run for every code change, macOS still runs on every merge, and the change detector fails safe. Guards: `TestChangeScope`, `TestChangesFailsSafeOnABrokenDiff`, `TestPRWorkflowsSplitByTrigger` | user (chat request; `gate-change-approved` on this PR) |
| 2026-11-08 | F10.2a (core side): `noprotoleak` allows `pkg/client` and `cmd/*` to import the generated code (now `pkg/pb`), protobuf and Connect, and still guards every other `internal/` package; `nobarego` exempts the test files of `pkg/`; `TestLayerGraph` treats `pkg/` rows as ordinary rows (edges via the May import column, `pkg/` never imports `internal/`); the coverage floor extended to `pkg/*` (generated `pkg/pb` excluded, 80% default floor, baseline entry for `pkg/client`); `fuguegate changes` gains the `ui` scope | Generated code must be importable by the public client and the UI module (Q-31 3A); `pkg/client` is shipped API and gets the same floor as internal packages. Guards: `TestLeaks`, `TestAllowedImporters`, `TestNoProtoLeak`, `TestLayerGraph`, `TestChangeScope` | user (`gate-change-approved` on this PR) |
| 2026-11-15 | `ui.yml`: the ubuntu test step installs `xvfb` and runs under `xvfb-run -a` with `LIBGL_ALWAYS_SOFTWARE=1` (macOS runs unchanged on Metal) | The F10.8 icon evidence test renders through gio's headless window, which needs an EGL context; the GPU-less ubuntu runner failed with `eglInitialize failed: 0x3001`. No threshold moved and no gate changed; guards: `TestUIWorkflowRunsTheModuleGates`, `TestActionsArePinnedToCommits` | user (`gate-change-approved` on PR #135) |
| 2026-11-08 | F10.2a (ui module): the two DA-E06 tests `TestCoreNeverImportsUI` and `TestAppWritesOnlyThroughHostAPI` added; `ui.yml` workflow runs the `ui/` module gates (§9); `gioui.org` and `golang.org/x/image` added to `docs/dependencies.md` | Core never imports UI and UI only imports pkg/client and pkg/pb (ADR 0002, DA-E06); the UI module needs its own CI workflow for its cgo build. Guards: `TestCoreNeverImportsUI`, `TestAppWritesOnlyThroughHostAPI`, `TestUIWorkflowRunsTheModuleGates`, `TestActionsArePinnedToCommits` | user (`gate-change-approved` on this PR) |
| 2026-11-17 | F0.10 test speed and stability: new `boundedwait` analyzer (§4) and `testutil.Spin` / `testutil.WaitFor`; `fuguegate slowtests` and a report-only per-test budget of 30 s in the PR `test` job, which now runs `go test -json` through `task test -- -json` (§6); `task perf` also runs the full-size variants of two tests that are smaller in the PR run | The nightly was red five days in a row because `internal/app` hit the 10-minute package timeout, and a hung wait in a test spun until that timeout instead of failing one named test. No threshold moved and nothing was loosened: every wait now has a hang timeout, the full-size variants of the two heaviest tests still run nightly, and the budget only reports. Guards: `TestBoundedwaitAnalyzerFlagsUnboundedWaitLoops`, `TestSlowtestsReportsEveryTestAboveTheBudget` | user (chat request; `gate-change-approved` on this PR) |
| 2026-11-16 | F0.9 flake hardening: new `realclock` analyzer (§4); `internal/testutil` and `internal/perf` packages with a `support` and a `perf` layer row (ADR 0001) and `TestLayerGraph` rejecting production imports of a `support` package; `cmd/fuguegate` tests may import `internal/testutil`; `stress` PR job and a twenty-repeat nightly on ubuntu and macOS with `fuguegate flaky` (§6, §9); speed budgets move to the nightly `perf` job; flaky-test policy (§6). The nightly repeats `go test -count=1` twenty times, not `-count=20`, because the 10-minute timeout covers all counts of one package binary and `internal/app` alone takes minutes per count; the timeout is unchanged | Five classes of flaky tests failed CI on a different test on each rerun on 2026-11-15 and 2026-11-16: wall-clock timing assertions, expensive setup under `-race`, OS races on a fake binary and `killpg`, parallel contention near the package timeout, network in a local gate. No threshold moved, no ratchet baseline changed and nothing was loosened: tests that asserted speed in PR runs are now checked as a median in the nightly `perf` job, and the PR gains the stress job. Guards: `TestRealclockAnalyzerFlagsWallClockInTests`, `TestPRStressRerunsChangedTestPackages`, `TestNightlyStressRunsTwentyCountsOnUbuntu`, `TestPerfBudgetsRunOnlyInNightly`, `TestLayerGraph` | user (chat request; `gate-change-approved` on this PR) |
| 2026-11-18 | CI scope: the macOS entries of the `test`, `stress` and `ui` gates become separate jobs gated by `if` at the job level instead of matrix entries decided by a step (§9). Job names, scope rules, required checks and every real macOS run are unchanged (`main.yml` still tests every merge) | On PRs #155, #160 and #161, `test (macos-latest)`, `stress (macos-latest)` and `ui (macos-latest)` were cancelled after exactly 15 m 01 s with zero steps: the step-level decision still requested a macOS runner on every PR, and GitHub cancels a job that queues without acquiring a hosted runner after roughly 15 minutes. A skipped job requests no runner and reports under its literal name; a skipped check counts as success for required status checks. Guards: `TestPRWorkflowRunsEveryRequiredJob`, `TestPRStressRerunsChangedTestPackages`, `TestUIWorkflowRunsTheModuleGates` | user (chat request; `gate-change-approved` on this PR) |
| 2026-11-23 | `TestAppWritesOnlyThroughHostAPI`: the package `ui/internal/shottest` (golden shot comparison, test support) may call `os.ReadFile` and `os.WriteFile`; the same test now fails any production `ui` file that imports it | The shot comparator reads golden PNGs and writes failing renders; it is test support, and the import rule keeps the app from ever reaching those calls. Fixtures: `ui-writes-good` (the exempt package, a test importing it) and `ui-writes-bad` (a production importer, a lookalike package with no exemption) | user (`gate-change-approved` on the FUG-36 PR) |
| 2026-11-22 | Retire the Markdown roadmap integrity and evidence tests. Validate Linear and spec ID syntax in `todoref` (§4–5) | Work tracking moved to Linear. `TestVerificationEvidence` checks release verification. `TestTodoRef` and `TestVettoolRunsEveryAnalyzer` exercise the analyzer. | user (chat request and `gate-change-approved` on this PR) |
| 2026-11-23 | FUG-44: new nightly job `drill` and `task drill` run the upgrade and downgrade drills of A-E08: `TestDrillAcrossBuilds` (behind the `drill` build tag) builds an old `cmd/fugue` test binary from the merge-base, or from the parent of the last commit that changed migrations or proto, kills it mid-run, resumes with the HEAD build and requires the old build to refuse the newer data directory; `TestUpgradeDrillSameBuildResumesRecovery` and `TestDowngradeDrillRefusesNewerSchemaWithoutAppending` run the same drill with one build and a synthetic newer schema version. Guard: `TestDrillRunsOnlyInNightly` | Nothing in the suite built two binaries, so no test could show that an old build leaves a newer data directory alone. No threshold moved and nothing was loosened. | pending (`gate-change-approved` on this PR) |
| 2026-11-23 | PR tests **paused**: the `pr.yml` jobs `test`, `stress` and `coverage` on ubuntu and macOS run only when the repository variable `PR_TESTS` is `on`; new `build.yml` runs them on every pushed `v*` tag (full suite and coverage on both systems, stress of the test functions changed since the previous tag) and by hand (`workflow_dispatch`). `main.yml` (macOS tests on every merge), the nightly twenty-repeat run and every other PR gate are unchanged | Speed up merging for the stage A push: the test and stress jobs are the slowest PR jobs (the macOS `internal/app` run alone hit the 10-minute timeout, FUG-53). Temporary: re-enable with `gh variable set PR_TESTS --body on` (no workflow change), at the latest before `task release-check` closes stage A. A red `main.yml`, nightly or tag build is fixed like a broken build. Guard: `TestTagBuildRunsTestsWhilePRTestsArePaused`. Same day: the `main` ruleset no longer requires a branch to be up to date with `main` before merging (`docs/github-setup.md` §3), because every merge forced each open PR to rebase and rerun its checks | user (chat request; `gate-change-approved` on this PR) |
| 2026-11-23 | F8.1 release gate: `task release-check` and `task release-evidence`, the manual `release.yml` workflow, and `fuguegate release-evidence` and `verify-live`. `TestReleaseEvidence` lives under the `release` build tag in `cmd/fuguegate`; `TestReleaseEvidenceRunsOnlyInRelease` keeps it out of every other job and forbids `t.Skip` in it. `release-check` runs the full `mutation`, which ends the §11 pause of 2026-11-05 for the release only; the PR job stays paused | Verification §7 needs one command that reruns the gates on the RC and checks the registry and the live records. Nothing is loosened | user (`gate-change-approved` on this PR) |
| 2026-11-25 | FUG-89 nightly & `internal/arch`: raise `nightly.yml` `fuzz-long` job `timeout-minutes` from 120 to 240; install Gio's Wayland/X11/EGL/Vulkan/`xvfb` packages on `nightly.yml` `perf` and run `task perf` under `xvfb-run -a` with `LIBGL_ALWAYS_SOFTWARE=1`; precompile per-table regexes in `internal/arch/tables_test.go`, cache immutable `repoRoot` walks, reads, ASTs, and `go list` output via `rootCache` (`sync.Once`) in `internal/arch/repo_test.go` (exempted from `gochecknoglobals` in `.golangci.yml`), and defer extending `cheapvault` to `app.VaultService.Setup` | Twelve sequential 10m fuzz targets + setup exceeded 120m (`-time 10m` per target is unchanged); `task perf` compiles and runs `ui/internal/mdview` and `ui/internal/transcriptview` tests that need Gio's cgo headers and Xvfb/Mesa software GL on Ubuntu; `internal/arch` repeated `go list`, walks, AST parses, and per-AST `regexp.MustCompile` across parallel tests. No threshold, per-package timeout, or ratchet baseline was loosened | pending (`gate-change-approved` on this PR) |
| 2026-12-01 | `ui.yml`: the `ui (macos-latest)` job is removed; only `ui (ubuntu-latest)` remains (§9). The core `test` and `stress` macOS jobs and `main.yml` are unchanged | The Gio app in `ui/` is frozen (D-35) and is removed at gate E2 when the Electron client in `desktop/` replaces it; the ubuntu job still catches build breaks until then, so a macOS run buys nothing. Guards: `TestUIWorkflowRunsTheModuleGates` (now asserts the ui workflow has no macOS job), `TestActionsArePinnedToCommits` | owner (chat, 2026-12-01; `gate-change-approved` on this PR) |
| 2026-12-01 | FUG-136 (E0a): `desktop.yml` workflow runs the `desktop/` gates (§9); `fuguegate changes` gains the `desktop` scope (`desktop/` and `proto/`); the generated TypeScript moves from `gen/ts` to `desktop/src/gen` (the `proto` gate's default `-generated` follows it); `TestCoreNeverImportsDesktop` added; `TestActionsArePinnedToCommits` and the perf-mention check cover `desktop.yml`; `TestDesktopWorkflowRunsTheProjectGates` and `TestDesktopPackageSettingsCloseTheSupplyChain` added | The Electron client is a Bun project outside the Go modules and needs its own CI; the TypeScript the proto gate already generated now has its one consumer in `desktop/`. No threshold moved and no existing gate was loosened. Guards: `TestChangeScope`, `TestChangesCommandPrintsStepOutputs`, `TestDesktopWorkflowRunsTheProjectGates`, `TestDesktopPackageSettingsCloseTheSupplyChain`, `TestCoreNeverImportsDesktop` | pending (`gate-change-approved` on this PR) |
| 2026-12-01 | `fuguegate changes`: `.github/workflows/` no longer counts as a platform tree; only the workflows that define a macOS core job do (`pr.yml`, `build.yml`, `main.yml`, `nightly.yml`, `cache.yml`, `release.yml`). Editing `ui.yml`, `pr-meta.yml` or `desktop.yml` leaves `platform` false. The fail-safe scope for an unreadable diff and every other platform trigger are unchanged | Workflow edits unrelated to macOS core jobs no longer spend a macOS run. The owner uses macOS daily, so core macOS coverage on platform code stays. Guards: `TestChangeScope` (`desktop.yml`, `ui.yml` and `pr-meta.yml` cases stay false; `pr.yml`, `main.yml`, `nightly.yml` and the other macOS workflows stay true) | owner (chat, 2026-12-01; `gate-change-approved` on this PR) |
| 2026-12-01 | FUG-137 (E0b): `desktop.yml` gains the `desktop (macos-latest)` job, which runs only the `*.platform.test.ts` tests (`bun run test:platform`); the ubuntu job still runs everything. `TestDesktopWorkflowRunsTheProjectGates` pins the job | The owner uses Fugue on macOS daily; the socket trust rules and the unix socket path limit (104 bytes) differ there and only a macOS run shows it. Nothing is loosened; the new job is not a required check (repository setting). Guards: `TestDesktopWorkflowRunsTheProjectGates`, `TestActionsArePinnedToCommits` | owner (chat, 2026-12-01; `gate-change-approved` on this PR) |
| 2026-12-04 | FUG-150 (E2): the Gio app is removed. Deleted: `ui/` with its `go.mod`, `ui.yml`, `internal/arch/uikit_test.go` and the ui arch tests `TestCoreNeverImportsUI` and `TestAppWritesOnlyThroughHostAPI` (with their fixtures; `TestCoreNeverImportsDesktop` stays, moved to `internal/arch/desktop_test.go`), `TestUIWorkflowRunsTheModuleGates`; `nightly.yml` `perf` no longer installs the Gio packages or runs under `xvfb-run`; `fuguegate changes` no longer prints `ui=` and `pr.yml` no longer exports it; `ui.yml` and the ui perf directories leave the `ci_test.go` and `stress_test.go` lists; the ui module rows leave `docs/dependencies.md`. `DA-E06` now names `TestCoreNeverImportsDesktop` as evidence. No threshold or other rule changed | The Electron client in `desktop/` replaced the Gio app (D-35) and the Vietnamese input check passed on it (DA-E02, owner, 2026-12-04); the removed gates guarded only code that no longer exists. The core never importing a UI toolkit stays true by construction: `go.mod` holds no such module and `TestDependencyAllowlist` rejects a new one without a row | owner (FUG-150; `gate-change-approved` on this PR) |
| 2026-12-07 | FUG-208: `desktop.yml` gains the `e2e (ubuntu-latest)` job: `bunx playwright install --with-deps chromium`, `bun run build`, `bunx playwright test` in `desktop/`, test results uploaded on failure, same `changes` gate as the other desktop jobs (§9). `TestDesktopWorkflowRunsTheProjectGates` pins the job. Golden PNGs stay evidence only (`desktop/e2e/README.md`) | CI never ran Playwright, so a stale spec (`session-live-turn` after the FUG-197 Cancel button) and a timing flake (`row-enter`) shipped with a green `desktop` job. Nothing is loosened; the new job is not a required check (repository setting) until the owner makes it one. Guards: `TestDesktopWorkflowRunsTheProjectGates`, `TestActionsArePinnedToCommits` | owner (chat, 2026-12-07; `gate-change-approved` on this PR) |
| 2026-12-11 | FUG-257: `beta.yml` workflow publishes a GitHub pre-release with the Linux `.deb` and `SHA256SUMS` from a `v<major>.<minor>.<patch>-beta.<n>` tag, after checking the tag format, that the commit is on `main` and that the `main` workflow is green on it; a beta host defaults to log level `debug` (`config.IsBetaVersion`). `TestActionsArePinnedToCommits` covers `beta.yml`; `TestBetaWorkflowGuardsTheTagAndPublishesAPreRelease` pins its guards | The owner needs installable test builds with logs to trace problems before the first stable release. No threshold moved and no gate was loosened; the workflow reruns no tests and RCs still go through `release-check`. Guards: `TestBetaWorkflowGuardsTheTagAndPublishesAPreRelease`, `TestActionsArePinnedToCommits`, `TestLoadForDefaultLogLevelFollowsTheVersion` | pending (`gate-change-approved` on this PR) |
| 2026-12-12 | FUG-271: `beta.yml` also builds a macOS (Apple silicon) app: a `build-macos` job on `macos-latest` runs in parallel with the Linux build, packages `Fugue-<v>-arm64.dmg` and `Fugue-<v>-arm64-mac.zip` with the tag version, ad-hoc signs them (`mac.identity: "-"`, no notarization), checks `codesign --verify --deep --strict` on the `.app`, runs the packaged host and starts the packaged app; `release` needs both builds, writes one `SHA256SUMS` over the `.deb`, `.dmg` and `.zip`, and its notes say how to open an unnotarized app. `TestBetaWorkflowBuildsAndPublishesTheMacApp` pins the job, the signing check, the asset list and the notes; `TestActionsArePinnedToCommits` still covers `beta.yml` | The owner wants to try betas on a Mac. No threshold moved and no gate was loosened: the guards of FUG-257 are unchanged, no Electron Fuse changed, and no new action was added (the SHAs of `beta.yml` are reused). Guards: `TestBetaWorkflowGuardsTheTagAndPublishesAPreRelease`, `TestBetaWorkflowBuildsAndPublishesTheMacApp`, `TestActionsArePinnedToCommits` | pending (`gate-change-approved` on this PR) |
| 2026-12-12 | FUG-271 follow-up: the `build-macos` smoke "packaged app starts the bundled host" gives the app 10 s to quit after SIGTERM, then kills it with SIGKILL and warns | The first macOS beta run (`v0.0.1-beta.2`) hung in that step: the window close guard holds the quit while it asks the host about running work, so `wait` never returned and the job ran into its timeout. The check itself (the app starts the bundled host with the tag version) is unchanged; no gate was loosened | pending (`gate-change-approved` on this PR) |
| 2026-12-13 | FUG-304: `desktop.yml` gains the `audit (ubuntu-latest)` job (`bun audit` of `desktop/bun.lock` with `desktop/audit-allowlist.json`; high and critical fail, expired and stale entries fail) and a weekly `schedule` plus `workflow_dispatch` that run only that job; the `changes` job now runs on pull requests only. SSH-E17 is `Done`. No threshold moved and no existing gate was loosened. Guards: `TestSSHE17DesktopDependencyAudit`, `desktop/scripts/auditCheck.test.ts`, `TestActionsArePinnedToCommits` | owner (via PM delegation, 2026-12-13; `gate-change-approved` on this PR) |
| 2026-12-14 | FUG-318: the `test-macos` job of `main.yml` runs `go tool task test -- -timeout 30m`; the later flag overrides the Taskfile's 20-minute package timeout for that job only. `task test`, every PR job and the nightly keep their timeouts | `internal/app` took 899 s, 948 s and 1146 s on `macos-latest` under `-race` in recent `main` runs and crossed 1200 s in run 49203595953 without a hung test (the dump showed three live vault-unlock tests and the rest queued in `waitParallel`). This is an exception to the §6 rule that a slow package is made faster or split: making `internal/app` faster stays on FUG-318. Guard: `TestPRWorkflowsSplitByTrigger` still requires `main.yml` to run `go tool task test` on `macos-latest` | owner (chat, 2026-12-14; `gate-change-approved` on this PR) |
| 2026-12-17 | FUG-381 PR wall time (owner-approved): (1) `fuzz-short` fuzzes only the changed Go packages that declare a fuzz target (`fuguegate changes` prints `fuzz_pkgs`; `task fuzz-short` takes `PKG`); the nightly fuzzes everything; (2) a PR that changes only `desktop-gpui/**`, Markdown or `docs/adr/**` skips every Go job, except the documents Go tests read (§9); (3) the macOS test shards and macOS stress leave `pr.yml` (`test (macos-latest)` stays as a passing one-step job for the required check); (4) the `coverage` job merges the shards' cover profiles (`fuguegate covermerge`, `task coverage-merge`) instead of rerunning the suite. `quality/` tests `TestCoverageJobMergesTheShardProfiles`, `TestPRWorkflowRunsNoMacOSRunner`, `TestPRGoJobsSkipWhenNoGoInputChanged`, `TestPRFuzzsOnlyChangedPackages` pin the new shape | PR wall time was set by `fuzz-short` (10 to 11 minutes), then `lint` (4 to 5), `coverage` (3 to 4, a second full run) and the macOS shards (4 to 6); documentation and GPUI-only PRs ran the whole Go suite |
| 2026-12-08 | FUG-236 CI test speed: PR tests run as parallel shards; the self-tests of `quality/` and `cmd/fuguegate` run on a PR only when a gate input changed (explicit path match, never `t.Skip`); coverage moves out of the `-race` run into `task coverage`; the per-test report budget becomes 1 s (unit) and 15 s (real-host e2e) from 30 s, still report-only; `docs/testing.md` added | The PR test job took 19-20 minutes, mostly slow self-tests, coverage counters under `-race` and a schema migration repeated in hundreds of tests. Every test still runs on every PR except the two path-gated self-test packages, which run on main, tags and nightly. No threshold moved and the budget stays report-only. Guards: `TestSelfTestsAreGatedByPathAndRunEverywhereElse`, `TestCoverageJobTakesItsOwnProfileWithoutRace`, `TestSlowtestsReportsEveryTestAboveTheBudget` | user (chat request, 2026-12-08; `gate-change-approved` on this PR) |
| 2026-12-18 | FUG-389: `internal/arch/desktop_gpui_test.go` adds `TestGPUIWorkspaceStructure` (§5) for the `desktop-gpui/` Cargo workspace. No threshold moved and no existing gate was loosened; `fuguegate changes` and the path filter are unchanged. Guards: the test itself, with a clean fixture and one violating fixture per rule under `internal/arch/testdata/gpui-*` | The GPUI client was one crate; the layering the owner approved (kit, hostlink, store, modules, app) needs a gate that fails a reverse dependency, GPUI in the hostlink, colours outside the kit or an unreasoned lint exception without a Rust build | owner (FUG-389 plan, 2026-12-17; `gate-change-approved` on this PR) |
| 2026-12-18 | FUG-407: the frozen Electron client leaves CI, codegen and the structure tests. Deleted: `desktop.yml` (jobs `desktop (ubuntu-latest)`, `desktop (macos-latest)`, `e2e (ubuntu-latest)`, `audit (ubuntu-latest)` and the weekly `bun audit` schedule), `beta.yml` (Electron `.deb`, `.dmg`, `.zip` pre-release), `internal/arch` `TestSSHE17DesktopDependencyAudit` and the GPUI allowlist rule that read `desktop/src/shared/allowlist.ts` (`internal/arch/desktop_gpui_allowlist_test.go`), `quality/` `TestBetaWorkflow*`, `TestDesktopWorkflow*` and `TestDesktopPackageSettingsCloseTheSupplyChain`, `proto/buf.gen.local.yaml`, the `desktop` output of `fuguegate changes`, the `desktop/` self-test path inputs of `pr.yml` and the `audit-desktop` task. `proto/buf.gen.yaml` and `task generate` drop the TypeScript plugin and `task proto` no longer checks `desktop/src/gen` (the files stay, frozen). `desktop/` joins the no-Go trees of `fuguegate changes`. New: the GPUI allowlist rule `gpui_allowlist_test.go` (every row names a method declared in `proto/` with the matching unary or server-stream kind). `desktop:*` tasks stay, marked frozen. No Go-host or GPUI gate was loosened; `TestCoreNeverImportsDesktop` stays | The owner froze and dropped the Electron client (FUG-384 decision update, 2026-12-18); the target is the GPUI client. Electron jobs cost CI time and tied the GPUI allowlist and `proto` gate to a frozen tree. Guards: `TestGPUIWorkspaceStructure` (allowlist rule and fixture `gpui-allowlist-bad`), `TestChangeScope`, `TestProtoGateNeedsNoNetwork`, `TestActionsArePinnedToCommits` | owner (FUG-384; `gate-change-approved` on this PR) |
| 2026-12-18 | FUG-411: `main.yml` and `cache.yml` run on a push to `main` only when a Go input changed (an `on.push.paths` list that mirrors `fuguegate changes`: everything except `desktop-gpui/`, `desktop/`, Markdown and `docs/adr/`, with Go sources, SQL, patches, protos, module files, `testdata/` and the docs a Go test reads added back); `cache.yml` keeps its nightly schedule and `workflow_dispatch`, and `main.yml` gains `workflow_dispatch`. The `test-macos` job of `main.yml` becomes a matrix of the `test-shard` groups (`rest-1`, `rest-2`, `e2e`, `app-1`..`app-3`) running `quality/test-group.sh` under `-race -shuffle=on`; the `-timeout 30m` override of 2026-12-14 is gone because each `internal/app` shard fits the Taskfile's 20 m | `main` took 23-25 min (43 min after a cancelled rerun) as one `go tool task test` job where `internal/app` alone took 900-1150 s, and `main` plus `cache` also ran for merges that touch only Rust or docs. Same shards as Linux, so every test function still runs once per merge; no threshold moved. Also: the `stress` job moves from `pr.yml` to `main.yml` (ubuntu-latest, same command, in parallel with the macOS shards; a `changes` job reads the pushed range with `fuguegate changes`), so stress runs on merge into `main`, never on a PR; it was never a required check. Guard: `TestPRStressRerunsChangedTestPackages` (now reads `main.yml`), `TestPRWorkflowsSplitByTrigger` (no stress job in `pr.yml`; shard list equals `pr.yml`'s, paths filter present in both workflows) | owner (chat, 2026-12-18; `gate-change-approved` on this PR) |
| 2026-12-18 | FUG-412: the `test-macos` job leaves `main.yml`, so a merge into `main` runs only `changes` and the ubuntu `stress`; `nightly.yml` gains `test-macos` (the six `test-shard` groups through `quality/test-group.sh`, `fail-fast: false`, 90 min) and its `repeat-tests` drops the macOS leg (ubuntu keeps the twenty repetitions); `cache.yml` warms macOS only on `schedule` and `workflow_dispatch` (the matrix has ubuntu alone on a push). `build.yml` keeps its macOS test and stress on tags | The first sharded `main` run left two macOS shards without a runner and they were cancelled after 15 min ("Due to capacity constraints, jobs targeting macOS arm64 runners may experience longer queue times"). The owner tests on an M3 Pro Mac, so macOS on every merge is not needed; once a night and on tags still catches a macOS-only failure. The old macOS `repeat-tests` (twenty full runs, one job) could not fit its 360 min with `internal/app` at 15-19 min a run, and a second nightly macOS pass would run the suite twice. Guards: `TestMainWorkflowHasNoMacOSAndFiltersByGoInput`, `TestNightlyRunsTheMacOSShards` (shards equal `pr.yml`'s), `TestCacheWarmsMacOSOnlyOnASchedule` | owner (chat, 2026-12-18; `gate-change-approved` on this PR) |
| 2026-12-22 | FUG-583: the `gpui` job (`pr.yml`, and `gpui.yml` on main, tags and daily) runs `cargo fmt --check`, clippy with warnings as errors and the Rust tests of `desktop-gpui/`; `fuguegate changes` prints `rust`; `TestGPUIWorkspaceStructure` gains the rule that every `.rs` file is a declared module or a target; `task check` runs `gpui:check` when a Rust input changed; `gate-guard` covers the Rust gate configuration; the heavy-task test covers `gpui:clippy` and `gpui:test`. No threshold moved and no existing gate was loosened | Nothing compiled or linted the default desktop client in CI, and a source file no module declared passed every check. Guards: `TestGPUIJobRunsTheRustGates`, `TestChangeScopeMarksRustInputs`, `TestGPUIModuleRuleIsExact`. The owner must add `gpui` to the required checks of the `main` ruleset (`docs/github-setup.md`) | user (label `gate-change-approved` on the PR) |
| 2026-12-24 | FUG-452, FUG-450: `TestGPUIOSCalls` (§5) keeps the modules and the app on the `ui-kit` helpers for file dialogs, reveal, open and the clipboard; rule 9 of `TestGPUIWorkspaceStructure` also flags the Kit's own dialogs, menus and tabs in the modules. Both only tighten | The shared helpers hold the path checks, the host's approval and the vault-gate handling, which a direct call would skip. No existing code breaks either rule. Guards: the fixtures `gpui-os-bad` and `gpui-controls-bad` | user (label on this PR) |
| 2026-12-26 | The machine-wide heavy lock has two slots on Linux machines with 24 GB of memory or more, instead of one everywhere; the count comes from `MemTotal`, and what cannot be read, less memory and macOS keep one slot | The single slot was set for an 18 GB machine. On a 32 GB, 12-thread one, agents in several worktrees spent much of their time queued with half the CPU idle. The first slot keeps the file `heavy.lock`, so worktrees with the older gate still count against it. No test, threshold or flag changed; guards: `TestExclusiveRunsTwoSideBySide`, `TestSlotsForTheMemoryOfTheMachine`, `TestExclusiveWaitsForTheHolder` | user (`gate-change-approved` on this PR) |
| 2026-12-28 | FUG-691, **loosening**: no workflow runs the Go suite of the frozen Go core. `pr.yml`: the switched-off test shards, `test` and `coverage` go (`test` and `coverage` only report under their names) with `quality/test-group.sh`. `build.yml`: `test` and `test-macos` run `core:test` (macOS builds first), `coverage`, `stress` and `stress-macos` go, new `gate-tests`. `main.yml` (stress of changed Go tests) is deleted. `nightly.yml`: `fuzz-long`, `mutation-full`, `perf`, `probes`, `drill`, `windows-build` and the Go `test-macos` shards go; `repeat-tests` repeats `core:test`; new `test-macos` (`core/`) and `gate-tests`. `cache.yml` warms ubuntu only. The tasks stay for running by hand and for `release.yml`, which is unchanged. No way back to the Go host is kept | The Go core is frozen and will be deleted after the ports; its tests and the comparison with it cost CI time and guard nothing that changes | user (2026-12-28) |
| 2026-12-28 | FUG-691, **tightening**: `core` becomes a required status check of `main` (ruleset); `TestCoreJobRunsTheRustCoreGates` demands the job, its fail-safe condition and its format, clippy and test steps; the gates demand that `build.yml` runs on every version tag and that no job of `build.yml` or `nightly.yml` is conditional or may fail. `task nightly-test`, `task coverage-merge` and the `flaky` and `covermerge` subcommands of `fuguegate`, which nothing ran any more, are removed | With the Go suite gone, the Rust core must not be mergeable around its own tests | user (chat request; `gate-change-approved` on this PR) |
| 2026-12-28 | FUG-691, **tightening**: the required job `test (ubuntu-latest)` runs the tests of `quality/`, `cmd/fuguegate` and `tools/` on every pull request (`TestPRRunsTheGateTests`); the workflow gates demand whole `run:` lines | The gate tests ran on no pull request, so a loosened workflow would have shown only at a tag | user (chat request; `gate-change-approved` on this PR) |
| 2026-12-29 | FUG-691: the `core` job of `pr.yml` loses its two Go steps: the Go tests that compared the Go host with `core/` or drove `fugue-hostd` (`cmd/fugue` contract tests and `internal/hostapi`), and the `coresoak` vet of a soak no job ran. The tests are removed, with the Go writers of the Rust vectors; the vectors stay as fixed files. The behaviour is held by the Rust tests of `core/`, run by `core:test` in the same required job, except two things that have no Rust test: the transport soak (memory with clients that read nothing is tested, long streams without growth are not) and the `fugue exclusive` CLI (its exit code and the kill on the loss of its slot). `TestCoreJobRunsEveryGoTestOfTheCore` is replaced by `TestCoreJobRunsEveryRustCrate` and `TestCoreJobRunsForWhatTheCoreReads` (`cmd/fuguegate`), and Go sources outside what `core/` reads no longer select the job | The owner, 2026-12-28: the tests that only hold the frozen Go code, or compare it with Rust, are dropped | user (label on the PR) |
| 2026-12-29 | FUG-694: `quality/ci_test.go` allows one job condition in `build.yml`, that of the `release` job | That job alone may write, and runs for a pushed tag only; `TestOnlyTheReleaseJobWritesAndItNeedsEveryOtherJob` pins its text and that it needs every other job | user (label on the FUG-694 PR) |
| 2026-12-29 | FUG-694: a tag runs the client's gates by `build.yml` calling `gpui.yml`, not by a tag trigger of its own; the two macOS jobs of `build.yml` are one; `packaging/**` is a gate file | The release waits for every test; GitHub often has no free macOS runner | user (label on the FUG-694 PR) |
| 2026-12-30 | FUG-496: a new crate `fugue-docview` (the Markdown view the modules share) in the crate table of `TestGPUIWorkspaceStructure`: it may use the store and the kit, and `fugue-modules/*` may use it. Rule 9, `TestGPUIScaledSizes` and `TestGPUIOSCalls` now name it beside the modules, each with a bad fixture line | The view moves out of the session module for a second module to draw with; the three rules would no longer see the moved code | user (label on the FUG-496 PR) |
| 2026-12-31 | `task gpui:clippy` also checks `fugue-app` without the test targets. No threshold moved and no existing gate was loosened | With `--all-targets` the `test-support` feature is on in every crate, so code that builds only with it passed every check while the release build failed (found by hand on #765 before the merge). Guard: `TestGPUITasksKeepTheGateFlags` | user (label `gate-change-approved` on the PR) |

### Known flaky tests

A test that needed a CI rerun is listed here the day it fails and removed by the PR that fixes
it; the fix is due within a week (§6).

| First failed | Test | Failure | Fix |
| --- | --- | --- | --- |
