package vendor_test

// The supervised one-shot runner (FUG-128) over fake CLIs written with
// testutil.WriteExecutable: the stdout is bounded, stdin is closed, and a
// context that ends first stops the whole process tree before the call returns.

import (
	"context"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"syscall"
	"testing"
	"time"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/supervise"
	"github.com/syurodev/fugue/internal/testutil"
	"github.com/syurodev/fugue/internal/vendor"
)

const supervisedLimit = 1024

// waitForStdin makes a fake wait for the end of its input before it does
// anything: the runner closes stdin only after the spawn has read the process
// identity, so a fake that exits at once cannot race that read.
const waitForStdin = "cat >/dev/null\n"

func runFake(ctx context.Context, t *testing.T, script string, mutate func(*vendor.SupervisedOptions)) (vendor.CommandResult, error) {
	t.Helper()
	opts := &vendor.SupervisedOptions{
		Name: fakeVendor, Path: writeLoginCLI(t, waitForStdin+script), Env: []string{"HOME=/home/REDACTED", "TERM=dumb"},
		Cwd: t.TempDir(), ProcessID: "listing-test", OutputLimit: supervisedLimit,
	}
	if mutate != nil {
		mutate(opts)
	}
	res, err := vendor.RunSupervised(ctx, opts)
	if err != nil {
		return res, fmt.Errorf("run the fake: %w", err)
	}
	return res, nil
}

func TestRunSupervisedReturnsTheStdoutAndTheExitCode(t *testing.T) {
	t.Parallel()
	res, err := runFake(t.Context(), t, "printf '%s\\n' '{\"a\":1}'\necho second\nexit 2\n", nil)
	if err != nil {
		t.Fatal(err)
	}
	if !res.Ran || res.ExitCode != 2 || res.Stdout != "{\"a\":1}\nsecond\n" {
		t.Fatalf("result = %+v, want exit 2 with both lines", res)
	}
}

func TestRunSupervisedClosesStdinSoACommandThatReadsItEnds(t *testing.T) {
	t.Parallel()
	res, err := runFake(t.Context(), t, "echo done\n", nil)
	if err != nil || !res.Ran || res.ExitCode != 0 || res.Stdout != "done\n" {
		t.Fatalf("result = %+v, err = %v, want a command that saw end of input", res, err)
	}
}

func TestRunSupervisedPassesTheEnvironmentAndTheDirectoryOnly(t *testing.T) {
	t.Parallel()
	dir := t.TempDir()
	res, err := runFake(t.Context(), t, "pwd\n/usr/bin/env\n", func(o *vendor.SupervisedOptions) { o.Cwd = dir; o.OutputLimit = 8 << 10 })
	if err != nil {
		t.Fatal(err)
	}
	wantDir, err := filepath.EvalSymlinks(dir)
	if err != nil {
		t.Fatal(err)
	}
	if !strings.HasPrefix(res.Stdout, wantDir+"\n") || !strings.Contains(res.Stdout, "HOME=/home/REDACTED\n") || strings.Contains(res.Stdout, "FUGUE") {
		t.Fatalf("stdout = %q, want the neutral directory and the given environment only", res.Stdout)
	}
}

func TestRunSupervisedOutputPastTheCapIsNotAResult(t *testing.T) {
	t.Parallel()
	for name, script := range map[string]string{
		"many lines": "yes aaaaaaaaaaaaaaaaaaaaaaaaaaaaaa | head -n 100000\n",
		"one line":   "head -c 5000 /dev/zero | tr '\\0' a\n",
	} {
		t.Run(name, func(t *testing.T) {
			t.Parallel()
			res, err := runFake(t.Context(), t, script, nil)
			if err != nil || res.Ran || res.Stdout != "" {
				t.Fatalf("result = %+v, err = %v, want no result and no error", res, err)
			}
		})
	}
}

func TestRunSupervisedACommandEndedBySignalHasNoExitCode(t *testing.T) {
	t.Parallel()
	res, err := runFake(t.Context(), t, "kill -9 $$\n", nil)
	if err != nil || res.Ran {
		t.Fatalf("result = %+v, err = %v, want Ran false", res, err)
	}
}

func TestRunSupervisedTimeoutIsTypedAndTheDefaultTimeoutApplies(t *testing.T) {
	t.Parallel()
	_, err := runFake(t.Context(), t, "exec /bin/sleep 300\n", func(o *vendor.SupervisedOptions) { o.Timeout = 200 * time.Millisecond })
	if errcode.CodeOf(err) != errcode.DeadlineExceeded {
		t.Fatalf("error = %v, want a typed timeout from the option's limit", err)
	}
	deadline, cancel := context.WithTimeout(t.Context(), 200*time.Millisecond)
	defer cancel()
	if _, err := runFake(deadline, t, "exec /bin/sleep 300\n", nil); errcode.CodeOf(err) != errcode.DeadlineExceeded {
		t.Fatalf("error = %v, want a typed timeout from the caller's deadline", err)
	}
}

func TestRunSupervisedCancelStopsTheWholeProcessTree(t *testing.T) {
	t.Parallel()
	pidFile := filepath.Join(t.TempDir(), "child.pid")
	ctx, cancel := context.WithCancel(t.Context())
	defer cancel()
	// The stop order waits on its injected clock between signals.
	clk := clock.NewFake(time.Date(2026, 12, 12, 0, 0, 0, 0, time.UTC))
	run := supervise.Go(t.Context(), "test.run-supervised", func(context.Context) error {
		_, err := runFake(ctx, t, "/bin/sleep 300 &\necho $! > '"+pidFile+"'\nexec /bin/sleep 300\n", func(o *vendor.SupervisedOptions) { o.Clock = clk })
		return err
	})
	var childPID int
	testutil.Poll(t, "the command to record its child", func() bool {
		raw, err := os.ReadFile(filepath.Clean(pidFile))
		if err != nil {
			return false
		}
		childPID, err = strconv.Atoi(strings.TrimSpace(string(raw)))
		return err == nil && childPID > 0
	})
	cancel()
	advanceUntil(t, clk, "the stop order to end the process tree", func() bool {
		select {
		case <-run.Done():
			return true
		default:
			return false
		}
	})
	if err := run.Wait(); errcode.CodeOf(err) != errcode.Canceled {
		t.Fatalf("error = %v, want a typed cancel", err)
	}
	// The returned call already stopped the tree; the reparented child may
	// still be a zombie until init reaps it.
	testutil.Poll(t, "the child of the stopped command to be gone", func() bool {
		return errors.Is(syscall.Kill(childPID, 0), syscall.ESRCH) || isZombie(childPID)
	})
}

func TestRunSupervisedRefusesAnIncompleteCommandAndTypesSpawnFailures(t *testing.T) {
	t.Parallel()
	for name, opts := range map[string]*vendor.SupervisedOptions{
		"no name":  {Path: "/bin/true", OutputLimit: 1},
		"no path":  {Name: fakeVendor, OutputLimit: 1},
		"no limit": {Name: fakeVendor, Path: "/bin/true"},
	} {
		if _, err := vendor.RunSupervised(t.Context(), opts); errcode.CodeOf(err) != errcode.InvalidArgument {
			t.Errorf("%s: error = %v, want invalid argument", name, err)
		}
	}
	missing := &vendor.SupervisedOptions{Name: fakeVendor, Path: filepath.Join(t.TempDir(), "missing"), OutputLimit: 1}
	if _, err := vendor.RunSupervised(t.Context(), missing); errcode.CodeOf(err) != errcode.NotFound {
		t.Errorf("missing binary: error = %v, want not found", err)
	}
	plain := filepath.Join(t.TempDir(), "plain")
	if err := os.WriteFile(plain, []byte("x"), 0o600); err != nil {
		t.Fatal(err)
	}
	notExec := &vendor.SupervisedOptions{Name: fakeVendor, Path: plain, OutputLimit: 1}
	if _, err := vendor.RunSupervised(t.Context(), notExec); errcode.CodeOf(err) != errcode.PermissionDenied {
		t.Errorf("non-executable: error = %v, want permission denied", err)
	}
}

// isZombie reads the state letter of /proc/<pid>/stat: Z is a process that
// ended and waits for its parent to reap it.
func isZombie(pid int) bool {
	raw, err := os.ReadFile("/proc/" + strconv.Itoa(pid) + "/stat")
	if err != nil {
		return true
	}
	_, after, found := strings.Cut(string(raw), ") ")
	return found && strings.HasPrefix(after, "Z")
}
