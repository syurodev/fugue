package app

import (
	"context"
	"fmt"
	"log/slog"
	"strings"
	"sync"
	"sync/atomic"
	"testing"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/ids"
	"github.com/syurodev/fugue/internal/platform/supervise"
	"github.com/syurodev/fugue/internal/testutil"
	"github.com/syurodev/fugue/internal/vault"
	"github.com/syurodev/fugue/internal/vendor"
	"github.com/syurodev/fugue/internal/vendoradapter/claude"
	"github.com/syurodev/fugue/internal/vendorstore"
)

const (
	queueSessionID = "queue-session"
	queueSecret    = "SECRET-PROMPT-TEXT-9f3"
	promptA        = "prompt-a"
	promptC        = "prompt-c"
)

// queueSession is a vendor session that starts a numbered turn per Send and
// remembers what it was sent, like an agy session that takes one turn at a time.
type queueSession struct {
	*actorTestSession
	mu    sync.Mutex
	sent  []string
	turns int
	// fail makes a Send of exactly this text fail with the error; a text in
	// wedge blocks until the Send's context ends.
	fail  map[string]error
	wedge map[string]bool
	// gate, when set, holds every Send until it is closed; entered is closed
	// by the first one held.
	gate, entered chan struct{}
	// steerGate and steerEntered do the same for a Steer; steerErr is what
	// every Steer answers.
	steerGate, steerEntered chan struct{}
	steerErr                error
}

func (s *queueSession) Steer(ctx context.Context, turn vendor.TurnRef, in vendor.Input) error {
	s.mu.Lock()
	gate, entered, fail := s.steerGate, s.steerEntered, s.steerErr
	s.steerGate = nil
	s.mu.Unlock()
	if fail != nil {
		return fail
	}
	if gate != nil {
		close(entered)
		select {
		case <-gate:
		case <-s.closedCh:
			return vendor.ErrSessionClosed
		case <-ctx.Done():
			return fmt.Errorf("gated steer: %w", ctx.Err())
		}
	}
	return s.actorTestSession.Steer(ctx, turn, in)
}

func (s *queueSession) Send(ctx context.Context, in vendor.Input) (vendor.TurnRef, error) {
	s.mu.Lock()
	if err := s.fail[in.Text]; err != nil {
		s.mu.Unlock()
		return vendor.TurnRef{}, err
	}
	if s.wedge[in.Text] {
		s.mu.Unlock()
		select {
		case <-ctx.Done():
		case <-s.closedCh:
		}
		return vendor.TurnRef{}, errcode.New(errcode.DeadlineExceeded, "wedged")
	}
	if s.gate != nil {
		s.mu.Unlock()
		close(s.entered)
		select {
		case <-s.gate:
		case <-s.closedCh:
			return vendor.TurnRef{}, vendor.ErrSessionClosed
		case <-ctx.Done():
			return vendor.TurnRef{}, fmt.Errorf("gated send: %w", ctx.Err())
		}
		s.mu.Lock()
		s.gate = nil
	}
	defer s.mu.Unlock()
	s.turns++
	s.sent = append(s.sent, in.Text)
	return vendor.TurnRef{ID: fmt.Sprintf("q-turn-%d", s.turns)}, nil
}

func (s *queueSession) sentTexts() []string {
	s.mu.Lock()
	defer s.mu.Unlock()
	return append([]string(nil), s.sent...)
}

type queueAdapter struct {
	session *queueSession
	cap     vendor.Capability
}

func (a *queueAdapter) Capability() vendor.Capability { return a.cap }
func (a *queueAdapter) Probe(context.Context, vendor.AccountHome) (vendor.Probe, error) {
	return vendor.Probe{Capability: a.cap}, nil
}

func (a *queueAdapter) Start(context.Context, *vendor.StartSpec) (vendor.Session, error) {
	return a.session, nil
}

// queueVault is the vault the sessions observe, lockable by a test without
// touching the stores' key.
type queueVault struct {
	vendorVaultObserver
	locked atomic.Bool
}

func (v *queueVault) Snapshot() vault.Snapshot {
	snap := v.vendorVaultObserver.Snapshot()
	if v.locked.Load() {
		snap.State = vault.StateLocked
	}
	return snap
}

type queueHarness struct {
	svc     *VendorService
	session *queueSession
	vault   *queueVault
	clock   *clock.Fake
	logs    *testutil.SyncBuffer
	changes atomic.Int32
}

func newQueueHarness(t *testing.T, cap *vendor.Capability) *queueHarness {
	t.Helper()
	return newQueueHarnessWith(t, cap, nil)
}

// newQueueHarnessWith is newQueueHarness with a turn snapshot port.
func newQueueHarnessWith(t *testing.T, cap *vendor.Capability, snapshots TurnSnapshotter) *queueHarness {
	t.Helper()
	f := newEmptySessionsFixture(t)
	h := &queueHarness{session: &queueSession{actorTestSession: newActorTestSession()}, logs: &testutil.SyncBuffer{}, vault: &queueVault{vendorVaultObserver: f.vault}, clock: f.clock}
	logger := slog.New(slog.NewTextHandler(h.logs, &slog.HandlerOptions{Level: slog.LevelDebug}))
	adapters := map[string]vendor.Adapter{VendorClaude: &queueAdapter{session: h.session, cap: *cap}}
	m, err := NewVendorSessions(t.Context(), &VendorSessionDeps{
		Store: f.store, Transcripts: f.service, Adapters: adapters, Vault: h.vault, Clock: f.clock, IDs: ids.NewSequence("q-"), Logger: logger,
		TurnSnapshots: snapshots,
	})
	if err != nil {
		t.Fatal(err)
	}
	m.prompts.publish = func(string) { h.changes.Add(1) }
	t.Cleanup(func() {
		if closeErr := m.CloseAll(context.Background()); closeErr != nil {
			t.Errorf("CloseAll: %v", closeErr)
		}
	})
	h.svc = &VendorService{
		sessions: m, store: f.store, adapters: adapters, vault: f.vault, ids: ids.NewSequence("svc-q-"),
		ops: newVendorOps(f.clock, func(name string, fn func(context.Context) error) *supervise.Task {
			return supervise.Go(t.Context(), name, fn)
		}),
		logger: logger, probes: newProbeCache(f.clock),
	}
	info := &vendorstore.Session{ID: queueSessionID, Vendor: VendorClaude, AccountID: vendorDefaultAccount, Role: vendorSessionRole}
	// A session without a working directory never warms up, and its first
	// snapshot would wait for a warm-up that does not come.
	spec := &vendor.StartSpec{SessionID: queueSessionID}
	if snapshots != nil {
		spec.Cwd = t.TempDir()
	}
	if err = m.Start(t.Context(), info, spec); err != nil {
		t.Fatal(err)
	}
	return h
}

func (h *queueHarness) queue(t *testing.T, id, text string) QueuedPromptView {
	t.Helper()
	view, err := h.svc.QueuePrompt(t.Context(), testAppPrincipal, VendorInput{CommandID: id, SessionID: queueSessionID, Text: text})
	if err != nil {
		t.Fatalf("QueuePrompt(%q): %v", id, err)
	}
	return view
}

func (h *queueHarness) endTurn(n int, outcome string) {
	h.session.observations <- claude.Observation{TurnEnd: &claude.TurnEnd{TurnID: fmt.Sprintf("q-turn-%d", n), Outcome: outcome}}
}

func (h *queueHarness) awaitSent(t *testing.T, n int) {
	t.Helper()
	awaitActor(t, func() bool { return len(h.session.sentTexts()) >= n })
}

func (h *queueHarness) queued() []QueuedPromptView {
	return h.svc.sessions.prompts.List(queueSessionID)
}

func TestQueuedPromptsSendOneAtATimeWhenEachTurnCompletes(t *testing.T) {
	t.Parallel()
	h := newQueueHarness(t, &vendor.Capability{})
	if err := h.svc.sessions.Send(t.Context(), queueSessionID, vendor.Input{Text: promptA}); err != nil {
		t.Fatal(err)
	}
	h.queue(t, "c1", "prompt-b\n  prompt")
	h.queue(t, "c2", promptC)
	if got := h.queued(); len(got) != 2 || got[0].Preview != "prompt-b prompt" || got[1].Preview != promptC {
		t.Fatalf("queue = %+v, want second then third", got)
	}
	h.endTurn(1, claude.OutcomeCompleted)
	h.awaitSent(t, 2)
	if got := h.queued(); len(got) != 1 || got[0].Preview != promptC {
		t.Fatalf("after the first turn the queue = %+v, want only third", got)
	}
	h.endTurn(2, claude.OutcomeCompleted)
	h.awaitSent(t, 3)
	if got := h.session.sentTexts(); got[1] != "prompt-b\n  prompt" || got[2] != promptC || len(got) != 3 {
		t.Fatalf("sent = %q, want a, b, c in order", got)
	}
	if len(h.queued()) != 0 || h.changes.Load() < 4 {
		t.Fatalf("queue %v, %d change signals; want empty and a signal per add and per drain", h.queued(), h.changes.Load())
	}
}

func TestAStoppedOrFailedTurnDropsTheQueue(t *testing.T) {
	t.Parallel()
	h := newQueueHarness(t, &vendor.Capability{})
	if err := h.svc.sessions.Send(t.Context(), queueSessionID, vendor.Input{Text: promptA}); err != nil {
		t.Fatal(err)
	}
	h.queue(t, "c1", "never sent")
	h.endTurn(1, claude.OutcomeFailed)
	awaitActor(t, func() bool { return len(h.queued()) == 0 })
	if got := h.session.sentTexts(); len(got) != 1 {
		t.Fatalf("sent %q after a failed turn, want only prompt-a", got)
	}
	if err := h.svc.sessions.Send(t.Context(), queueSessionID, vendor.Input{Text: "prompt-d"}); err != nil {
		t.Fatal(err)
	}
	h.queue(t, "c2", "never sent either")
	if err := h.svc.sessions.Interrupt(t.Context(), queueSessionID); err != nil {
		t.Fatal(err)
	}
	h.endTurn(2, string(vendor.OutcomeInterrupted))
	awaitActor(t, func() bool { return len(h.queued()) == 0 })
	if got := h.session.sentTexts(); len(got) != 2 {
		t.Fatalf("sent %q after Stop, want only prompt-a and prompt-d", got)
	}
}

func TestQueuePromptRefusals(t *testing.T) {
	t.Parallel()
	h := newQueueHarness(t, &vendor.Capability{})
	_, err := h.svc.QueuePrompt(t.Context(), testAppPrincipal, VendorInput{CommandID: "idle", SessionID: queueSessionID, Text: queueSecret})
	requireCode(t, err, errcode.VendorTurnNotActive)
	if err = h.svc.sessions.Send(t.Context(), queueSessionID, vendor.Input{Text: promptA}); err != nil {
		t.Fatal(err)
	}
	for i := range vendor.MaxQueuedPrompts {
		h.queue(t, fmt.Sprintf("fill-%d", i), "p")
	}
	_, err = h.svc.QueuePrompt(t.Context(), testAppPrincipal, VendorInput{CommandID: "over", SessionID: queueSessionID, Text: queueSecret})
	requireCode(t, err, errcode.VendorSessionState)
	_, err = h.svc.QueuePrompt(t.Context(), testAppPrincipal, VendorInput{CommandID: "cmd", SessionID: queueSessionID, Text: "/fugue:team"})
	if err == nil {
		t.Fatal("a /fugue: prompt must be refused like Send does")
	}
	if got := h.logs.String(); strings.Contains(got, queueSecret) {
		t.Fatalf("a refused prompt reached the log: %s", got)
	}
}

func TestACommandIdRetryQueuesOnce(t *testing.T) {
	t.Parallel()
	h := newQueueHarness(t, &vendor.Capability{})
	if err := h.svc.sessions.Send(t.Context(), queueSessionID, vendor.Input{Text: promptA}); err != nil {
		t.Fatal(err)
	}
	a, b := h.queue(t, "same", "once"), h.queue(t, "same", "once")
	if a.ID != b.ID || len(h.queued()) != 1 {
		t.Fatalf("a retry made %v and %v, queue %v; want one prompt", a, b, h.queued())
	}
}

func TestAVendorThatCanSteerHasNoQueue(t *testing.T) {
	t.Parallel()
	h := newQueueHarness(t, &vendor.Capability{Steer: true})
	if err := h.svc.sessions.Send(t.Context(), queueSessionID, vendor.Input{Text: promptA}); err != nil {
		t.Fatal(err)
	}
	_, err := h.svc.QueuePrompt(t.Context(), testAppPrincipal, VendorInput{CommandID: "c", SessionID: queueSessionID, Text: "x"})
	requireCode(t, err, errcode.VendorUnsupported)
}

func TestCancelQueuedPromptsDropsOneOrAll(t *testing.T) {
	t.Parallel()
	h := newQueueHarness(t, &vendor.Capability{})
	if err := h.svc.sessions.Send(t.Context(), queueSessionID, vendor.Input{Text: promptA}); err != nil {
		t.Fatal(err)
	}
	one, _ := h.queue(t, "c1", "one"), h.queue(t, "c2", "two")
	h.queue(t, "c3", "three")
	res, err := h.svc.CancelQueuedPrompts(t.Context(), testAppPrincipal, "k1", queueSessionID, one.ID)
	if err != nil || res.Cancelled != 1 || len(h.queued()) != 2 {
		t.Fatalf("cancel one = %+v, %v, queue %v", res, err, h.queued())
	}
	if res, err = h.svc.CancelQueuedPrompts(t.Context(), testAppPrincipal, "k2", queueSessionID, one.ID); err != nil || res.Cancelled != 0 || res.Message == "" {
		t.Fatalf("cancelling it again = %+v, %v; want 0 and the host's message", res, err)
	}
	if res, err = h.svc.CancelQueuedPrompts(t.Context(), testAppPrincipal, "k3", queueSessionID, ""); err != nil || res.Cancelled != 2 || len(h.queued()) != 0 {
		t.Fatalf("cancel all = %+v, %v, queue %v", res, err, h.queued())
	}
}

func TestCancelQueuedPromptsRefusesAnUnknownSessionAndARemotePrincipal(t *testing.T) {
	t.Parallel()
	h := newQueueHarness(t, &vendor.Capability{})
	var err error
	if _, err = h.svc.CancelQueuedPrompts(t.Context(), testAppPrincipal, "k4", "no-such-session", ""); err == nil {
		t.Fatal("an unknown session must be refused")
	}
	if _, err = h.svc.CancelQueuedPrompts(t.Context(), "remote:x", "k5", queueSessionID, ""); err == nil {
		t.Fatal("a non-local principal must be refused")
	}
}

func TestComposerStateNamesWhatEnterDoesAndCarriesTheQueue(t *testing.T) {
	t.Parallel()
	h := newQueueHarness(t, &vendor.Capability{})
	state := func() ComposerStateView {
		v, err := h.svc.ComposerState(t.Context(), testAppPrincipal, queueSessionID, nil)
		if err != nil {
			t.Fatal(err)
		}
		return v
	}
	if v := state(); v.Enter.Action != EnterSend || v.Session.State != string(SessionStatusReady) || v.Session.Vendor != VendorClaude {
		t.Fatalf("an idle session: %+v", v)
	}
	if err := h.svc.sessions.Send(t.Context(), queueSessionID, vendor.Input{Text: promptA}); err != nil {
		t.Fatal(err)
	}
	h.queue(t, "c1", "held")
	v := state()
	if v.Enter.Action != EnterQueue || v.Session.State != string(SessionStatusRunning) || len(v.Queue) != 1 || v.QueueMax != vendor.MaxQueuedPrompts {
		t.Fatalf("a running turn of a vendor that cannot steer: %+v", v)
	}
}
