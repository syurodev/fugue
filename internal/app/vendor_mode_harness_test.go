package app

import (
	"context"
	"fmt"
	"log/slog"
	"sync"
	"testing"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/ids"
	"github.com/syurodev/fugue/internal/testutil"
	"github.com/syurodev/fugue/internal/vendor"
	"github.com/syurodev/fugue/internal/vendorstore"
)

// The FUG-134 harness: vendor sessions over fake adapters that report a
// permission mode, switch it on request and can hold or refuse the switch.

const modeHarnessWorkspace = "ws-mode"

// Mode names the FUG-134 tests share.
const (
	tModeDefault     = "default"
	tModePlan        = "plan"
	tModeAcceptEdits = "acceptEdits"
	tModeAuto        = "auto"
	tModeBypass      = "bypassPermissions"
	tCodexReadOnly   = "on-request/read-only"
	tCodexWorkspace  = "on-request/workspace-write"
	tRootMain        = "main"
	tAgyAccept       = "accept-edits"
)

type modeSession struct {
	*pdSession
	mu       sync.Mutex
	mode     string
	calls    []string
	gate     chan struct{}
	failWith error
	pending  string
	// pendingNext makes the session behave like a vendor that applies a switch
	// on its next turn.
	pendingNext bool
	// available is what a vendor with a per-session mode list advertises.
	available []string
}

func (s *modeSession) PermissionMode() string {
	s.mu.Lock()
	defer s.mu.Unlock()
	return s.mode
}

// AvailablePermissionModes is the per-session list; a session without one
// offers the whole allowlist.
func (s *modeSession) AvailablePermissionModes() []string { return s.available }

func (s *modeSession) SetPermissionMode(ctx context.Context, mode string) (vendor.ModeResult, error) {
	s.mu.Lock()
	s.calls = append(s.calls, mode)
	gate, failWith, next := s.gate, s.failWith, s.pendingNext
	s.mu.Unlock()
	if gate != nil {
		select {
		case <-gate:
		case <-ctx.Done():
			return vendor.ModeResult{}, fmt.Errorf("switch canceled: %w", ctx.Err())
		}
	}
	if failWith != nil {
		return vendor.ModeResult{}, failWith
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	if next {
		s.pending = mode
		return vendor.ModeResult{Mode: s.mode}, nil
	}
	s.mode = mode
	return vendor.ModeResult{Mode: mode, Applied: true}, nil
}

func (s *modeSession) setCalls() []string {
	s.mu.Lock()
	defer s.mu.Unlock()
	return append([]string(nil), s.calls...)
}

// plainSession is a vendor session that cannot switch its mode: it has no
// SetPermissionMode at all.
type plainSession struct{ *pdSession }

type modeAdapter struct {
	clk      clock.Clock
	cap      vendor.Capability
	reported string
	plain    bool
	// advertised is the per-session mode list a session of this adapter reports.
	advertised []string
	mu         sync.Mutex
	sessions   map[string]*modeSession
	starts     []vendor.StartSpec
}

func (a *modeAdapter) Capability() vendor.Capability { return a.cap }
func (a *modeAdapter) Probe(context.Context, vendor.AccountHome) (vendor.Probe, error) {
	return vendor.Probe{Capability: a.cap}, nil
}

func (a *modeAdapter) Start(_ context.Context, spec *vendor.StartSpec) (vendor.Session, error) {
	a.mu.Lock()
	defer a.mu.Unlock()
	a.starts = append(a.starts, *spec)
	base := newPDSession(spec.SessionID, a.clk, spec.ResumeSessionID, nil, nil)
	if a.plain {
		return plainSession{base}, nil
	}
	mode := a.reported
	if spec.PermissionMode != "" {
		mode = spec.PermissionMode
	}
	s := &modeSession{pdSession: base, mode: mode, pendingNext: a.cap.Mode.Switch == vendor.ModeSwitchNextTurn, available: a.advertised}
	a.sessions[spec.SessionID] = s
	return s, nil
}

func (a *modeAdapter) session(id string) *modeSession {
	a.mu.Lock()
	defer a.mu.Unlock()
	return a.sessions[id]
}

func (a *modeAdapter) startSpecs() []vendor.StartSpec {
	a.mu.Lock()
	defer a.mu.Unlock()
	return append([]vendor.StartSpec(nil), a.starts...)
}

func newModeAdapter(clk clock.Clock, modes []string, sw vendor.ModeSwitch, reported string) *modeAdapter {
	return &modeAdapter{
		clk: clk, cap: vendor.Capability{Resume: true, Mode: vendor.ModeCapability{Modes: modes, Switch: sw}},
		reported: reported, sessions: make(map[string]*modeSession),
	}
}

type modeHarness struct {
	f      *transcriptFixture
	m      *VendorSessions
	svc    *VendorService
	claude *modeAdapter
	codex  *modeAdapter
	agy    *modeAdapter
	logs   *testutil.SyncBuffer
}

func newModeHarness(t *testing.T) *modeHarness {
	t.Helper()
	f := newEmptySessionsFixture(t)
	h := &modeHarness{f: f, logs: &testutil.SyncBuffer{}}
	h.claude = newModeAdapter(f.clock, []string{tModeDefault, tModeAcceptEdits, tModePlan, tModeAuto, "dontAsk"}, vendor.ModeSwitchImmediate, tModeDefault)
	h.codex = newModeAdapter(f.clock, []string{tCodexReadOnly, tCodexWorkspace}, vendor.ModeSwitchNextTurn, tCodexWorkspace)
	h.agy = newModeAdapter(f.clock, []string{tModeDefault, tAgyAccept, tModePlan, tModeAuto}, vendor.ModeSwitchImmediate, tModeDefault)
	adapters := map[string]vendor.Adapter{VendorClaude: h.claude, VendorCodex: h.codex, VendorAGY: h.agy}
	logger := slog.New(slog.NewTextHandler(h.logs, &slog.HandlerOptions{Level: slog.LevelInfo}))
	h.m = mustNewVendorSessions(t, t.Context(), &VendorSessionDeps{
		Store: f.store, Transcripts: f.service, Adapters: adapters, Vault: f.vault, Clock: f.clock,
		IDs: ids.NewSequence("mode-"), Logger: logger,
	})
	h.svc = &VendorService{
		sessions: h.m, store: f.store, vault: f.vault, adapters: adapters, logger: logger,
		ids: ids.NewSequence("svc-"), ops: newVendorOps(f.clock, h.m.spawn),
	}
	return h
}

func (h *modeHarness) start(t *testing.T, id, vendorName, mode string) {
	t.Helper()
	sess := &vendorstore.Session{
		ID: id, Vendor: vendorName, AccountID: vendorDefaultAccount, Role: vendorSessionRole, WorkspaceID: modeHarnessWorkspace, WorkspaceRoot: tRootMain,
	}
	if err := h.m.Start(t.Context(), sess, &vendor.StartSpec{SessionID: id, PermissionMode: mode}); err != nil {
		t.Fatalf("Start(%s): %v", id, err)
	}
}

func (h *modeHarness) recordedMode(t *testing.T, id string) string {
	t.Helper()
	snap, err := h.f.store.Snapshot(t.Context(), id)
	if err != nil {
		t.Fatal(err)
	}
	return snap.PermissionMode
}
