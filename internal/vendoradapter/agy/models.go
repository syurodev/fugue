package agy

// The model listing (FUG-125): agy's own `agy models` subcommand answers a
// tab-separated `id<TAB>display name` line per model on stdout (measured
// 2026-11-29 on 1.5.14). It creates no session and writes no conversation:
// the only files it touches are the CLI's own diagnostics. The surface
// declares no default marker, so no entry carries one; the session's model
// stays the source of the composer's check.

import (
	"context"
	"errors"
	"strings"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/vendor"
)

// maxListingModels bounds the vendor's untrusted list: a listing is for a
// menu, not for a catalog dump.
const maxListingModels = 1024

// ListModels runs one `agy models` listing in a neutral directory
// (vendor-runtime §6, FUG-125). The process is never a session; only counts
// are logged, never a model description.
func (a *Adapter) ListModels(ctx context.Context, home vendor.AccountHome) ([]vendor.Model, error) {
	path, err := vendor.ResolveBinary(DefaultBinary, a.Binary)
	if err != nil {
		return nil, errcode.Wrap(errcode.CodeOf(err), "resolve agy binary", err)
	}
	dir, err := vendor.PrepareListingDir(a.ListingDir)
	if err != nil {
		return nil, errcode.Wrap(errcode.CodeOf(err), "agy listing directory", err)
	}
	res, err := vendor.RunListingCommand(ctx, DefaultBinary, path, []string{"models"}, ProbeEnv(a.HostEnv, home), dir, vendor.ListingTimeoutOr(a.ListingTimeout))
	if err != nil {
		if ctxErr := ctx.Err(); ctxErr != nil {
			if errors.Is(ctxErr, context.DeadlineExceeded) {
				return nil, errcode.Wrap(errcode.DeadlineExceeded, "the agy model listing timed out", ctxErr)
			}
			return nil, errcode.Wrap(errcode.Canceled, "the agy model listing was canceled", ctxErr)
		}
		return nil, errcode.Wrap(errcode.CodeOf(err), "run the agy model listing", err)
	}
	if !res.Ran || res.ExitCode != 0 {
		return nil, errcode.New(errcode.Internal, "the agy model listing ended without a list")
	}
	return parseListing(res.Stdout), nil
}

// parseListing reads the tab-separated rows; a line without the separator is
// not a model row and is skipped (the CLI's status lines print elsewhere).
func parseListing(stdout string) []vendor.Model {
	models := make([]vendor.Model, 0, 32)
	for _, line := range strings.Split(stdout, "\n") {
		id, label, found := strings.Cut(line, "\t")
		if !found || id == "" || len(models) >= maxListingModels {
			continue
		}
		models = append(models, vendor.Model{ID: id, Label: strings.TrimSpace(label)})
	}
	return models
}
