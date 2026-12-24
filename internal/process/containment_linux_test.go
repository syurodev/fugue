//go:build linux

package process

import (
	"context"
	"errors"
	"fmt"
	"os"
	"strings"
	"syscall"
	"testing"

	"github.com/google/go-cmp/cmp"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/supervise"
	"github.com/syurodev/fugue/internal/testutil"
)

func TestLinuxRealSystemdScopeOrFallback(t *testing.T) {
	t.Parallel()

	ctx := t.Context()
	exe := fakeVendorExe(t)
	probe := NewSystemdProbe()

	hostEnv := os.Environ()
	xdgRuntimeDir := lookupEnvFromSlice(hostEnv, "XDG_RUNTIME_DIR")
	filteredEnv := FilterEnv(hostEnv, DefaultAllowlist(), nil, nil)
	launcherEnv := withXDGRuntimeDir(filteredEnv, xdgRuntimeDir)
	contained := xdgRuntimeDir != "" && probe.check(ctx, defaultSystemdRun, defaultCgroupRoot, launcherEnv)

	sessionID := fmt.Sprintf("real-systemd-%d", os.Getpid())
	if contained {
		t.Logf("real-systemd test taking contained branch")
		runRealSystemdContainedBranch(ctx, t, exe, filteredEnv, xdgRuntimeDir, sessionID, probe)
		return
	}

	t.Logf("real-systemd test taking uncontained fallback branch (scope_unavailable)")
	runRealSystemdFallbackBranch(ctx, t, exe, filteredEnv, xdgRuntimeDir, sessionID, probe)
}

func lookupEnvFromSlice(env []string, key string) string {
	prefix := key + "="
	for _, entry := range env {
		if val, ok := strings.CutPrefix(entry, prefix); ok {
			return strings.TrimSpace(val)
		}
	}
	return ""
}

func runRealSystemdContainedBranch(
	ctx context.Context,
	t *testing.T,
	exe string,
	filteredEnv []string,
	xdgRuntimeDir string,
	sessionID string,
	probe *SystemdProbe,
) {
	t.Helper()
	clk := testutil.OSClock()
	unitName := scopeUnitPrefix + sessionID + scopeUnitSuffix

	proc, err := Spawn(ctx, &Options{
		Argv:          []string{exe, fakeVendorFlag, fakeVendorModeSetsidGrandchild},
		Clock:         clk,
		Env:           filteredEnv,
		SessionID:     sessionID,
		XDGRuntimeDir: xdgRuntimeDir,
		Probe:         probe,
	})
	if err != nil {
		t.Fatalf("Spawn contained: %v", err)
	}

	grandchild := readPidLine(t, proc.Stdout(), "GRANDCHILD ")
	t.Cleanup(func() {
		if kerr := syscall.Kill(grandchild, syscall.SIGKILL); kerr != nil && !errors.Is(kerr, syscall.ESRCH) {
			t.Errorf("kill grandchild %d: %v", grandchild, kerr)
		}
	})
	waitReady(t, proc.Stdout())
	drainStdout(ctx, proc.Stdout())

	if proc.Identity().ScopeUnit != unitName {
		t.Fatalf("expected ScopeUnit %q, got %q (uncontainedReason=%q)", unitName, proc.Identity().ScopeUnit, proc.uncontainedReason)
	}

	proof, stopErr := proc.Stop(ctx)
	if stopErr != nil {
		t.Fatalf("Stop contained: %v", stopErr)
	}
	wantProof := StopProof{Status: StopProofProved, Reason: ReasonCgroupEmpty}
	if diff := cmp.Diff(wantProof, proof); diff != "" {
		t.Fatalf("StopProof mismatch (-want +got):\n%s", diff)
	}

	if !waitPollCondition(ctx, clk, scopeVerifyTimeout, func() bool {
		matches, findErr := searchScopeDirs(defaultCgroupRoot, defaultProcRoot, unitName)
		return findErr == nil && len(matches) == 0
	}) {
		t.Fatalf("timed out waiting for transient scope %s to be removed", unitName)
	}
	assertReapRemovedScope(ctx, t, proc.Identity(), clk)
	if !waitPollCondition(ctx, clk, scopeVerifyTimeout, func() bool {
		return errors.Is(syscall.Kill(grandchild, 0), syscall.ESRCH)
	}) {
		t.Fatalf("expected setsid grandchild %d to be gone (ESRCH)", grandchild)
	}
}

// assertReapRemovedScope is what a restarted host sees: the recorded identity
// and no scope directory.
func assertReapRemovedScope(ctx context.Context, t *testing.T, id Identity, clk clock.Clock) {
	t.Helper()
	proof, err := Reap(ctx, id, &ReapOptions{Clock: clk})
	if err != nil {
		t.Fatalf("Reap removed scope: %v", err)
	}
	if diff := cmp.Diff(StopProof{Status: StopProofProved, Reason: ReasonScopeRemoved}, proof); diff != "" {
		t.Fatalf("Reap removed scope mismatch (-want +got):\n%s", diff)
	}
}

func runRealSystemdFallbackBranch(
	ctx context.Context,
	t *testing.T,
	exe string,
	filteredEnv []string,
	xdgRuntimeDir string,
	sessionID string,
	probe *SystemdProbe,
) {
	t.Helper()
	clk := clock.NewFake(testEpoch())
	sweeps := driveSweeps(t, probe)
	proc, err := Spawn(ctx, &Options{
		Argv:          []string{exe, fakeVendorFlag, fakeVendorModeSetsidGrandchild},
		Clock:         clk,
		Env:           filteredEnv,
		SessionID:     sessionID,
		XDGRuntimeDir: xdgRuntimeDir,
		Probe:         probe,
	})
	if err != nil {
		t.Fatalf("Spawn fallback: %v", err)
	}
	grandchild := readPidLine(t, proc.Stdout(), "GRANDCHILD ")
	t.Cleanup(func() {
		if kerr := syscall.Kill(grandchild, syscall.SIGKILL); kerr != nil && !errors.Is(kerr, syscall.ESRCH) {
			t.Errorf("kill grandchild %d: %v", grandchild, kerr)
		}
	})
	waitReady(t, proc.Stdout())
	drainStdout(ctx, proc.Stdout())
	if proc.Identity().ScopeUnit != "" {
		t.Fatalf("expected empty ScopeUnit on fallback, got %q", proc.Identity().ScopeUnit)
	}

	advancePending(ctx, t, sweeps, trackerInterval)
	awaitPending(ctx, t, sweeps, 1)
	stopDone := make(chan struct{})
	var proof StopProof
	var stopErr error
	_ = supervise.Go(ctx, "test.real_systemd_fallback_stop", func(ctx context.Context) error {
		proof, stopErr = proc.Stop(ctx)
		close(stopDone)
		return nil
	})
	waitPidGone(ctx, t, grandchild)
	<-proc.exitCh
	<-proc.stderrTask.Done()
	<-proc.stdoutPipe.ended
	driveClockUntil(t, clk, stopDone)
	if stopErr != nil {
		t.Fatalf("Stop fallback: %v", stopErr)
	}
	wantProof := StopProof{Status: StopProofUnknown, Reason: ReasonScopeUnavailable}
	if diff := cmp.Diff(wantProof, proof); diff != "" {
		t.Fatalf("StopProof mismatch (-want +got):\n%s", diff)
	}
	if kerr := syscall.Kill(grandchild, 0); !errors.Is(kerr, syscall.ESRCH) {
		t.Fatalf("expected setsid grandchild %d to be gone (ESRCH), got %v", grandchild, kerr)
	}
}

// driveSweeps puts the sweeps of a probe on a clock of their own. The probe was
// only used for the capability check so far, which starts no sweep.
func driveSweeps(t *testing.T, probe *SystemdProbe) *clock.Fake {
	t.Helper()
	sweeps := clock.NewFake(testEpoch())
	probe.monitor.clock = sweeps
	t.Cleanup(probe.Close)
	return sweeps
}
