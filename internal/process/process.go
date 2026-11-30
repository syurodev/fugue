//go:build unix

package process

import (
	"bytes"
	"context"
	"errors"
	"fmt"
	"io"
	"log/slog"
	"os"
	"os/exec"
	"sync"
	"sync/atomic"
	"syscall"
	"time"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/supervise"
)

// Process wraps an OS vendor CLI process running in its own process group.
type Process struct {
	cmd          *exec.Cmd
	clock        clock.Clock
	sessionID    string
	logger       *slog.Logger
	tap          FrameTap
	startedAt    time.Time
	interrupt    func(context.Context) error
	onEscalation func(string)

	stdin       io.WriteCloser
	stdinClosed atomic.Bool
	stdinMu     sync.Mutex
	stdoutPipe  *outputPipe
	stdoutR     *LineReader
	stderrR     *os.File
	stderrPipe  *outputPipe
	stderrLineR *LineReader
	stderrRing  *RingBuffer
	stderrBytes atomic.Int64

	stderrTask *supervise.Task
	waitTask   *supervise.Task

	scope             *cgroupScope
	tracker           *descendantTracker
	identity          Identity
	uncontainedReason string

	exitCh  chan struct{}
	waitErr error

	mu sync.Mutex
}

// Spawn starts a new process session in its own process group with explicit argv, cwd, and env.
func Spawn(ctx context.Context, opts *Options) (*Process, error) {
	if opts == nil || len(opts.Argv) == 0 {
		return nil, errcode.New(errcode.InvalidArgument, "process spawn requires at least one argv element")
	}

	clk := opts.Clock
	if clk == nil {
		clk = clock.Real{}
	}

	userArgv0 := opts.Argv[0]
	effectiveOpts := *opts
	effectiveOpts.Clock = clk
	cmd, unitName, usedSystemd, err := prepareLaunchCmd(ctx, &effectiveOpts, userArgv0)
	if err != nil {
		return nil, err
	}

	pipes, err := setupPipes(cmd, userArgv0)
	if err != nil {
		return nil, err
	}

	if err := cmd.Start(); err != nil {
		pipes.closeAll()
		return nil, classifySpawnError(userArgv0, err)
	}

	// Close write ends in the parent so that readers receive io.EOF once
	// the child closes them on exit.
	closeQuietly(pipes.stdoutW)
	closeQuietly(pipes.stderrW)

	p := newProcess(cmd, clk, opts, pipes.stdin, pipes.stdoutR, pipes.stderrR)
	p.logSpawn(ctx)
	if !opts.StderrLines {
		p.stderrR = pipes.stderrR
		startStderrDrain(ctx, p, pipes.stderrR)
	}
	containmentErr := attachPlatformContainment(ctx, p, &effectiveOpts, unitName, usedSystemd)
	startWaitTask(ctx, p)
	if containmentErr != nil {
		if _, stopErr := p.Stop(ctx); stopErr != nil {
			return nil, errors.Join(containmentErr, stopErr)
		}
		return nil, containmentErr
	}
	return p, nil
}

func prepareLaunchCmd(ctx context.Context, effectiveOpts *Options, userArgv0 string) (*exec.Cmd, string, bool, error) {
	if _, err := resolveExecutable(userArgv0); err != nil {
		return nil, "", false, err
	}
	launchArgv, unitName, usedSystemd, err := prepareSpawnArgv(ctx, effectiveOpts)
	if err != nil {
		return nil, "", false, err
	}
	path, err := exec.LookPath(launchArgv[0])
	if err != nil {
		path = launchArgv[0]
	}
	return &exec.Cmd{
		Path:        path,
		Args:        launchArgv,
		Dir:         effectiveOpts.Cwd,
		Env:         effectiveOpts.Env, // explicit: no inheritance from host process
		SysProcAttr: sysProcAttr(),
	}, unitName, usedSystemd, nil
}

func resolveExecutable(argv0 string) (string, error) {
	path, err := exec.LookPath(argv0)
	if err != nil {
		return "", classifySpawnError(argv0, err)
	}
	return path, nil
}

type processPipes struct {
	stdin   io.WriteCloser
	stdoutR *os.File
	stdoutW *os.File
	stderrR *os.File
	stderrW *os.File
}

func (pp *processPipes) closeAll() {
	closeQuietly(pp.stdin)
	closeQuietly(pp.stdoutR)
	closeQuietly(pp.stdoutW)
	closeQuietly(pp.stderrR)
	closeQuietly(pp.stderrW)
}

func closeQuietly(c io.Closer) {
	if c != nil {
		if err := c.Close(); err != nil {
			return
		}
	}
}

func setupPipes(cmd *exec.Cmd, argv0 string) (*processPipes, error) {
	stdinPipe, err := cmd.StdinPipe()
	if err != nil {
		return nil, classifySpawnError(argv0, err)
	}
	stdoutR, stdoutW, err := os.Pipe()
	if err != nil {
		closeQuietly(stdinPipe)
		return nil, classifySpawnError(argv0, err)
	}
	stderrR, stderrW, err := os.Pipe()
	if err != nil {
		closeQuietly(stdinPipe)
		closeQuietly(stdoutR)
		closeQuietly(stdoutW)
		return nil, classifySpawnError(argv0, err)
	}
	cmd.Stdout = stdoutW
	cmd.Stderr = stderrW
	return &processPipes{
		stdin:   stdinPipe,
		stdoutR: stdoutR,
		stdoutW: stdoutW,
		stderrR: stderrR,
		stderrW: stderrW,
	}, nil
}

func newProcess(
	cmd *exec.Cmd,
	clk clock.Clock,
	opts *Options,
	stdin io.WriteCloser,
	stdout *os.File,
	stderr *os.File,
) *Process {
	ring := NewRingBuffer(DefaultStderrRingCapacity)
	out := newOutputPipe("stdout", stdout)
	lineReader := NewLineReader(out, MaxFrameSize)
	if opts.FrameTap != nil {
		tap := opts.FrameTap
		lineReader.SetOnFrame(func(frame []byte) {
			tap.Tap(StreamStdout, frame)
		})
	}
	var (
		errPipe *outputPipe
		errLine *LineReader
	)
	if opts.StderrLines && stderr != nil {
		errPipe = newOutputPipe("stderr", stderr)
		errLine = NewLineReader(errPipe, MaxFrameSize)
		if opts.FrameTap != nil {
			tap := opts.FrameTap
			errLine.SetOnFrame(func(frame []byte) {
				tap.Tap(StreamStderr, frame)
			})
		}
	}

	return &Process{
		cmd:          cmd,
		clock:        clk,
		sessionID:    opts.SessionID,
		logger:       opts.Logger,
		tap:          opts.FrameTap,
		startedAt:    clk.Now(),
		interrupt:    opts.Interrupt,
		onEscalation: opts.OnEscalation,
		stdin:        stdin,
		stdoutPipe:   out,
		stdoutR:      lineReader,
		stderrPipe:   errPipe,
		stderrLineR:  errLine,
		stderrRing:   ring,
		exitCh:       make(chan struct{}),
	}
}

func startStderrDrain(ctx context.Context, p *Process, stderrR io.ReadCloser) {
	p.stderrTask = supervise.Go(ctx, "process.stderr_drain", func(ctx context.Context) error {
		defer closeQuietly(stderrR)
		buf := make([]byte, defaultReadChunkSize)
		for {
			done, err := drainStderrChunk(stderrR, p.stderrRing, &p.stderrBytes, p.tap, buf)
			if err != nil {
				return err
			}
			if done {
				return nil
			}
		}
	})
}

func drainStderrChunk(r io.Reader, ring *RingBuffer, count *atomic.Int64, tap FrameTap, buf []byte) (bool, error) {
	n, rErr := r.Read(buf)
	if n > 0 {
		if count != nil {
			count.Add(int64(n))
		}
		if tap != nil {
			tap.Tap(StreamStderr, buf[:n])
		}
		if _, wErr := ring.Write(buf[:n]); wErr != nil {
			return false, fmt.Errorf("write stderr ring: %w", wErr)
		}
	}
	if rErr != nil {
		if errors.Is(rErr, io.EOF) || errors.Is(rErr, os.ErrClosed) {
			return true, nil
		}
		return false, fmt.Errorf("read stderr: %w", rErr)
	}
	return false, nil
}

func startWaitTask(ctx context.Context, p *Process) {
	p.waitTask = supervise.Go(ctx, "process.wait", func(ctx context.Context) error {
		p.waitErr = p.cmd.Wait()
		if p.tracker != nil {
			p.tracker.close()
		}
		if p.logger != nil {
			p.logExit(ctx)
		}
		close(p.exitCh)
		return nil
	})
}

func (p *Process) logSpawn(ctx context.Context) {
	if p.logger != nil {
		p.logger.InfoContext(ctx, "vendor process spawned",
			"session_id", p.sessionID,
			"pid", p.PID(),
		)
	}
}

func (p *Process) logExit(ctx context.Context) {
	exitCode := -1
	sigName := ""
	if p.cmd != nil && p.cmd.ProcessState != nil {
		exitCode = p.cmd.ProcessState.ExitCode()
		if ws, ok := p.cmd.ProcessState.Sys().(syscall.WaitStatus); ok && ws.Signaled() {
			sigName = ws.Signal().String()
		}
	}
	p.logger.InfoContext(ctx, "vendor process exited",
		"session_id", p.sessionID,
		"pid", p.PID(),
		"exit_code", exitCode,
		"signal", sigName,
		"duration", p.clock.Now().Sub(p.startedAt),
		"stdout_frames", p.stdoutR.Frames(),
		"stderr_bytes", p.stderrBytes.Load(),
	)
}

// classifySpawnError distinguishes binary not found, not executable, and start failed.
func classifySpawnError(path string, err error) error {
	if statErr, handled := classifyStat(path, err); handled {
		return statErr
	}
	return classifyExec(err)
}

func classifyStat(path string, err error) (error, bool) {
	fi, statErr := os.Stat(path)
	if statErr == nil {
		if fi.IsDir() {
			return fmt.Errorf("%w: path is a directory", ErrNotExecutable), true
		}
		if fi.Mode()&0o111 == 0 {
			return fmt.Errorf("%w: file lacks executable bit", ErrNotExecutable), true
		}
		return fmt.Errorf("%w: %w", ErrStartFailed, err), true
	}
	if errors.Is(statErr, os.ErrNotExist) {
		return fmt.Errorf("%w: %w", ErrBinaryNotFound, statErr), true
	}
	if errors.Is(statErr, os.ErrPermission) {
		return fmt.Errorf("%w: %w", ErrNotExecutable, statErr), true
	}
	return nil, false
}

func classifyExec(err error) error {
	if errors.Is(err, exec.ErrNotFound) || errors.Is(err, os.ErrNotExist) || errors.Is(err, syscall.ENOENT) {
		return fmt.Errorf("%w: %w", ErrBinaryNotFound, err)
	}
	if errors.Is(err, exec.ErrDot) || errors.Is(err, os.ErrPermission) || errors.Is(err, syscall.EACCES) || errors.Is(err, syscall.ENOEXEC) {
		return fmt.Errorf("%w: %w", ErrNotExecutable, err)
	}
	return fmt.Errorf("%w: %w", ErrStartFailed, err)
}

// PID returns the underlying operating system process ID.
func (p *Process) PID() int {
	if p.cmd == nil || p.cmd.Process == nil {
		return 0
	}
	return p.cmd.Process.Pid
}

// Identity returns the serializable process identity (PID, start token, and scope unit).
func (p *Process) Identity() Identity {
	return p.identity
}

// Stdout returns the continuous frame LineReader.
func (p *Process) Stdout() *LineReader {
	return p.stdoutR
}

// Stderr returns the stderr LineReader when Options.StderrLines is enabled.
func (p *Process) Stderr() *LineReader {
	return p.stderrLineR
}

// StderrRing returns the 64 KiB ring buffer capturing stderr output.
func (p *Process) StderrRing() *RingBuffer {
	return p.stderrRing
}

// ExitCode returns the exit code of the leader once it exited. The code is -1
// when a signal ended it, and exited is false while it still runs.
func (p *Process) ExitCode() (code int, exited bool) {
	select {
	case <-p.exitCh:
	default:
		return 0, false
	}
	if p.cmd == nil || p.cmd.ProcessState == nil {
		return -1, true
	}
	return p.cmd.ProcessState.ExitCode(), true
}

// CloseStdin closes the stdin pipe to notify the child of EOF.
func (p *Process) CloseStdin() error {
	if p.stdinClosed.Swap(true) {
		return nil
	}
	if p.stdin != nil {
		// A process that already exited had its stdin pipe closed by the wait,
		// so "already closed" is the state this call wants, not a failure.
		if err := p.stdin.Close(); err != nil && !errors.Is(err, os.ErrClosed) {
			return fmt.Errorf("close stdin: %w", err)
		}
	}
	return nil
}

func validateLineFrame(line []byte) (bool, error) {
	if n := len(line); n > 1 && bytes.IndexByte(line[:n-1], '\n') != -1 {
		return false, ErrInvalidFrame
	}
	needsNewline := len(line) == 0 || line[len(line)-1] != '\n'
	totalLen := len(line)
	if needsNewline {
		totalLen++
	}
	if totalLen > MaxFrameSize {
		return false, ErrFrameTooLarge
	}
	return needsNewline, nil
}

func (p *Process) canWriteStdin() bool {
	return !p.stdinClosed.Load() && !p.isLeaderExited() && p.stdin != nil
}

func (p *Process) writeChunk(b []byte, op string) error {
	if _, err := p.stdin.Write(b); err != nil {
		if p.stdinClosed.Load() || isPipeClosedError(err) {
			return ErrStdinClosed
		}
		return fmt.Errorf("write stdin %s: %w", op, err)
	}
	return nil
}

// WriteLine writes line to the process stdin followed by a newline if line does
// not already end with one. Writes are serialized under p.stdinMu. If line
// contains an interior newline, ErrInvalidFrame is returned. If line
// exceeds MaxFrameSize, ErrFrameTooLarge is returned without writing. If stdin
// has been closed or the process has exited, ErrStdinClosed is returned.
func (p *Process) WriteLine(line []byte) error {
	needsNewline, err := validateLineFrame(line)
	if err != nil {
		return err
	}
	if !p.canWriteStdin() {
		return ErrStdinClosed
	}

	p.stdinMu.Lock()
	defer p.stdinMu.Unlock()
	if !p.canWriteStdin() {
		return ErrStdinClosed
	}

	if err := p.writeChunk(line, "payload"); err != nil {
		return err
	}
	if needsNewline {
		if err := p.writeChunk([]byte{'\n'}, "newline"); err != nil {
			return err
		}
	}
	if p.tap != nil {
		p.tap.Tap(StreamStdin, line)
	}
	return nil
}

func isPipeClosedError(err error) bool {
	if err == nil {
		return false
	}
	return errors.Is(err, io.ErrClosedPipe) ||
		errors.Is(err, os.ErrClosed) ||
		errors.Is(err, syscall.EPIPE) ||
		errors.Is(err, syscall.EBADF)
}

// Wait waits for the process to exit and returns its exit error, if any.
func (p *Process) Wait() error {
	<-p.exitCh
	if p.tracker != nil {
		p.tracker.close()
	}
	return p.waitErr
}
