//go:build unix

package testutil

import (
	"errors"
	"path/filepath"
	"slices"
	"testing"
)

var errBuildFailed = errors.New("build failed")

func TestCoreWorkspaceBuildSelectsTheHostAndTheExamples(t *testing.T) {
	t.Parallel()
	cmd, binDir := coreWorkspaceBuild(t.Context(), "/core")
	for _, want := range []string{"--locked", "--workspace", "--examples", "fugue-hostd"} {
		if !slices.Contains(cmd.Args, want) {
			t.Errorf("command %v, want %s", cmd.Args, want)
		}
	}
	if binDir != filepath.Join("/core", "target", "debug") {
		t.Errorf("binaries in %s", binDir)
	}
}

func TestBuildOnceBuildsOnceForARun(t *testing.T) {
	t.Parallel()
	stamp, built := filepath.Join(t.TempDir(), "target", "stamp"), 0
	build := func() error { built++; return nil }
	failing := func() error { return errBuildFailed }
	if err := buildOnce(stamp, "run a", failing); !errors.Is(err, errBuildFailed) {
		t.Fatalf("a failed build = %v", err)
	}
	for _, run := range []string{"run a", "run a", "run b", "run b"} {
		if err := buildOnce(stamp, run, build); err != nil {
			t.Fatal(err)
		}
	}
	if built != 2 {
		t.Fatalf("built %d times for two runs", built)
	}
}
