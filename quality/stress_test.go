package quality

import (
	"io/fs"
	"os"
	"strings"
	"testing"
)

func readRepoFile(t *testing.T, name string) string {
	t.Helper()
	data, err := fs.ReadFile(os.DirFS(".."), name)
	if err != nil {
		t.Fatal(err)
	}
	return string(data)
}

// The nightly job repeats the tests of core/ twenty times on ubuntu and fails
// when any run failed (FUG-691).
func TestNightlyRepeatsTheCoreTests(t *testing.T) {
	t.Parallel()
	body := jobBody(readWorkflow(t, nightlyWorkflow), "repeat-tests") + "\n"
	for _, want := range []string{"repeat-tests (ubuntu-latest)", "seq 1 20", "task core:test || { failed=1;", "\n          exit $failed\n"} {
		if !strings.Contains(body, want) {
			t.Errorf("nightly.yml repeat-tests lacks %q", want)
		}
	}
}

// Speed budgets are tests under the perf build tag: no workflow and not `task
// check` runs them; `task perf` runs them by hand (FUG-691).
func TestPerfBudgetsRunOnlyByHand(t *testing.T) {
	t.Parallel()
	task := readRepoFile(t, "Taskfile.yml")
	_, afterPerf, ok := strings.Cut(task, "\n  perf:\n")
	if !ok || !strings.Contains(afterPerf, "-tags perf") {
		t.Fatal("Taskfile.yml has no perf task running the perf-tagged tests")
	}
	_, afterCheck, _ := strings.Cut(task, "\n  check:")
	check, _, _ := strings.Cut(afterCheck, "\n  fix:")
	if strings.Contains(check, "perf") {
		t.Error("task check runs the perf budgets")
	}
	workflows, err := os.ReadDir("../" + workflowsDir)
	if err != nil {
		t.Fatal(err)
	}
	for _, entry := range workflows {
		if strings.Contains(readWorkflow(t, entry.Name()), "perf") {
			t.Errorf("%s names the perf budgets", entry.Name())
		}
	}
	for _, dir := range []string{"internal/perf"} {
		for _, file := range perfFiles(t, dir) {
			if head := readRepoFile(t, dir+"/"+file); !strings.HasPrefix(head, "//go:build perf\n") {
				t.Errorf("%s/%s must start with //go:build perf", dir, file)
			}
		}
	}
}

// perfFiles lists the speed-budget test files of dir: every test file of
// internal/perf and the *_perf_test.go files elsewhere.
func perfFiles(t *testing.T, dir string) []string {
	t.Helper()
	entries, err := os.ReadDir("../" + dir)
	if err != nil {
		t.Fatal(err)
	}
	var out []string
	for _, e := range entries {
		name := e.Name()
		if strings.HasSuffix(name, "_test.go") && (dir == "internal/perf" || strings.HasSuffix(name, "_perf_test.go")) {
			out = append(out, name)
		}
	}
	return out
}

// The upgrade and downgrade drills run across two real builds of the Go host:
// the cross-build test sits behind the drill build tag, and only the release
// gate runs it (FUG-691).
func TestDrillRunsOnlyInTheReleaseGate(t *testing.T) {
	t.Parallel()
	task := readRepoFile(t, "Taskfile.yml")
	_, afterDrill, ok := strings.Cut(task, "\n  drill:\n")
	drill, _, _ := strings.Cut(afterDrill, "\n  windows-build:")
	if !ok || !strings.Contains(drill, "-tags drill") || !strings.Contains(drill, "TestDrillAcrossBuilds") {
		t.Fatal("Taskfile.yml has no drill task running the drill-tagged cross-build test")
	}
	workflows, err := os.ReadDir("../.github/workflows")
	if err != nil {
		t.Fatal(err)
	}
	for _, entry := range workflows {
		if strings.Contains(readWorkflow(t, entry.Name()), "task drill") {
			t.Errorf("%s runs task drill", entry.Name())
		}
	}
	_, afterCheck, _ := strings.Cut(task, "\n  check:")
	check, _, _ := strings.Cut(afterCheck, "\n  fix:")
	if strings.Contains(check, "drill") {
		t.Error("task check runs the drill")
	}
	if head := readRepoFile(t, "cmd/fugue/drill_builds_test.go"); !strings.HasPrefix(head, "//go:build drill\n") {
		t.Error("cmd/fugue/drill_builds_test.go must start with //go:build drill")
	}
}
