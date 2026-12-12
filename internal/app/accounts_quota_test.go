package app

// FUG-128: a vendor whose CLI states quota by a command of its own (agy) has it
// read right after a check saw the login signed in, never otherwise, off the
// check's critical path and as a task of the host's lifetime; what it finds
// reaches the pane on the quota topic and feeds the same quota gate the
// scheduler uses for claude and codex.

import (
	"context"
	"encoding/json"
	"sync"
	"sync/atomic"
	"testing"
	"time"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/supervise"
	"github.com/syurodev/fugue/internal/testutil"
	"github.com/syurodev/fugue/internal/vendor"
)

const (
	quotaAllowed = "allowed"
	geminiGroup  = "Gemini Models"
)

// quotaAdapter is a check adapter that also reads quota from a function.
type quotaAdapter struct {
	checkAdapter
	calls atomic.Int32
	read  func() (vendor.QuotaReading, error)
}

func (a *quotaAdapter) ReadQuota(context.Context, vendor.AccountHome) (vendor.QuotaReading, error) {
	a.calls.Add(1)
	return a.read()
}

// quotaTasks stands in for the host's task spawner: it starts each task on the
// test's context and lets the test join them, as host close does.
type quotaTasks struct {
	t     *testing.T
	mu    sync.Mutex
	tasks []*supervise.Task
}

func (q *quotaTasks) spawn(name string, fn func(context.Context) error) *supervise.Task {
	task := supervise.Go(q.t.Context(), name, fn)
	q.mu.Lock()
	q.tasks = append(q.tasks, task)
	q.mu.Unlock()
	return task
}

func (q *quotaTasks) count() int {
	q.mu.Lock()
	defer q.mu.Unlock()
	return len(q.tasks)
}

// wait joins every task started so far.
func (q *quotaTasks) wait() {
	q.t.Helper()
	q.mu.Lock()
	tasks := append([]*supervise.Task(nil), q.tasks...)
	q.mu.Unlock()
	for _, task := range tasks {
		testutil.Await(q.t, task.Done())
		if err := task.Wait(); err != nil {
			q.t.Errorf("task %s: %v", task.Name(), err)
		}
	}
}

// newQuotaCheckService is newCheckService with the host's task spawner, which
// quota reads need, and the hub the account events go to.
func newQuotaCheckService(t *testing.T, ad vendor.Adapter) (*AccountsService, *vendor.Accounts, *quotaTasks, *EventHub) {
	t.Helper()
	f := newHubOnlyFixture(t)
	accounts := vendor.NewAccounts(f.clock, []vendor.AccountVendor{{Name: VendorAGY, DirectQuota: true}})
	tasks := &quotaTasks{t: t}
	vendors := &VendorService{accounts: accounts, adapters: map[string]vendor.Adapter{VendorAGY: ad}, goTask: tasks.spawn}
	svc, err := newAccountsService(accounts, vendors, f.hub, accountsServiceDeps{})
	if err != nil {
		t.Fatal(err)
	}
	return svc, accounts, tasks, f.hub
}

func signedOut(context.Context) (vendor.Probe, error) {
	return vendor.Probe{Login: vendor.LoginMissing}, nil
}

// agyLimit is the reading of a two-group account: the Gemini group is nearly
// used up in its five-hour bucket while the other group has room.
func agyLimit(geminiFiveHourUsed float64) vendor.QuotaReading {
	reset := time.Date(2099, 1, 1, 0, 0, 0, 0, time.UTC)
	return vendor.QuotaReading{Known: true, Limit: vendor.RateLimit{Complete: true, Windows: []vendor.Window{
		{Name: "g1_b1", Group: geminiGroup, Label: "7d", Utilization: 0.2, ResetsAt: reset, Status: quotaAllowed},
		{Name: "g1_b2", Group: geminiGroup, Label: "5h", Utilization: geminiFiveHourUsed, ResetsAt: reset, Status: quotaAllowed},
		{Name: "g2_b1", Group: "Claude and GPT models", Label: "7d", Utilization: 0.1, ResetsAt: reset, Status: quotaAllowed},
		{Name: "g2_b2", Group: "Claude and GPT models", Label: "5h", Utilization: 0.1, ResetsAt: reset, Status: quotaAllowed},
	}}}
}

func TestACheckReadsQuotaOnlyRightAfterASignedInLogin(t *testing.T) {
	t.Parallel()
	for name, tc := range map[string]struct {
		probe     func(context.Context) (vendor.Probe, error)
		wantCalls int32
	}{
		"signed in":     {loggedIn, 1},
		"signed out":    {signedOut, 0},
		"login unknown": {func(context.Context) (vendor.Probe, error) { return vendor.Probe{Login: vendor.LoginUnknown}, nil }, 0},
		"cli missing": {func(context.Context) (vendor.Probe, error) {
			return vendor.Probe{}, errcode.New(errcode.NotFound, "agy binary not found")
		}, 0},
		"check timed out": {func(context.Context) (vendor.Probe, error) {
			return vendor.Probe{}, errcode.New(errcode.DeadlineExceeded, "agy status probe timed out")
		}, 0},
	} {
		t.Run(name, func(t *testing.T) {
			t.Parallel()
			ad := &quotaAdapter{checkAdapter: checkAdapter{probe: tc.probe}, read: func() (vendor.QuotaReading, error) { return agyLimit(0.5), nil }}
			svc, _, tasks, _ := newQuotaCheckService(t, ad)
			if _, _, err := svc.Check(t.Context(), string(KindApp), []string{VendorAGY}); err != nil {
				t.Fatal(err)
			}
			tasks.wait()
			if got := ad.calls.Load(); got != tc.wantCalls {
				t.Fatalf("quota command ran %d times, want %d: it starts a sign-in flow when signed out", got, tc.wantCalls)
			}
		})
	}
}

func TestACheckRecordsTheQuotaGroupsOnTheAccountView(t *testing.T) {
	t.Parallel()
	ad := &quotaAdapter{checkAdapter: checkAdapter{probe: loggedIn}, read: func() (vendor.QuotaReading, error) { return agyLimit(0.5), nil }}
	svc, _, tasks, _ := newQuotaCheckService(t, ad)
	if _, _, err := svc.Check(t.Context(), string(KindApp), []string{VendorAGY}); err != nil {
		t.Fatal(err)
	}
	tasks.wait()
	views, err := svc.List(t.Context(), string(KindApp))
	if err != nil {
		t.Fatal(err)
	}
	got := views[0]
	if !got.QuotaKnown || len(got.Windows) != 4 {
		t.Fatalf("view = %+v, want a known quota with four windows", got)
	}
	if w := got.Windows[1]; w.Name != "g1_b2" || w.Group != geminiGroup || w.Label != "5h" || w.Utilization != 0.5 {
		t.Fatalf("window = %+v, want the Gemini five-hour window with its group and label", w)
	}
}

func TestAQuotaReadThatKnowsNothingNeverFailsTheCheckOrDropsWhatWasKnown(t *testing.T) {
	t.Parallel()
	var mode atomic.Int32
	ad := &quotaAdapter{checkAdapter: checkAdapter{probe: loggedIn}, read: func() (vendor.QuotaReading, error) {
		switch mode.Load() {
		case 1:
			return vendor.QuotaReading{}, nil
		case 2:
			return vendor.QuotaReading{}, errcode.New(errcode.DeadlineExceeded, "agy quota command timed out")
		}
		return agyLimit(0.5), nil
	}}
	svc, _, tasks, _ := newQuotaCheckService(t, ad)
	if _, _, err := svc.Check(t.Context(), string(KindApp), []string{VendorAGY}); err != nil {
		t.Fatal(err)
	}
	tasks.wait()
	for _, m := range []int32{1, 2} {
		mode.Store(m)
		checks, _, err := svc.Check(t.Context(), string(KindApp), []string{VendorAGY})
		if err != nil || checks[0].Outcome != CheckOK {
			t.Fatalf("mode %d: checks = %+v, err = %v, want a check that is still ok", m, checks, err)
		}
		tasks.wait()
		views, listErr := svc.List(t.Context(), string(KindApp))
		if listErr != nil {
			t.Fatal(listErr)
		}
		if views[0].CheckFailed || len(views[0].Windows) != 4 {
			t.Fatalf("mode %d: view = %+v, want the last known windows kept and no failed check", m, views[0])
		}
	}
}

func TestANoQuotaLoginClearsTheWindowsOfAnEarlierLogin(t *testing.T) {
	t.Parallel()
	var apiKey atomic.Bool
	ad := &quotaAdapter{checkAdapter: checkAdapter{probe: loggedIn}, read: func() (vendor.QuotaReading, error) {
		if apiKey.Load() {
			return vendor.QuotaReading{Known: true, Limit: vendor.RateLimit{Complete: true}}, nil
		}
		return agyLimit(0.5), nil
	}}
	svc, _, tasks, _ := newQuotaCheckService(t, ad)
	if _, _, err := svc.Check(t.Context(), string(KindApp), []string{VendorAGY}); err != nil {
		t.Fatal(err)
	}
	tasks.wait()
	apiKey.Store(true)
	if _, _, err := svc.Check(t.Context(), string(KindApp), []string{VendorAGY}); err != nil {
		t.Fatal(err)
	}
	tasks.wait()
	views, err := svc.List(t.Context(), string(KindApp))
	if err != nil {
		t.Fatal(err)
	}
	if len(views[0].Windows) != 0 {
		t.Fatalf("windows = %+v, want none once the login has no quota", views[0].Windows)
	}
}

// The scheduler asks the registry, and the registry gates on the most
// constraining window of the account: one group at the gate blocks the vendor.
func TestTheQuotaGateBlocksAgyOnItsMostConstrainingBucket(t *testing.T) {
	t.Parallel()
	var used atomic.Pointer[float64]
	first := 0.5
	used.Store(&first)
	ad := &quotaAdapter{checkAdapter: checkAdapter{probe: loggedIn}, read: func() (vendor.QuotaReading, error) { return agyLimit(*used.Load()), nil }}
	svc, accounts, tasks, _ := newQuotaCheckService(t, ad)
	if _, _, err := svc.Check(t.Context(), string(KindApp), []string{VendorAGY}); err != nil {
		t.Fatal(err)
	}
	tasks.wait()
	if !accounts.QuotaAllows(VendorAGY) {
		t.Fatal("QuotaAllows = false with every bucket under the gate")
	}
	atGate := vendor.QuotaGateThreshold
	used.Store(&atGate)
	if _, _, err := svc.Check(t.Context(), string(KindApp), []string{VendorAGY}); err != nil {
		t.Fatal(err)
	}
	tasks.wait()
	if accounts.QuotaAllows(VendorAGY) {
		t.Fatal("QuotaAllows = true although the Gemini five-hour bucket is at the gate")
	}
}

// blockingReader is a fake agy usage command that holds until released and
// says when it started.
type blockingReader struct {
	started chan struct{}
	release chan struct{}
	calls   atomic.Int32
}

func newBlockingReader() *blockingReader {
	return &blockingReader{started: make(chan struct{}, 8), release: make(chan struct{})}
}

func (b *blockingReader) read() (vendor.QuotaReading, error) {
	b.calls.Add(1)
	b.started <- struct{}{}
	<-b.release
	return agyLimit(0.5), nil
}

func TestACheckReturnsWithoutWaitingForTheQuotaReadAndTheQuotaArrivesOnTheTopic(t *testing.T) {
	t.Parallel()
	slow := newBlockingReader()
	releaseOnce := sync.OnceFunc(func() { close(slow.release) })
	t.Cleanup(releaseOnce)
	ad := &quotaAdapter{checkAdapter: checkAdapter{probe: loggedIn}, read: slow.read}
	svc, _, tasks, hub := newQuotaCheckService(t, ad)
	sub, err := hub.Subscribe(t.Context(), SubscribeParams{Principal: string(KindApp), Topic: TopicQuota})
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(sub.Close)

	// The fake's usage command is still blocked while the check has returned.
	checks, views, err := svc.Check(t.Context(), string(KindApp), []string{VendorAGY})
	if err != nil || checks[0].Outcome != CheckOK {
		t.Fatalf("checks = %+v, err = %v, want a finished ok check", checks, err)
	}
	testutil.Await(t, slow.started)
	if len(views[0].Windows) != 0 || views[0].Login != string(vendor.LoginActive) {
		t.Fatalf("view = %+v, want the login known and no windows yet", views[0])
	}

	releaseOnce()
	for {
		ev, ok := nextWithin(t, sub, "quota.account_changed event with the windows")
		if !ok {
			t.Fatal("the quota topic ended before the windows arrived")
		}
		var changed AccountView
		if err := json.Unmarshal(ev.Payload, &changed); err != nil {
			t.Fatal(err)
		}
		if len(changed.Windows) == 4 && changed.Windows[1].Group == geminiGroup {
			break
		}
	}
	tasks.wait()
}

func TestACheckWhileAQuotaReadIsRunningStartsNoSecondRead(t *testing.T) {
	t.Parallel()
	slow := newBlockingReader()
	releaseOnce := sync.OnceFunc(func() { close(slow.release) })
	t.Cleanup(releaseOnce)
	ad := &quotaAdapter{checkAdapter: checkAdapter{probe: loggedIn}, read: slow.read}
	svc, _, tasks, _ := newQuotaCheckService(t, ad)
	if _, _, err := svc.Check(t.Context(), string(KindApp), []string{VendorAGY}); err != nil {
		t.Fatal(err)
	}
	testutil.Await(t, slow.started)
	for range 3 {
		if _, _, err := svc.Check(t.Context(), string(KindApp), []string{VendorAGY}); err != nil {
			t.Fatal(err)
		}
	}
	if got, started := slow.calls.Load(), tasks.count(); got != 1 || started != 1 {
		t.Fatalf("%d quota commands and %d tasks while one read runs, want one of each", got, started)
	}
	releaseOnce()
	tasks.wait()
	// The finished read frees the slot: the next check reads again.
	if _, _, err := svc.Check(t.Context(), string(KindApp), []string{VendorAGY}); err != nil {
		t.Fatal(err)
	}
	testutil.Await(t, slow.started)
	tasks.wait()
	if got := slow.calls.Load(); got != 2 {
		t.Fatalf("quota commands = %d, want a second read after the first finished", got)
	}
}

// ctxQuotaAdapter is a quota reader that runs until its context ends, as a
// usage command that has not finished does.
type ctxQuotaAdapter struct {
	checkAdapter
	started  chan struct{}
	finished chan struct{}
}

func (a *ctxQuotaAdapter) ReadQuota(ctx context.Context, _ vendor.AccountHome) (vendor.QuotaReading, error) {
	defer close(a.finished)
	close(a.started)
	<-ctx.Done()
	return vendor.QuotaReading{}, errcode.Wrap(errcode.Canceled, "agy quota command was canceled", ctx.Err())
}

func TestHostCloseStopsAndJoinsARunningQuotaRead(t *testing.T) {
	t.Parallel()
	hp, _, _ := startOrderHost(t)
	ad := &ctxQuotaAdapter{checkAdapter: checkAdapter{probe: loggedIn}, started: make(chan struct{}), finished: make(chan struct{})}
	hp.rt.vendors.adapters[VendorAGY] = ad
	hp.rt.vendors.checkVendors(t.Context(), []string{VendorAGY})
	testutil.Await(t, ad.started)

	closed := make(chan error, 1)
	supervise.Go(t.Context(), "test.close", func(context.Context) error {
		closed <- hp.Close()
		return nil
	})
	if err := testutil.Await(t, closed); err != nil {
		t.Fatalf("close host: %v", err)
	}
	select {
	case <-ad.finished:
	default:
		t.Fatal("host close returned while the quota read still ran")
	}
}
