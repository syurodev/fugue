package main

import (
	"errors"
	"io/fs"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/google/go-cmp/cmp"
)

// scopeFixture writes the files the change-scope cases read from disk.
func scopeFixture(t *testing.T) string {
	t.Helper()
	dir := t.TempDir()
	write := func(rel, body string) {
		t.Helper()
		p := filepath.Join(dir, filepath.FromSlash(rel))
		if err := os.MkdirAll(filepath.Dir(p), 0o750); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(p, []byte(body), 0o600); err != nil {
			t.Fatal(err)
		}
	}
	write("internal/kernel/decide.go", "// Package kernel.\npackage kernel\n")
	write("pkg/client/client.go", "package client\n")
	write("internal/kernel/decide_test.go", "package kernel\n")
	write("internal/kernel/testdata/decide_test.go", "package kernel\n")
	write("internal/vendor/a_test.go", "package vendor\n")
	write("internal/vendor/b_test.go", "package vendor\n")
	write("pkg/pb/x/x.pb.go", "package x\n")
	write("internal/vendor/proc.go", "//go:build unix\n\npackage vendor\n")
	write("internal/vendor/after.go", "package vendor\n\n//go:build unix\n")
	write(fzFile, "package fz\n")
	write("internal/fz/f_test.go", "package fz\n\nfunc FuzzParse(f *testing.F) {}\n")
	write("internal/fz/testdata/fuzz/FuzzParse/seed1", "go test fuzz v1\n")
	write("internal/nofz/n.go", "package nofz\n")
	write("internal/nofz/n_test.go", "package nofz\n\nfunc Fuzzy() {}\nfunc TestFuzz(t *testing.T) {}\n")
	return dir
}

// TestChangeScope pins which pull requests skip which test jobs. Every case
// that could hide a regression must land on the side that runs more.
func TestChangeScope(t *testing.T) {
	t.Parallel()
	dir := scopeFixture(t)

	cases := []scopeCase{
		{"docs only", []string{"docs/plans/f5.2-event-stream.md", "README.md", "docs/adr/0003-desktop-electron.md", "docs/adr/0004-desktop-gpui.md", "AGENTS.md"}, changeScope{}},
		{"frozen electron client runs no job", []string{"desktop/src/hostlink/link.ts", "desktop/README.md", "desktop/bun.lock"}, changeScope{}},
		{"Go file under the frozen electron client is Go", []string{"desktop/tool/main.go"}, changeScope{code: true, platform: true}},
		{"client code", []string{"pkg/client/client.go"}, changeScope{code: true, core: true}},
		{"generated code", []string{"pkg/pb/x/x.pb.go"}, changeScope{code: true, core: true}},
		{"proto sources are Go inputs", []string{"proto/fugue/host/v1/event.proto"}, changeScope{code: true, rust: true, core: true}},
		{"markdown fixture is code", []string{"internal/arch/testdata/layers-good/docs/adr/0002-vendor-domain.md"}, changeScope{code: true}},
		{"root testdata markdown is code", []string{"testdata/notes.md"}, changeScope{code: true}},
		{"gate document is code", []string{"docs/quality-gates.md"}, changeScope{code: true}},
		{"portable Go", []string{"internal/kernel/decide.go", "docs/ports.md"}, changeScope{code: true, core: true}},
		{"build constraint", []string{"internal/vendor/proc.go"}, changeScope{code: true, platform: true, core: true}},
		{"constraint after the package clause is not one", []string{"internal/vendor/after.go"}, changeScope{code: true, core: true}},
		{"deleted Go file", []string{"internal/vendor/gone.go"}, changeScope{code: true, platform: true, core: true}},
		{"darwin suffix", []string{"internal/x/peer_darwin.go"}, changeScope{code: true, platform: true, core: true}},
		{"unix test suffix", []string{"internal/x/lock_unix_test.go"}, changeScope{code: true, platform: true, core: true}},
		{"other suffix", []string{"internal/x/socket_other.go"}, changeScope{code: true, platform: true, core: true}},
		{"os before arch", []string{"internal/x/sys_linux_amd64.go"}, changeScope{code: true, platform: true, core: true}},
		{"process tree", []string{"internal/process/stop.go"}, changeScope{code: true, platform: true, core: true}},
		{"host api", []string{"internal/hostapi/README.md"}, changeScope{}},
		{"host api code", []string{"internal/hostapi/server.go"}, changeScope{code: true, platform: true, core: true}},
		{"entry point", []string{"cmd/fugue/serve.go"}, changeScope{code: true, platform: true, core: true}},
		{"workflow", []string{prCI}, changeScope{code: true, platform: true, rust: true, core: true}},
		{"main workflow drives macOS core jobs", []string{".github/workflows/main.yml"}, changeScope{code: true, platform: true}},
		{"nightly workflow drives macOS core jobs", []string{".github/workflows/nightly.yml"}, changeScope{code: true, platform: true}},
		{"build workflow drives macOS core jobs", []string{".github/workflows/build.yml"}, changeScope{code: true, platform: true}},
		{"cache workflow drives macOS core jobs", []string{".github/workflows/cache.yml"}, changeScope{code: true, platform: true}},
		{"release workflow drives macOS core jobs", []string{".github/workflows/release.yml"}, changeScope{code: true, platform: true}},
		{"pr-meta workflow runs no macOS core job", []string{".github/workflows/pr-meta.yml"}, changeScope{code: true}},
		{"module", []string{"go.sum"}, changeScope{code: true, platform: true, core: true}},
		{"task file", []string{taskfile}, changeScope{code: true, platform: true, rust: true, core: true}},
		{"changed tests name their packages once, sorted", []string{"internal/vendor/b_test.go", "internal/kernel/decide_test.go", "internal/vendor/a_test.go", "internal/kernel/decide.go"}, changeScope{code: true, platform: false, testPkgs: []string{"./internal/kernel", "./internal/vendor"}, core: true}},
		{"test fixtures are not packages", []string{"internal/kernel/testdata/decide_test.go"}, changeScope{code: true, core: true}},
		{"a deleted test leaves nothing to rerun", []string{"internal/gone/gone_test.go"}, changeScope{code: true, platform: true, core: true}},
		{"empty change set runs everything", nil, everything()},
		{"blank entries only", []string{"", " "}, everything()},
	}
	checkScopes(t, dir, cases)
}

type scopeCase struct {
	name    string
	changed []string
	want    changeScope
}

func checkScopes(t *testing.T, dir string, cases []scopeCase) {
	t.Helper()
	for _, tc := range cases {
		got := classifyChanges(dir, tc.changed)
		if diff := cmp.Diff(tc.want, got, cmp.AllowUnexported(changeScope{})); diff != "" {
			t.Errorf("%s: scope mismatch (-want +got):\n%s", tc.name, diff)
		}
	}
}

const (
	gpuiMain = "desktop-gpui/crates/fugue-app/src/main.rs"
	fzPkg    = "./internal/fz"
	fzFile   = "internal/fz/f.go"
)

// TestChangeScopeMarksRustInputs pins FUG-583: what the desktop-gpui/ build and
// its tests read runs the gpui job, and nothing else does.
func TestChangeScopeMarksRustInputs(t *testing.T) {
	t.Parallel()
	dir := scopeFixture(t)
	for file, want := range map[string]bool{
		gpuiMain:                                            true,
		"desktop-gpui/shots/grid.png":                       false,
		"desktop-gpui/crates/ui-kit/README.md":              false,
		"proto/buf.yaml":                                    false,
		".cargo/config.toml":                                true,
		"desktop-gpui/rust-toolchain.toml":                  true,
		"desktop-gpui/README.md":                            false,
		"proto/fugue/host/v1/host.proto":                    true,
		"desktop/src/kit/fonts/Inter-Regular.ttf":           true,
		"desktop/src/main.ts":                               false,
		"internal/transcript/testdata/format_duration.json": true,
		taskfile:                     true,
		prCI:                         true,
		".github/workflows/gpui.yml": true,
		".github/workflows/main.yml": false,
		fzFile:                       false,
	} {
		if got := classifyChanges(dir, []string{file}).rust; got != want {
			t.Errorf("%s: rust = %t, want %t", file, got, want)
		}
	}
	if !everything().rust {
		t.Error("an unreadable diff must run the gpui job")
	}
}

// The push filter of gpui.yml is the list the pull request scope evaluates, so
// main and pull requests run the gpui job for the same changes.
func TestGPUIWorkflowPathsMatchTheRustPathFilter(t *testing.T) {
	t.Parallel()
	data, err := fs.ReadFile(os.DirFS("../.."), ".github/workflows/gpui.yml")
	if err != nil {
		t.Fatal(err)
	}
	_, list, _ := strings.Cut(string(data), "    paths:\n")
	var got []string
	for line := range strings.Lines(list) {
		item, ok := strings.CutPrefix(strings.TrimSpace(line), "- ")
		if !ok || strings.HasPrefix(item, "cron:") {
			break
		}
		got = append(got, strings.Trim(item, `"`))
	}
	if diff := cmp.Diff(rustPathFilter(), got); diff != "" {
		t.Errorf("gpui.yml paths differ from rustPathFilter (-want +got):\n%s", diff)
	}
}

// TestChangeScopeSkipsGoJobsAndPicksFuzzPackages pins FUG-381: desktop-gpui/
// and documentation no Go test reads skip the Go jobs, the documents a Go test
// reads do not, and the PR fuzzes only changed packages with a fuzz target.
func TestChangeScopeSkipsGoJobsAndPicksFuzzPackages(t *testing.T) {
	t.Parallel()
	checkScopes(t, scopeFixture(t), []scopeCase{
		{"gpui client only", []string{gpuiMain, "desktop-gpui/Cargo.lock", "desktop-gpui/README.md"}, changeScope{rust: true}},
		{"contract tests of the Rust host run the core job", []string{"cmd/fugue/contract_rust_test.go", "cmd/fugue/contract_rpc_test.go"}, changeScope{code: true, platform: true, core: true}},
		{"the bridge test and the core builder run the core job", []string{"internal/hostapi/bridge_rust_test.go", "internal/testutil/corebuild.go"}, changeScope{code: true, platform: true, core: true}},
		{"a new migration runs the core job", []string{"internal/storage/migrations/9999_new.sql"}, changeScope{code: true, platform: true, core: true}},
		{"the Go data directory lock runs the core job", []string{"internal/storage/lock.go"}, changeScope{code: true, platform: true, core: true}},
		{"the Go vault runs the core job", []string{"internal/vault/sql_store.go"}, changeScope{code: true, platform: true, core: true}},
		{"the Go crypto runs the core job", []string{"internal/crypto/keyring.go"}, changeScope{code: true, platform: true, core: true}},
		{"the Go vendor store runs the core job", []string{"internal/vendorstore/events.go"}, changeScope{code: true, platform: true, core: true}},
		{"the cheap vault fixture runs the core job", []string{"internal/testutil/cheapvault/cheapvault.go"}, changeScope{code: true, platform: true, core: true}},
		{"the Go host of the contract suite runs the core job", []string{"internal/app/host.go", "internal/config/config.go"}, changeScope{code: true, platform: true, core: true}},
		{"core rust only", []string{"core/crates/rpc/src/lib.rs", "core/Cargo.lock"}, changeScope{core: true}},
		{"the settings list a core test reads", []string{"desktop-gpui/crates/fugue-hostlink/testdata/effective_config_keys.tsv"}, changeScope{code: true, rust: true, core: true}},
		{"gpui client with docs", []string{gpuiMain, "docs/adr/0004-desktop-gpui.md"}, changeScope{rust: true}},
		{"Go file under gpui is Go", []string{"desktop-gpui/x/main.go"}, changeScope{code: true, platform: true, rust: true}},
		{"go.mod under gpui is Go", []string{"desktop-gpui/go.mod"}, changeScope{code: true, rust: true}},
		{"Go file under adr is Go", []string{"docs/adr/x.go"}, changeScope{code: true, platform: true}},
		{"sql and patch anywhere are Go inputs", []string{"desktop-gpui/m.sql", "docs/adr/p.patch"}, changeScope{code: true, rust: true}},
		{"gpui client with Go", []string{gpuiMain, "pkg/client/client.go"}, changeScope{code: true, rust: true, core: true}},
		{"ADR read by the arch tests", []string{"docs/adr/0002-vendor-domain.md"}, changeScope{code: true}},
		{"dependency table", []string{"docs/dependencies.md"}, changeScope{code: true}},
		{"error code table", []string{"docs/error-codes.md"}, changeScope{code: true}},
		{"verification registry", []string{"docs/verification.md"}, changeScope{code: true}},
		{"fuzz package by Go file", []string{fzFile}, changeScope{code: true, fuzzPkgs: []string{fzPkg}, core: true}},
		{"fuzz package by test file", []string{"internal/fz/f_test.go", fzFile}, changeScope{code: true, testPkgs: []string{fzPkg}, testRuns: []string{"FuzzParse"}, fuzzPkgs: []string{fzPkg}, core: true}},
		{"fuzz package by corpus entry", []string{"internal/fz/testdata/fuzz/FuzzParse/seed1"}, changeScope{code: true, fuzzPkgs: []string{fzPkg}}},
		{"package without a fuzz target", []string{"internal/nofz/n.go"}, changeScope{code: true, core: true}},
		{"deleted package has nothing to fuzz", []string{"internal/gone/g.go"}, changeScope{code: true, platform: true, core: true}},
	})
}

func TestChangesCommandPrintsStepOutputs(t *testing.T) {
	t.Parallel()
	out, err := execute(t, "changes", "-files", "docs/ports.md")
	if err != nil {
		t.Fatal(err)
	}
	if diff := cmp.Diff("code=false\nplatform=false\nrust=false\ncore=false\ntest_pkgs=\ntest_run=\nfuzz_pkgs=\n", out); diff != "" {
		t.Errorf("output (-want +got):\n%s", diff)
	}
	out, err = execute(t, "changes", "-files", "cmd/fugue/serve.go")
	if err != nil {
		t.Fatal(err)
	}
	if diff := cmp.Diff("code=true\nplatform=true\nrust=false\ncore=true\ntest_pkgs=\ntest_run=\nfuzz_pkgs=\n", out); diff != "" {
		t.Errorf("output (-want +got):\n%s", diff)
	}
}

// A diff that cannot be computed must never skip a job.
func TestChangesFailsSafeOnABrokenDiff(t *testing.T) {
	t.Parallel()
	out, err := execute(t, "changes", "-dir", t.TempDir(), "-base", "no-such-ref", "-head", "HEAD")
	if err != nil {
		t.Fatal(err)
	}
	if !strings.Contains(out, "code=true") || !strings.Contains(out, "platform=true") {
		t.Errorf("a broken diff must run everything, got:\n%s", out)
	}
	if _, err := execute(t, "changes"); !errors.Is(err, ErrUsage) {
		t.Errorf("no input: err = %v, want ErrUsage", err)
	}
}

// The stress job reruns ten counts under one 10-minute package timeout, so it
// gets the changed test functions, never the whole package.
func TestChangesPrintsTheChangedTestFunctionsForStress(t *testing.T) {
	t.Parallel()
	dir := t.TempDir()
	body := "package heavy\n\nimport \"testing\"\n\n" +
		"func TestOne(t *testing.T) {}\nfunc FuzzTwo(f *testing.F) {}\n" +
		"func TestMain(m *testing.M) {}\nfunc Testing() {}\nfunc helper() {}\n" +
		"func (s *suite) TestMethod() {}\n"
	if err := os.MkdirAll(filepath.Join(dir, "internal", "heavy"), 0o750); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(dir, "internal", "heavy", "heavy_test.go"), []byte(body), 0o600); err != nil {
		t.Fatal(err)
	}
	out, err := execute(t, "changes", "-dir", dir, "-files", "internal/heavy/heavy_test.go,internal/heavy/gone_test.go")
	if err != nil {
		t.Fatal(err)
	}
	if !strings.Contains(out, "test_pkgs=./internal/heavy\ntest_run=^(FuzzTwo|TestOne)$\n") {
		t.Errorf("output lacks the heavy package and its test functions:\n%s", out)
	}
}

// gitRepo makes a repository holding files in one commit and returns its
// directory and a git command runner for it.
func gitRepo(t *testing.T, files ...string) (string, func(args ...string)) {
	t.Helper()
	dir := t.TempDir()
	git := func(args ...string) {
		t.Helper()
		if _, err := capture(t.Context(), dir, "git", append([]string{"-c", "user.name=diff-test", "-c", "user.email=diff@example.com"}, args...)...); err != nil {
			t.Fatal(err)
		}
	}
	git("init", "-q")
	for _, f := range files {
		p := filepath.Join(dir, filepath.FromSlash(f))
		if err := os.MkdirAll(filepath.Dir(p), 0o750); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(p, []byte(f+"\n"), 0o600); err != nil {
			t.Fatal(err)
		}
	}
	git("add", ".")
	git("commit", "-q", "-m", "one")
	return dir, git
}

// Renaming a gate file away is a change to it.
func TestGateGuardSeesAGateFileRenamedAway(t *testing.T) {
	t.Parallel()
	for _, gate := range []string{"desktop-gpui/rustfmt.toml", "quality/ci_test.go"} {
		dir, git := gitRepo(t, gate)
		git("mv", gate, "moved.txt")
		git("commit", "-q", "-m", "two")
		_, err := execute(t, "gateguard", "-dir", dir, "-base", "HEAD~1", "-head", "HEAD")
		if !errors.Is(err, ErrGateGuard) || !strings.Contains(err.Error(), gate) {
			t.Errorf("%s renamed away: err = %v, want the gate guard to name it", gate, err)
		}
	}
}

// git quotes a non-ASCII name unless told not to; a quoted path would match no
// pattern and skip its job.
func TestDiffsReadNonASCIINames(t *testing.T) {
	t.Parallel()
	dir, git := gitRepo(t, "README.md")
	for _, f := range []string{"desktop-gpui/café.rs", "internal/arch/café_test.go"} {
		p := filepath.Join(dir, filepath.FromSlash(f))
		if err := os.MkdirAll(filepath.Dir(p), 0o750); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(p, []byte("x\n"), 0o600); err != nil {
			t.Fatal(err)
		}
	}
	git("add", ".")
	git("commit", "-q", "-m", "two")
	out, err := execute(t, "changes", "-dir", dir, "-base", "HEAD~1", "-head", "HEAD")
	if err != nil || !strings.Contains(out, "rust=true") {
		t.Errorf("a Rust file with a non-ASCII name must run gpui: %v\n%s", err, out)
	}
	if _, err := execute(t, "gateguard", "-dir", dir, "-base", "HEAD~1", "-head", "HEAD"); !errors.Is(err, ErrGateGuard) {
		t.Errorf("a gate file with a non-ASCII name: err = %v, want ErrGateGuard", err)
	}
}

// A rename is a delete plus an add: the diff must list both paths, or a file
// renamed out of a Go-relevant tree would hide its old location.
func TestChangesDiffListsBothSidesOfARename(t *testing.T) {
	t.Parallel()
	dir := t.TempDir()
	git := func(args ...string) string {
		t.Helper()
		out, err := capture(t.Context(), dir, "git", append([]string{"-c", "user.name=rename-test", "-c", "user.email=rename@example.com"}, args...)...)
		if err != nil {
			t.Fatal(err)
		}
		return strings.TrimSpace(out)
	}
	git("init", "-q")
	if err := os.WriteFile(filepath.Join(dir, "a.go"), []byte("package a\n\nvar X = 1\n"), 0o600); err != nil {
		t.Fatal(err)
	}
	git("add", ".")
	git("commit", "-q", "-m", "base")
	base := git("rev-parse", "HEAD")
	if err := os.MkdirAll(filepath.Join(dir, "desktop-gpui"), 0o750); err != nil {
		t.Fatal(err)
	}
	git("mv", "a.go", "desktop-gpui/a.rs")
	git("commit", "-q", "-m", "rename")
	out, err := execute(t, "changes", "-dir", dir, "-base", base, "-head", "HEAD")
	if err != nil {
		t.Fatal(err)
	}
	if !strings.Contains(out, "code=true") {
		t.Errorf("a Go file renamed into desktop-gpui/ must still run the Go jobs:\n%s", out)
	}
}
