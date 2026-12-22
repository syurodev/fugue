package quality

import (
	"fmt"
	"io/fs"
	"os"
	"path"
	"path/filepath"
	"regexp"
	"slices"
	"strings"
	"testing"
)

const (
	workflowsDir    = ".github/workflows"
	mainWorkflow    = "main.yml"
	prWorkflow      = "pr.yml"
	nightlyWorkflow = "nightly.yml"
	cacheWorkflow   = "cache.yml"
	osUbuntu        = "ubuntu-latest"
	osMacOS         = "macos-latest"
	changesCmd      = "fuguegate changes"

	jobLint      = "lint"
	jobVet       = "vet"
	jobArch      = "arch"
	jobCoverage  = "coverage"
	jobFuzzShort = "fuzz-short"
	jobGPUI      = "gpui"

	needsChanges = "needs: changes"
	onSchedule   = "schedule:"
)

var (
	usesLine  = regexp.MustCompile(`(?m)^\s*(?:-\s*)?uses:\s*(\S+)`)
	fullSHA   = regexp.MustCompile(`@[0-9a-f]{40}$`)
	localUses = regexp.MustCompile(`^\./`)
)

// unpinnedActions lists `uses:` references that are not pinned to a full commit
// SHA, which a moved tag could otherwise change under the repository.
func unpinnedActions(workflow string) []string {
	var out []string
	for _, m := range usesLine.FindAllStringSubmatch(workflow, -1) {
		if !localUses.MatchString(m[1]) && !fullSHA.MatchString(m[1]) {
			out = append(out, m[1])
		}
	}
	return out
}

func readWorkflow(t *testing.T, name string) string {
	t.Helper()
	data, err := fs.ReadFile(os.DirFS(".."), path.Join(workflowsDir, name))
	if err != nil {
		t.Fatal(err)
	}
	return string(data)
}

// prGateTasks lists the tasks quality-gates section 9 requires of every PR;
// they are the jobs of pr.yml, and their test-shaped members are also the
// heavy tasks of section 6.
func prGateTasks() []string {
	return []string{"fmt", jobLint, jobVet, jobArch, "test", jobCoverage, "deadcode", "mod", "proto", jobFuzzShort, jobGPUI, "mutation-changed", "gate-guard", "commit-lint"}
}

// quality-gates section 9 lists the jobs a PR must pass; each is a job in pr.yml
// or pr-meta.yml and, once branch protection is on, a required status check.
func TestPRWorkflowRunsEveryRequiredJob(t *testing.T) {
	t.Parallel()
	pr := readWorkflow(t, prWorkflow)
	meta := readWorkflow(t, "pr-meta.yml")
	for _, job := range prGateTasks() {
		if !strings.Contains(pr+meta, "\n  "+job+":\n") {
			t.Errorf("pr.yml and pr-meta.yml have no job %q", job)
		}
	}
	for _, os := range []string{osUbuntu, osMacOS} {
		if !strings.Contains(pr, os) {
			t.Errorf("pr.yml does not run tests on %s", os)
		}
	}
	for _, want := range []string{"fetch-depth: 0", "gateguard", "commitlint", "label-actor", "-approver"} {
		if !strings.Contains(meta, want) {
			t.Errorf("pr-meta.yml lacks %q", want)
		}
	}
}

func TestPRWorkflowLintsDarwin(t *testing.T) {
	t.Parallel()
	pr := readWorkflow(t, prWorkflow)
	for _, want := range []string{"GOOS=darwin", "golangci-lint/v2"} {
		if !strings.Contains(pr, want) {
			t.Errorf("pr.yml lint job lacks %q for darwin-only files", want)
		}
	}
}

// Labels and title edits rerun only the meta checks; the code gates run on
// pushes, decide their scope with fuguegate changes, and macOS tests
// run nightly and on tags, not on a merge (FUG-412).
func TestPRWorkflowsSplitByTrigger(t *testing.T) {
	t.Parallel()
	pr := readWorkflow(t, prWorkflow)
	meta := readWorkflow(t, "pr-meta.yml")
	main := readWorkflow(t, mainWorkflow)
	if !strings.Contains(pr, "types: [opened, synchronize, reopened]\n") {
		t.Error("pr.yml must run only on opened, synchronize and reopened")
	}
	for _, want := range []string{"edited", "labeled", "unlabeled"} {
		if !strings.Contains(meta, want) {
			t.Errorf("pr-meta.yml does not react to %q", want)
		}
	}
	for _, want := range []string{changesCmd, needsChanges, "needs: [changes, test-shard]"} {
		if !strings.Contains(pr, want) {
			t.Errorf("pr.yml lacks %q", want)
		}
	}
	if !strings.Contains(main, "branches: [main]") {
		t.Error("main.yml lacks the push trigger on main")
	}
}

// shardList is the group list of the shard matrix of one job.
func shardList(workflow, job string) []string {
	m := regexp.MustCompile(`group: \[([^\]]+)\]`).FindStringSubmatch(jobBody(workflow, job))
	if m == nil {
		return nil
	}
	return strings.Split(strings.ReplaceAll(m[1], " ", ""), ",")
}

// FUG-411 and FUG-412: main has no macOS job, only the Go-input push filter
// and the ubuntu stress; no stress job is left in pr.yml.
func TestMainWorkflowHasNoMacOSAndFiltersByGoInput(t *testing.T) {
	t.Parallel()
	pr := readWorkflow(t, prWorkflow)
	main := readWorkflow(t, mainWorkflow)
	for _, banned := range []string{"runs-on: macos", "\n  test-macos:", "test-group.sh"} {
		if strings.Contains(main, banned) {
			t.Errorf("main.yml contains %q: macOS runs nightly and on tags, never on a merge", banned)
		}
	}
	if strings.Contains(pr, "\n  stress:\n") {
		t.Error("pr.yml has a stress job: stress runs on merge (main.yml), never on a pull request")
	}
	for _, name := range []string{mainWorkflow, cacheWorkflow} {
		body := readWorkflow(t, name)
		for _, want := range []string{"    paths:\n", "\"!desktop-gpui/**\"", "\"!desktop/**\"", "\"**/*.go\"", "\"**/testdata/**\""} {
			if !strings.Contains(body, want) {
				t.Errorf("%s push filter lacks %q", name, want)
			}
		}
	}
}

// FUG-412: the nightly runs the full macOS suite once, in the same shards as
// the Linux test-shard job of pr.yml.
func TestNightlyRunsTheMacOSShards(t *testing.T) {
	t.Parallel()
	nightly := readWorkflow(t, nightlyWorkflow)
	body := jobBody(nightly, "test-macos")
	for _, want := range []string{"runs-on: macos-latest", "quality/test-group.sh", "fail-fast: false", "name: test-macos (${{ matrix.group }})"} {
		if !strings.Contains(body, want) {
			t.Errorf("nightly.yml test-macos lacks %q", want)
		}
	}
	want := shardList(readWorkflow(t, prWorkflow), "test-shard")
	if got := shardList(nightly, "test-macos"); len(want) == 0 || !slices.Equal(got, want) {
		t.Errorf("nightly.yml test-macos shards %v differ from pr.yml test-shard %v", got, want)
	}
	if strings.Contains(jobBody(nightly, "repeat-tests"), "macos") {
		t.Error("repeat-tests must not run on macOS: the suite runs there once, in test-macos")
	}
}

// FUG-412: macOS is warmed on the schedule and by hand, never on a push.
func TestCacheWarmsMacOSOnlyOnASchedule(t *testing.T) {
	t.Parallel()
	body := jobBody(readWorkflow(t, cacheWorkflow), "warm")
	for _, want := range []string{"github.event_name == 'push'", `'["ubuntu-latest"]'`, osMacOS} {
		if !strings.Contains(body, want) {
			t.Errorf("cache.yml warm lacks %q", want)
		}
	}
	if strings.Count(body, osMacOS) != 1 || !strings.Contains(body, "' || '[\"ubuntu-latest\", \"macos-latest\"]'") {
		t.Error("cache.yml must list macOS only in the non-push matrix")
	}
}

// PR tests are paused behind the PR_TESTS repository variable (quality-gates
// section 11, 2026-11-23); every version tag runs the full suite, coverage and
// the stress of the tests changed since the previous tag on both systems.
func TestTagBuildRunsTestsWhilePRTestsArePaused(t *testing.T) {
	t.Parallel()
	pr := readWorkflow(t, prWorkflow)
	for _, job := range []string{"\n  test-shard:\n", "\n  test:\n", "\n  coverage:\n"} {
		_, body, ok := strings.Cut(pr, job)
		body, _, _ = strings.Cut(body, "\n\n  ")
		if !ok || !strings.Contains(body, "vars.PR_TESTS == 'on'") {
			t.Errorf("pr.yml job %q is not paused behind vars.PR_TESTS", strings.TrimSpace(job))
		}
	}
	build := readWorkflow(t, "build.yml")
	for _, want := range []string{
		"tags: [\"v*\"]", "name: test (ubuntu-latest)", "name: test (macos-latest)",
		"name: stress (ubuntu-latest)", "name: stress (macos-latest)", "go tool task test -- -json",
		"go tool task coverage", changesCmd, "git describe --tags --abbrev=0",
		"task test-pkg PKG=\"$PACKAGES\" RUN=\"$TESTS\" COUNT=1", "seq 1 10",
	} {
		if !strings.Contains(build, want) {
			t.Errorf("build.yml lacks %q", want)
		}
	}
}

func TestNightlyWorkflowRunsTheLongJobs(t *testing.T) {
	t.Parallel()
	nightly := readWorkflow(t, nightlyWorkflow)
	for _, want := range []string{onSchedule, "fuzz-long:", "mutation-full:", "repeat-tests:", "windows-build:", "-time 10m"} {
		if !strings.Contains(nightly, want) {
			t.Errorf("nightly.yml lacks %q", want)
		}
	}
}

// A cache written by a pull request is invisible to other pull requests, and a key
// is written once, so only the default branch can hand every PR a warm cache.
func TestCacheWorkflowWarmsTheDefaultBranch(t *testing.T) {
	t.Parallel()
	cache := readWorkflow(t, cacheWorkflow)
	for _, want := range []string{"push:", "branches: [main]", onSchedule, osUbuntu, osMacOS, "go tool task warm"} {
		if !strings.Contains(cache, want) {
			t.Errorf("cache.yml lacks %q", want)
		}
	}
	task, err := os.ReadFile("../Taskfile.yml")
	if err != nil {
		t.Fatal(err)
	}
	for _, want := range []string{"  warm:", "go test -race -shuffle=on -count=1 -run '^$' ./...", "-shuffle=on -count=1 -covermode=atomic", "golangci-lint"} {
		if !strings.Contains(string(task), want) {
			t.Errorf("Taskfile.yml `warm` lacks %q: it must build what the CI builds", want)
		}
	}
}

// jobBody is the text of one job of a workflow, from its header to the next
// job (a blank line followed by a two-space key).
func jobBody(workflow, job string) string {
	_, body, ok := strings.Cut(workflow, "\n  "+job+":\n")
	if !ok {
		return ""
	}
	body, _, _ = strings.Cut(body, "\n\n  ")
	return body
}

// The PR suite runs once, in the test shards, with the race detector, a fresh
// shuffle and a cover profile; the coverage job runs no test, downloads and
// merges the shard profiles and applies the same floor and baseline as `task
// coverage` (FUG-381). `task test` and `task test-pkg` stay profile-free.
func TestCoverageJobMergesTheShardProfiles(t *testing.T) {
	t.Parallel()
	pr := readWorkflow(t, prWorkflow)
	coverage := jobBody(pr, jobCoverage)
	for _, want := range []string{"needs: [changes, test-shard]", "actions/download-artifact@", "pattern: cover-*", "needs.test-shard.result", `"$SHARDS" != "success"`, "Require every shard"} {
		if !strings.Contains(coverage, want) {
			t.Errorf("the coverage job lacks %q", want)
		}
	}
	// The merge must see one profile per shard group: -expect is the size of the matrix.
	groups := regexp.MustCompile(`group: \[([^\]]+)\]`).FindStringSubmatch(jobBody(pr, "test-shard"))
	if groups == nil {
		t.Fatal("the test-shard job has no group matrix")
	}
	wantCmd := fmt.Sprintf("go tool task coverage-merge -- -expect %d cover-profiles/*/cover.out", len(strings.Split(groups[1], ",")))
	if !strings.Contains(coverage, wantCmd) {
		t.Errorf("the coverage job must run %q: every shard's profile is required", wantCmd)
	}
	for _, banned := range []string{"task test", "go test", "task coverage ", "task coverage\n", "services:", "-race"} {
		if strings.Contains(coverage, banned) {
			t.Errorf("the coverage job contains %q: it must only merge the shard profiles, never run the suite again", banned)
		}
	}
}

// The shards write the profiles the coverage job merges.
func TestShardsWriteTheProfilesAndTasksKeepTheFloor(t *testing.T) {
	t.Parallel()
	pr := readWorkflow(t, prWorkflow)
	shard := jobBody(pr, "test-shard")
	for _, want := range []string{"COVERPROFILE: cover.out", "name: cover-${{ matrix.group }}", "path: cover.out", "quality/test-group.sh"} {
		if !strings.Contains(shard, want) {
			t.Errorf("the test-shard job lacks %q", want)
		}
	}
	script, err := os.ReadFile("test-group.sh")
	if err != nil {
		t.Fatal(err)
	}
	for _, want := range []string{"-covermode=atomic", "-coverprofile=", "task test-pkg"} {
		if !strings.Contains(string(script), want) {
			t.Errorf("test-group.sh lacks %q", want)
		}
	}
}

// `task test` and `task test-pkg` stay profile-free; `task coverage` keeps its
// own profile without the race detector, and `task coverage-merge` applies the
// same floor and baseline to the merged one.
func TestCoverageTasksKeepTheFloor(t *testing.T) {
	t.Parallel()
	task := readRepoFile(t, "Taskfile.yml")
	_, testTask, _ := strings.Cut(task, "\n  test:\n")
	testTask, _, _ = strings.Cut(testTask, "\n  coverage:\n")
	if strings.Contains(testTask, "coverprofile") || strings.Count(testTask, "go test -race -shuffle=on -count=") != 2 {
		t.Error("`task test` and `task test-pkg` must run with -race and -shuffle=on and without a cover profile: the shards add the profile through COVERPROFILE")
	}
	_, coverTask, _ := strings.Cut(task, "\n  coverage:\n")
	coverTask, _, _ = strings.Cut(coverTask, "\n  coverage-merge:\n")
	if strings.Contains(coverTask, "-race") || !strings.Contains(coverTask, "-coverprofile=cover.out") {
		t.Error("`task coverage` must write cover.out without the race detector")
	}
	_, mergeTask, _ := strings.Cut(task, "\n  coverage-merge:\n")
	mergeTask, _, _ = strings.Cut(mergeTask, "\n  deadcode:\n")
	floor := "go run ./cmd/fuguegate coverage -profile cover.out -baseline quality/coverage.json"
	if !strings.Contains(coverTask, floor) || !strings.Contains(mergeTask, floor) {
		t.Errorf("`task coverage` and `task coverage-merge` must both run %q: the floor and baseline are the same", floor)
	}
	if !strings.Contains(mergeTask, "go run ./cmd/fuguegate covermerge -out cover.out {{.CLI_ARGS}}") || strings.Contains(mergeTask, "go test") {
		t.Error("`task coverage-merge` must merge the profiles it is given and run no test")
	}
}

// macOS tests never run on a pull request (FUG-381): pr.yml has no macOS
// runner, and the required check `test (macos-latest)` is a job that passes on
// ubuntu, because dropping the job would leave the required check pending.
// nightly.yml and build.yml keep the macOS runs (TestNightlyRunsTheMacOSShards,
// TestTagBuildRunsTestsWhilePRTestsArePaused).
func TestPRWorkflowRunsNoMacOSRunner(t *testing.T) {
	t.Parallel()
	pr := readWorkflow(t, prWorkflow)
	for _, banned := range []string{"runs-on: macos", "test-shard-macos", "stress-macos", "matrix.os"} {
		if strings.Contains(pr, banned) {
			t.Errorf("pr.yml contains %q: macOS runs nightly and on tags, never on a pull request", banned)
		}
	}
	body := jobBody(pr, "test-macos")
	if !strings.Contains(body, "name: test (macos-latest)") || !strings.Contains(body, "runs-on: ubuntu-latest") || strings.Contains(body, "exit 1") {
		t.Error("the test-macos job must keep the required check name `test (macos-latest)` and pass on ubuntu")
	}
}

// Only desktop-gpui/ and documentation no Go test reads skip the Go jobs. Each
// of them waits for the changes job and runs when it fails (fail safe); fmt
// and arch always run.
func TestPRGoJobsSkipWhenNoGoInputChanged(t *testing.T) {
	t.Parallel()
	pr := readWorkflow(t, prWorkflow)
	for _, job := range []string{jobLint, jobVet, "test-shard", jobCoverage, "deadcode", "mod", "proto", jobFuzzShort} {
		body := jobBody(pr, job)
		if !strings.Contains(body, "needs: ") || !strings.Contains(body, "needs.changes.result != 'success'") || !strings.Contains(body, "!cancelled()") {
			t.Errorf("pr.yml job %q is not gated on the changes job with the fail-safe condition", job)
		}
		if job != jobFuzzShort && !strings.Contains(body, "needs.changes.outputs.code == 'true'") {
			t.Errorf("pr.yml job %q does not skip when no Go input changed", job)
		}
	}
	for _, job := range []string{"fmt", jobArch} {
		if strings.Contains(jobBody(pr, job), "needs.changes") {
			t.Errorf("pr.yml job %q must run on every pull request", job)
		}
	}
}

// FUG-583: the Rust gates run on a PR when a Rust input changed (fail safe when
// the changes job fails), and again on main, on tags and daily, as the same tasks.
func TestGPUIJobRunsTheRustGates(t *testing.T) {
	t.Parallel()
	pr := jobBody(readWorkflow(t, prWorkflow), jobGPUI)
	for _, want := range []string{needsChanges, "!cancelled()", "needs.changes.result != 'success'", "needs.changes.outputs.rust == 'true'", "runs-on: ubuntu-latest"} {
		if !strings.Contains(pr, want) {
			t.Errorf("pr.yml job gpui lacks %q", want)
		}
	}
	other := readWorkflow(t, "gpui.yml")
	for _, want := range []string{"branches: [main]", `tags: ["v*"]`, onSchedule, `"desktop-gpui/**"`, `"proto/**/*.proto"`} {
		if !strings.Contains(other, want) {
			t.Errorf("gpui.yml lacks %q", want)
		}
	}
	for _, body := range []string{pr, jobBody(other, jobGPUI)} {
		for _, task := range []string{"gpui:fmt", "gpui:clippy", "gpui:test"} {
			if !strings.Contains(body, "go tool task "+task+"\n") && !strings.HasSuffix(body, "go tool task "+task) {
				t.Errorf("a gpui job does not run task %s", task)
			}
		}
	}
}

// The flags are the gate: without them clippy warnings pass, a stale Cargo.lock
// is rewritten and targets or crates are left out.
func TestGPUITasksKeepTheGateFlags(t *testing.T) {
	t.Parallel()
	task := readRepoFile(t, "Taskfile.yml")
	for _, want := range []string{
		"cargo fmt --check'",
		"cargo clippy {{.CARGO_JOBS}} --locked --workspace --all-targets --features fugue-store/shots -- -D warnings'",
		"cargo test {{.CARGO_JOBS}} --locked --workspace --no-fail-fast'",
		`go run ./cmd/fuguegate changes -files "$files"`,
		`git diff -z --name-only --no-renames "$base"`,
		"git ls-files -z --others --exclude-standard",
		"*) go tool task gpui:check ;;",
	} {
		if !strings.Contains(task, want) {
			t.Errorf("Taskfile.yml lacks %q", want)
		}
	}
}

// gpuiCache is the `path:` block of the cache step of a gpui job.
func gpuiCache(job string) string {
	_, block, _ := strings.Cut(job, "          path: |\n")
	block, _, _ = strings.Cut(block, "          key: ")
	return block
}

// Only main saves the cargo cache: a pull request restores it, so it never fills
// the repository's cache quota, and both name the same paths (the cache version
// depends on them). The format check runs before the slow steps.
func TestGPUIJobsRestoreAndSaveTheSameCache(t *testing.T) {
	t.Parallel()
	pr := jobBody(readWorkflow(t, prWorkflow), jobGPUI)
	main := jobBody(readWorkflow(t, "gpui.yml"), jobGPUI)
	if !strings.Contains(pr, "actions/cache/restore@") || strings.Contains(pr, "actions/cache@") {
		t.Error("pr.yml job gpui must only restore the cache")
	}
	if !strings.Contains(main, "actions/cache@") || strings.Contains(main, "restore-keys") {
		t.Error("gpui.yml must save the cache, starting from an exact key only")
	}
	if gpuiCache(pr) == "" || gpuiCache(pr) != gpuiCache(main) {
		t.Errorf("the cache paths differ:\n%s\n%s", gpuiCache(pr), gpuiCache(main))
	}
	for _, body := range []string{pr, main} {
		if !strings.Contains(body, "persist-credentials: false") {
			t.Error("a gpui job keeps the checkout credentials")
		}
		if fmtAt := strings.Index(body, "task gpui:fmt"); fmtAt < 0 || fmtAt > strings.Index(body, "apt-get") || fmtAt > strings.Index(body, "actions/cache") {
			t.Error("a gpui job must check the format before the libraries and the cache")
		}
	}
}

// A PR fuzzes only the changed packages that declare a fuzz target; the
// nightly fuzzes every target for ten minutes.
func TestPRFuzzsOnlyChangedPackages(t *testing.T) {
	t.Parallel()
	fuzz := jobBody(readWorkflow(t, prWorkflow), jobFuzzShort)
	for _, want := range []string{"needs.changes.outputs.fuzz_pkgs != ''", `task fuzz-short PKG="$FUZZ_PKGS"`} {
		if !strings.Contains(fuzz, want) {
			t.Errorf("the fuzz-short job lacks %q", want)
		}
	}
	task := readRepoFile(t, "Taskfile.yml")
	if !strings.Contains(task, "fuguegate fuzz -time 20s {{if .PKG}}{{.PKG}}{{else}}./...{{end}}") {
		t.Error("`task fuzz-short` must fuzz the packages of PKG, and every package without it")
	}
	if !strings.Contains(readWorkflow(t, nightlyWorkflow), "fuguegate fuzz -time 10m ./...") {
		t.Error("nightly.yml must fuzz every package")
	}
}

// The self-tests of quality/ and cmd/fuguegate run on a PR only when a gate
// input changed, decided by an explicit path match in the changes job: never
// by a skipped test. Main, the release tag and the nightly run every test.
func TestSelfTestsAreGatedByPathAndRunEverywhereElse(t *testing.T) {
	t.Parallel()
	pr := readWorkflow(t, prWorkflow)
	for _, want := range []string{
		"id: selftests",
		"selftests: ${{ steps.selftests.outputs.run }}",
		"SELFTESTS: ${{ needs.changes.outputs.selftests }}",
		"quality/|tools/|cmd/fuguegate/|proto/",
		`\.githooks/commit-msg$`,
	} {
		if !strings.Contains(pr, want) {
			t.Errorf("pr.yml lacks %q", want)
		}
	}
	script, err := os.ReadFile("test-group.sh")
	if err != nil {
		t.Fatal(err)
	}
	if !strings.Contains(string(script), `(cmd/fugue|internal/app|quality|cmd/fuguegate)`) {
		t.Error("test-group.sh does not leave quality and cmd/fuguegate out when SELFTESTS is not true")
	}
	if strings.Contains(string(script), "Skip") {
		t.Error("test-group.sh must not skip tests; t.Skip is banned")
	}
	if !strings.Contains(readWorkflow(t, "build.yml"), "go tool task test") {
		t.Error("build.yml does not run the whole suite")
	}
	if !strings.Contains(readWorkflow(t, nightlyWorkflow), "go tool task nightly-test") {
		t.Error("nightly.yml does not run the whole suite")
	}
}

func TestActionsArePinnedToCommits(t *testing.T) {
	t.Parallel()
	for _, name := range []string{prWorkflow, "gpui.yml", "pr-meta.yml", mainWorkflow, nightlyWorkflow, cacheWorkflow, "build.yml", "release.yml"} {
		if got := unpinnedActions(readWorkflow(t, name)); len(got) > 0 {
			t.Errorf("%s uses actions not pinned to a commit SHA: %v", name, got)
		}
	}
	bad, err := os.ReadFile(filepath.Join("testdata", "actions", "bad", workflowsDir, "broken.yml"))
	if err != nil {
		t.Fatal(err)
	}
	if got := unpinnedActions(string(bad)); len(got) != 1 || got[0] != "actions/checkout@v4" {
		t.Errorf("the violating fixture must be reported, got %v", got)
	}
}

// actionlint checks the syntax and expressions of a workflow. The files are named
// explicitly because inside a repository it would otherwise lint the repository's
// own workflows.
func TestActionlintGate(t *testing.T) {
	t.Parallel()
	bin := toolBinary(t, "actionlint")
	out, code := execIn(t.Context(), t, ".", nil, bin, filepath.Join("testdata", "actions", "bad", workflowsDir, "broken.yml"))
	if code == 0 {
		t.Errorf("actionlint passed on a broken workflow:\n%s", out)
	}
	for _, want := range []string{"missing", "duplicated"} {
		if !strings.Contains(out, want) {
			t.Errorf("actionlint did not mention %q:\n%s", want, out)
		}
	}
	if out, code := execIn(t.Context(), t, ".", nil, bin, filepath.Join("testdata", "actions", "good", workflowsDir, "ok.yml")); code != 0 {
		t.Errorf("actionlint failed on a clean workflow:\n%s", out)
	}
}

func TestCommitHookIsInstalledByTaskHooks(t *testing.T) {
	t.Parallel()
	info, err := os.Stat("../.githooks/commit-msg")
	if err != nil {
		t.Fatal(err)
	}
	if info.Mode()&0o111 == 0 {
		t.Error(".githooks/commit-msg is not executable")
	}
	hook, err := os.ReadFile("../.githooks/commit-msg")
	if err != nil {
		t.Fatal(err)
	}
	if !strings.Contains(string(hook), "fuguegate commitmsg") {
		t.Error("the hook does not call fuguegate commitmsg")
	}
	task, err := os.ReadFile("../Taskfile.yml")
	if err != nil {
		t.Fatal(err)
	}
	if !strings.Contains(string(task), "git config core.hooksPath .githooks") {
		t.Error("`task hooks` does not set core.hooksPath")
	}
}
