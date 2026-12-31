package quality

import (
	"io/fs"
	"os"
	"path"
	"path/filepath"
	"regexp"
	"strings"
	"testing"
)

const (
	workflowsDir    = ".github/workflows"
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
	jobTest      = "test"
	jobTestMacOS = "test-macos"
	// The one macOS job of build.yml: it packages, then tests core/.
	jobPackageMacOS = "package-macos"
	// The keys that would let a job be skipped or fail without failing its run.
	jobCondition  = "if:"
	allowsFailure = "continue-on-error"

	buildWorkflow = "build.yml"
	gpuiWorkflow  = "gpui.yml"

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
	return []string{"fmt", jobLint, jobVet, jobArch, jobTest, jobCoverage, "deadcode", "mod", "proto", jobFuzzShort, jobGPUI, "mutation-changed", "gate-guard", "commit-lint"}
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
	if !strings.Contains(pr, "types: [opened, synchronize, reopened]\n") {
		t.Error("pr.yml must run only on opened, synchronize and reopened")
	}
	for _, want := range []string{"edited", "labeled", "unlabeled"} {
		if !strings.Contains(meta, want) {
			t.Errorf("pr-meta.yml does not react to %q", want)
		}
	}
	for _, want := range []string{changesCmd, needsChanges} {
		if !strings.Contains(pr, want) {
			t.Errorf("pr.yml lacks %q", want)
		}
	}
}

// FUG-411 and FUG-691: no stress job reruns Go tests, on a pull request or on a
// merge, and the cache is warmed only when a Go input changed.
func TestNoGoStressAndTheCacheFiltersByGoInput(t *testing.T) {
	t.Parallel()
	if strings.Contains(readWorkflow(t, prWorkflow), "\n  stress:\n") {
		t.Error("pr.yml has a stress job")
	}
	cache := readWorkflow(t, cacheWorkflow)
	for _, want := range []string{"    paths:\n", "\"!desktop-gpui/**\"", "\"!desktop/**\"", "\"**/*.go\"", "\"**/testdata/**\""} {
		if !strings.Contains(cache, want) {
			t.Errorf("cache.yml push filter lacks %q", want)
		}
	}
}

// rustToolchainFirst reports whether the job installs the pinned toolchain in a
// step of its own before the first cargo task (FUG-679).
func rustToolchainFirst(job string) bool {
	install := strings.Index(job, "rustup toolchain install")
	return install >= 0 && install < strings.Index(job, "go tool task core:")
}

// coreTestLine is the whole line with which the job runs the tests of core/, so
// that no `|| true` or `echo` around the task passes.
func coreTestLine(job string) string {
	if job == "repeat-tests" {
		return "\n            go tool task core:test || { failed=1; echo \"::error::run $i of the core tests failed\"; }\n"
	}
	return "\n      - run: go tool task core:test\n"
}

// refuseSkippableJobs fails when a job or step of the workflow may be skipped
// or may fail without failing the run. The one exception is the release job of
// build.yml, which writes and so runs for a pushed tag only
// (TestOnlyTheReleaseJobWritesAndItNeedsEveryOtherJob).
func refuseSkippableJobs(t *testing.T, name string) {
	t.Helper()
	workflow := readWorkflow(t, name)
	if name == buildWorkflow {
		workflow = strings.Replace(workflow, "\n"+releaseOnly, "\n", 1)
	}
	for _, banned := range []string{jobCondition, allowsFailure} {
		if strings.Contains(workflow, banned) {
			t.Errorf("%s contains %q: its test jobs always run and fail the workflow", name, banned)
		}
	}
}

// FUG-691: the nightly and the release tag build and test core/ on macOS and
// test it on Linux, with the toolchain installed first. Every version tag runs
// them, and no job or step of the two workflows may be skipped or allowed to
// fail.
func TestNightlyAndTagRunTheRustCoreTests(t *testing.T) {
	t.Parallel()
	if !strings.Contains(readWorkflow(t, buildWorkflow), "  push:\n    tags: [\"v*\"]\n") {
		t.Error("build.yml must run on every version tag")
	}
	for _, name := range []string{buildWorkflow, nightlyWorkflow} {
		refuseSkippableJobs(t, name)
	}
	// build.yml calls gpui.yml: the release waits for these jobs too.
	refuseSkippableJobs(t, gpuiWorkflow)
	for name, jobs := range map[string]map[string]string{
		buildWorkflow:   {jobTest: osUbuntu, jobPackageMacOS: osMacOS},
		nightlyWorkflow: {"repeat-tests": osUbuntu, jobTestMacOS: osMacOS},
	} {
		workflow := readWorkflow(t, name)
		for job, os := range jobs {
			// jobBody cuts the newline of the last line.
			body := jobBody(workflow, job) + "\n"
			if !strings.Contains(body, "runs-on: "+os) || !strings.Contains(body, coreTestLine(job)) || !rustToolchainFirst(body) {
				t.Errorf("%s job %q does not test core/ on %s after installing the toolchain", name, job, os)
			}
			if os == osMacOS && !strings.Contains(body, "\n      - run: go tool task core:build\n") {
				t.Errorf("%s job %q does not build core/", name, job)
			}
		}
	}
}

// FUG-691: no macOS job runs Go tests, so no macOS Go cache is warmed.
func TestCacheWarmsNoMacOS(t *testing.T) {
	t.Parallel()
	body := jobBody(readWorkflow(t, cacheWorkflow), "warm")
	if !strings.Contains(body, "runs-on: ubuntu-latest") || strings.Contains(body, "macos") {
		t.Error("cache.yml must warm ubuntu only")
	}
}

func TestNightlyWorkflowRunsTheLongJobs(t *testing.T) {
	t.Parallel()
	nightly := readWorkflow(t, nightlyWorkflow)
	for _, want := range []string{onSchedule, "repeat-tests:", "test-macos:", "gate-tests:", "seq 1 20"} {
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
	for _, want := range []string{"push:", "branches: [main]", onSchedule, osUbuntu, "go tool task warm"} {
		if !strings.Contains(cache, want) {
			t.Errorf("cache.yml lacks %q", want)
		}
	}
	task, err := os.ReadFile("../Taskfile.yml")
	if err != nil {
		t.Fatal(err)
	}
	for _, want := range []string{"  warm:", "go test -race -shuffle=on -count=1 -run '^$' ./...", "golangci-lint"} {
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

// FUG-691: the gate tests are what notice a loosened workflow, so every pull
// request runs them, under the required name `test (ubuntu-latest)`. arch has
// its own job.
func TestPRRunsTheGateTests(t *testing.T) {
	t.Parallel()
	body := jobBody(readWorkflow(t, prWorkflow), jobTest) + "\n"
	for _, want := range []string{
		"    name: test (ubuntu-latest)\n",
		"    runs-on: ubuntu-latest\n",
		"      - uses: actions/setup-go@",
		"          go-version-file: go.mod\n",
		"\n      - run: go tool task test-pkg PKG='./quality ./cmd/fuguegate ./tools/...'\n",
	} {
		if !strings.Contains(body, want) {
			t.Errorf("pr.yml job test lacks %q", want)
		}
	}
	for _, banned := range []string{"needs:", jobCondition, allowsFailure} {
		if strings.Contains(body, banned) {
			t.Errorf("pr.yml job test contains %q: it runs on every pull request and fails it", banned)
		}
	}
}

// FUG-691: the required checks whose work is gone still report, on every pull
// request, and can never fail or stay pending.
func TestEmptyRequiredChecksStillReport(t *testing.T) {
	t.Parallel()
	pr := readWorkflow(t, prWorkflow)
	for job, name := range map[string]string{jobTestMacOS: "name: test (macos-latest)", jobCoverage: "", "mutation-changed": ""} {
		body := jobBody(pr, job)
		if !strings.Contains(body, name) || !strings.Contains(body, "runs-on: ubuntu-latest") || !strings.Contains(body, "echo") {
			t.Errorf("pr.yml job %q must report under its required name and only echo", job)
		}
		for _, banned := range []string{"needs:", jobCondition, "exit 1", "go "} {
			if strings.Contains(body, banned) {
				t.Errorf("pr.yml job %q contains %q: it does no work", job, banned)
			}
		}
	}
}

// FUG-691: the core job is what guards the Rust core on a pull request, and a
// required check of main. It runs when a core input changed, and also when the
// changes job fails; its format, clippy and test steps are never skipped.
func TestCoreJobRunsTheRustCoreGates(t *testing.T) {
	t.Parallel()
	pr := readWorkflow(t, prWorkflow)
	// core:test is the job's last step, whose line the cut of the body does not end.
	body := jobBody(pr, "core") + "\n"
	for _, want := range []string{
		"    needs: changes\n",
		"    if: ${{ !cancelled() && (needs.changes.result != 'success' || needs.changes.outputs.core == 'true') }}\n",
		"runs-on: ubuntu-latest",
		"- run: go tool task core:fmt\n",
		"- run: go tool task core:lint\n",
		"- run: go tool task core:test\n",
	} {
		if !strings.Contains(body, want) {
			t.Errorf("pr.yml job core lacks %q", want)
		}
	}
	if strings.Count(body, jobCondition) != 1 || strings.Contains(body, allowsFailure) {
		t.Error("pr.yml job core must have its job condition only and allow no failure")
	}
	if !strings.Contains(pr, "core: ${{ steps.scope.outputs.core }}") {
		t.Error("the changes job does not say whether a core input changed")
	}
	task := readRepoFile(t, "Taskfile.yml")
	for _, want := range []string{
		"cd core && cargo fmt --all -- --check'",
		"cd core && cargo clippy {{.CARGO_JOBS}} --locked --workspace --all-targets -- -D warnings'",
		"cd core && cargo test {{.CARGO_JOBS}} --locked --workspace --no-fail-fast'",
	} {
		if !strings.Contains(task, want) {
			t.Errorf("Taskfile.yml lacks %q", want)
		}
	}
}

// `task test` and `task test-pkg` stay profile-free; `task coverage` keeps its
// own profile without the race detector and applies the floor and baseline.
func TestCoverageTasksKeepTheFloor(t *testing.T) {
	t.Parallel()
	task := readRepoFile(t, "Taskfile.yml")
	_, testTask, _ := strings.Cut(task, "\n  test:\n")
	testTask, _, _ = strings.Cut(testTask, "\n  coverage:\n")
	if strings.Contains(testTask, "coverprofile") || strings.Count(testTask, "go test -race -shuffle=on -count=") != 2 {
		t.Error("`task test` and `task test-pkg` must run with -race and -shuffle=on and without a cover profile: `task coverage` takes the profile")
	}
	_, coverTask, _ := strings.Cut(task, "\n  coverage:\n")
	coverTask, _, _ = strings.Cut(coverTask, "\n  deadcode:\n")
	if strings.Contains(coverTask, "-race") || !strings.Contains(coverTask, "-coverprofile=cover.out") {
		t.Error("`task coverage` must write cover.out without the race detector")
	}
	floor := "go run ./cmd/fuguegate coverage -profile cover.out -baseline quality/coverage.json"
	if !strings.Contains(coverTask, floor) {
		t.Errorf("`task coverage` must run %q: the floor and baseline", floor)
	}
}

// macOS tests never run on a pull request (FUG-381): pr.yml has no macOS
// runner, and the required check `test (macos-latest)` is a job that passes on
// ubuntu, because dropping the job would leave the required check pending.
// nightly.yml and build.yml keep the macOS runs (TestNightlyAndTagRunTheRustCoreTests).
func TestPRWorkflowRunsNoMacOSRunner(t *testing.T) {
	t.Parallel()
	pr := readWorkflow(t, prWorkflow)
	for _, banned := range []string{"runs-on: macos", "test-shard-macos", "stress-macos", "matrix.os"} {
		if strings.Contains(pr, banned) {
			t.Errorf("pr.yml contains %q: macOS runs nightly and on tags, never on a pull request", banned)
		}
	}
}

// Only desktop-gpui/ and documentation no Go test reads skip the Go jobs. Each
// of them waits for the changes job and runs when it fails (fail safe); fmt
// and arch always run.
func TestPRGoJobsSkipWhenNoGoInputChanged(t *testing.T) {
	t.Parallel()
	pr := readWorkflow(t, prWorkflow)
	for _, job := range []string{jobLint, jobVet, "deadcode", "mod", "proto", jobFuzzShort} {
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
// the changes job fails), and again on main, on tags (build.yml calls gpui.yml,
// FUG-694) and daily, as the same tasks.
func TestGPUIJobRunsTheRustGates(t *testing.T) {
	t.Parallel()
	pr := jobBody(readWorkflow(t, prWorkflow), jobGPUI)
	for _, want := range []string{needsChanges, "!cancelled()", "needs.changes.result != 'success'", "needs.changes.outputs.rust == 'true'", "runs-on: ubuntu-latest"} {
		if !strings.Contains(pr, want) {
			t.Errorf("pr.yml job gpui lacks %q", want)
		}
	}
	other := readWorkflow(t, gpuiWorkflow)
	for _, want := range []string{"branches: [main]", "  workflow_call:\n", onSchedule, `"desktop-gpui/**"`, `"proto/**/*.proto"`} {
		if !strings.Contains(other, want) {
			t.Errorf("gpui.yml lacks %q", want)
		}
	}
	if !strings.Contains(jobBody(readWorkflow(t, buildWorkflow), "client")+"\n", "    uses: ./.github/workflows/gpui.yml\n") {
		t.Error("build.yml must run the Rust gates on a tag")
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
		"cargo clippy {{.CARGO_JOBS}} --locked -p fugue-app -- -D warnings'",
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
	main := jobBody(readWorkflow(t, gpuiWorkflow), jobGPUI)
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

// A PR fuzzes only the changed packages that declare a fuzz target.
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
}

// arch and the self-tests of quality/, cmd/fuguegate and tools/ guard the Rust
// core and the client too: the release tag and the nightly run them (FUG-691).
func TestGateTestsRunOnTagAndNightly(t *testing.T) {
	t.Parallel()
	for _, name := range []string{buildWorkflow, nightlyWorkflow} {
		line := "\n      - run: go tool task test-pkg PKG='./internal/arch/... ./quality ./cmd/fuguegate ./tools/...' -- -timeout 20m\n"
		if !strings.Contains(jobBody(readWorkflow(t, name), "gate-tests")+"\n", line) {
			t.Errorf("%s does not run the gate tests", name)
		}
	}
}

func TestActionsArePinnedToCommits(t *testing.T) {
	t.Parallel()
	for _, name := range []string{prWorkflow, gpuiWorkflow, "pr-meta.yml", nightlyWorkflow, cacheWorkflow, buildWorkflow, "release.yml"} {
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
