package vendor

// The model-listing port (FUG-125): a vendor's selectable models come from the
// vendor's own listing surface, run in a short-lived process that is never a
// session — no transcript, no session identity env, no vendor_trace file
// (vendor-runtime §6).

import (
	"context"
	"os"
	"path/filepath"
	"time"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/ids"
	"github.com/syurodev/fugue/internal/platform/supervise"
)

// Model is one selectable model of a vendor's own listing (FUG-125). ID and
// Label are vendor data: untrusted content the host passes through and never
// logs beyond counts.
type Model struct {
	// ID is the model identifier the vendor accepts in a session profile.
	ID string
	// Label is the vendor's display name for the model.
	Label string
	// IsDefault marks the vendor's own default entry, when the surface
	// declares one.
	IsDefault bool
	// Efforts are the effort levels the listing says this model offers, in
	// the vendor's order, already restricted to Fugue's own set and capped
	// (NormalizeEfforts). Meaningful only when EffortsKnown.
	Efforts []string
	// EffortsKnown reports that the listing said something about effort for
	// this model. False means "use the vendor capability" (older CLIs); an
	// empty Efforts with EffortsKnown means the model offers no effort.
	EffortsKnown bool
}

// maxModelEfforts caps the effort list of one model: Fugue's set has five
// levels, so a longer vendor list is padding or abuse.
const maxModelEfforts = 8

// EffortsOf is the single mapping from a vendor's untrusted effort list to a
// Model's effort fields: known says whether the listing spoke about effort.
func EffortsOf(known bool, raw []string) (efforts []string, isKnown bool) {
	if !known {
		return nil, false
	}
	return NormalizeEfforts(raw), true
}

// NormalizeEfforts keeps only levels in Fugue's effort set (the same set as
// teams.IsValidEffort), drops duplicates and caps the result. Vendor data is
// untrusted: an unknown level is dropped, never shown or passed on.
func NormalizeEfforts(raw []string) []string {
	out := make([]string, 0, len(raw))
	for _, level := range raw {
		if !isKnownEffort(level) || containsString(out, level) {
			continue
		}
		out = append(out, level)
		if len(out) >= maxModelEfforts {
			break
		}
	}
	return out
}

func isKnownEffort(level string) bool {
	switch level {
	case "low", "medium", "high", "xhigh", "max":
		return true
	default:
		return false
	}
}

func containsString(list []string, want string) bool {
	for _, item := range list {
		if item == want {
			return true
		}
	}
	return false
}

// ModelLister is the port of an adapter that can list the vendor's selectable
// models. The adapter owns the vendor surface and the listing argv; the
// composition root gives every adapter a neutral listing directory under the
// data dir (WithListingDir), so no project .mcp.json or CLAUDE.md of a
// workspace is read. A listing never carries a session token and its process
// is stopped on timeout or cancel.
type ModelLister interface {
	// ListModels runs one listing and returns the vendor's models.
	ListModels(ctx context.Context, home AccountHome) ([]Model, error)
}

// DefaultListingTimeout bounds one listing process, so a vendor CLI that
// stalls leaves the menu with a typed timeout instead of hanging a call.
const DefaultListingTimeout = 15 * time.Second

// ListingOutputLimit caps each stream of a listing process. A model list is a
// few dozen short lines; anything past the cap is not a listing.
const ListingOutputLimit = 64 << 10

// RunListingCommand runs `<path> <args...>` once in dir with the filtered
// environment and the listing bounds. It is for the CLI's own listing
// commands (FUG-125): the host reads what the CLI prints, never a credential
// file. Output is untrusted data.
func RunListingCommand(ctx context.Context, vendorName, path string, args, env []string, dir string, timeout time.Duration) (CommandResult, error) {
	return runBounded(ctx, vendorName, path, args, env, dir, timeout, ListingOutputLimit, "model listing")
}

// ListingProcessID generates the identity of one listing process, used for
// containment naming and logs. It is never a session id: a listing has no
// session, so nothing may record it as one.
func ListingProcessID(idGen ids.Generator, clk clock.Clock) (string, error) {
	if idGen != nil {
		if id, err := idGen.NewID(); err == nil {
			return "listing-" + id, nil
		}
	}
	if clk == nil {
		clk = clock.Real{}
	}
	id, err := ids.NewUUIDv7(clk, ids.CryptoRandom{}).NewID()
	if err != nil {
		return "", errcode.Wrap(errcode.Internal, "generate listing process identity", err)
	}
	return "listing-" + id, nil
}

// PrepareListingDir validates and creates (0700) the neutral listing
// directory of one adapter. It fails closed when nothing is configured: a
// listing never runs in a workspace directory.
func PrepareListingDir(dir string) (string, error) {
	if !filepath.IsAbs(dir) {
		return "", errcode.New(errcode.FailedPrecondition, "the vendor listing directory is not configured")
	}
	if err := os.MkdirAll(filepath.Clean(dir), 0o700); err != nil {
		return "", errcode.Wrap(errcode.Internal, "create the vendor listing directory", err)
	}
	return filepath.Clean(dir), nil
}

// ListingTimeoutOr returns the adapter's listing timeout, or the default when
// unset.
func ListingTimeoutOr(d time.Duration) time.Duration {
	if d > 0 {
		return d
	}
	return DefaultListingTimeout
}

// StopListingOnDone runs stop once ctx is done, in a supervised goroutine, and
// returns a release that ends the watch and waits for that goroutine, so a
// listing never returns while its stop is still running (FUG-405). Call release
// on every exit path of the listing; stop runs at most once.
func StopListingOnDone(ctx context.Context, name string, stop func()) (release func()) {
	finished := make(chan struct{})
	task := supervise.Go(context.WithoutCancel(ctx), name, func(taskCtx context.Context) error {
		select {
		case <-ctx.Done():
			stop()
		case <-finished:
		case <-taskCtx.Done():
		}
		return nil
	})
	return func() {
		close(finished)
		<-task.Done()
	}
}
