package testutil

import (
	"path/filepath"
	"slices"
	"testing"
)

func TestCoreBuildNamesItsTargetDirectory(t *testing.T) {
	t.Parallel()
	cmd, bin := coreBuild(t.Context(), "/core", "fugue-hostd")
	at := slices.Index(cmd.Args, "--target-dir")
	if at < 0 || at+1 >= len(cmd.Args) || bin != filepath.Join(cmd.Args[at+1], "debug", "fugue-hostd") {
		t.Fatalf("command %v does not build %s", cmd.Args, bin)
	}
}

func TestCoreExampleBuildNamesItsProfileDirectory(t *testing.T) {
	t.Parallel()
	for profile, release := range map[string]bool{"debug": false, "release": true} {
		cmd, bin := coreExampleBuild(t.Context(), "/core", "fugue-rpc", "rpc_probe", release)
		at := slices.Index(cmd.Args, "--target-dir")
		if at < 0 || at+1 >= len(cmd.Args) || bin != filepath.Join(cmd.Args[at+1], profile, "examples", "rpc_probe") {
			t.Fatalf("command %v does not build %s", cmd.Args, bin)
		}
		if slices.Contains(cmd.Args, "--release") != release {
			t.Fatalf("command %v, want release %t", cmd.Args, release)
		}
	}
}
