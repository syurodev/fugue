package main

import (
	"fmt"
	"io/fs"
	"maps"
	"os"
	"path"
	"regexp"
	"slices"
	"strings"
	"testing"
	"testing/fstest"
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

// buildsCore reports whether source builds a core binary, by either builder.
func buildsCore(source string) bool {
	return strings.Contains(source, "testutil."+"BuildCore") || strings.Contains(source, "core"+"Binary(")
}

// coreBuildingTests maps each Go test file that builds a core binary to its source.
func coreBuildingTests(t *testing.T, repo fs.FS) map[string]string {
	t.Helper()
	found := map[string]string{}
	visit := func(file string, entry fs.DirEntry, err error) error {
		if err != nil {
			return err
		}
		if entry.IsDir() && entry.Name() == "testdata" {
			return fs.SkipDir
		}
		if entry.IsDir() || !strings.HasSuffix(file, "_test.go") {
			return nil
		}
		source, err := fs.ReadFile(repo, file)
		if err != nil {
			return fmt.Errorf("read %s: %w", file, err)
		}
		if buildsCore(string(source)) {
			found[file] = string(source)
		}
		return nil
	}
	for _, tree := range []string{"cmd", "internal"} {
		if err := fs.WalkDir(repo, tree, visit); err != nil {
			t.Fatal(err)
		}
	}
	return found
}

func TestCoreBuildingTestsAreFoundAtAnyDepth(t *testing.T) {
	t.Parallel()
	call := &fstest.MapFile{Data: []byte("testutil." + "BuildCore(t, dir, pkg)")}
	found := coreBuildingTests(t, fstest.MapFS{
		"cmd/a/a_test.go":                 call,
		"cmd/b/b_test.go":                 {Data: []byte("core" + "Binary(t, name)")},
		"internal/a/b/c/c_test.go":        call,
		"internal/a/testdata/d/d_test.go": call,
		"internal/a/a.go":                 call,
	})
	if got := slices.Sorted(maps.Keys(found)); !slices.Equal(got, []string{"cmd/a/a_test.go", "cmd/b/b_test.go", "internal/a/b/c/c_test.go"}) {
		t.Fatalf("found %v", got)
	}
}
