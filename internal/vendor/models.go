package vendor

// The model-listing port (FUG-125): a vendor's selectable models come from the
// vendor's own listing surface, run in a short-lived process that is never a
// session — no transcript, no session identity env, no vendor_trace file
// (vendor-runtime §6).

import (
	"context"
	"errors"
	"os"
	"path/filepath"
	"time"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/ids"
	"github.com/syurodev/fugue/internal/process"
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

// SpawnListingError classifies a listing spawn failure: a missing binary is
// the not_installed reason, an unexecutable one is permission denied, and
// anything else stays internal. Nothing from the vendor passes through.
func SpawnListingError(vendorName string, err error) error {
	switch {
	case errors.Is(err, process.ErrBinaryNotFound):
		return errcode.Wrap(errcode.NotFound, "spawn the "+vendorName+" listing process", err)
	case errors.Is(err, process.ErrNotExecutable):
		return errcode.Wrap(errcode.PermissionDenied, "spawn the "+vendorName+" listing process", err)
	default:
		return errcode.Wrap(errcode.Internal, "spawn the "+vendorName+" listing process", err)
	}
}

// ListingContextError maps a listing context end onto its typed error.
func ListingContextError(vendorName string, err error) error {
	if errors.Is(err, context.DeadlineExceeded) {
		return errcode.Wrap(errcode.DeadlineExceeded, "the "+vendorName+" model listing timed out", err)
	}
	return errcode.Wrap(errcode.Canceled, "the "+vendorName+" model listing was canceled", err)
}
