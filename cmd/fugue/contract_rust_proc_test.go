package main

import (
	"context"
	"crypto/sha256"
	"encoding/hex"
	"fmt"
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"syscall"
	"testing"
	"time"

	"github.com/syurodev/fugue/internal/platform/supervise"
	"github.com/syurodev/fugue/internal/testutil"
)

// The one way the contract tests build the Rust core, make scratch directories
// and run processes: hosts and probes alike.

const (
	contractTimeout = 10 * time.Second
	probeRustHost   = "rust"
	probeGoHost     = "go"
)

// coreBinary is a binary of the once-per-run build of the Rust core: a path
// under its output directory, such as "fugue-hostd" or "examples/rpc_probe".
func coreBinary(t *testing.T, path ...string) string {
	t.Helper()
	dir := testutil.BuildCoreWorkspace(t, filepath.Join("..", "..", "core"))
	return filepath.Join(append([]string{dir}, path...)...)
}

// proc is a spawned process. It is waited for once, and killed and reaped when
// its test ends, however it ends.
type proc struct {
	cmd    *exec.Cmd
	exited chan struct{}
	// err is the result of Wait, set before exited closes.
	err    error
	stderr testutil.SyncBuffer
}

// procCommand is a command for startProc. The context of the test does not end
// it: the cleanup of startProc does, and a test may stop it by signal first.
func procCommand(t *testing.T, path string, args ...string) *exec.Cmd {
	t.Helper()
	cmd := exec.CommandContext(context.WithoutCancel(t.Context()), path)
	cmd.Args = append(cmd.Args, args...)
	return cmd
}

func startProc(t *testing.T, cmd *exec.Cmd) *proc {
	t.Helper()
	p := &proc{cmd: cmd, exited: make(chan struct{})}
	if cmd.Stderr == nil {
		cmd.Stderr = &p.stderr
	}
	// A grandchild holding a pipe cannot keep Wait from returning.
	cmd.WaitDelay = contractTimeout
	if err := cmd.Start(); err != nil {
		t.Fatalf("start %s: %v", filepath.Base(cmd.Path), err)
	}
	supervise.Go(context.WithoutCancel(t.Context()), "test.contract-proc-wait", func(context.Context) error {
		p.err = cmd.Wait()
		close(p.exited)
		return nil
	})
	t.Cleanup(func() {
		if !p.running() {
			return
		}
		if err := cmd.Process.Kill(); err != nil {
			t.Logf("kill %s: %v", filepath.Base(cmd.Path), err)
		}
		testutil.Await(t, p.exited)
	})
	return p
}

func (p *proc) running() bool {
	select {
	case <-p.exited:
		return false
	default:
		return true
	}
}

// wait returns the result of the process once it has exited.
func (p *proc) wait(t *testing.T) error {
	t.Helper()
	testutil.Await(t, p.exited)
	return p.err
}

// pipeStdout gives cmd a stdout the test reads at its own pace: unlike
// StdoutPipe, Wait does not close it, so the process can be waited for at once.
func pipeStdout(t *testing.T, cmd *exec.Cmd) (read *os.File, started func()) {
	t.Helper()
	read, write, err := os.Pipe()
	if err != nil {
		t.Fatalf("pipe: %v", err)
	}
	cmd.Stdout = write
	t.Cleanup(func() { contractCloseQuietly(read) })
	return read, func() { contractCloseQuietly(write) }
}

func contractCloseQuietly(c io.Closer) {
	if c == nil {
		return
	}
	if err := c.Close(); err != nil {
		return
	}
}

// shortTempDir is a private scratch directory whose socket paths fit sun_path.
// Its name comes from the test and the prefix, and it goes with the test.
func shortTempDir(t *testing.T, prefix string) string {
	t.Helper()
	sum := sha256.Sum256([]byte(t.Name()))
	dir := filepath.Join("/tmp", fmt.Sprintf("%s-%d-%s", prefix, os.Getpid(), hex.EncodeToString(sum[:4])))
	if err := os.RemoveAll(dir); err != nil {
		t.Fatalf("reset %s: %v", dir, err)
	}
	if err := syscall.Mkdir(dir, 0o700); err != nil {
		t.Fatalf("Mkdir %s: %v", dir, err)
	}
	t.Cleanup(func() {
		if rmErr := os.RemoveAll(dir); rmErr != nil {
			t.Logf("cleanup %s: %v", dir, rmErr)
		}
	})
	return dir
}
