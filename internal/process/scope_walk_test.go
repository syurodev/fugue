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

// killOnCleanup ends the vendor a test spawned, however the test ends. Kill
// goes through os.Process, which never signals a reaped and reused PID.
func killOnCleanup(t *testing.T, proc *Process) {
	t.Helper()
	t.Cleanup(func() {
		if err := proc.cmd.Process.Kill(); err != nil && !errors.Is(err, os.ErrProcessDone) {
			t.Error(err)
		}
		testutil.Await(t, proc.exitCh)
	})
}

// stubbornVendor is a contained fake vendor that only SIGKILL ends, in a fake
// scope whose cgroup.procs lists it.
type stubbornVendor struct {
	proc  *Process
	clk   *clock.Fake
	dir   string
	steps chan string
}

func spawnStubbornVendor(t *testing.T, sessionID string) *stubbornVendor {
	t.Helper()
	ctx := t.Context()
	v := &stubbornVendor{clk: clock.NewFake(testEpoch()), steps: make(chan string, 10)}
	exe := fakeVendorExe(t)
	cgRoot, procRoot := setupTempCgroupAndProc(t)
	proc, err := spawnFakeContained(ctx, t, v.clk, procRoot, &Options{
		Argv:           []string{exe, fakeVendorFlag, fakeVendorModeIgnoreSigterm},
		Clock:          v.clk,
		Env:            []string{"FUGUE_TEST_CGROUP_ROOT=" + cgRoot, "FUGUE_TEST_PROC_ROOT=" + procRoot},
		SessionID:      sessionID,
		XDGRuntimeDir:  fakeXDGRuntimeDir,
		CgroupRoot:     cgRoot,
		ProcRoot:       procRoot,
		SystemdRunPath: exe,
		Probe:          NewSystemdProbe(),
		OnEscalation:   func(step string) { v.steps <- step },
	})
	if err != nil {
		t.Fatalf("Spawn: %v", err)
	}
	killOnCleanup(t, proc)
	v.proc = proc
	v.dir = filepath.Join(cgRoot, filepath.FromSlash(fakeUserManagerRel()), "app.slice", "fugue-vendor-"+sessionID+".scope")
	waitReady(t, proc.Stdout())
	drainStdout(ctx, proc.Stdout())
	return v
}

func (v *stubbornVendor) list(t *testing.T, members ...int) {
	t.Helper()
	var data []byte
	for _, pid := range append([]int{v.proc.PID()}, members...) {
		data = append(strconv.AppendInt(data, int64(pid), 10), '\n')
	}
	if err := writeRootFile(v.dir, procsFile, data); err != nil {
		t.Fatal(err)
	}
}

// stop runs Stop up to SIGKILL and returns its result once the leader is dead.
// emptied says the scope reads as empty from then on.
func (v *stubbornVendor) stop(t *testing.T, emptied bool) (StopProof, error) {
	t.Helper()
	done := make(chan struct{})
	var proof StopProof
	var stopErr error
	_ = supervise.Go(t.Context(), "test.stop_stubborn", func(ctx context.Context) error {
		proof, stopErr = v.proc.Stop(ctx)
		close(done)
		return nil
	})
	awaitSigkill(t, v.clk, v.steps, done, func() string {
		return fmt.Sprintf("err=%v proof=%+v", stopErr, proof)
	})
	testutil.Await(t, v.proc.exitCh)
	testutil.Await(t, v.proc.stderrTask.Done())
	testutil.Await(t, v.proc.stdoutPipe.ended)
	if emptied {
		markFakeScopeEmpty(t, v.dir)
	}
	driveClockUntil(t, v.clk, done)
	return proof, stopErr
}

// A tree the host cannot list is still stopped: the escalation goes on to
// SIGKILL.
func TestStopOfATreeOverTheLimitReachesSigkill(t *testing.T) {
	t.Parallel()
	v := spawnStubbornVendor(t, "sess-overfull")
	overfill(t, v.dir)
	v.list(t)
	proof, err := v.stop(t, true)
	if err != nil || proof.Status != StopProofProved {
		t.Fatalf("Stop: err=%v proof=%+v", err, proof)
	}
}
