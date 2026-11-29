package codex

// The model listing (FUG-125): one short-lived `codex app-server` process,
// never a session — no transcript, no thread, no session identity env, no
// vendor_trace file. initialize → initialized → model/list following
// nextCursor; hidden entries are dropped; the tree is stopped on timeout or
// cancel. Vendor output is untrusted data: only counts are logged, never a
// description.

import (
	"context"
	"encoding/json"
	"log/slog"
	"strconv"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/process"
	"github.com/syurodev/fugue/internal/vendor"
)

// Listing bounds for the vendor's untrusted output: pages per listing and
// models per listing. A listing is for a menu, not for a catalog dump.
const (
	maxListingPages  = 64
	maxListingModels = 1024
)

// ListModels runs one model listing in a neutral directory (vendor-runtime §6,
// FUG-125). The process is never a session: no transcript, no FUGUE_SESSION_ID,
// no vendor_trace file; only counts are logged, never a model description.
func (a *Adapter) ListModels(ctx context.Context, home vendor.AccountHome) ([]vendor.Model, error) {
	path, err := vendor.ResolveBinary(DefaultBinary, a.Binary)
	if err != nil {
		return nil, errcode.Wrap(errcode.CodeOf(err), "resolve codex binary", err)
	}
	dir, err := vendor.PrepareListingDir(a.ListingDir)
	if err != nil {
		return nil, err
	}
	ctx, cancel := context.WithTimeout(ctx, vendor.ListingTimeoutOr(a.ListingTimeout))
	defer cancel()

	listingID, err := vendor.ListingProcessID(a.IDs, a.Clock)
	if err != nil {
		return nil, err
	}
	probe := a.SystemdProbe
	if probe == nil {
		probe = process.NewSystemdProbe()
	}
	// The listing carries no bridge and no session token: ProbeEnv's §8
	// allowlist is the whole environment (VR-E09).
	proc, err := process.Spawn(ctx, &process.Options{
		Argv:          []string{path, "app-server"},
		Cwd:           dir,
		Env:           ProbeEnv(a.HostEnv, home),
		Clock:         a.listingClock(),
		SessionID:     listingID,
		XDGRuntimeDir: a.XDGRuntimeDir,
		Probe:         probe,
	})
	if err != nil {
		return nil, vendor.SpawnListingError("codex", err)
	}
	// A blocking frame read only ever returns on I/O, so the deadline kills
	// the process: stdout then reports EOF and the typed timeout surfaces.
	stopOnDeadline := context.AfterFunc(ctx, func() {
		_, _ = proc.Stop(context.WithoutCancel(ctx))
	})
	defer stopOnDeadline()
	models, listErr := a.collectModels(ctx, proc)
	// The tree dies on every exit path; the caller's context may already be
	// done, so the stop runs detached from it.
	if _, stopErr := proc.Stop(context.WithoutCancel(ctx)); stopErr != nil {
		slog.DebugContext(ctx, "codex listing stop error", "listing_id", listingID, "error_code", string(errcode.CodeOf(stopErr)))
	}
	if listErr != nil {
		return nil, listErr
	}
	return models, nil
}

func (a *Adapter) listingClock() clock.Clock {
	if a.Clock != nil {
		return a.Clock
	}
	return clock.Real{}
}

// collectModels conducts the listing RPCs over the process stdio and stops at
// the first typed failure.
func (a *Adapter) collectModels(ctx context.Context, proc *process.Process) ([]vendor.Model, error) {
	codec := NewCodec()
	reader := proc.Stdout()
	initID, raw, err := codec.NextRequest(MethodInitialize, InitializeParams{
		ClientInfo:   ClientInfo{Name: "fugue", Version: "0.1.0"},
		Capabilities: &InitializeCapabilities{ExperimentalAPI: true},
	})
	if err != nil {
		return nil, errcode.Wrap(errcode.Internal, "encode the codex listing initialize", err)
	}
	if err := writeListingLine(ctx, proc, raw); err != nil {
		return nil, err
	}
	if _, err := readListingResponse(ctx, codec, reader, initID); err != nil {
		return nil, err
	}
	if raw, err := codec.EncodeNotification(MethodInitialized, nil); err != nil {
		return nil, errcode.Wrap(errcode.Internal, "encode the codex listing initialized", err)
	} else if err := writeListingLine(ctx, proc, raw); err != nil {
		return nil, err
	}

	models := make([]vendor.Model, 0, 16)
	var cursor *string
	for page := 0; page < maxListingPages; page++ {
		id, raw, err := codec.NextRequest(MethodModelList, ModelListParams{Cursor: cursor})
		if err != nil {
			return nil, errcode.Wrap(errcode.Internal, "encode the codex model list request", err)
		}
		if err := writeListingLine(ctx, proc, raw); err != nil {
			return nil, err
		}
		frame, err := readListingResponse(ctx, codec, reader, id)
		if err != nil {
			return nil, err
		}
		var resp ModelListResponse
		if json.Unmarshal(frame.Result, &resp) != nil {
			return nil, errcode.New(errcode.Internal, "the codex model list answer is not the recorded shape")
		}
		for i := range resp.Data {
			model, keep := listingModel(&resp.Data[i])
			if keep {
				models = append(models, model)
			}
			if len(models) >= maxListingModels {
				return models, nil
			}
		}
		if resp.NextCursor == nil || *resp.NextCursor == "" {
			return models, nil
		}
		cursor = resp.NextCursor
	}
	return models, nil
}

// listingModel maps one vendor entry: hidden entries are dropped, and an
// entry without an identifier is ignored (untrusted data never invents a
// model).
func listingModel(entry *ModelEntry) (vendor.Model, bool) {
	if entry.Hidden {
		return vendor.Model{}, false
	}
	id := entry.ID
	if id == "" {
		id = entry.Model
	}
	if id == "" {
		return vendor.Model{}, false
	}
	label := entry.DisplayName
	if label == "" {
		label = id
	}
	return vendor.Model{ID: id, Label: label, IsDefault: entry.IsDefault}, true
}

// readListingResponse reads frames until the response with the given request
// id arrives. Notifications and frames of other requests are skipped; the
// listing carries no server requests worth relaying (no thread exists).
func readListingResponse(ctx context.Context, codec *Codec, reader *process.LineReader, id int64) (Frame, error) {
	want := strconv.FormatInt(id, 10)
	for {
		frame, err := codec.ReadFrame(reader)
		if err != nil {
			if ctx.Err() != nil {
				return Frame{}, vendor.ListingContextError("codex", ctx.Err())
			}
			return Frame{}, errcode.Wrap(errcode.Internal, "read the codex listing frame", err)
		}
		if frame.Kind != FrameResponse || frame.CanonicalID != want {
			continue
		}
		if frame.Error != nil {
			return Frame{}, errcode.Wrap(errcode.Internal, "the codex model list request failed", frame.Error)
		}
		return frame, nil
	}
}

func writeListingLine(_ context.Context, proc *process.Process, raw []byte) error {
	if err := proc.WriteLine(raw); err != nil {
		return errcode.Wrap(errcode.Internal, "write to the codex listing process", err)
	}
	return nil
}
