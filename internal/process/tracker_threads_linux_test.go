//go:build linux

package process

import (
	"bytes"
	"context"
	"fmt"
	"os"
	"os/exec"
	"runtime"
	"slices"
	"strconv"
	"syscall"
	"testing"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/supervise"
	"github.com/syurodev/fugue/internal/testutil"
)

const (
	fakeVendorModeThreadLeader = "thread-exit-leader"
	fakeVendorModeThreadExit   = "thread-exit"
)

// Initializers run on the process's main thread. The thread-exit mode has to
// stay on it, because it is the thread that mode ends.
var _ = keepMainThread()

func keepMainThread() bool {
	if !slices.Contains(os.Args, fakeVendorModeThreadExit) {
		return false
	}
	runtime.LockOSThread()
	return true
}

func platformModes() map[string]func() {
	return map[string]func(){
		fakeVendorModeThreadLeader: runThreadExitLeader,
		fakeVendorModeThreadExit:   runThreadExit,
	}
}

// runThreadExitLeader starts a child in its own session, so only its parent
// link ties it to the tree.
func runThreadExitLeader() {
	exe, err := os.Executable()
	if err != nil {
		os.Exit(1)
	}
	child := &exec.Cmd{
		Path:        exe,
		Args:        []string{exe, fakeVendorFlag, fakeVendorModeThreadExit},
		Stdout:      os.Stdout,
		SysProcAttr: &syscall.SysProcAttr{Setsid: true},
	}
	if child.Start() != nil {
		os.Exit(1)
	}
	writeQuietly(os.Stdout, fmt.Sprintf("CHILD %d\n", child.Process.Pid))
	blockForever()
}

// runThreadExit ends its main thread and then, from another thread, starts a
// grandchild.
func runThreadExit() {
	// The exe link of a process is gone with its main thread.
	exe, err := os.Executable()
	if err != nil {
		os.Exit(1)
	}
	supervise.Go(context.Background(), "test.thread_exit_fork", func(ctx context.Context) error {
		err := testutil.WaitFor(ctx, "the main thread to exit", func() bool {
			data, err := os.ReadFile("/proc/self/stat")
			return err == nil && bytes.Contains(data, []byte(") Z "))
		})
		if err != nil {
			os.Exit(1)
		}
		grandchild := &exec.Cmd{
			Path:        exe,
			Args:        []string{exe, fakeVendorFlag, fakeVendorModeHoldPipes},
			SysProcAttr: &syscall.SysProcAttr{Setsid: true},
		}
		if grandchild.Start() != nil {
			os.Exit(1)
		}
		writeQuietly(os.Stdout, fmt.Sprintf("GRANDCHILD %d\n", grandchild.Process.Pid))
		blockForever()
		return nil
	})
	// SYS_exit ends the calling thread only. Syscall, not RawSyscall: the
	// runtime must know it can hand this thread's work to another.
	_, _, errno := syscall.Syscall(syscall.SYS_EXIT, 0, 0, 0)
	os.Exit(int(errno))
}

func TestDescendantsOfAProcessWithoutItsMainThreadStayOwned(t *testing.T) {
	t.Parallel()
	probe := NewSystemdProbe()
	t.Cleanup(probe.Close)
	proc, err := Spawn(t.Context(), &Options{
		Argv:           []string{fakeVendorExe(t), fakeVendorFlag, fakeVendorModeThreadLeader},
		Clock:          clock.NewFake(testEpoch()),
		SystemdRunPath: nonexistentSystemdRun,
		Probe:          probe,
	})
	if err != nil {
		t.Fatalf("Spawn: %v", err)
	}
	t.Cleanup(func() {
		killQuietly(t, proc.PID())
		drainToEOF(proc.Stdout())
		<-proc.exitCh
	})
	child := readPidLine(t, proc.Stdout(), "CHILD ")
	t.Cleanup(func() { killQuietly(t, child) })
	grandchild := readPidLine(t, proc.Stdout(), "GRANDCHILD ")
	t.Cleanup(func() { killQuietly(t, grandchild) })

	stat, err := os.ReadFile("/proc/" + strconv.Itoa(child) + "/stat")
	if err != nil || !bytes.Contains(stat, []byte(") Z ")) {
		t.Fatalf("the child's main thread has not exited: %q, %v", stat, err)
	}
	for _, pid := range []int{child, grandchild} {
		if owned, err := proc.OwnsPID(pid); err != nil || !owned {
			t.Errorf("OwnsPID(%d) = %v, %v; want true", pid, owned, err)
		}
	}
}
