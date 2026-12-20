//go:build !unix

package process

import (
	"context"
)

// SystemdProbe is a fail-closed stub on non-Unix platforms.
type SystemdProbe struct{}

// NewSystemdProbe returns a no-op probe stub on non-Unix platforms.
func NewSystemdProbe() *SystemdProbe {
	return &SystemdProbe{}
}

// Process is a fail-closed stub on platforms without Unix process group support.
type Process struct{}

// Spawn returns ErrUnsupportedPlatform on non-Unix systems.
func Spawn(ctx context.Context, opts *Options) (*Process, error) {
	return nil, ErrUnsupportedPlatform
}

// PID returns 0 on unsupported platforms.
func (p *Process) PID() int {
	return 0
}

// Identity returns an empty Identity on unsupported platforms.
func (p *Process) Identity() Identity {
	return Identity{}
}

// OwnsPID fails closed on unsupported platforms.
func (p *Process) OwnsPID(int) (bool, error) {
	return false, ErrUnsupportedPlatform
}

// TreeEmpty fails closed on unsupported platforms.
func (p *Process) TreeEmpty() (bool, error) {
	return false, ErrUnsupportedPlatform
}

// Stdout returns nil on unsupported platforms.
func (p *Process) Stdout() *LineReader {
	return nil
}

// Stderr returns nil on unsupported platforms.
func (p *Process) Stderr() *LineReader {
	return nil
}

// StderrRing returns nil on unsupported platforms.
func (p *Process) StderrRing() *RingBuffer {
	return nil
}

// ExitCode reports no exit on unsupported platforms.
func (p *Process) ExitCode() (code int, exited bool) {
	return 0, false
}

// CloseStdin returns ErrUnsupportedPlatform on unsupported platforms.
func (p *Process) CloseStdin() error {
	return ErrUnsupportedPlatform
}

// WriteLine returns ErrUnsupportedPlatform on unsupported platforms.
func (p *Process) WriteLine(line []byte) error {
	return ErrUnsupportedPlatform
}

// WriteRaw returns ErrUnsupportedPlatform on unsupported platforms.
func (p *Process) WriteRaw(b []byte) error {
	return ErrUnsupportedPlatform
}

// Wait returns ErrUnsupportedPlatform on unsupported platforms.
func (p *Process) Wait() error {
	return ErrUnsupportedPlatform
}

// Stop returns ErrUnsupportedPlatform on unsupported platforms.
func (p *Process) Stop(ctx context.Context) (StopProof, error) {
	return StopProof{
		Status: StopProofUnknown,
		Reason: "windows_unsupported",
	}, ErrUnsupportedPlatform
}

// Reap returns ErrUnsupportedPlatform on unsupported platforms.
func Reap(ctx context.Context, id Identity, opts *ReapOptions) (StopProof, error) {
	return StopProof{
		Status: StopProofUnknown,
		Reason: "windows_unsupported",
	}, ErrUnsupportedPlatform
}

// TreeConfirmedGone reports whether a StopProof certifies that the whole
// process tree has exited. Stop and Reap never prove that off unix, so the only
// proof that qualifies is an explicitly proved status; the windows_unsupported
// outcome and every unknown status fail closed and callers keep treating the
// tree as possibly alive.
func TreeConfirmedGone(proof StopProof) bool {
	return proof.Status == StopProofProved
}
