package app

// FUG-577, VR-E22 and VR-E23: changing the effort of a running session.

import (
	"context"
	"fmt"
	"log/slog"
	"slices"
	"strings"
	"sync"
	"testing"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/ids"
	"github.com/syurodev/fugue/internal/platform/supervise"
	"github.com/syurodev/fugue/internal/testutil"
	"github.com/syurodev/fugue/internal/vendor"
	"github.com/syurodev/fugue/internal/vendorstore"
)

const (
	effortSessionID  = "effort-claude"
	effortWideModel  = "wide-model"
	effortSmallModel = "small-model"
	effortLevelLow   = CardRiskLow
	effortLevelMax   = "max"
	effortLevelTop   = CardRiskHigh
)

type effortSession struct {
	*pdSession
	mu     sync.Mutex
	calls  []string
	refuse bool
}

func (s *effortSession) SetEffort(_ context.Context, effort string) (string, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	s.calls = append(s.calls, effort)
	if s.refuse {
		return "", vendor.ErrEffortSwitchUnsupported
	}
	return effort, nil
}

func (s *effortSession) SetModel(context.Context, string) error { return nil }

func (s *effortSession) sent() []string {
	s.mu.Lock()
	defer s.mu.Unlock()
	return slices.Clone(s.calls)
}

type effortAdapter struct {
	clk  clock.Clock
	caps vendor.Capability

	mu      sync.Mutex
	specs   []vendor.StartSpec
	session *effortSession
}

func (a *effortAdapter) Capability() vendor.Capability { return a.caps }

func (a *effortAdapter) Probe(context.Context, vendor.AccountHome) (vendor.Probe, error) {
	return vendor.Probe{Version: "1", Login: vendor.LoginActive, Capability: a.caps}, nil
}

func (a *effortAdapter) ListModels(context.Context, vendor.AccountHome) ([]vendor.Model, error) {
	return []vendor.Model{
		{ID: effortWideModel, IsDefault: true, Efforts: []string{effortLevelLow, effortLevelTop, effortLevelMax}, EffortsKnown: true},
		{ID: effortSmallModel, Efforts: []string{effortLevelLow}, EffortsKnown: true},
	}, nil
}

func (a *effortAdapter) Start(_ context.Context, spec *vendor.StartSpec) (vendor.Session, error) {
	a.mu.Lock()
	defer a.mu.Unlock()
	a.specs = append(a.specs, *spec)
	a.session = &effortSession{pdSession: newPDSession(spec.SessionID, a.clk, "", nil, nil)}
	return a.session, nil
}

func (a *effortAdapter) lastSpec() vendor.StartSpec {
	a.mu.Lock()
	defer a.mu.Unlock()
	return a.specs[len(a.specs)-1]
}

func effortCapability(kind vendor.EffortSwitch) *vendor.Capability {
	return &vendor.Capability{Resume: true, Effort: true, ModelList: true, LiveModelSwitch: true, EffortSwitch: kind}
}

func newEffortHarness(t *testing.T, caps *vendor.Capability) (*VendorService, *effortAdapter, *transcriptFixture) {
	t.Helper()
	f := newEmptySessionsFixture(t)
	logger := slog.New(slog.NewTextHandler(&testutil.SyncBuffer{}, nil))
	ad := &effortAdapter{clk: f.clock, caps: *caps}
	adapters := map[string]vendor.Adapter{VendorClaude: ad}
	m, err := NewVendorSessions(t.Context(), &VendorSessionDeps{
		Store: f.store, Transcripts: f.service, Adapters: adapters, Vault: f.vault, Clock: f.clock, IDs: ids.NewSequence("eff-"), Logger: logger,
	})
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() {
		if closeErr := m.CloseAll(context.Background()); closeErr != nil {
			t.Errorf("CloseAll: %v", closeErr)
		}
	})
	svc := &VendorService{
		sessions: m, store: f.store, adapters: adapters, vault: f.vault, ids: ids.NewSequence("svc-eff-"),
		ops: newVendorOps(f.clock, func(name string, fn func(context.Context) error) *supervise.Task {
			return supervise.Go(t.Context(), name, fn)
		}),
		logger: logger, models: newVendorModelsCache(f.clock, m.spawn),
	}
	if err = m.Start(t.Context(), &vendorstore.Session{
		ID: effortSessionID, Vendor: VendorClaude, AccountID: vendorDefaultAccount, Role: vendorSessionRole,
		WorkspaceID: modeHarnessWorkspace, WorkspaceRoot: tRootMain,
	}, &vendor.StartSpec{SessionID: effortSessionID, Effort: effortLevelTop}); err != nil {
		t.Fatal(err)
	}
	return svc, ad, f
}

func setEffort(t *testing.T, svc *VendorService, commandID, effort string) (VendorSessionView, error) {
	t.Helper()
	return svc.SetEffort(t.Context(), testAppPrincipal, &SetVendorSessionEffort{CommandID: commandID, SessionID: effortSessionID, Effort: effort})
}

func storedSession(t *testing.T, svc *VendorService) vendorstore.Session {
	t.Helper()
	info, err := svc.store.Snapshot(t.Context(), effortSessionID)
	if err != nil {
		t.Fatal(err)
	}
	return info
}

func TestSetEffortSendsOnceAndRecordsIt(t *testing.T) {
	t.Parallel()
	svc, ad, _ := newEffortHarness(t, effortCapability(vendor.EffortSwitchImmediate))
	for range 2 {
		view, err := setEffort(t, svc, "e1", effortLevelLow)
		if err != nil || view.Effort != effortLevelLow {
			t.Fatalf("SetEffort = (%q, %v)", view.Effort, err)
		}
	}
	if got := ad.session.sent(); !slices.Equal(got, []string{effortLevelLow}) {
		t.Fatalf("vendor calls = %q, want one", got)
	}
	if got := storedSession(t, svc).Effort; got != effortLevelLow {
		t.Fatalf("stored effort = %q", got)
	}
	if len(ad.specs) != 1 {
		t.Fatalf("process starts = %d, want no restart", len(ad.specs))
	}
}

// Auto is a change like any other, and the journal tells it apart.
func TestSetEffortToAutoIsJournaled(t *testing.T) {
	t.Parallel()
	svc, _, f := newEffortHarness(t, effortCapability(vendor.EffortSwitchImmediate))
	if _, err := setEffort(t, svc, "e1", ""); err != nil || storedSession(t, svc).Effort != "" {
		t.Fatalf("auto: %v", err)
	}
	changes, err := f.store.SessionChangesSince(t.Context(), 0, 100)
	if err != nil {
		t.Fatal(err)
	}
	last := changes[len(changes)-1]
	event, err := vendorChangeEvent(&last)
	if err != nil || event.Type != EventVendorSessionStateChanged || !strings.Contains(string(event.Payload), `"effort":""`) {
		t.Fatalf("event = (%s %s, %v)", event.Type, event.Payload, err)
	}
}

func TestSetEffortRefusalsNeverReachTheVendor(t *testing.T) {
	t.Parallel()
	svc, ad, _ := newEffortHarness(t, effortCapability(vendor.EffortSwitchImmediate))

	_, err := setEffort(t, svc, "bad", "bogus")
	requireCode(t, err, errcode.VendorInvalidEffort)
	// The default model of the listing offers no "medium".
	_, err = setEffort(t, svc, "model", "medium")
	requireCode(t, err, errcode.VendorInvalidEffort)
	_, err = svc.SetEffort(t.Context(), "session", &SetVendorSessionEffort{CommandID: "who", SessionID: effortSessionID, Effort: effortLevelLow})
	requireCode(t, err, errcode.PermissionDenied)
	if got := ad.session.sent(); len(got) != 0 {
		t.Fatalf("vendor calls = %q, want none", got)
	}

	ad.session.refuse = true
	_, err = setEffort(t, svc, "refused", effortLevelLow)
	requireCode(t, err, errcode.VendorEffortUnsupported)
	if got := storedSession(t, svc).Effort; got != effortLevelTop {
		t.Fatalf("stored effort after a refusal = %q, want the old one", got)
	}

	if err = svc.sessions.Close(t.Context(), effortSessionID, vendor.CloseUserRequest); err != nil {
		t.Fatal(err)
	}
	_, err = setEffort(t, svc, "gone", effortLevelLow)
	requireCode(t, err, errcode.VendorSessionNotFound)
}

func TestSetEffortRefusesAVendorThatCannotSwitch(t *testing.T) {
	t.Parallel()
	svc, ad, _ := newEffortHarness(t, effortCapability(""))
	_, err := setEffort(t, svc, "e1", effortLevelLow)
	requireCode(t, err, errcode.VendorEffortUnsupported)
	if got := ad.session.sent(); len(got) != 0 {
		t.Fatalf("vendor calls = %q, want none", got)
	}
	state, err := svc.ComposerState(t.Context(), testAppPrincipal, effortSessionID, nil)
	if err != nil || state.EffortChip == nil || !state.EffortChip.ReadOnly || len(state.EffortOptions) == 0 {
		t.Fatalf("composer state = (%+v, %v), want a read-only chip", state.EffortChip, err)
	}
}

func TestComposerStateOffersTheModelsEffortsAndSaysWhenTheyApply(t *testing.T) {
	t.Parallel()
	svc, _, _ := newEffortHarness(t, effortCapability(vendor.EffortSwitchImmediate))
	// The first write fills the listing cache the composer reads.
	if _, err := setEffort(t, svc, "warm", effortLevelTop); err != nil {
		t.Fatal(err)
	}
	state, err := svc.ComposerState(t.Context(), testAppPrincipal, effortSessionID, nil)
	if err != nil || state.EffortChip == nil {
		t.Fatalf("ComposerState: %v", err)
	}
	want := []EffortOptionView{{Label: "Auto"}, {ID: effortLevelLow, Label: effortLevelLow}, {ID: effortLevelTop, Label: effortLevelTop}, {ID: effortLevelMax, Label: effortLevelMax}}
	if !slices.Equal(state.EffortOptions, want) {
		t.Fatalf("options = %+v", state.EffortOptions)
	}
	if *state.EffortChip != (vendor.EffortChip{Label: effortLevelTop, Tooltip: "Reasoning effort"}) {
		t.Fatalf("idle chip = %+v", *state.EffortChip)
	}
	if err = svc.Send(t.Context(), testAppPrincipal, VendorInput{CommandID: "s1", SessionID: effortSessionID, Text: "hi"}); err != nil {
		t.Fatal(err)
	}
	if _, err = setEffort(t, svc, "midturn", effortLevelLow); err != nil {
		t.Fatal(err)
	}
	state, err = svc.ComposerState(t.Context(), testAppPrincipal, effortSessionID, nil)
	if err != nil || state.EffortChip == nil || state.EffortChip.Tooltip != "Applies from the next turn" || state.EffortChip.Label != effortLevelLow {
		t.Fatalf("running chip = (%+v, %v)", state.EffortChip, err)
	}
}

func TestModelSwitchIsRecordedAndResetsAnEffortTheModelLacks(t *testing.T) {
	t.Parallel()
	svc, ad, _ := newEffortHarness(t, effortCapability(vendor.EffortSwitchImmediate))
	if _, err := svc.SetModel(t.Context(), testAppPrincipal, &SetVendorSessionModel{CommandID: "m1", SessionID: effortSessionID, Model: effortSmallModel}); err != nil {
		t.Fatal(err)
	}
	info := storedSession(t, svc)
	if info.Model != effortSmallModel || info.Effort != "" {
		t.Fatalf("stored = (%q, %q), want the new model and Auto", info.Model, info.Effort)
	}
	if got := ad.session.sent(); !slices.Equal(got, []string{""}) {
		t.Fatalf("vendor calls = %q, want one reset to Auto", got)
	}
	state, err := svc.ComposerState(t.Context(), testAppPrincipal, effortSessionID, nil)
	if err != nil || state.EffortResetNote != "high is not available for small-model; effort reset to the default." {
		t.Fatalf("note = (%q, %v)", state.EffortResetNote, err)
	}
}

// stopResumable records a resume handle and closes the session.
func stopResumable(t *testing.T, svc *VendorService) {
	t.Helper()
	if err := svc.sessions.call(t.Context(), effortSessionID, &actorCommand{kind: commandRecordEvent, event: &vendorstore.Event{
		Type: vendorstore.VendorSessionStateChanged, State: vendorstore.StateReady, ResumeHandle: "handle-1",
	}}); err != nil {
		t.Fatal(err)
	}
	if err := svc.sessions.Close(t.Context(), effortSessionID, vendor.CloseUserRequest); err != nil {
		t.Fatal(err)
	}
}

func TestResumeSendsTheRecordedModelAndEffort(t *testing.T) {
	t.Parallel()
	for name, effort := range map[string]string{"level": effortLevelLow, "reset": ""} {
		t.Run(name, func(t *testing.T) {
			t.Parallel()
			svc, ad, _ := newEffortHarness(t, effortCapability(vendor.EffortSwitchImmediate))
			if _, err := svc.SetModel(t.Context(), testAppPrincipal, &SetVendorSessionModel{CommandID: "m1", SessionID: effortSessionID, Model: effortWideModel}); err != nil {
				t.Fatal(err)
			}
			if _, err := setEffort(t, svc, "e1", effort); err != nil {
				t.Fatal(err)
			}
			stopResumable(t, svc)
			// What the caller puts in the spec loses to the record.
			if err := svc.sessions.Resume(t.Context(), effortSessionID, &vendor.StartSpec{SessionID: effortSessionID, Effort: effortLevelMax}); err != nil {
				t.Fatal(err)
			}
			if got := ad.lastSpec(); got.Effort != effort || got.Model != effortWideModel {
				t.Fatalf("resume spec = (%q, %q), want (%q, %q)", got.Model, got.Effort, effortWideModel, effort)
			}
		})
	}
}

func TestSwitchingBackToTheDefaultModelSurvivesResume(t *testing.T) {
	t.Parallel()
	svc, ad, _ := newEffortHarness(t, effortCapability(vendor.EffortSwitchImmediate))
	for i, model := range []string{effortWideModel, ""} {
		if _, err := svc.SetModel(t.Context(), testAppPrincipal, &SetVendorSessionModel{CommandID: fmt.Sprintf("m%d", i), SessionID: effortSessionID, Model: model}); err != nil {
			t.Fatal(err)
		}
	}
	stopResumable(t, svc)
	// The client's profile is ignored: the record says "default".
	if err := svc.sessions.Resume(t.Context(), effortSessionID, &vendor.StartSpec{SessionID: effortSessionID, Model: effortSmallModel}); err != nil {
		t.Fatal(err)
	}
	if got := ad.lastSpec().Model; got != "" {
		t.Fatalf("resumed model = %q, want the default", got)
	}
}

// A model change must not undo an effort the user switched meanwhile.
func TestEffortResetSkipsALevelThatMoved(t *testing.T) {
	t.Parallel()
	svc, ad, _ := newEffortHarness(t, effortCapability(vendor.EffortSwitchImmediate))
	done, err := svc.sessions.resetEffort(t.Context(), effortSessionID, effortLevelMax)
	if err != nil || done || len(ad.session.sent()) != 0 {
		t.Fatalf("reset = (%v, %v), calls %q; want nothing", done, err, ad.session.sent())
	}
}

func TestStoppedSessionShowsAReadOnlyEffortChip(t *testing.T) {
	t.Parallel()
	svc, _, _ := newEffortHarness(t, effortCapability(vendor.EffortSwitchImmediate))
	stopResumable(t, svc)
	state, err := svc.ComposerState(t.Context(), testAppPrincipal, effortSessionID, nil)
	if err != nil || state.EffortChip == nil || !state.EffortChip.ReadOnly {
		t.Fatalf("chip = (%+v, %v), want read-only", state.EffortChip, err)
	}
}
