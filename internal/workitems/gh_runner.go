package workitems

import (
	"bytes"
	"context"
	"errors"
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"time"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

const (
	// DefaultGHTimeout bounds a single gh CLI invocation (§10).
	DefaultGHTimeout = 10 * time.Second
	// MaxGHConcurrency caps simultaneous gh subprocesses.
	MaxGHConcurrency = 2

	ghStdoutLimit = 1 << 20
	ghStderrLimit = 16 << 10
	ghWaitDelay   = time.Second
)

// GHCommandResult holds the bounded output and exit status of one gh invocation.
type GHCommandResult struct {
	Stdout   []byte
	Stderr   []byte
	ExitCode int
	Ran      bool
}

// GHRunner executes gh commands without a shell, isolating tests with fake binaries.
type GHRunner interface {
	Available() bool
	Run(ctx context.Context, cwd string, args ...string) (GHCommandResult, error)
}

// ExecGHRunner runs the resolved gh binary directly via os/exec with bounded
// concurrency, timeout, and output buffers.
type ExecGHRunner struct {
	path    string
	env     []string
	timeout time.Duration
	sem     chan struct{}
}

// NewExecGHRunner resolves gh once at host start and configures a runner.
// When binaryOverride is empty, exec.LookPath("gh") resolves PATH; any missing
// or non-absolute binary leaves Available() false without failing host startup.
func NewExecGHRunner(binaryOverride string, env []string, timeout time.Duration) *ExecGHRunner {
	if timeout <= 0 {
		timeout = DefaultGHTimeout
	}
	return &ExecGHRunner{
		path:    resolveGHBinary(binaryOverride),
		env:     slices.Clone(env),
		timeout: timeout,
		sem:     make(chan struct{}, MaxGHConcurrency),
	}
}

func resolveGHBinary(binaryOverride string) string {
	if binaryOverride != "" {
		if !filepath.IsAbs(binaryOverride) {
			return ""
		}
		info, err := os.Stat(binaryOverride)
		if err != nil || info.IsDir() {
			return ""
		}
		return binaryOverride
	}
	resolved, err := exec.LookPath("gh")
	if err != nil || !filepath.IsAbs(resolved) {
		return ""
	}
	return resolved
}

// Available reports whether a usable gh binary path was resolved.
func (r *ExecGHRunner) Available() bool {
	return r != nil && r.path != ""
}

// Run executes gh with argv only (never a shell) in cwd using the scrubbed host env.
func (r *ExecGHRunner) Run(ctx context.Context, cwd string, args ...string) (GHCommandResult, error) {
	if !r.Available() {
		return GHCommandResult{}, errcode.New(errcode.NotFound, "gh binary not found")
	}
	select {
	case r.sem <- struct{}{}:
		defer func() { <-r.sem }()
	case <-ctx.Done():
		return GHCommandResult{}, wrapGHContextErr(ctx.Err())
	}

	if _, hasDeadline := ctx.Deadline(); !hasDeadline {
		var cancel context.CancelFunc
		ctx, cancel = context.WithTimeout(ctx, r.timeout)
		defer cancel()
	}
	runCtx, stop := context.WithCancel(ctx)
	defer stop()

	out := newBoundedWriter(ghStdoutLimit, stop)
	errOut := newBoundedWriter(ghStderrLimit, stop)

	// #nosec G204 -- r.path is resolved once at host start via exec.LookPath/os.Stat and args are validated before calling Run.
	cmd := exec.CommandContext(runCtx, r.path)
	cmd.Args = append(cmd.Args, args...)
	cmd.Dir = cwd
	cmd.Env = r.env
	cmd.Stdout = out
	cmd.Stderr = errOut
	cmd.WaitDelay = ghWaitDelay

	runErr := cmd.Run()
	if ctxErr := ctx.Err(); ctxErr != nil {
		return GHCommandResult{}, wrapGHContextErr(ctxErr)
	}
	if out.overflowed || errOut.overflowed {
		return GHCommandResult{}, nil
	}
	return buildGHResult(out.buf.Bytes(), errOut.buf.Bytes(), runErr), nil
}

func buildGHResult(stdout, stderr []byte, runErr error) GHCommandResult {
	res := GHCommandResult{
		Stdout: slices.Clone(stdout),
		Stderr: slices.Clone(stderr),
		Ran:    runErr == nil,
	}
	var exitErr *exec.ExitError
	if errors.As(runErr, &exitErr) && exitErr.ExitCode() >= 0 {
		res.ExitCode = exitErr.ExitCode()
		res.Ran = true
	}
	return res
}

func wrapGHContextErr(err error) error {
	if errors.Is(err, context.DeadlineExceeded) {
		return errcode.Wrap(errcode.DeadlineExceeded, "gh command timed out", err)
	}
	return errcode.Wrap(errcode.Canceled, "gh command canceled", err)
}

type boundedWriter struct {
	buf        bytes.Buffer
	limit      int
	overflowed bool
	onOverflow func()
}

func newBoundedWriter(limit int, onOverflow func()) *boundedWriter {
	return &boundedWriter{limit: limit, onOverflow: onOverflow}
}

func (w *boundedWriter) Write(p []byte) (int, error) {
	rem := w.limit - w.buf.Len()
	if rem > 0 {
		if len(p) <= rem {
			_, _ = w.buf.Write(p)
			return len(p), nil
		}
		_, _ = w.buf.Write(p[:rem])
	}
	if !w.overflowed {
		w.overflowed = true
		if w.onOverflow != nil {
			w.onOverflow()
		}
	}
	return len(p), nil
}
