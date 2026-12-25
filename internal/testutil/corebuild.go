package testutil

import (
	"context"
	"os"
	"os/exec"
	"path/filepath"
)

// coreBuild is the cargo command that builds pkg of the Rust core and the path
// of the binary it leaves. The target directory is passed explicitly, so a
// CARGO_TARGET_DIR in the environment cannot put the binary somewhere else.
func coreBuild(ctx context.Context, coreDir, pkg string) (cmd *exec.Cmd, bin string) {
	target := filepath.Join(coreDir, "target")
	cmd = exec.CommandContext(ctx, "cargo")
	cmd.Args = append(cmd.Args, "build", "--locked", "-p", pkg, "--target-dir", target)
	cmd.Dir = coreDir
	return cmd, filepath.Join(target, "debug", pkg)
}

// BuildCore builds the binary of the Rust core package pkg and returns its
// absolute path. env adds build variables, such as the version.
func BuildCore(t tb, coreDir, pkg string, env ...string) string {
	t.Helper()
	dir, err := filepath.Abs(coreDir)
	if err != nil {
		t.Fatalf("core directory %s: %v", coreDir, err)
	}
	cmd, bin := coreBuild(t.Context(), dir, pkg)
	cmd.Env = append(os.Environ(), env...)
	if out, err := cmd.CombinedOutput(); err != nil {
		t.Fatalf("cargo build %s: %v\n%s", pkg, err, out)
	}
	return bin
}
