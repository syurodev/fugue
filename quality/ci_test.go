package quality

import (
	"encoding/json"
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
	osUbuntu     = "ubuntu-latest"
	osMacOS      = "macos-latest"
	changesCmd   = "fuguegate changes"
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
	return []string{"fmt", "lint", "vet", "arch", "test", "coverage", "deadcode", "mod", "proto", "fuzz-short", "mutation-changed", "gate-guard", "commit-lint"}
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
	main := readWorkflow(t, "main.yml")
	if !strings.Contains(pr, "types: [opened, synchronize, reopened]\n") {
		t.Error("pr.yml must run only on opened, synchronize and reopened")
	}
	for _, want := range []string{"edited", "labeled", "unlabeled"} {
		if !strings.Contains(meta, want) {
			t.Errorf("pr-meta.yml does not react to %q", want)
		}
	}
	for _, want := range []string{changesCmd, "needs: changes", "needs: [changes, test]"} {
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
	for _, job := range []string{"\n  test:\n", "\n  test-macos:\n", "\n  stress:\n", "\n  stress-macos:\n", "\n  coverage:\n"} {
		_, body, ok := strings.Cut(pr, job)
		body, _, _ = strings.Cut(body, "\n\n  ")
		if !ok || !strings.Contains(body, "if: vars.PR_TESTS == 'on'") {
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
	for _, want := range []string{"  warm:", "-race -shuffle=on -count=1 -covermode=atomic", "golangci-lint"} {
		if !strings.Contains(string(task), want) {
			t.Errorf("Taskfile.yml `warm` lacks %q: it must build what the CI builds", want)
		}
	}
}

// The coverage job reuses the profile the ubuntu test job already produced instead
// of running the whole suite a second time.
func TestCoverageJobReusesTheTestProfile(t *testing.T) {
	t.Parallel()
	pr := readWorkflow(t, "pr.yml")
	for _, want := range []string{"upload-artifact", "download-artifact", "needs: [changes, test]", "name: cover-profile"} {
		if !strings.Contains(pr, want) {
			t.Errorf("pr.yml lacks %q", want)
		}
	}
	_, coverage, _ := strings.Cut(pr, "\n  coverage:\n")
	coverage, _, _ = strings.Cut(coverage, "\n  deadcode:\n")
	if strings.Contains(coverage, "task test") {
		t.Error("the coverage job runs the test suite again")
	}
}

func TestActionsArePinnedToCommits(t *testing.T) {
	t.Parallel()
	for _, name := range []string{"pr.yml", "pr-meta.yml", "main.yml", "nightly.yml", "cache.yml", "ui.yml", "desktop.yml", "build.yml", "release.yml"} {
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

// The ui/ module is a separate Go module with a cgo build, so its gates run
// in their own workflow, on ubuntu only (build, vet and lint; tests removed in
// FUG-163 because the Gio app is frozen under D-35 / ES-12), triggered by the
// changes scope for ui/, pkg/ and proto/ (ADR 0002, quality-gates §9).
func TestUIWorkflowRunsTheModuleGates(t *testing.T) {
	t.Parallel()
	ui := readWorkflow(t, "ui.yml")
	pr := readWorkflow(t, "pr.yml")
	task, err := os.ReadFile("../Taskfile.yml")
	if err != nil {
		t.Fatal(err)
	}
	lintVersion := versionPattern.FindSubmatch(task)
	if lintVersion == nil {
		t.Fatal(errNoVersion)
	}
	wantLint := "golangci-lint@" + string(lintVersion[1])
	for _, want := range []string{osUbuntu, "go build ./...", "go vet ./...", wantLint} {
		if !strings.Contains(ui, want) {
			t.Errorf("ui.yml lacks %q", want)
		}
	}
	if strings.Contains(ui, osMacOS) {
		t.Errorf("ui.yml runs a %s job; the frozen Gio module is built on ubuntu only (D-35)", osMacOS)
	}
	for _, pkg := range []string{"gcc", "pkg-config", "libwayland-dev", "libx11-xcb-dev", "libxkbcommon-x11-dev", "libgles2-mesa-dev"} {
		if !strings.Contains(ui, pkg) {
			t.Errorf("ui.yml does not install the Gio build requirement %q", pkg)
		}
	}
	if !strings.Contains(pr, "ui: ${{ steps.scope.outputs.ui }}") {
		t.Error("pr.yml does not export the ui change scope")
	}
}

// The desktop/ project is Bun and TypeScript outside the Go modules, so its
// gates run in their own workflow, triggered by the changes scope for desktop/
// and proto/ (ADR 0003, quality-gates section 9).
func TestDesktopWorkflowRunsTheProjectGates(t *testing.T) {
	t.Parallel()
	desktop := readWorkflow(t, "desktop.yml")
	for _, want := range []string{
		changesCmd, "needs.changes.outputs.desktop == 'true'", "working-directory: desktop", osUbuntu,
		"bun install --frozen-lockfile", "bun run typecheck", "bun run lint", "bun run test", "bun run build",
	} {
		if !strings.Contains(desktop, want) {
			t.Errorf("desktop.yml lacks %q", want)
		}
	}
	if strings.Contains(desktop, "--no-frozen-lockfile") || strings.Contains(desktop, "--no-sandbox") {
		t.Error("desktop.yml weakens the lockfile or the sandbox")
	}
	// The macOS job runs only the platform-dependent tests, no build.
	_, macJob, ok := strings.Cut(desktop, "  desktop-macos:")
	if !ok {
		t.Fatal("desktop.yml has no desktop (macos-latest) job")
	}
	for _, want := range []string{"name: desktop (macos-latest)", "runs-on: " + osMacOS, "needs.changes.outputs.desktop == 'true'", "bun install --frozen-lockfile", "bun run test:platform"} {
		if !strings.Contains(macJob, want) {
			t.Errorf("the desktop macOS job lacks %q", want)
		}
	}
	for _, banned := range []string{"bun run build", "bun run package", "bun run typecheck", "bun run test\n"} {
		if strings.Contains(macJob, banned) {
			t.Errorf("the desktop macOS job runs %q; it only runs the platform tests", banned)
		}
	}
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
