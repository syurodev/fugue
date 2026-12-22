//go:build unix

package process

import (
	"context"
	"errors"
	"syscall"
	"testing"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/testutil"
)

// TestDaemonForkedAfterStartStaysOwned is FUG-588: the sweep used to end with
// the context of the command that spawned the process, so a descendant forked
// later and re-parented before an on-demand scan could act as a local client.
func TestDaemonForkedAfterStartStaysOwned(t *testing.T) {
	t.Parallel()
	clk := clock.NewFake(testEpoch())
	probe := NewSystemdProbe()
	t.Cleanup(probe.Close)
	spawnCtx, commandReturned := context.WithCancel(t.Context())
	proc, err := Spawn(spawnCtx, &Options{
		Argv:           []string{fakeVendorExe(t), fakeVendorFlag, fakeVendorModeLateDaemon},
		Clock:          clk,
		SystemdRunPath: nonexistentSystemdRun,
		Probe:          probe,
	})
	commandReturned()
	if err != nil {
		t.Fatalf("Spawn: %v", err)
	}
	t.Cleanup(func() { killQuietly(t, proc.PID()) })
	waitReady(t, proc.Stdout())
	if err := proc.WriteLine([]byte("fork")); err != nil {
		t.Fatal(err)
	}
	intermediate := readPidLine(t, proc.Stdout(), "INTERMEDIATE ")
	t.Cleanup(func() { killQuietly(t, intermediate) })
	daemon := readPidLine(t, proc.Stdout(), "DAEMON ")
	t.Cleanup(func() { killQuietly(t, daemon) })

	sweepOnce(t, clk)
	killQuietly(t, intermediate)
	if line, err := proc.Stdout().ReadLine(); err != nil || string(line) != "REAPED" {
		t.Fatalf("intermediate not reaped: %q, %v", line, err)
	}
	if owned, err := proc.OwnsPID(daemon); err != nil || !owned {
		t.Fatalf("OwnsPID(re-parented daemon) = %v, %v; want true", owned, err)
	}

	// The leader ends, the daemon does not: the tree is not empty, so the
	// sweeps go on.
	if err := proc.CloseStdin(); err != nil {
		t.Fatal(err)
	}
	drainToEOF(proc.Stdout())
	if err := proc.Wait(); err != nil {
		t.Fatalf("Wait: %v", err)
	}
	sweepOnce(t, clk)
	if empty, err := proc.TreeEmpty(); err != nil || empty {
		t.Fatalf("TreeEmpty with a live daemon = %v, %v; want false", empty, err)
	}

	// The last survivor exits and the next sweep is the last one.
	killQuietly(t, daemon)
	waitPidGone(t.Context(), t, daemon)
	clk.Advance(trackerInterval)
	testutil.Spin(t, "the sweep loop to end", func() bool { return !probeSweeping(probe) })
	if n := clk.Pending(); n != 0 {
		t.Fatalf("%d timers still armed after the tree emptied", n)
	}
}

// sweepOnce runs one periodic sweep to its end.
func sweepOnce(t *testing.T, clk *clock.Fake) {
	t.Helper()
	ctx, cancel := context.WithTimeout(t.Context(), testutil.HangTimeout)
	defer cancel()
	advancePending(ctx, t, clk, trackerInterval)
	awaitPending(ctx, t, clk, 1)
}

func killQuietly(t *testing.T, pid int) {
	t.Helper()
	if err := syscall.Kill(pid, syscall.SIGKILL); err != nil && !errors.Is(err, syscall.ESRCH) {
		t.Errorf("kill %d: %v", pid, err)
	}
}

func probeSweeping(probe *SystemdProbe) bool {
	probe.monitor.mu.Lock()
	defer probe.monitor.mu.Unlock()
	return probe.monitor.task != nil
}
