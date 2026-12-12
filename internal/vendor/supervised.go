package vendor

// A one-shot vendor command that runs under the process supervisor: its own
// process group (and, on Linux, a systemd scope), a bounded stdout, a stop
// order on every exit path and no inherited stdin. The status and listing
// commands of the other probes run through exec directly because they cannot
// start a login flow; a command that can (agy's `-p /usage` signed out) must
// not be left to a bare kill of its leader.

import (
	"bytes"
	"context"
	"errors"
	"io"
	"os/exec"
	"time"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/supervise"
	"github.com/syurodev/fugue/internal/process"
)

// supervisedStopLimit bounds the stop order after a command ran out of time:
// the order waits 5 s for SIGINT, 5 s for SIGTERM and a second for the kill.
const supervisedStopLimit = 12 * time.Second

// SupervisedOptions carries one supervised one-shot command. Args are literals
// fixed by the adapter, never client input.
type SupervisedOptions struct {
	// Name is the vendor name used in task names and typed errors.
	Name string
	// Path is the absolute binary path a probe resolved.
	Path string
	Args []string
	// Env is the §8-filtered environment, passed on unchanged.
	Env []string
	// Cwd is the working directory: a neutral directory, never a workspace.
	Cwd string
	// ProcessID names the containment scope (ListingProcessID).
	ProcessID     string
	XDGRuntimeDir string
	// Probe is the host's shared systemd probe; nil builds a private one.
	Probe *process.SystemdProbe
	Clock clock.Clock
	// Timeout applies when the caller's context has no deadline of its own;
	// zero means DefaultProbeTimeout.
	Timeout time.Duration
	// OutputLimit caps the stdout read, line frames included.
	OutputLimit int
}

// supervisedRead is what the stdout reader task collected. Only that task
// writes it, and the caller reads it after the task is done.
type supervisedRead struct {
	out        bytes.Buffer
	overflowed bool
	unreadable bool
}

// RunSupervised runs the command to its end under the caller's context. A
// context that ends first is a typed deadline or cancel error and the whole
// process tree is stopped before the call returns; output past the cap, an
// unreadable stdout or an end by signal leave the result with Ran false.
// Stdout is untrusted data and is neither logged nor kept beyond the result.
func RunSupervised(ctx context.Context, o *SupervisedOptions) (res CommandResult, err error) {
	if o.Path == "" || o.Name == "" || o.OutputLimit <= 0 {
		return CommandResult{}, errcode.New(errcode.InvalidArgument, "the supervised runner needs a vendor name, a binary path and an output limit")
	}
	if _, hasDeadline := ctx.Deadline(); !hasDeadline {
		timeout := o.Timeout
		if timeout <= 0 {
			timeout = DefaultProbeTimeout
		}
		var cancel context.CancelFunc
		ctx, cancel = context.WithTimeout(ctx, timeout)
		defer cancel()
	}
	probe := o.Probe
	if probe == nil {
		probe = process.NewSystemdProbe()
	}
	proc, err := process.Spawn(ctx, &process.Options{
		Argv:             append([]string{o.Path}, o.Args...),
		Cwd:              o.Cwd,
		Env:              o.Env,
		Clock:            o.Clock,
		SessionID:        o.ProcessID,
		XDGRuntimeDir:    o.XDGRuntimeDir,
		Probe:            probe,
		StdoutFrameLimit: o.OutputLimit,
	})
	if err != nil {
		return CommandResult{}, spawnError(o.Name, err)
	}
	read := &supervisedRead{}
	detached := context.WithoutCancel(ctx)
	reader := supervise.Go(detached, o.Name+".supervised-read", func(context.Context) error {
		readSupervisedStdout(proc.Stdout(), o.OutputLimit, read)
		return nil
	})
	var waitErr error
	exited := supervise.Go(detached, o.Name+".supervised-wait", func(context.Context) error {
		waitErr = proc.Wait()
		return nil
	})
	defer func() {
		// Stop settles the pipes and the tree, so both tasks end after it. A
		// tree that could not be stopped is the error, whatever the command said.
		stopCtx, cancel := context.WithTimeout(detached, supervisedStopLimit)
		defer cancel()
		_, stopErr := proc.Stop(stopCtx)
		<-reader.Done()
		<-exited.Done()
		if stopErr != nil {
			res, err = CommandResult{}, errcode.Wrap(errcode.CodeOf(stopErr), "stop the supervised "+o.Name+" command", stopErr)
		}
	}()
	// Nothing is ever sent: a command that waits for input must see EOF.
	if closeErr := proc.CloseStdin(); closeErr != nil {
		return CommandResult{}, errcode.Wrap(errcode.Internal, "close the stdin of the supervised "+o.Name+" command", closeErr)
	}
	return awaitSupervised(ctx, o.Name, reader, exited, read, &waitErr)
}

// awaitSupervised waits for the output to end and then the process, and turns
// what happened into a result or a typed error.
func awaitSupervised(ctx context.Context, name string, reader, exited *supervise.Task, read *supervisedRead, waitErr *error) (CommandResult, error) {
	select {
	case <-reader.Done():
	case <-ctx.Done():
	}
	if err := ctx.Err(); err != nil {
		return CommandResult{}, supervisedContextError(name, err)
	}
	if read.overflowed || read.unreadable {
		return CommandResult{}, nil
	}
	select {
	case <-exited.Done():
	case <-ctx.Done():
		return CommandResult{}, supervisedContextError(name, ctx.Err())
	}
	res := CommandResult{Stdout: read.out.String()}
	var exitErr *exec.ExitError
	switch {
	case *waitErr == nil:
		res.Ran = true
	case errors.As(*waitErr, &exitErr) && exitErr.ExitCode() >= 0:
		res.Ran, res.ExitCode = true, exitErr.ExitCode()
	}
	return res, nil
}

func supervisedContextError(name string, ctxErr error) error {
	if errors.Is(ctxErr, context.DeadlineExceeded) {
		return errcode.Wrap(errcode.DeadlineExceeded, name+" supervised command timed out", ctxErr)
	}
	return errcode.Wrap(errcode.Canceled, name+" supervised command was canceled", ctxErr)
}

// readSupervisedStdout collects whole line frames until the stream ends, a
// frame is too large for the cap or the total would pass it.
func readSupervisedStdout(lines *process.LineReader, limit int, into *supervisedRead) {
	for {
		line, err := lines.ReadLine()
		switch {
		case errors.Is(err, io.EOF):
			return
		case err != nil:
			into.unreadable = true
			return
		case into.out.Len()+len(line)+1 > limit:
			into.overflowed = true
			return
		}
		into.out.Write(line)
		into.out.WriteByte('\n')
	}
}

func spawnError(name string, err error) error {
	switch {
	case errors.Is(err, process.ErrBinaryNotFound):
		return errcode.Wrap(errcode.NotFound, "spawn "+name+" supervised command", err)
	case errors.Is(err, process.ErrNotExecutable):
		return errcode.Wrap(errcode.PermissionDenied, "spawn "+name+" supervised command", err)
	}
	return errcode.Wrap(errcode.Internal, "spawn "+name+" supervised command", err)
}
