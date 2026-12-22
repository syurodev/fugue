package vendor

import (
	"context"
	"log/slog"
	"strings"
	"unicode"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/redact"
	"github.com/syurodev/fugue/internal/process"
	"github.com/syurodev/fugue/internal/transcript"
)

// LoginState is what a probe can say about the vendor login without reading
// vendor credential files (VR-03): a CLI that reports nothing says unknown.
type LoginState string

// Login states. A probe never guesses: logged in or out only when the CLI
// itself reports it.
const (
	LoginUnknown LoginState = "unknown"
	LoginActive  LoginState = "logged_in"
	LoginMissing LoginState = "logged_out"
)

// Capability is the adapter's declared contract (vendor-runtime §6). UI and
// policy may rely only on what is declared here; the declaration is checked by
// conformance against the pinned version (VR-07).
type Capability struct {
	// PerRequestApproval: the adapter relays each vendor permission request.
	// Claude gains it with the MCP prompt tool in F9.6.
	PerRequestApproval bool
	// BlockAllToolCalls: the strict profile can block every tool call (stage B).
	BlockAllToolCalls bool
	// Interrupt stops the running turn.
	Interrupt bool
	// Steer sends a message while the turn runs.
	Steer bool
	// Resume continues a recorded session.
	Resume bool
	// PartialDeltas streams content block deltas.
	PartialDeltas bool
	// VendorSlashCommands lists the vendor's own slash commands.
	VendorSlashCommands bool
	// DirectQuota: the vendor reports quota windows directly.
	DirectQuota bool
	// ModelList: the vendor lists selectable models.
	ModelList bool
	// Effort: the adapter's BuildArgv or protocol honours StartSpec.Effort.
	Effort bool
	// ImageInput: the vendor accepts an image with a prompt.
	ImageInput bool
	// FileInput: the vendor reads a PDF natively; text files are inlined by
	// the host for every vendor.
	FileInput bool
	// Mode lists the permission modes the host may set and whether a running
	// session can change them (vendor-runtime §7).
	Mode ModeCapability
	// EffortSwitch says when a running session takes a new effort; empty when
	// it cannot. EffortLevels are the levels every model of the vendor accepts
	// at start; empty means all of Fugue's levels.
	EffortSwitch EffortSwitch
	EffortLevels []string
	// LiveModelSwitch: the vendor supports switching models on a running session.
	LiveModelSwitch bool
	// ContextUsage: the vendor reports a /context token breakdown for a running session.
	ContextUsage bool
	// LiveMCPControl: the vendor supports live MCP server status, reconnect, toggle, and OAuth.
	LiveMCPControl bool
	// BackgroundTaskControl: the vendor supports stopping/backgrounding tasks and cancelling queued messages.
	BackgroundTaskControl bool
}

// Probe reports what a probe learned: the CLI version (shown and logged, never
// judged: VR-08), the login state and the capability. Path
// is the absolute path of the binary the probe ran, so the session spawn runs
// the very file that was probed instead of resolving the name again.
type Probe struct {
	Path       string
	Version    string
	Login      LoginState
	Capability Capability
}

// AccountHome names the vendor account to run: the vendor's default home when
// ConfigDir is empty, or a separate config directory (CLAUDE_CONFIG_DIR,
// CODEX_HOME) for an additional account (vendor-runtime §8).
type AccountHome struct {
	ConfigDir string
}

// StartSpec carries what Start needs to spawn one session process. F9.5b adds
// the process-side fields (resume handle, profile options) when it implements
// Session on internal/process.
type StartSpec struct {
	SessionID string
	Cwd       string
	Home      AccountHome
	// HostEnv is the caller's environment snapshot; Start filters it through
	// the §8 allowlist, so no Fugue secret reaches the vendor process.
	HostEnv         []string
	Model           string
	Effort          string
	ResumeSessionID string
	// PermissionMode is a mode from the vendor's allowlist, or empty to keep
	// the vendor's own default. The adapter sets it through the vendor's own
	// protocol and fails the start when the vendor refuses it.
	PermissionMode string
	// HasTitle is set when the host already stores a title for a resumed
	// session. An adapter that asks the vendor for a title never asks while one
	// exists, so a name the user chose is not overwritten. The title itself stays
	// sealed in the host's store and never reaches the adapter.
	HasTitle bool
	// Subagents holds the session's stored Subagent items, latest revision,
	// when the host resumes it. Only the Claude adapter uses it, to reopen a
	// subagent the lead resumes with SendMessage in a later process (FUG-333);
	// the other adapters ignore it. The content is decrypted and lives in memory
	// only: it must never be logged or persisted by an adapter.
	Subagents []transcript.Item
	// SessionToken is the per-session token of the session principal
	// (host-api §7). It reaches the vendor process only as SessionTokenEnv
	// and never appears in argv, files, logs or errors.
	SessionToken redact.Secret
	// Bridge names the MCP bridge the vendor CLI spawns for Fugue's tools.
	Bridge Bridge
	// MemoryMax and CPUWeight pass scheduler containment limits to the Linux
	// systemd scope (vendor-runtime §8, orchestration §7); empty/zero uses defaults.
	MemoryMax string
	CPUWeight int
	// OnSpawned, when set, runs as soon as the session process has spawned (PID
	// and start token known) and before the adapter waits for the handshake.
	OnSpawned func(PeerOwner)
	// Logger receives metadata-only runtime logs for this session; nil uses slog.Default().
	Logger *slog.Logger
	// FrameTap, when non-nil, receives raw vendor I/O frames for opt-in tracing.
	FrameTap process.FrameTap
}

// PeerOwner reports whether an OS process belongs to a spawned vendor
// session's containment (roadmap Q-41 A).
type PeerOwner interface {
	OwnsPID(pid int) (bool, error)
}

// SessionTokenEnv is the one variable that carries the session token into a
// vendor process; `fugue mcp-bridge` inherits it from the vendor CLI.
const SessionTokenEnv = "FUGUE_SESSION_TOKEN"

// Bridge locates `fugue mcp-bridge`: the absolute path of the fugue binary
// and of the host socket. Both are host values, never client or profile
// input. An empty Binary means the session runs without Fugue's MCP tools.
type Bridge struct {
	Binary string
	Socket string
	// PreApproved names, one exact tool name each, the bridge tools the
	// vendor may run without asking (FUG-232). The host builds it from the
	// tools that opted in; a name is never a pattern.
	PreApproved []string
}

// InputOrigin identifies who initiated a prompt sent to a vendor session.
type InputOrigin string

const (
	// OriginUser identifies a prompt submitted by a human user via the Host API.
	OriginUser InputOrigin = "user"
	// OriginFugue identifies an automated prompt submitted by Fugue.
	OriginFugue InputOrigin = "fugue"
)

// Input is one user input: a message text, or a slash command as the whole
// prompt when it starts with "/" (vendor-runtime §9).
type Input struct {
	Text   string
	Origin InputOrigin
	// Attachments are the images and PDFs the adapter carries itself; text
	// attachments are already inlined into Text.
	Attachments []Attachment
}

// TurnRef identifies a running turn of one session.
type TurnRef struct {
	ID string
}

// ApprovalRef identifies one relayed vendor approval request (F9.6).
type ApprovalRef struct {
	ID string
}

// Decision is the user's answer to a relayed approval request: allow or deny,
// with an optional choice/message or question answers the vendor receives
// verbatim (VR-05), Cancelled when the user cancelled the turn, or Error when
// the host must return a JSON-RPC error response without making a decision.
type Decision struct {
	Allow     bool
	Message   string
	Answers   map[string][]string
	Cancelled bool
	Error     error
	// AllowSession grants the tool for the rest of the vendor session
	// instead of once; only meaningful with Allow. The adapter turns it
	// into the vendor's own session-scope answer (FUG-188).
	AllowSession bool
}

// CloseReason says why a session is being closed.
type CloseReason string

// Close reasons.
const (
	CloseUserRequest  CloseReason = "user_request"
	CloseHostStop     CloseReason = "host_stop"
	CloseActorFailure CloseReason = "actor_failure"
	// CloseVendorExit records a process that ended by itself: no stop was
	// requested, so the host did not stop it (vendor-runtime §11).
	CloseVendorExit CloseReason = "vendor_exit"
)

// ExitStatus says how a session process ended. StderrTail holds the raw newest
// stderr bytes: untrusted vendor text the host redacts and bounds before any
// use.
type ExitStatus struct {
	Code       int
	Exited     bool
	StderrTail []byte
}

// ExitReporter is implemented by sessions that can report how their process
// ended; the session actor reads it after the process stopped.
type ExitReporter interface {
	ExitStatus() ExitStatus
}

// ProcessExitStatus reads the exit status and the stderr ring of p.
func ProcessExitStatus(p *process.Process) ExitStatus {
	code, exited := p.ExitCode()
	status := ExitStatus{Code: code, Exited: exited}
	if ring := p.StderrRing(); ring != nil {
		status.StderrTail = ring.Tail()
	}
	return status
}

// Adapter is the port every vendor CLI implements (vendor-runtime §6). The
// adapter never writes storage; it reports to the session actor, the only
// writer.
type Adapter interface {
	// Probe runs the vendor's own version probe: version, login state and
	// capability. It never reads vendor credential files.
	Probe(ctx context.Context, home AccountHome) (Probe, error)
	// Start spawns one session process and returns its Session.
	Start(ctx context.Context, spec *StartSpec) (Session, error)
}

// Session is one running vendor session process (vendor-runtime §6).
type Session interface {
	// Send delivers one user message or slash command and returns the turn.
	Send(ctx context.Context, in Input) (TurnRef, error)
	// Interrupt stops the given turn.
	Interrupt(ctx context.Context, turn TurnRef) error
	// Steer sends a message while the turn runs; adapters without the
	// capability return ErrUnsupported.
	Steer(ctx context.Context, turn TurnRef, in Input) error
	// Resolve answers a relayed approval request (F9.6); before the approval
	// bridge exists it returns ErrUnsupported and the session fails closed on
	// the vendor's own default.
	Resolve(ctx context.Context, req ApprovalRef, d Decision) error
	// Close stops the session process tree and returns its stop proof.
	Close(ctx context.Context, reason CloseReason) (process.StopProof, error)
}

// ErrUnsupported reports an operation the adapter's capability contract does
// not offer (for example Resolve before F9.6).
var ErrUnsupported = errcode.New(errcode.FailedPrecondition, "the vendor adapter does not support this operation")

// ErrFugueCommand reports an input that belongs to Fugue's own /fugue:
// command namespace: those commands run on the host and never reach a vendor
// (vendor-runtime §9).
var ErrFugueCommand = errcode.New(errcode.InvalidArgument, "the /fugue: command namespace never reaches a vendor")

// ErrBusy reports that a turn is already running in this session: concurrent
// turns are rejected and never queued implicitly (vendor-runtime §6).
var ErrBusy = errcode.New(errcode.FailedPrecondition, "vendor session has an active turn in progress")

// ErrSessionClosed reports that the vendor session process has been closed.
var ErrSessionClosed = errcode.New(errcode.FailedPrecondition, "vendor session is closed")

// ErrTurnNotRunning reports an operation on a turn that is not currently running.
var ErrTurnNotRunning = errcode.New(errcode.FailedPrecondition, "turn is not currently active")

// ErrHandshakeTimeout reports that the vendor session failed to receive system/init within 30 s.
var ErrHandshakeTimeout = errcode.New(errcode.DeadlineExceeded, "vendor session handshake timed out waiting for system/init")

// IsFugueCommand reports whether text addresses Fugue's /fugue: namespace.
// Leading whitespace is ignored, so an indented or newline-prefixed command
// cannot slip past the host to a vendor.
func IsFugueCommand(text string) bool {
	return strings.HasPrefix(strings.TrimLeftFunc(text, unicode.IsSpace), "/fugue:")
}

// ValidateInput enforces the input rules shared by every adapter: the text is
// non-empty, and a prompt beginning with /fugue: is rejected with a typed
// error because Fugue commands run on the host (vendor-runtime §9). Every
// Session.Send and Steer calls it before anything reaches a vendor process.
func ValidateInput(in Input) error {
	if in.Origin != "" && in.Origin != OriginUser && in.Origin != OriginFugue {
		return errcode.New(errcode.InvalidArgument, "vendor input origin is invalid")
	}
	if IsFugueCommand(in.Text) {
		return ErrFugueCommand
	}
	if strings.TrimSpace(in.Text) == "" && len(in.Attachments) == 0 {
		return errcode.New(errcode.InvalidArgument, "vendor input text is empty")
	}
	return nil
}
