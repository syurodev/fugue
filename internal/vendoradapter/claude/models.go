package claude

// The model listing (FUG-125): one short-lived `claude -p` process that
// answers the FUG-123 initialize control request and is closed before any
// user message. It is never a session: no transcript, no session identity
// env, no vendor_trace file, and nothing in Claude's own history (measured
// 2026-11-29 on 2.1.331, vendor-runtime §5.1). The listing argv carries the
// measured flags that load no MCP server and no user hook while the OAuth
// login keeps working: --setting-sources project (user hooks and user MCP do
// not load), plus the empty strict MCP configuration. --bare was measured and
// rejected: it skips keychain reads and answers with a degraded list.

import (
	"context"
	"encoding/json"
	"errors"
	"log/slog"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/process"
	"github.com/syurodev/fugue/internal/vendor"
)

// listingModelValue is the alias entry the CLI's models list carries for the
// account's default model (measured 2.1.331): its resolvedModel names the
// concrete model, the entry itself is the default marker.
const listingModelValue = "default"

// maxListingModels bounds the vendor's untrusted list: a listing is for a
// menu, not for a catalog dump.
const maxListingModels = 1024

// The stream-json formats of the session argv family, shared with start.go.
const (
	streamJSONInputFormat  = "stream-json"
	streamJSONOutputFormat = "stream-json"
)

// listingMCPConfig is the empty strict MCP configuration of a listing spawn:
// no MCP server of the user, of a plugin or of a project is started, because
// no session exists (VR-04 governs sessions; the listing has none).
const listingMCPConfig = `{"mcpServers":{}}`

// BuildListingArgv constructs the vetted argv of one model listing process
// (FUG-125): the session argv family, then the listing flags. Those flags are
// Fugue's own literals appended after the denylist check — a profile can
// never set them, exactly like the session's MCP overrides.
func BuildListingArgv(binary string) ([]string, error) {
	if binary == "" {
		return nil, errcode.New(errcode.InvalidArgument, "claude binary path is empty")
	}
	argv := make([]string, 0, 14)
	argv = append(argv,
		binary,
		"-p",
		"--input-format", streamJSONInputFormat,
		"--output-format", streamJSONOutputFormat,
		"--verbose",
		"--include-partial-messages",
		"--replay-user-messages",
	)
	for _, arg := range argv[1:] {
		if IsDenylistedFlag(arg) {
			return nil, errcode.New(errcode.InvalidArgument, "claude: invalid argument")
		}
	}
	return append(argv,
		"--setting-sources", "project",
		"--mcp-config", listingMCPConfig,
		"--strict-mcp-config",
	), nil
}

// wireModelEntry is one entry of the initialize control_response's models
// list (claude 2.1.331, measured for FUG-125): objects with an identifier
// (value), a display name and capability flags the host does not read. Only
// the mapped fields decode.
type wireModelEntry struct {
	Value       string `json:"value"`
	DisplayName string `json:"displayName"`
	// SupportsEffort is a pointer so an older CLI that omits it reads as
	// "unknown", not as "no effort".
	SupportsEffort        *bool    `json:"supportsEffort"`
	SupportedEffortLevels []string `json:"supportedEffortLevels"`
}

type wireListingResponse struct {
	Response struct {
		Subtype   string `json:"subtype"`
		RequestID string `json:"request_id"`
		Error     string `json:"error"`
		Response  struct {
			Models []wireModelEntry `json:"models"`
		} `json:"response"`
	} `json:"response"`
}

// ListModels runs one model listing in a neutral directory (vendor-runtime
// §6, FUG-125). The process is never a session; only counts are logged,
// never a model description.
func (a *Adapter) ListModels(ctx context.Context, home vendor.AccountHome) ([]vendor.Model, error) {
	path, err := vendor.ResolveBinary(DefaultBinary, a.Binary)
	if err != nil {
		return nil, errcode.Wrap(errcode.CodeOf(err), "resolve claude binary", err)
	}
	dir, err := vendor.PrepareListingDir(a.ListingDir)
	if err != nil {
		return nil, errcode.Wrap(errcode.CodeOf(err), "claude listing directory", err)
	}
	ctx, cancel := context.WithTimeout(ctx, vendor.ListingTimeoutOr(a.ListingTimeout))
	defer cancel()

	listingID, err := vendor.ListingProcessID(a.IDs, a.Clock)
	if err != nil {
		return nil, errcode.Wrap(errcode.CodeOf(err), "claude listing identity", err)
	}
	argv, err := BuildListingArgv(path)
	if err != nil {
		return nil, err
	}
	probe := a.SystemdProbe
	if probe == nil {
		probe = process.NewSystemdProbe()
	}
	proc, err := process.Spawn(ctx, &process.Options{
		Argv:          argv,
		Cwd:           dir,
		Env:           ProbeEnv(a.HostEnv, home),
		Clock:         a.listingClock(),
		SessionID:     listingID,
		XDGRuntimeDir: a.XDGRuntimeDir,
		Probe:         probe,
	})
	if err != nil {
		return nil, spawnListingError(err)
	}
	// A blocking frame read only ever returns on I/O, so the deadline kills
	// the process: stdout then reports EOF and the typed timeout surfaces.
	stopOnDeadline := context.AfterFunc(ctx, func() {
		a.stopListing(ctx, proc)
	})
	defer stopOnDeadline()

	models, listErr := a.collectModels(ctx, listingID, proc)
	a.stopListing(ctx, proc)
	if listErr != nil {
		return nil, listErr
	}
	return models, nil
}

// spawnListingError classifies a listing spawn failure the way the session
// spawn does: a missing binary is not-found, an unexecutable one is
// permission denied, anything else stays internal.
func spawnListingError(err error) error {
	switch {
	case errors.Is(err, process.ErrBinaryNotFound):
		return errcode.Wrap(errcode.NotFound, "spawn the claude listing process", err)
	case errors.Is(err, process.ErrNotExecutable):
		return errcode.Wrap(errcode.PermissionDenied, "spawn the claude listing process", err)
	default:
		return errcode.Wrap(errcode.Internal, "spawn the claude listing process", err)
	}
}

// stopListing kills the listing process tree on every exit path; the caller's
// context may already be done, so the stop runs detached from it.
func (a *Adapter) stopListing(ctx context.Context, proc *process.Process) {
	if _, err := proc.Stop(context.WithoutCancel(ctx)); err != nil {
		slog.DebugContext(ctx, "claude listing stop error", "error_code", string(errcode.CodeOf(err)))
	}
}

func (a *Adapter) listingClock() clock.Clock {
	if a.Clock != nil {
		return a.Clock
	}
	return clock.Real{}
}

// collectModels writes the initialize control request and reads frames until
// the matching control_response answers, then maps its models field.
func (a *Adapter) collectModels(ctx context.Context, listingID string, proc *process.Process) ([]vendor.Model, error) {
	reqID := listingID + "-initialize"
	ctrl, err := json.Marshal(wireControlRequest{
		Type:      controlRequestFrame,
		RequestID: reqID,
		Request:   wireControlSubtype{Subtype: controlInitialize},
	})
	if err != nil {
		return nil, errcode.Wrap(errcode.Internal, "encode the claude listing initialize", err)
	}
	if err := proc.WriteLine(ctrl); err != nil {
		return nil, errcode.Wrap(errcode.Internal, "write the claude listing initialize", err)
	}

	reader := proc.Stdout()
	for {
		line, err := reader.ReadLine()
		if err != nil {
			if ctx.Err() != nil {
				return nil, listingContextError(ctx.Err())
			}
			return nil, errcode.Wrap(errcode.Internal, "read the claude listing frame", err)
		}
		var resp wireListingResponse
		if json.Unmarshal(line, &resp) != nil || resp.Response.RequestID != reqID {
			// Hook and status frames of the CLI pass by; only the matching
			// control response answers the listing.
			continue
		}
		if resp.Response.Subtype != controlResponseSuccess {
			return nil, errcode.New(errcode.FailedPrecondition, "claude refused the listing initialize")
		}
		return listingModels(resp.Response.Response.Models), nil
	}
}

// listingContextError maps a listing context end onto its typed error.
func listingContextError(err error) error {
	if errors.Is(err, context.DeadlineExceeded) {
		return errcode.Wrap(errcode.DeadlineExceeded, "the claude model listing timed out", err)
	}
	return errcode.Wrap(errcode.Canceled, "the claude model listing was canceled", err)
}

// listingModels maps the vendor's entries: the alias entry named "default" is
// the vendor's own default marker; entries without a value are ignored.
func listingModels(entries []wireModelEntry) []vendor.Model {
	models := make([]vendor.Model, 0, len(entries))
	for i := range entries {
		if entries[i].Value == "" || len(models) >= maxListingModels {
			continue
		}
		label := entries[i].DisplayName
		if label == "" {
			label = entries[i].Value
		}
		efforts, known := entries[i].efforts()
		models = append(models, vendor.Model{
			ID:           entries[i].Value,
			Label:        label,
			IsDefault:    entries[i].Value == listingModelValue,
			Efforts:      efforts,
			EffortsKnown: known,
		})
	}
	return models
}

// efforts maps the entry's effort flags: a CLI that sends neither field is
// unknown (vendor capability applies); supportsEffort=false is a known "no
// effort"; otherwise the levels are the vendor's list, normalized.
func (e *wireModelEntry) efforts() ([]string, bool) {
	if e.SupportsEffort == nil && e.SupportedEffortLevels == nil {
		return nil, false
	}
	if e.SupportsEffort != nil && !*e.SupportsEffort {
		return vendor.EffortsOf(true, nil)
	}
	return vendor.EffortsOf(true, e.SupportedEffortLevels)
}
