# Writing tests

Short rules, each tied to a real failure. The machine-enforced gates are in
`docs/quality-gates.md` §6; this page is what the gates cannot see. Run a package with
`task test-pkg PKG=./internal/app RUN='^TestName$'` and never a bare `go test`.

## 1. Concurrency: no shared variable, no sleep

A goroutine and the test never touch the same buffer or variable unguarded, and the test reads
what a goroutine wrote only after it has finished or signalled. Waits are `testutil.Await` (a
channel signal), `testutil.Poll` (state outside the process) or `testutil.Spin` (state inside it,
such as a fake-clock timer). Time comes from the fake clock. No `time.Sleep`, no wall time.

Incident: FUG-235. A test read a `bytes.Buffer` that a supervised goroutine still wrote through
`slog`; the race detector then failed all 25 parallel tests of `internal/app`.

```go
// Don't: the host goroutine logs into buf while the test reads it.
var buf bytes.Buffer
logger := slog.New(slog.NewTextHandler(&buf, nil))
// ... start the service, then:
if strings.Contains(buf.String(), secret) { t.Fatal("leak") }

// Do: one guarded sink, and wait for the goroutine before the final read.
var buf testutil.SyncBuffer
logger := slog.New(slog.NewTextHandler(&buf, nil))
// ... start the service, testutil.Await(t, svc.Done()), then read buf.String().
```

`testutil.SyncBuffer` is the only sink for a log or output a test asserts on. Do not write
another locked buffer type.

## 2. A behaviour change updates every test that asserts the old behaviour

Before the PR, search all tests for the old behaviour, including the real-host e2e tests in
`cmd/fugue` (they start `fugue serve` and drive it over the socket). A PR that touches a flow
those tests drive runs `task test-pkg PKG=./cmd/fugue` before it is pushed.

Incident: FUG-228. A change to the team deadline card left an e2e test in `cmd/fugue` asserting
the old card. The implementer never ran that package; CI did.

```sh
# Don't: run only the package you edited.
task test-pkg PKG=./internal/app
# Do: grep for the old behaviour first, then run every package that asserts it.
grep -rn "deadline_reached" --include='*_test.go' .
task test-pkg PKG='./internal/app ./cmd/fugue' RUN='Deadline|Team'
```

## 3. A fake must behave like the real CLI

A fake vendor sends what the real CLI sends, not what is convenient. Behaviour that depends on a
vendor CLI also has an opt-in test against the real binary behind a build tag (`realclaude`
style: `//go:build realclaude`), run by hand and in the nightly where the CLI is available.

Incident: FUG-232. The approval relay was tested only against a fake that always sent
`can_use_tool`. The real Claude CLI never did, so the feature never worked.

```go
// Don't: the fake always asks, so "asks" is the only path ever tested.
fake.OnToolUse(func() { fake.Send(canUseTool) })
// Do: record the real CLI's message sequence (or run it behind the tag) and replay it,
// including the case where the CLI decides without asking.
```

## 4. Time budgets

A unit test stays under 1 s and a real-host e2e test under 15 s, measured on a PR runner under
`-race`. A test over budget says why in a comment at its declaration. CI lists every test over
budget (`fuguegate slowtests`, report-only for now). Shrink a slow test without weakening what it
asserts: share expensive setup (one migrated database per binary, `testutil/migrateddb`), cut
fixed waits, and keep full-size variants under the `perf` tag.

Incident: 2026-12-08, the CI test job took 19-20 minutes. Migrating a fresh database ran
~2.3 s per test under `-race` against ~60 ms without it, in hundreds of tests.

```go
// Don't: migrate a fresh database in every test.
db, _ := storage.Open(ctx, path); storage.Migrate(ctx, db, clk)
// Do: a copy of the per-binary migrated file, opened with the production pragmas.
db, _ := storage.Open(ctx, migrateddb.Write(t, path))
```

## 5. Crypto cost

Fixtures use cheap KDF parameters (`internal/testutil/cheapvault`; in `internal/crypto` the
cached `cheapKeyring`). Only tests that check the KDF itself against vectors use the production
cost, and `fuguevet cheapvault` rejects `vault.Setup` and `crypto.NewKeyring` elsewhere.
Production parameters never change for a test.

Incident: tests on the production Argon2id cost (64 MiB) took 40-48 s each under `-race`.

```go
// Don't: v.Setup(ctx, password)    // 64 MiB, three passes, three derivations
// Do:    v := cheapvault.Unlocked(t)
```

## 6. Shared logs

For a log asserted in a test, use `testutil.SyncBuffer` (rule 1). It is safe for concurrent
writers and readers; a bare `bytes.Buffer` is not.

## Where the slow suites run

Pull requests run the suite as parallel shards (`quality/test-group.sh`). The self-tests of
`quality/` and `cmd/fuguegate` run on a PR only when a gate input changed (the path match in
`pr.yml`), and on every merge to `main`, every release tag and nightly. Coverage is a separate
run without `-race`.
