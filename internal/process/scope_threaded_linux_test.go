//go:build linux

package process

import (
	"errors"
	"fmt"
	"io/fs"
	"os"
	"path/filepath"
	"testing"

	"github.com/syurodev/fugue/internal/testutil"
)

// The kernel's own threaded cgroup, which no fake root can imitate. Without a
// systemd user manager there is no scope to nest one in.
func TestLinuxRealSystemdThreadedChild(t *testing.T) {
	t.Parallel()
	proc := spawnRealScoped(t, "threaded")
	if proc == nil {
		t.Log("no systemd user scope on this machine; nothing to nest a threaded cgroup in")
		return
	}
	addThreadedChild(t, proc.scope.dirPath)
	assertScopeStillAnswers(t, proc)
	proof, err := proc.Stop(t.Context())
	if err != nil || proof.Status != StopProofProved {
		t.Fatalf("Stop: err=%v proof=%+v", err, proof)
	}
}

// spawnRealScoped returns nil where no systemd user scope can be made.
func spawnRealScoped(t *testing.T, name string) *Process {
	t.Helper()
	ctx := t.Context()
	exe := fakeVendorExe(t)
	probe := NewSystemdProbe()
	hostEnv := os.Environ()
	xdgRuntimeDir := lookupEnvFromSlice(hostEnv, "XDG_RUNTIME_DIR")
	env := FilterEnv(hostEnv, DefaultAllowlist(), nil, nil)
	if xdgRuntimeDir == "" || !probe.check(ctx, defaultSystemdRun, defaultCgroupRoot, withXDGRuntimeDir(env, xdgRuntimeDir)) {
		return nil
	}
	proc, err := Spawn(ctx, &Options{
		Argv:          []string{exe, fakeVendorFlag, fakeVendorModeNormal},
		Clock:         testutil.OSClock(),
		Env:           env,
		SessionID:     fmt.Sprintf("%s-%d", name, os.Getpid()),
		XDGRuntimeDir: xdgRuntimeDir,
		Probe:         probe,
	})
	if err != nil {
		t.Fatalf("Spawn: %v", err)
	}
	killOnCleanup(t, proc)
	waitReady(t, proc.Stdout())
	drainStdout(ctx, proc.Stdout())
	if proc.scope == nil {
		t.Fatalf("expected a scope, got %q", proc.uncontainedReason)
	}
	return proc
}

func addThreadedChild(t *testing.T, scopeDir string) {
	t.Helper()
	child := filepath.Join(scopeDir, "threads")
	if err := os.Mkdir(child, 0o700); err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() {
		if err := os.Remove(child); err != nil && !errors.Is(err, fs.ErrNotExist) {
			t.Error(err)
		}
	})
	if err := writeRootFile(child, "cgroup.type", []byte("threaded")); err != nil {
		t.Fatal(err)
	}
}

func assertScopeStillAnswers(t *testing.T, proc *Process) {
	t.Helper()
	if _, err := proc.scope.readProcs(); err != nil {
		t.Errorf("readProcs: %v", err)
	}
	for pid, want := range map[int]bool{proc.PID(): true, os.Getpid(): false} {
		if owns, err := proc.OwnsPID(pid); err != nil || owns != want {
			t.Errorf("OwnsPID(%d) = %v, %v; want %v", pid, owns, err, want)
		}
	}
	if empty, err := proc.TreeEmpty(); err != nil || empty {
		t.Errorf("TreeEmpty = %v, %v; want false", empty, err)
	}
}
