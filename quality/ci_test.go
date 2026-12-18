package quality

import (
	"encoding/json"
	"fmt"
	"io/fs"
	"os"
	"path"
	"path/filepath"
	"regexp"
	"strings"
	"testing"
)

const (
	workflowsDir = ".github/workflows"
	mainWorkflow = "main.yml"
	osUbuntu     = "ubuntu-latest"
	osMacOS      = "macos-latest"
	changesCmd   = "fuguegate changes"

	jobLint      = "lint"
	jobVet       = "vet"
	jobArch      = "arch"
	jobCoverage  = "coverage"
	jobFuzzShort = "fuzz-short"

	desktopGate = "needs.changes.outputs.desktop == 'true'"
	bunInstall  = "bun install --frozen-lockfile"
	bunBuild    = "bun run build"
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
	return []string{"fmt", jobLint, jobVet, jobArch, "test", jobCoverage, "deadcode", "mod", "proto", jobFuzzShort, "mutation-changed", "gate-guard", "commit-lint"}
}

// quality-gates section 9 lists the jobs a PR must pass; each is a job in pr.yml
// or pr-meta.yml and, once branch protection is on, a required status check.
func TestPRWorkflowRunsEveryRequiredJob(t *testing.T) {
	t.Parallel()
	pr := readWorkflow(t, "pr.yml")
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
	pr := readWorkflow(t, "pr.yml")
	for _, want := range []string{"GOOS=darwin", "golangci-lint/v2"} {
		if !strings.Contains(pr, want) {
			t.Errorf("pr.yml lint job lacks %q for darwin-only files", want)
		}
	}
}

// Labels and title edits rerun only the meta checks; the code gates run on
// pushes, decide their scope with fuguegate changes, and every merge runs the
// macOS tests that a portable change skipped.
func TestPRWorkflowsSplitByTrigger(t *testing.T) {
	t.Parallel()
	pr := readWorkflow(t, "pr.yml")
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
	for _, want := range []string{changesCmd, "needs: changes", "needs: [changes, test-shard]"} {
		if !strings.Contains(pr, want) {
			t.Errorf("pr.yml lacks %q", want)
		}
	}
	for _, want := range []string{"branches: [main]", "runs-on: macos-latest", "go tool task test"} {
		if !strings.Contains(main, want) {
			t.Errorf("main.yml lacks %q", want)
		}
	}
}

// PR tests are paused behind the PR_TESTS repository variable (quality-gates
// section 11, 2026-11-23); every version tag runs the full suite, coverage and
// the stress of the tests changed since the previous tag on both systems.
func TestTagBuildRunsTestsWhilePRTestsArePaused(t *testing.T) {
	t.Parallel()
	pr := readWorkflow(t, "pr.yml")
	for _, job := range []string{"\n  test-shard:\n", "\n  test:\n", "\n  stress:\n", "\n  coverage:\n"} {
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

// A beta tag builds the Linux .deb and the macOS (Apple silicon) .dmg and .zip
// and publishes one pre-release without rerunning the suite: it refuses a
// malformed tag, a commit outside main and a red main workflow, only the release
// job may write, and the release needs both builds.
func TestBetaWorkflowGuardsTheTagAndPublishesAPreRelease(t *testing.T) {
	t.Parallel()
	beta := readWorkflow(t, "beta.yml")
	for _, want := range []string{
		"tags: ['v*-beta.*']", `^v[0-9]+\.[0-9]+\.[0-9]+-beta\.[0-9]+$`,
		"git merge-base --is-ancestor", "workflows/main.yml/runs?head_sha=", "completed/success",
		"-X main.version=", "-c.extraMetadata.version=", "sha256sum",
		"--prerelease --verify-tag --generate-notes", "--notes-start-tag",
	} {
		if !strings.Contains(beta, want) {
			t.Errorf("beta.yml lacks %q", want)
		}
	}
	if strings.Contains(beta, "go tool task test") || strings.Contains(beta, "pull_request") {
		t.Error("beta.yml must not rerun the suite or run on pull requests")
	}
	if got := strings.Count(beta, "contents: write"); got != 1 {
		t.Errorf("beta.yml grants contents: write %d times, want once (the release job)", got)
	}
}

// The macOS job builds the host for darwin/arm64 with the tag version, packages
// the .dmg and .zip for arm64, proves the ad-hoc signature verifies (the host in
// Contents/Resources included) and runs the packaged host and app; the release
// job needs both builds, writes one SHA256SUMS over the three package kinds, never
// overwrites a release and tells the reader how to open an unnotarized app.
func TestBetaWorkflowBuildsAndPublishesTheMacApp(t *testing.T) {
	t.Parallel()
	beta := readWorkflow(t, "beta.yml")
	macJob := workflowJob(t, beta, "  build-macos:")
	for _, want := range []string{
		"needs: verify", "runs-on: " + osMacOS, "timeout-minutes: 45",
		"GOOS=darwin GOARCH=arm64 go build", "-X main.version=$VERSION", "-o bin/fugue",
		"--mac dmg zip --arm64", "-c.extraMetadata.version=$VERSION", "--publish never",
		"codesign --verify --deep --strict --verbose=2", "Contents/Resources/fugue", "Signature=adhoc",
		`host_version`, "Contents/MacOS/Fugue", "SYNX_FUGUE_DATA_DIR=",
		"name: beta-macos-${{ github.ref_name }}", "desktop/dist/*.dmg", "desktop/dist/*.zip",
	} {
		if !strings.Contains(macJob, want) {
			t.Errorf("the build-macos job lacks %q", want)
		}
	}
	if strings.Contains(macJob, "contents: write") {
		t.Error("the build-macos job must not be able to write")
	}
	linuxJob := workflowJob(t, beta, "  build:")
	for _, want := range []string{"needs: verify", "runs-on: " + osUbuntu, "--linux deb", "name: beta-linux-${{ github.ref_name }}"} {
		if !strings.Contains(linuxJob, want) {
			t.Errorf("the Linux build job lacks %q", want)
		}
	}
	release := workflowJob(t, beta, "  release:")
	for _, want := range []string{
		"needs: [build, build-macos]", "pattern: beta-*-${{ github.ref_name }}", "merge-multiple: true",
		"sha256sum -- *.deb *.dmg *.zip > SHA256SUMS", "gh release view",
		"--notes", "xattr -dr com.apple.quarantine /Applications/Fugue.app", "Open Anyway",
		"assets/*.deb assets/*.dmg assets/*.zip assets/SHA256SUMS",
	} {
		if !strings.Contains(release, want) {
			t.Errorf("the release job lacks %q", want)
		}
	}
	builder, err := os.ReadFile(filepath.Join("..", "desktop", "electron-builder.yml"))
	if err != nil {
		t.Fatal(err)
	}
	for _, want := range []string{
		"target: dmg", "target: zip", "arch: [arm64]", "category: public.app-category.developer-tools",
		`identity: "-"`, "from: ../bin/fugue",
	} {
		if !strings.Contains(string(builder), want) {
			t.Errorf("electron-builder.yml lacks %q", want)
		}
	}
}

// workflowJob returns the text of one top-level job: from its header line to the
// next job header (a line with two spaces of indent and a name) or the file end.
func workflowJob(t *testing.T, workflow, header string) string {
	t.Helper()
	_, rest, found := strings.Cut(workflow, "\n"+header+"\n")
	if !found {
		t.Fatalf("no job %q in the workflow", strings.TrimSpace(header))
	}
	if i := regexp.MustCompile(`(?m)^  [a-z][a-z-]*:\n`).FindStringIndex(rest); i != nil {
		return rest[:i[0]]
	}
	return rest
}

func TestNightlyWorkflowRunsTheLongJobs(t *testing.T) {
	t.Parallel()
	nightly := readWorkflow(t, "nightly.yml")
	for _, want := range []string{"schedule:", "fuzz-long:", "mutation-full:", "repeat-tests:", "windows-build:", "-time 10m"} {
		if !strings.Contains(nightly, want) {
			t.Errorf("nightly.yml lacks %q", want)
		}
	}
}

// A cache written by a pull request is invisible to other pull requests, and a key
// is written once, so only the default branch can hand every PR a warm cache.
func TestCacheWorkflowWarmsTheDefaultBranch(t *testing.T) {
	t.Parallel()
	cache := readWorkflow(t, "cache.yml")
	for _, want := range []string{"push:", "branches: [main]", "schedule:", osUbuntu, osMacOS, "go tool task warm"} {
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
	pr := readWorkflow(t, "pr.yml")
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
	pr := readWorkflow(t, "pr.yml")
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
// main.yml and nightly.yml keep the macOS runs (TestPRWorkflowsSplitByTrigger,
// TestNightlyStressRunsTwentyCountsOnUbuntuAndMacOS).
func TestPRWorkflowRunsNoMacOSRunner(t *testing.T) {
	t.Parallel()
	pr := readWorkflow(t, "pr.yml")
	for _, banned := range []string{"runs-on: macos", "test-shard-macos", "stress-macos", "matrix.os"} {
		if strings.Contains(pr, banned) {
			t.Errorf("pr.yml contains %q: macOS runs on main and nightly, never on a pull request", banned)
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
	pr := readWorkflow(t, "pr.yml")
	for _, job := range []string{jobLint, jobVet, "test-shard", jobCoverage, "deadcode", "mod", "proto", "stress", jobFuzzShort} {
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

// A PR fuzzes only the changed packages that declare a fuzz target; the
// nightly fuzzes every target for ten minutes.
func TestPRFuzzsOnlyChangedPackages(t *testing.T) {
	t.Parallel()
	fuzz := jobBody(readWorkflow(t, "pr.yml"), jobFuzzShort)
	for _, want := range []string{"needs.changes.outputs.fuzz_pkgs != ''", `task fuzz-short PKG="$FUZZ_PKGS"`} {
		if !strings.Contains(fuzz, want) {
			t.Errorf("the fuzz-short job lacks %q", want)
		}
	}
	task := readRepoFile(t, "Taskfile.yml")
	if !strings.Contains(task, "fuguegate fuzz -time 20s {{if .PKG}}{{.PKG}}{{else}}./...{{end}}") {
		t.Error("`task fuzz-short` must fuzz the packages of PKG, and every package without it")
	}
	if !strings.Contains(readWorkflow(t, "nightly.yml"), "fuguegate fuzz -time 10m ./...") {
		t.Error("nightly.yml must fuzz every package")
	}
}

// The self-tests of quality/ and cmd/fuguegate run on a PR only when a gate
// input changed, decided by an explicit path match in the changes job: never
// by a skipped test. Main, the release tag and the nightly run every test.
func TestSelfTestsAreGatedByPathAndRunEverywhereElse(t *testing.T) {
	t.Parallel()
	pr := readWorkflow(t, "pr.yml")
	for _, want := range []string{
		"id: selftests",
		"selftests: ${{ steps.selftests.outputs.run }}",
		"SELFTESTS: ${{ needs.changes.outputs.selftests }}",
		"quality/|tools/|cmd/fuguegate/|proto/",
		`desktop/bunfig\.toml$`,
		`desktop/package\.json$`,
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
	for _, name := range []string{mainWorkflow, "build.yml"} {
		if !strings.Contains(readWorkflow(t, name), "go tool task test") {
			t.Errorf("%s does not run the whole suite", name)
		}
	}
	if !strings.Contains(readWorkflow(t, "nightly.yml"), "go tool task nightly-test") {
		t.Error("nightly.yml does not run the whole suite")
	}
}

func TestActionsArePinnedToCommits(t *testing.T) {
	t.Parallel()
	for _, name := range []string{"pr.yml", "pr-meta.yml", mainWorkflow, "nightly.yml", "cache.yml", "desktop.yml", "build.yml", "release.yml", "beta.yml"} {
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

// The desktop/ project is Bun and TypeScript outside the Go modules, so its
// gates run in their own workflow, triggered by the changes scope for desktop/
// and proto/ (ADR 0003, quality-gates section 9).
func TestDesktopWorkflowRunsTheProjectGates(t *testing.T) {
	t.Parallel()
	desktop := readWorkflow(t, "desktop.yml")
	for _, want := range []string{
		changesCmd, desktopGate, "working-directory: desktop", osUbuntu,
		bunInstall, "bun run typecheck", "bun run lint", "bun run test", bunBuild,
	} {
		if !strings.Contains(desktop, want) {
			t.Errorf("desktop.yml lacks %q", want)
		}
	}
	if strings.Contains(desktop, "--no-frozen-lockfile") || strings.Contains(desktop, "--no-sandbox") {
		t.Error("desktop.yml weakens the lockfile or the sandbox")
	}
	// The macOS job runs only the platform-dependent tests, no build.
	macJob := desktopJob(t, desktop, "  desktop-macos:", "name: desktop (macos-latest)", "runs-on: "+osMacOS, desktopGate, bunInstall, "bun run test:platform")
	for _, banned := range []string{bunBuild, "bun run package", "bun run typecheck", "bun run test\n"} {
		if strings.Contains(macJob, banned) {
			t.Errorf("the desktop macOS job runs %q; it only runs the platform tests", banned)
		}
	}
}

// The e2e job runs the Playwright suite against the built renderer and keeps
// the results on failure; it never compares golden PNGs (desktop/e2e/README.md).
func TestDesktopWorkflowRunsTheE2ESuite(t *testing.T) {
	t.Parallel()
	desktopJob(t, readWorkflow(t, "desktop.yml"), "  e2e:\n", "name: e2e (ubuntu-latest)", "runs-on: "+osUbuntu, desktopGate,
		"working-directory: desktop", bunInstall, "bunx playwright install --with-deps chromium", bunBuild, "bunx playwright test",
		"if: failure()", "upload-artifact", "desktop/test-results")
}

// desktopJob returns the text of the job that starts at header (up to the next
// job) and reports each wanted string it lacks.
func desktopJob(t *testing.T, workflow, header string, wants ...string) string {
	t.Helper()
	_, job, ok := strings.Cut(workflow, header)
	if !ok {
		t.Fatalf("desktop.yml has no job %q", header)
	}
	if i := strings.Index(job, "\n  # "); i >= 0 {
		job = job[:i]
	}
	for _, want := range wants {
		if !strings.Contains(job, want) {
			t.Errorf("desktop.yml job %q lacks %q", strings.TrimSpace(header), want)
		}
	}
	return job
}

// The package manager settings that keep the npm supply chain closed
// (desktop-shell section 6): a 7-day release age, a flat node_modules, install
// scripts for electron only, and every version pinned exactly.
func TestDesktopPackageSettingsCloseTheSupplyChain(t *testing.T) {
	t.Parallel()
	bunfig, err := os.ReadFile("../desktop/bunfig.toml")
	if err != nil {
		t.Fatal(err)
	}
	for _, want := range []string{"minimumReleaseAge = 604800", `linker = "hoisted"`} {
		if !strings.Contains(string(bunfig), want) {
			t.Errorf("desktop/bunfig.toml lacks %q", want)
		}
	}
	raw, err := os.ReadFile("../desktop/package.json")
	if err != nil {
		t.Fatal(err)
	}
	var pkg struct {
		Trusted      []string          `json:"trustedDependencies"`
		Dependencies map[string]string `json:"dependencies"`
		DevDeps      map[string]string `json:"devDependencies"`
	}
	if err := json.Unmarshal(raw, &pkg); err != nil {
		t.Fatal(err)
	}
	if len(pkg.Trusted) != 1 || pkg.Trusted[0] != "electron" {
		t.Errorf("trustedDependencies = %v, want only electron", pkg.Trusted)
	}
	exact := regexp.MustCompile(`^\d+\.\d+\.\d+$`)
	for _, deps := range []map[string]string{pkg.Dependencies, pkg.DevDeps} {
		for name, version := range deps {
			if !exact.MatchString(version) {
				t.Errorf("desktop/package.json pins %s to %q, want an exact version", name, version)
			}
		}
	}
}
