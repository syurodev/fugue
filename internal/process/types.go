package process

import (
	"context"
	"log/slog"

	"github.com/syurodev/fugue/internal/platform/clock"
)

// StopProofStatus classifies whether process termination is verified by an empty OS container.
type StopProofStatus string

const (
	// StopProofProved indicates the session's cgroup v2 scope was verified empty
	// (populated 0 in cgroup.events or an empty cgroup.procs), or that Reap
	// confirmed a removed scope or an earlier boot.
	StopProofProved StopProofStatus = "proved"

	// StopProofUnknown indicates the process tree was signaled and waited on,
	// but the platform or session lacks a verified empty cgroup proof.
	StopProofUnknown StopProofStatus = "unknown"
)

// StopProof records the verification outcome and reason of a process tree shutdown.
type StopProof struct {
	Status StopProofStatus
	Reason string
}

// Identity uniquely identifies a spawned process session across host restarts.
// All three fields form the stable serializable representation persisted by
// vendorstore: pid integer, start_token text, and scope_unit text.
type Identity struct {
	PID        int    `json:"pid"`
	StartToken string `json:"start_token"`
	ScopeUnit  string `json:"scope_unit"`
}

// Options configures the launch and supervision of a vendor CLI process.
type Options struct {
	Argv         []string
	Cwd          string
	Env          []string
	Clock        clock.Clock
	Interrupt    func(context.Context) error
	OnEscalation func(step string)

	// SessionID names the systemd scope unit (`fugue-vendor-<id>.scope`) on Linux.
	// Required when Linux systemd scope containment is active.
	SessionID string
	// XDGRuntimeDir is the XDG_RUNTIME_DIR path added to Options.Env when probing
	// and spawning `systemd-run --user --scope` on Linux, supplied by the caller
	// from the config port. Because `systemd-run --scope` execs the vendor binary
	// in place, XDG_RUNTIME_DIR also reaches the vendor process. If empty, Linux
	// scope containment is not attempted and the reason is `scope_unavailable`.
	XDGRuntimeDir string
	// MemoryMax is an optional systemd MemoryMax property (e.g. "4G") passed on Linux.
	MemoryMax string
	// CPUWeight is an optional systemd CPUWeight property (1..10000) passed on Linux.
	CPUWeight int

	// CgroupRoot overrides "/sys/fs/cgroup" on Linux (for testing).
	CgroupRoot string
	// SystemdRunPath overrides "systemd-run" lookup on Linux (for testing).
	SystemdRunPath string
	// ProcRoot overrides "/proc" on Linux (for testing).
	ProcRoot string
	// Probe caches the Linux systemd-run and cgroup v2 capability check across spawns.
	Probe *SystemdProbe
	// StopOnly marks a tree the peer check never consults, such as a language
	// server: it is tracked so that Stop reaches its descendants.
	StopOnly bool
	// StderrLines exposes stderr as a LineReader via Process.Stderr() instead of
	// draining it into StderrRing.
	StderrLines bool
	// Logger receives metadata-only process spawn and exit logs when non-nil.
	Logger *slog.Logger
	// FrameTap receives raw stdin/stdout/stderr bytes when non-nil.
	FrameTap FrameTap
	// StdoutFrameLimit lowers the largest stdout line frame below MaxFrameSize
	// for a one-shot command whose output is small by contract; zero or a value
	// above MaxFrameSize keeps MaxFrameSize.
	StdoutFrameLimit int
}

// Stream identifies a standard I/O stream of a spawned process.
type Stream string

const (
	// StreamStdin is data written to the process stdin.
	StreamStdin Stream = "stdin"
	// StreamStdout is a line frame read from the process stdout.
	StreamStdout Stream = "stdout"
	// StreamStderr is a chunk read from the process stderr.
	StreamStderr Stream = "stderr"
)

// FrameTap receives raw I/O frames or chunks from a spawned process.
// Implementations must be non-blocking and safe for concurrent use.
type FrameTap interface {
	Tap(stream Stream, data []byte)
	Close()
}

// ReapOptions configures host-restart reaping of a recorded process Identity.
type ReapOptions struct {
	Clock      clock.Clock
	CgroupRoot string
	ProcRoot   string
}
