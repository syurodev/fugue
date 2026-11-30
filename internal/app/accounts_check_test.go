package app

import (
	"context"
	"sync"
	"sync/atomic"
	"testing"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/supervise"
	"github.com/syurodev/fugue/internal/testutil"
	"github.com/syurodev/fugue/internal/vendor"
)

// checkAdapter answers Probe from a function, so a test scripts one vendor's
// check without a CLI.
type checkAdapter struct {
	vendor.Adapter
	probe func(context.Context) (vendor.Probe, error)
}

func (a checkAdapter) Probe(ctx context.Context, _ vendor.AccountHome) (vendor.Probe, error) {
	return a.probe(ctx)
}

func loggedIn(context.Context) (vendor.Probe, error) {
	return vendor.Probe{Login: vendor.LoginActive}, nil
}

func newCheckService(t *testing.T, adapters map[string]vendor.Adapter) (*AccountsService, *vendor.Accounts) {
	t.Helper()
	f := newHubOnlyFixture(t)
	names := make([]vendor.AccountVendor, 0, len(adapters))
	for name := range adapters {
		names = append(names, vendor.AccountVendor{Name: name, DirectQuota: true})
	}
	accounts := vendor.NewAccounts(f.clock, names)
	svc, err := newAccountsService(accounts, &VendorService{accounts: accounts, adapters: adapters}, f.hub, accountsServiceDeps{})
	if err != nil {
		t.Fatal(err)
	}
	return svc, accounts
}

func TestAccountsCheckMissingCLIIsNotInstalledForThatVendorOnly(t *testing.T) {
	t.Parallel()
	svc, _ := newCheckService(t, map[string]vendor.Adapter{
		"va": checkAdapter{probe: loggedIn},
		"vb": checkAdapter{probe: func(context.Context) (vendor.Probe, error) {
			return vendor.Probe{}, errcode.New(errcode.NotFound, "vb binary not found")
		}},
		"vc": checkAdapter{probe: func(context.Context) (vendor.Probe, error) {
			return vendor.Probe{Login: vendor.LoginMissing}, nil
		}},
	})
	checks, views, err := svc.Check(t.Context(), string(KindApp), nil)
	if err != nil {
		t.Fatal(err)
	}
	outcome := map[string]string{}
	for _, c := range checks {
		outcome[c.Vendor] = c.Outcome
	}
	want := map[string]string{"va": CheckOK, "vb": CheckNotInstalled, "vc": CheckOK}
	for name, w := range want {
		if outcome[name] != w {
			t.Errorf("outcome[%s] = %q, want %q", name, outcome[name], w)
		}
	}
	assertCheckedViews(t, views)
}

func assertCheckedViews(t *testing.T, views []AccountView) {
	t.Helper()
	byVendor := map[string]AccountView{}
	for i := range views {
		byVendor[views[i].Vendor] = views[i]
	}
	if got := byVendor["vb"]; got.CLI != string(vendor.CLIMissing) || got.CheckedAt == "" || got.State == string(vendor.AccountOK) {
		t.Errorf("vb view = %+v, want a missing CLI with a check time and not ok", got)
	}
	if got := byVendor["va"]; got.State != string(vendor.AccountOK) || got.Login != string(vendor.LoginActive) || got.CLI != string(vendor.CLIInstalled) {
		t.Errorf("va view = %+v, want ok and logged in", got)
	}
	if got := byVendor["vc"]; got.State != string(vendor.AccountNeedsLogin) {
		t.Errorf("vc view = %+v, want needs_login", got)
	}
}

func TestAccountsCheckTimedOutKeepsTheLastKnownState(t *testing.T) {
	t.Parallel()
	var timedOut atomic.Bool
	svc, accounts := newCheckService(t, map[string]vendor.Adapter{
		"va": checkAdapter{probe: func(context.Context) (vendor.Probe, error) {
			if timedOut.Load() {
				return vendor.Probe{}, errcode.New(errcode.DeadlineExceeded, "va status probe timed out")
			}
			return vendor.Probe{Login: vendor.LoginActive}, nil
		}},
	})
	if _, _, err := svc.Check(t.Context(), string(KindApp), []string{"va"}); err != nil {
		t.Fatal(err)
	}
	first, _ := accounts.Account("va")
	timedOut.Store(true)
	checks, views, err := svc.Check(t.Context(), string(KindApp), []string{"va"})
	if err != nil {
		t.Fatalf("a timed-out check must not fail the call: %v", err)
	}
	if len(checks) != 1 || checks[0].Outcome != CheckTimedOut {
		t.Fatalf("checks = %+v, want one timed_out", checks)
	}
	got := views[0]
	if got.CheckOutcome != CheckTimedOut {
		t.Errorf("check_outcome = %q, want timed_out", got.CheckOutcome)
	}
	if !got.CheckFailed || got.Login != string(vendor.LoginActive) || got.State != string(vendor.AccountOK) {
		t.Errorf("view = %+v, want the last known logged-in state kept and the check marked failed", got)
	}
	if want := first.CheckedAt.UTC().Format("2006-01-02T15:04:05Z07:00"); got.CheckedAt != want {
		t.Errorf("checked_at = %q, want the last good check %q", got.CheckedAt, want)
	}
}

func TestAccountsCheckRunsVendorsInParallel(t *testing.T) {
	t.Parallel()
	const n = 3
	var entered atomic.Int32
	release := make(chan struct{})
	var once sync.Once
	blocking := checkAdapter{probe: func(context.Context) (vendor.Probe, error) {
		entered.Add(1)
		<-release
		return vendor.Probe{Login: vendor.LoginActive}, nil
	}}
	svc, _ := newCheckService(t, map[string]vendor.Adapter{"va": blocking, "vb": blocking, "vc": blocking})
	t.Cleanup(func() { once.Do(func() { close(release) }) })
	task := supervise.Go(t.Context(), "test.check_accounts", func(ctx context.Context) error {
		_, _, err := svc.Check(ctx, string(KindApp), nil)
		return err
	})
	// Every probe is inside Probe at once, so none waits for another.
	if err := testutil.WaitFor(t.Context(), "all probes entered", func() bool { return entered.Load() == n }); err != nil {
		t.Fatal(err)
	}
	once.Do(func() { close(release) })
	if err := task.Wait(); err != nil {
		t.Fatal(err)
	}
}

func TestAccountsCheckRefusesUnknownVendorAndNonLocalPrincipal(t *testing.T) {
	t.Parallel()
	svc, _ := newCheckService(t, map[string]vendor.Adapter{"va": checkAdapter{probe: loggedIn}})
	if _, _, err := svc.Check(t.Context(), string(KindApp), []string{"unregistered_vendor"}); errcode.CodeOf(err) != errcode.InvalidArgument {
		t.Errorf("unknown vendor error = %v, want invalid argument", err)
	}
	if _, _, err := svc.Check(t.Context(), PrincipalSession, nil); errcode.CodeOf(err) != errcode.PermissionDenied {
		t.Errorf("non-local principal error = %v, want permission denied", err)
	}
}

func TestListAccountsNeverRunsAVendorCLI(t *testing.T) {
	t.Parallel()
	var probes atomic.Int32
	svc, _ := newCheckService(t, map[string]vendor.Adapter{"va": checkAdapter{probe: func(context.Context) (vendor.Probe, error) {
		probes.Add(1)
		return vendor.Probe{Login: vendor.LoginActive}, nil
	}}})
	views, err := svc.List(t.Context(), string(KindApp))
	if err != nil {
		t.Fatal(err)
	}
	if probes.Load() != 0 {
		t.Errorf("List ran %d probes, want none", probes.Load())
	}
	if len(views) != 1 || views[0].State == string(vendor.AccountOK) || views[0].CLI != string(vendor.CLIUnknown) || views[0].CheckedAt != "" {
		t.Errorf("views = %+v, want one unchecked account that is not ok", views)
	}
}

func TestProbeVendorsReportsEachVendorAndOneMissingCLIDoesNotFailTheRest(t *testing.T) {
	t.Parallel()
	svc := &VendorService{adapters: map[string]vendor.Adapter{
		"va": checkAdapter{probe: loggedIn},
		"vb": checkAdapter{probe: func(context.Context) (vendor.Probe, error) {
			return vendor.Probe{}, errcode.New(errcode.NotFound, "vb binary not found")
		}},
	}}
	probes, err := svc.Probe(t.Context(), string(KindApp), []string{"vb", "va"})
	if err != nil {
		t.Fatalf("a missing CLI must not fail the probe call: %v", err)
	}
	if len(probes) != 2 || probes[0].Vendor != "vb" || probes[0].Outcome != CheckNotInstalled ||
		probes[1].Vendor != "va" || probes[1].Outcome != CheckOK || probes[1].Login != string(vendor.LoginActive) {
		t.Errorf("probes = %+v, want vb not_installed then va ok and logged in", probes)
	}
}

// TestConcurrentChecksRunTheProbeOncePerVendor covers two windows, or an
// auto-check on open plus Refresh: a call that arrives while a vendor's check
// runs waits for that check instead of starting another probe.
func TestConcurrentChecksRunTheProbeOncePerVendor(t *testing.T) {
	t.Parallel()
	const vendors, callers = 2, 2
	var probes [vendors]atomic.Int32
	release := make(chan struct{})
	var once sync.Once
	t.Cleanup(func() { once.Do(func() { close(release) }) })
	blocking := func(i int) checkAdapter {
		return checkAdapter{probe: func(context.Context) (vendor.Probe, error) {
			probes[i].Add(1)
			<-release
			return vendor.Probe{Login: vendor.LoginActive}, nil
		}}
	}
	svc, _ := newCheckService(t, map[string]vendor.Adapter{"va": blocking(0), "vb": blocking(1)})
	tasks := make([]*supervise.Task, 0, callers)
	call := func(ctx context.Context) error {
		_, views, err := svc.Check(ctx, string(KindApp), nil)
		if err == nil && (len(views) != vendors || views[0].Login != string(vendor.LoginActive)) {
			err = errcode.New(errcode.Internal, "unexpected check result")
		}
		return err
	}
	tasks = append(tasks, supervise.Go(t.Context(), "test.check_accounts", call))
	testutil.Spin(t, "both probes running", func() bool { return probes[0].Load() == 1 && probes[1].Load() == 1 })
	tasks = append(tasks, supervise.Go(t.Context(), "test.check_accounts", call))
	// The second call joins every vendor's flight while the probes are blocked.
	testutil.Spin(t, "the second call waiting on both flights", func() bool {
		svc.vendors.flightMu.Lock()
		defer svc.vendors.flightMu.Unlock()
		waiting := 0
		for _, f := range svc.vendors.flights {
			waiting += f.waiters
		}
		return waiting == vendors
	})
	once.Do(func() { close(release) })
	for _, task := range tasks {
		if err := task.Wait(); err != nil {
			t.Fatal(err)
		}
	}
	for i := range probes {
		if got := probes[i].Load(); got != 1 {
			t.Errorf("vendor %d probe ran %d times for %d concurrent checks, want 1", i, got, callers)
		}
	}
}

// TestACheckWaiterGivesUpOnItsOwnContext covers the wait bound: a caller whose
// context ends stops waiting with a failed result, and the check it joined
// still finishes for the others.
func TestACheckWaiterGivesUpOnItsOwnContext(t *testing.T) {
	t.Parallel()
	entered := make(chan struct{})
	release := make(chan struct{})
	var once sync.Once
	t.Cleanup(func() { once.Do(func() { close(release) }) })
	svc, accounts := newCheckService(t, map[string]vendor.Adapter{"va": checkAdapter{probe: func(context.Context) (vendor.Probe, error) {
		close(entered)
		<-release
		return vendor.Probe{Login: vendor.LoginActive}, nil
	}}})
	first := supervise.Go(t.Context(), "test.check_accounts", func(ctx context.Context) error {
		_, _, err := svc.Check(ctx, string(KindApp), nil)
		return err
	})
	<-entered
	ctx, cancel := context.WithCancel(t.Context())
	cancel()
	checks, _, err := svc.Check(ctx, string(KindApp), nil)
	if err != nil || len(checks) != 1 || checks[0].Outcome != CheckFailed {
		t.Fatalf("a waiter with an ended context = (%+v, %v), want a failed result", checks, err)
	}
	once.Do(func() { close(release) })
	if err := first.Wait(); err != nil {
		t.Fatal(err)
	}
	if acc, _ := accounts.Account("va"); acc.Login != vendor.LoginActive {
		t.Fatalf("the joined check must still record its result: %+v", acc)
	}
}
