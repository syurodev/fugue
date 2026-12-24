//go:build unix

package process

import (
	"context"
	"errors"
	"fmt"
	"io/fs"
	"os"
	"path/filepath"
	"slices"
	"strconv"
	"syscall"
	"testing"
	"testing/fstest"
	"time"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/supervise"
	"github.com/syurodev/fugue/internal/testutil"
)

const (
	procsFile = "cgroup.procs"
	opRead    = "read"
)

type threadedTree struct {
	fstest.MapFS
	threaded string
}

func (v threadedTree) ReadFile(name string) ([]byte, error) {
	if name == v.threaded {
		return nil, &fs.PathError{Op: opRead, Path: name, Err: syscall.EOPNOTSUPP}
	}
	data, err := v.MapFS.ReadFile(name)
	if err != nil {
		return nil, &fs.PathError{Op: opRead, Path: name, Err: err}
	}
	return data, nil
}

func TestAThreadedChildDoesNotFailTheListing(t *testing.T) {
	t.Parallel()
	tree := fstest.MapFS{
		procsFile:              {Data: []byte("4242\n")},
		"threads/cgroup.procs": {},
		"z.slice/cgroup.procs": {Data: []byte("4243\n")},
	}
	pids, err := walkCgroupProcs(threadedTree{MapFS: tree, threaded: "threads/cgroup.procs"})
	if err != nil || !slices.Equal(pids, []int{4242, 4243}) {
		t.Fatalf("listing with a threaded child = %v, %v", pids, err)
	}
	// The scope itself has no cgroup above it in the walk to list its members.
	if _, err = walkCgroupProcs(threadedTree{MapFS: tree, threaded: procsFile}); !errors.Is(err, syscall.EOPNOTSUPP) {
		t.Fatalf("listing of a threaded scope = %v, want the read error", err)
	}
}

func overfill(t *testing.T, dir string) {
	t.Helper()
	for i := range maxScopeCgroups + 1 {
		if err := os.MkdirAll(filepath.Join(dir, "c"+strconv.Itoa(i)), 0o700); err != nil {
			t.Fatal(err)
		}
	}
}

func TestPeerCheckOfATreeOverTheLimit(t *testing.T) {
	t.Parallel()
	dir, procRoot := t.TempDir(), t.TempDir()
	overfill(t, dir)
	if err := writeRootFile(dir, "cgroup.events", []byte("populated 1\n")); err != nil {
		t.Fatal(err)
	}
	writeProcCgroup(t, procRoot, 4242, vanishedUnit+"/c7")
	writeProcCgroup(t, procRoot, 4243, "session.slice/client.scope")
	proc := &Process{scope: &cgroupScope{unitName: vanishedUnit, dirPath: dir, procRoot: procRoot, rel: vanishedUnit}}
	for pid, want := range map[int]bool{4242: true, 4243: false} {
		if owns, err := proc.OwnsPID(pid); err != nil || owns != want {
			t.Errorf("OwnsPID(%d) = %v, %v; want %v", pid, owns, err, want)
		}
	}
	if empty, err := proc.TreeEmpty(); err != nil || empty {
		t.Fatalf("TreeEmpty = %v, %v; want false", empty, err)
	}
	if _, err := proc.scope.readProcs(); !errors.Is(err, ErrIdentityMismatch) {
		t.Fatalf("readProcs over the limit = %v, want an error", err)
	}
}

func awaitSigkill(t *testing.T, clk *clock.Fake, steps <-chan string, done <-chan struct{}, outcome func() string) {
	t.Helper()
	gaveUp := false
	testutil.Spin(t, "Stop to reach SIGKILL", func() bool {
		select {
		case step := <-steps:
			return step == escalationSigkill
		case <-done:
			gaveUp = true
			return true
		default:
			clk.Advance(100 * time.Millisecond)
			return false
		}
	})
	if gaveUp {
		t.Fatalf("Stop returned before SIGKILL: %s", outcome())
	}
}

// A tree the host cannot list is still stopped: the escalation goes on to
// SIGKILL.
func TestStopOfATreeOverTheLimitReachesSigkill(t *testing.T) {
	t.Parallel()
	ctx := t.Context()
	clk := clock.NewFake(testEpoch())
	exe := fakeVendorExe(t)
	cgRoot, procRoot := setupTempCgroupAndProc(t)
	stepCh := make(chan string, 10)
	proc, err := spawnFakeContained(ctx, t, clk, procRoot, &Options{
		Argv:           []string{exe, fakeVendorFlag, fakeVendorModeIgnoreSigterm},
		Clock:          clk,
		Env:            []string{"FUGUE_TEST_CGROUP_ROOT=" + cgRoot, "FUGUE_TEST_PROC_ROOT=" + procRoot},
		SessionID:      "sess-overfull",
		XDGRuntimeDir:  fakeXDGRuntimeDir,
		CgroupRoot:     cgRoot,
		ProcRoot:       procRoot,
		SystemdRunPath: exe,
		Probe:          NewSystemdProbe(),
		OnEscalation:   func(step string) { stepCh <- step },
	})
	if err != nil {
		t.Fatalf("Spawn: %v", err)
	}
	waitReady(t, proc.Stdout())
	drainStdout(ctx, proc.Stdout())
	unitDir := filepath.Join(cgRoot, filepath.FromSlash(fakeUserManagerRel()), "app.slice", "fugue-vendor-sess-overfull.scope")
	overfill(t, unitDir)
	if err := writeRootFile(unitDir, procsFile, []byte(strconv.Itoa(proc.PID())+"\n")); err != nil {
		t.Fatal(err)
	}

	// A Stop that gave up must fail this test, not leave the leader running.
	t.Cleanup(func() {
		if err := syscall.Kill(proc.PID(), syscall.SIGKILL); err != nil && !errors.Is(err, syscall.ESRCH) {
			t.Error(err)
		}
		<-proc.exitCh
	})
	done := make(chan struct{})
	var proof StopProof
	var stopErr error
	_ = supervise.Go(ctx, "test.stop_overfull", func(ctx context.Context) error {
		proof, stopErr = proc.Stop(ctx)
		close(done)
		return nil
	})
	awaitSigkill(t, clk, stepCh, done, func() string {
		return fmt.Sprintf("err=%v proof=%+v", stopErr, proof)
	})
	<-proc.exitCh
	<-proc.stderrTask.Done()
	<-proc.stdoutPipe.ended
	markFakeScopeEmpty(t, unitDir)
	driveClockUntil(t, clk, done)
	if stopErr != nil || proof.Status != StopProofProved {
		t.Fatalf("Stop: err=%v proof=%+v", stopErr, proof)
	}
}
