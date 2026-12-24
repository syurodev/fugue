//go:build unix

package process

import (
	"errors"
	"sync/atomic"
	"syscall"
	"testing"
)

// The member the host may not signal is a made-up PID: the replaced signal
// never reaches the kernel.
const unsignalablePID = 4242

func refuseSignals(t *testing.T, v *stubbornVendor) *atomic.Int32 {
	t.Helper()
	var refused atomic.Int32
	v.proc.scope.signal = func(pid int, _ syscall.Signal) error {
		if pid != unsignalablePID {
			t.Errorf("signalled unexpected pid %d", pid)
		}
		refused.Add(1)
		return syscall.EPERM
	}
	return &refused
}

func TestAnUnsignalableMemberDoesNotKeepCgroupKillFromRunning(t *testing.T) {
	t.Parallel()
	v := spawnStubbornVendor(t, "sess-eperm")
	v.list(t, unsignalablePID)
	if err := writeRootFile(v.dir, "cgroup.kill", nil); err != nil {
		t.Fatal(err)
	}
	refused := refuseSignals(t, v)
	proof, err := v.stop(t, true)
	if err != nil || proof.Status != StopProofProved {
		t.Fatalf("Stop: err=%v proof=%+v", err, proof)
	}
	if got, readErr := readRootFile(v.dir, "cgroup.kill"); readErr != nil || string(got) != "1" {
		t.Fatalf("cgroup.kill = %q, %v; want 1", got, readErr)
	}
	if refused.Load() != 2 {
		t.Fatalf("refused signals = %d, want SIGINT and SIGTERM", refused.Load())
	}
}

// Without cgroup.kill the member survives: the scope never reads as empty, so
// nothing is proved and the refusal is reported.
func TestAnUnsignalableSurvivorIsNotProvedGone(t *testing.T) {
	t.Parallel()
	v := spawnStubbornVendor(t, "sess-eperm-stays")
	v.list(t, unsignalablePID)
	refused := refuseSignals(t, v)
	proof, err := v.stop(t, false)
	if !errors.Is(err, syscall.EPERM) || proof.Status != StopProofUnknown || proof.Reason != ReasonKillFailed {
		t.Fatalf("Stop: err=%v proof=%+v", err, proof)
	}
	if refused.Load() != 3 {
		t.Fatalf("refused signals = %d, want SIGINT, SIGTERM and SIGKILL", refused.Load())
	}
}

// A refused SIGKILL is not a failed stop when the tree empties anyway.
func TestARefusedSigkillOnATreeThatEmptiesIsProvedGone(t *testing.T) {
	t.Parallel()
	v := spawnStubbornVendor(t, "sess-eperm-empties")
	v.list(t, unsignalablePID)
	refused := refuseSignals(t, v)
	proof, err := v.stop(t, true)
	if err != nil || proof.Status != StopProofProved {
		t.Fatalf("Stop: err=%v proof=%+v", err, proof)
	}
	if refused.Load() != 3 {
		t.Fatalf("refused signals = %d, want SIGINT, SIGTERM and SIGKILL", refused.Load())
	}
}
