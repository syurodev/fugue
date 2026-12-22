package app

// The vendor model listing service (FUG-125): ListVendorModels answers from a
// per-(vendor, account) cache with a 10-minute TTL. A fresh cache returns at
// once; a stale or forced one returns the cached view and refreshes in the
// background (the client re-calls the RPC to pick the refresh up, since no
// vendors topic exists to announce it); an empty cache blocks on the listing.
// One listing runs per (vendor, account) at a time; concurrent callers share
// it. Unavailable states (not installed, logged out, unsupported, timeout,
// failed) are cached views under the same TTL, so a logged-out vendor is not
// probed on every menu open. Vendor output is untrusted data: logs carry only
// counts and durations, never a model description.

import (
	"context"
	"log/slog"
	"sync"
	"time"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/supervise"
	"github.com/syurodev/fugue/internal/vendor"
)

// VendorModelsTTL is how long one listing stays fresh.
const VendorModelsTTL = 10 * time.Minute

// The unavailable reasons of a model listing, as the Host API reports them.
const (
	ModelUnavailableNotInstalled = "not_installed"
	ModelUnavailableLoggedOut    = "logged_out"
	ModelUnavailableUnsupported  = "listing_unsupported"
	ModelUnavailableTimeout      = "timeout"
	ModelUnavailableFailed       = "failed"
)

// The vendor field of the listing log lines.
const logFieldVendor = "vendor"

// VendorModelView is one model of a vendor's own listing (FUG-125). ID and
// Label are vendor data passed through unmodified and never logged.
type VendorModelView struct {
	ID        string
	Label     string
	IsDefault bool
	// Efforts and EffortsKnown mirror vendor.Model: unknown means the vendor
	// capability applies.
	Efforts      []string
	EffortsKnown bool
}

// VendorModelsView is the safe answer of one model listing.
type VendorModelsView struct {
	Vendor    string
	AccountID string
	Models    []VendorModelView
	// UnavailableReason is empty when Models is the vendor's answer; one of
	// the ModelUnavailable constants otherwise.
	UnavailableReason string
	// Refreshing is true when the answer came from the cache and a fresh
	// listing is running; the client re-calls the RPC for its result.
	Refreshing bool
}

// vendorModelKey identifies one cached listing.
type vendorModelKey struct {
	vendor  string
	account string
}

type vendorModelsEntry struct {
	view      VendorModelsView
	fetchedAt time.Time
}

// vendorModelsFlight is the one in-flight listing of a key.
type vendorModelsFlight struct {
	done chan struct{}
	view VendorModelsView
}

// vendorModelsCache holds the listings and their in-flight refreshes.
type vendorModelsCache struct {
	clock   clock.Clock
	spawn   func(string, func(context.Context) error) *supervise.Task
	mu      sync.Mutex
	entries map[vendorModelKey]vendorModelsEntry
	flights map[vendorModelKey]*vendorModelsFlight
}

func newVendorModelsCache(clk clock.Clock, spawn func(string, func(context.Context) error) *supervise.Task) *vendorModelsCache {
	if clk == nil {
		clk = clock.Real{}
	}
	return &vendorModelsCache{
		clock:   clk,
		spawn:   spawn,
		entries: map[vendorModelKey]vendorModelsEntry{},
		flights: map[vendorModelKey]*vendorModelsFlight{},
	}
}

// ListModels answers the model listing of one vendor account. It is a read:
// the vault lock does not gate it and no payload is written.
func (s *VendorService) ListModels(ctx context.Context, principal, vendorName, accountID string, refresh bool) (VendorModelsView, error) {
	if err := authorizeVendor(principal); err != nil {
		return VendorModelsView{}, err
	}
	ad, err := s.adapterFor(vendorName)
	if err != nil {
		return VendorModelsView{}, err
	}
	home, err := s.homeFor(vendorName, accountID)
	if err != nil {
		return VendorModelsView{}, err
	}
	// The composition root wires the shared cache; a nil cache (direct test
	// literals) answers from a throwaway one instead of mutating the service.
	cache := s.models
	if cache == nil {
		cache = newVendorModelsCache(nil, nil)
	}
	return cache.view(ctx, vendorName, accountID, ad, home, refresh)
}

// homeFor resolves the account home; an unknown account is a client error.
func (s *VendorService) homeFor(vendorName, accountID string) (vendor.AccountHome, error) {
	if s.accounts == nil {
		return vendor.AccountHome{}, nil
	}
	home, ok := s.accounts.AccountHomeFor(vendorName, accountID)
	if !ok {
		return vendor.AccountHome{}, errcode.New(errcode.NotFound, "the vendor account is not registered")
	}
	return home, nil
}

// peek returns the cached view without waiting, starting a listing when there
// is none or it is stale.
func (c *vendorModelsCache) peek(ctx context.Context, vendorName, accountID string, ad vendor.Adapter, home vendor.AccountHome) (VendorModelsView, bool) {
	key := vendorModelKey{vendor: vendorName, account: accountID}
	c.mu.Lock()
	defer c.mu.Unlock()
	entry, has := c.entries[key]
	if c.flights[key] == nil && (!has || c.clock.Now().Sub(entry.fetchedAt) >= VendorModelsTTL) {
		c.startLocked(ctx, key, ad, home)
	}
	return entry.view, has
}

// view answers from the cache or runs (or joins) the listing.
func (c *vendorModelsCache) view(ctx context.Context, vendorName, accountID string, ad vendor.Adapter, home vendor.AccountHome, refresh bool) (VendorModelsView, error) {
	key := vendorModelKey{vendor: vendorName, account: accountID}

	c.mu.Lock()
	entry, has := c.entries[key]
	fresh := has && c.clock.Now().Sub(entry.fetchedAt) < VendorModelsTTL
	flight := c.flights[key]
	switch {
	case fresh && !refresh:
		c.mu.Unlock()
		return entry.view, nil
	case has:
		// A cached view exists: answer at once and make sure a refresh runs.
		if flight == nil {
			c.startLocked(ctx, key, ad, home)
		}
		view := entry.view
		view.Refreshing = true
		c.mu.Unlock()
		return view, nil
	default:
		// Nothing cached: block on the listing, joining one already running.
		if flight == nil {
			c.startLocked(ctx, key, ad, home)
			flight = c.flights[key]
		}
	}
	c.mu.Unlock()

	select {
	case <-flight.done:
		return flight.view, nil
	case <-ctx.Done():
		return VendorModelsView{}, errcode.Wrap(errcode.Canceled, "the vendor model listing is still running", ctx.Err())
	}
}

// startLocked launches the one listing of the key. It outlives the caller:
// the listing runs detached from the RPC context, bounded by the adapter's
// own timeouts, and stops with the host through the task spawner.
func (c *vendorModelsCache) startLocked(ctx context.Context, key vendorModelKey, ad vendor.Adapter, home vendor.AccountHome) {
	flight := &vendorModelsFlight{done: make(chan struct{})}
	c.flights[key] = flight
	run := func(taskCtx context.Context) error {
		flight.view = c.listing(taskCtx, key, ad, home)
		c.mu.Lock()
		delete(c.flights, key)
		c.entries[key] = vendorModelsEntry{view: flight.view, fetchedAt: c.clock.Now()}
		c.mu.Unlock()
		close(flight.done)
		return nil
	}
	if c.spawn == nil {
		supervise.Go(context.WithoutCancel(ctx), "app.vendor-models", run)
		return
	}
	c.spawn("app.vendor-models", run)
}

// listing probes the vendor and runs its listing surface, mapping every
// failure onto an unavailable reason. Unavailable states are answered as
// views, not errors: the caller asked what the menu can offer.
func (c *vendorModelsCache) listing(ctx context.Context, key vendorModelKey, ad vendor.Adapter, home vendor.AccountHome) VendorModelsView {
	started := c.clock.Now()
	unavailable := func(reason string) VendorModelsView {
		c.logListing(ctx, key, reason, 0, started)
		return VendorModelsView{Vendor: key.vendor, AccountID: key.account, UnavailableReason: reason}
	}
	probe, err := ad.Probe(ctx, home)
	if err != nil {
		if errcode.CodeOf(err) == errcode.NotFound {
			return unavailable(ModelUnavailableNotInstalled)
		}
		return unavailable(ModelUnavailableFailed)
	}
	if probe.Login == vendor.LoginMissing {
		return unavailable(ModelUnavailableLoggedOut)
	}
	if !probe.Capability.ModelList {
		return unavailable(ModelUnavailableUnsupported)
	}
	lister, ok := ad.(vendor.ModelLister)
	if !ok {
		return unavailable(ModelUnavailableUnsupported)
	}
	models, err := lister.ListModels(ctx, home)
	if err != nil {
		if errcode.CodeOf(err) == errcode.NotFound {
			return unavailable(ModelUnavailableNotInstalled)
		}
		if errcode.CodeOf(err) == errcode.DeadlineExceeded {
			return unavailable(ModelUnavailableTimeout)
		}
		return unavailable(ModelUnavailableFailed)
	}
	view := VendorModelsView{Vendor: key.vendor, AccountID: key.account, Models: make([]VendorModelView, 0, len(models))}
	for i := range models {
		view.Models = append(view.Models, VendorModelView{
			ID: models[i].ID, Label: models[i].Label, IsDefault: models[i].IsDefault,
			Efforts: models[i].Efforts, EffortsKnown: models[i].EffortsKnown,
		})
	}
	c.logListing(ctx, key, "", len(view.Models), started)
	return view
}

// logListing carries the only listing telemetry: the unavailable reason or
// the model count and the duration. Never a model id or description.
func (c *vendorModelsCache) logListing(ctx context.Context, key vendorModelKey, reason string, count int, started time.Time) {
	args := []any{
		logFieldVendor, key.vendor,
		"account_id", key.account,
		"duration_ms", c.clock.Now().Sub(started).Milliseconds(),
	}
	if reason != "" {
		args = append(args, "unavailable_reason", reason)
		slog.InfoContext(ctx, "vendor model listing unavailable", args...)
		return
	}
	args = append(args, "model_count", count)
	slog.InfoContext(ctx, "vendor model listing completed", args...)
}
