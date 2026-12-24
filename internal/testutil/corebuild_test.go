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
