package main

import (
	"io/fs"
	"os"
	"path"
	"regexp"
	"slices"
	"strings"
	"testing"
)

// A change under core/ alone runs no Go job, so every Go test that builds a
// core binary must be picked up by the test-pkg step of the core job.
func TestCoreJobRunsEveryGoTestOfTheCore(t *testing.T) {
	t.Parallel()
	repo := os.DirFS("../..")
	packages, run := coreJobTestStep(t, repo)
	files := coreBuildingTests(t, repo)
	if len(files) == 0 {
		t.Fatal("no Go test builds a core binary: the check looks in the wrong place")
	}
	tests := regexp.MustCompile(`(?m)^func (Test\w+)\(`)
	for file, source := range files {
		if dir := "./" + path.Dir(file); !slices.Contains(packages, dir) {
			t.Errorf("%s: the core job does not test %s", file, dir)
		}
		for _, test := range tests.FindAllStringSubmatch(source, -1) {
			if !run.MatchString(test[1]) {
				t.Errorf("%s: the core job does not run %s", file, test[1])
			}
		}
	}
}

// coreJobTestStep is the packages and the -run pattern of the core job's Go tests.
func coreJobTestStep(t *testing.T, repo fs.FS) ([]string, *regexp.Regexp) {
	t.Helper()
	workflow, err := fs.ReadFile(repo, prCI)
	if err != nil {
		t.Fatal(err)
	}
	step := regexp.MustCompile(`go tool task test-pkg PKG='([^']+)' RUN='([^']+)'`).FindStringSubmatch(string(workflow))
	if step == nil {
		t.Fatalf("%s runs no Go test of the core", prCI)
	}
	return strings.Fields(step[1]), regexp.MustCompile(step[2])
}

// coreBuildingTests maps each Go test file that builds a core binary to its source.
func coreBuildingTests(t *testing.T, repo fs.FS) map[string]string {
	t.Helper()
	found := map[string]string{}
	for _, pattern := range []string{"cmd/*/*_test.go", "internal/*/*_test.go"} {
		files, err := fs.Glob(repo, pattern)
		if err != nil {
			t.Fatal(err)
		}
		for _, file := range files {
			source, err := fs.ReadFile(repo, file)
			if err != nil {
				t.Fatal(err)
			}
			if strings.Contains(string(source), "testutil."+"BuildCore(t") {
				found[file] = string(source)
			}
		}
	}
	return found
}
