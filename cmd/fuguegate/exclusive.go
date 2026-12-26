package main

import (
	"context"
	"errors"
	"fmt"
	"io"
	"os"
	"os/exec"
	"os/signal"
	"path/filepath"
	"strconv"
	"strings"
	"syscall"
	"time"

	"github.com/syurodev/fugue/internal/platform/clock"
)

// ErrHeavyLock reports a problem acquiring the machine-wide heavy gate lock.
var ErrHeavyLock = errors.New("heavy gate lock")

// exclusiveCommand is the subcommand name of the heavy gate lock.
const exclusiveCommand = "exclusive"

// taskBinary is the base name of the task runner.
const taskBinary = "task"

const (
	// exitSignaled is the base of the conventional exit code for a process a
	// signal killed.
	exitSignaled = 128
	// exitInterrupted is the shell's exit code for dying on SIGINT, which is
	// what an interrupted wait is.
	exitInterrupted = 130
	// signalWaitDelay bounds how long a child may ignore the forwarded
	// termination signal before Wait returns anyway.
	signalWaitDelay = 10 * time.Second
	// lockRetryInterval is how often the waiting exclusive retries the lock.
	lockRetryInterval = 250 * time.Millisecond
	// heavyLockName is the first slot's lock file inside the lock directory.
	heavyLockName = "heavy.lock"
)

// ExitError carries the exit status of a command that exclusive ran, so the
// process exit code is the child's instead of fuguegate's.
type ExitError struct {
	Code int
	Err  error
}

func (e *ExitError) Error() string {
	if e.Err == nil {
		return "exit status " + strconv.Itoa(e.Code)
	}
	return e.Err.Error()
}

func (e *ExitError) Unwrap() error {
	return e.Err
}

// runExclusive runs a command while holding a slot of the machine-wide heavy
// gate lock, waiting for a holder to die first when none is free. Heavy work
// started in several worktrees stays inside the machine's memory this way
// instead of swapping.
func runExclusive(ctx context.Context, args []string, stdout io.Writer, clk clock.Clock) (err error) {
	fs := newFlags(exclusiveCommand)
	override := fs.String("lockdir", "", "override the directory holding the heavy gate lock")
	slots := fs.Int("slots", 0, "how many heavy commands run at a time; 0 decides by the machine's memory")
	if perr := fs.Parse(args); perr != nil {
		return fmt.Errorf("%w: %w", ErrUsage, perr)
	}
	count, err := slotCount(*slots)
	if err != nil {
		return err
	}
	command := fs.Args()
	if len(command) == 0 {
		return fmt.Errorf("%w: exclusive needs a command after --", ErrUsage)
	}
	if prefix, bad := taskPrefix(command); bad {
		return fmt.Errorf("%w: %q: tasks already take the heavy gate lock; run them directly", ErrUsage, prefix)
	}
	dir := *override
	if dir == "" {
		var derr error
		if dir, derr = heavyLockDir(); derr != nil {
			return derr
		}
	}
	lock, path, err := openHeavyLock(dir, count)
	if err != nil {
		return err
	}
	defer func() {
		if rerr := lock.release(); rerr != nil {
			err = errors.Join(err, fmt.Errorf("%w: release %s: %w", ErrHeavyLock, path, rerr))
		}
	}()

	sigs := make(chan os.Signal, 1)
	signal.Notify(sigs, os.Interrupt, syscall.SIGTERM)
	defer signal.Stop(sigs)

	if err := takeSlot(ctx, lock, path, stdout, clk); err != nil {
		return err
	}
	return runExclusiveCommand(ctx, sigs, command)
}

// takeSlot returns once lock holds a slot, saying once that it waits for one.
func takeSlot(ctx context.Context, lock *heavyLock, path string, stdout io.Writer, clk clock.Clock) error {
	busy, err := lock.try()
	if err != nil {
		return fmt.Errorf("%w: %s: %w", ErrHeavyLock, path, err)
	}
	if !busy {
		return nil
	}
	if err := say(stdout, "waiting for the heavy gate lock at %s", path); err != nil {
		return err
	}
	return waitForFree(ctx, clk, lock.try)
}

// heavyLockDir is the directory holding the machine-wide heavy gate lock file.
func heavyLockDir() (string, error) {
	base, err := os.UserCacheDir()
	if err != nil {
		return "", fmt.Errorf("%w: %w", ErrHeavyLock, err)
	}
	return filepath.Join(base, "fugue"), nil
}

// taskPrefix reports the prefix of a command that runs a task, which
// exclusive must refuse: `task`, a path to it, or `go tool task`. A wrapped
// task would nest the same flock and wait on its own parent forever. Any
// other command, `go test ./...` included, stays allowed.
func taskPrefix(command []string) (string, bool) {
	base := filepath.Base(command[0])
	switch {
	case base == taskBinary:
		return command[0], true
	case base == "go" && len(command) >= 3 && command[1] == "tool" && command[2] == taskBinary:
		return strings.Join(command[:3], " "), true
	default:
		return "", false
	}
}

// waitForFree retries try after every lockRetryInterval on clk until the lock
// frees or ctx ends. The caller announces the wait and made the first try,
// so waiting starts with one interval of sleep.
func waitForFree(ctx context.Context, clk clock.Clock, try func() (bool, error)) error {
	for {
		busy, err := try()
		if err != nil {
			return fmt.Errorf("%w: %w", ErrHeavyLock, err)
		}
		if !busy {
			return nil
		}
		if serr := clock.Sleep(ctx, clk, lockRetryInterval); serr != nil {
			return &ExitError{Code: exitInterrupted, Err: serr}
		}
	}
}

// runExclusiveCommand runs the command in the foreground of this process,
// which the caller already holds the lock for.
func runExclusiveCommand(ctx context.Context, sigs <-chan os.Signal, command []string) error {
	child := newCommand(ctx, "", childStreams{stdin: os.Stdin, stdout: os.Stdout, stderr: os.Stderr}, command[0], command[1:]...)
	child.WaitDelay = signalWaitDelay
	child.Cancel = func() error {
		return child.Process.Signal(pickSignal(sigs))
	}
	return exitStatus(child.Run())
}

// pickSignal returns the termination signal observed so far, or Interrupt
// when none arrived before a child had to be torn down.
func pickSignal(sigs <-chan os.Signal) os.Signal {
	select {
	case got := <-sigs:
		return got
	default:
		return os.Interrupt
	}
}

// exitStatus turns a child's exit into this process's exit: the child's own
// code, 128+signal for a child a signal killed, or a wrapped error for a
// command that never ran.
func exitStatus(err error) error {
	if err == nil {
		return nil
	}
	var exit *exec.ExitError
	if !errors.As(err, &exit) {
		return fmt.Errorf("%w: %w", ErrCommand, err)
	}
	if code := exit.ExitCode(); code >= 0 {
		return &ExitError{Code: code, Err: err}
	}
	if code, ok := signalExitCode(exit); ok {
		return &ExitError{Code: code, Err: err}
	}
	return &ExitError{Code: exitFailed, Err: err}
}
