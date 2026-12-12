//go:build unix

package process

import (
	"bytes"
	"errors"
	"fmt"
	"io"
	"os"
	"syscall"
)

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

// WriteRaw writes b to the process stdin exactly as given, under the same lock
// as WriteLine, for a protocol that is not line based (LSP Content-Length
// frames). b above MaxFrameSize is refused with ErrFrameTooLarge without
// writing; a closed stdin or an exited process gives ErrStdinClosed.
func (p *Process) WriteRaw(b []byte) error {
	if len(b) > MaxFrameSize {
		return ErrFrameTooLarge
	}
	if !p.canWriteStdin() {
		return ErrStdinClosed
	}
	p.stdinMu.Lock()
	defer p.stdinMu.Unlock()
	if !p.canWriteStdin() {
		return ErrStdinClosed
	}
	if err := p.writeChunk(b, "raw"); err != nil {
		return err
	}
	if p.tap != nil {
		p.tap.Tap(StreamStdin, b)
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
