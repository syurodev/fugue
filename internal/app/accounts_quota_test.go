package app

// FUG-128: a vendor whose CLI states quota by a command of its own (agy) has it
// read right after a check saw the login signed in, never otherwise, and what
// it finds feeds the same quota gate the scheduler uses for claude and codex.

import (
	"context"
	"sync/atomic"
	"testing"
	"time"

	"github.com/syurodev/fugue/internal/platform/errcode"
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
			svc, _ := newCheckService(t, map[string]vendor.Adapter{VendorAGY: ad})
			if _, _, err := svc.Check(t.Context(), string(KindApp), []string{VendorAGY}); err != nil {
				t.Fatal(err)
			}
			if got := ad.calls.Load(); got != tc.wantCalls {
				t.Fatalf("quota command ran %d times, want %d: it starts a sign-in flow when signed out", got, tc.wantCalls)
			}
		})
	}
}

func TestACheckRecordsTheQuotaGroupsOnTheAccountView(t *testing.T) {
	t.Parallel()
	ad := &quotaAdapter{checkAdapter: checkAdapter{probe: loggedIn}, read: func() (vendor.QuotaReading, error) { return agyLimit(0.5), nil }}
	svc, _ := newCheckService(t, map[string]vendor.Adapter{VendorAGY: ad})
	_, views, err := svc.Check(t.Context(), string(KindApp), []string{VendorAGY})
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
	svc, _ := newCheckService(t, map[string]vendor.Adapter{VendorAGY: ad})
	if _, _, err := svc.Check(t.Context(), string(KindApp), []string{VendorAGY}); err != nil {
		t.Fatal(err)
	}
	for _, m := range []int32{1, 2} {
		mode.Store(m)
		checks, views, err := svc.Check(t.Context(), string(KindApp), []string{VendorAGY})
		if err != nil || checks[0].Outcome != CheckOK {
			t.Fatalf("mode %d: checks = %+v, err = %v, want a check that is still ok", m, checks, err)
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
	svc, _ := newCheckService(t, map[string]vendor.Adapter{VendorAGY: ad})
	if _, _, err := svc.Check(t.Context(), string(KindApp), []string{VendorAGY}); err != nil {
		t.Fatal(err)
	}
	apiKey.Store(true)
	_, views, err := svc.Check(t.Context(), string(KindApp), []string{VendorAGY})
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
	svc, accounts := newCheckService(t, map[string]vendor.Adapter{VendorAGY: ad})
	if _, _, err := svc.Check(t.Context(), string(KindApp), []string{VendorAGY}); err != nil {
		t.Fatal(err)
	}
	if !accounts.QuotaAllows(VendorAGY) {
		t.Fatal("QuotaAllows = false with every bucket under the gate")
	}
	atGate := vendor.QuotaGateThreshold
	used.Store(&atGate)
	if _, _, err := svc.Check(t.Context(), string(KindApp), []string{VendorAGY}); err != nil {
		t.Fatal(err)
	}
	if accounts.QuotaAllows(VendorAGY) {
		t.Fatal("QuotaAllows = true although the Gemini five-hour bucket is at the gate")
	}
}
