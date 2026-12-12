package sshconn

import (
	"github.com/syurodev/fugue/internal/platform/errcode"
)

// Step is one stage of a connection attempt, in the order Test reports them
// (ssh.mdx §8).
type Step string

// The steps. Jump is the channel through the bastion to the target; the other
// steps are those of one hop.
const (
	StepDNS       Step = "DNS"
	StepTCP       Step = "TCP"
	StepHandshake Step = "HANDSHAKE"
	StepHostKey   Step = "HOST_KEY"
	StepAuth      Step = "AUTH"
	StepJump      Step = "JUMP"
	StepChannel   Step = "CHANNEL"
)

// Hop says which server of a ProxyJump chain a step ran against.
type Hop string

// The hops. A configuration without a jump has only the target.
const (
	HopTarget Hop = "target"
	HopJump   Hop = "jump"
)

// ConnectError is a failed connection attempt: the coded error a client sees
// and the step it failed at. It carries only host-key fingerprints, which are
// public values; never a host name, a path or text the server sent.
type ConnectError struct {
	Step Step
	Hop  Hop
	// Fingerprint is the SHA256 fingerprint the server presented, set for the
	// host key errors.
	Fingerprint string
	// Known holds the fingerprints on file for the host, set for
	// host_key_changed.
	Known []string
	err   *errcode.Error
	// noHostKeyAlgorithm marks a handshake that failed because client and
	// server share no host key algorithm.
	noHostKeyAlgorithm bool
}

// Error implements error.
func (e *ConnectError) Error() string { return e.err.Error() }

// Unwrap exposes the coded error to errors.As and errcode.CodeOf.
func (e *ConnectError) Unwrap() error { return e.err }

func connectErr(step Step, hop Hop, code errcode.Code, message string) *ConnectError {
	return &ConnectError{Step: step, Hop: hop, err: errcode.New(code, message)}
}
