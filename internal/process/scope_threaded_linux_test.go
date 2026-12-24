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
	ctx := t.Context()
	exe := fakeVendorExe(t)
	probe := NewSystemdProbe()
	hostEnv := os.Environ()
	xdgRuntimeDir := lookupEnvFromSlice(hostEnv, "XDG_RUNTIME_DIR")
	env := FilterEnv(hostEnv, DefaultAllowlist(), nil, nil)
	if xdgRuntimeDir == "" || !probe.check(ctx, defaultSystemdRun, defaultCgroupRoot, withXDGRuntimeDir(env, xdgRuntimeDir)) {
		t.Log("no systemd user scope on this machine; nothing to nest a threaded cgroup in")
		return
	}
	clk := testutil.OSClock()
	proc, err := Spawn(ctx, &Options{
		Argv:          []string{exe, fakeVendorFlag, fakeVendorModeNormal},
		Clock:         clk,
		Env:           env,
		SessionID:     fmt.Sprintf("threaded-%d", os.Getpid()),
		XDGRuntimeDir: xdgRuntimeDir,
		Probe:         probe,
	})
	if err != nil {
		t.Fatalf("Spawn: %v", err)
	}
	waitReady(t, proc.Stdout())
	drainStdout(ctx, proc.Stdout())
	if proc.scope == nil {
		t.Fatalf("expected a scope, got %q", proc.uncontainedReason)
	}
	child := filepath.Join(proc.scope.dirPath, "threads")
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

	if _, err := proc.scope.readProcs(); err != nil {
		t.Errorf("readProcs: %v", err)
	}
	if owns, err := proc.OwnsPID(proc.PID()); err != nil || !owns {
		t.Errorf("OwnsPID(leader) = %v, %v", owns, err)
	}
	if owns, err := proc.OwnsPID(os.Getpid()); err != nil || owns {
		t.Errorf("OwnsPID(the test process) = %v, %v; want false", owns, err)
	}
	if empty, err := proc.TreeEmpty(); err != nil || empty {
		t.Errorf("TreeEmpty = %v, %v; want false", empty, err)
	}
	proof, err := proc.Stop(ctx)
	if err != nil || proof.Status != StopProofProved {
		t.Fatalf("Stop: err=%v proof=%+v", err, proof)
	}
}
