package app

// The model listing service over fake adapters (FUG-125): the cache TTL and
// the stale-while-refresh behaviour on a fake clock, one listing per
// (vendor, account) shared across concurrent callers, and every unavailable
// reason mapped from the probe or the listing.

import (
	"context"
	"errors"
	"reflect"
	"sync"
	"sync/atomic"
	"testing"
	"time"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/supervise"
	"github.com/syurodev/fugue/internal/vendor"
)

func listingTestEpoch() time.Time {
	return time.Date(2026, 11, 29, 12, 0, 0, 0, time.UTC)
}

// errListingBoom is the static cause behind the scripted listing failure; it
// is wrapped, never constructed, at the call site.
var errListingBoom = errors.New("injected listing failure")

// listingAdapter is a fake adapter whose probe and listing a test controls.
type listingAdapter struct {
	actorTestAdapter
	probe    vendor.Probe
	probeErr error
	models   func(int) []vendor.Model
	listErr  error
	// gate blocks every listing until the test closes it.
	gate chan struct{}
	// started, when set, closes once the first listing reaches the gate.
	started   chan struct{}
	startOnce sync.Once

	probes      atomic.Int32
	listingRuns atomic.Int32
}

func (a *listingAdapter) Probe(context.Context, vendor.AccountHome) (vendor.Probe, error) {
	a.probes.Add(1)
	if a.probeErr != nil {
		return vendor.Probe{}, a.probeErr
	}
	// Defaults for tests that only care about the listing: a logged-in
	// vendor whose capability declares the model list.
	probe := a.probe
	if probe.Login == "" {
		probe.Login = vendor.LoginActive
	}
	if reflect.ValueOf(probe.Capability).IsZero() {
		probe.Capability = vendor.Capability{ModelList: true}
	}
	return probe, nil
}

func (a *listingAdapter) ListModels(context.Context, vendor.AccountHome) ([]vendor.Model, error) {
	a.listingRuns.Add(1)
	if a.started != nil {
		a.startOnce.Do(func() { close(a.started) })
	}
	if a.gate != nil {
		<-a.gate
	}
	if a.listErr != nil {
		return nil, a.listErr
	}
	if a.models == nil {
		return []vendor.Model{{ID: "m-1", Label: "One", IsDefault: true}, {ID: "m-2", Label: "Two"}}, nil
	}
	return a.models(int(a.listingRuns.Load())), nil
}

// recordingSpawner records every spawned task and runs it on its own
// supervised goroutine, like the host's goTask; the WaitGroup closes after
// each task returns, so a test awaits a background refresh deterministically.
func recordingSpawner() (func(string, func(context.Context) error) *supervise.Task, *sync.WaitGroup) {
	var wg sync.WaitGroup
	return func(name string, fn func(context.Context) error) *supervise.Task {
		wg.Add(1)
		return supervise.Go(context.Background(), name, func(ctx context.Context) error {
			defer wg.Done()
			return fn(ctx)
		})
	}, &wg
}

func listingService(clk clock.Clock, adapters map[string]vendor.Adapter, spawn func(string, func(context.Context) error) *supervise.Task) *VendorService {
	return &VendorService{
		adapters: adapters,
		accounts: vendor.NewAccounts(clk, []vendor.AccountVendor{{Name: VendorClaude, DirectQuota: true}}),
		models:   newVendorModelsCache(clk, spawn),
	}
}

// awaitListing waits for every background listing to finish, bounded by a
// watchdog that fails the test instead of hanging it.
func awaitListing(t *testing.T, wg *sync.WaitGroup) {
	t.Helper()
	done := make(chan struct{})
	supervise.Go(context.Background(), "test.listing-watchdog", func(context.Context) error {
		wg.Wait()
		close(done)
		return nil
	})
	watchdog, cancel := context.WithTimeout(t.Context(), 5*time.Second)
	defer cancel()
	select {
	case <-done:
	case <-watchdog.Done():
		t.Fatal("the background listing never finished")
	}
}

func TestListModelsBlocksOnTheFirstListingAndCaches(t *testing.T) {
	t.Parallel()
	clk := clock.NewFake(listingTestEpoch())
	ad := &listingAdapter{}
	spawn, wg := recordingSpawner()
	svc := listingService(clk, map[string]vendor.Adapter{VendorClaude: ad}, spawn)

	view, err := svc.ListModels(t.Context(), string(KindApp), VendorClaude, "", false)
	if err != nil {
		t.Fatal(err)
	}
	awaitListing(t, wg)
	assertListingView(t, &view, 2, false, "m-1")

	// A fresh cache answers again without touching the vendor.
	view, err = svc.ListModels(t.Context(), string(KindApp), VendorClaude, "", false)
	if err != nil {
		t.Fatal(err)
	}
	assertListingView(t, &view, 2, false, "m-1")
	if ad.listingRuns.Load() != 1 || ad.probes.Load() != 1 {
		t.Fatalf("runs = %d probes = %d, want the cache to serve the second call", ad.listingRuns.Load(), ad.probes.Load())
	}
}

func TestListModelsStaleCacheAnswersAtOnceAndRefreshesInBackground(t *testing.T) {
	t.Parallel()
	clk := clock.NewFake(listingTestEpoch())
	ad := &listingAdapter{models: func(run int) []vendor.Model {
		if run == 1 {
			return []vendor.Model{{ID: "m-old", Label: "Old"}}
		}
		return []vendor.Model{{ID: "m-new", Label: "New"}}
	}}
	spawn, wg := recordingSpawner()
	svc := listingService(clk, map[string]vendor.Adapter{VendorClaude: ad}, spawn)

	if _, err := svc.ListModels(t.Context(), string(KindApp), VendorClaude, "", false); err != nil {
		t.Fatal(err)
	}
	awaitListing(t, wg)

	clk.Advance(VendorModelsTTL + time.Minute)
	view, err := svc.ListModels(t.Context(), string(KindApp), VendorClaude, "", false)
	if err != nil {
		t.Fatal(err)
	}
	assertListingView(t, &view, 1, true, "m-old")
	awaitListing(t, wg)

	view, err = svc.ListModels(t.Context(), string(KindApp), VendorClaude, "", false)
	if err != nil {
		t.Fatal(err)
	}
	assertListingView(t, &view, 1, false, "m-new")
	if ad.listingRuns.Load() != 2 {
		t.Fatalf("runs = %d, want the background refresh to have listed once more", ad.listingRuns.Load())
	}
}

// assertListingView pins one model answer: the count, the refresh flag and
// the first model's id.
func assertListingView(t *testing.T, view *VendorModelsView, wantCount int, wantRefreshing bool, wantFirstID string) {
	t.Helper()
	if view.UnavailableReason != "" || view.Refreshing != wantRefreshing || len(view.Models) != wantCount {
		t.Fatalf("view = %+v, want %d models refreshing=%v reason=%q", *view, wantCount, wantRefreshing, view.UnavailableReason)
	}
	if view.Models[0].ID != wantFirstID {
		t.Fatalf("models[0] = %+v, want %q", view.Models[0], wantFirstID)
	}
}

func TestListModelsRefreshFlagForcesOneListing(t *testing.T) {
	t.Parallel()
	clk := clock.NewFake(listingTestEpoch())
	ad := &listingAdapter{}
	spawn, wg := recordingSpawner()
	svc := listingService(clk, map[string]vendor.Adapter{VendorClaude: ad}, spawn)

	if _, err := svc.ListModels(t.Context(), string(KindApp), VendorClaude, "", false); err != nil {
		t.Fatal(err)
	}
	awaitListing(t, wg)

	// Fresh cache, but the caller forces one listing: the cached view
	// answers at once and the forced listing runs in the background.
	view, err := svc.ListModels(t.Context(), string(KindApp), VendorClaude, "", true)
	if err != nil {
		t.Fatal(err)
	}
	if !view.Refreshing || view.UnavailableReason != "" {
		t.Fatalf("forced view = %+v, want the refresh flag", view)
	}
	awaitListing(t, wg)
	if ad.listingRuns.Load() != 2 {
		t.Fatalf("runs = %d, want the forced listing", ad.listingRuns.Load())
	}
}

func TestListModelsConcurrentCallsShareOneListing(t *testing.T) {
	t.Parallel()
	clk := clock.NewFake(listingTestEpoch())
	ad := &listingAdapter{gate: make(chan struct{}), started: make(chan struct{})}
	spawn, wg := recordingSpawner()
	svc := listingService(clk, map[string]vendor.Adapter{VendorClaude: ad}, spawn)

	const callers = 4
	results := make(chan VendorModelsView, callers)
	errs := make(chan error, callers)
	var group sync.WaitGroup
	for range callers {
		group.Go(func() {
			view, err := svc.ListModels(t.Context(), string(KindApp), VendorClaude, "", false)
			errs <- err
			results <- view
		})
	}
	// The listing is held at the gate: a caller either joins that one
	// flight or, arriving after it lands, reads the fresh cache. Neither
	// path may start a second listing.
	watchdog, cancel := context.WithTimeout(t.Context(), 5*time.Second)
	defer cancel()
	select {
	case <-ad.started:
	case <-watchdog.Done():
		t.Fatal("the shared listing never started")
	}
	close(ad.gate)
	group.Wait()
	for range callers {
		if err := <-errs; err != nil {
			t.Fatal(err)
		}
		view := <-results
		assertListingView(t, &view, 2, false, "m-1")
	}
	awaitListing(t, wg)
	if ad.listingRuns.Load() != 1 || ad.probes.Load() != 1 {
		t.Fatalf("runs = %d probes = %d, want exactly one shared listing", ad.listingRuns.Load(), ad.probes.Load())
	}
}

// noListerAdapter satisfies vendor.Adapter but not vendor.ModelLister: the
// port check answers listing_unsupported after the capability gate passed.
type noListerAdapter struct {
	actorTestAdapter
}

func (a noListerAdapter) Probe(context.Context, vendor.AccountHome) (vendor.Probe, error) {
	return vendor.Probe{Login: vendor.LoginActive, Capability: vendor.Capability{ModelList: true}}, nil
}

func TestListModelsUnavailableReasons(t *testing.T) {
	t.Parallel()
	clk := clock.NewFake(listingTestEpoch())
	tests := []struct {
		name    string
		adapter vendor.Adapter
		want    string
	}{
		{
			name:    "probe not found",
			adapter: &listingAdapter{probeErr: errcode.New(errcode.NotFound, "claude binary not found")},
			want:    ModelUnavailableNotInstalled,
		},
		{
			name:    "logged out",
			adapter: &listingAdapter{probe: vendor.Probe{Login: vendor.LoginMissing, Capability: vendor.Capability{ModelList: true}}},
			want:    ModelUnavailableLoggedOut,
		},
		{
			name:    "capability says no model list",
			adapter: &listingAdapter{probe: vendor.Probe{Login: vendor.LoginActive, Capability: vendor.Capability{Steer: true}}},
			want:    ModelUnavailableUnsupported,
		},
		{
			name:    "listing times out",
			adapter: &listingAdapter{probe: vendor.Probe{Login: vendor.LoginActive, Capability: vendor.Capability{ModelList: true}}, listErr: errcode.New(errcode.DeadlineExceeded, "listing timed out")},
			want:    ModelUnavailableTimeout,
		},
		{
			name:    "listing fails",
			adapter: &listingAdapter{probe: vendor.Probe{Login: vendor.LoginActive, Capability: vendor.Capability{ModelList: true}}, listErr: errListingBoom},
			want:    ModelUnavailableFailed,
		},
		{
			name:    "adapter without the listing port",
			adapter: noListerAdapter{},
			want:    ModelUnavailableUnsupported,
		},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			t.Parallel()
			spawn, wg := recordingSpawner()
			svc := listingService(clk, map[string]vendor.Adapter{VendorClaude: tt.adapter}, spawn)
			view, err := svc.ListModels(t.Context(), string(KindApp), VendorClaude, "", false)
			if err != nil {
				t.Fatal(err)
			}
			awaitListing(t, wg)
			if view.UnavailableReason != tt.want || len(view.Models) != 0 {
				t.Fatalf("view = %+v, want reason %q", view, tt.want)
			}
		})
	}
}

func TestListModelsCachesUnavailableStatesToo(t *testing.T) {
	t.Parallel()
	clk := clock.NewFake(listingTestEpoch())
	ad := &listingAdapter{probe: vendor.Probe{Login: vendor.LoginMissing, Capability: vendor.Capability{ModelList: true}}}
	spawn, wg := recordingSpawner()
	svc := listingService(clk, map[string]vendor.Adapter{VendorClaude: ad}, spawn)

	view, err := svc.ListModels(t.Context(), string(KindApp), VendorClaude, "", false)
	if err != nil {
		t.Fatal(err)
	}
	awaitListing(t, wg)
	if view.UnavailableReason != ModelUnavailableLoggedOut {
		t.Fatalf("view = %+v", view)
	}

	// The logged-out state is cached: no further probe until the TTL passes.
	if _, err = svc.ListModels(t.Context(), string(KindApp), VendorClaude, "", false); err != nil {
		t.Fatal(err)
	}
	awaitListing(t, wg)
	if ad.probes.Load() != 1 {
		t.Fatalf("probes = %d, want the cached unavailable state to serve the second call", ad.probes.Load())
	}

	// refresh=true forces the probe again.
	if _, err = svc.ListModels(t.Context(), string(KindApp), VendorClaude, "", true); err != nil {
		t.Fatal(err)
	}
	awaitListing(t, wg)
	if ad.probes.Load() != 2 {
		t.Fatalf("probes = %d, want the forced refresh to probe once more", ad.probes.Load())
	}
}

func TestListModelsUnknownAccountIsTyped(t *testing.T) {
	t.Parallel()
	clk := clock.NewFake(listingTestEpoch())
	svc := listingService(clk, map[string]vendor.Adapter{VendorClaude: &listingAdapter{}}, nil)

	_, err := svc.ListModels(t.Context(), string(KindApp), VendorClaude, "ghost", false)
	if errcode.CodeOf(err) != errcode.NotFound {
		t.Fatalf("error = %v, want the typed not-found for an unregistered account", err)
	}
}

func TestListModelsRejectsNonLocalPrincipals(t *testing.T) {
	t.Parallel()
	clk := clock.NewFake(listingTestEpoch())
	svc := listingService(clk, map[string]vendor.Adapter{VendorClaude: &listingAdapter{}}, nil)

	_, err := svc.ListModels(t.Context(), "session:elsewhere", VendorClaude, "", false)
	if errcode.CodeOf(err) != errcode.PermissionDenied {
		t.Fatalf("error = %v, want the typed permission denial", err)
	}
}

// ctxBoundAdapter's listing runs until its context ends, like a vendor process
// that never answers.
type ctxBoundAdapter struct {
	listingAdapter
	stopped atomic.Bool
}

func (a *ctxBoundAdapter) ListModels(ctx context.Context, _ vendor.AccountHome) ([]vendor.Model, error) {
	a.startOnce.Do(func() { close(a.started) })
	<-ctx.Done()
	a.stopped.Store(true)
	return nil, errcode.Wrap(errcode.Canceled, "listing stopped", ctx.Err())
}

// TestDetachedListingStopsWhenTheHostCloses pins FUG-405: a listing that
// outlives its caller runs under the host's task spawner, so closing the host
// stops it and waiting on the spawned tasks joins it.
func TestDetachedListingStopsWhenTheHostCloses(t *testing.T) {
	t.Parallel()
	clk := clock.NewFake(listingTestEpoch())
	ad := &ctxBoundAdapter{listingAdapter: listingAdapter{started: make(chan struct{})}}
	host, closeHost := context.WithCancel(context.Background())
	var wg sync.WaitGroup
	spawn := func(name string, fn func(context.Context) error) *supervise.Task {
		wg.Add(1)
		return supervise.Go(host, name, func(ctx context.Context) error {
			defer wg.Done()
			return fn(ctx)
		})
	}
	svc := listingService(clk, map[string]vendor.Adapter{VendorClaude: ad}, spawn)

	caller, cancelCall := context.WithCancel(t.Context())
	errc := make(chan error, 1)
	supervise.Go(context.Background(), "test.listing-caller", func(context.Context) error {
		_, err := svc.ListModels(caller, string(KindApp), VendorClaude, "", false)
		errc <- err
		return nil
	})
	<-ad.started
	cancelCall()
	if err := <-errc; errcode.CodeOf(err) != errcode.Canceled {
		t.Fatalf("a caller that gave up got %v, want canceled", err)
	}
	if ad.stopped.Load() {
		t.Fatal("the detached listing must outlive its caller")
	}

	closeHost()
	awaitListing(t, &wg)
	if !ad.stopped.Load() {
		t.Fatal("closing the host must stop the detached listing")
	}
}
