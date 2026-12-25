//go:build unix

package testutil

import (
	"context"
	"errors"
	"fmt"
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"syscall"
)

// coreWorkspaceBuild is the cargo command that builds what the tests drive of
// the Rust core, fugue-hostd and every example, and the directory the binaries
// land in. It selects the whole workspace so that it resolves the features
// `cargo test --workspace` resolved and rebuilds nothing after it, and no other
// binary, so that a bridge built with a version of its own is left alone.
func coreWorkspaceBuild(ctx context.Context, coreDir string) (cmd *exec.Cmd, binDir string) {
	target := filepath.Join(coreDir, "target")
	cmd = exec.CommandContext(ctx, "cargo")
	cmd.Args = append(cmd.Args, "build", "--locked", "--workspace", "--bin", "fugue-hostd", "--examples", "--target-dir", target)
	cmd.Dir = coreDir
	return cmd, filepath.Join(target, "debug")
}

// BuildCoreWorkspace builds fugue-hostd and the examples of the Rust core once
// per test run, however many tests ask, and returns the absolute directory of
// the binaries: fugue-hostd in it and the examples under examples/.
func BuildCoreWorkspace(t tb, coreDir string) string {
	t.Helper()
	dir, err := filepath.Abs(coreDir)
	if err != nil {
		t.Fatalf("core directory %s: %v", coreDir, err)
	}
	cmd, binDir := coreWorkspaceBuild(t.Context(), dir)
	// The path of a go test binary lies in the build directory of its run.
	run := fmt.Sprintf("%s %d", os.Args[0], os.Getpid())
	stamp := filepath.Join(dir, "target", "fugue-test-build")
	if err := buildOnce(stamp, run, func() error {
		if out, buildErr := cmd.CombinedOutput(); buildErr != nil {
			return fmt.Errorf("cargo build: %w\n%s", buildErr, out)
		}
		return nil
	}); err != nil {
		t.Fatalf("build the Rust core: %v", err)
	}
	return binDir
}

// buildOnce runs build unless the stamp file already names run. The file is
// locked meanwhile, so tests that ask together wait for one build, and a
// failed build leaves no name behind.
func buildOnce(stamp, run string, build func() error) (err error) {
	if err = os.MkdirAll(filepath.Dir(stamp), 0o750); err != nil {
		return fmt.Errorf("create the stamp directory: %w", err)
	}
	f, err := os.OpenFile(filepath.Clean(stamp), os.O_RDWR|os.O_CREATE, 0o600)
	if err != nil {
		return fmt.Errorf("open the build stamp: %w", err)
	}
	// Closing the file releases the lock.
	defer func() { err = errors.Join(err, f.Close()) }()
	if err = lockFile(f); err != nil {
		return err
	}
	done, err := io.ReadAll(f)
	if err != nil {
		return fmt.Errorf("read the build stamp: %w", err)
	}
	if string(done) == run {
		return nil
	}
	if err = build(); err != nil {
		return err
	}
	return writeStamp(f, run)
}

func lockFile(f *os.File) error {
	if err := syscall.Flock(int(f.Fd()), syscall.LOCK_EX); err != nil {
		return fmt.Errorf("lock the build stamp: %w", err)
	}
	return nil
}

func writeStamp(f *os.File, run string) error {
	if err := f.Truncate(0); err != nil {
		return fmt.Errorf("reset the build stamp: %w", err)
	}
	if _, err := f.WriteAt([]byte(run), 0); err != nil {
		return fmt.Errorf("write the build stamp: %w", err)
	}
	return nil
}
